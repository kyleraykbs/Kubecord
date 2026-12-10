//! Drag and drop in a server's channel list: channels and categories are
//! dragged to a new place (with Manage Channels), and voice participants
//! onto another voice channel (with Move Members).
//!
//! A drop sends the new order to Discord; the list redraws from the
//! `CHANNEL_UPDATE`s that follow, so nothing moves here until Discord
//! agrees.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::ChannelMove;
use kc_state::{Channel, ChannelType, permissions};

use crate::shell::AppState;

/// What a dragged channel or category carries, before its id.
const CHANNEL_DRAG: &str = "kc-channel:";
/// What a dragged voice participant carries, before their user id.
pub(crate) const VOICE_DRAG: &str = "kc-voice-user:";

/// Where a dragged channel lands, relative to the row it was dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Before(Snowflake),
    After(Snowflake),
    /// First in a category (dropped on its header).
    Into(Snowflake),
}

/// The ordering facts of one guild channel.
#[derive(Debug, Clone)]
pub(crate) struct Slot {
    pub id: Snowflake,
    pub category: bool,
    pub voice: bool,
    pub position: i32,
    pub parent: Option<Snowflake>,
}

impl Slot {
    fn of(channel: &Channel) -> Self {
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

/// The position changes that put `dragged` at `place`: its new siblings
/// renumbered from 0 in their new order, sending only those that change.
/// `None` when nothing would move. Categories move among categories;
/// channels within (or into) a category, or among the uncategorised ones.
pub(crate) fn plan_move(channels: &[Slot], dragged: Snowflake, place: Place) -> Option<Vec<ChannelMove>> {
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

/// The card a drag in the channel list carries under the pointer: `icon`
/// and `title` on a raised rounded background.
pub(crate) fn drag_card(icon: gtk::Widget, title: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    card.add_css_class("kc-drag-card");
    icon.set_valign(gtk::Align::Center);
    card.append(&icon);
    let title = gtk::Label::new(Some(title));
    title.set_xalign(0.0);
    title.add_css_class("kc-drag-card-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(28);
    title.set_valign(gtk::Align::Center);
    card.append(&title);
    card
}

/// Which half of `widget` the pointer is over.
fn lower_half(target: &gtk::DropTarget, y: f64) -> bool {
    target.widget().is_some_and(|widget| y > f64::from(widget.height()) / 2.0)
}

fn clear_marks(widget: &gtk::Widget) {
    for class in ["kc-drop-above", "kc-drop-below", "kc-drop-into"] {
        widget.remove_css_class(class);
    }
}

/// The payload of a drag in the channel list.
enum Dragged {
    Channel(Snowflake),
    Voice(Snowflake),
}

fn parse(value: &glib::Value) -> Option<Dragged> {
    let text = value.get::<String>().ok()?;
    if let Some(id) = text.strip_prefix(CHANNEL_DRAG) {
        return id.parse().ok().map(Dragged::Channel);
    }
    text.strip_prefix(VOICE_DRAG)?.parse().ok().map(Dragged::Voice)
}

impl AppState {
    fn can_manage_channels(&self, guild: Snowflake) -> bool {
        self.with_session(|session| {
            session
                .store
                .read(|state| state.guild_permissions(guild) & permissions::MANAGE_CHANNELS != 0)
        })
        .unwrap_or(false)
    }

    /// Lets `widget` (a channel row or category header) be dragged to a new
    /// place, when the account may manage the server's channels.
    pub(crate) fn attach_channel_drag(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, channel: &Channel) {
        let Some(guild) = channel.guild_id else {
            return;
        };
        if channel.kind.is_thread() {
            return;
        }
        let source = gtk::DragSource::new();
        source.set_actions(gtk::gdk::DragAction::MOVE);
        let app = self.clone();
        let id = channel.id;
        source.connect_prepare(move |_, _, _| {
            if !app.can_manage_channels(guild) {
                return None;
            }
            Some(gtk::gdk::ContentProvider::for_value(&format!("{CHANNEL_DRAG}{id}").to_value()))
        });
        let (glyph_of, title) = (
            channel.clone(),
            if channel.kind.is_category() {
                channel.name.clone().unwrap_or_default().to_uppercase()
            } else {
                channel.display_name()
            },
        );
        source.connect_drag_begin(move |source, drag| {
            let card = drag_card(crate::sidebar::channel_glyph(&glyph_of), &title);
            gtk::DragIcon::for_drag(drag).set_child(Some(&card));
            drag.set_hotspot(6, 6);
            if let Some(widget) = source.widget() {
                widget.add_css_class("kc-dragging");
            }
        });
        source.connect_drag_end(|source, _, _| {
            if let Some(widget) = source.widget() {
                widget.remove_css_class("kc-dragging");
            }
        });
        widget.add_controller(source);
    }

    /// Takes drops on a channel row or category header: a channel or
    /// category put before or after it (or, on a header, a channel put into
    /// the category), and, on a voice channel, a participant moved into it.
    pub(crate) fn attach_channel_drop(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, channel: &Channel) {
        let Some(guild) = channel.guild_id else {
            return;
        };
        if channel.kind.is_thread() {
            return;
        }
        let drop = gtk::DropTarget::new(String::static_type(), gtk::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let is_category = channel.kind.is_category();
        let is_voice = channel.kind.is_voice() && !is_category;
        let target = channel.id;

        let app = self.clone();
        let place_for = move |dragged: Snowflake, lower: bool| -> Option<Place> {
            let dragged_category = app
                .with_session(|session| {
                    session.store.read(|state| state.channels.get(&dragged).map(|c| c.kind.is_category()))
                })
                .flatten()?;
            match (dragged_category, is_category) {
                (true, true) | (false, false) => {
                    Some(if lower { Place::After(target) } else { Place::Before(target) })
                }
                (false, true) => Some(Place::Into(target)),
                (true, false) => None,
            }
        };
        let place_for = Rc::new(place_for);

        let marks = place_for.clone();
        drop.connect_motion(move |drop, _, y| {
            let Some(widget) = drop.widget() else {
                return gtk::gdk::DragAction::empty();
            };
            clear_marks(&widget);
            match drop.value().as_ref().and_then(parse) {
                Some(Dragged::Channel(dragged)) => match marks(dragged, lower_half(drop, y)) {
                    Some(Place::Before(_)) => widget.add_css_class("kc-drop-above"),
                    Some(Place::After(_)) => widget.add_css_class("kc-drop-below"),
                    Some(Place::Into(_)) => widget.add_css_class("kc-drop-into"),
                    None => return gtk::gdk::DragAction::empty(),
                },
                Some(Dragged::Voice(_)) if is_voice => widget.add_css_class("kc-drop-into"),
                Some(Dragged::Voice(_)) => return gtk::gdk::DragAction::empty(),
                // Not loaded yet.
                None => {}
            }
            gtk::gdk::DragAction::MOVE
        });
        drop.connect_leave(|drop| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
        });
        let app = self.clone();
        drop.connect_drop(move |drop, value, _, y| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
            match parse(value) {
                Some(Dragged::Channel(dragged)) => {
                    let Some(place) = place_for(dragged, lower_half(drop, y)) else {
                        return false;
                    };
                    app.move_channel(guild, dragged, place);
                    true
                }
                Some(Dragged::Voice(user)) if is_voice => {
                    let allowed = app
                        .with_session(|session| {
                            session.store.read(|state| {
                                state.move_targets(guild).iter().any(|(channel, _)| *channel == target)
                            })
                        })
                        .unwrap_or(false);
                    if !allowed {
                        app.set_status("You can't move people into that channel");
                        return false;
                    }
                    app.voice_edit(guild, user, kc_http::MemberEdit::Move(Some(target)));
                    true
                }
                _ => false,
            }
        });
        widget.add_controller(drop);
    }

    /// Sends the positions that put `dragged` at `place`.
    fn move_channel(self: &Rc<Self>, guild: Snowflake, dragged: Snowflake, place: Place) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let moves = self
            .with_session(|session| {
                session.store.read(|state| {
                    let slots: Vec<Slot> = state
                        .channels
                        .values()
                        .filter(|channel| channel.guild_id == Some(guild) && !channel.kind.is_thread())
                        .map(Slot::of)
                        .collect();
                    plan_move(&slots, dragged, place)
                })
            })
            .flatten();
        let Some(moves) = moves else {
            return;
        };
        self.spawn(async move { http.reorder_channels(guild, &moves).await }, |app, result| {
            if let Err(error) = result {
                app.report_failure("Could not move the channel", &error);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
