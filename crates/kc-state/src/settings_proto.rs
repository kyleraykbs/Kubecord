//! The parts of the `PreloadedUserSettings` protobuf the sidebar needs.
//!
//! With the USER_SETTINGS_PROTO capability (which the web client sends),
//! READY carries the account's settings as `user_settings_proto` (base64)
//! instead of the old JSON `user_settings`, and changes arrive as
//! USER_SETTINGS_PROTO_UPDATE. Field numbers are from the web client's
//! bundle (`discord_protos.discord_users.v1.PreloadedUserSettings`).

use base64::Engine;
use kc_core::Snowflake;

use crate::settings::{CustomStatus, GuildFolder};

/// `PreloadedUserSettings.inbox` (`InboxSettings`).
const INBOX: u64 = 2;
/// `PreloadedUserSettings.status` (`StatusSettings`).
const STATUS: u64 = 11;
/// `PrivacySettings`: see [`crate::privacy`].
pub(crate) const PRIVACY: u64 = 8;
/// `PreloadedUserSettings.guild_folders` (`GuildFolders`).
const GUILD_FOLDERS: u64 = 14;

/// What one settings proto says. A field is `None` when the proto does not
/// carry it (in a partial update: it did not change).
#[derive(Debug, Default, PartialEq)]
pub struct ProtoSettings {
    /// Whole, as the web client sends and gets it.
    pub privacy: Option<crate::privacy::PrivacySettings>,
    pub status: Option<String>,
    /// `Some(None)`: the custom status was cleared (or has expired).
    pub custom_status: Option<Option<CustomStatus>>,
    pub guild_folders: Option<Vec<GuildFolder>>,
    /// The whole `StatusSettings` message as Discord sent it, every field
    /// kept, so a status change can send it back whole.
    pub status_settings: Option<StatusSettings>,
    /// `InboxSettings.current_tab`: the inbox tab last open.
    pub inbox_tab: Option<InboxTab>,
}

/// `InboxSettings.current_tab`: which inbox tab is open. The values the web
/// client sends (capture `07-search`: 7 while on its scheduled messages, then
/// 1 on Mentions); Kubecord has Mentions and Unreads, and keeps any other
/// value it reads so as not to lose it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxTab {
    Mentions,
    Unreads,
    Other(u64),
}

impl InboxTab {
    pub fn number(self) -> u64 {
        match self {
            Self::Mentions => 1,
            Self::Unreads => 2,
            Self::Other(number) => number,
        }
    }

    pub fn from_number(number: u64) -> Self {
        match number {
            1 => Self::Mentions,
            2 => Self::Unreads,
            other => Self::Other(other),
        }
    }

    /// The `settings` value of `PATCH /users/@me/settings-proto/1` that
    /// switches to this tab, as the web client sends it: only `inbox`, with
    /// the tab and `viewed_tutorial: true` (`EgQIARAB` for Mentions).
    pub fn to_settings_base64(self) -> String {
        let mut inbox = Vec::new();
        put_varint_field(&mut inbox, 1, self.number());
        put_varint_field(&mut inbox, 2, 1);
        let mut settings = Vec::new();
        put_bytes(&mut settings, INBOX, &inbox);
        base64::engine::general_purpose::STANDARD.encode(settings)
    }
}

/// `PreloadedUserSettings.status` (field 11), every field of it. The web
/// client changes the status and the custom status by sending this whole
/// message back (`PATCH /users/@me/settings-proto/1`, capture
/// `08-profile-settings`), echoing what it does not change, so Kubecord
/// keeps all of it: `show_current_game` and the creation times too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusSettings {
    /// 1: `StringValue status` (`online`, `idle`, `dnd`, `invisible`).
    pub status: Option<String>,
    /// 2: the custom status; absent when there is none.
    pub custom_status: Option<CustomStatusProto>,
    /// 3: `BoolValue show_current_game`, echoed as Discord sent it (`None`:
    /// not sent).
    pub show_current_game: Option<bool>,
    /// 4: `fixed64 status_expires_at_ms`, for a status set for a while
    /// (0: none).
    pub status_expires_at_ms: u64,
    /// 5: `UInt64Value status_created_at_ms`: when the status was last
    /// changed.
    pub status_created_at_ms: Option<u64>,
}

/// `CustomStatus` inside [`StatusSettings`]. Empty text and zero ids are
/// absent, as proto3 leaves them out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomStatusProto {
    /// 1: `string text`.
    pub text: String,
    /// 2: `fixed64 emoji_id` (a server emoji).
    pub emoji_id: u64,
    /// 3: `string emoji_name`.
    pub emoji_name: String,
    /// 4: `fixed64 expires_at_ms` (0: never).
    pub expires_at_ms: u64,
    /// 5: `fixed64 created_at_ms`: when it was set.
    pub created_at_ms: u64,
}

impl CustomStatusProto {
    fn decode(bytes: &[u8]) -> Self {
        let mut custom = Self::default();
        for (number, field) in fields(bytes) {
            match (number, field) {
                (1, Field::Bytes(raw)) => custom.text = string(raw).unwrap_or_default(),
                (2, Field::Fixed64(id)) => custom.emoji_id = id,
                (3, Field::Bytes(raw)) => custom.emoji_name = string(raw).unwrap_or_default(),
                (4, Field::Fixed64(at)) => custom.expires_at_ms = at,
                (5, Field::Fixed64(at)) => custom.created_at_ms = at,
                _ => {}
            }
        }
        custom
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.text.is_empty() {
            put_bytes(&mut out, 1, self.text.as_bytes());
        }
        if self.emoji_id != 0 {
            put_fixed64(&mut out, 2, self.emoji_id);
        }
        if !self.emoji_name.is_empty() {
            put_bytes(&mut out, 3, self.emoji_name.as_bytes());
        }
        if self.expires_at_ms != 0 {
            put_fixed64(&mut out, 4, self.expires_at_ms);
        }
        if self.created_at_ms != 0 {
            put_fixed64(&mut out, 5, self.created_at_ms);
        }
        out
    }

    /// Whether it has run out by `now_ms`.
    pub fn expired(&self, now_ms: u64) -> bool {
        self.expires_at_ms != 0 && self.expires_at_ms <= now_ms
    }
}

impl StatusSettings {
    /// Reads a `StatusSettings` message.
    pub fn decode(bytes: &[u8]) -> Self {
        let mut settings = Self::default();
        for (number, field) in fields(bytes) {
            match (number, field) {
                (1, Field::Bytes(raw)) => settings.status = wrapped_string(raw),
                (2, Field::Bytes(raw)) => {
                    settings.custom_status = Some(CustomStatusProto::decode(raw));
                }
                (3, Field::Bytes(raw)) => {
                    settings.show_current_game = Some(matches!(wrapped(raw), Some(Field::Varint(v)) if v != 0));
                }
                (4, Field::Fixed64(at)) => settings.status_expires_at_ms = at,
                (5, Field::Bytes(raw)) => settings.status_created_at_ms = wrapped_number(raw),
                _ => {}
            }
        }
        settings
    }

    /// Applies a partial update's `StatusSettings`: what it carries
    /// replaces what was kept (protobuf's merge).
    pub fn merge(&mut self, update: StatusSettings) {
        if update.status.is_some() {
            self.status = update.status;
        }
        if update.custom_status.is_some() {
            self.custom_status = update.custom_status;
        }
        if update.show_current_game.is_some() {
            self.show_current_game = update.show_current_game;
        }
        if update.status_expires_at_ms != 0 {
            self.status_expires_at_ms = update.status_expires_at_ms;
        }
        if update.status_created_at_ms.is_some() {
            self.status_created_at_ms = update.status_created_at_ms;
        }
    }

    /// The message's bytes, fields in ascending order as the web client
    /// writes them.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(status) = &self.status {
            let mut wrapper = Vec::new();
            if !status.is_empty() {
                put_bytes(&mut wrapper, 1, status.as_bytes());
            }
            put_bytes(&mut out, 1, &wrapper);
        }
        if let Some(custom) = &self.custom_status {
            put_bytes(&mut out, 2, &custom.encode());
        }
        if let Some(show) = self.show_current_game {
            let mut wrapper = Vec::new();
            if show {
                put_varint_field(&mut wrapper, 1, 1);
            }
            put_bytes(&mut out, 3, &wrapper);
        }
        if self.status_expires_at_ms != 0 {
            put_fixed64(&mut out, 4, self.status_expires_at_ms);
        }
        if let Some(created) = self.status_created_at_ms {
            let mut wrapper = Vec::new();
            if created != 0 {
                put_varint_field(&mut wrapper, 1, created);
            }
            put_bytes(&mut out, 5, &wrapper);
        }
        out
    }

    /// A `PreloadedUserSettings` carrying only this message (field 11), in
    /// base64: the `settings` of `PATCH /users/@me/settings-proto/1`.
    pub fn to_settings_base64(&self) -> String {
        let mut settings = Vec::new();
        put_bytes(&mut settings, STATUS, &self.encode());
        base64::engine::general_purpose::STANDARD.encode(settings)
    }

    /// The settings with the status changed to `status` (for a while, when
    /// `expires_at_ms` is given). The creation time moves to `now_ms` only
    /// when the status itself changes; everything else is echoed, as the
    /// web client does (capture `08-profile-settings`). A custom status that
    /// has run out is dropped.
    pub fn with_status(&self, status: &str, expires_at_ms: Option<u64>, now_ms: u64) -> Self {
        let mut next = self.clone();
        if next.status.as_deref() != Some(status) {
            next.status = Some(status.to_owned());
            next.status_created_at_ms = Some(now_ms);
        }
        next.status_expires_at_ms = expires_at_ms.unwrap_or(0);
        if next.custom_status.as_ref().is_some_and(|custom| custom.expired(now_ms)) {
            next.custom_status = None;
        }
        next
    }

    /// The settings with the custom status set (made at `now_ms`) or, with
    /// `None`, cleared (left out). The status is echoed.
    pub fn with_custom_status(&self, custom: Option<CustomStatusProto>, now_ms: u64) -> Self {
        let mut next = self.clone();
        next.custom_status = custom.map(|mut custom| {
            custom.created_at_ms = now_ms;
            custom
        });
        if next.status_expires_at_ms != 0 && next.status_expires_at_ms <= now_ms {
            next.status_expires_at_ms = 0;
        }
        next
    }
}

/// How often something was used, as Discord's `FrecencyItem` records it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrecencyUse {
    /// Times used, ever.
    pub total: u32,
    /// When it was used lately, in milliseconds since the epoch.
    pub recent: Vec<u64>,
}

/// `FrecencyUserSettings.guild_and_channel_frecency` (field 12 of the
/// settings from `GET /users/@me/settings-proto/2`): how often each server
/// and channel was opened, on any of the account's clients, keyed by id.
pub fn guild_and_channel_frecency(base64: &str) -> std::collections::HashMap<Snowflake, FrecencyUse> {
    let mut uses = std::collections::HashMap::new();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(base64.trim()) else {
        return uses;
    };
    for (number, field) in fields(&bytes) {
        let (12, Field::Bytes(frecency)) = (number, field) else {
            continue;
        };
        // `map<fixed64, FrecencyItem> guild_and_channels = 1`.
        for (number, field) in fields(frecency) {
            let (1, Field::Bytes(entry)) = (number, field) else {
                continue;
            };
            let mut key = None;
            let mut item = FrecencyUse::default();
            for (number, field) in fields(entry) {
                match (number, field) {
                    (1, Field::Fixed64(id)) => key = Some(Snowflake(id)),
                    (2, Field::Bytes(value)) => {
                        for (number, field) in fields(value) {
                            match (number, field) {
                                (1, Field::Varint(total)) => item.total = total as u32,
                                (2, Field::Varint(at)) => item.recent.push(at),
                                (2, Field::Bytes(packed)) => {
                                    let mut pos = 0;
                                    while let Some(at) = varint(packed, &mut pos) {
                                        item.recent.push(at);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(key) = key {
                uses.insert(key, item);
            }
        }
    }
    uses
}

/// The `settings` value of `PATCH /users/@me/settings-proto/1` that saves
/// the server list, as the web client writes it after a drag
/// (`updateAsync("guildFolders")`): `GuildFolders.folders` only, one entry
/// per rail item. A server on its own is an entry with just its id; a
/// folder carries its id, and its colour and name when it has them.
pub fn guild_folders_to_settings_base64(folders: &[GuildFolder]) -> String {
    let mut list = Vec::new();
    for folder in folders {
        let mut entry = Vec::new();
        if !folder.guild_ids.is_empty() {
            let ids: Vec<u8> = folder
                .guild_ids
                .iter()
                .flat_map(|id| id.get().to_le_bytes())
                .collect();
            put_bytes(&mut entry, 1, &ids);
        }
        if let Some(id) = folder.id {
            let mut wrapper = Vec::new();
            if id != 0 {
                put_varint_field(&mut wrapper, 1, id as u64);
            }
            put_bytes(&mut entry, 2, &wrapper);
        }
        if let Some(name) = folder.name.as_deref().filter(|name| !name.is_empty()) {
            let mut wrapper = Vec::new();
            put_bytes(&mut wrapper, 1, name.as_bytes());
            put_bytes(&mut entry, 3, &wrapper);
        }
        if let Some(color) = folder.color {
            let mut wrapper = Vec::new();
            if color != 0 {
                put_varint_field(&mut wrapper, 1, u64::from(color));
            }
            put_bytes(&mut entry, 4, &wrapper);
        }
        put_bytes(&mut list, 1, &entry);
    }
    let mut settings = Vec::new();
    put_bytes(&mut settings, GUILD_FOLDERS, &list);
    base64::engine::general_purpose::STANDARD.encode(settings)
}

pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub(crate) fn put_varint_field(out: &mut Vec<u8>, number: u64, value: u64) {
    put_varint(out, number << 3);
    put_varint(out, value);
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
    put_varint(out, (number << 3) | 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn put_fixed64(out: &mut Vec<u8>, number: u64, value: u64) {
    put_varint(out, (number << 3) | 1);
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn put_tag(out: &mut Vec<u8>, number: u64, wire: u64) {
    put_varint(out, (number << 3) | wire);
}

/// The `settings` of a `PATCH` that carries `body` alone, as field `number`.
pub(crate) fn message_base64(number: u64, body: &[u8]) -> String {
    let mut settings = Vec::new();
    put_bytes(&mut settings, number, body);
    base64::engine::general_purpose::STANDARD.encode(settings)
}

/// One field of a message as it was sent, its tag included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) number: u64,
    pub(crate) bytes: Vec<u8>,
}

impl Piece {
    /// The value: without the tag, nor the length of a message or list.
    pub(crate) fn body(&self) -> &[u8] {
        let mut pos = 0;
        let tag = varint(&self.bytes, &mut pos).unwrap_or(0);
        if tag & 7 == 2 {
            varint(&self.bytes, &mut pos);
        }
        self.bytes.get(pos..).unwrap_or_default()
    }
}

/// Splits a message into its fields, each as it was sent.
pub(crate) fn pieces(bytes: &[u8]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let start = pos;
        let Some(tag) = varint(bytes, &mut pos) else { break };
        let end = match tag & 7 {
            0 => varint(bytes, &mut pos).map(|_| pos),
            1 => pos.checked_add(8),
            2 => varint(bytes, &mut pos).and_then(|length| pos.checked_add(usize::try_from(length).ok()?)),
            5 => pos.checked_add(4),
            _ => None,
        };
        let Some(piece) = end.and_then(|end| bytes.get(start..end)) else { break };
        pos = start + piece.len();
        pieces.push(Piece { number: tag >> 3, bytes: piece.to_vec() });
    }
    pieces
}

/// The number `bytes` begin with.
pub(crate) fn varint_at(bytes: &[u8]) -> Option<u64> {
    varint(bytes, &mut 0)
}

/// A `BoolValue`: an empty one is `false`.
pub(crate) fn wrapped_flag(bytes: &[u8]) -> Option<bool> {
    wrapped_number(bytes).map(|value| value != 0)
}

enum Field<'a> {
    Varint(u64),
    Fixed64(u64),
    Fixed32,
    Bytes(&'a [u8]),
}

fn varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*pos)?;
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// The message's fields in order; stops at the first malformed one.
fn fields(bytes: &[u8]) -> Vec<(u64, Field<'_>)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some(tag) = varint(bytes, &mut pos) else {
            break;
        };
        let field = match tag & 7 {
            0 => match varint(bytes, &mut pos) {
                Some(value) => Field::Varint(value),
                None => break,
            },
            1 => match bytes.get(pos..pos + 8) {
                Some(raw) => {
                    pos += 8;
                    Field::Fixed64(u64::from_le_bytes(raw.try_into().unwrap_or_default()))
                }
                None => break,
            },
            2 => {
                let Some(len) = varint(bytes, &mut pos) else {
                    break;
                };
                let Some(raw) = pos
                    .checked_add(len as usize)
                    .and_then(|end| bytes.get(pos..end))
                else {
                    break;
                };
                pos += raw.len();
                Field::Bytes(raw)
            }
            5 => {
                if pos + 4 > bytes.len() {
                    break;
                }
                pos += 4;
                Field::Fixed32
            }
            _ => break,
        };
        out.push((tag >> 3, field));
    }
    out
}

fn string(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

/// The value of a `google.protobuf.*Value` wrapper (its field 1).
fn wrapped<'a>(bytes: &'a [u8]) -> Option<Field<'a>> {
    fields(bytes)
        .into_iter()
        .find(|(number, _)| *number == 1)
        .map(|(_, field)| field)
}

fn wrapped_string(bytes: &[u8]) -> Option<String> {
    match wrapped(bytes) {
        Some(Field::Bytes(raw)) => string(raw),
        // An empty wrapper is an empty string.
        None => Some(String::new()),
        _ => None,
    }
}

fn wrapped_number(bytes: &[u8]) -> Option<u64> {
    match wrapped(bytes) {
        Some(Field::Varint(value)) => Some(value),
        None => Some(0),
        _ => None,
    }
}

fn custom_status(bytes: &[u8], now_ms: u64) -> Option<CustomStatus> {
    let mut status = CustomStatus {
        text: None,
        emoji_name: None,
        emoji_id: None,
    };
    let mut expires_at = 0;
    for (number, field) in fields(bytes) {
        match (number, field) {
            (1, Field::Bytes(raw)) => status.text = string(raw).filter(|text| !text.is_empty()),
            (2, Field::Fixed64(id)) if id != 0 => status.emoji_id = Some(Snowflake(id)),
            (3, Field::Bytes(raw)) => {
                status.emoji_name = string(raw).filter(|name| !name.is_empty());
            }
            (4, Field::Fixed64(at)) => expires_at = at,
            _ => {}
        }
    }
    let expired = expires_at != 0 && expires_at <= now_ms;
    let empty = status.text.is_none() && status.emoji_name.is_none() && status.emoji_id.is_none();
    (!expired && !empty).then_some(status)
}

fn guild_folder(bytes: &[u8]) -> GuildFolder {
    let mut folder = GuildFolder::default();
    for (number, field) in fields(bytes) {
        match (number, field) {
            // Packed (the usual encoding) or one id per field.
            (1, Field::Bytes(raw)) => folder.guild_ids.extend(
                raw.as_chunks::<8>()
                    .0
                    .iter()
                    .map(|id| Snowflake(u64::from_le_bytes(*id))),
            ),
            (1, Field::Fixed64(id)) => folder.guild_ids.push(Snowflake(id)),
            (2, Field::Bytes(raw)) => folder.id = wrapped_number(raw).map(|id| id as i64),
            (3, Field::Bytes(raw)) => folder.name = wrapped_string(raw),
            (4, Field::Bytes(raw)) => folder.color = wrapped_number(raw).map(|color| color as u32),
            _ => {}
        }
    }
    folder
}

fn guild_folders(bytes: &[u8]) -> Vec<GuildFolder> {
    let mut folders = Vec::new();
    let mut positions = Vec::new();
    for (number, field) in fields(bytes) {
        match (number, field) {
            (1, Field::Bytes(raw)) => folders.push(guild_folder(raw)),
            (2, Field::Bytes(raw)) => positions.extend(
                raw.as_chunks::<8>()
                    .0
                    .iter()
                    .map(|id| Snowflake(u64::from_le_bytes(*id))),
            ),
            (2, Field::Fixed64(id)) => positions.push(Snowflake(id)),
            _ => {}
        }
    }
    if folders.is_empty() {
        // Only positions: each guild on its own.
        folders = positions
            .into_iter()
            .map(|id| GuildFolder {
                guild_ids: vec![id],
                ..GuildFolder::default()
            })
            .collect();
    }
    folders
}

/// Decodes a base64 `PreloadedUserSettings`. `partial` is whether it is a
/// partial update, where a status without a custom status leaves the custom
/// status alone.
pub fn decode(base64: &str, partial: bool, now_ms: u64) -> Option<ProtoSettings> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64.trim())
        .ok()?;
    let mut settings = ProtoSettings::default();
    for (number, field) in fields(&bytes) {
        let Field::Bytes(raw) = field else {
            continue;
        };
        match number {
            STATUS => {
                settings.status_settings = Some(StatusSettings::decode(raw));
                let mut custom = None;
                for (number, field) in fields(raw) {
                    match (number, field) {
                        (1, Field::Bytes(status)) => settings.status = wrapped_string(status),
                        (2, Field::Bytes(status)) => custom = Some(custom_status(status, now_ms)),
                        _ => {}
                    }
                }
                settings.custom_status = match custom {
                    Some(custom) => Some(custom),
                    None if partial => None,
                    None => Some(None),
                };
            }
            PRIVACY => settings.privacy = Some(crate::privacy::PrivacySettings::decode(raw)),
            GUILD_FOLDERS => settings.guild_folders = Some(guild_folders(raw)),
            INBOX => {
                settings.inbox_tab = fields(raw).into_iter().find_map(|(number, field)| match (number, field) {
                    (1, Field::Varint(tab)) => Some(InboxTab::from_number(tab)),
                    _ => None,
                });
            }
            _ => {}
        }
    }
    if !partial {
        // Nothing chosen yet is not sent.
        settings.privacy.get_or_insert_default();
    }
    if !partial && settings.custom_status.is_none() {
        settings.custom_status = Some(None);
    }
    Some(settings)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tag(out: &mut Vec<u8>, number: u64, wire: u64) {
        varint_into(out, (number << 3) | wire);
    }

    fn varint_into(out: &mut Vec<u8>, mut value: u64) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    pub(crate) fn message(out: &mut Vec<u8>, number: u64, body: &[u8]) {
        tag(out, number, 2);
        varint_into(out, body.len() as u64);
        out.extend_from_slice(body);
    }

    fn wrapper_string(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        message(&mut out, 1, text.as_bytes());
        out
    }

    fn wrapper_number(value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        tag(&mut out, 1, 0);
        varint_into(&mut out, value);
        out
    }

    /// A settings proto like Discord's: status `dnd` with a custom status,
    /// one named folder of two guilds and one guild on its own.
    pub(crate) fn sample() -> String {
        let mut custom = Vec::new();
        message(&mut custom, 1, b"coding");
        message(&mut custom, 3, "\u{1f4bb}".as_bytes());
        let mut status = Vec::new();
        message(&mut status, 1, &wrapper_string("dnd"));
        message(&mut status, 2, &custom);

        let ids = |ids: &[u64]| ids.iter().flat_map(|id| id.to_le_bytes()).collect::<Vec<_>>();
        let mut folder = Vec::new();
        message(&mut folder, 1, &ids(&[10, 11]));
        message(&mut folder, 2, &wrapper_number(77));
        message(&mut folder, 3, &wrapper_string("Games"));
        message(&mut folder, 4, &wrapper_number(0x5865f2));
        let mut single = Vec::new();
        message(&mut single, 1, &ids(&[12]));
        let mut folders = Vec::new();
        message(&mut folders, 1, &folder);
        message(&mut folders, 1, &single);
        message(&mut folders, 2, &ids(&[10, 11, 12]));

        let mut settings = Vec::new();
        message(&mut settings, 6, b"\x08\x01"); // text_and_images: skipped
        message(&mut settings, STATUS, &status);
        message(&mut settings, GUILD_FOLDERS, &folders);
        base64::engine::general_purpose::STANDARD.encode(settings)
    }

    #[test]
    fn reads_status_custom_status_and_folders() {
        let settings = decode(&sample(), false, 0).unwrap();
        assert_eq!(settings.status.as_deref(), Some("dnd"));
        let custom = settings.custom_status.unwrap().unwrap();
        assert_eq!(custom.text.as_deref(), Some("coding"));
        assert_eq!(custom.emoji_name.as_deref(), Some("\u{1f4bb}"));
        let folders = settings.guild_folders.unwrap();
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].id, Some(77));
        assert_eq!(folders[0].name.as_deref(), Some("Games"));
        assert_eq!(folders[0].color, Some(0x5865f2));
        assert_eq!(folders[0].guild_ids, vec![Snowflake(10), Snowflake(11)]);
        assert!(folders[0].is_folder() && !folders[1].is_folder());
    }

    #[test]
    fn the_server_list_saves_as_it_reads() {
        let folders = decode(&sample(), false, 0).unwrap().guild_folders.unwrap();
        let encoded = guild_folders_to_settings_base64(&folders);
        assert_eq!(decode(&encoded, true, 0).unwrap().guild_folders, Some(folders));
        // A loose server is only its id: settings 14 { folders 1 { ids 1 } }.
        let loose = [GuildFolder { guild_ids: vec![Snowflake(1)], ..GuildFolder::default() }];
        assert_eq!(
            b64(&guild_folders_to_settings_base64(&loose)),
            [0x72, 0x0c, 0x0a, 0x0a, 0x0a, 0x08, 1, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn server_usage_is_read_from_the_frecency_settings() {
        // FrecencyItem { total_uses: 5, recent_uses: [1000, 2000] (packed) }.
        let mut item = Vec::new();
        varint_into(&mut item, 1 << 3);
        varint_into(&mut item, 5);
        let mut packed = Vec::new();
        varint_into(&mut packed, 1000);
        varint_into(&mut packed, 2000);
        message(&mut item, 2, &packed);
        // Map entry { key: fixed64 42, value: item }.
        let mut entry = Vec::new();
        tag(&mut entry, 1, 1);
        entry.extend_from_slice(&42u64.to_le_bytes());
        message(&mut entry, 2, &item);
        let mut frecency = Vec::new();
        message(&mut frecency, 1, &entry);
        let mut settings = Vec::new();
        message(&mut settings, 12, &frecency);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&settings);
        let uses = guild_and_channel_frecency(&encoded);
        assert_eq!(
            uses.get(&Snowflake(42)),
            Some(&FrecencyUse { total: 5, recent: vec![1000, 2000] })
        );
    }

    #[test]
    fn partial_updates_leave_out_what_did_not_change() {
        let mut status = Vec::new();
        message(&mut status, 1, &wrapper_string("idle"));
        let mut settings = Vec::new();
        message(&mut settings, STATUS, &status);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&settings);
        let partial = decode(&encoded, true, 0).unwrap();
        assert_eq!(partial.status.as_deref(), Some("idle"));
        assert_eq!(partial.custom_status, None);
        assert_eq!(partial.guild_folders, None);
        // A full proto without one means there is none.
        assert_eq!(decode(&encoded, false, 0).unwrap().custom_status, Some(None));
        assert!(decode("not base64!", false, 0).is_none());
    }

    fn b64(text: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(text).unwrap()
    }

    /// The `StatusSettings` inside a captured `settings` value.
    fn captured(text: &str) -> StatusSettings {
        let settings = decode(text, false, 0).unwrap();
        let status = settings.status_settings.unwrap();
        // What is read writes back byte for byte.
        assert_eq!(status.to_settings_base64(), text);
        status
    }

    #[test]
    fn status_settings_round_trip_the_web_clients_bytes() {
        // `08-profile-settings`: online, custom status cleared.
        let cleared = captured("WhUKCAoGb25saW5lGgAqBwj6gNbjnjQ=");
        assert_eq!(cleared.status.as_deref(), Some("online"));
        assert_eq!(cleared.custom_status, None);
        assert_eq!(cleared.show_current_game, Some(false));
        assert_eq!(cleared.status_created_at_ms, Some(1794968486010));
        // A custom status for a day, with its creation time.
        let timed = captured(
            "WlQKCAoGb25saW5lEj0KKSdVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuISK7OzyiAQAAKSJfFTeiAQAAGgAqBwj6gNbjnjQ=",
        );
        let custom = timed.custom_status.clone().unwrap();
        assert_eq!(custom.text, "'Uni-verse' it was in the name all along.");
        assert_eq!(custom.expires_at_ms, 1796306877218);
        assert_eq!(custom.created_at_ms, 1796220477218);
        // Idle for an hour: the status's own expiry (field 4).
        let idle = captured(
            "WlMKBgoEaWRsZRI1CionVW5pLXZlcnNlJyBpdCB3YXMgaW4gdGhlIG5hbWUgYWxsIGFsb25nLi4ps58VN6IBAAAaACGWnUw3ogEAACoHCLrV1rijNA==",
        );
        assert_eq!(idle.status_expires_at_ms, 1796224097686);
        // The other captured status changes read and write back as well.
        for text in [
            "WksKCAoGb25saW5lEjQKKSdVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuKfkqFTeiAQAAGgAqBwj6gNbjnjQ=",
            "WkoKBgoEaWRsZRI1CionVW5pLXZlcnNlJyBpdCB3YXMgaW4gdGhlIG5hbWUgYWxsIGFsb25nLi4ps58VN6IBAAAaACoHCLrV1rijNA==",
            "Wk8KCwoJaW52aXNpYmxlEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLimznxU3ogEAABoAKgcI9PnWuKM0",
            "WkkKBQoDZG5kEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLimznxU3ogEAABoAKgcI1OPXuKM0",
        ] {
            captured(text);
        }
    }

    #[test]
    fn status_changes_are_what_the_web_client_sends() {
        // Online with a custom status (capture message 65), then idle: the
        // custom status is echoed and the status gets a new creation time
        // (message 72).
        let before = captured(
            "WkwKCAoGb25saW5lEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLimznxU3ogEAABoAKgcI+oDW4540",
        );
        let idle = before.with_status("idle", None, 1796220496570);
        assert_eq!(
            idle.to_settings_base64(),
            "WkoKBgoEaWRsZRI1CionVW5pLXZlcnNlJyBpdCB3YXMgaW4gdGhlIG5hbWUgYWxsIGFsb25nLi4ps58VN6IBAAAaACoHCLrV1rijNA=="
        );
        // The same status again, for an hour: the creation time stays
        // (message 73).
        let timed = idle.with_status("idle", Some(1796224097686), 1796220497700);
        assert_eq!(
            timed.to_settings_base64(),
            "WlMKBgoEaWRsZRI1CionVW5pLXZlcnNlJyBpdCB3YXMgaW4gdGhlIG5hbWUgYWxsIGFsb25nLi4ps58VN6IBAAAaACGWnUw3ogEAACoHCLrV1rijNA=="
        );
        // Back online: the expiry goes (message 74).
        assert_eq!(
            timed.with_status("online", None, 1796220500111).to_settings_base64(),
            "WkwKCAoGb25saW5lEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLimznxU3ogEAABoAKgcIj/HWuKM0"
        );
    }

    #[test]
    fn custom_status_changes_are_what_the_web_client_sends() {
        let start = captured(
            "WksKCAoGb25saW5lEjQKKSdVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuKfkqFTeiAQAAGgAqBwj6gNbjnjQ=",
        );
        // Cleared: the custom status is left out (message 52).
        let cleared = start.with_custom_status(None, 1796220470000);
        assert_eq!(cleared.to_settings_base64(), "WhUKCAoGb25saW5lGgAqBwj6gNbjnjQ=");
        // Set again with new text: made now (message 62).
        let set = cleared.with_custom_status(
            Some(CustomStatusProto {
                text: "'Uni-verse' it was in the name all along..".into(),
                ..CustomStatusProto::default()
            }),
            1796220489739,
        );
        assert_eq!(
            set.to_settings_base64(),
            "WkwKCAoGb25saW5lEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLikLkBU3ogEAABoAKgcI+oDW4540"
        );
        // A server emoji: its id (fixed64) and name, in field order.
        let emoji = cleared.with_custom_status(
            Some(CustomStatusProto {
                emoji_id: 1,
                emoji_name: "wave".into(),
                ..CustomStatusProto::default()
            }),
            2,
        );
        let bytes = emoji.custom_status.unwrap().encode();
        assert_eq!(
            bytes,
            [&[0x11][..], &1u64.to_le_bytes(), &[0x1a, 4], b"wave", &[0x29], &2u64.to_le_bytes()]
                .concat()
        );
        assert!(b64("WhUKCAoGb25saW5lGgAqBwj6gNbjnjQ=").starts_with(&[0x5a]));
    }

    #[test]
    fn a_partial_status_update_merges() {
        let mut kept = captured(
            "WkwKCAoGb25saW5lEjUKKidVbmktdmVyc2UnIGl0IHdhcyBpbiB0aGUgbmFtZSBhbGwgYWxvbmcuLimznxU3ogEAABoAKgcI+oDW4540",
        );
        let mut update = StatusSettings::default();
        update.status = Some("dnd".into());
        kept.merge(update);
        assert_eq!(kept.status.as_deref(), Some("dnd"));
        assert!(kept.custom_status.is_some());
        assert_eq!(kept.show_current_game, Some(false));
    }

    #[test]
    fn an_expired_custom_status_is_none() {
        let mut custom = Vec::new();
        message(&mut custom, 1, b"brb");
        tag(&mut custom, 4, 1);
        custom.extend(1_000u64.to_le_bytes());
        let mut status = Vec::new();
        message(&mut status, 2, &custom);
        let mut settings = Vec::new();
        message(&mut settings, STATUS, &status);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&settings);
        assert!(decode(&encoded, false, 999).unwrap().custom_status.unwrap().is_some());
        assert_eq!(decode(&encoded, false, 1_000).unwrap().custom_status, Some(None));
    }

    #[test]
    fn inbox_tab_is_read_and_written_as_the_web_client_does() {
        // The two bodies the web client sent (capture 07-search).
        assert_eq!(InboxTab::Mentions.to_settings_base64(), "EgQIARAB");
        assert_eq!(InboxTab::Other(7).to_settings_base64(), "EgQIBxAB");
        assert_eq!(InboxTab::Unreads.to_settings_base64(), "EgQIAhAB");
        let read = decode("EgQIAhAB", true, 0).unwrap();
        assert_eq!(read.inbox_tab, Some(InboxTab::Unreads));
        assert_eq!(decode("EgQIBxAB", true, 0).unwrap().inbox_tab, Some(InboxTab::Other(7)));
    }
}
