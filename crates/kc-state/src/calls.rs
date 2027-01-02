//! Calls in DMs and group DMs: whom one is ringing, who can be rung, and
//! what starting one has to ask first. The rules are the web client's (its
//! user menu and call store, builds of 2026-12-02).

use std::collections::HashSet;

use kc_core::Snowflake;
use serde_json::Value;

use crate::channel::{Channel, ChannelType};
use crate::guild::Relationship;
use crate::state::State;

/// A call Discord told us about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// Who is being rung.
    pub ringing: HashSet<Snowflake>,
}

/// What the call button of a DM or group DM does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartCall {
    /// Others are in a call already: join it, ringing nobody.
    Join,
    /// Start one and ring the other person.
    Ring,
    /// Starting one in a group: ask whether to ring everyone.
    Ask,
}

/// What a person's menu offers about ringing them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingAction {
    Ring,
    StopRinging,
}

/// Whom a `CALL_CREATE` or `CALL_UPDATE` says is being rung: the keys of
/// `ongoing_rings`, as the web client reads it, or the older `ringing` list.
pub fn ringing_in(data: &Value) -> HashSet<Snowflake> {
    match data["ongoing_rings"].as_object() {
        Some(rings) => rings.keys().filter_map(|id| id.parse().ok()).collect(),
        None => data["ringing"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| serde_json::from_value(id.clone()).ok())
            .collect(),
    }
}

fn can_hold_call(channel: &Channel) -> bool {
    matches!(channel.kind, ChannelType::Dm | ChannelType::GroupDm)
}

impl State {
    /// Whether opening this DM asks Discord if a call is going on in it (op
    /// 13). The web client does once on a connection, and never where it has
    /// heard of a call: the answer is the call anew, and one that rings us
    /// stopped doing so here while they were still calling.
    pub fn ask_for_call(&mut self, channel_id: Snowflake) -> bool {
        self.calls_asked.insert(channel_id)
    }

    pub(crate) fn note_call_heard(&mut self, event: &str, data: &Value) {
        match event {
            "CALL_CREATE" | "CALL_UPDATE" | "CALL_DELETE" => {
                if let Ok(id) = serde_json::from_value(data["channel_id"].clone()) {
                    self.calls_asked.insert(id);
                }
            }
            // A resumed connection has missed nothing of a call that rings.
            "RESUMED" => {
                let calls = &self.calls;
                self.calls_asked.retain(|id| calls.get(id).is_some_and(|call| !call.ringing.is_empty()));
            }
            "READY" => self.calls_asked.clear(),
            _ => {}
        }
    }

    pub fn in_dm_call(&self, channel_id: Snowflake) -> impl Iterator<Item = Snowflake> + '_ {
        self.voice_states
            .values()
            .filter(move |voice| voice.guild_id.is_none() && voice.channel_id == Some(channel_id))
            .map(|voice| voice.user_id)
    }

    /// What starting a call in `channel_id` comes down to now.
    pub fn start_call(&self, channel_id: Snowflake) -> StartCall {
        let me = self.my_id();
        if self.in_dm_call(channel_id).any(|user| Some(user) != me) {
            return StartCall::Join;
        }
        match self.channels.get(&channel_id) {
            Some(channel) if channel.kind == ChannelType::GroupDm => StartCall::Ask,
            _ => StartCall::Ring,
        }
    }

    /// Who is being rung in a call and has not answered, without you.
    pub fn ringing(&self, channel_id: Snowflake) -> HashSet<Snowflake> {
        let Some(call) = self.calls.get(&channel_id) else {
            return HashSet::new();
        };
        let mut ringing = call.ringing.clone();
        for user in self.in_dm_call(channel_id).chain(self.my_id()) {
            ringing.remove(&user);
        }
        ringing
    }

    /// What `user_id`'s menu offers in this conversation. Only while a call
    /// is going on in it (whether or not you are in it), and only for a
    /// friend: Discord lets nobody else be rung one by one.
    pub fn ring_action(&self, channel_id: Snowflake, user_id: Snowflake) -> Option<RingAction> {
        let channel = self.channels.get(&channel_id).filter(|channel| can_hold_call(channel))?;
        let user = channel.recipients.iter().flatten().find(|user| user.id == user_id)?;
        // The recipient may be a bare copy; what is known of them is better.
        let user = self.users.get(&user_id).unwrap_or(user);
        let friend = self
            .relationships
            .get(&user_id)
            .is_some_and(|relationship| relationship.kind == Relationship::FRIEND);
        if !friend
            || self.my_id() == Some(user_id)
            || user.bot == Some(true)
            || user.system == Some(true)
            || !self.calls.contains_key(&channel_id)
        {
            return None;
        }
        let mut in_call = self.in_dm_call(channel_id).peekable();
        let ringing = self.ringing(channel_id);
        if in_call.peek().is_none() && ringing.is_empty() {
            return None;
        }
        if in_call.any(|user| user == user_id) {
            return None;
        }
        Some(if ringing.contains(&user_id) {
            RingAction::StopRinging
        } else {
            RingAction::Ring
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const DM: Snowflake = Snowflake(40);
    const GROUP: Snowflake = Snowflake(41);
    const FRIEND: Snowflake = Snowflake(2);
    const STRANGER: Snowflake = Snowflake(3);

    fn state() -> State {
        let mut state = State::default();
        state.apply(
            "READY",
            &json!({
                "user": {"id": "1", "username": "me"},
                "users": [
                    {"id": "2", "username": "friend"},
                    {"id": "3", "username": "stranger"},
                    {"id": "4", "username": "robot", "bot": true}
                ],
                "guilds": [],
                "private_channels": [
                    {"id": "40", "type": 1, "recipient_ids": ["2"]},
                    {"id": "41", "type": 3, "recipient_ids": ["2", "3", "4"]}
                ],
                "relationships": [
                    {"id": "2", "type": 1, "user_id": "2"},
                    {"id": "4", "type": 1, "user_id": "4"},
                    {"id": "9", "type": 1, "user_id": "9"}
                ]
            }),
        );
        state.apply(
            "CHANNEL_CREATE",
            &json!({"id": "50", "type": 2, "guild_id": "5", "name": "voice", "position": 0}),
        );
        state
    }

    fn call(state: &mut State, channel: Snowflake, ringing: &[u64], people: &[u64]) {
        let rings: serde_json::Map<String, Value> =
            ringing.iter().map(|id| (id.to_string(), json!({}))).collect();
        let voices: Vec<Value> = people
            .iter()
            .map(|id| json!({"channel_id": channel.to_string(), "user_id": id.to_string()}))
            .collect();
        state.apply(
            "CALL_CREATE",
            &json!({"channel_id": channel.to_string(), "ongoing_rings": rings, "ringing": [], "voice_states": voices}),
        );
    }

    #[test]
    fn only_starting_a_call_in_a_group_asks() {
        let mut state = state();
        assert_eq!(state.start_call(DM), StartCall::Ring);
        assert_eq!(state.start_call(GROUP), StartCall::Ask);
        // Someone else started it, meanwhile or before.
        call(&mut state, GROUP, &[1], &[3]);
        call(&mut state, DM, &[], &[2]);
        assert_eq!(state.start_call(GROUP), StartCall::Join);
        assert_eq!(state.start_call(DM), StartCall::Join);
        state.apply("CALL_DELETE", &json!({"channel_id": "41"}));
        assert_eq!(state.start_call(GROUP), StartCall::Ask);
        // Our own voice state, not yet cleared after hanging up.
        call(&mut state, GROUP, &[], &[1]);
        assert_eq!(state.start_call(GROUP), StartCall::Ask);
    }

    #[test]
    fn friends_out_of_the_call_can_be_rung() {
        let mut state = state();
        assert_eq!(state.ring_action(GROUP, FRIEND), None, "no call yet");
        // Whether or not we are in it.
        for people in [&[1][..], &[3][..]] {
            call(&mut state, GROUP, &[], people);
            assert_eq!(state.ring_action(GROUP, FRIEND), Some(RingAction::Ring));
            state.apply("CALL_DELETE", &json!({"channel_id": "41"}));
        }
        call(&mut state, GROUP, &[], &[1, 2]);
        assert_eq!(state.ring_action(GROUP, FRIEND), None, "in the call");
        state.apply("CALL_DELETE", &json!({"channel_id": "41"}));
        assert_eq!(state.ring_action(GROUP, FRIEND), None, "it ended");
    }

    #[test]
    fn some_people_are_never_rung() {
        let mut state = state();
        call(&mut state, GROUP, &[3], &[1]);
        call(&mut state, Snowflake(50), &[], &[3]);
        for (channel, user, why) in [
            (GROUP, STRANGER, "not a friend"),
            (GROUP, Snowflake(4), "a bot"),
            (GROUP, Snowflake(1), "yourself"),
            (GROUP, Snowflake(9), "not in the group"),
            (DM, FRIEND, "no call in that DM"),
            (Snowflake(50), FRIEND, "a server"),
        ] {
            assert_eq!(state.ring_action(channel, user), None, "{why}");
        }
    }

    #[test]
    fn ringing_follows_the_call() {
        let mut state = state();
        call(&mut state, GROUP, &[1, 2, 3], &[1]);
        assert_eq!(state.ringing(GROUP), HashSet::from([FRIEND, STRANGER]));
        assert_eq!(state.ring_action(GROUP, FRIEND), Some(RingAction::StopRinging));
        // Declined.
        state.apply("CALL_UPDATE", &json!({"channel_id": "41", "ongoing_rings": {"3": {}}}));
        assert_eq!(state.ringing(GROUP), HashSet::from([STRANGER]));
        assert_eq!(state.ring_action(GROUP, FRIEND), Some(RingAction::Ring));
        // Answered: out of it before the next CALL_UPDATE says so.
        state.apply("VOICE_STATE_UPDATE", &json!({"channel_id": "41", "user_id": "3"}));
        assert!(state.ringing(GROUP).is_empty());
        // Signed in again: rings from before are over.
        state.apply("CALL_UPDATE", &json!({"channel_id": "41", "ongoing_rings": {"2": {}}}));
        state.apply("READY", &json!({"user": {"id": "1", "username": "me"}}));
        assert!(state.ringing(GROUP).is_empty());
    }

    #[test]
    fn a_dm_is_asked_for_its_call_once() {
        let mut state = state();
        assert!(state.ask_for_call(DM));
        assert!(!state.ask_for_call(DM), "opened again");
        // Nobody asked, but it rings: opening it must not ask.
        call(&mut state, GROUP, &[1], &[2]);
        assert!(!state.ask_for_call(GROUP));
        state.apply("RESUMED", &json!({}));
        assert!(!state.ask_for_call(GROUP), "still ringing");
        assert!(state.ask_for_call(DM));
        state.apply("CALL_DELETE", &json!({"channel_id": "41"}));
        assert!(!state.ask_for_call(GROUP), "known to be over");
        state.apply("READY", &json!({"user": {"id": "1", "username": "me"}, "guilds": []}));
        assert!(state.ask_for_call(GROUP) && state.ask_for_call(DM));
    }

    #[test]
    fn both_shapes_of_ringing_are_read() {
        let both = json!({"ongoing_rings": {"2": {}}, "ringing": ["3"]});
        assert_eq!(ringing_in(&both), HashSet::from([FRIEND]));
        assert_eq!(ringing_in(&json!({"ringing": ["3"]})), HashSet::from([STRANGER]));
        assert!(ringing_in(&json!({})).is_empty());
    }
}
