//! Channel settings and order: the choices, overwrites permission by
//! permission, and where a moved channel lands.

use kc_core::Snowflake;
use kc_http::ChannelMove;
use kc_state::{Channel, ChannelType, State};

/// Slowmode choices, in seconds.
pub const SLOWMODES: &[(&str, u32)] = &[
    ("Off", 0),
    ("5 Seconds", 5),
    ("10 Seconds", 10),
    ("15 Seconds", 15),
    ("30 Seconds", 30),
    ("1 Minute", 60),
    ("2 Minutes", 120),
    ("5 Minutes", 300),
    ("10 Minutes", 600),
    ("15 Minutes", 900),
    ("30 Minutes", 1_800),
    ("1 Hour", 3_600),
    ("2 Hours", 7_200),
    ("6 Hours", 21_600),
];

/// Voice bitrates every server may use, in bits per second.
pub const BITRATES: &[(&str, u32)] = &[
    ("8 kbps", 8_000),
    ("32 kbps", 32_000),
    ("64 kbps", 64_000),
    ("96 kbps", 96_000),
];

/// One permission's state in an overwrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tri {
    Deny,
    Inherit,
    Allow,
}

impl Tri {
    pub fn of(allow: u64, deny: u64, bit: u64) -> Self {
        if allow & bit != 0 {
            Self::Allow
        } else if deny & bit != 0 {
            Self::Deny
        } else {
            Self::Inherit
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Inherit => "inherit",
            Self::Allow => "allow",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name {
            "deny" => Self::Deny,
            "allow" => Self::Allow,
            _ => Self::Inherit,
        }
    }
}

/// The overwrite's allow and deny after setting one permission.
pub fn set_tri(allow: u64, deny: u64, bit: u64, state: Tri) -> (u64, u64) {
    let (allow, deny) = (allow & !bit, deny & !bit);
    match state {
        Tri::Allow => (allow | bit, deny),
        Tri::Deny => (allow, deny | bit),
        Tri::Inherit => (allow, deny),
    }
}

/// Discord channel names: lower case, spaces as dashes (text channels).
pub fn text_channel_name(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

/// Where a dragged channel lands, relative to the row it was dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Before(Snowflake),
    After(Snowflake),
    /// First in a category (dropped on its header).
    Into(Snowflake),
}

/// The ordering facts of one guild channel.
#[derive(Debug, Clone)]
pub struct Slot {
    pub id: Snowflake,
    pub category: bool,
    pub voice: bool,
    pub position: i32,
    pub parent: Option<Snowflake>,
}

impl Slot {
    pub fn of(channel: &Channel) -> Self {
        Self {
            id: channel.id,
            category: channel.kind.is_category(),
            voice: matches!(channel.kind, ChannelType::GuildVoice | ChannelType::GuildStageVoice),
            position: channel.position.unwrap_or(0),
            parent: channel.parent_id,
        }
    }

    /// The sidebar's order (`State::channel_tree`): text before voice, then
    /// position, then id.
    fn order(&self) -> (bool, i32, u64) {
        (self.voice && !self.category, self.position, self.id.get())
    }
}

/// A server's channels and categories, for [`plan_move`].
pub fn slots(state: &State, guild: Snowflake) -> Vec<Slot> {
    state
        .channels
        .values()
        .filter(|channel| channel.guild_id == Some(guild) && !channel.kind.is_thread())
        .map(Slot::of)
        .collect()
}

/// The position changes that put `dragged` at `place`: its new siblings
/// renumbered from 0 in their new order, sending only those that change.
/// `None` when nothing would move. Categories move among categories;
/// channels within (or into) a category, or among the uncategorised ones.
pub fn plan_move(channels: &[Slot], dragged: Snowflake, place: Place) -> Option<Vec<ChannelMove>> {
    let moving = channels.iter().find(|slot| slot.id == dragged)?;
    let (target, after) = match place {
        Place::Before(id) => (id, false),
        Place::After(id) => (id, true),
        Place::Into(id) => (id, false),
    };
    if target == dragged {
        return None;
    }
    let target_slot = channels.iter().find(|slot| slot.id == target)?;
    let parent = if moving.category {
        if !target_slot.category || matches!(place, Place::Into(_)) {
            return None;
        }
        None
    } else if let Place::Into(category) = place {
        target_slot.category.then_some(Some(category))?
    } else {
        if target_slot.category {
            return None;
        }
        target_slot.parent
    };

    let mut siblings: Vec<&Slot> = channels
        .iter()
        .filter(|slot| slot.id != dragged && slot.category == moving.category)
        .filter(|slot| moving.category || slot.parent == parent)
        .collect();
    siblings.sort_by_key(|slot| slot.order());
    let index = match place {
        Place::Into(_) => 0,
        _ => siblings.iter().position(|slot| slot.id == target)? + usize::from(after),
    };
    siblings.insert(index, moving);

    let parent_changed = !moving.category && moving.parent != parent;
    let moves: Vec<ChannelMove> = siblings
        .iter()
        .enumerate()
        .filter_map(|(position, slot)| {
            let position = position as i32;
            let reparent = slot.id == dragged && parent_changed;
            (slot.position != position || reparent).then(|| ChannelMove {
                id: slot.id,
                position,
                parent: reparent.then_some(parent),
            })
        })
        .collect();
    // Renumbering alone (positions with gaps or ties) is not a move.
    let order_before: Vec<Snowflake> = {
        let mut old: Vec<&Slot> = channels
            .iter()
            .filter(|slot| slot.category == moving.category)
            .filter(|slot| moving.category || slot.parent == parent)
            .collect();
        old.sort_by_key(|slot| slot.order());
        old.iter().map(|slot| slot.id).collect()
    };
    let order_after: Vec<Snowflake> = {
        let mut new: Vec<(usize, &Slot)> = siblings.iter().copied().enumerate().collect();
        new.sort_by_key(|(position, slot)| (slot.voice && !slot.category, *position));
        new.iter().map(|(_, slot)| slot.id).collect()
    };
    (parent_changed || order_before != order_after).then_some(moves)
}

#[cfg(test)]
mod tests {
    use kc_state::permissions;

    use super::*;

    #[test]
    fn tri_state_toggles_move_a_bit_between_allow_and_deny() {
        let view = permissions::VIEW_CHANNEL;
        let send = permissions::SEND_MESSAGES;
        let (allow, deny) = set_tri(view, 0, send, Tri::Deny);
        assert_eq!((allow, deny), (view, send));
        assert_eq!(Tri::of(allow, deny, send), Tri::Deny);
        let (allow, deny) = set_tri(allow, deny, send, Tri::Allow);
        assert_eq!((allow, deny), (view | send, 0));
        let (allow, deny) = set_tri(allow, deny, view, Tri::Inherit);
        assert_eq!((allow, deny), (send, 0));
        assert_eq!(Tri::of(allow, deny, view), Tri::Inherit);
        assert_eq!(Tri::from_name(Tri::Allow.name()), Tri::Allow);
    }

    #[test]
    fn text_channel_names_are_lower_case_with_dashes() {
        assert_eq!(text_channel_name("  Off Topic  Chat "), "off-topic-chat");
        assert_eq!(text_channel_name("général"), "général");
    }

    fn slot(id: u64, position: i32, parent: Option<u64>) -> Slot {
        Slot {
            id: Snowflake::new(id),
            category: false,
            voice: false,
            position,
            parent: parent.map(Snowflake::new),
        }
    }

    fn category(id: u64, position: i32) -> Slot {
        Slot { category: true, ..slot(id, position, None) }
    }

    fn voice(id: u64, position: i32, parent: Option<u64>) -> Slot {
        Slot { voice: true, ..slot(id, position, parent) }
    }

    fn moved(id: u64, position: i32) -> ChannelMove {
        ChannelMove { id: Snowflake::new(id), position, parent: None }
    }

    fn sf(id: u64) -> Snowflake {
        Snowflake::new(id)
    }

    #[test]
    fn a_channel_moves_within_its_category() {
        let slots = [category(1, 0), slot(10, 0, Some(1)), slot(11, 1, Some(1)), slot(12, 2, Some(1))];
        assert_eq!(
            plan_move(&slots, sf(12), Place::Before(sf(10))),
            Some(vec![moved(12, 0), moved(10, 1), moved(11, 2)])
        );
        assert_eq!(plan_move(&slots, sf(10), Place::After(sf(11))), Some(vec![moved(11, 0), moved(10, 1)]));
    }

    #[test]
    fn dropping_where_it_already_is_sends_nothing() {
        let slots = [category(1, 0), slot(10, 0, Some(1)), slot(11, 1, Some(1))];
        assert_eq!(plan_move(&slots, sf(10), Place::Before(sf(11))), None);
        assert_eq!(plan_move(&slots, sf(11), Place::After(sf(10))), None);
        assert_eq!(plan_move(&slots, sf(10), Place::Into(sf(1))), None);
        assert_eq!(plan_move(&slots, sf(10), Place::Before(sf(10))), None);
    }

    #[test]
    fn a_channel_moves_into_another_category() {
        let slots = [category(1, 0), category(2, 1), slot(10, 0, Some(1)), slot(20, 0, Some(2))];
        assert_eq!(
            plan_move(&slots, sf(10), Place::After(sf(20))),
            Some(vec![ChannelMove { id: sf(10), position: 1, parent: Some(Some(sf(2))) }])
        );
        assert_eq!(
            plan_move(&slots, sf(10), Place::Into(sf(2))),
            Some(vec![ChannelMove { id: sf(10), position: 0, parent: Some(Some(sf(2))) }, moved(20, 1)])
        );
    }

    #[test]
    fn a_channel_leaves_its_category_for_the_top() {
        let slots = [category(1, 0), slot(5, 0, None), slot(10, 0, Some(1))];
        assert_eq!(
            plan_move(&slots, sf(10), Place::Before(sf(5))),
            Some(vec![ChannelMove { id: sf(10), position: 0, parent: Some(None) }, moved(5, 1)])
        );
    }

    #[test]
    fn categories_move_among_categories_only() {
        let slots = [category(1, 0), category(2, 1), category(3, 2), slot(10, 0, Some(1))];
        assert_eq!(
            plan_move(&slots, sf(3), Place::Before(sf(1))),
            Some(vec![moved(3, 0), moved(1, 1), moved(2, 2)])
        );
        assert_eq!(plan_move(&slots, sf(3), Place::Before(sf(10))), None);
        assert_eq!(plan_move(&slots, sf(10), Place::Before(sf(1))), None);
    }

    #[test]
    fn voice_channels_keep_below_text_in_the_order() {
        // Voice 11 sits at position 0 but lists after text 12.
        let slots = [category(1, 0), voice(11, 0, Some(1)), slot(12, 1, Some(1)), voice(13, 2, Some(1))];
        assert_eq!(
            plan_move(&slots, sf(13), Place::Before(sf(11))),
            Some(vec![moved(12, 0), moved(13, 1), moved(11, 2)])
        );
    }
}
