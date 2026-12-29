//! `PreloadedUserSettings.privacy` (field 8): who may write to you, see what
//! you play and send you friend requests, by default and per server.
//!
//! The web client changes any of it by sending the whole message back
//! (`updateAsync("privacy")` → `PATCH /users/@me/settings-proto/1`), so all of
//! it is kept as Discord sent it, what Kubecord does not know included, and
//! only the field changed is written anew. Field numbers and what each means
//! are from the web client's own code (its settings pages of 2026-12).

use kc_core::Snowflake;

use crate::settings_proto::{Piece, message_base64, pieces, put_bytes, put_tag, put_varint_field, varint_at, wrapped_flag};

/// The settings, field by field in Discord's own bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivacySettings {
    fields: Vec<Piece>,
}

/// Something that is allowed or not in each server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InServer {
    /// Its members may send you direct messages.
    Messages,
    /// Those from members you may not know wait in Message Requests.
    FilterRequests,
    /// Its members see what you play.
    Activity,
    /// Its members may join what you play.
    Joining,
}

impl InServer {
    pub const ALL: [Self; 4] = [Self::Messages, Self::FilterRequests, Self::Activity, Self::Joining];

    /// The field with the servers where it is *not* so.
    fn field(self) -> u64 {
        match self {
            Self::Messages => 3,
            Self::Activity => 13,
            Self::Joining => 15,
            Self::FilterRequests => 16,
        }
    }
}

/// Who sees your activity in servers you join
/// (`default_guilds_activity_restricted_v2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareActivity {
    /// Never chosen: Discord decides, by region.
    Unset,
    Everywhere,
    /// Not in servers of more than 200.
    SmallServers,
    Nowhere,
}

impl ShareActivity {
    /// Members a server may have for [`Self::SmallServers`].
    pub const SMALL: u64 = 200;

    fn number(self) -> u64 {
        match self {
            Self::Unset => 0,
            Self::Everywhere => 1,
            Self::SmallServers => 2,
            Self::Nowhere => 3,
        }
    }
}

const FRIENDS_JOIN: u64 = 1;
const VOICE_CHANNEL_JOINS: u64 = 2;
const NO_MESSAGES: u64 = 4;
const FRIEND_SOURCES: u64 = 11;
const NO_REQUESTS: u64 = 17;
const NO_MESSAGES_V2: u64 = 27;
const ACTIVITY: u64 = 29;

/// Who may send you friend requests: bits of `friend_source_flags`.
pub mod friend_source {
    pub const FRIENDS_OF_FRIENDS: u64 = 2;
    pub const SERVER_MEMBERS: u64 = 4;
    pub const ANYONE: u64 = 8;
    /// Everyone, which is also what no choice means.
    pub const ALL: u64 = FRIENDS_OF_FRIENDS | SERVER_MEMBERS | ANYONE;
}

impl PrivacySettings {
    pub fn decode(bytes: &[u8]) -> Self {
        Self { fields: pieces(bytes) }
    }

    pub fn encode(&self) -> Vec<u8> {
        self.fields.iter().flat_map(|piece| piece.bytes.iter().copied()).collect()
    }

    /// The `settings` of `PATCH /users/@me/settings-proto/1`.
    pub fn to_settings_base64(&self) -> String {
        message_base64(crate::settings_proto::PRIVACY, &self.encode())
    }

    fn last(&self, number: u64) -> Option<&Piece> {
        self.fields.iter().rev().find(|piece| piece.number == number)
    }

    /// Puts `bytes`, a whole field with its tag, in place of what was there;
    /// fields stay in order of their numbers, as the web client writes them.
    fn put(&mut self, number: u64, bytes: Vec<u8>) {
        self.fields.retain(|piece| piece.number != number);
        if !bytes.is_empty() {
            let at = self.fields.iter().position(|piece| piece.number > number).unwrap_or(self.fields.len());
            self.fields.insert(at, Piece { number, bytes });
        }
    }

    fn flag(&self, number: u64) -> Option<bool> {
        self.last(number).and_then(|piece| wrapped_flag(piece.body()))
    }

    fn put_flag(&mut self, number: u64, on: bool) {
        let mut inner = Vec::new();
        if on {
            put_varint_field(&mut inner, 1, 1);
        }
        let mut field = Vec::new();
        put_bytes(&mut field, number, &inner);
        self.put(number, field);
    }

    fn servers(&self, number: u64) -> Vec<Snowflake> {
        // One field with all of them, or one each.
        self.fields
            .iter()
            .filter(|piece| piece.number == number)
            .flat_map(|piece| piece.body().chunks_exact(8))
            .map(|id| Snowflake(u64::from_le_bytes(id.try_into().expect("8 bytes"))))
            .collect()
    }

    fn put_servers(&mut self, number: u64, servers: &[Snowflake]) {
        let mut field = Vec::new();
        if !servers.is_empty() {
            let ids: Vec<u8> = servers.iter().flat_map(|id| id.get().to_le_bytes()).collect();
            put_bytes(&mut field, number, &ids);
        }
        self.put(number, field);
    }

    /// Whether it is so in `server`. Without direct messages there are no
    /// message requests either.
    pub fn allows(&self, what: InServer, server: Snowflake) -> bool {
        !self.servers(what.field()).contains(&server)
    }

    pub fn allow(&mut self, what: InServer, server: Snowflake, on: bool) {
        let mut servers = self.servers(what.field());
        servers.retain(|id| *id != server);
        if !on {
            servers.push(server);
        }
        self.put_servers(what.field(), &servers);
    }

    /// Makes it so in none of `servers`, and in every other one.
    pub fn deny_in(&mut self, what: InServer, servers: &[Snowflake]) {
        self.put_servers(what.field(), servers);
    }

    /// Members of servers you join from now on may write to you.
    pub fn messages_by_default(&self) -> bool {
        let old = || {
            self.last(NO_MESSAGES).and_then(|piece| varint_at(piece.body())).is_some_and(|value| value != 0)
        };
        !self.flag(NO_MESSAGES_V2).unwrap_or_else(old)
    }

    pub fn set_messages_by_default(&mut self, on: bool) {
        self.put_flag(NO_MESSAGES_V2, !on);
    }

    pub fn filter_requests_by_default(&self) -> bool {
        !self.flag(NO_REQUESTS).unwrap_or(false)
    }

    pub fn set_filter_requests_by_default(&mut self, on: bool) {
        self.put_flag(NO_REQUESTS, !on);
    }

    pub fn activity_by_default(&self) -> ShareActivity {
        match self.last(ACTIVITY).and_then(|piece| varint_at(piece.body())) {
            Some(1) => ShareActivity::Everywhere,
            Some(2) => ShareActivity::SmallServers,
            Some(3) => ShareActivity::Nowhere,
            _ => ShareActivity::Unset,
        }
    }

    pub fn set_activity_by_default(&mut self, share: ShareActivity) {
        let mut field = Vec::new();
        if share != ShareActivity::Unset {
            put_tag(&mut field, ACTIVITY, 0);
            crate::settings_proto::put_varint(&mut field, share.number());
        }
        self.put(ACTIVITY, field);
    }

    pub fn friends_may_join(&self) -> bool {
        self.flag(FRIENDS_JOIN).unwrap_or(true)
    }

    pub fn set_friends_may_join(&mut self, on: bool) {
        self.put_flag(FRIENDS_JOIN, on);
    }

    pub fn voice_channel_may_join(&self) -> bool {
        self.flag(VOICE_CHANNEL_JOINS).unwrap_or(true)
    }

    pub fn set_voice_channel_may_join(&mut self, on: bool) {
        self.put_flag(VOICE_CHANNEL_JOINS, on);
    }

    /// Whether friend requests may come from `source` ([`friend_source`]).
    pub fn friend_requests_from(&self, source: u64) -> bool {
        let flags = self.friend_sources();
        flags & friend_source::ALL == friend_source::ALL || flags & source != 0 && source != friend_source::ANYONE
    }

    fn friend_sources(&self) -> u64 {
        let Some(piece) = self.last(FRIEND_SOURCES) else { return friend_source::ALL };
        // `UInt32Value`: an empty one is 0.
        match piece.body() {
            [] => 0,
            [_, value @ ..] => varint_at(value).unwrap_or(0),
        }
    }

    /// As the web client's switches do: anyone turns the others on, and one
    /// of the others off is not anyone any more.
    pub fn set_friend_requests_from(&mut self, source: u64, on: bool) {
        let flags = match (source, on) {
            (friend_source::ANYONE, true) => friend_source::ALL,
            (friend_source::ANYONE, false) => friend_source::ALL & !friend_source::ANYONE,
            (_, true) => self.friend_sources() | source,
            (_, false) => self.friend_sources() & !source & !friend_source::ANYONE,
        };
        let mut inner = Vec::new();
        if flags != 0 {
            put_varint_field(&mut inner, 1, flags);
        }
        let mut field = Vec::new();
        put_bytes(&mut field, FRIEND_SOURCES, &inner);
        self.put(FRIEND_SOURCES, field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_known_stays_as_it_was() {
        // Fields 7 (true), 32 (2) and 99 ("hi").
        let sent = [0x38, 1, 0x80, 0x02, 2, 0x9a, 0x06, 2, b'h', b'i'];
        let mut privacy = PrivacySettings::decode(&sent);
        assert_eq!(privacy.encode(), sent);
        privacy.allow(InServer::Messages, Snowflake(5), false);
        privacy.allow(InServer::Messages, Snowflake(6), false);
        let bytes = privacy.encode();
        assert_eq!(bytes[..2], [0x1a, 16], "field 3, both ids in one");
        assert_eq!(bytes[18..], sent);
        privacy.allow(InServer::Messages, Snowflake(5), true);
        privacy.allow(InServer::Messages, Snowflake(6), true);
        assert_eq!(privacy.encode(), sent);
    }

    #[test]
    fn each_server_is_its_own() {
        let mut privacy = PrivacySettings::default();
        for what in InServer::ALL {
            assert!(privacy.allows(what, Snowflake(1)));
            privacy.allow(what, Snowflake(1), false);
            assert!(!privacy.allows(what, Snowflake(1)) && privacy.allows(what, Snowflake(2)));
        }
        let numbers: Vec<u64> = privacy.fields.iter().map(|piece| piece.number).collect();
        assert_eq!(numbers, [3, 13, 15, 16]);
        privacy.deny_in(InServer::Messages, &[Snowflake(2), Snowflake(3)]);
        assert!(privacy.allows(InServer::Messages, Snowflake(1)));
        assert_eq!(PrivacySettings::decode(&privacy.encode()), privacy);
    }

    #[test]
    fn ids_sent_one_by_one_are_read_too() {
        let mut sent = vec![0x19];
        sent.extend(7u64.to_le_bytes());
        sent.push(0x19);
        sent.extend(8u64.to_le_bytes());
        let privacy = PrivacySettings::decode(&sent);
        assert_eq!(privacy.servers(3), [Snowflake(7), Snowflake(8)]);
    }

    #[test]
    fn defaults_are_the_web_clients() {
        let mut privacy = PrivacySettings::default();
        assert!(privacy.messages_by_default() && privacy.filter_requests_by_default());
        assert!(privacy.friends_may_join() && privacy.voice_channel_may_join());
        assert_eq!(privacy.activity_by_default(), ShareActivity::Unset);
        // The old field counts until the new one is there.
        privacy = PrivacySettings::decode(&[0x20, 1]);
        assert!(!privacy.messages_by_default());
        privacy.set_messages_by_default(true);
        assert!(privacy.messages_by_default());
        assert_eq!(privacy.encode(), [0x20, 1, 0xda, 0x01, 0]);
        privacy.set_messages_by_default(false);
        assert_eq!(privacy.encode(), [0x20, 1, 0xda, 0x01, 2, 8, 1]);
        for share in [ShareActivity::Everywhere, ShareActivity::SmallServers, ShareActivity::Nowhere] {
            privacy.set_activity_by_default(share);
            assert_eq!(privacy.activity_by_default(), share);
        }
    }

    #[test]
    fn friend_requests_from_anyone_are_from_all() {
        use friend_source::*;
        let mut privacy = PrivacySettings::default();
        let from = |privacy: &PrivacySettings| [ANYONE, FRIENDS_OF_FRIENDS, SERVER_MEMBERS].map(|source| privacy.friend_requests_from(source));
        assert_eq!(from(&privacy), [true, true, true]);
        privacy.set_friend_requests_from(SERVER_MEMBERS, false);
        assert_eq!(from(&privacy), [false, true, false]);
        privacy.set_friend_requests_from(FRIENDS_OF_FRIENDS, false);
        assert_eq!(from(&privacy), [false, false, false]);
        assert_eq!(privacy.encode(), [0x5a, 0]);
        privacy.set_friend_requests_from(ANYONE, true);
        assert_eq!(from(&privacy), [true, true, true]);
        privacy.set_friend_requests_from(ANYONE, false);
        assert_eq!(from(&privacy), [false, true, true]);
    }
}
