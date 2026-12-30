//! When people were last seen here.
//!
//! Discord does not say when someone was last online, only their status as
//! it changes. So this is what this client saw: the end of their last time
//! online, or a later message of theirs (someone "invisible" writes too).
//! Whoever was online while the app was closed was not seen then.

use std::collections::HashMap;

use kc_core::Snowflake;

use crate::{Message, State};

/// People kept, most recent first.
const KEPT: usize = 5000;

/// The start of 2015, when Discord began: a time before it is none (its
/// status updates may say 0, which read "57 years ago").
const EARLIEST: u64 = 1_420_070_400_000;

/// Unix milliseconds by person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastSeen {
    seen: HashMap<Snowflake, u64>,
    changed: bool,
}

impl LastSeen {
    pub fn new(seen: HashMap<Snowflake, u64>) -> Self {
        Self { seen, changed: false }
    }

    pub fn note(&mut self, user: Snowflake, at: u64) {
        if at < EARLIEST {
            return;
        }
        let seen = self.seen.entry(user).or_default();
        if at > *seen {
            *seen = at;
            self.changed = true;
        }
    }

    pub fn get(&self, user: Snowflake) -> Option<u64> {
        self.seen.get(&user).copied()
    }

    pub fn all(&self) -> &HashMap<Snowflake, u64> {
        &self.seen
    }

    /// Whether something was noted since the last time this was asked.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Lets go of those seen longest ago once there are many.
    pub fn trim(&mut self) {
        if self.seen.len() > KEPT {
            let mut times: Vec<u64> = self.seen.values().copied().collect();
            times.sort_unstable_by(|a, b| b.cmp(a));
            let oldest = times[KEPT - 1];
            self.seen.retain(|_, at| *at >= oldest);
        }
    }
}

impl State {
    /// Someone's status is about to change to `now`.
    pub(crate) fn presence_changes(&mut self, user: Snowflake, now: &str, at: Option<u64>) {
        let was_on = self.presences.get(&user).is_some_and(|presence| presence.status() != "offline");
        if was_on && now == "offline" {
            self.last_seen.note(user, at.filter(|at| *at >= EARLIEST).unwrap_or_else(crate::time::unix_millis_now));
        }
    }

    pub(crate) fn wrote(&mut self, message: &Message) {
        if message.webhook_id.is_none() {
            self.last_seen.note(message.author.id, message.id.timestamp());
        }
    }

    /// Friends and people with a DM who are online now were seen now: for
    /// when the app closes or the connection is lost, and nobody tells when
    /// they go.
    pub fn note_online(&mut self, at: u64) {
        let known: Vec<Snowflake> = self
            .relationships
            .keys()
            .copied()
            .chain(self.channels.values().filter_map(|channel| Some(channel.dm_recipient()?.id)))
            .filter(|user| self.presences.get(user).is_some_and(|presence| presence.status() != "offline"))
            .collect();
        for user in known {
            self.last_seen.note(user, at);
        }
    }

    /// When someone who is offline was last seen, in Unix milliseconds.
    /// `None` for who is online, for the account itself, or never seen.
    pub fn last_seen(&self, user: Snowflake) -> Option<u64> {
        if self.my_id() == Some(user) || self.dot_status(user) != "offline" {
            return None;
        }
        self.last_seen.get(user)
    }
}

/// How long ago, in words: "Last seen 5 minutes ago".
pub fn last_seen_words(at: u64, now: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    let some = |count: u64, unit: &str| format!("Last seen {count} {unit}{} ago", if count == 1 { "" } else { "s" });
    match minutes {
        0 => "Last seen just now".to_owned(),
        1..60 => some(minutes, "minute"),
        60..1440 => some(minutes / 60, "hour"),
        1440..43_200 => some(minutes / 1440, "day"),
        43_200..525_600 => some(minutes / 43_200, "month"),
        _ => some(minutes / 525_600, "year"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use serde_json::json;

    fn presence(status: &str, at: u64) -> serde_json::Value {
        json!({"user": {"id": "2"}, "status": status, "activities": [], "client_status": {}, "processed_at_timestamp": EARLIEST + at})
    }

    #[test]
    fn going_offline_is_noted_and_online_shows_nothing() {
        let store = Store::new();
        let seen = |store: &Store| store.read(|state| state.last_seen(Snowflake(2)));
        store.apply("PRESENCE_UPDATE", &presence("offline", 500));
        assert_eq!(seen(&store), None, "never online here");
        store.apply("PRESENCE_UPDATE", &presence("online", 1000));
        store.apply("PRESENCE_UPDATE", &presence("idle", 2000));
        assert_eq!(seen(&store), None, "still there");
        store.apply("PRESENCE_UPDATE", &presence("offline", 3000));
        store.apply("PRESENCE_UPDATE", &presence("offline", 9000));
        assert_eq!(seen(&store), Some(EARLIEST + 3000));
    }

    #[test]
    fn a_time_of_zero_is_now() {
        let store = Store::new();
        let update = |status: &str| json!({"user": {"id": "2"}, "status": status, "activities": [], "client_status": {}, "processed_at_timestamp": 0});
        store.apply("PRESENCE_UPDATE", &update("online"));
        store.apply("PRESENCE_UPDATE", &update("offline"));
        let seen = store.read(|state| state.last_seen(Snowflake(2))).unwrap();
        assert!(crate::time::unix_millis_now() - seen < 60_000);
        // One kept by an older version is not taken over.
        store.write(|state| state.last_seen.note(Snowflake(3), 0));
        assert_eq!(store.read(|state| state.last_seen(Snowflake(3))), None);
    }

    #[test]
    fn a_message_from_someone_invisible_counts_and_the_latest_wins() {
        let store = Store::new();
        let message = |id: u64| json!({"id": id.to_string(), "channel_id": "10", "content": "x", "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-01T00:00:00+00:00"});
        store.apply("MESSAGE_CREATE", &message(9 << 40));
        let late = store.read(|state| state.last_seen(Snowflake(2))).unwrap();
        assert_eq!(late, Snowflake(9 << 40).timestamp());
        store.apply("MESSAGE_CREATE", &message(5 << 40));
        assert_eq!(store.read(|state| state.last_seen(Snowflake(2))), Some(late));
    }

    #[test]
    fn friends_online_when_the_app_closes_were_seen_then() {
        let store = Store::new();
        store.apply("RELATIONSHIP_ADD", &json!({"id": "2", "type": 1, "user": {"id": "2", "username": "ada"}}));
        store.apply("PRESENCE_UPDATE", &presence("dnd", 1000));
        store.write(|state| state.note_online(EARLIEST + 7000));
        assert_eq!(store.read(|state| state.last_seen.get(Snowflake(2))), Some(EARLIEST + 7000));
        assert!(store.write(|state| state.last_seen.take_changed()) && !store.write(|state| state.last_seen.take_changed()));
    }

    #[test]
    fn the_oldest_go_first() {
        let mut seen = LastSeen::new((1..=KEPT as u64 + 10).map(|n| (Snowflake(n), n)).collect());
        seen.trim();
        assert_eq!((seen.all().len(), seen.get(Snowflake(10)), seen.get(Snowflake(11))), (KEPT, None, Some(11)));
    }

    #[test]
    fn it_reads_as_people_say_it() {
        let said = |minutes: u64| last_seen_words(0, minutes * 60_000);
        assert_eq!(said(0), "Last seen just now");
        assert_eq!(said(1), "Last seen 1 minute ago");
        assert_eq!(said(125), "Last seen 2 hours ago");
        assert_eq!(said(1440), "Last seen 1 day ago");
        assert_eq!(said(70 * 1440), "Last seen 2 months ago");
        assert_eq!(last_seen_words(5, 0), "Last seen just now", "clocks differ");
    }
}
