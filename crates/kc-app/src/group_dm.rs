//! What the friend picker that starts a DM or a group DM (or adds friends to
//! a group) allows and does with the friends chosen.

use kc_core::Snowflake;

/// Discord's cap on a group DM: ten people, the account included.
pub const MAX_GROUP_SIZE: usize = 10;

/// How many more friends may be picked when `members` people (the account
/// included) are in already and `picked` are chosen.
pub fn room_left(members: usize, picked: usize) -> usize {
    MAX_GROUP_SIZE.saturating_sub(members + picked)
}

/// Picks or unpicks a friend; refuses (returns false) once the group is full.
pub fn toggle_pick(
    picked: &mut Vec<Snowflake>,
    id: Snowflake,
    on: bool,
    members: usize,
) -> bool {
    if !on {
        picked.retain(|other| *other != id);
        return true;
    }
    if picked.contains(&id) {
        return true;
    }
    if room_left(members, picked.len()) == 0 {
        return false;
    }
    picked.push(id);
    true
}

/// What the picker's button does with the friends chosen.
#[derive(Debug, PartialEq, Eq)]
pub enum Submit {
    Nothing,
    /// One friend from the DM list: their (possibly existing) one-to-one DM.
    OpenDm(Snowflake),
    CreateGroup(Vec<Snowflake>),
    /// Friends added one by one to an existing group.
    AddTo(Snowflake, Vec<Snowflake>),
}

/// `group` is the group being added to, or `None` when starting one.
pub fn submit_plan(group: Option<Snowflake>, picked: &[Snowflake]) -> Submit {
    match (group, picked) {
        (_, []) => Submit::Nothing,
        (None, [one]) => Submit::OpenDm(*one),
        (None, many) => Submit::CreateGroup(many.to_vec()),
        (Some(group), some) => Submit::AddTo(group, some.to_vec()),
    }
}

/// The picker's button.
pub fn submit_label(group: Option<Snowflake>, picked: usize) -> &'static str {
    match (group, picked) {
        (Some(_), _) => "Add",
        (None, 0 | 1) => "Create DM",
        (None, _) => "Create Group DM",
    }
}

/// The picker's note on how many more fit.
pub fn room_text(room: usize) -> String {
    match room {
        0 => "This group has a 10 member limit.".to_owned(),
        1 => "You can add 1 more friend.".to_owned(),
        room => format!("You can add {room} more friends."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(range: std::ops::Range<u64>) -> Vec<Snowflake> {
        range.map(Snowflake::new).collect()
    }

    #[test]
    fn one_friend_opens_a_dm_and_more_make_a_group() {
        assert_eq!(submit_plan(None, &[]), Submit::Nothing);
        assert_eq!(
            submit_plan(None, &ids(5..6)),
            Submit::OpenDm(Snowflake::new(5))
        );
        assert_eq!(
            submit_plan(None, &ids(5..7)),
            Submit::CreateGroup(ids(5..7))
        );
        // Adding to a group never turns into a DM.
        assert_eq!(
            submit_plan(Some(Snowflake::new(90)), &ids(5..6)),
            Submit::AddTo(Snowflake::new(90), ids(5..6))
        );
        assert_eq!(submit_label(None, 1), "Create DM");
        assert_eq!(submit_label(None, 2), "Create Group DM");
    }

    #[test]
    fn picks_stop_at_ten_people() {
        // Starting a group: you plus nine friends.
        let mut picked = Vec::new();
        for id in ids(1..10) {
            assert!(toggle_pick(&mut picked, id, true, 1));
        }
        assert_eq!(room_left(1, picked.len()), 0);
        assert!(!toggle_pick(&mut picked, Snowflake::new(50), true, 1));
        assert_eq!(picked.len(), 9);
        // Picking someone twice changes nothing; unpicking frees a place.
        assert!(toggle_pick(&mut picked, Snowflake::new(3), true, 1));
        assert!(toggle_pick(&mut picked, Snowflake::new(3), false, 1));
        assert_eq!(picked.len(), 8);
        assert!(toggle_pick(&mut picked, Snowflake::new(50), true, 1));

        // A group of four (you and three others) has room for six.
        assert_eq!(room_left(4, 0), 6);
        let mut picked = ids(1..7);
        assert!(!toggle_pick(&mut picked, Snowflake::new(60), true, 4));
        assert_eq!(room_left(12, 0), 0);
        assert_eq!(room_text(0), "This group has a 10 member limit.");
        assert_eq!(room_text(1), "You can add 1 more friend.");
    }
}
