//! Development aid (`KUBECORD_DEMO=<mode>`): a made-up account with one
//! server, filled through the real store reducers and shown without
//! signing in or touching the network (apart from default avatars). It is
//! for checking the chat list, the channel sidebar and the voice channel
//! pages on screen. Modes:
//!
//! - `chat`: a long channel; you "send" two messages, and one of them
//!   grows a moment later, as an embed loading would make it.
//! - `sidebar`: the channel list scrolled to the bottom, then a click on a
//!   voice channel there and a voice state update.
//! - `voice-empty`: the page of a voice channel nobody is in.
//! - `voice-people`: the page of a voice channel others are in.
//! - `voice-joined`: in a voice channel, muted and deafened, with the call
//!   controls showing over the call.
//! - `profile`: Ada's profile with her devices and linked accounts.
//! - `mobile`: Ada online on her phone only (a phone for a dot).
//! - `prefs-<page>`: the app's Settings open on that page (`features`, …).
//! - `dm`: the DM with Ada open.
//! - `person-settings`: Ada's settings dialog (the cog on a profile).
//! - `smooth-scroll`: the chat glides up three wheel steps (prints each
//!   frame's position).
//! - `dm-scroll`: a long DM scrolled up by hand; prints where the view
//!   stays every 100 ms.
//! - `dm-status`: the DM list, Ada with a long custom status;
//!   `dm-status-tall` with rows taller than their text (room to wrap).
//! - `logging-in`: the account connected but not yet sent by Discord
//!   (user bar spinner, the notice, the Friends page waiting).
//! - `big-login`: the same, then a busy account's READY arrives a second
//!   later (100 servers of 80 channels, 500 DMs, 300 friends; scale with
//!   `KUBECORD_DEMO_SCALE`), applied off the main thread as the gateway
//!   does. Turns on the performance diagnostics, so the log shows what the
//!   main thread spent on it.
//! - `rail-folder`: opens and closes a folder far down a long server list,
//!   which must stay where it is; prints PASS or FAIL.
//! - `rail`: more servers, two of them folders (one closed, one open).
//!   `rail-sorted`: the same, sorted by use with two items pinned.
//! - `stream-viewers`: you and Ada live, with people watching each stream
//!   (their faces on the stream tiles), and the rail's voice badge.
//! - `embed-corner`: a GIF of yours; prints whether its star and the cross
//!   that removes it are apart.
//! - `menu-names`: the menu of someone with one name after another, which is
//!   in it; prints whether each stayed.
//! - `long-menus`: a person's menu asked for from the top of the window to its
//!   bottom; prints whether each stayed. `long-menus-call`: someone in your
//!   call. `long-menus-hand`: every right click is on that person. Needs a desktop that gives menus only
//!   the room there is (sway), in a window lower than the menu.
//! - `call-menus`: opens each menu of the call bar and times it.
//! - `share-menu`, `share-settings`: sharing a screen, with the share
//!   button's menu, or all the stream's settings, open.
//! - `stream-menu`: watching Ada's screen share; her user menu (saved like
//!   the other menus) offers Stop Watching and a Stream Volume slider.
//! - `mod-menu`, `mod-menu-higher`, `mod-move`: the user menu (saved to
//!   `<screenshot>.menu.png`, as popovers are not part of the window
//!   picture) for a member below you, a member above you, and the Move To
//!   list.
//! - `mod-kick`, `mod-ban`, `mod-timeout`, `mod-roles`: the dialogs.
//! - `mod-error`: a kick that fails, to see the failure shown.
//! - `settings-<page>` (`overview`, `roles`, `members`, `invites`, `emoji`,
//!   `stickers`, `soundboard`, `bans`, `audit`, `community`, `owner`; the
//!   last two make you the owner), `settings-role` (the role editor), `settings-error` (bans
//!   page without made-up data: the load fails) and `invite`.
//! - `viewer`: the image viewer (a default avatar, the only download),
//!   zoomed in; saved to `<screenshot>.viewer.png`.
//! - `gif`: a message with a real animated-GIF attachment (the GIF tag and
//!   layout render offline; the motion needs the network). `gif-viewer`
//!   also opens it in the image viewer, saved to `<screenshot>.viewer.png`.
//!   `gif-picker` fills the GIF picker with made-up animated results (the
//!   demo REST cannot reach Tenor), saved to `<screenshot>.menu.png`.
//!   `gif-link` is a bare link to a GIF, which Discord turns into an
//!   `image` embed (how a favourite sent from the picker arrives);
//!   `gif-cdn-link` a signed `cdn.discordapp.com` attachment link Discord
//!   sent no embed for, which the client shows itself; `gif-unfurl` that
//!   link followed, a moment later, by Discord's update adding its preview;
//!   `gif-video` a bare Klipy MP4 link (a `video` embed with only the video).
//! - `file`: a message with a non-image file attachment, so the file card
//!   (left-aligned name and size, Download button on the right) can be seen.
//! - `web-video`: videos of websites in the site's own player (needs the
//!   network); see KUBECORD_WEB_VIDEOS and KUBECORD_WEB_STEPS there.
//! - `wobble`: drag cards swinging back and forth over the window.
//! - `mosaic`: messages of several pictures (`KUBECORD_MOSAIC`, e.g.
//!   `ww,twv`: wide, tall, video, `s` spoiler; files as for `media`).
//! - `media`: local pictures and a video (`KUBECORD_DEMO_MEDIA`, a folder
//!   with wide.png, tall.png, spoiler.png, short.mp4), three of them
//!   spoilers; prints each media frame's size. `media-reveal` uncovers the
//!   spoilers and prints the sizes again (they must not change).
//!   `media-pins` shows a pinned message with pictures to click;
//!   `media-viewer` opens the in-window viewer on frame
//!   `KUBECORD_MEDIA_OPEN` and takes `KUBECORD_MEDIA_STEPS` (next, prev,
//!   zoom, pop, close; one a second). `KUBECORD_VIDEO_REPLAY` (here and in
//!   `video-inline`, where `KUBECORD_VIDEO_PLAY=window` uses the player
//!   window) presses an ended video's play button and prints where it is.
//! - `notify`: messages arrive in other channels, a DM, a muted channel
//!   and the open one; the notifications they would raise are printed
//!   (`demo: notification …`, nothing reaches the desktop), then one is
//!   "clicked" through the real `app.open-message` action.
//! - `sounds`: you join the Lounge, Linus joins and leaves, you mute,
//!   someone starts and stops watching your stream, the call is lost; the
//!   sound each would play is printed (`demo: sound …`), then the Sounds
//!   page opens. Nothing is downloaded or played.
//! - `channel-menu` (saved like the user menu), `channel-create`,
//!   `channel-edit` (a voice channel), `channel-text` (a text channel),
//!   `channel-perms`.
//! - `login-<state>`: the login page offline (see `show_login_demo`).
//! - `group-create`, `group-picked` (three friends ticked), `group-search`,
//!   `group-full` (nine ticked), `group-add` (adding to the group DM),
//!   `group-menu` (its right-click menu, saved like the user menu),
//!   `group-members` (the open group with its member list), `group-rename`,
//!   `group-leave`, `group-call` (the question before a group's call),
//!   `group-call-checks` (when that question goes away, and what has the
//!   keyboard; prints FAULT), `group-ring` and `group-ring-stop` (Ada's menu
//!   in the group's call, before and while she is rung).
//! - `dm-hover` (both DM rows drawn as hovered, showing their ×),
//!   `dm-leave` (the group's × clicked: the confirmation), `dm-deleted`
//!   (the open DM is closed elsewhere: CHANNEL_DELETE arrives).
//! - `emoji`: Unicode emoji in Discord's art (inline, jumbo, reaction).
//! - `emoji-picker`: the emoji picker (opening on Standard) and emoji typed
//!   in the composer, in Discord's art.
//! - `bot`: an app's messages (buttons, menus, a private reply, thinking,
//!   a components layout) and the composer's command suggestions.
//! - `bot-form`: a form an app opened.
//! - `logger`: the message logger keeping two deleted messages, also after
//!   the channel is shown again. `KUBECORD_DELETED_MENU` right-clicks one,
//!   and drops an edited message's history through its menu.
//! - `share`: share mode with a range, a redaction and an added message,
//!   exported to `KUBECORD_SHARE_EXPORT` (a folder) when set.
//!   `KUBECORD_SHARE_GIF` adds a GIF to it (`video` for a GIF host's MP4).
//! - `spelling`: the right-click corrections for a misspelled word.
//! - `shortcode`: `:smi` lists standard emoji; a closing `:` makes the emoji.
//! - `emoji-undo`: undo/redo in the composer over an emoji drawn as an image.
//! - `status`: custom statuses -- yours with a Unicode emoji, Ada's with a
//!   server emoji (drawn as an image) -- then Edit Profile, where it is set.
//! - `accounts` (the account menu with two accounts, each with a Log Out
//!   button, saved to `<screenshot>.popover.png`), `accounts-logout`
//!   (the Log Out confirmation dialog) and `accounts-done` (the active
//!   account logged out; prints the resulting session/account/page state).
//! - `polls` (a poll to vote in, one voted in, one over), `poll-create`
//!   (the Create Poll dialog), `poll-click` and `poll-vote` (picking an
//!   answer, then voting and removing the vote, with Discord's echo made up
//!   here; `KUBECORD_POLL_UP` scrolls that far above the bottom first; the
//!   scroll positions are printed).
//! - `forward`: the Forward dialog.
//! - `voice-messages`: a voice message, and recording one from a test tone.
//! - `stickers` (a Lottie sticker, a join to wave at), `sticker-picker`
//!   (packs from `KUBECORD_DEMO_PACKS`, a saved `/sticker-packs` answer).
//! - `inbox`: the inbox (on Unreads; `KUBECORD_INBOX_TAB=mentions` for
//!   Mentions with its filter popover open, saved to
//!   `<screenshot>.filters.png`); `requests` and `request-dm`: message
//!   requests, and one opened.
//! - `stage`: a live stage; `soundboard`: in a call with the soundboard open.
//! - `embed`: your own message with a link preview (hover for its ×).
//! - `chat-extras`: the Chat features: linked-message previews, reactors'
//!   faces beside reactions, a voice message's Download button;
//!   `chat-reactors` also shows who reacted (`<screenshot>.menu.png`),
//!   `reaction-stays` checks that a clicked one is not made anew,
//!   `view-raw` a message's View Raw dialog.
//! - `gif-rebuild`: two GIFs, their rows redrawn while a re-check waits,
//!   then a third; with `RUST_LOG=kc_ui::animation=debug` every player
//!   should log "gif player started".
//! - Servers and DMs features: `places-hidden` (hidden channels listed,
//!   locked), `places-hidden-panel` (one clicked: what is known of it),
//!   `places-pins` (two DMs pinned), `places-pin-menu` (a DM row's menu
//!   with Unpin/Pin DM, saved like the user menu), `places-read-all` (six
//!   unread servers, Read All clicked: the confirmation),
//!   `places-read-all-done` (confirmed: the badges clear; the bulk ack
//!   fails offline), `places-perms` (Ada's permissions in #general),
//!   `places-perms-admin` (Grace's, an administrator, server-wide),
//!   `places-perms-menu` (the user menu with Permissions) and
//!   `places-groups` (Ada's profile on Mutual Group DMs).
//! - `history-top`: scrolled to the top once; one page should load and the
//!   view stay put (rows and scroll position printed).
//! - `account-removals`: Ada unfriends you, you are taken out of the group
//!   and the server drops you (one removal done "from here" stays quiet);
//!   the notifications are printed, then the Removals list opens.
//!   `account-closed`: a saved snapshot with four more things than READY
//!   has: one summary notification at login, then the list.
//! - `account-join`: Settings for New Servers on; a server is joined, the
//!   settings are "saved" (made-up answers) and the dialog says which.
//!   `account-server-notifications`: the server's Notification Settings.
//! - `find-setting`, `find-setting-pick`: a search in Settings typed
//!   (`KUBECORD_FIND`), and its first result chosen. `find-setting-check` and
//!   `-time`: see `settings_search_demo`.
//! - `account-devices`: the Devices list (made-up sessions).
//!   `account-device-alert`: a new kind of device logs in (notice, and the
//!   notification printed).
//!
//! You are a Moderator (not the owner): Ada is a Member, Grace an Admin
//! above you, Linus an Artist and Member. The REST client points at an
//! address nothing listens on, so nothing is ever sent to Discord.
//!
//! Scroll positions are printed to stderr (`demo:` lines) so a run can be
//! checked without looking at the screenshot.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use libadwaita as adw;
use serde_json::{Value, json};

use kc_core::{Account, Snowflake, Token};
use kc_state::permissions::*;
use kc_state::time::{millis_to_iso, unix_millis_now};

use crate::session::{self, ConnState, Session, VoiceUiState};
use crate::shell::AppState;

const ME: u64 = 1;
pub(crate) const GUILD: u64 = 500;
const GENERAL: u64 = 601;
const LOUNGE: u64 = 690;
const EMPTY_VOICE: u64 = 691;
const OWNER: u64 = 9;
const ADA: u64 = 2;
const GRACE: u64 = 3;
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
/// A DM with Ada.
const DM: u64 = 950;
/// A group DM you own with Ada and Grace.
const GROUP: u64 = 951;
/// Friends besides Ada, for the group DM picker.
const FRIEND_NAMES: [&str; 10] = [
    "Alan", "Barbara", "Claude", "Dennis", "Edsger", "Frances", "Guido", "Hedy", "Ivan", "Jean",
];

/// A snowflake minted `ago` milliseconds before now, so the times read as
/// today's.
fn id_at(ago: u64, sequence: u64) -> u64 {
    (unix_millis_now() - ago - DISCORD_EPOCH_MS) << 22 | sequence
}

fn iso_of(id: u64) -> String {
    format!("{}+00:00", millis_to_iso((id >> 22) + DISCORD_EPOCH_MS))
}

fn ready() -> Value {
    let mut channels = vec![
        json!({"id": "600", "type": 4, "name": "Text Channels", "position": 0}),
        json!({"id": GENERAL.to_string(), "type": 0, "name": "general", "position": 0, "parent_id": "600",
               "topic": "Anything goes", "rate_limit_per_user": 10,
               "permission_overwrites": [{"id": "104", "type": 0, "allow": EMBED_LINKS.to_string(), "deny": ATTACH_FILES.to_string()}]}),
    ];
    for index in 0..18 {
        channels.push(json!({
            "id": (602 + index).to_string(), "type": 0, "name": format!("topic-{index:02}"),
            "position": index + 1, "parent_id": "600"
        }));
    }
    channels.push(json!({"id": "650", "type": 4, "name": "Voice Channels", "position": 1}));
    for index in 0..6 {
        channels.push(json!({
            "id": (680 + index).to_string(), "type": 2, "name": format!("Room {index}"),
            "position": index, "parent_id": "650"
        }));
    }
    channels.push(json!({"id": LOUNGE.to_string(), "type": 2, "name": "Lounge", "position": 10, "parent_id": "650",
                         "bitrate": 64000, "user_limit": 8}));
    channels.push(json!({"id": EMPTY_VOICE.to_string(), "type": 2, "name": "Quiet Room", "position": 11, "parent_id": "650"}));
    let everyone = VIEW_CHANNEL
        | kc_state::permissions::USE_SOUNDBOARD
        | SEND_MESSAGES
        | SEND_MESSAGES_IN_THREADS
        | READ_MESSAGE_HISTORY
        | ADD_REACTIONS
        | EMBED_LINKS
        | ATTACH_FILES
        | CREATE_INSTANT_INVITE
        | CHANGE_NICKNAME
        | CONNECT
        | SPEAK
        | STREAM
        | USE_VAD;
    let moderator = KICK_MEMBERS
        | kc_state::permissions::MANAGE_GUILD_EXPRESSIONS
        | BAN_MEMBERS
        | MODERATE_MEMBERS
        | MANAGE_NICKNAMES
        | MANAGE_ROLES
        | MANAGE_CHANNELS
        | MANAGE_GUILD
        | MANAGE_MESSAGES
        | VIEW_AUDIT_LOG
        | MOVE_MEMBERS
        | MUTE_MEMBERS
        | DEAFEN_MEMBERS;
    let mut users = vec![
        json!({"id": "2", "username": "ada", "global_name": "Ada"}),
        json!({"id": "3", "username": "grace", "global_name": "Grace"}),
        json!({"id": "4", "username": "linus", "global_name": "Linus"}),
        json!({"id": OWNER.to_string(), "username": "owner", "global_name": "Server Owner"}),
    ];
    let mut relationships = vec![json!({"id": "2", "type": 1, "user_id": "2"})];
    for (index, name) in FRIEND_NAMES.iter().enumerate() {
        let id = (20 + index).to_string();
        users.push(json!({"id": id, "username": name.to_lowercase(), "global_name": name}));
        relationships.push(json!({"id": id, "type": 1, "user_id": id}));
    }
    let mut ready = json!({
        "user": {"id": ME.to_string(), "username": "demo", "global_name": "Demo User"},
        "users": users,
        "guilds": [{
            "id": GUILD.to_string(), "name": "Demo Server", "owner_id": OWNER.to_string(),
            "joined_at": "2024-01-01T00:00:00+00:00",
            "afk_timeout": 300,
            "roles": [
                {"id": GUILD.to_string(), "name": "@everyone", "permissions": everyone.to_string(), "position": 0},
                {"id": "100", "name": "Admin", "permissions": ADMINISTRATOR.to_string(), "position": 5, "color": 0xe74c3c, "hoist": true},
                {"id": "101", "name": "Moderator", "permissions": moderator.to_string(), "position": 4, "color": 0x3498db, "hoist": true},
                {"id": "102", "name": "Music Bot", "permissions": "0", "position": 3, "color": 0x2ecc71, "managed": true},
                {"id": "103", "name": "Artist", "permissions": "0", "position": 2, "color": 0xf1c40f, "mentionable": true},
                {"id": "104", "name": "Member", "permissions": "0", "position": 1}
            ],
            "channels": channels
        }],
        "merged_members": [[
            {"user_id": ME.to_string(), "roles": ["101"]},
            {"user_id": ADA.to_string(), "roles": ["104"]},
            {"user_id": GRACE.to_string(), "roles": ["100"]},
            {"user_id": "4", "roles": ["103", "104"]},
            {"user_id": OWNER.to_string(), "roles": []}
        ]],
        "private_channels": [
            {"id": DM.to_string(), "type": 1, "recipient_ids": ["2"]},
            {"id": GROUP.to_string(), "type": 3, "recipient_ids": ["2", "3"], "owner_id": ME.to_string()}
        ],
        "relationships": relationships,
        "read_state": {"entries": []},
        "user_guild_settings": {"entries": []},
        "user_settings": {"status": "online", "guild_folders": []}
    });
    // Dev aid: `KUBECORD_DEMO_GUILDS=N` adds N extra servers (each with an
    // icon, so the rail loads an avatar per server) to measure the rail
    // rebuild at a busy account's scale.
    if let Some(extra) = std::env::var("KUBECORD_DEMO_GUILDS")
        .ok()
        .and_then(|n| n.parse::<u64>().ok())
    {
        let guilds = ready["guilds"].as_array_mut().unwrap();
        for index in 0..extra {
            let id = (700_000 + index).to_string();
            guilds.push(json!({
                "id": id, "name": format!("Server {index}"), "owner_id": OWNER.to_string(),
                "icon": "0000000000000000000000000000000a",
                "joined_at": "2024-01-01T00:00:00+00:00",
                "roles": [{"id": id, "name": "@everyone", "permissions": "0", "position": 0}],
                "channels": [{"id": id, "type": 0, "name": "general", "position": 0}]
            }));
        }
    }
    ready
}

/// A busy account's READY: `scale` × (100 servers of 80 channels and 40
/// roles, 500 DMs, 300 friends with presences, a read state per channel).
fn big_ready(scale: u64) -> Value {
    let mut ready = ready();
    let guild_count = 100 * scale;
    let dm_count = 500 * scale;
    let friend_count = 300 * scale;
    let mut users = Vec::new();
    let mut read_states = Vec::new();
    let mut guilds = Vec::new();
    for g in 0..guild_count {
        let gid = 1_000_000 + g * 1_000;
        let mut roles = vec![json!({"id": gid.to_string(), "name": "@everyone", "permissions": "1071698660929", "position": 0})];
        for r in 1..40u64 {
            roles.push(json!({"id": (gid + 900 + r).to_string(), "name": format!("Role {r}"),
                              "permissions": "0", "position": r, "color": r * 1000}));
        }
        let mut channels = Vec::new();
        for c in 0..80u64 {
            let cid = gid + 1 + c;
            let kind = match c % 10 { 0 => 4, 8 | 9 => 2, _ => 0 };
            let parent = (gid + 1 + c - c % 10).to_string();
            let mut channel = json!({"id": cid.to_string(), "type": kind, "name": format!("channel-{c}"),
                                     "position": c, "last_message_id": (cid * 7).to_string(),
                                     "permission_overwrites": [{"id": gid.to_string(), "type": 0, "allow": "0", "deny": "0"}]});
            if kind != 4 {
                channel["parent_id"] = json!(parent);
                read_states.push(json!({"id": cid.to_string(), "last_message_id": (cid * 7 - 1).to_string(), "mention_count": 0}));
            }
            channels.push(channel);
        }
        guilds.push(json!({
            "id": gid.to_string(), "name": format!("Busy Server {g}"), "owner_id": OWNER.to_string(),
            "icon": "0000000000000000000000000000000a",
            "joined_at": "2024-01-01T00:00:00+00:00",
            "member_count": 5000, "roles": roles, "channels": channels,
            "emojis": (0..50).map(|e| json!({"id": (gid + 500 + e).to_string(), "name": format!("emoji{e}")})).collect::<Vec<_>>()
        }));
    }
    let mut private = Vec::new();
    for d in 0..dm_count {
        let uid = 50_000_000 + d;
        users.push(json!({"id": uid.to_string(), "username": format!("person{d}"), "global_name": format!("Person {d}"),
                          "avatar": "0000000000000000000000000000000b"}));
        let cid = 60_000_000 + d;
        private.push(json!({"id": cid.to_string(), "type": 1, "recipient_ids": [uid.to_string()],
                            "last_message_id": (cid * 3).to_string()}));
        read_states.push(json!({"id": cid.to_string(), "last_message_id": (cid * 3 - (d % 2)).to_string(), "mention_count": d % 3}));
    }
    let mut relationships = Vec::new();
    let mut presences = Vec::new();
    for f in 0..friend_count {
        let uid = 50_000_000 + f;
        relationships.push(json!({"id": uid.to_string(), "type": 1, "user_id": uid.to_string()}));
        let status = ["online", "idle", "dnd", "offline"][(f % 4) as usize];
        presences.push(json!({"user_id": uid.to_string(), "status": status,
                              "client_status": {"desktop": status}, "activities": []}));
    }
    let object = ready.as_object_mut().unwrap();
    object["guilds"].as_array_mut().unwrap().extend(guilds);
    object["users"].as_array_mut().unwrap().extend(users);
    object["private_channels"].as_array_mut().unwrap().extend(private);
    object["relationships"].as_array_mut().unwrap().extend(relationships);
    object["read_state"] = json!({"entries": read_states});
    object.insert("merged_presences".to_owned(), json!({"friends": presences, "guilds": []}));
    ready
}

/// The READY_SUPPLEMENTAL that follows `big_ready`: the friends' presences.
fn big_supplemental(ready: &Value) -> Value {
    json!({
        "merged_presences": ready["merged_presences"].clone(),
        "merged_members": [],
        "guilds": [],
        "lazy_private_channels": []
    })
}

thread_local! {
    /// Made-up REST answers (bans, invites, audit log) for the demo.
    static FAKE_REST: Cell<bool> = const { Cell::new(false) };
}

/// Whether the demo answers REST calls itself.
pub(crate) fn fake_rest() -> bool {
    FAKE_REST.get()
}

fn fake<T>(make: impl FnOnce() -> Value) -> Option<T>
where
    T: serde::de::DeserializeOwned,
{
    FAKE_REST
        .get()
        .then(make)
        .and_then(|value| serde_json::from_value(value).ok())
}

/// Where the demo account is logged in; `demo-hash` is this login.
pub(crate) fn fake_auth_sessions() -> Option<Vec<kc_http::AuthSession>> {
    let ago = |minutes: u64| format!("{}+00:00", millis_to_iso(unix_millis_now() - minutes * 60_000));
    FAKE_REST.get().then(|| {
        kc_http::client::auth_sessions_from(json!({"user_sessions": [
            {"id_hash": "phone-hash", "approx_last_used_time": ago(35),
             "client_info": {"os": "Android", "platform": "Discord Android", "location": "Leeds, England, United Kingdom"}},
            {"id_hash": "demo-hash", "approx_last_used_time": ago(0),
             "client_info": {"os": "Linux", "platform": "Chrome", "location": "Manchester, England, United Kingdom"}},
            {"id_hash": "desktop-hash", "approx_last_used_time": ago(60 * 26),
             "client_info": {"os": "Windows", "platform": "Discord Client", "location": "Manchester, England, United Kingdom"}},
            {"id_hash": "old-hash", "approx_last_used_time": ago(60 * 24 * 40),
             "client_info": {"os": "Mac OS X", "platform": "Firefox", "location": "Lisbon, Portugal"}}
        ]}))
    })
}

pub(crate) fn fake_bans() -> Option<Vec<kc_http::Ban>> {
    fake(|| {
        json!([
            {"user": {"id": "70", "username": "spammer", "global_name": "Free Nitro"}, "reason": "Phishing links"},
            {"user": {"id": "71", "username": "troll"}, "reason": null},
            {"user": {"id": "72", "username": "raider42", "global_name": "Raider"}, "reason": "Raid on 2026-11-01"}
        ])
    })
}

/// Mentions of the demo account, newest first.
pub(crate) fn fake_mentions() -> Option<Vec<kc_state::Message>> {
    fake(|| {
        let mention = |minutes: u64, author: (&str, &str), content: &str, everyone: bool| {
            json!({"id": id_at(minutes * 60_000, 7).to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(),
                "author": {"id": author.0, "username": author.1, "global_name": author.1},
                "content": content, "timestamp": millis_to_iso(unix_millis_now() - minutes * 60_000),
                "mentions": [{"id": ME.to_string(), "username": "demo"}], "mention_everyone": everyone})
        };
        json!([
            mention(5, ("2", "ada"), "<@1> could you look at the build when you get a sec?", false),
            mention(42, ("3", "grace"), "@everyone the server's game night starts at 8!", true),
            mention(180, ("2", "ada"), "Thanks <@1>, that fixed it 🎉", false)
        ])
    })
}

pub(crate) fn fake_invites() -> Option<Vec<kc_http::Invite>> {
    let soon = format!("{}+00:00", millis_to_iso(unix_millis_now() + 5 * 3_600_000));
    fake(move || {
        json!([
            {"code": "demoAbc", "uses": 3, "max_uses": 0, "max_age": 0, "expires_at": null,
             "inviter": {"id": "1", "username": "demo", "global_name": "Demo User"},
             "channel": {"id": "601", "name": "general"}},
            {"code": "x7Yz9Q", "uses": 1, "max_uses": 10, "max_age": 86400, "expires_at": soon,
             "inviter": {"id": "3", "username": "grace", "global_name": "Grace"},
             "channel": {"id": "601", "name": "general"}}
        ])
    })
}

pub(crate) fn fake_audit_log() -> Option<Value> {
    fake(|| {
        let at =
            |ago_minutes: u64, sequence: u64| id_at(ago_minutes * 60_000, sequence).to_string();
        json!({
            "users": [
                {"id": "1", "username": "demo", "global_name": "Demo User"},
                {"id": "2", "username": "ada", "global_name": "Ada"},
                {"id": "3", "username": "grace", "global_name": "Grace"},
                {"id": "70", "username": "spammer", "global_name": "Free Nitro"}
            ],
            "audit_log_entries": [
                {"id": at(3, 1), "user_id": "1", "action_type": 24, "target_id": "2",
                 "changes": [{"key": "communication_disabled_until", "new_value": "2030-01-01T00:00:00+00:00"}],
                 "reason": "Calm down for a bit"},
                {"id": at(20, 2), "user_id": "3", "action_type": 22, "target_id": "70", "reason": "Phishing links"},
                {"id": at(45, 3), "user_id": "3", "action_type": 25, "target_id": "2",
                 "changes": [{"key": "$add", "new_value": [{"id": "104", "name": "Member"}]}]},
                {"id": at(90, 4), "user_id": "1", "action_type": 10, "target_id": "601",
                 "changes": [{"key": "name", "new_value": "general"}]},
                {"id": at(200, 5), "user_id": "3", "action_type": 72, "target_id": "70",
                 "options": {"channel_id": "601", "count": "1"}}
            ]
        })
    })
}

/// A call in a DM or group DM with one person in it, as Discord tells of it.
fn demo_call(channel: Snowflake, person: u64, rings: Value) -> Value {
    json!({
        "channel_id": channel.to_string(), "ongoing_rings": rings,
        "voice_states": [{"channel_id": channel.to_string(), "user_id": person.to_string()}]
    })
}

fn message(id: u64, author: u64, content: &str) -> Value {
    let names = ["", "demo", "ada", "grace", "linus"];
    json!({
        "id": id.to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(),
        "author": {"id": author.to_string(), "username": names[author as usize % names.len()]},
        "content": content, "timestamp": iso_of(id), "type": 0,
        "attachments": [], "embeds": [], "mentions": []
    })
}

/// A message carrying one `image/gif` attachment, for the GIF demo. The URL
/// is a real public GIF so the layout (and the animation, when online) can be
/// seen; offline the still placeholder and GIF tag still render.
fn gif_message(id: u64, author: u64) -> Value {
    let url = "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif";
    let names = ["", "demo", "ada", "grace", "linus"];
    json!({
        "id": id.to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(),
        "author": {"id": author.to_string(), "username": names[author as usize % names.len()]},
        "content": "look at this gif", "timestamp": iso_of(id), "type": 0,
        "attachments": [{
            "id": "1", "filename": "creaking.gif", "size": 1_000_000,
            "url": url, "proxy_url": url,
            "content_type": "image/gif", "width": 400, "height": 400,
        }],
        "embeds": [], "mentions": []
    })
}

/// A signed Discord CDN attachment link to a GIF, for `gif-cdn-link`.
const DEMO_CDN_GIF: &str =
    "https://cdn.discordapp.com/attachments/1/2/creakingwumpus.gif?ex=6b021b5e&is=6b00c9de&hm=00";

/// A message that is only a link to a GIF, as the GIF picker's favourites
/// send: Discord turns it into an `image` embed whose proxy thumbnail is a
/// still, with the original GIF as the thumbnail's `url`.
fn gif_link_message(id: u64, author: u64) -> Value {
    let url = "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif";
    let names = ["", "demo", "ada", "grace", "linus"];
    json!({
        "id": id.to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(),
        "author": {"id": author.to_string(), "username": names[author as usize % names.len()]},
        "content": url, "timestamp": iso_of(id), "type": 0,
        "attachments": [],
        "embeds": [{
            "type": "image", "url": url,
            "thumbnail": {
                "url": url,
                "proxy_url": "https://media.discordapp.net/external/demo/still.png",
                "width": 400, "height": 400,
                "content_type": "image/gif", "flags": 32,
            },
        }],
        "mentions": []
    })
}

/// A message carrying one non-image file attachment, for the file-card demo
/// (the Download button, left-aligned name/size). Nothing is downloaded until
/// the button is clicked.
fn file_message(id: u64, author: u64) -> Value {
    let names = ["", "demo", "ada", "grace", "linus"];
    json!({
        "id": id.to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(),
        "author": {"id": author.to_string(), "username": names[author as usize % names.len()]},
        "content": "here is the model", "timestamp": iso_of(id), "type": 0,
        "attachments": [{
            "id": "1", "filename": "wumpus-figurine.stl", "size": 4_200_000,
            "url": "https://example.invalid/wumpus-figurine.stl",
            "content_type": "model/stl",
        }],
        "embeds": [], "mentions": []
    })
}

impl AppState {
    /// Where the composer's text sits in its box: the gap from the box's
    /// top to the first line's top, the gap from the last line's bottom to
    /// the box's bottom, and the sizes behind them.
    fn composer_gaps(&self) -> (f64, f64, String) {
        let view = &self.composer;
        let buffer = view.buffer();
        let first = view.iter_location(&buffer.start_iter());
        let last = view.iter_location(&buffer.end_iter());
        let (_, first_y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, first.y());
        let (_, last_y) =
            view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, last.y() + last.height());
        let mut frame: gtk::Widget = view.clone().upcast();
        while let Some(parent) = frame.parent() {
            frame = parent;
            if frame.has_css_class("kc-composer") {
                break;
            }
        }
        let origin = view
            .compute_point(&frame, &gtk::graphene::Point::new(0.0, 0.0))
            .map_or(0.0, |point| f64::from(point.y()));
        let top = origin + f64::from(first_y);
        let bottom = f64::from(frame.height()) - (origin + f64::from(last_y));
        let scroll = view.parent().and_downcast::<gtk::ScrolledWindow>();
        let adjustment = scroll.as_ref().map(|scroll| scroll.vadjustment());
        let (_, natural, ..) = view.measure(gtk::Orientation::Vertical, view.width());
        let detail = format!(
            "box {} view {}x{} scroll {} (min {} max {}) adj value {:.1} upper {:.1} page {:.1}; text {} lines, ends y {} h {}, view measures {natural}",
            frame.height(),
            view.width(),
            view.height(),
            scroll.as_ref().map_or(0, |scroll| scroll.height()),
            scroll.as_ref().map_or(0, |scroll| scroll.min_content_height()),
            scroll.as_ref().map_or(0, |scroll| scroll.max_content_height()),
            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value()),
            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
            buffer.line_count(),
            last.y(),
            last.height(),
        );
        (top, bottom, detail)
    }

    pub(crate) fn show_demo(self: &Rc<Self>, mode: &str) {
        if let Some(what) = mode.strip_prefix("login") {
            self.show_login_demo(what.trim_start_matches('-'));
            return;
        }
        let token = Token::new("kubecord-demo-account");
        let account = session::account_id(&token);
        let mut session = Session::new(Account {
            user_id: Some(Snowflake::new(ME)),
            token,
            label: Some("Demo".to_owned()),
        });
        // `logging-in`: connected, but Discord has not sent the account yet.
        session.connection = if matches!(mode, "logging-in" | "big-login" | "heavy") {
            ConnState::Connected
        } else {
            ConnState::Ready
        };
        // Nothing in the demo may reach Discord: requests go nowhere and
        // fail, which also shows how failures look.
        session.http = kc_http::HttpClient::with_base(
            Token::new("kubecord-demo-account"),
            "https://127.0.0.1:9/api/v9",
        );
        let store = session.store.clone();
        store.apply("READY", &ready());
        // Grace is server muted (red), Ada muted herself.
        for (user, channel, mute, server_mute) in [
            (ADA, LOUNGE, true, false),
            (GRACE, LOUNGE, false, true),
            (4, 680, false, false),
        ] {
            store.apply(
                "VOICE_STATE_UPDATE",
                &json!({"user_id": user.to_string(), "channel_id": channel.to_string(),
                        "guild_id": GUILD.to_string(), "session_id": "x", "self_mute": mute,
                        "mute": server_mute}),
            );
        }
        session.user = store.read(|state| state.me.clone());
        // Nothing to fetch or subscribe to: there is no gateway.
        for channel in [GENERAL, LOUNGE, EMPTY_VOICE, GROUP] {
            session.fetched.insert(Snowflake::new(channel));
            session.subscribed.insert(Snowflake::new(channel));
        }
        for index in 0..40u64 {
            let id = id_at(3_600_000 - index * 60_000, index);
            let text = if index % 7 == 3 {
                "A longer message that wraps over more than one line in a normal window, \
                 to give the list rows of different heights like a real channel has."
                    .to_owned()
            } else {
                format!("Message number {index}")
            };
            store.apply("MESSAGE_CREATE", &message(id, 2 + index % 3, &text));
        }

        // Store changes reach the interface as they do from the gateway.
        let mut events = store.subscribe();
        let app = self.clone();
        glib::MainContext::default().spawn_local(async move {
            // As the session does: a burst too big for the channel skips
            // some events, which is fine as each handler re-reads the store.
            loop {
                match events.recv().await {
                    Ok(event) => app.handle_event(session::UiEvent::StoreEvent { account, event }),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        {
            let mut model = self.model.borrow_mut();
            // List the demo account (and, for the account-menu demos, a
            // second one) so the account menu and its Log Out buttons show.
            model.accounts.upsert(session.account.clone());
            if mode.starts_with("accounts") {
                model.accounts.upsert(Account {
                    user_id: Some(Snowflake::new(ADA)),
                    token: Token::new("kubecord-demo-second"),
                    label: Some("Ada".to_owned()),
                });
            }
            model.sessions.insert(account, session);
            model.active = Some(account);
        }
        self.stack.set_visible_child_name("chat");
        let channel =
            |id: u64| store.read(|state| state.channels.get(&Snowflake::new(id)).cloned());
        let Some(general) = channel(GENERAL) else {
            return;
        };
        match mode {
            "big-login" => self.demo_big_login(account, store.clone()),
            // `close-dm`: the question before closing a DM with someone who is
            // not a friend. Prints FAULT when it closes without asking.
            "close-dm" => {
                self.open_home();
                let app = self.clone();
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    store.apply("RELATIONSHIP_REMOVE", &json!({"id": ADA.to_string(), "type": 1}));
                    app.ask_to_close_dm(Snowflake::new(DM));
                    let asked = adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window).is_some();
                    println!("{}", if asked { "close-dm: asked first" } else { "FAULT: closed without asking" });
                });
            }
            // `card-hover`: the third DM as with the pointer over it, and the
            // fourth as with the pointer over its ×.
            "card-hover" => {
                self.demo_big_login(account, store.clone());
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let mut row = app.channel_box.first_child();
                    let mut dms = 0;
                    while let Some(widget) = row {
                        dms += u32::from(widget.has_css_class("kc-dm-row"));
                        if dms == 3 || dms == 4 {
                            widget.set_state_flags(gtk::StateFlags::PRELIGHT, false);
                        }
                        if dms == 4 {
                            // And over its ×.
                            if let Some(close) = widget.last_child() {
                                close.set_state_flags(gtk::StateFlags::PRELIGHT, false);
                            }
                            break;
                        }
                        row = widget.next_sibling();
                    }
                });
            }
            "sidebar" => self.demo_sidebar(&store),
            "voice-empty" => {
                if let Some(room) = channel(EMPTY_VOICE) {
                    self.open_channel(room);
                }
            }
            "voice-people" => {
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                // KUBECORD_SIDEBAR_END: scroll the channel list to its end
                // (the voice channels, with their call times).
                if std::env::var_os("KUBECORD_SIDEBAR_END").is_some() {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        if let Some(scroll) = app.channel_box.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
                            let adjustment = scroll.vadjustment();
                            adjustment.set_value(adjustment.upper());
                        }
                    });
                }
            }
            "forward" => {
                // The Forward dialog for a message in #general.
                self.open_channel(general.clone());
                let app = self.clone();
                let channel = general.id;
                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    let last = app
                        .with_session(|session| session.store.read(|state| state.last_message_id(channel)))
                        .flatten();
                    if let Some(message) = last {
                        app.show_forward(channel, message);
                    }
                });
            }
            "video-inline" => {
                // A video attachment (KUBECORD_DEMO_VIDEO, a path or a web address) and a
                // YouTube embed; KUBECORD_VIDEO_PLAY=file|page plays one in
                // place, KUBECORD_VIDEO_POPOUT then moves it to a window.
                let file = std::env::var("KUBECORD_DEMO_VIDEO").unwrap_or_default();
                let file = if file.starts_with("http") { file } else { format!("file://{file}") };
                let mut posted = message(id_at(60_000, 30), 2, "");
                posted["attachments"] = json!([{
                    "id": "901", "filename": "clip.mp4", "size": 300000,
                    "url": file, "proxy_url": "",
                    "content_type": "video/mp4", "width": 640, "height": 360
                }]);
                store.apply("MESSAGE_CREATE", &posted);
                let page = std::env::var("KUBECORD_DEMO_PAGE")
                    .unwrap_or_else(|_| "https://www.youtube.com/watch?v=aqz-KE-bpKQ".to_owned());
                let mut linked = message(id_at(50_000, 31), 3, &page);
                linked["embeds"] = json!([{
                    "type": "video", "url": page, "title": "Big Buck Bunny",
                    "provider": {"name": "YouTube"},
                    "thumbnail": {"url": "https://i.ytimg.com/vi/aqz-KE-bpKQ/hqdefault.jpg", "width": 480, "height": 360},
                    "video": {"url": "https://www.youtube.com/embed/aqz-KE-bpKQ", "width": 1280, "height": 720}
                }]);
                if std::env::var("KUBECORD_VIDEO_PLAY").as_deref() != Ok("file") {
                    store.apply("MESSAGE_CREATE", &linked);
                }
                self.open_channel(general.clone());
                // KUBECORD_VIDEO_REPLAY: once a video has ended, press its
                // play button and report where it is.
                if std::env::var_os("KUBECORD_VIDEO_REPLAY").is_some() {
                    self.demo_replay_watch();
                }
                if let Ok(which) = std::env::var("KUBECORD_VIDEO_PLAY") {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                        let frames: Vec<gtk::Overlay> = descendants::<gtk::Overlay>(&app.window.clone().upcast())
                            .into_iter()
                            .filter(|frame| frame.has_css_class("kc-video-frame"))
                            .collect();
                        eprintln!("demo: {} video frames", frames.len());
                        if which == "window" {
                            // The separate player window.
                            app.show_video(&file, "");
                            return;
                        }
                        let (frame, source) = match which.as_str() {
                            "page" => (frames.last().cloned(), crate::video_player::InlineSource::Page(page.clone())),
                            _ => (frames.first().cloned(), crate::video_player::InlineSource::Direct(file)),
                        };
                        if let Some(frame) = frame {
                            app.play_inline(&frame, Vec::new(), source, page.clone());
                        }
                    });
                    // KUBECORD_VIDEO_HOVER=ms: the pointer over every video
                    // then (its controls show), and it paused.
                    if let Some(after) = std::env::var("KUBECORD_VIDEO_HOVER").ok().and_then(|ms| ms.parse::<u64>().ok()) {
                        let app = self.clone();
                        glib::timeout_add_local_once(Duration::from_millis(after), move || {
                            let windows = gtk::Window::list_toplevels();
                            for window in windows.iter().filter_map(|w| w.downcast_ref::<gtk::Window>()) {
                                for player in descendants::<crate::video_controls::Player>(&window.clone().upcast()) {
                                    player.content_clicked();
                                    player.hover();
                                    let stream = player.media_stream();
                                    eprintln!(
                                        "demo: clicked the video: playing={:?}",
                                        stream.map(|stream| stream.is_playing())
                                    );
                                }
                            }
                            let _ = &app;
                        });
                    }
                    // KUBECORD_VIDEO_SEEK=seconds: seek there after 12 s and
                    // report where it is 6 s later.
                    if let Some(target) = std::env::var("KUBECORD_VIDEO_SEEK").ok().and_then(|s| s.parse::<i64>().ok()) {
                        let app = self.clone();
                        glib::timeout_add_local_once(Duration::from_secs(12), move || {
                            let videos = descendants::<crate::video_controls::Player>(&app.window.clone().upcast());
                            let Some(stream) = videos.first().and_then(|video| video.media_stream()) else {
                                eprintln!("demo: no inline video to seek");
                                return;
                            };
                            eprintln!("demo: at {:.1}s, seeking to {target}s", stream.timestamp() as f64 / 1e6);
                            stream.seek(target * 1_000_000);
                            glib::timeout_add_local_once(Duration::from_secs(6), move || {
                                eprintln!("demo: after seeking at {:.1}s playing={}", stream.timestamp() as f64 / 1e6, stream.is_playing());
                            });
                        });
                    }
                    // KUBECORD_VIDEO_POPOUT: press Pop Out after 20 s.
                    if std::env::var_os("KUBECORD_VIDEO_POPOUT").is_some() {
                        let app = self.clone();
                        glib::timeout_add_local_once(Duration::from_secs(20), move || {
                            let button = descendants::<gtk::Button>(&app.window.clone().upcast())
                                .into_iter()
                                .find(|button| button.tooltip_text().as_deref() == Some("Pop Out"));
                            if let Some(stream) = descendants::<crate::video_controls::Player>(&app.window.clone().upcast()).first().and_then(|v| v.media_stream()) {
                                eprintln!("demo: before pop out at {:.1}s", stream.timestamp() as f64 / 1e6);
                            }
                            match button {
                                Some(button) => button.emit_clicked(),
                                None => eprintln!("demo: no Pop Out button"),
                            }
                            glib::timeout_add_local_once(Duration::from_secs(4), move || {
                                let windows = gtk::Window::list_toplevels();
                                let playing = windows
                                    .iter()
                                    .filter_map(|w| w.downcast_ref::<gtk::Window>())
                                    .flat_map(|w| descendants::<crate::video_controls::Player>(&w.clone().upcast()))
                                    .filter_map(|video| video.media_stream())
                                    .map(|stream| (stream.timestamp() as f64 / 1e6, stream.is_playing()))
                                    .collect::<Vec<_>>();
                                let inline = descendants::<crate::video_controls::Player>(&app.window.clone().upcast()).len();
                                eprintln!("demo: windows={} videos(position, playing)={playing:?} inline videos left={inline}", windows.len());
                            });
                        });
                    }
                }
            }
            "web-video" => {
                // Links whose sites have a player of their own
                // (KUBECORD_WEB_VIDEOS, `link|player` with spaces between; a
                // `file://` one is a video sent as a file).
                // KUBECORD_WEB_STEPS says what happens when (`2:play:0`,
                // seconds first): `play:<n>` clicks the n-th,
                // `inline:<n>` plays a file in the chat, `react:<n>`
                // draws its message anew, `press:<tooltip>` clicks a button,
                // `hover` shows the player's buttons, `run:<script>` (or
                // `run:@<file>`) runs in the player's page, `state` prints where
                // it is, `channel` opens another, `shot:<file>` saves every
                // window, `quit` ends the program.
                let links = std::env::var("KUBECORD_WEB_VIDEOS").unwrap_or_else(|_| {
                    "https://www.youtube.com/watch?v=aqz-KE-bpKQ|https://www.youtube.com/embed/aqz-KE-bpKQ".to_owned()
                });
                let mut ids = Vec::new();
                for (index, pair) in links.split_whitespace().enumerate() {
                    let (link, player) = pair.split_once('|').unwrap_or((pair, ""));
                    let mut linked = message(id_at(60_000 - 1000 * index as u64, 40 + index as u64), 2 + (index as u64 % 2), link);
                    linked["embeds"] = json!([{
                        "type": "video", "url": link, "title": "A video", "provider": {"name": "The site"},
                        "thumbnail": {"url": "https://i.ytimg.com/vi/aqz-KE-bpKQ/maxresdefault.jpg", "width": 1280, "height": 720},
                        "video": {"url": player, "width": 1280, "height": 720}
                    }]);
                    if link.starts_with("file://") {
                        linked["content"] = json!("");
                        linked["embeds"] = json!([]);
                        // `tall.mp4` and `small.mp4` are what they say.
                        let (width, height) = match link.rsplit('/').next() {
                            Some("tall.mp4") => (720, 1280),
                            Some("small.mp4") => (320, 180),
                            _ => (1280, 720),
                        };
                        linked["attachments"] = json!([{
                            "id": "901", "filename": "clip.mp4", "size": 300000, "url": link, "proxy_url": "",
                            "content_type": "video/mp4", "width": width, "height": height
                        }]);
                    }
                    store.apply("MESSAGE_CREATE", &linked);
                    ids.push(linked["id"].as_str().and_then(|id| id.parse::<Snowflake>().ok()));
                }
                self.open_channel(general.clone());
                let steps = std::env::var("KUBECORD_WEB_STEPS").unwrap_or_else(|_| "2:play:0".to_owned());
                for step in steps.split(',') {
                    let Some((after, what)) = step.split_once(':') else { continue };
                    let (Ok(after), what) = (after.trim().parse::<f64>(), what.to_owned()) else { continue };
                    let (app, ids, store, general, links) = (self.clone(), ids.clone(), store.clone(), general.clone(), links.clone());
                    glib::timeout_add_local_once(Duration::from_secs_f64(after), move || {
                        eprintln!("demo: {after}s {what}");
                        let (what, with) = what.split_once(':').unwrap_or((&what, ""));
                        let number = with.parse::<usize>().unwrap_or(0);
                        let window = app.window.clone().upcast::<gtk::Widget>();
                        match what {
                            "play" => {
                                let frames: Vec<gtk::Overlay> = descendants::<gtk::Overlay>(&window)
                                    .into_iter()
                                    .filter(|frame| frame.has_css_class("kc-video-frame"))
                                    .collect();
                                let picture = frames.get(number).and_then(|frame| frame.child());
                                let Some(picture) = picture else { return eprintln!("demo: no such video") };
                                let controllers = picture.observe_controllers();
                                for click in (0..controllers.n_items())
                                    .filter_map(|index| controllers.item(index).and_downcast::<gtk::GestureClick>())
                                    .filter(|click| click.button() == 1)
                                {
                                    click.emit_by_name::<()>("released", &[&1i32, &10.0f64, &10.0f64]);
                                }
                            }
                            // In the chat, not in the viewer.
                            "inline" => {
                                let frame = descendants::<gtk::Overlay>(&window)
                                    .into_iter()
                                    .filter(|frame| frame.has_css_class("kc-video-frame"))
                                    .nth(number);
                                if let (Some(frame), Some(link)) = (frame, links.split_whitespace().nth(number)) {
                                    let source = crate::video_player::InlineSource::Direct(link.to_owned());
                                    app.play_inline(&frame, Vec::new(), source, link.to_owned());
                                }
                            }
                            "react" => {
                                let Some(message) = ids.get(number).copied().flatten() else { return };
                                store.apply("MESSAGE_REACTION_ADD", &json!({
                                    "channel_id": general.id, "message_id": message, "user_id": "3",
                                    "emoji": {"id": null, "name": "\u{1f44d}"}
                                }));
                                app.reactions_updated(general.id, message);
                            }
                            "press" => {
                                let button = gtk::Window::list_toplevels()
                                    .iter()
                                    .flat_map(descendants::<gtk::Button>)
                                    .find(|button| button.tooltip_text().as_deref() == Some(with));
                                match button {
                                    Some(button) => button.emit_clicked(),
                                    None => eprintln!("demo: no such button"),
                                }
                            }
                            "hover" => {
                                #[cfg(any(windows, feature = "activities"))]
                                crate::web_video::demo_hover();
                                for player in descendants::<crate::video_controls::Player>(&window) {
                                    player.hover();
                                }
                            }
                            #[cfg(any(windows, feature = "activities"))]
                            "run" => match with.strip_prefix('@').map(std::fs::read_to_string) {
                                Some(Ok(script)) => crate::web_video::demo_run(&script),
                                Some(Err(error)) => eprintln!("demo: {with}: {error}"),
                                None => crate::web_video::demo_run(with),
                            },
                            "fill" => {
                                for player in descendants::<crate::video_controls::Player>(&window) {
                                    player.fill_screen();
                                }
                            }
                            "channel" => {
                                let other = store.read(|state| {
                                    state
                                        .channels
                                        .values()
                                        .find(|channel| {
                                            channel.guild_id == general.guild_id && channel.id != general.id && channel.kind == general.kind
                                        })
                                        .cloned()
                                });
                                match other {
                                    Some(other) => app.open_channel(other),
                                    None => eprintln!("demo: no other channel"),
                                }
                            }
                            "state" => {
                                let playing = descendants::<gtk::Overlay>(&window)
                                    .iter()
                                    .filter(|frame| frame.has_css_class("kc-inline-playing"))
                                    .count();
                                eprintln!(
                                    "demo: playing in the chat: {playing}, windows: {}, full screen: {}, web processes: {}",
                                    gtk::Window::list_toplevels().len(),
                                    gtk::Window::list_toplevels()
                                        .iter()
                                        .filter_map(|window| window.downcast_ref::<gtk::Window>())
                                        .filter(|window| window.is_fullscreen())
                                        .count(),
                                    web_processes()
                                );
                                for player in gtk::Window::list_toplevels()
                                    .iter()
                                    .flat_map(descendants::<crate::video_controls::Player>)
                                {
                                    let Some(stream) = player.media_stream() else { continue };
                                    eprintln!(
                                        "demo: a video at {:.1}s of {:.1}s, {}x{}, playing: {}, prepared: {}, error: {:?}",
                                        stream.timestamp() as f64 / 1e6,
                                        stream.duration() as f64 / 1e6,
                                        stream.intrinsic_width(),
                                        stream.intrinsic_height(),
                                        stream.is_playing(),
                                        stream.is_prepared(),
                                        stream.error().map(|error| error.to_string())
                                    );
                                }
                            }
                            "shot" => {
                                // Between two frames there may be nothing to
                                // draw from: tried again then.
                                let (path, tries) = (with.to_owned(), std::cell::Cell::new(0));
                                glib::timeout_add_local(Duration::from_millis(60), move || {
                                    let mut whole = true;
                                    for (index, window) in gtk::Window::list_toplevels()
                                        .into_iter()
                                        .filter_map(|window| window.downcast::<gtk::Window>().ok())
                                        .filter(|window| window.is_visible())
                                        .enumerate()
                                    {
                                        let path = format!("{path}-{index}.png");
                                        if let Err(error) = crate::app::save_window_png(&window, std::path::Path::new(&path)) {
                                            whole = false;
                                            if tries.get() == 20 {
                                                eprintln!("demo: {path}: {error}");
                                            }
                                        }
                                    }
                                    tries.set(tries.get() + 1);
                                    if whole || tries.get() > 20 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
                                });
                            }
                            "quit" => std::process::exit(0),
                            _ => eprintln!("demo: no such step"),
                        }
                    });
                }
            }
            // Audio files, one of them (KUBECORD_DEMO_AUDIO) opened halfway.
            "audio-files" => {
                let file = std::env::var("KUBECORD_DEMO_AUDIO").unwrap_or_default();
                for (n, (name, url)) in [("a rather long name of a song.mp3", "https://cdn.discordapp.com/attachments/1/901/a.mp3".to_owned()), ("comm_hdr.wav", format!("file://{file}"))].into_iter().enumerate() {
                    let mut posted = message(id_at(60_000 - n as u64 * 1000, 30), 2, "");
                    posted["attachments"] = json!([{
                        "id": format!("90{n}"), "filename": name, "size": 2_500_000, "url": url, "proxy_url": "", "content_type": "audio/wav"
                    }]);
                    store.apply("MESSAGE_CREATE", &posted);
                }
                self.open_channel(general.clone());
            }
            "voice-messages" => {
                // A voice message, and recording another (from a test tone).
                use base64::Engine as _;
                let waveform: Vec<u8> = (0..120).map(|i: u32| ((i * 37 % 200) + 40 + (i % 7) * 2) as u8).collect();
                let mut posted = message(id_at(60_000, 30), 2, "");
                posted["flags"] = json!(8192);
                posted["attachments"] = json!([{
                    "id": "900", "filename": "voice-message.ogg", "size": 30000,
                    "url": "https://cdn.discordapp.com/attachments/1/900/voice-message.ogg",
                    "proxy_url": "", "content_type": "audio/ogg", "duration_secs": 14.6,
                    "waveform": base64::engine::general_purpose::STANDARD.encode(&waveform)
                }]);
                store.apply("MESSAGE_CREATE", &posted);
                self.open_channel(general.clone());
                // SAFETY: set before any thread reads the environment for it.
                unsafe { std::env::set_var("KUBECORD_TEST_MIC", "audiotestsrc is-live=true wave=pink-noise volume=0.4") };
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(600), move || app.record_voice_message());
            }
            "stickers" | "sticker-picker" => {
                // A Lottie sticker, a join to wave at; with `sticker-picker`,
                // the picker (packs from KUBECORD_DEMO_PACKS).
                let mut posted = message(id_at(120_000, 30), 3, "");
                posted["sticker_items"] = json!([{"id": "749054660769218631", "name": "Wave", "format_type": 3}]);
                store.apply("MESSAGE_CREATE", &posted);
                let mut joined = message(id_at(60_000, 30), 4, "");
                joined["type"] = json!(7);
                store.apply("MESSAGE_CREATE", &joined);
                self.open_channel(general.clone());
                if mode == "sticker-picker" {
                    if let Some(json) = std::env::var("KUBECORD_DEMO_PACKS").ok().and_then(|path| std::fs::read_to_string(path).ok()) {
                        crate::stickers::demo_packs(&json);
                    }
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                        let anchor = app.attach_button.clone().upcast::<gtk::Widget>();
                        let Some(popover) = app.show_sticker_picker(&anchor) else {
                            eprintln!("demo: no sticker picker");
                            return;
                        };
                        popover.set_autohide(false);
                        // A popover is its own surface: saved beside the window.
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                                if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.popover.png"))) {
                                    eprintln!("demo: could not save the sticker picker: {error}");
                                }
                            });
                        }
                    });
                }
            }
            "inbox" | "inbox-clear" => {
                FAKE_REST.set(true);
                for index in 0..90u64 {
                    let mut unread = message(id_at(600_000 - index * 6000, index), 2 + index % 3, &format!("Unread **{index}** with [a link](https://example.com)"));
                    unread["channel_id"] = json!((602 + index % 18).to_string());
                    store.apply("MESSAGE_CREATE", &unread);
                }
                self.open_channel(general.clone());
                if mode == "inbox-clear" {
                    self.demo_inbox_clear(&store, GUILD);
                    return;
                }
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                    app.show_inbox();
                    let inbox = app.inbox_button.last_child().and_downcast::<gtk::Popover>();
                    if std::env::var("KUBECORD_INBOX_TAB").as_deref() == Ok("mentions")
                        && let Some(inbox) = &inbox
                    {
                        let mut stack = None;
                        let mut filter = None;
                        let mut pending: Vec<gtk::Widget> = inbox.child().into_iter().collect();
                        while let Some(widget) = pending.pop() {
                            if let Some(found) = widget.downcast_ref::<gtk::Stack>() {
                                stack = Some(found.clone());
                            }
                            if let Some(found) = widget.downcast_ref::<gtk::MenuButton>() {
                                filter = Some(found.clone());
                            }
                            let mut child = widget.first_child();
                            while let Some(next) = child {
                                child = next.next_sibling();
                                pending.push(next);
                            }
                        }
                        if let Some(stack) = stack {
                            stack.set_visible_child_name("mentions");
                        }
                        if let (Some(filter), Ok(path)) = (filter, std::env::var("KUBECORD_SCREENSHOT")) {
                            glib::timeout_add_local_once(Duration::from_millis(800), move || {
                                filter.popup();
                                let popover = filter.popover();
                                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                                    if let Some(popover) = popover
                                        && let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.filters.png")))
                                    {
                                        eprintln!("demo: could not save the filters: {error}");
                                    }
                                });
                            });
                        }
                    }
                    // A popover is its own surface: saved beside the window.
                    if let (Ok(path), Some(popover)) = (std::env::var("KUBECORD_SCREENSHOT"), inbox) {
                        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                            if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.popover.png"))) {
                                eprintln!("demo: could not save the inbox: {error}");
                            }
                        });
                    }
                });
            }
            "requests" | "request-dm" => {
                // Two message requests (one Discord took for spam); with
                // `request-dm`, the first one open.
                FAKE_REST.set(true);
                for (channel, user, name, spam) in [("880", "88", "newperson", false), ("881", "89", "freenitro", true)] {
                    store.apply("CHANNEL_CREATE", &json!({"id": channel, "type": 1, "is_message_request": true, "is_spam": spam,
                        "recipients": [{"id": user, "username": name, "global_name": name}]}));
                    let mut first = message(id_at(30_000, 9), user.parse().unwrap_or(88), if spam {
                        "free nitro!! click here discord-gift.example"
                    } else {
                        "Hey! We met at the meetup last week, wanted to share those slides."
                    });
                    first["channel_id"] = json!(channel);
                    first["guild_id"] = json!(null);
                    store.apply("MESSAGE_CREATE", &first);
                }
                self.open_home();
                let app = self.clone();
                let open_dm = mode == "request-dm";
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    if open_dm {
                        app.open_request_demo(Snowflake::new(880));
                    } else {
                        app.show_message_requests();
                    }
                });
            }
            "history-top" => {
                // Scroll to the top once: one page of older messages should
                // load and the view stay where it was, not keep loading.
                let older: Vec<kc_state::Message> = (0..200u64)
                    .filter_map(|n| {
                        let value = message(id_at((300 + n) * 3_600_000, n), 2 + n % 3, &format!("Older message {n}"));
                        serde_json::from_value(value).ok()
                    })
                    .collect();
                store.load_history(general.id, older);
                self.open_channel(general.clone());
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let rows = app.chat.borrow().rows.len();
                    eprintln!("history-top: rows before={rows}");
                    app.messages_scroll.vadjustment().set_value(0.0);
                    for ms in [400u64, 1200, 2500] {
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                            let rows = app.chat.borrow().rows.len();
                            let value = app.messages_scroll.vadjustment().value();
                            eprintln!("history-top: +{ms}ms rows={rows} value={value:.0}");
                        });
                    }
                });
            }
            "chat-extras" | "chat-reactors" | "reaction-stays" | "view-raw" => {
                // The Chat features: previews of linked messages (one
                // loaded, one in a channel never loaded, which the demo
                // cannot fetch, so it shows nothing), reactions with the
                // reactors' faces, a voice message with its Download
                // button; `chat-reactors` also shows who reacted (saved to
                // `<screenshot>.menu.png`), `view-raw` a message's View Raw.
                self.capture.borrow_mut().who_reacted_inline = true;
                let general_id = Snowflake::new(GENERAL);
                let linked = store.read(|state| {
                    state.messages.get(&general_id).map(|buffer| buffer.messages()[buffer.messages().len() - 4].id)
                });
                let Some(linked) = linked else {
                    return;
                };
                let reacted = id_at(120_000, 30);
                let mut posted = message(
                    reacted,
                    3,
                    &format!(
                        "As said before: https://discord.com/channels/{GUILD}/{GENERAL}/{linked} and \
                         https://canary.discord.com/channels/{GUILD}/602/{}",
                        id_at(7_200_000, 1)
                    ),
                );
                posted["reactions"] = json!([
                    {"count": 5, "me": true, "emoji": {"name": "👍"}, "count_details": {"normal": 5, "burst": 0}},
                    {"count": 2, "me": false, "emoji": {"name": "🎉"}}
                ]);
                let users: Vec<kc_state::User> = [(ME, "demo", "Demo User"), (ADA, "ada", "Ada"), (GRACE, "grace", "Grace")]
                    .iter()
                    .filter_map(|(id, name, global)| {
                        serde_json::from_value(json!({"id": id.to_string(), "username": name, "global_name": global})).ok()
                    })
                    .collect();
                crate::who_reacted::demo_seed(account, Snowflake::new(reacted), "👍", 5, users.clone());
                crate::who_reacted::demo_seed(account, Snowflake::new(reacted), "🎉", 2, users[1..].to_vec());
                store.apply("MESSAGE_CREATE", &posted);
                use base64::Engine as _;
                let waveform: Vec<u8> = (0..120).map(|i: u32| ((i * 37 % 200) + 40 + (i % 7) * 2) as u8).collect();
                let mut voice = message(id_at(60_000, 31), 2, "");
                voice["flags"] = json!(8192);
                voice["attachments"] = json!([{
                    "id": "900", "filename": "voice-message.ogg", "size": 30000,
                    "url": "https://cdn.discordapp.com/attachments/1/900/voice-message.ogg",
                    "proxy_url": "", "content_type": "audio/ogg", "duration_secs": 14.6,
                    "waveform": base64::engine::general_purpose::STANDARD.encode(&waveform)
                }]);
                store.apply("MESSAGE_CREATE", &voice);
                self.open_channel(general.clone());
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || match mode.as_str() {
                    "view-raw" => app.show_raw(crate::view_raw::RawTarget::Message {
                        channel_id: general_id,
                        message_id: Snowflake::new(reacted),
                    }),
                    // Clicking a reaction others have too: it must stay the
                    // same chip, only its number changing.
                    "reaction-stays" => {
                        let chips = |app: &Rc<AppState>| -> Vec<gtk::ToggleButton> {
                            descendants::<gtk::ToggleButton>(&app.window.clone().upcast())
                                .into_iter()
                                .filter(|chip| chip.has_css_class("kc-reaction"))
                                .collect()
                        };
                        let says = |chip: &gtk::ToggleButton| {
                            descendants::<gtk::Label>(chip.upcast_ref())
                                .iter()
                                .find(|label| label.has_css_class("kc-reaction-count"))
                                .map(|label| label.text().to_string())
                        };
                        let before = chips(&app);
                        let react = |kind: &str, user: u64, emoji: &str| {
                            store.apply(kind, &json!({"channel_id": general_id.to_string(), "message_id": reacted.to_string(),
                                "user_id": user.to_string(), "emoji": {"id": null, "name": emoji}}));
                            app.reactions_updated(general_id, Snowflake::new(reacted));
                        };
                        let mut faults = Vec::new();
                        react("MESSAGE_REACTION_ADD", ME, "\u{1f389}");
                        let after = chips(&app);
                        if before.len() != 2 || before != after {
                            faults.push("a reaction was made anew");
                        }
                        if !after.get(1).is_some_and(|chip| chip.is_active() && says(chip).as_deref() == Some("3")) {
                            faults.push("ours was not counted");
                        }
                        react("MESSAGE_REACTION_REMOVE", ME, "\u{1f389}");
                        react("MESSAGE_REACTION_ADD", ADA, "\u{1f525}");
                        let after = chips(&app);
                        if after.len() != 3 || after[..2] != before[..] || before[1].is_active() || says(&before[1]).as_deref() != Some("2") {
                            faults.push("a new one did not come last, or ours did not go");
                        }
                        react("MESSAGE_REACTION_REMOVE", ADA, "\u{1f525}");
                        if chips(&app) != before {
                            faults.push("one nobody has any more stayed");
                        }
                        for fault in &faults {
                            eprintln!("reaction-stays: FAULT {fault}");
                        }
                        eprintln!("reaction-stays: {}", if faults.is_empty() { "PASS" } else { "FAIL" });
                    }
                    "chat-reactors" => {
                        let chip = descendants::<gtk::ToggleButton>(&app.window.clone().upcast())
                            .into_iter()
                            .find(|chip| chip.has_css_class("kc-reaction"));
                        let Some(chip) = chip else {
                            eprintln!("demo: no reaction");
                            return;
                        };
                        let popover = app.demo_reactors_popover(chip.upcast_ref(), "👍", general_id, 5, users);
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                                if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.menu.png"))) {
                                    eprintln!("demo: could not save who reacted: {error}");
                                }
                            });
                        }
                    }
                    _ => {}
                });
            }
            // A server's space is not a channel: not listed; opened by a
            // link to it, it says so and offers nothing to write in.
            "server-space" => {
                let space = Snowflake::new(77_600);
                store.apply("CHANNEL_CREATE", &json!({"id": space.to_string(), "type": 20, "name": "space",
                    "guild_id": general.guild_id, "position": -1}));
                if let Some(channel) = store.read(|state| state.channels.get(&space).cloned()) {
                    self.open_channel(channel);
                }
            }
            "history-failed" | "history-refused" => {
                // A DM whose messages did not come.
                self.open_channel(general.clone());
                let (app, channel) = (self.clone(), Snowflake::new(77_500));
                store.apply("CHANNEL_CREATE", &json!({"id": channel.to_string(), "type": 1,
                    "recipients": [{"id": "77501", "username": "grace"}]}));
                self.with_session_mut(|session| session.fetched.insert(channel));
                if let Some(dm) = store.read(|state| state.channels.get(&channel).cloned()) {
                    self.open_channel(dm);
                }
                if let Some((account, ..)) = app.active() {
                    app.history_failed(account, channel, mode == "history-refused");
                    // Redrawn later, it still says so.
                    glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || app.redraw_times());
                }
            }
            "embed" => {
                // Your own message with a link preview (hover it for the ×).
                let mut posted = message(id_at(30_000, 31), ME, "https://example.com/kubecord");
                posted["embeds"] = json!([{"type": "rich", "url": "https://example.com/kubecord", "title": "Kubecord",
                    "description": "A native Discord client in GTK4 and libadwaita.", "color": 0x5865f2,
                    "provider": {"name": "example.com"}}]);
                store.apply("MESSAGE_CREATE", &posted);
                self.open_channel(general.clone());
            }
            "soundboard" => {
                // In the lounge, with the soundboard open: Discord's sounds
                // and the server's own.
                store.apply("VOICE_STATE_UPDATE", &json!({"user_id": ME.to_string(), "channel_id": LOUNGE.to_string(),
                    "guild_id": GUILD.to_string(), "session_id": "x"}));
                store.apply("SOUNDBOARD_SOUNDS", &json!({"guild_id": GUILD.to_string(), "soundboard_sounds": [
                    {"sound_id": "950", "name": "airhorn", "volume": 1.0, "emoji_name": "📯", "guild_id": GUILD.to_string(), "available": true},
                    {"sound_id": "951", "name": "sad trombone", "volume": 0.8, "emoji_name": "🎺", "guild_id": GUILD.to_string(), "available": true},
                    {"sound_id": "952", "name": "bonk", "volume": 1.0, "emoji_name": "🔨", "guild_id": GUILD.to_string(), "available": true}
                ]}));
                let defaults = ["quack 🦆", "airhorn 🔊", "cricket 🦗", "golf clap 👏", "sad horn 🎺", "ba dum tss 🥁"]
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        let (name, emoji) = entry.rsplit_once(' ').unwrap_or((entry, ""));
                        kc_state::SoundboardSound {
                            sound_id: Snowflake::new(index as u64 + 1),
                            name: name.to_owned(),
                            volume: 1.0,
                            emoji_name: Some(emoji.to_owned()),
                            available: true,
                            ..kc_state::SoundboardSound::default()
                        }
                    })
                    .collect();
                crate::soundboard::demo_defaults(defaults);
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: Some(Snowflake::new(GUILD)),
                        channel_id: Snowflake::new(LOUNGE),
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: false,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                self.render_voice_panel();
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2000), move || {
                    let anchor = app.voice_soundboard.clone().upcast::<gtk::Widget>();
                    if let (Some(popover), Ok(path)) = (app.show_soundboard(&anchor), std::env::var("KUBECORD_SCREENSHOT")) {
                        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                            if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.popover.png"))) {
                                eprintln!("demo: could not save the soundboard: {error}");
                            }
                        });
                    }
                });
            }
            "stage" => {
                // A live stage: two speakers, a raised hand, an audience.
                store.apply("CHANNEL_CREATE", &json!({"id": "790", "type": 13, "guild_id": GUILD.to_string(),
                    "name": "Town Hall", "position": 40}));
                store.apply("STAGE_INSTANCE_CREATE", &json!({"id": "791", "guild_id": GUILD.to_string(),
                    "channel_id": "790", "topic": "Kubecord 1.0 planning", "privacy_level": 2}));
                for (user, suppress, hand) in [(ADA, false, false), (GRACE, false, false), (4u64, true, true), (ME, true, false)] {
                    store.apply("VOICE_STATE_UPDATE", &json!({"user_id": user.to_string(), "channel_id": "790",
                        "guild_id": GUILD.to_string(), "session_id": "x", "suppress": suppress,
                        "request_to_speak_timestamp": if hand { json!("2026-11-23T04:00:00Z") } else { json!(null) }}));
                }
                let stage = store.read(|state| state.channels.get(&Snowflake::new(790)).cloned());
                if let Some(stage) = stage {
                    self.voice_channel_clicked(stage);
                }
            }
            "polls" | "poll-create" | "poll-click" | "poll-vote" => {
                // A poll waiting for a vote, one voted in, one over; with
                // `poll-create`, the Create Poll dialog.
                let answers = json!([
                    {"answer_id": 1, "poll_media": {"text": "Pizza", "emoji": {"name": "🍕"}}},
                    {"answer_id": 2, "poll_media": {"text": "Sushi", "emoji": {"name": "🍣"}}},
                    {"answer_id": 3, "poll_media": {"text": "Tacos"}}
                ]);
                let later = kc_state::time::millis_to_iso(unix_millis_now() + 5 * 3_600_000);
                let polls = [
                    ("Lunch today?", json!(null), later.clone(), false),
                    ("Which games tonight?", json!({"is_finalized": false, "answer_counts": [
                        {"id": 1, "count": 4, "me_voted": true}, {"id": 2, "count": 2, "me_voted": false}, {"id": 3, "count": 1, "me_voted": false}]}), later, true),
                    ("Best pizza topping?", json!({"is_finalized": true, "answer_counts": [
                        {"id": 1, "count": 2, "me_voted": false}, {"id": 2, "count": 7, "me_voted": false}, {"id": 3, "count": 3, "me_voted": false}]}),
                        kc_state::time::millis_to_iso(unix_millis_now() - 3_600_000), false),
                ];
                for (index, (question, results, expiry, multi)) in polls.into_iter().enumerate() {
                    let mut posted = message(id_at((3 - index as u64) * 60_000, 30), 2 + index as u64, "");
                    posted["poll"] = json!({"question": {"text": question}, "answers": answers, "expiry": expiry,
                        "allow_multiselect": multi, "layout_type": 1, "results": results});
                    store.apply("MESSAGE_CREATE", &posted);
                }
                self.open_channel(general.clone());
                if mode == "poll-vote" {
                    // Pick an answer of the first poll and press Vote, then
                    // Remove Vote; the view must stay where it was.
                    FAKE_REST.set(true);
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let adjustment = app.messages_scroll.vadjustment();
                        let up = std::env::var("KUBECORD_POLL_UP").ok().and_then(|up| up.parse::<f64>().ok()).unwrap_or(150.0);
                        adjustment.set_value(adjustment.upper() - adjustment.page_size() - up);
                        fn find(widget: &gtk::Widget, test: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
                            if test(widget) {
                                return Some(widget.clone());
                            }
                            let mut child = widget.first_child();
                            while let Some(current) = child {
                                if let Some(found) = find(&current, test) {
                                    return Some(found);
                                }
                                child = current.next_sibling();
                            }
                            None
                        }
                        let button = |label: &'static str| {
                            let app = app.clone();
                            move || {
                                find(app.messages_column.upcast_ref(), &|widget| {
                                    widget.downcast_ref::<gtk::Button>().and_then(gtk::Button::label).is_some_and(|text| text == label)
                                        && widget.is_sensitive()
                                })
                                .and_then(|widget| widget.downcast::<gtk::Button>().ok())
                            }
                        };
                        let report = {
                            let app = app.clone();
                            move |step: &str| {
                                let adjustment = app.messages_scroll.vadjustment();
                                eprintln!(
                                    "poll-vote: {step} value={:.0} bottom={:.0}",
                                    adjustment.value(),
                                    adjustment.upper() - adjustment.page_size()
                                );
                            }
                        };
                        let (vote, remove) = (button("Vote"), button("Remove Vote"));
                        let app2 = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(400), move || {
                            report("start");
                            if let Some(answer) = find(app2.messages_column.upcast_ref(), &|widget| {
                                widget.has_css_class("kc-poll-answer") && widget.is_sensitive()
                            })
                            .and_then(|widget| widget.downcast::<gtk::ToggleButton>().ok())
                            {
                                answer.grab_focus();
                                answer.set_active(true);
                            }
                            let report2 = report.clone();
                            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                                report2("picked");
                                if let Some(vote) = vote() {
                                    vote.grab_focus();
                                    vote.emit_clicked();
                                }
                                let report3 = report2.clone();
                                glib::timeout_add_local_once(Duration::from_millis(900), move || {
                                    report3("voted");
                                    if let Some(remove) = remove() {
                                        remove.grab_focus();
                                        remove.emit_clicked();
                                    }
                                    let report4 = report3.clone();
                                    glib::timeout_add_local_once(Duration::from_millis(900), move || report4("removed"));
                                });
                            });
                        });
                    });
                }
                if mode == "poll-click" {
                    // Scrolled up a little, click an answer of the first
                    // poll; the view must not move.
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let adjustment = app.messages_scroll.vadjustment();
                        let up = std::env::var("KUBECORD_POLL_UP").ok().and_then(|up| up.parse::<f64>().ok()).unwrap_or(150.0);
                        adjustment.set_value(adjustment.upper() - adjustment.page_size() - up);
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            fn find(widget: &gtk::Widget) -> Option<gtk::ToggleButton> {
                                if widget.has_css_class("kc-poll-answer") && widget.is_sensitive() {
                                    return widget.clone().downcast().ok();
                                }
                                let mut child = widget.first_child();
                                while let Some(current) = child {
                                    if let Some(found) = find(&current) {
                                        return Some(found);
                                    }
                                    child = current.next_sibling();
                                }
                                None
                            }
                            let before = app.messages_scroll.vadjustment().value();
                            if let Some(answer) = find(app.messages_column.upcast_ref()) {
                                answer.grab_focus();
                                answer.set_active(true);
                            } else {
                                eprintln!("poll-click: no answer found");
                            }
                            let app = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(800), move || {
                                let after = app.messages_scroll.vadjustment().value();
                                let bottom = app.messages_scroll.vadjustment().upper() - app.messages_scroll.vadjustment().page_size();
                                eprintln!("poll-click: before={before:.0} after={after:.0} bottom={bottom:.0}");
                            });
                        });
                    });
                }
                if mode == "poll-create" {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(600), move || app.show_create_poll());
                }
            }
            "search-complete" => {
                // Typing KUBECORD_SEARCH_TYPE into the search box: its
                // autocomplete, saved as <screenshot>.menu.png.
                self.open_channel(general.clone());
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    app.search_entry.grab_focus();
                    let text = std::env::var("KUBECORD_SEARCH_TYPE").unwrap_or_else(|_| "fr".to_owned());
                    app.search_entry.set_text(&text);
                    app.search_entry.set_position(-1);
                    app.search_entry.connect_changed(|entry| eprintln!("demo: the search box says {:?}", entry.text()));
                    glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                        let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") else { return };
                        let popover = app.search_entry.parent().and_then(|around| around.last_child()).and_downcast::<gtk::Popover>();
                        match popover {
                            Some(popover) if popover.is_visible() => {
                                let path = format!("{path}.menu.png");
                                if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&path)) {
                                    eprintln!("demo: could not save the dropdown: {error}");
                                }
                            }
                            _ => eprintln!("demo: no dropdown showing"),
                        }
                    });
                });
            }
            "search-hold" => {
                // Scrolled up a little, the side panel opens and closes: the
                // message at the top of the view must stay put.
                self.open_channel(general.clone());
                let app = self.clone();
                let top_row = move |app: &Rc<AppState>| -> String {
                    let value = app.messages_scroll.vadjustment().value();
                    app.chat
                        .borrow()
                        .rows
                        .iter()
                        .find_map(|entry| {
                            let bounds = entry.row.compute_bounds(&app.messages_column)?;
                            (f64::from(bounds.y() + bounds.height()) > value)
                                .then(|| format!("{} at {:.0}", entry.id, f64::from(bounds.y()) - value))
                        })
                        .unwrap_or_default()
                };
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    let adjustment = app.messages_scroll.vadjustment();
                    adjustment.set_value((adjustment.upper() - adjustment.page_size() - 700.0).max(0.0));
                    let app2 = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(500), move || {
                        eprintln!("demo: hold before: {}", top_row(&app2));
                        app2.demo_search("cats", Vec::new());
                        let app3 = app2.clone();
                        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                            eprintln!("demo: hold with panel: {}", top_row(&app3));
                            app3.close_search();
                            let app4 = app3.clone();
                            glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                                eprintln!("demo: hold after close: {}", top_row(&app4));
                            });
                        });
                    });
                });
            }
            "search-focus" => {
                // Clicking into the search box: the panel opens on its hints.
                self.open_channel(general.clone());
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    app.search_entry.grab_focus();
                });
            }
            "search" | "search-filters" => {
                // Search results for typed filters, answered locally; with
                // `search-filters`, the Filters dialog over them.
                self.open_channel(general.clone());
                let results: Vec<kc_state::Message> = ["the cat photo from yesterday", "cats are great", "look at this cat"]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, text)| {
                        serde_json::from_value(message(id_at((index as u64 + 1) * 3_600_000, 20), 2 + index as u64 % 2, text)).ok()
                    })
                    .collect();
                let app = self.clone();
                let filters = mode == "search-filters";
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    app.demo_search("from:ada has:image in:general before:2026-12-01 cats", results);
                    if filters {
                        app.show_search_filters();
                    }
                });
            }
            "sidebar-chat" => {
                // The chat button on a voice channel's sidebar row, clicked
                // three times: its chat opens, closes and opens again.
                self.open_channel(general.clone());
                let app = self.clone();
                glib::spawn_future_local(async move {
                    for open in [true, false, true] {
                        glib::timeout_future(Duration::from_millis(900)).await;
                        // The row may have been made anew.
                        let mut child = app.channel_box.first_child();
                        let mut chat = None;
                        while let Some(widget) = child {
                            if widget.has_css_class("kc-channel-row")
                                && widget.first_child().is_some_and(|row| row.widget_name() == format!("channel-{LOUNGE}"))
                            {
                                chat = widget.last_child().and_downcast::<gtk::Button>();
                            }
                            child = widget.next_sibling();
                        }
                        let Some(chat) = chat else {
                            eprintln!("sidebar-chat: FAULT no chat button on the Lounge row");
                            return;
                        };
                        chat.emit_clicked();
                        glib::timeout_future(Duration::from_millis(500)).await;
                        let right = app.side_chat.get() == open
                            && app.chat_box.is_mapped() == open
                            && app.with_session(|session| session.selected_channel) == Some(Some(Snowflake::new(LOUNGE)));
                        eprintln!("sidebar-chat: {}the chat is {}", if right { "" } else { "FAULT " }, if open { "open" } else { "closed" });
                    }
                });
            }
            "voice-side-chat" => {
                // A voice channel with its text chat beside the call.
                for (index, text) in ["anyone joining?", "in a sec", "my mic is muted, typing here instead", "👍"]
                    .into_iter()
                    .enumerate()
                {
                    let mut posted = message(id_at((4 - index as u64) * 60_000, 10), 2 + index as u64 % 3, text);
                    posted["channel_id"] = json!(LOUNGE.to_string());
                    store.apply("MESSAGE_CREATE", &posted);
                }
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    app.side_chat_toggle.set_active(true);
                });
            }
            "voice-joined" | "share-menu" | "share-settings" | "call-menus" => {
                store.apply(
                    "VOICE_STATE_UPDATE",
                    &json!({"user_id": ME.to_string(), "channel_id": LOUNGE.to_string(),
                            "guild_id": GUILD.to_string(), "session_id": "x"}),
                );
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: Some(Snowflake::new(GUILD)),
                        channel_id: Snowflake::new(LOUNGE),
                        muted: true,
                        deafened: true,
                        camera: false,
                        streaming: false,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                if mode.starts_with("share-") {
                    // Sharing, with the share button's menu or dialog open.
                    self.with_session_mut(|session| {
                        if let Some(voice) = &mut session.voice {
                            voice.streaming = true;
                        }
                    });
                    let account = self.model.borrow().active;
                    *self.live_stream.borrow_mut() = account.map(|account| crate::share_menu::LiveStream {
                        account,
                        prefs: self.capture.borrow().clone(),
                        camera: false,
                    });
                }
                self.render_voice_panel();
                // The call controls, as hovering the call shows them.
                self.call_bar.show_now();
                if mode == "call-menus" {
                    self.demo_call_menus();
                }
                if mode == "share-settings" {
                    self.show_live_settings();
                } else if mode == "share-menu" {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                        app.call_bar.show_now();
                        if let Some(menu) = app.call_bar.open_share_menu() {
                            save_menu(menu);
                        }
                    });
                }
            }
            "profile" | "profile-avatar" => {
                // Ada's profile: on her phone and the web (the phone for a
                // dot, "Mobile, Web" under her name), a bio, and linked
                // accounts (made up; the demo asks Discord for nothing).
                store.apply(
                    "PRESENCE_UPDATE",
                    &json!({"user": {"id": "2"}, "guild_id": GUILD.to_string(), "status": "online",
                            "activities": if std::env::var_os("KUBECORD_DEMO_PLAYS").is_some() {
                                json!([{"type": 0, "name": "Celeste", "details": "Chapter 7", "state": "B-Side", "id": "a",
                                    "timestamps": {"start": kc_state::time::unix_millis_now() - 3_723_000}}])
                            } else { json!([]) },
                            "client_status": {"mobile": "online", "web": "online"}}),
                );
                let profile = json!({
                    "user": {"id": "2", "username": "ada", "global_name": "Ada"},
                    "user_profile": {"bio": "Counting engines since 1843.", "pronouns": "she/her"},
                    "connected_accounts": [
                        {"type": "github", "id": "1", "name": "ada-lovelace", "verified": true},
                        {"type": "steam", "id": "76561198000000000", "name": "AnalyticalAda", "verified": true},
                        {"type": "spotify", "id": "adal", "name": "Ada", "verified": true},
                        {"type": "mastodon", "id": "3", "name": "@ada@example.social", "verified": false},
                        {"type": "xbox", "id": "4", "name": "Enchantress", "verified": true}
                    ],
                    // `KUBECORD_DEMO_BOARD`: with a Board, which it opens on.
                    "widgets": if std::env::var_os("KUBECORD_DEMO_BOARD").is_some() { crate::profile::made_up_board() } else { json!([]) },
                    "mutual_guilds": [], "mutual_friends": []
                });
                if let Some((_, http, _)) = self.active() {
                    for guild in [None, Some(Snowflake::new(GUILD))] {
                        http.seed_profile(Snowflake::new(ADA), guild, profile.clone());
                    }
                    http.seed_outbox(Snowflake::new(ADA), crate::profile::made_up_outbox());
                }
                self.open_channel(general);
                let app = self.clone();
                let avatar = mode == "profile-avatar";
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    let anchor = app.window.clone().upcast::<gtk::Widget>();
                    app.show_profile(Snowflake::new(ADA), &anchor);
                    if avatar {
                        app.profile_avatar_check();
                    }
                    // `KUBECORD_DEMO_SCROLL`: the card scrolled to its end
                    // (Connections) for the screenshot.
                    if std::env::var_os("KUBECORD_DEMO_SCROLL").is_some() {
                        let window = app.window.clone();
                        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                            fn scroll_all(widget: &gtk::Widget) {
                                if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>() {
                                    let adjustment = scroll.vadjustment();
                                    adjustment.set_value(adjustment.upper());
                                }
                                let mut child = widget.first_child();
                                while let Some(current) = child {
                                    scroll_all(&current);
                                    child = current.next_sibling();
                                }
                            }
                            scroll_all(window.upcast_ref());
                        });
                    }
                });
            }
            "mobile" => {
                // Ada on her phone only (a phone for a dot), Grace on both
                // (a dot), in the member list.
                for (user, devices) in [("2", json!({"mobile": "online"})), ("3", json!({"mobile": "online", "desktop": "online"}))] {
                    store.apply(
                        "PRESENCE_UPDATE",
                        &json!({"user": {"id": user}, "guild_id": GUILD.to_string(), "status": "online",
                                "activities": [], "client_status": devices}),
                    );
                }
                self.open_channel(general);
            }
            // The DM list with statuses: Ada's long enough to need two
            // lines, the group's a member count.
            "dm-status" | "dm-status-tall" => {
                // `-tall`: rows given more height than their text needs,
                // as larger avatars or another font do, so the status has
                // room for its second line.
                if mode == "dm-status-tall" {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                        let mut taller = 0;
                        for row in descendants::<gtk::Overlay>(&app.channel_box.clone().upcast()) {
                            if row.has_css_class("kc-dm-row") {
                                row.set_size_request(-1, 92);
                                taller += 1;
                            }
                        }
                        eprintln!("demo: {taller} DM rows made taller");
                    });
                }
                store.apply(
                    "PRESENCE_UPDATE",
                    &json!({"user": {"id": ADA.to_string()}, "status": "online", "client_status": {"desktop": "online"},
                            "activities": [{"type": 4, "name": "Custom Status",
                                            "state": "dude on the move thanks for asking, back in a bit"}]}),
                );
                self.open_home();
            }
            "rail" | "rail-sorted" | "rail-drop" | "rail-drag" => {
                // More servers, in folders: "Games" (red, closed, three
                // servers), an unnamed open folder of two, and two loose.
                let names = ["Rust", "Gaming Night", "Speedrun", "Minecraft", "Art Club", "NixOS", "Music"];
                for (index, name) in names.iter().enumerate() {
                    let id = 510 + index as u64;
                    store.apply(
                        "GUILD_CREATE",
                        &json!({"id": id.to_string(), "name": name, "channels": [],
                                "roles": [], "joined_at": "2024-01-01T00:00:00+00:00"}),
                    );
                }
                let folder = |id: Option<i64>, name: Option<&str>, color: Option<u32>, ids: &[u64]| kc_state::GuildFolder {
                    id,
                    name: name.map(str::to_owned),
                    color,
                    guild_ids: ids.iter().map(|id| Snowflake::new(*id)).collect(),
                };
                store.write(|state| {
                    state.guild_folders = vec![
                        folder(None, None, None, &[GUILD]),
                        folder(Some(7), Some("Games"), Some(0xe74c3c), &[511, 512, 513]),
                        folder(None, None, None, &[510]),
                        folder(Some(8), None, None, &[514, 515]),
                        folder(None, None, None, &[516]),
                    ];
                });
                self.with_session_mut(|session| {
                    session.open_folders.insert(8);
                });
                // Ten times a second: which server a drag marks, and where
                // the pointer is (`scripts/windows/drag.c` drags one).
                if mode == "rail-drag" {
                    let app = self.clone();
                    glib::timeout_add_local(Duration::from_millis(100), move || {
                        app.say_rail_marks();
                        glib::ControlFlow::Continue
                    });
                }
                // Servers as a drag over them shows them (pictures).
                if mode == "rail-drop" {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let slots = crate::rail::descendants(app.window.upcast_ref()).into_iter().filter(|widget| widget.has_css_class("kc-rail-slot"));
                        for (slot, class) in slots.zip(["kc-drop-above", "kc-drop-into", "kc-drop-below"]) {
                            slot.add_css_class(class);
                            slot.set_state_flags(gtk::StateFlags::DROP_ACTIVE, false);
                        }
                    });
                }
                if mode == "rail-sorted" {
                    // Sorting by use on, Music and the open folder pinned,
                    // Art Club drawn hovered (its pin showing).
                    self.update_prefs(|prefs| prefs.auto_sort_servers = true);
                    self.set_server_pins(&std::collections::HashSet::from([
                        crate::rail_drag::RailItem::Guild(Snowflake::new(516)),
                        crate::rail_drag::RailItem::Folder(8),
                    ]));
                    self.sort_servers(true);
                }
                self.render_guilds();
            }
            "stream-viewers" => {
                // You and Ada are both live in the Lounge, you in the call:
                // five people watch yours (two faces, then "+3"), Grace
                // watches Ada's.
                // The rail's server shows the green voice badge.
                for (user, stream) in [(ME, true), (ADA, true), (GRACE, false)] {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": user.to_string(), "channel_id": LOUNGE.to_string(),
                                "guild_id": GUILD.to_string(), "session_id": "x",
                                "self_stream": stream}),
                    );
                }
                let viewers = |owner: u64, ids: &[&str]| {
                    json!({"stream_key": format!("guild:{GUILD}:{LOUNGE}:{owner}"),
                           "channel_id": LOUNGE.to_string(), "viewer_ids": ids, "paused": false})
                };
                store.apply("STREAM_UPDATE", &viewers(ME, &["2", "3", "4", "20", "21"]));
                store.apply("STREAM_UPDATE", &viewers(ADA, &["3"]));
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: Some(Snowflake::new(GUILD)),
                        channel_id: Snowflake::new(LOUNGE),
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: true,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                self.render_voice_panel();
                self.queue_sidebar();
                // You are talking: your rings (tile, row, user bar) light.
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let account = app.model.borrow().active.unwrap_or(0);
                    app.record_speaking(account, Snowflake::new(ME), true);

                });
            }
            "stream-menu" => {
                // Ada is screen-sharing and you are watching her: her user
                // menu then offers Stop Watching and a Stream Volume slider
                // beside the voice one. Saved to `<screenshot>.menu.png`.
                store.apply(
                    "VOICE_STATE_UPDATE",
                    &json!({"user_id": ADA.to_string(), "channel_id": LOUNGE.to_string(),
                            "guild_id": GUILD.to_string(), "session_id": "x", "self_stream": true}),
                );
                store.apply(
                    "VOICE_STATE_UPDATE",
                    &json!({"user_id": ME.to_string(), "channel_id": LOUNGE.to_string(),
                            "guild_id": GUILD.to_string(), "session_id": "x"}),
                );
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: Some(Snowflake::new(GUILD)),
                        channel_id: Snowflake::new(LOUNGE),
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: false,
                        watching: Some(Snowflake::new(ADA)),
                        since: std::time::Instant::now(),
                    });
                });
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                self.render_voice_panel();
                // Open the menu once the window has been sized, so its
                // popover lays out (and can be captured) correctly.
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let anchor = app.window.clone().upcast::<gtk::Widget>();
                    let menu = app.show_user_menu(Snowflake::new(ADA), &anchor, 420.0, 120.0);
                    if let (Some(popover), Ok(path)) = (menu, std::env::var("KUBECORD_SCREENSHOT"))
                    {
                        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                            let path = format!("{path}.menu.png");
                            if let Err(error) =
                                crate::app::save_window_png(&popover, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the menu: {error}");
                            }
                        });
                    }
                });
            }
            mode if mode.starts_with("settings-") || mode == "invite" => {
                FAKE_REST.set(mode != "settings-error");
                // The owner's pages need the owner.
                if matches!(mode, "settings-owner" | "settings-community") {
                    store.apply("GUILD_UPDATE", &json!({"id": GUILD.to_string(), "name": "Demo Server", "owner_id": ME.to_string()}));
                }
                // Some of the server's own emoji and stickers.
                store.apply("GUILD_EMOJIS_UPDATE", &json!({"guild_id": GUILD.to_string(), "emojis": [
                    {"id": "900001", "name": "kubecord", "animated": false},
                    {"id": "900002", "name": "party_parrot", "animated": true},
                    {"id": "900003", "name": "thinking_hard", "animated": false}
                ]}));
                store.apply("SOUNDBOARD_SOUNDS", &json!({"guild_id": GUILD.to_string(), "soundboard_sounds": [
                    {"sound_id": "950", "name": "airhorn", "volume": 1.0, "emoji_name": "📯", "guild_id": GUILD.to_string()},
                    {"sound_id": "951", "name": "sad trombone", "volume": 0.6, "emoji_name": "🎺", "guild_id": GUILD.to_string()}
                ]}));
                store.apply("GUILD_STICKERS_UPDATE", &json!({"guild_id": GUILD.to_string(), "stickers": [
                    {"id": "749054660769218631", "name": "Hello", "tags": "👋", "description": "Says hi", "format_type": 3, "guild_id": GUILD.to_string()}
                ]}));
                self.open_channel(general);
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let guild = Snowflake::new(GUILD);
                    match mode.as_str() {
                        "invite" => app.invite_dialog(guild),
                        "settings-role" => {
                            if let Some(panel) = app.show_server_settings(guild, Some("roles")) {
                                app.role_editor(&panel, Snowflake::new(103));
                            }
                        }
                        "settings-error" => {
                            app.show_server_settings(guild, Some("bans"));
                        }
                        other => {
                            app.show_server_settings(guild, other.strip_prefix("settings-"));
                        }
                    }
                });
            }
            "file" => {
                // A message with a non-image file attachment, so the file
                // card (left-aligned name/size, Download button on the right)
                // can be seen.
                let id = id_at(0, 42);
                store.apply("MESSAGE_CREATE", &file_message(id, ADA));
                self.open_channel(general);
            }
            "wobble" => {
                self.open_channel(general);
                let page = adw::prelude::AdwApplicationWindowExt::content(&self.window);
                if let Some(page) = page.and_downcast::<gtk::Overlay>() {
                    let cards = ["Grace", "Ada", "Linus"].map(|name| {
                        let avatar = self.images.avatar(32, name, None);
                        crate::channel_drag::drag_card(avatar.upcast(), name).upcast()
                    });
                    crate::wobble::demo(&page, cards.into());
                }
            }
            "mosaic" => {
                // Messages of several pictures (files as for `media`):
                // KUBECORD_MOSAIC lists each message's, `w` wide, `t` tall,
                // `s` a wide spoiler, `v` a video.
                let dir = std::env::var("KUBECORD_DEMO_MEDIA").unwrap_or_else(|_| "/tmp".to_owned());
                let sets = std::env::var("KUBECORD_MOSAIC").unwrap_or_else(|_| "ww,twv,wsttw".to_owned());
                for (at, set) in sets.split(',').enumerate() {
                    let files: Vec<serde_json::Value> = set
                        .chars()
                        .enumerate()
                        .map(|(index, shape)| {
                            let (name, path, kind, width, height) = match shape {
                                't' => ("tall.png", "tall.png", "image/png", 600, 900),
                                's' => ("SPOILER_zone.png", "spoiler.png", "image/png", 800, 400),
                                'v' => ("short.mp4", "short.mp4", "video/mp4", 640, 360),
                                _ => ("wide.png", "wide.png", "image/png", 1600, 900),
                            };
                            json!({
                                "id": (1000 + at * 20 + index).to_string(), "filename": name, "size": 100000,
                                "url": format!("file://{dir}/{path}"), "proxy_url": "",
                                "content_type": kind, "width": width, "height": height,
                            })
                        })
                        .collect();
                    let author = if at % 2 == 0 { ADA } else { GRACE };
                    let mut posted = message(id_at(60_000 - 1000 * at as u64, 30 + at as u64), author, set);
                    posted["attachments"] = json!(files);
                    store.apply("MESSAGE_CREATE", &posted);
                }
                self.open_channel(general);
            }
            "picture-sizes" => {
                // One picture, GIF or video a message, from
                // KUBECORD_DEMO_MEDIA: square.png 1024x1024, big.gif
                // 900x900, short.mp4 640x360, small.png 60x40, and the
                // square one again with its size left out or wrong.
                let dir = std::env::var("KUBECORD_DEMO_MEDIA").unwrap_or_else(|_| "/tmp".to_owned());
                let sizes = [
                    ("square.png", "image/png", json!(1024), json!(1024)),
                    ("big.gif", "image/gif", json!(900), json!(900)),
                    ("short.mp4", "video/mp4", json!(640), json!(360)),
                    ("small.png", "image/png", json!(60), json!(40)),
                    ("square.png", "image/png", json!(null), json!(null)),
                    ("square.png", "image/png", json!(400), json!(40)),
                ];
                let only = std::env::var("KUBECORD_PICTURE").ok().and_then(|at| at.parse::<usize>().ok());
                for (at, (name, kind, width, height)) in sizes.into_iter().enumerate() {
                    if only.is_some_and(|only| only != at) {
                        continue;
                    }
                    let mut posted = message(id_at(60_000 - 5000 * at as u64, 30 + at as u64), if at % 2 == 0 { ADA } else { GRACE }, "general");
                    posted["attachments"] = json!([{
                        "id": (930 + at).to_string(), "filename": name, "size": 100000,
                        "url": format!("file://{dir}/{name}"), "proxy_url": "",
                        "content_type": kind, "width": width, "height": height,
                    }]);
                    store.apply("MESSAGE_CREATE", &posted);
                }
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let mut told = std::collections::BTreeSet::new();
                    for text in descendants::<gtk::Label>(&app.window.clone().upcast()) {
                        let font = text.pango_context().font_description().unwrap_or_default();
                        let points = f64::from(font.size()) / f64::from(gtk::pango::SCALE);
                        let pixels = if font.is_size_absolute() { points } else { points * 96.0 / 72.0 };
                        let words = text.text();
                        if ["general", "grace", "ada", "Kubecord", "MEMBERS"].contains(&words.as_str()) && told.insert(format!("{words}{pixels}")) {
                            let family = font.family().unwrap_or_default();
                            eprintln!("demo: size {words:?} {family} {pixels:.2} px");
                        }
                    }
                    for picture in descendants::<gtk::Picture>(&app.window.clone().upcast()) {
                        if let Some(bounds) = picture.compute_bounds(&app.window).filter(|bounds| bounds.width() > 50.0) {
                            eprintln!("demo: picture {}x{} drawn {:.0}x{:.0}", picture.width(), picture.height(), bounds.width(), bounds.height());
                        }
                    }
                });
            }
            "media" | "media-reveal" | "media-viewer" | "media-pins" => {
                // Local media from KUBECORD_DEMO_MEDIA (a folder holding
                // wide.png 1600x900, tall.png 600x900, spoiler.png 800x400
                // and short.mp4 640x360): Ada posts three, Grace three
                // spoilers (a picture, a "GIF", a video).
                let dir = std::env::var("KUBECORD_DEMO_MEDIA").unwrap_or_else(|_| "/tmp".to_owned());
                let file = |id: &str, name: &str, path: &str, kind: &str, width: u32, height: u32| {
                    json!({
                        "id": id, "filename": name, "size": 100000,
                        "url": format!("file://{dir}/{path}"), "proxy_url": "",
                        "content_type": kind, "width": width, "height": height,
                    })
                };
                let mut posted = message(id_at(60_000, 30), ADA, "three of them");
                posted["attachments"] = json!([
                    file("911", "wide.png", "wide.png", "image/png", 1600, 900),
                    file("912", "tall.png", "tall.png", "image/png", 600, 900),
                    file("913", "short.mp4", "short.mp4", "video/mp4", 640, 360),
                ]);
                store.apply("MESSAGE_CREATE", &posted);
                let mut spoilers = message(id_at(50_000, 31), GRACE, "careful");
                spoilers["attachments"] = json!([
                    file("921", "SPOILER_zone.png", "spoiler.png", "image/png", 800, 400),
                    file("922", "SPOILER_tall.gif", "tall.png", "image/gif", 600, 900),
                    file("923", "SPOILER_short.mp4", "short.mp4", "video/mp4", 640, 360),
                ]);
                store.apply("MESSAGE_CREATE", &spoilers);
                self.open_channel(general);
                if mode == "media-pins" {
                    use adw::prelude::AdwApplicationWindowExt as _;
                    // The first pinned, to be clicked by hand; what is open
                    // is said whenever it changes.
                    let app = self.clone();
                    let pinned = serde_json::from_value(posted).expect("a message");
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        app.demo_pins(vec![pinned]);
                        let mut before = String::new();
                        glib::timeout_add_local(Duration::from_millis(50), move || {
                            let focus = gtk::prelude::GtkWindowExt::focus(&app.window);
                            let now = format!(
                                "pins={} viewer={} keyboard in pins={}",
                                app.window.visible_dialog().is_some(),
                                crate::media_overlay::is_open(),
                                focus.is_some_and(|focus| {
                                    focus.is::<adw::Dialog>() || focus.ancestor(adw::Dialog::static_type()).is_some()
                                }),
                            );
                            if now != before {
                                eprintln!("demo: {now}");
                                before = now;
                            }
                            glib::ControlFlow::Continue
                        });
                    });
                    return;
                }
                if std::env::var_os("KUBECORD_VIDEO_REPLAY").is_some() {
                    self.demo_replay_watch();
                }
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let frames = || -> Vec<gtk::Widget> {
                        descendants::<gtk::Widget>(&app.window.clone().upcast())
                            .into_iter()
                            .filter(|widget| widget.has_css_class("kc-media-frame"))
                            .collect()
                    };
                    let report = |when: &str| {
                        let sizes: Vec<String> =
                            frames().iter().map(|frame| format!("{}x{}", frame.width(), frame.height())).collect();
                        eprintln!("demo: media frames {when}: {}", sizes.join(" "));
                    };
                    report("covered");
                    match mode.as_str() {
                        "media-reveal" => {
                            // Each spoiler's cover clicked, as by a person.
                            for cover in descendants::<gtk::Label>(&app.window.clone().upcast())
                                .into_iter()
                                .filter(|label| label.label() == "SPOILER")
                            {
                                for controller in cover.observe_controllers().iter::<glib::Object>().flatten() {
                                    if let Ok(click) = controller.downcast::<gtk::GestureClick>() {
                                        click.emit_by_name::<()>("released", &[&1i32, &1.0f64, &1.0f64]);
                                    }
                                }
                            }
                            let app = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                                let sizes: Vec<String> = descendants::<gtk::Widget>(&app.window.clone().upcast())
                                    .into_iter()
                                    .filter(|widget| widget.has_css_class("kc-media-frame"))
                                    .map(|frame| format!("{}x{}", frame.width(), frame.height()))
                                    .collect();
                                eprintln!("demo: media frames revealed: {}", sizes.join(" "));
                            });
                        }
                        "media-viewer" => {
                            // KUBECORD_MEDIA_OPEN: which frame to open (0);
                            // KUBECORD_MEDIA_STEPS: viewer actions to take
                            // after, one a second (next, prev, zoom, pop,
                            // close).
                            let index = std::env::var("KUBECORD_MEDIA_OPEN")
                                .ok()
                                .and_then(|index| index.parse::<usize>().ok())
                                .unwrap_or(0);
                            let Some(frame) = frames().get(index).cloned() else {
                                eprintln!("demo: no media frame {index}");
                                return;
                            };
                            eprintln!("demo: media viewer opened={}", app.open_media_overlay(&frame));
                            let steps = std::env::var("KUBECORD_MEDIA_STEPS").unwrap_or_default();
                            for (at, step) in steps.split(',').filter(|step| !step.is_empty()).enumerate() {
                                let app = app.clone();
                                let step = step.to_owned();
                                glib::timeout_add_local_once(Duration::from_millis(1000 * (at as u64 + 1)), move || {
                                    app.demo_media_overlay(&step);
                                });
                            }
                        }
                        _ => {}
                    }
                });
            }
            "emoji" => {
                // Unicode emoji in Discord's art: inline with a link and a
                // hidden spoiler, a jumbo emoji-only message, code left as
                // text, and a reaction.
                store.apply(
                    "MESSAGE_CREATE",
                    &message(
                        id_at(0, 41),
                        ADA,
                        "Shipping it today 🚀 notes at https://example.com ||surprise 🤫|| and `🚀` in code",
                    ),
                );
                store.apply("MESSAGE_CREATE", &message(id_at(0, 42), GRACE, "👍🏽❤️🏳️‍🌈"));
                let mut reacted = message(id_at(0, 43), ADA, "Plain text with © and #1 stays text");
                reacted["reactions"] =
                    json!([{"emoji": {"id": null, "name": "🎉"}, "count": 3, "me": true}]);
                store.apply("MESSAGE_CREATE", &reacted);
                self.open_channel(general);
            }
            "emoji-picker" => {
                // The picker (opening on Standard) and emoji typed in the
                // composer, drawn in Discord's art but sent as text.
                self.open_channel(general);
                self.set_composer_text("Typing 🚀 with emoji 👍🏽 in the box");
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_secs(3), move || {
                    eprintln!("demo: composer text = {:?}", app.composer_text());
                });
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let Some(popover) = app.emoji_button.popover() else {
                        return;
                    };
                    // Without a real click the compositor may refuse the popover's
                    // input grab, so show it without auto-hide.
                    popover.set_autohide(false);
                    app.emoji_button.popup();
                    // Popovers are their own surfaces: save this one apart.
                    if let Ok(path) = std::env::var("KUBECORD_POPOVER_SHOT") {
                        glib::timeout_add_local_once(Duration::from_secs(6), move || {
                            if let Err(error) =
                                crate::app::save_window_png(&popover, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the picker: {error}");
                            }
                        });
                    }
                });
            }
            "bot" | "bot-form" => {
                // An app's messages: a command's answer with buttons and a
                // menu, one only you see, one still thinking, and one laid
                // out with components; then the composer's command list.
                let bot = json!({"id": "900", "username": "Groovy", "bot": true});
                let me = json!({"id": "1", "username": "demo"});
                let mut played = message(id_at(0, 41), 2, "Now playing **Never Gonna Give You Up** 🎶");
                played["author"] = bot.clone();
                played["type"] = json!(20);
                played["application_id"] = json!("900");
                played["interaction_metadata"] = json!({"id": "5", "type": 2, "name": "music play", "user": me});
                played["interaction"] = json!({"id": "5", "type": 2, "name": "music play", "user": me});
                played["components"] = json!([
                    {"type": 1, "components": [
                        {"type": 2, "style": 1, "label": "Pause", "custom_id": "pause", "emoji": {"name": "⏸️"}},
                        {"type": 2, "style": 2, "label": "Skip", "custom_id": "skip"},
                        {"type": 2, "style": 3, "label": "Like", "custom_id": "like", "emoji": {"name": "👍"}},
                        {"type": 2, "style": 4, "label": "Stop", "custom_id": "stop"},
                        {"type": 2, "style": 5, "label": "Lyrics", "url": "https://example.com"},
                        {"type": 2, "style": 2, "label": "Queue", "custom_id": "queue", "disabled": true}
                    ]},
                    {"type": 1, "components": [
                        {"type": 3, "custom_id": "volume", "placeholder": "Volume", "options": [
                            {"label": "Quiet", "value": "25", "description": "25%"},
                            {"label": "Normal", "value": "50", "default": true},
                            {"label": "Loud", "value": "100", "emoji": {"name": "🔊"}}
                        ]}
                    ]}
                ]);
                store.apply("MESSAGE_CREATE", &played);
                let mut private = message(id_at(0, 42), 2, "Your playlist was saved.");
                private["author"] = bot.clone();
                private["type"] = json!(20);
                private["flags"] = json!(64);
                private["application_id"] = json!("900");
                private["interaction_metadata"] = json!({"id": "6", "type": 2, "user": me});
                private["interaction"] = json!({"id": "6", "type": 2, "name": "playlist save", "user": me});
                store.apply("MESSAGE_CREATE", &private);
                let mut thinking = message(id_at(0, 43), 2, "");
                thinking["author"] = bot.clone();
                thinking["type"] = json!(20);
                thinking["flags"] = json!(128);
                thinking["application_id"] = json!("900");
                thinking["interaction"] = json!({"id": "7", "type": 2, "name": "lyrics", "user": me});
                store.apply("MESSAGE_CREATE", &thinking);
                let mut laid_out = message(id_at(0, 44), 2, "");
                laid_out["author"] = bot;
                laid_out["flags"] = json!(1 << 15);
                laid_out["application_id"] = json!("900");
                laid_out["components"] = json!([
                    {"type": 17, "accent_color": 5793266, "components": [
                        {"type": 10, "content": "## Server Stats\nMembers online: **42**"},
                        {"type": 14, "divider": true, "spacing": 1},
                        {"type": 9, "components": [
                            {"type": 10, "content": "Top track this week\n*Never Gonna Give You Up*"}
                        ], "accessory": {"type": 2, "style": 1, "label": "Play", "custom_id": "play-top"}},
                        {"type": 1, "components": [
                            {"type": 5, "custom_id": "who", "placeholder": "Pick a member"}
                        ]}
                    ]}
                ]);
                store.apply("MESSAGE_CREATE", &laid_out);
                self.open_channel(general);

                self.seed_commands(kc_http::CommandIndex::from_value(&json!({
                    "applications": [{"id": "900", "name": "Groovy"}],
                    "application_commands": [
                        {"id": "50", "application_id": "900", "version": "1", "type": 1, "name": "music",
                         "description": "Play music", "options": [
                            {"type": 1, "name": "play", "description": "Play a song", "options": [
                                {"type": 3, "name": "song", "description": "What to play", "required": true},
                                {"type": 5, "name": "loop", "description": "Repeat it"}
                            ]},
                            {"type": 1, "name": "stop", "description": "Stop playing"}
                         ]},
                        {"id": "52", "application_id": "900", "version": "1", "type": 3, "name": "Add to Queue",
                         "description": ""},
                        {"id": "53", "application_id": "900", "version": "1", "type": 2, "name": "Show Top Tracks",
                         "description": ""},
                        {"id": "54", "application_id": "900", "version": "1", "type": 1, "name": "cover",
                         "description": "Set the cover art", "options": [
                            {"type": 11, "name": "image", "description": "The picture", "required": true}
                         ]},
                        {"id": "51", "application_id": "900", "version": "1", "type": 1, "name": "mood",
                         "description": "Set the mood", "options": [
                            {"type": 3, "name": "kind", "description": "Which", "required": true,
                             "choices": [{"name": "Chill", "value": "chill"}, {"name": "Party", "value": "party"}]}
                         ]}
                    ]
                })));
                let app = self.clone();
                let form = mode == "bot-form";
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    if form {
                        app.show_app_form(&json!({
                            "id": "70", "nonce": "1", "channel_id": GENERAL.to_string(),
                            "title": "Song Request", "custom_id": "request",
                            "application": {"id": "900", "name": "Groovy"},
                            "components": [
                                {"type": 1, "components": [{"type": 4, "custom_id": "song", "style": 1,
                                    "label": "Song name", "placeholder": "Never Gonna Give You Up",
                                    "required": true, "min_length": 2, "max_length": 100}]},
                                {"type": 10, "content": "Tell us why you like it."},
                                {"type": 18, "label": "Why?", "description": "A few words",
                                 "component": {"type": 4, "custom_id": "why", "style": 2, "required": false}},
                                {"type": 18, "label": "Mood",
                                 "component": {"type": 3, "custom_id": "mood", "options": [
                                    {"label": "Chill", "value": "chill"}, {"label": "Party", "value": "party"}]}},
                                {"type": 18, "label": "Dedicate it to",
                                 "component": {"type": 5, "custom_id": "for", "required": false}},
                                {"type": 18, "label": "Cover art", "description": "An image, if you have one",
                                 "component": {"type": 19, "custom_id": "art", "required": false}}
                            ]
                        }));
                        return;
                    }
                    let buffer = app.composer.buffer();
                    for (typed, label) in [
                        ("/mu", "/mu"),
                        ("sic ", "/music "),
                        ("play ", "/music play "),
                        ("never gonna lo", "/music play never gonna lo"),
                    ] {
                        buffer.insert_at_cursor(typed);
                        app.refresh_completion();
                        eprintln!("demo: {label:?} -> {:?}", crate::composer::completion_titles());
                    }
                    app.set_composer_text("/mood kind:Pa");
                    app.refresh_completion();
                    eprintln!("demo: \"/mood kind:Pa\" -> {:?}", crate::composer::completion_titles());
                    app.set_composer_text("/cover image:");
                    app.refresh_completion();
                    eprintln!("demo: \"/cover image:\" -> {:?}", crate::composer::completion_titles());
                    let names = |kind| {
                        app.context_commands(kind)
                            .into_iter()
                            .map(|(command, app)| format!("{} ({app})", command.name))
                            .collect::<Vec<_>>()
                    };
                    eprintln!(
                        "demo: message apps {:?}, user apps {:?}",
                        names(kc_http::Command::MESSAGE),
                        names(kc_http::Command::USER)
                    );
                    app.set_composer_text("");
                });
            }
            "logger" => {
                // The message logger: a new message deleted, and an older
                // one (loaded with the history, so logged only as it goes)
                // deleted too; both stay, in red. Then the channel's
                // messages are dropped and the channel shown again: the
                // deleted ones come back from the log.
                self.open_channel(general);
                let app = self.clone();
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                    let send = {
                        let store = store.clone();
                        move |name: &str, data: &Value| {
                            crate::logger::observe(account, name, data, &store);
                            store.apply(name, data);
                        }
                    };
                    let gone = id_at(0, 41);
                    send(
                        "MESSAGE_CREATE",
                        &message(gone, ADA, "This message gets deleted, but the logger keeps it."),
                    );
                    send("MESSAGE_CREATE", &message(id_at(0, 42), GRACE, "This one stays."));
                    // Edited twice: both earlier versions are kept.
                    let edited = id_at(0, 43);
                    send("MESSAGE_CREATE", &message(edited, 4, "Meet at 5."));
                    for (step, text) in ["Meet at 6.", "Meet at 6, at the cafe."].iter().enumerate() {
                        let mut changed = message(edited, 4, text);
                        changed["edited_timestamp"] = json!(iso_of(id_at(0, 50 + step as u64)));
                        send("MESSAGE_UPDATE", &changed);
                    }
                    // A message loaded with the history, edited: its first
                    // version comes from the store.
                    let loaded = app.chat.borrow().rows.iter().rev().nth(6).map(|entry| entry.id);
                    if let Some(loaded) = loaded {
                        let mut changed = message(loaded.get(), ADA, "Message number 34, edited.");
                        changed["edited_timestamp"] = json!(iso_of(id_at(0, 60)));
                        send("MESSAGE_UPDATE", &changed);
                    }
                    let older = app.chat.borrow().rows.iter().rev().nth(4).map(|entry| entry.id);
                    let app = app.clone();
                    let store = store.clone();
                    glib::timeout_add_local_once(Duration::from_millis(800), move || {
                        send("MESSAGE_DELETE", &json!({"id": gone.to_string(), "channel_id": GENERAL.to_string()}));
                        if let Some(older) = older {
                            send("MESSAGE_DELETE", &json!({"id": older.to_string(), "channel_id": GENERAL.to_string()}));
                        }
                        let (all, deleted, _) = crate::logger::stats();
                        eprintln!("demo: logged {all}, deleted {deleted}");
                        let kept = |label: &str| {
                            let shown: Vec<String> = store.read(|state| {
                                state
                                    .messages
                                    .get(&Snowflake::new(GENERAL))
                                    .map(|buffer| {
                                        buffer
                                            .messages()
                                            .iter()
                                            .filter(|message| message.deleted)
                                            .map(|message| message.content.clone())
                                            .collect()
                                    })
                                    .unwrap_or_default()
                            });
                            eprintln!("demo: {label}: deleted shown {shown:?}");
                        };
                        kept("after deleting");
                        // Dropped from the store, then shown again.
                        store.write(|state| {
                            if let Some(buffer) = state.messages.get_mut(&Snowflake::new(GENERAL)) {
                                buffer.remove(Snowflake::new(gone));
                                if let Some(older) = older {
                                    buffer.remove(older);
                                }
                            }
                        });
                        app.redraw_times();
                        kept("after reloading");
                        let edits: Vec<(String, Vec<String>)> = store.read(|state| {
                            state
                                .messages
                                .get(&Snowflake::new(GENERAL))
                                .map(|buffer| {
                                    buffer
                                        .messages()
                                        .iter()
                                        .filter(|message| !message.edits.is_empty())
                                        .map(|message| {
                                            (
                                                message.content.clone(),
                                                message.edits.iter().map(|edit| edit.content.clone()).collect(),
                                            )
                                        })
                                        .collect()
                                })
                                .unwrap_or_default()
                        });
                        eprintln!("demo: edit history {edits:?}");
                        // KUBECORD_DELETED_MENU: a deleted message
                        // right-clicked on its text.
                        if std::env::var_os("KUBECORD_DELETED_MENU").is_some() {
                            let app = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                                app.demo_deleted_menu();
                            });
                        }
                    });
                });
            }
            "share" => {
                // Share mode: a range picked by two clicks, one message
                // redacted in it and one added outside it; both exports.
                // Two calls close the channel: one ended, one going on.
                let mut ended = message(id_at(0, 41), ADA, "");
                ended["type"] = json!(3);
                ended["call"] = json!({"participants": [ADA.to_string()],
                    "ended_timestamp": iso_of(id_at(0, 41) + ((12 * 60 * 1000) << 22))});
                store.apply("MESSAGE_CREATE", &ended);
                let mut ongoing = message(id_at(0, 55), GRACE, "");
                ongoing["type"] = json!(3);
                ongoing["call"] = json!({"participants": [GRACE.to_string()]});
                store.apply("MESSAGE_CREATE", &ongoing);
                // KUBECORD_SHARE_GIF: an animated GIF last, so pictures are
                // drawn while it plays.
                // `video`: a GIF host's MP4 (played as a looping video).
                match std::env::var("KUBECORD_SHARE_GIF").as_deref() {
                    Ok("video") => {
                        let url = "https://static.klipy.com/ii/a15b48460c436e1e92c85ffc680932cc/d1/60/IgO8Znh3bKlSCc.mp4";
                        let mut gif = gif_link_message(id_at(0, 57), ADA);
                        gif["content"] = json!(url);
                        gif["embeds"] = json!([{
                            "type": "video", "url": url,
                            "video": {
                                "url": url, "width": 402, "height": 360,
                                "content_type": "video/mp4", "flags": 0,
                            },
                        }]);
                        store.apply("MESSAGE_CREATE", &gif);
                    }
                    Ok(_) => store.apply("MESSAGE_CREATE", &gif_message(id_at(0, 57), ADA)),
                    Err(_) => {}
                }
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let folder = std::env::var_os("KUBECORD_SHARE_EXPORT").map(std::path::PathBuf::from);
                    app.demo_share(folder);
                });
            }
            // The home page: the friends list.
            "friends" => self.open_home(),
            // `mic-question` and `mic-setup`: what the first call asks, and
            // shows then. `mic-raw`, `mic-noise`: with that answer given.
            "mic-question" => {
                self.open_channel(general);
                self.show_microphone_question();
            }
            "mic-setup" | "mic-raw" | "mic-noise" => {
                self.open_channel(general);
                let answer = mode.strip_prefix("mic-").unwrap_or_default().to_owned();
                if answer == "setup" {
                    self.show_microphone_setup();
                    return;
                }
                self.show_microphone_question();
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    if let Some(dialog) = libadwaita::prelude::AdwApplicationWindowExt::visible_dialog(&app.window).and_downcast::<adw::AlertDialog>() {
                        dialog.emit_by_name::<()>("response", &[&answer]);
                        libadwaita::prelude::AdwDialogExt::force_close(&dialog);
                    }
                    let prefs = app.capture.borrow();
                    eprintln!(
                        "mic: asked {}, mono {}, noise {}, echo {}, gain {}, automatic {}, from {} dB",
                        prefs.microphone_asked, prefs.mono_microphone, prefs.noise_suppression, prefs.echo_cancellation,
                        prefs.auto_gain_control, prefs.auto_input_sensitivity, prefs.input_threshold_db,
                    );
                });
            }
            // `prefs-<page>`: the app's Settings on one page.
            page if page.starts_with("prefs-") => {
                self.open_channel(general);
                self.show_settings_page(&page["prefs-".len()..]);
            }
            // `jump-down`: the button that jumps to the latest messages, from a
            // long way up. Prints each frame, and FAULT where the view turns
            // back, does not get there, or the button stays or never came.
            "jump-down" => {
                let older: Vec<kc_state::Message> = (0..200u64)
                    .filter_map(|n| {
                        let value = message(id_at((300 + n) * 3_600_000, n), 2 + n % 3, &format!("Older message {n}"));
                        serde_json::from_value(value).ok()
                    })
                    .collect();
                store.load_history(general.id, older);
                self.open_channel(general);
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                    wait(1500).await;
                    let at = app.messages_scroll.vadjustment();
                    let away = |at: &gtk::Adjustment| at.upper() - at.page_size() - at.value();
                    let check = |what: &str, right: bool| println!("{}: {what}", if right { "jump-down" } else { "FAULT" });
                    let button = app.chat.borrow().present.clone().expect("the button");
                    check("no button at the bottom", !button.is_visible());
                    // Until the page has settled, it goes back to the bottom.
                    for _ in 0..20 {
                        at.set_value(at.value() / 2.0);
                        wait(500).await;
                        if away(&at) > 1000.0 {
                            break;
                        }
                    }
                    check("the button is there", button.is_visible() && !button.has_css_class("kc-away"));
                    println!("jump-down: from {:.0} away, a view is {:.0}", away(&at), at.page_size());
                    button.emit_clicked();
                    check("the button goes at once", button.has_css_class("kc-away") && button.is_visible());
                    let mut last = away(&at);
                    let mut back = false;
                    let mut steps = 0;
                    for _ in 0..70 {
                        wait(16).await;
                        let now = away(&at);
                        back |= now > last + 1.0;
                        steps += u32::from((now - last).abs() > 0.5);
                        println!("jump-down: {now:.0} away");
                        last = now;
                    }
                    check("never turned back", !back);
                    check("glided there", steps > 8 && last < 1.0);
                    check("the button stays away", !button.is_visible() && app.chat.borrow().at_bottom);
                    // Turned back by the wheel on the way.
                    at.set_value(at.value() / 2.0);
                    wait(500).await;
                    button.emit_clicked();
                    wait(120).await;
                    crate::smooth_scroll::glide_by(&app.messages_scroll, -2.0);
                    wait(900).await;
                    check("the wheel takes over", away(&at) > 100.0 && button.is_visible() && !button.has_css_class("kc-away"));
                    println!("jump-down: done");
                });
            }
            // `smooth-scroll`: the chat glides up three wheel steps; prints
            // where the view is each frame (a run of values, not one jump).
            "smooth-scroll" => {
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let adjustment = app.messages_scroll.vadjustment();
                    eprintln!("demo: from {:.0}", adjustment.value());
                    crate::smooth_scroll::glide_by(&app.messages_scroll, -3.0);
                    let frames = std::cell::Cell::new(0);
                    app.messages_scroll.add_tick_callback(move |scroll, _| {
                        eprintln!("demo: frame {} at {:.0}", frames.get(), scroll.vadjustment().value());
                        frames.set(frames.get() + 1);
                        if frames.get() < 16 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                    });
                });
            }
            // `rail-bar`: the home page, then the demo server clicked: prints
            // how tall the bars beside both are, frame by frame.
            "rail-bar" => {
                self.open_home();
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    app.select_guild(general.guild_id.unwrap_or(Snowflake::new(0)));
                    let frames = std::cell::Cell::new(0);
                    app.window.add_tick_callback(move |_, _| {
                        eprintln!("rail-bar: {}", crate::rail_pill::heights());
                        frames.set(frames.get() + 1);
                        if frames.get() < 60 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                    });
                });
            }
            // `dm-loading`: a DM whose messages have not come yet.
            "dm-loading" => {
                let dm = Snowflake::new(DM);
                self.with_session_mut(|session| {
                    session.fetched.insert(dm);
                    session.history.entry(dm).or_default().loading = true;
                });
                if let Some(channel) = store.read(|state| state.channels.get(&dm).cloned()) {
                    self.open_channel(channel);
                }
            }
            // `gif-settings`: the settings of GIF search, through their
            // widgets, and what the picker makes of them. Checks itself.
            "gif-settings" => {
                let app = self.clone();
                glib::spawn_future_local(async move {
                    use crate::{gif_captions, gif_search, steady::until};
                    use adw::prelude::*;
                    let gif: kc_http::Gif = serde_json::from_value(json!({"url": "https://tenor.com/view/demo-gif-1"})).expect("a GIF");
                    gif_search::set_words(&gif, "mine");
                    gif_search::set_caption(&gif, "it works".to_owned());
                    let mut faults = 0;
                    let mut check = |what: &str, good: bool| {
                        faults += u32::from(!good);
                        eprintln!("gif-settings: {}{what}", if good { "" } else { "FAULT " });
                    };
                    app.show_settings_page("chat");
                    let widgets = || app.window.visible_dialog().map(|dialog| crate::rail::descendants(dialog.upcast_ref())).unwrap_or_default();
                    let switch = |title: &str| {
                        widgets().into_iter().filter_map(|widget| widget.downcast::<adw::SwitchRow>().ok()).find(|row| row.title() == title)
                    };
                    let kept = || {
                        let row = widgets().into_iter().filter_map(|widget| widget.downcast::<adw::ActionRow>().ok()).find(|row| row.title() == "Captions Read");
                        row.and_then(|row| row.subtitle()).unwrap_or_default().to_string()
                    };
                    let clear = || {
                        widgets()
                            .into_iter()
                            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
                            .find(|button| button.label().is_some_and(|label| label == "Clear Captions"))
                    };
                    check("one was read", until(|| kept().starts_with("1 GIF.")).await);
                    if let Some(clear) = clear() {
                        clear.emit_clicked();
                    }
                    check("cleared, none was", until(|| kept().starts_with("0 GIFs.")).await && gif_search::unread(&gif));
                    check("nothing is left to clear", clear().is_some_and(|clear| !clear.is_sensitive()));
                    check("your own words stay", gif_search::known(&gif).words == "mine");
                    let (Some(read), Some(fast)) = (switch("Read Captions in Favorite GIFs"), switch("Read Captions Faster")) else {
                        check("both switches are there", false);
                        std::process::exit(1);
                    };
                    check("read, one at a time, at first", read.is_active() && !fast.is_active() && !gif_captions::fast() && !gif_captions::paused());
                    fast.set_active(true);
                    check("fast", gif_captions::fast() && app.capture.borrow().gif_captions_fast);
                    fast.set_active(false);
                    check("and not", !gif_captions::fast() && !app.capture.borrow().gif_captions_fast);
                    read.set_active(false);
                    check("paused", gif_captions::paused() && app.capture.borrow().gif_captions_paused);
                    read.set_active(true);
                    check("and not", !gif_captions::paused() && !app.capture.borrow().gif_captions_paused);
                    eprintln!("gif-settings: {}", if faults == 0 { "PASS" } else { "FAIL" });
                    std::process::exit(i32::from(faults > 0));
                });
            }
            // The search boxes over the DMs and friends (`find_demo.rs`).
            "text-viewer" => self.text_viewer_check(&store, GENERAL),
            "name-search" => self.name_search_check(&store),
            // The start of a channel, names that lead to profiles, and
            // mentions in their person's colour (`channel_start.rs`).
            // Fonts, tags and role icons beside names (`name_extras.rs`).
            // A newer version, and updating to it (`updates.rs`).
            "update" => self.update_demo(),
            "nitro" => self.nitro_demo(&store, GUILD, ADA),
            "names" => self.names_demo(&store, GUILD, ADA),
            "channel-start" => self.channel_start_demo(&store, GUILD, ADA),
            // How smooth a scroll by wheel is while messages load
            // (`scroll_watch.rs`).
            "wheel-history" => self.wheel_history(&store),
            // `older-ahead`: a chat opened with its first page, then left
            // alone, then scrolled to its top by wheel. Older pages take
            // KUBECORD_AHEAD_MS (300) to come. Says when each is asked for
            // and when the spinner shows. Checks that one page, no more, is
            // asked for unscrolled and shows no spinner (there is one before,
            // until the first page fills the view); and that nothing in view
            // moves as it comes.
            "older-ahead" => {
                let channel = Snowflake::new(8_800_002);
                store.apply("CHANNEL_CREATE", &json!({"id": channel.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}));
                self.with_session_mut(|session| session.fetched.insert(channel));
                let page = move |before: u64, count: u64| -> Vec<kc_state::Message> {
                    (before.saturating_sub(count)..before)
                        .filter_map(|n| {
                            serde_json::from_value(json!({"id": n.to_string(), "channel_id": channel.to_string(), "type": 0,
                                "content": format!("Message {n} {}", "and a few words more ".repeat((n % 9) as usize)),
                                "author": {"id": (2 + n % 2).to_string(), "username": if n % 2 == 0 { "ada" } else { "grace" }},
                                "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []}))
                            .ok()
                        })
                        .collect()
                };
                let late = std::env::var("KUBECORD_AHEAD_MS").ok().and_then(|ms| ms.parse().ok()).unwrap_or(300);
                let began = std::time::Instant::now();
                let asked = std::rc::Rc::new(std::cell::Cell::new(0));
                let count = asked.clone();
                crate::chat::set_history_source(Some(std::rc::Rc::new(move |_, before: Snowflake, limit| {
                    count.set(count.get() + 1);
                    eprintln!("older-ahead: {:.2} s: asked for {limit} more", began.elapsed().as_secs_f64());
                    (page(before.get(), limit.into()), late)
                })));
                let first = kc_app::pages::initial_page(self.window.height());
                store.load_history(channel, page(9_000_000_000, first.into()));
                if let Some(channel) = store.read(|state| state.channels.get(&channel).cloned()) {
                    self.open_channel(channel);
                }
                eprintln!("older-ahead: {:.2} s: opened with {first}", began.elapsed().as_secs_f64());
                let app = self.clone();
                self.history_spinner.connect_visible_notify(move |spinner| {
                    let at = app.messages_scroll.vadjustment();
                    eprintln!("older-ahead: {:.2} s: spinner {} at {:.0} of {:.0}, {:.0} high", began.elapsed().as_secs_f64(),
                        spinner.is_visible(), at.value(), at.upper(), at.page_size());
                });
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let at = app.messages_scroll.vadjustment();
                    let shown = std::rc::Rc::new(std::cell::Cell::new(false));
                    let (seen, asks) = (shown.clone(), asked.clone());
                    app.history_spinner.connect_visible_notify(move |spinner| seen.set(seen.get() || (spinner.is_visible() && asks.get() > 0)));
                    let came = crate::steady::until(|| asked.get() == 1 && at.value() > at.page_size()).await;
                    // Time for a second one, if it asked for that.
                    crate::steady::wait(1500).await;
                    eprintln!("older-ahead: {:.2} s: left alone, {} asked for, {:.0} above", began.elapsed().as_secs_f64(), asked.get(), at.value());
                    let end = (at.upper() - at.page_size() - at.value()).abs() < 1.0;
                    let good = came && asked.get() == 1 && !shown.get() && end;
                    if !good {
                        eprintln!("older-ahead: FAULT came {came}, spinner shown {}, still at the end {end}", shown.get());
                    }
                    for _ in 0..60 {
                        crate::smooth_scroll::glide_by(&app.messages_scroll, -1.5);
                        crate::steady::wait(45).await;
                    }
                    crate::steady::wait(1000).await;
                    eprintln!("older-ahead: {:.2} s: scrolled, {} asked for, {:.0} above", began.elapsed().as_secs_f64(), asked.get(), at.value());
                    eprintln!("older-ahead: {}", if good { "PASS" } else { "FAIL" });
                    std::process::exit(i32::from(!good));
                });
            }
            // `fill-view`: a chat whose messages are so short that its first
            // pages leave a part of the window empty. More have to come at
            // once until it is full, and then no more.
            "fill-view" => {
                let channel = Snowflake::new(8_800_003);
                store.apply("CHANNEL_CREATE", &json!({"id": channel.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}));
                self.with_session_mut(|session| session.fetched.insert(channel));
                let page = move |before: u64, count: u64| -> Vec<kc_state::Message> {
                    (before.saturating_sub(count)..before)
                        .filter_map(|n| {
                            serde_json::from_value(json!({"id": n.to_string(), "channel_id": channel.to_string(), "type": 0, "content": format!("{n}"),
                                "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []}))
                            .ok()
                        })
                        .collect()
                };
                let asked = std::rc::Rc::new(std::cell::Cell::new(0));
                let count = asked.clone();
                crate::chat::set_history_source(Some(std::rc::Rc::new(move |_, before: Snowflake, limit| {
                    count.set(count.get() + 1);
                    (page(before.get(), limit.into()), 100)
                })));
                if let Some(channel) = store.read(|state| state.channels.get(&channel).cloned()) {
                    self.open_channel(channel);
                }
                // As from Discord: the channel is open for a moment first.
                self.with_session_mut(|session| session.history.entry(channel).or_default().loading = true);
                self.render_messages();
                let (app, store) = (self.clone(), store.clone());
                glib::spawn_future_local(async move {
                    crate::steady::wait(1500).await;
                    let began = std::time::Instant::now();
                    store.load_history(channel, page(9_000_000_000, 6));
                    let at = app.messages_scroll.vadjustment();
                    // The page ahead of scrolling, a second later, is not
                    // what fills it.
                    crate::steady::wait(50).await;
                    app.chat.borrow_mut().ahead = true;
                    let full = || app.chat.borrow().rows.len() > 6 && at.upper() > at.page_size() + 1.0;
                    let good = crate::steady::until(full).await;
                    let (took, needed) = (began.elapsed(), asked.get());
                    crate::steady::wait(1500).await;
                    let good = good && asked.get() == needed && (at.upper() - at.page_size() - at.value()).abs() < 1.0;
                    eprintln!("fill-view: full after {:.2} s and {needed} pages, {} later; {:.0} of {:.0} high, {} rows",
                        took.as_secs_f64(), asked.get(), at.upper(), at.page_size(), app.chat.borrow().rows.len());
                    eprintln!("fill-view: {}", if good { "PASS" } else { "FAIL" });
                    std::process::exit(i32::from(!good));
                });
            }
            // `older-loading`: where the spinner is while a chat has nothing
            // to show, then while older messages load above what it shows,
            // without and with the bar of what is new. Checks itself.
            "older-loading" => {
                let channel = Snowflake::new(8_800_001);
                store.apply("CHANNEL_CREATE", &json!({"id": channel.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}));
                self.with_session_mut(|session| {
                    session.fetched.insert(channel);
                    session.history.entry(channel).or_default().loading = true;
                });
                // Older messages that never come.
                crate::chat::set_history_source(Some(std::rc::Rc::new(|_, _, _| (Vec::new(), 86_400_000))));
                if let Some(channel) = store.read(|state| state.channels.get(&channel).cloned()) {
                    self.open_channel(channel);
                }
                let (app, store) = (self.clone(), store.clone());
                glib::spawn_future_local(async move {
                    let spinner = &app.history_spinner;
                    // From the top of the chat to the spinner's, and to its middle.
                    let place = || {
                        let bounds = spinner.compute_bounds(&app.messages_scroll).filter(|_| spinner.is_mapped())?;
                        Some((bounds.y(), bounds.y() + bounds.height() / 2.0))
                    };
                    let mut faults = 0;
                    let mut check = |what: &str, good: bool| {
                        faults += u32::from(!good);
                        eprintln!("older-loading: {}{what}: {:?}", if good { "" } else { "FAULT " }, place());
                    };
                    let hold = std::env::var("KUBECORD_MENU_HOLD").unwrap_or_default();
                    let middle = || place().is_some_and(|(_, middle)| (middle - app.messages_scroll.height() as f32 / 2.0).abs() < 3.0);
                    check("in the middle of an empty chat", crate::steady::until(middle).await);
                    if hold == "empty" {
                        return;
                    }
                    let messages = (0..60u64)
                        .filter_map(|n| {
                            serde_json::from_value(json!({"id": (9_000_000_000 + n).to_string(), "channel_id": channel.to_string(), "type": 0,
                                "content": format!("Message {n}"), "author": {"id": "2", "username": "ada"},
                                "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []}))
                            .ok()
                        })
                        .collect();
                    store.load_history(channel, messages);
                    let at = app.messages_scroll.vadjustment();
                    check("gone once they are there", crate::steady::until(|| !spinner.is_visible() && at.upper() > at.page_size() + 1.0).await);
                    let top = || {
                        at.set_value(0.0);
                        place().is_some_and(|(top, _)| (0.0..20.0).contains(&top))
                    };
                    check("at the top over messages", crate::steady::until(top).await);
                    if hold == "older" {
                        return;
                    }
                    let bar = &app.new_messages.bar;
                    bar.set_visible(true);
                    let below = || bar.height() > 0 && place().is_some_and(|(top, _)| top >= bar.height() as f32 && top < bar.height() as f32 + 20.0);
                    check("below the bar of what is new", crate::steady::until(below).await);
                    if hold == "bar" {
                        return;
                    }
                    bar.set_visible(false);
                    check("at the top again without it", crate::steady::until(top).await);
                    eprintln!("older-loading: {}", if faults == 0 { "PASS" } else { "FAIL" });
                    std::process::exit(i32::from(faults > 0));
                });
            }
            // `dm-call`: in a voice channel with Ada, whose DM says so.
            "dm-call" => {
                for person in [ME, ADA] {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": person.to_string(), "channel_id": LOUNGE.to_string(),
                                "guild_id": GUILD.to_string(), "session_id": "x"}),
                    );
                }
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: Some(Snowflake::new(GUILD)),
                        channel_id: Snowflake::new(LOUNGE),
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: false,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(DM)).cloned()) {
                    self.open_channel(channel);
                }
                self.render_voice_panel();
            }
            // `ring-dm` (Ada is rung), `ring-alone` (she did not answer),
            // `ring-both` (she did), `ring-group`, `ring-group-alone` and
            // `ring-picker`: a conversation's call with nothing to watch.
            _ if mode.starts_with("ring-") => {
                let group = mode.contains("group") || mode == "ring-picker";
                let channel_id = if group {
                    let id = Snowflake::new(4_000_000);
                    store.apply(
                        "CHANNEL_CREATE",
                        &json!({"id": id.to_string(), "type": 3, "name": "Weekend plans", "recipients": [
                            {"id": ADA.to_string(), "username": "ada"},
                            {"id": GRACE.to_string(), "username": "grace"},
                            {"id": "4", "username": "linus"}]}),
                    );
                    id
                } else {
                    Snowflake::new(DM)
                };
                store.apply("RELATIONSHIP_ADD", &json!({"id": ADA.to_string(), "type": 1, "user": {"id": ADA.to_string(), "username": "ada"}}));
                let rings = match mode {
                    "ring-dm" => json!({ADA.to_string(): {}}),
                    "ring-group" => json!({ADA.to_string(): {}, GRACE.to_string(): {}}),
                    _ => json!({}),
                };
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: None,
                        channel_id,
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: false,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                store.apply("CALL_CREATE", &demo_call(channel_id, ME, rings));
                let others: &[u64] = match mode {
                    "ring-both" => &[ADA],
                    "ring-group" => &[4],
                    _ => &[],
                };
                for person in others {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": person.to_string(), "channel_id": channel_id.to_string(),
                                "guild_id": null, "session_id": "x", "self_mute": true}),
                    );
                }
                if let Some(channel) = store.read(|state| state.channels.get(&channel_id).cloned()) {
                    self.open_channel(channel);
                }
                self.render_voice_panel();
                self.show_speaking(Snowflake::new(ME), true);
                if mode == "ring-picker" {
                    self.ring_dialog(channel_id);
                }
            }
            // `call-page`: a DM's call over its chat, in its own window and
            // back; prints FAULT where a step is not as it should be. The
            // picture is of the call over the chat with messages behind it.
            "call-page" => {
                for person in [ME, ADA] {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": person.to_string(), "channel_id": DM.to_string(),
                                "guild_id": null, "session_id": "x"}),
                    );
                }
                self.with_session_mut(|session| {
                    session.voice = Some(VoiceUiState {
                        guild_id: None,
                        channel_id: Snowflake::new(DM),
                        muted: false,
                        deafened: false,
                        camera: false,
                        streaming: false,
                        watching: None,
                        since: std::time::Instant::now(),
                    });
                });
                let ours = store.clone();
                let find = move |id| ours.read(|state| state.channels.get(&Snowflake::new(id)).cloned());
                if let Some(channel) = find(DM) {
                    self.open_channel(channel);
                }
                self.render_voice_panel();
                let app = self.clone();
                let store = store.clone();
                glib::spawn_future_local(async move {
                    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                    let check = |what: &str, right: bool| {
                        println!("{}: {what}", if right { "call page" } else { "FAULT" });
                    };
                    let send = |id: u64| {
                        store.apply(
                            "MESSAGE_CREATE",
                            &json!({"id": id.to_string(), "channel_id": DM.to_string(), "content": "are you there?",
                                    "timestamp": "2026-12-28T12:00:00+00:00", "type": 0,
                                    "author": {"id": ADA.to_string(), "username": "ada"}}),
                        );
                    };
                    let unread = || store.read(|state| state.unread(Snowflake::new(DM)));
                    wait(1500).await;
                    check("the call is above the chat", app.call_area.is_visible() && app.chat_box.is_visible());
                    app.call_bar.expand.emit_clicked();
                    wait(300).await;
                    check("the call hides the chat", app.call_area.is_visible() && !app.chat_box.is_visible());
                    let id = 1_500_000_000_000_000_000;
                    send(id);
                    send(id + 1);
                    wait(300).await;
                    check("two are counted", app.calls_over_chat.borrow().values().copied().eq([2]));
                    check("and stay unread", unread());
                    app.call_bar.expand.emit_clicked();
                    wait(500).await;
                    check("the chat is back", app.chat_box.is_visible() && app.call_area.is_visible());
                    check("with the new messages", app.chat.borrow().rows.last().is_some_and(|row| row.id.get() == id + 1));
                    check("which are read", !unread());
                    app.call_bar.pop_out.emit_clicked();
                    wait(500).await;
                    check(
                        "in its own window",
                        app.call_away().is_some()
                            && app.chat_box.is_visible()
                            && app.call_area.root().is_some_and(|root| root != *app.window.upcast_ref::<gtk::Root>()),
                    );
                    if let Some(channel) = find(GENERAL) {
                        app.open_channel(channel);
                    }
                    wait(500).await;
                    check("where it stays as another channel opens", app.call_away().is_some() && app.call_area.is_mapped());
                    if let Some(channel) = find(DM) {
                        app.open_channel(channel);
                    }
                    wait(300).await;
                    app.call_bar.pop_out.emit_clicked();
                    wait(300).await;
                    check(
                        "back above its chat",
                        app.call_away().is_none()
                            && app.chat_box.is_visible()
                            && app.call_area.is_mapped()
                            && app.call_area.root().is_some_and(|root| root == *app.window.upcast_ref::<gtk::Root>()),
                    );
                    app.call_bar.full_screen.emit_clicked();
                    wait(700).await;
                    check("full screen", app.call_away().is_some());
                    app.call_bar.full_screen.emit_clicked();
                    wait(700).await;
                    check("and back", app.call_away().is_none() && app.call_area.is_mapped());
                    app.call_bar.expand.emit_clicked();
                    send(id + 2);
                    send(id + 3);
                    send(id + 4);
                    app.call_bar.show_now();
                    println!("call page: done");
                });
            }
            // `dm-open`: times opening DMs (see `scroll_audit`).
            "dm-open" => self.dm_open_timings(&store),
            "fling" => self.demo_fling(&store),
            // `long-lists`: see `long_lists`.
            "long-lists" => self.long_lists(&store),
            // `call-typing`: a call comes in while a message is being typed,
            // then again with Settings open; prints FAULT when the keyboard
            // leaves where it was. The card is saved like the user menu.
            "call-typing" => {
                self.open_channel(general);
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                    wait(1500).await;
                    app.composer.grab_focus();
                    for place in ["typing a message", "in Settings"] {
                        if place == "in Settings" {
                            app.show_settings();
                            wait(1200).await;
                        }
                        let before = gtk::prelude::GtkWindowExt::focus(&app.window);
                        app.show_incoming_call(account, Snowflake::new(DM));
                        wait(1000).await;
                        let after = gtk::prelude::GtkWindowExt::focus(&app.window);
                        let card = app.incoming_calls.borrow().first().map(|call| call.popover.clone());
                        let shown = card.as_ref().is_some_and(|card| card.is_mapped());
                        let kept = before.is_some() && before == after;
                        eprintln!(
                            "demo: {}call while {place}: card shown {shown}, keyboard stays on {:?}: {kept}",
                            if shown && kept { "" } else { "FAULT " },
                            before.map(|widget| widget.type_().name()),
                        );
                        if place != "in Settings" {
                            if let Some(card) = card {
                                save_menu(card);
                            }
                            wait(1800).await;
                            // Closed to the tray and back.
                            app.window.set_visible(false);
                            wait(500).await;
                            app.window.present();
                            wait(1000).await;
                            let still = app.incoming_calls.borrow().first().is_some_and(|call| call.popover.is_mapped());
                            eprintln!("demo: {}the card after the window was hidden: {still}", if still { "" } else { "FAULT " });
                            app.dismiss_incoming_call(account, Snowflake::new(DM));
                            wait(300).await;
                        }
                    }
                });
            }
            // `call-elsewhere`: someone calls another account: a banner, then
            // its card once that account is switched to, and a banner again
            // back here. Prints FAULT where one is missing or stays silent.
            "call-elsewhere" => {
                self.open_channel(general);
                let second = Account {
                    user_id: Some(Snowflake::new(ADA)),
                    token: Token::new("kubecord-demo-second"),
                    label: Some("Ada".to_owned()),
                };
                let other = session::account_id(&second.token);
                let mut theirs = session::Session::new(second.clone());
                theirs.store.apply(
                    "READY",
                    &json!({
                        "user": {"id": ADA.to_string(), "username": "ada_two", "global_name": "Ada", "discriminator": "0"},
                        "users": [{"id": GRACE.to_string(), "username": "grace", "global_name": "Grace", "discriminator": "0"}],
                        "private_channels": [{"id": "951", "type": 1, "recipient_ids": [GRACE.to_string()]}],
                        "guilds": [], "relationships": [], "read_state": {"entries": []},
                    }),
                );
                theirs.user = theirs.store.read(|state| state.me.clone());
                {
                    let mut model = self.model.borrow_mut();
                    model.accounts.upsert(second);
                    model.sessions.insert(other, theirs);
                }
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                    wait(1500).await;
                    app.composer.grab_focus();
                    let ring = |ringing| session::UiEvent::CallRinging {
                        account: other,
                        channel_id: Snowflake::new(951),
                        ringing,
                        anyone: ringing,
                    };
                    let before = gtk::prelude::GtkWindowExt::focus(&app.window);
                    app.handle_event(ring(true));
                    let check = |what: &str, banner: bool| {
                        let calls = app.incoming_calls.borrow();
                        let shown = calls.len() == 1 && calls[0].popover.is_mapped() && calls[0].banner == banner;
                        let fault = if shown && app.is_ringing() { "ok" } else { "FAULT" };
                        eprintln!("call-elsewhere: {fault} {what}: {} shown, rings {}", calls.len(), app.is_ringing());
                    };
                    // Longer than the notice there used to be.
                    wait(5000).await;
                    check("a banner for the other account", true);
                    let kept = before.is_some() && before == gtk::prelude::GtkWindowExt::focus(&app.window);
                    eprintln!("call-elsewhere: {} the keyboard stays where it was", if kept { "ok" } else { "FAULT" });
                    let card = app.incoming_calls.borrow().first().map(|call| call.popover.clone());
                    let Some(card) = card else { return app.window.close() };
                    save_menu(card.clone());
                    wait(1000).await;
                    let switch = descendants::<gtk::Button>(card.upcast_ref()).into_iter().find(|button| button.has_css_class("kc-call-switch"));
                    let Some(switch) = switch else { return eprintln!("call-elsewhere: FAULT no button") };
                    switch.emit_clicked();
                    wait(2500).await;
                    let there = app.model.borrow().active == Some(other);
                    eprintln!("call-elsewhere: {} the other account is on show", if there { "ok" } else { "FAULT" });
                    check("its card after switching", false);
                    app.switch_account(account);
                    wait(700).await;
                    check("a banner again back here", true);
                    app.handle_event(ring(false));
                    wait(400).await;
                    let over = app.incoming_calls.borrow().is_empty() && !app.is_ringing();
                    eprintln!("call-elsewhere: {} gone and silent once they hang up", if over { "ok" } else { "FAULT" });
                    app.window.close();
                });
            }
            // `screens`: with the main window on a second screen (whoever runs
            // it puts it there), a call and a video must open and fill the
            // screen there too. Prints FAULT when they do not.
            "screens" => {
                self.open_channel(general);
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                    let screen = |window: &gtk::Window| {
                        let surface = window.surface()?;
                        let monitor = surface.display().monitor_at_surface(&surface)?;
                        Some((monitor.geometry().x(), monitor.geometry().y()))
                    };
                    wait(9000).await;
                    let main = screen(app.window.upcast_ref());
                    eprintln!("screens: the main window is on {main:?}");
                    let check = |what: &str, window: &gtk::Window, full: bool| {
                        let at = screen(window);
                        let fine = at == main && window.is_fullscreen() == full;
                        eprintln!("screens: {} {what}: on {at:?}, full {}", if fine { "ok" } else { "FAULT" }, window.is_fullscreen());
                    };
                    // As it was: nobody says where.
                    let plain = gtk::Window::new();
                    plain.fullscreen();
                    plain.present();
                    wait(1000).await;
                    eprintln!("screens: a window left to itself fills {:?}", screen(&plain));
                    plain.destroy();
                    for full in [true, false] {
                        app.move_call_out(full);
                        wait(1200).await;
                        let Some(call) = app.demo_call_window() else { return eprintln!("screens: FAULT no call window") };
                        // (A Linux desktop puts windows with the one in use.)
                        if full || cfg!(windows) {
                            check("the call", &call, full);
                        }
                        app.put_call_back();
                        app.render_messages();
                        wait(400).await;
                    }
                    if !cfg!(windows) {
                        eprintln!("screens: done");
                        return app.window.close();
                    }
                    let (own, _) = app.aux_window("screens", "A video", (640, 400), &gtk::Label::new(Some("A video")));
                    own.present();
                    wait(1000).await;
                    check("a video's own window", own.upcast_ref(), false);
                    own.fullscreen();
                    wait(1000).await;
                    check("the same, filling the screen", own.upcast_ref(), true);
                    own.unfullscreen();
                    wait(1000).await;
                    check("and out of it again", own.upcast_ref(), false);
                    eprintln!("screens: done");
                    app.window.close();
                });
            }
            // `scroll-audit`: see `scroll_audit`.
            "scroll-audit" if std::env::var("KUBECORD_AUDIT_TIMES").is_ok_and(|with| with == "big") => {
                self.show_members.set(true);
                self.demo_big_login(account, store.clone());
                let (app, store) = (self.clone(), store.clone());
                glib::timeout_add_local_once(Duration::from_millis(5000), move || app.scroll_audit(&store));
            }
            "scroll-audit" => self.scroll_audit(&store),
            "row-cost" => self.demo_row_cost(&store),
            // `leaks`: see there.
            // The settings search: see `settings_search_demo`.
            mode if mode.starts_with("find-setting") => {
                self.open_channel(general);
                self.demo_find_setting(mode);
            }
            "leaks" => self.demo_leaks(&store, (GENERAL, DM, ADA)),
            // `narrow`: see there.
            "new-messages" => {
                // Read up to a while ago: the red line and the bar.
                let ids = [id_at(30, 71), id_at(20, 72)];
                store.apply("MESSAGE_CREATE", &message(ids[0], 2, "The first new one."));
                store.apply("MESSAGE_CREATE", &message(ids[1], 3, "And another."));
                store.write(|state| state.mark_read(Snowflake::new(GENERAL), Snowflake::new(id_at(1_000, 0))));
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
            }
            "server-menu" => {
                FAKE_REST.set(true);
                self.demo_server_menu(&store, GUILD);
            }
            "rail-card-wait" => self.demo_rail_card_wait(&store, GUILD),
            "rail-card" | "rail-card-few" => self.demo_rail_card(&store, GUILD, LOUNGE, mode.ends_with("few")),
            // The buttons at the bottom left in each of their states.
            "tray" => {
                self.voice_panel.set_visible(true);
                self.voice_mute.set_sensitive(true);
                self.voice_deafen.set_sensitive(true);
                self.voice_mute.set_active(true);
                self.voice_screen.set_active(true);
                self.voice_activities.set_state_flags(gtk::StateFlags::PRELIGHT, false);
            }
            // `new-seen`: messages arrive in a chat scrolled up and in view
            // (nothing is new), then out of sight (those are). And the hover
            // buttons keep off the bar.
            "new-seen" => {
                let general = Snowflake::new(GENERAL);
                // Ids by the moment of the start, to be known again.
                let first = id_at(60_000, 0);
                let id = move |n: u64| first + (n << 22);
                for n in 0..40 {
                    store.apply("MESSAGE_CREATE", &message(id(n), 2 + n % 2, "Said before."));
                }
                store.write(|state| state.mark_read(general, Snowflake::new(id(39))));
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                let app = self.clone();
                glib::spawn_future_local(async move {
                    use crate::steady::{until, wait};
                    let mut good = true;
                    let mut check = |what: &str, right: bool| {
                        eprintln!("new-seen: {}{what}", if right { "" } else { "FAULT: " });
                        good &= right;
                    };
                    let bar = || app.new_messages.bar.is_visible();
                    let last = || app.chat.borrow().rows.last().map(|row| row.id.get());
                    let at = app.messages_scroll.vadjustment();
                    check("nothing is new at first", until(|| last() == Some(id(39))).await && !bar());
                    until(|| at.upper() > at.page_size() * 1.5).await;
                    wait(500).await;
                    at.set_value(at.value() - 400.0);
                    check("scrolled up", until(|| !app.chat.borrow().at_bottom).await);
                    for n in 0..2 {
                        store.apply("MESSAGE_CREATE", &message(id(50 + n), 3, "In view."));
                    }
                    check("two arrive", until(|| last() == Some(id(51))).await);
                    wait(300).await;
                    check("in view: not new", !bar() && !app.has_unread_noted());
                    if let Some(open) = store.read(|state| state.channels.get(&general).cloned()) {
                        app.open_channel(open);
                    }
                    wait(300).await;
                    check("nor when the chat is opened again", !bar());
                    store.write(|state| state.mark_read(general, Snowflake::new(id(39))));
                    app.new_messages.away.set(true);
                    for n in 0..3 {
                        store.apply("MESSAGE_CREATE", &message(id(60 + n), 2, "Out of sight."));
                    }
                    check("out of sight: new", until(bar).await);
                    let text = app.new_messages.told();
                    check("the three only", text.starts_with("3 new messages since"));
                    app.new_messages.away.set(false);
                    // The first message that shows, under the bar.
                    let place = || app.toolbar.compute_bounds(&app.message_overlay);
                    let clear = until(|| {
                        let turn = {
                            let chat = app.chat.borrow();
                            chat.rows.iter().position(|row| {
                                row.row.compute_bounds(&app.message_overlay).is_some_and(|bounds| bounds.y() + bounds.height() > 4.0)
                            })
                        };
                        app.demo_hover(turn.unwrap_or_default());
                        // Pushed down by it, to right below.
                        bar() && place().is_some_and(|place| place.height() > 0.0 && (place.y() - app.new_messages.bar.height() as f32).abs() < 1.0)
                    })
                    .await;
                    check("the hover buttons are below the bar", clear);
                    if std::env::var_os("KUBECORD_SEEN_HOLD").is_some() {
                        return;
                    }
                    eprintln!("new-seen: {}", if good { "PASS" } else { "FAIL" });
                    std::process::exit(i32::from(!good));
                });
            }
            // `new-jump`: the bar's button goes to the first of many.
            "new-jump" => {
                let ids: Vec<u64> = (0..25).map(|at| id_at(50 - at, 100 + at)).collect();
                for (at, id) in ids.iter().enumerate() {
                    store.apply("MESSAGE_CREATE", &message(*id, 2 + at as u64 % 2, &format!("New one, number {}.", at + 1)));
                }
                store.write(|state| state.mark_read(Snowflake::new(GENERAL), Snowflake::new(ids[0] - 1)));
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || app.new_messages.click_jump());
            }
            // `jump-load`: a channel of joins (short rows) fills the window
            // at once, and a message near the top of what is loaded stays in
            // the middle, in every frame, as older pages go in above it.
            // Prints FAULT.
            "jump-load" => {
                let joined = |hours: u64| {
                    let mut value = message(id_at(hours * 3_600_000, hours), 2 + hours % 3, "");
                    value["type"] = json!(7);
                    serde_json::from_value::<kc_state::Message>(value).ok()
                };
                store.write(|state| state.messages.remove(&general.id));
                store.load_history(general.id, (300..350).filter_map(joined).collect());
                crate::chat::set_history_source(Some(Rc::new(move |_, before: Snowflake, limit: u32| {
                    let older: Vec<_> = (350..600u64).filter_map(joined).filter(|message| message.id < before).take(limit as usize).collect();
                    (older, 250)
                })));
                self.open_channel(general);
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let check = |what: String, right: bool| println!("{}: {what}", if right { "jump-load" } else { "FAULT" });
                    let scroll = app.messages_scroll.clone();
                    let clock = loop {
                        glib::timeout_future(Duration::from_millis(5)).await;
                        if let Some(clock) = scroll.frame_clock() {
                            break clock;
                        }
                    };
                    let (frames, at) = (Rc::new(Cell::new(0u32)), scroll.vadjustment());
                    let full = Rc::new(Cell::new(None::<u32>));
                    let (count, filled) = (frames.clone(), full.clone());
                    let seen = clock.connect_after_paint(move |_| {
                        count.set(count.get() + 1);
                        if filled.get().is_none() && at.upper() > at.page_size() + 1.0 {
                            filled.set(Some(count.get()));
                        }
                    });
                    glib::timeout_future(Duration::from_millis(1500)).await;
                    clock.disconnect(seen);
                    check(format!("the window was full by frame {:?}", full.get()), full.get().is_some_and(|frame| frame <= 4));
                    let rows = app.chat.borrow().rows.len();
                    let target = app.chat.borrow().rows[4].id;
                    app.jump_to_message(target);
                    glib::timeout_future(Duration::from_millis(150)).await;
                    let off = Rc::new(std::cell::RefCell::new(Vec::<f32>::new()));
                    let (app2, list) = (app.clone(), off.clone());
                    let watch = clock.connect_after_paint(move |_| {
                        let row = app2.chat.borrow().rows.iter().find(|entry| entry.id == target).map(|entry| entry.row.clone());
                        if let Some(bounds) = row.and_then(|row| row.compute_bounds(&app2.messages_scroll)) {
                            list.borrow_mut().push(bounds.y());
                        }
                    });
                    glib::timeout_future(Duration::from_millis(2000)).await;
                    clock.disconnect(watch);
                    let off = off.borrow();
                    let end = off.last().copied().unwrap_or(0.0);
                    // It can be centred only once there is enough above it:
                    // until then it goes down, and never back up.
                    let back = off.windows(2).map(|two| two[0] - two[1]).fold(0.0f32, f32::max);
                    let past = off.iter().map(|y| y - end).fold(0.0f32, f32::max);
                    let more = app.chat.borrow().rows.len();
                    check(format!("{rows} rows, then {more}"), more > rows);
                    check(format!("{} frames, at most {past:.1} past its place, {back:.1} back up", off.len()), !off.is_empty() && past <= 1.5 && back <= 1.5);
                    println!("jump-load: done");
                });
            }
            // `new-left`: what was new in a channel is not once it was left,
            // for one with nothing new, and come back to. Prints FAULT.
            "new-left" => {
                store.apply("MESSAGE_CREATE", &message(id_at(20, 72), 3, "Something new."));
                let dm = Snowflake::new(DM);
                store.write(|state| {
                    state.mark_read(Snowflake::new(GENERAL), Snowflake::new(id_at(1_000, 0)));
                    if let Some(newest) = state.last_message_id(dm) {
                        state.mark_read(dm, newest);
                    }
                });
                let (Some(general), Some(other)) = (channel(GENERAL), channel(DM)) else { return };
                let app = self.clone();
                glib::spawn_future_local(async move {
                    let check = |what: &str, right: bool| println!("{}: {what}", if right { "new-left" } else { "FAULT" });
                    let shown = || app.has_unread_noted() && app.new_messages.bar.is_visible();
                    app.open_channel(general.clone());
                    glib::timeout_future(Duration::from_millis(1200)).await;
                    check("new when opened", shown());
                    app.open_channel(general.clone());
                    glib::timeout_future(Duration::from_millis(300)).await;
                    check("still, opened again without leaving", shown());
                    app.open_channel(other);
                    glib::timeout_future(Duration::from_millis(600)).await;
                    check("nothing in the other", !shown());
                    app.open_channel(general);
                    glib::timeout_future(Duration::from_millis(600)).await;
                    check("not new when come back to", !app.has_unread_noted() && !app.new_messages.bar.is_visible());
                    // Something arrives unseen; a click on the red line reads it.
                    store.apply("MESSAGE_CREATE", &message(id_at(30, 73), 3, "Something newer."));
                    app.note_unread(Snowflake::new(GENERAL));
                    glib::timeout_future(Duration::from_millis(600)).await;
                    check("new again", shown());
                    app.read_what_is_new();
                    glib::timeout_future(Duration::from_millis(300)).await;
                    check("read by the line", !app.has_unread_noted() && !app.new_messages.bar.is_visible());
                    println!("new-left: done");
                });
            }
            "video-link" => {
                // A link to an uploaded video with words after it, whose
                // still does not load (offline).
                let link = "https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1&is=2&hm=3&";
                let mut posted = message(id_at(1_000, 61), 2, &format!("{link}\n\nwords after the link"));
                posted["embeds"] = json!([{"type": "video", "url": link, "video": {"url": link, "width": 1920, "height": 1080,
                    "proxy_url": "https://media.discordapp.net/attachments/1/2/clip.mp4?ex=1&is=2&hm=3&"}}]);
                store.apply("MESSAGE_CREATE", &posted);
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
            }
            "embed-parts" => {
                // A link whose preview is made of components, as sites like
                // fixsteamcommunity.com send. KUBECORD_DEMO_PICTURE: its GIF.
                let mut posted = message(id_at(1_000, 60), 2, "https://example.org/post/1");
                let picture = std::env::var("KUBECORD_DEMO_PICTURE").unwrap_or_default();
                posted["embeds"] = json!([{"type": "components", "url": "https://example.org/post/1", "components": [
                    {"type": 17, "accent_color": 0x66c0f4, "components": [
                        {"type": 10, "content": "### [stargate: updated](https://example.org/1)\nBy [somebody](https://example.org/2)\n\nCollection - 8 items\n\nAn up-to-date version, temporary until the first one is updated.\n\nContent Type: [Addon](https://example.org/3)"},
                        {"type": 12, "items": [{"media": {"url": picture, "proxy_url": picture, "width": 268, "height": 268, "content_type": "image/gif"}, "description": null, "spoiler": false}]},
                        {"type": 14, "divider": true, "spacing": 1},
                        {"type": 1, "components": [{"type": 2, "style": 5, "label": "Open on Steam", "url": "https://example.org/4"},
                                                   {"type": 2, "style": 1, "label": "Not shown", "custom_id": "x"}]},
                        {"type": 10, "content": "-# FxSteam by Rocks"}
                    ]}]}]);
                store.apply("MESSAGE_CREATE", &posted);
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
            }
            "narrow" => self.demo_narrow(&store, GENERAL, DM),
            "embed-corner" => {
                // A GIF of yours: its star and the cross that removes it.
                let link = "https://tenor.com/view/cat-1";
                let mut posted = message(id_at(1_000, 61), ME, link);
                posted["embeds"] = json!([{"type": "gifv", "url": link, "provider": {"name": "Tenor"},
                    "thumbnail": {"url": "https://media.tenor.com/a/cat.png", "width": 320, "height": 240},
                    "video": {"url": "https://media.tenor.com/a/cat.mp4", "width": 320, "height": 240}}]);
                store.apply("MESSAGE_CREATE", &posted);
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let of = |class: &str| {
                        descendants::<gtk::Button>(app.window.upcast_ref())
                            .into_iter()
                            .filter(|button| button.has_css_class(class) && button.is_mapped())
                            .find_map(|button| button.compute_bounds(&app.window))
                    };
                    let (star, cross) = (of("kc-gif-star"), of("kc-embed-remove"));
                    let apart = star.zip(cross).is_some_and(|(star, cross)| star.intersection(&cross).is_none());
                    eprintln!("embed-corner: {} star {star:?} cross {cross:?}", if apart { "PASS" } else { "FAIL" });
                    app.window.close();
                });
            }
            "menu-names" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                let app = self.clone();
                let store = store.clone();
                glib::spawn_future_local(async move {
                    glib::timeout_future(Duration::from_millis(2500)).await;
                    let anchor = app.window.clone().upcast::<gtk::Widget>();
                    let (mut shown, mut gone) = (0, 0);
                    store.write(|state| {
                        if let Some(guild) = state.guilds.get_mut(&Snowflake::new(GUILD)) {
                            guild.owner_id = Some(Snowflake::new(ME));
                        }
                    });
                    let long = "Lambda Ignition and somebody with a very long name";
                    let names = ["Kube", "MusOak", "Lambda Ignition", "lambda ignition", "LambdaIgnition"].map(str::to_owned);
                    let names = names.into_iter().chain((10..long.len()).map(|end| long[..end].trim().to_owned()));
                    for name in names {
                        store.apply(
                            "GUILD_MEMBER_UPDATE",
                            &json!({"guild_id": GUILD.to_string(), "nick": name, "roles": [], "joined_at": "2020-01-01T00:00:00Z",
                                    "user": {"id": ADA.to_string(), "username": "ada", "global_name": "Ada", "discriminator": "0"}}),
                        );
                        let Some(menu) = app.show_user_menu(Snowflake::new(ADA), &anchor, 420.0, 120.0) else { continue };
                        glib::timeout_future(Duration::from_millis(150)).await;
                        let there = menu.is_mapped();
                        if there { shown += 1 } else { gone += 1 }
                        let named = descendants::<gtk::Label>(menu.upcast_ref()).iter().any(|label| label.text().contains(&name));
                        eprintln!("menu-names: there={there} named={named} {}×{} {name}", menu.width(), menu.height());
                        menu.popdown();
                        glib::timeout_future(Duration::from_millis(60)).await;
                    }
                    eprintln!("menu-names: {} ({shown} shown, {gone} gone)", if gone == 0 { "PASS" } else { "FAIL" });
                    app.window.close();
                });
            }
            "long-menus" | "long-menus-call" | "long-menus-hand" => {
                if mode != "long-menus" {
                    // In a call with Ada, who shows a stream you watch: her
                    // menu has sliders then.
                    for (user, stream) in [(ADA, true), (ME, false)] {
                        store.apply(
                            "VOICE_STATE_UPDATE",
                            &json!({"user_id": user.to_string(), "channel_id": LOUNGE.to_string(),
                                    "guild_id": GUILD.to_string(), "session_id": "x", "self_stream": stream}),
                        );
                    }
                    self.with_session_mut(|session| {
                        session.voice = Some(VoiceUiState {
                            guild_id: Some(Snowflake::new(GUILD)),
                            channel_id: Snowflake::new(LOUNGE),
                            muted: false,
                            deafened: false,
                            camera: false,
                            streaming: false,
                            watching: Some(Snowflake::new(ADA)),
                            since: std::time::Instant::now(),
                        });
                    });
                }
                if mode == "long-menus-hand" {
                    // Your own server: everything there is to do with her.
                    store.write(|state| {
                        if let Some(guild) = state.guilds.get_mut(&Snowflake::new(GUILD)) {
                            guild.owner_id = Some(Snowflake::new(ME));
                        }
                    });
                    if let Some(general) = channel(GENERAL) {
                        self.open_channel(general);
                    }
                    // For a pointer that really clicks: anywhere is Ada.
                    self.attach_user_menu(&self.window, Snowflake::new(ADA));
                    return;
                }
                let app = self.clone();
                glib::spawn_future_local(async move {
                    glib::timeout_future(Duration::from_millis(1500)).await;
                    let anchor = app.window.clone().upcast::<gtk::Widget>();
                    let room = app.window.height();
                    let mut fine = true;
                    for part in [0, 25, 50, 75, 98] {
                        let y = room * part / 100;
                        let Some(menu) = app.show_user_menu(Snowflake::new(ADA), &anchor, 420.0, f64::from(y)) else { continue };
                        glib::timeout_future(Duration::from_millis(500)).await;
                        let there = menu.is_mapped();
                        fine &= there;
                        let (least, best) = (menu.preferred_size().0, menu.preferred_size().1);
                        eprintln!("long-menus: at least {}×{}, best {}×{}", least.width(), least.height(), best.width(), best.height());
                        eprintln!("long-menus: click at {y} of {room}: there={there}, {} tall", menu.height());
                        menu.popdown();
                        glib::timeout_future(Duration::from_millis(200)).await;
                    }
                    eprintln!("long-menus: {}", if fine { "PASS" } else { "FAIL" });
                    app.window.close();
                });
            }
            "menu-holds" => {
                self.open_channel(general.clone());
                self.demo_menu_holds(Snowflake::new(GENERAL));
            }
            "forums" => self.demo_forums(&store, GUILD),
            "sidebar-steady" => self.demo_sidebar_steady(&store),
            "video-ends" => self.demo_video_ends(&store),
            "text-menu" => {
                self.open_channel(general.clone());
                self.demo_text_menu(Snowflake::new(GENERAL));
            }
            "rail-folder" => self.demo_rail_folder(&store),
            "rail-hover" => self.demo_rail_hover(&store),
            // Opens the account menu and leaves it open.
            "account-menu" => {
                let popover = self.account_popover.clone();
                self.render_account_controls();
                let app = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    glib::timeout_future(std::time::Duration::from_secs(4)).await;
                    popover.popup();
                    glib::timeout_future(std::time::Duration::from_secs(1)).await;
                    let row = |app: &Rc<Self>| app.account_popover_box.first_child();
                    let Some(app) = app.upgrade() else { return };
                    let before = row(&app);
                    app.render_account_controls();
                    eprintln!("demo: account-menu: {} high, {} when it says the same", popover.height(),
                        if before.is_some() && before == row(&app) { "kept" } else { "FAULT: made anew" });
                    if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                        let _ = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.menu.png")));
                    }
                });
            }
            // Three ways to go down, for what the log says then.
            "crash" => {
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), || {
                    // SAFETY: none; it is meant to fail.
                    unsafe { std::ptr::write_volatile(std::hint::black_box(8) as *mut u32, 1) };
                });
            }
            // What `stack-overflow` ends in, said rather than done: Wine has
            // no stack left to tell a program of the real one.
            #[cfg(windows)]
            "says-overflow" => {
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), || {
                    // SAFETY: none; it is meant to end the program.
                    unsafe {
                        windows::Win32::System::Diagnostics::Debug::RaiseException(0xC000_00FD, 1, None);
                    }
                });
            }
            "stack-overflow" => {
                #[allow(unconditional_recursion)]
                fn deeper(from: &[u8; 512]) -> u8 {
                    let more = std::hint::black_box([from[0].wrapping_add(1); 512]);
                    deeper(&more).wrapping_add(more[1])
                }
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), || {
                    std::hint::black_box(deeper(&[0; 512]));
                });
            }
            "abort" => {
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), || std::process::abort());
            }
            "library-error" => {
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), || glib::g_error!("Demo", "a library gives up"));
            }
            "members-scroll" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                self.demo_members_scroll(&store, GUILD, GENERAL);
            }
            "member-sections" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                self.demo_member_sections(&store, GUILD, GENERAL);
            }
            // `threads-…`: see there.
            mode if mode.starts_with("threads") => self.demo_threads(&store, mode, (GUILD, GENERAL, DM)),
            // `channel-list`: see `channel_list_audit`.
            "channel-list" => self.demo_channel_list(&store, 20),
            "channel-list-large" => self.demo_channel_list(&store, 95),
            // `windows`, `heavy`: see `heavy`.
            "windows" => self.demo_windows(),
            "heavy" => self.demo_heavy(account, &store, false),
            "resize" | "servers" | "frames" => self.demo_heavy(account, &store, true),
            #[cfg(any(windows, target_os = "macos", feature = "activities"))]
            "activity" => self.demo_activity(account),
            // `row-heights`: no blank space left in messages (see there too).
            "row-heights" => self.row_heights(&store),
            // `memory`: see `memory`.
            "memory" | "wander" => self.demo_memory(&store),
            "left-places" => self.demo_left_places(&store),
            // `person-settings`: Ada's settings dialog (from the cog on her
            // profile), with her messages kept forever.
            "person-settings" => {
                self.open_channel(general);
                self.set_person_rule(
                    Snowflake::new(ADA),
                    Some(crate::logger::KeepPair { text: crate::logger::Keep::Forever, media: crate::logger::Keep::Year }),
                );
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    app.show_person_settings(Snowflake::new(ADA), "Ada");
                });
            }
            // A DM with Ada open (its header's buttons).
            "dm" => {
                if let Some(dm) = channel(DM) {
                    self.open_channel(dm);
                }
            }
            // `dm-scroll`: a long DM, scrolled up by hand a moment after it
            // opens; prints where the view is every 100 ms after (it must
            // stay where it was put).
            "dm-scroll" => {
                for index in 0..80u64 {
                    let id = id_at(6_000_000 - index * 60_000, index);
                    let mut value = message(id, 1 + index % 2, &format!("DM message {index} with some words to wrap a little"));
                    value["channel_id"] = json!(DM.to_string());
                    value.as_object_mut().map(|object| object.remove("guild_id"));
                    store.apply("MESSAGE_CREATE", &value);
                }
                if let Some(dm) = channel(DM) {
                    self.open_channel(dm);
                }
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let adjustment = app.messages_scroll.vadjustment();
                    let target = (adjustment.upper() - adjustment.page_size() - 900.0).max(0.0);
                    eprintln!("demo: scroll to {target:.0} (upper {:.0})", adjustment.upper());
                    adjustment.set_value(target);
                    let ticks = std::cell::Cell::new(0);
                    glib::timeout_add_local(Duration::from_millis(100), move || {
                        eprintln!("demo: value {:.0} upper {:.0}", adjustment.value(), adjustment.upper());
                        ticks.set(ticks.get() + 1);
                        if ticks.get() < 10 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                    });
                });
                // Then a page of older messages arrives, as from scrolling
                // up: a row on screen must keep its place in every frame.
                let app = self.clone();
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                    let adjustment = app.messages_scroll.vadjustment();
                    let Some(row) = app.chat.borrow().rows.iter().find_map(|entry| {
                        let bounds = entry.row.compute_bounds(&app.messages_column)?;
                        (f64::from(bounds.y()) > adjustment.value()).then(|| entry.row.clone())
                    }) else {
                        return;
                    };
                    let place = |row: &gtk::ListBoxRow| {
                        row.compute_bounds(&app.messages_column)
                            .map_or(f64::NAN, |bounds| f64::from(bounds.y()) - app.messages_scroll.vadjustment().value())
                    };
                    eprintln!("demo: before older: row at {:.0}", place(&row));
                    let older: Vec<kc_state::Message> = (0..50u64)
                        .filter_map(|index| {
                            let id = id_at(1_000_000 - index * 10_000, 200 + index);
                            let mut value = message(id, 2, &format!("Older DM message {index}"));
                            value["channel_id"] = json!(DM.to_string());
                            value.as_object_mut().map(|object| object.remove("guild_id"));
                            serde_json::from_value(value).ok()
                        })
                        .collect();
                    store.load_history(Snowflake::new(DM), older);
                    // As painted: after each frame (a tick callback runs
                    // before layout and would miss a frame drawn wrong).
                    let frames = std::cell::Cell::new(0);
                    let app2 = app.clone();
                    if let Some(clock) = app.window.frame_clock() {
                        let handler: std::rc::Rc<std::cell::Cell<Option<glib::SignalHandlerId>>> = std::rc::Rc::default();
                        let (stop, clock2) = (handler.clone(), clock.clone());
                        handler.set(Some(clock.connect_after_paint(move |_| {
                            let y = row
                                .compute_bounds(&app2.messages_column)
                                .map_or(f64::NAN, |bounds| f64::from(bounds.y()) - app2.messages_scroll.vadjustment().value());
                            eprintln!("demo: frame {}: row at {y:.0}", frames.get());
                            frames.set(frames.get() + 1);
                            if frames.get() >= 15 && let Some(id) = stop.take() {
                                clock2.disconnect(id);
                            }
                        })));
                    }
                });
            }
            // `smears`: a long DM, scrolled up and down again to its end by
            // wheel; "demo: rest" once still, then the window fades and
            // comes back, which draws every pixel anew ("demo: redrawn"). A
            // picture of the screen taken at each must be the same: a
            // difference is what the scroll left behind.
            "smears" => {
                for index in 0..600u64 {
                    let id = id_at(36_000_000 - index * 60_000, index);
                    let mut value = message(id, 1 + index % 2, "there's more food but alot of it i can't eat");
                    value["channel_id"] = json!(DM.to_string());
                    value.as_object_mut().map(|object| object.remove("guild_id"));
                    store.apply("MESSAGE_CREATE", &value);
                }
                if let Some(dm) = channel(DM) {
                    self.open_channel(dm);
                }
                for (at, steps) in [(2500, -2.0), (3200, -2.0), (3900, 2.0), (4600, 3.0)] {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(at), move || {
                        crate::smooth_scroll::glide_by(&app.messages_scroll, steps);
                    });
                }
                // Then slowly, a pixel at a time, with something else moving:
                // the end of a glide on a fast monitor.
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(5300), move || {
                    let spinner = gtk::Spinner::builder().spinning(true).halign(gtk::Align::End).valign(gtk::Align::Start).build();
                    if let Some(over) = app.messages_scroll.ancestor(gtk::Overlay::static_type()).and_downcast::<gtk::Overlay>() {
                        over.add_overlay(&spinner);
                    }
                    let adjustment = app.messages_scroll.vadjustment();
                    adjustment.set_value(adjustment.value() - 8.0);
                    let left = std::cell::Cell::new(8);
                    glib::timeout_add_local(Duration::from_millis(100), move || {
                        adjustment.set_value(adjustment.value() + 1.0);
                        left.set(left.get() - 1);
                        if left.get() > 0 {
                            return glib::ControlFlow::Continue;
                        }
                        spinner.set_visible(false);
                        glib::ControlFlow::Break
                    });
                });
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(6500), move || {
                    eprintln!("demo: rest");
                    glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                        app.window.set_opacity(0.5);
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            app.window.set_opacity(1.0);
                            glib::timeout_add_local_once(Duration::from_millis(1000), || eprintln!("demo: redrawn"));
                        });
                    });
                });
            }
            "font-toggle" => {
                // Theming's "Use Discord's Font" switched on and off by its
                // own switch, as a click does.
                self.open_channel(general);
                self.show_settings_page("theming");
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let rows = descendants::<libadwaita::SwitchRow>(&app.window.clone().upcast());
                    let font = rows.into_iter().find(|row| libadwaita::prelude::PreferencesRowExt::title(row) == "Use Discord's Font");
                    let Some(font) = font else {
                        eprintln!("demo: no font switch");
                        return;
                    };
                    let on = std::env::var("KUBECORD_FONT_TO").as_deref() != Ok("off");
                    eprintln!("demo: font switch was {}, setting {on}", font.is_active());
                    font.set_active(on);
                    // Its Nix badge, when the setting is declared.
                    let badges = descendants::<gtk::Label>(&font.clone().upcast());
                    if let Some(badge) = badges.iter().find(|label| label.has_css_class("kc-nix-badge")) {
                        eprintln!("demo: font badge reads {:?}", badge.label());
                    }
                });
            }
            "uploads" => {
                // Files attached to a message not yet sent: a picture, an
                // animated GIF (KUBECORD_UPLOAD_GIF, a path) and a text file.
                self.open_channel(general);
                let mut files: Vec<std::path::PathBuf> = vec![
                    "data/icons/kubecord.png".into(),
                    "Cargo.toml".into(),
                    "README.md".into(),
                ];
                if let Some(gif) = std::env::var_os("KUBECORD_UPLOAD_GIF") {
                    files.insert(1, gif.into());
                }
                // KUBECORD_UPLOAD_FILES: these instead (paths, `:`-separated).
                if let Some(list) = std::env::var_os("KUBECORD_UPLOAD_FILES") {
                    files = std::env::split_paths(&list).collect();
                }
                for path in files {
                    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                    match std::fs::read(&path) {
                        Ok(bytes) => self.add_upload(name, bytes),
                        Err(error) => eprintln!("demo: could not read {}: {error}", path.display()),
                    }
                }

                // KUBECORD_UPLOAD_DROP_HINT: show what dragging files over
                // the chat looks like.
                if std::env::var_os("KUBECORD_UPLOAD_DROP_HINT").is_some() {
                    self.chat_drop_hint.set_visible(true);
                }
                // KUBECORD_UPLOAD_RESPOND=auto|compress: answer the "File
                // Too Large" prompt a file over the limit raised.
                if let Ok(response) = std::env::var("KUBECORD_UPLOAD_RESPOND") {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(500), move || {
                        use adw::prelude::{AdwApplicationWindowExt as _, AdwDialogExt};
                        let Some(alert) = adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window).and_downcast::<adw::AlertDialog>() else {
                            eprintln!("demo: no File Too Large prompt is open");
                            return;
                        };
                        alert.emit_by_name::<()>("response", &[&response]);
                        AdwDialogExt::close(&alert);
                    });
                }

                // KUBECORD_UPLOAD_SEND: send them with no text. Offline the
                // upload fails, which shows that a send was attempted.
                if std::env::var_os("KUBECORD_UPLOAD_SEND").is_some() {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(800), move || {
                        app.send_current();
                        let left = app.with_session(|session| session.uploads.len()).unwrap_or(0);
                        eprintln!("demo: sent with no text; {left} attachments left in the box");
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                            let notices = descendants::<gtk::Label>(&app.notices.clone().upcast());
                            let texts: Vec<String> = notices.iter().map(|label| label.text().to_string()).collect();
                            eprintln!("demo: notices: {texts:?}");
                        });
                    });
                }
            }
            "spelling" => {
                // Right-click a misspelled word: its corrections, then Add to
                // Dictionary.
                self.open_channel(general);
                self.set_composer_text("I recieve teh mesage");
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let started = std::time::Instant::now();
                    let found = crate::spelling::suggestions("mesage", 5);
                    eprintln!("demo: mesage -> {found:?} in {:?}", started.elapsed());
                    let buffer = app.composer.buffer();
                    let at = app.composer.iter_location(&buffer.iter_at_offset(11));
                    let (x, y) = app.composer.buffer_to_window_coords(
                        gtk::TextWindowType::Widget,
                        at.x() + 2,
                        at.y() + at.height() / 2,
                    );
                    let Some(popover) = app.spelling_menu(x as f64, y as f64) else {
                        eprintln!("demo: no menu at teh");
                        return;
                    };
                    // Without a real click the compositor may refuse the
                    // popover's input grab, so show it without auto-hide.
                    popover.set_autohide(false);
                    popover.popup();
                    if let Ok(path) = std::env::var("KUBECORD_POPOVER_SHOT") {
                        glib::timeout_add_local_once(Duration::from_secs(1), move || {
                            if let Err(error) =
                                crate::app::save_window_png(&popover, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the menu: {error}");
                            }
                            // Pick the first correction, as a click would.
                            let _ = popover.activate_action("spell.replace", Some(&"the".to_variant()));
                            let app = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(300), move || {
                                eprintln!("demo: after choosing = {:?}", app.composer_text());
                            });
                        });
                    }
                });
            }
            "shortcode" => {
                // `:smi` lists standard emoji; closing `:smile:` makes it one.
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    app.composer.grab_focus();
                    app.composer.buffer().insert_at_cursor("hi :smi");
                    let app = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let shown = crate::composer::completion_titles();
                        eprintln!("demo: list for :smi = {shown:?}");
                        let buffer = app.composer.buffer();
                        buffer.insert_at_cursor("le");
                        buffer.insert_at_cursor(":");
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            eprintln!("demo: after :smile: = {:?}", app.composer_text());
                        });
                    });
                });
            }
            "emoji-undo" => {
                // Undo and redo over an emoji drawn as an image: each step
                // brings back exactly the text before it, no duplicates.
                self.open_channel(general);
                let app = self.clone();
                let report = |app: &Rc<Self>, label: &str| {
                    let buffer = app.composer.buffer();
                    let images = buffer
                        .slice(&buffer.start_iter(), &buffer.end_iter(), true)
                        .matches('\u{fffc}')
                        .count();
                    eprintln!("demo: {label}: {:?} ({images} images)", app.composer_text());
                };
                let steps: Vec<(u64, &'static str)> = vec![
                    (500, "type"),
                    (1500, "emoji"),
                    (2500, "undo"),
                    (3000, "undo"),
                    (3500, "undo"),
                    (4000, "redo"),
                    (4500, "redo"),
                    (5000, "redo"),
                ];
                for (delay, step) in steps {
                    let app = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                        let buffer = app.composer.buffer();
                        match step {
                            "type" => buffer.insert_at_cursor("go "),
                            "emoji" => buffer.insert_at_cursor("🚀"),
                            "undo" => app.undo_composer(false),
                            _ => app.undo_composer(true),
                        }
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(200), move || {
                            report(&app, step);
                        });
                    });
                }
            }
            "gif-link" => {
                // A bare link to a GIF (an `image` embed), as favourites send.
                store.apply("MESSAGE_CREATE", &gif_link_message(id_at(0, 41), ADA));
                self.open_channel(general);
            }
            "gif-cdn-link" => {
                // A signed cdn.discordapp.com attachment link that Discord sent
                // no embed for: the client shows the GIF itself.
                let mut message = gif_link_message(id_at(0, 41), ADA);
                message["content"] = json!(DEMO_CDN_GIF);
                message["embeds"] = json!([]);
                store.apply("MESSAGE_CREATE", &message);
                self.open_channel(general);
            }
            "gif-video" => {
                // A bare link to a Klipy MP4, as Discord embeds it: a `video`
                // embed carrying only the video.
                let url = "https://static.klipy.com/ii/a15b48460c436e1e92c85ffc680932cc/d1/60/IgO8Znh3bKlSCc.mp4";
                let mut message = gif_link_message(id_at(0, 41), ADA);
                message["content"] = json!(url);
                message["embeds"] = json!([{
                    "type": "video", "url": url,
                    "video": {
                        "url": url, "width": 402, "height": 360,
                        "content_type": "video/mp4", "flags": 0,
                    },
                }]);
                // Arrives after the channel is open, at the bottom, as a GIF
                // just sent does: it must start playing without a scroll.
                self.open_channel(general);
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    store.apply("MESSAGE_CREATE", &message);
                    eprintln!("demo: gif sent");
                });
            }
            "gif-unfurl" => {
                // The real sequence for a posted GIF link: the bare link first
                // (shown by the client itself), then Discord's update adding
                // its preview -- shaped as Discord sends it: the embed's `url`
                // without the signature, the thumbnail's with it.
                let id = id_at(0, 41);
                let mut message = gif_link_message(id, ADA);
                message["content"] = json!(DEMO_CDN_GIF);
                message["embeds"] = json!([]);
                store.apply("MESSAGE_CREATE", &message);
                self.open_channel(general);
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let bare = DEMO_CDN_GIF.split('?').next().unwrap_or(DEMO_CDN_GIF);
                    let proxy = DEMO_CDN_GIF.replace("cdn.discordapp.com", "media.discordapp.net");
                    message["embeds"] = json!([{
                        "type": "image", "url": bare,
                        "thumbnail": {
                            "url": DEMO_CDN_GIF, "proxy_url": proxy,
                            "width": 1280, "height": 966,
                            "content_type": "image/gif", "flags": 0,
                        },
                        "content_scan_version": 4,
                    }]);
                    store.apply("MESSAGE_UPDATE", &message);
                    eprintln!("demo: preview attached");
                });
            }
            "code" => {
                let blocks = [
                    "Here's the fix:\n```rust\nfn main() {\n    // Greets the world.\n    let name = \"world\";\n    println!(\"Hello, {name}! {}\", 1 + 2);\n}\n```\nworks now",
                    "```py\nimport os\n\ndef walk(path: str) -> list[str]:\n    return [f for f in os.listdir(path) if f.endswith('.py')]\n```",
                    "config 👍\n```nix\n{ pkgs, ... }: {\n  programs.kubecord.enable = true;\n  environment.systemPackages = [ pkgs.git ];\n}\n```",
                    "```ts\nconst add = (a: number, b: number): number => a + b; // <b>not bold</b>\n```\n```\nno language here, just text\n```\n```madeuplang\nplain too\n```",
                ];
                for (index, content) in blocks.iter().enumerate() {
                    store.apply("MESSAGE_CREATE", &message(id_at(0, 50 + index as u64), GRACE, content));
                }
                self.open_channel(general);
                // KUBECORD_CODE_SELECT: a selection across the code blocks.
                if std::env::var_os("KUBECORD_CODE_SELECT").is_some() {
                    let app = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || app.demo_select_across());
                }
            }
            "select-across" => {
                // A selection dragged across several messages, one with
                // emoji in Discord's art (it copies as the emoji).
                store.apply("MESSAGE_CREATE", &message(id_at(0, 50), GRACE, "Nice work on that 👍🏽 really"));
                store.apply("MESSAGE_CREATE", &message(id_at(0, 51), GRACE, "and one more thing"));
                // What a click does still reaches the text: a link, a
                // spoiler, and both beside an emoji.
                store.apply("MESSAGE_CREATE", &message(id_at(0, 52), GRACE, "https://example.invalid/plain and ||hidden||"));
                store.apply("MESSAGE_CREATE", &message(id_at(0, 53), GRACE, "👍🏽 https://example.invalid/emoji and ||secret||"));
                self.open_channel(general);
                let app = self.clone();
                if std::env::var_os("KUBECORD_NO_SELECT").is_none() {
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || app.demo_select_across());
                }
            }
            "jump" => {
                // A jump to an older message with GIFs around it still loading
                // (their rows grow after the jump): it must stay in the middle,
                // and its highlight fade.
                let target = id_at(0, 30);
                for index in 0..4 {
                    store.apply("MESSAGE_CREATE", &gif_message(id_at(0, 20 + index), ADA));
                }
                store.apply("MESSAGE_CREATE", &message(target, GRACE, "This is the message the jump goes to."));
                for index in 0..4 {
                    store.apply("MESSAGE_CREATE", &gif_message(id_at(0, 40 + index), ADA));
                }
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(300), move || {
                    // Rebuilt first, as after fetching the page around it.
                    app.chat.borrow_mut().channel = None;
                    app.render_messages();
                    eprintln!("demo: jumped: {}", app.jump_to_message(Snowflake::new(target)));
                    // KUBECORD_JUMP_REBUILD: its row is rebuilt mid-highlight,
                    // as older messages going in above it do.
                    if std::env::var_os("KUBECORD_JUMP_REBUILD").is_some() {
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            app.message_updated(Snowflake::new(GENERAL), Snowflake::new(target));
                            eprintln!("demo: target row rebuilt");
                        });
                    }
                    for ms in [300u64, 1500, 3000, 5000] {
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                            let chat = app.chat.borrow();
                            let Some(entry) = chat.rows.iter().find(|entry| entry.id == Snowflake::new(target)) else { return };
                            let Some(bounds) = entry.row.compute_bounds(&app.messages_scroll) else { return };
                            let centre = f64::from(bounds.y() + bounds.height() / 2.0);
                            let view = f64::from(app.messages_scroll.height()) / 2.0;
                            let adjustment = app.messages_scroll.vadjustment();
                            eprintln!(
                                "demo: after {ms} ms the target is {:+.0} px from the middle (scroll {:.0} of {:.0}, flash={} fading={})",
                                centre - view,
                                adjustment.value(),
                                adjustment.upper() - adjustment.page_size(),
                                entry.body.has_css_class("kc-flash"),
                                entry.body.has_css_class("kc-flash-out")
                            );
                        });
                    }
                });
            }
            "safety" => {
                // The safety limits' dialogs: new DMs until it asks
                // (KUBECORD_SAFETY_COUNT sets how many go first; 5 reaches
                // the hourly cap).
                let count: usize = std::env::var("KUBECORD_SAFETY_COUNT")
                    .ok()
                    .and_then(|count| count.parse().ok())
                    .unwrap_or(2);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                    // Spread out, so only the caps (not the warning) apply
                    // past the first few.
                    let age = std::env::var("KUBECORD_SAFETY_AGE")
                        .ok()
                        .and_then(|age| age.parse().ok())
                        .unwrap_or(11 * 60);
                    for _ in 0..count {
                        crate::safety::demo_record(&app, crate::safety::Action::NewDm, age);
                    }
                    app.guard(crate::safety::Action::NewDm, |_| eprintln!("demo: the new DM went ahead"));
                });
            }
            "composer-lines" => {
                // KUBECORD_NO_OVERLAY_SCROLL: scrollbars that take room, as
                // some desktops set.
                if std::env::var_os("KUBECORD_NO_OVERLAY_SCROLL").is_some()
                    && let Some(settings) = gtk::Settings::default()
                {
                    settings.set_gtk_overlay_scrolling(false);
                }
                // Typed a character a frame until the text wraps onto a
                // second line, as typing does; KUBECORD_COMPOSER_CHARS sets
                // how many.
                self.open_channel(general);
                let count: usize = std::env::var("KUBECORD_COMPOSER_CHARS")
                    .ok()
                    .and_then(|count| count.parse().ok())
                    .unwrap_or(70);
                let text: Vec<char> = std::env::var("KUBECORD_COMPOSER_TEXT")
                    .unwrap_or_else(|_| "sdfsdfklsjdfklsdfkljsdklfjsjdklfjkls sdlkfjskldfjklsdlkfjklsd sldkfjsdlkjfklsjdfjkls".to_owned())
                    .chars()
                    .cycle()
                    .take(count)
                    .collect();
                let app = self.clone();
                let typed = std::cell::Cell::new(0);
                glib::timeout_add_local(Duration::from_millis(30), move || {
                    if typed.get() < text.len() {
                        let view = app.composer.upcast_ref::<gtk::Widget>();
                        let (needed, ..) = view.measure(gtk::Orientation::Vertical, view.width());
                        let buffer = app.composer.buffer();
                        let end = app.composer.iter_location(&buffer.end_iter());
                        eprintln!(
                            "demo: after {} chars the composer is {} tall, measures {needed}, last char at y {} h {}",
                            typed.get(),
                            view.height(),
                            end.y(),
                            end.height()
                        );
                        app.composer.emit_insert_at_cursor(&text[typed.get()].to_string());
                        typed.set(typed.get() + 1);
                        return glib::ControlFlow::Continue;
                    }
                    let view = app.composer.upcast_ref::<gtk::Widget>();
                    let (natural, ..) = view.measure(gtk::Orientation::Vertical, view.width());
                    let scroll = view.parent().and_downcast::<gtk::ScrolledWindow>().map(|scroll| {
                        let adjustment = scroll.vadjustment();
                        (scroll.height(), adjustment.value(), adjustment.upper(), adjustment.page_size())
                    });
                    eprintln!(
                        "demo: composer is {} tall, its text needs {natural}; scroll (height, value, upper, page) {scroll:?}",
                        view.height()
                    );
                    let mut widget = view.clone();
                    while let Some(parent) = widget.parent() {
                        let bounds = widget.compute_bounds(&parent);
                        eprintln!(
                            "demo:   {} in {} at y {:?} height {:?} (parent {} tall)",
                            widget.type_(),
                            parent.type_(),
                            bounds.map(|b| b.y()),
                            bounds.map(|b| b.height()),
                            parent.height()
                        );
                        if parent.has_css_class("kc-composer") {
                            break;
                        }
                        widget = parent;
                    }
                    glib::ControlFlow::Break
                });
            }
            "composer-type" => {
                // Types KUBECORD_COMPOSER_SCRIPT a key at a time, the way the
                // text view's own key handling does (insert at the cursor,
                // then scroll the cursor on screen; "\n" is Shift+Enter,
                // "\b" Backspace, "\p" a pasted paragraph of several lines
                // and "\c" clears the box, as sending does), every
                // KUBECORD_TYPE_MS milliseconds.
                // Before each key and for a while after the last, it reports
                // where the text sits in the box: the gap above its first
                // line and the gap below its last. They must be equal.
                if std::env::var_os("KUBECORD_NO_OVERLAY_SCROLL").is_some()
                    && let Some(settings) = gtk::Settings::default()
                {
                    settings.set_gtk_overlay_scrolling(false);
                }
                self.open_channel(general);
                let script: Vec<char> = std::env::var("KUBECORD_COMPOSER_SCRIPT")
                    .unwrap_or_else(|_| "hello there\nsecond line".to_owned())
                    .replace("\\n", "\n")
                    .replace("\\b", "\u{8}")
                    .replace("\\p", "\u{1}")
                    .replace("\\c", "\u{2}")
                    .chars()
                    .collect();
                let pause: u64 = std::env::var("KUBECORD_TYPE_MS")
                    .ok()
                    .and_then(|ms| ms.parse().ok())
                    .unwrap_or(60);
                let app = self.clone();
                let typed = std::cell::Cell::new(0usize);
                let after = std::cell::Cell::new(0u32);
                let worst = std::cell::Cell::new(0.0f64);
                glib::timeout_add_local(Duration::from_millis(pause), move || {
                    let (top, bottom, detail) = app.composer_gaps();
                    let index = typed.get();
                    // Text taller than the box scrolls: then the cursor must
                    // be in sight and the scroll range current instead.
                    let view = &app.composer;
                    let buffer = view.buffer();
                    let end = view.iter_location(&buffer.end_iter());
                    let scrolls = end.y() + end.height() + view.top_margin() + view.bottom_margin() > 220;
                    let (off, verdict) = if scrolls {
                        let cursor = view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
                        let visible = view.visible_rect();
                        let seen = cursor.y() >= visible.y()
                            && cursor.y() + cursor.height() <= visible.y() + visible.height();
                        let current = view
                            .vadjustment()
                            .is_some_and(|adjustment| adjustment.page_size() == f64::from(view.height()));
                        let at_end = cursor.y() == end.y();
                        match (seen, current) {
                            (true, true) if at_end && (bottom - 16.0).abs() > 1.0 => (97.0, "END-NOT-AT-BOTTOM"),
                            (true, true) => (0.0, "scrolling"),
                            (false, _) => (99.0, "CURSOR-HIDDEN"),
                            (true, false) => (98.0, "STALE-RANGE"),
                        }
                    } else {
                        // This ruler rounds each line's height on its own,
                        // so it can be a pixel out for wrapped text.
                        let off = (top - bottom).abs();
                        (off, if off > 1.0 { "OFF-CENTRE" } else { "centred" })
                    };
                    if off > 1.0 || std::env::var_os("KUBECORD_TYPE_VERBOSE").is_some() {
                        eprintln!("demo: {verdict} after {index} keys: gap above {top:.1}, below {bottom:.1} | {detail}");
                    }
                    worst.set(worst.get().max(off));
                    if index < script.len() {
                        let view = &app.composer;
                        let buffer = view.buffer();
                        match script[index] {
                            '\u{8}' => view.emit_backspace(),
                            '\u{1}' => {
                                buffer.begin_user_action();
                                buffer.insert_interactive_at_cursor(
                                    "a pasted paragraph that is long enough to wrap around once or twice in the box\nits second line\n\nand a fourth",
                                    true,
                                );
                                buffer.end_user_action();
                                view.scroll_mark_onscreen(&buffer.get_insert());
                            }
                            '\u{2}' => buffer.set_text(""),
                            key => {
                                buffer.begin_user_action();
                                buffer.insert_interactive_at_cursor(&key.to_string(), true);
                                buffer.end_user_action();
                                view.scroll_mark_onscreen(&buffer.get_insert());
                            }
                        }
                        typed.set(index + 1);
                        return glib::ControlFlow::Continue;
                    }
                    after.set(after.get() + 1);
                    if after.get() < 40 {
                        return glib::ControlFlow::Continue;
                    }
                    eprintln!("demo: typing done; worst gap difference {:.1}; finally above {top:.1}, below {bottom:.1} | {detail}", worst.get());
                    if let Some(application) = app.window.application() {
                        application.quit();
                    }
                    glib::ControlFlow::Break
                });
            }
            "drafts" => {
                // A draft per channel: typed in #general, then #topic-00,
                // then back. KUBECORD_DRAFTS_CHECK only opens #general (a
                // restart: its draft should be there).
                self.open_channel(general);
                let topic = channel(602);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    if std::env::var_os("KUBECORD_DRAFTS_CHECK").is_some() {
                        eprintln!("demo: after a restart, #general's box: {:?}", app.composer_text());
                        return;
                    }
                    app.set_composer_text("half a thought for general");
                    let Some(topic) = topic else { return };
                    let general = app.with_session(|session| session.store.read(|state| state.channels.get(&Snowflake::new(GENERAL)).cloned())).flatten();
                    app.open_channel(topic);
                    eprintln!("demo: in #topic-00 the box: {:?}", app.composer_text());
                    app.set_composer_text("something else for topic");
                    if let Some(general) = general {
                        app.open_channel(general);
                    }
                    eprintln!("demo: back in #general the box: {:?}", app.composer_text());
                });
            }
            "long-message" => {
                // A draft near the limit, then one far over it (the counter
                // shows the parts), then sent: offline, the first part fails
                // and every part's text goes back into the message box.
                self.open_channel(general);
                let near = "word ".repeat(380);
                self.set_composer_text(near.trim());
                eprintln!("demo: near the limit: {:?} visible={}", self.length_label.text(), self.length_label.is_visible());
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    let long = format!("{}\n\n{}", "first paragraph ".repeat(150), "second paragraph ".repeat(150));
                    app.set_composer_text(&long);
                    eprintln!("demo: over the limit: {:?} ({} characters)", app.length_label.text(), long.chars().count());
                    eprintln!("demo: parts: {:?}", crate::composer::split_message(long.trim(), 2000).iter().map(|part| part.chars().count()).collect::<Vec<_>>());
                    if std::env::var_os("KUBECORD_LONG_SEND").is_some() {
                        // `ask` leaves the question open; `file` and
                        // `messages` answer it.
                        let answer = std::env::var("KUBECORD_LONG_SEND").unwrap_or_default();
                        app.send_current();
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(700), move || {
                            use adw::prelude::*;
                            let question = adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window).and_downcast::<adw::AlertDialog>();
                            eprintln!("demo: asked: {:?}, box still holds {} characters", question.as_ref().and_then(|dialog| dialog.body().split('.').next().map(str::to_owned)), app.composer_text().chars().count());
                            let Some(question) = question.filter(|_| answer != "ask") else { return };
                            let wanted = if answer == "file" { "Send as a File" } else { "Send as 3 Messages" };
                            if let Some(button) = descendants::<gtk::Button>(question.upcast_ref()).into_iter().find(|button| descendants::<gtk::Label>(button.upcast_ref()).iter().any(|label| label.text() == wanted)) {
                                button.emit_clicked();
                            }
                            let sent = || app.chat.borrow().pending_sends.values().map(|draft| (draft.content.chars().count(), draft.uploads.iter().map(|file| (file.name.clone(), file.bytes.len())).collect::<Vec<_>>())).collect::<Vec<_>>();
                            eprintln!("demo: on its way: {:?}", sent());
                            let app = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                                eprintln!("demo: after sending, the box holds {} characters", app.composer_text().chars().count());
                            });
                        });
                    }
                });
            }
            "gif-sent" => {
                // A GIF link sent from the picker, as it arrives: the bare
                // link first, then Discord's update adding the GIF's embed. It
                // must start playing at the bottom without a channel switch.
                self.open_channel(general);
                let id = id_at(0, 58);
                let full = gif_link_message(id, ME);
                let mut bare = full.clone();
                bare["embeds"] = json!([]);
                let store = store.clone();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    store.apply("MESSAGE_CREATE", &bare);
                    eprintln!("demo: gif sent");
                    glib::timeout_add_local_once(Duration::from_millis(400), move || {
                        store.apply("MESSAGE_UPDATE", &full);
                        eprintln!("demo: embed arrived");
                    });
                });
            }
            "gif-words" => {
                // The picker with the GIFs of KUBECORD_GIF_DIR as favourites:
                // their captions are read, and found by.
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || app.demo_gif_words());
            }
            "gif-many" => {
                // Six GIF messages, more than fit: only those in view play,
                // and scrolling up starts the ones above.
                for index in 0..6 {
                    store.apply("MESSAGE_CREATE", &gif_message(id_at(0, 41 + index), ADA));
                }
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                    let adjustment = app.messages_scroll.vadjustment();
                    eprintln!("demo: scrolling up from {}", adjustment.value());
                    adjustment.set_value(adjustment.value() - 1200.0);
                });
            }
            "gif-rebuild" => {
                // Two GIFs; once playing, a re-check is asked for and the row
                // it would wait on is redrawn at once; then a third GIF
                // arrives and the view scrolls. All must keep playing.
                store.apply("MESSAGE_CREATE", &gif_message(id_at(120_000, 41), ADA));
                store.apply("MESSAGE_CREATE", &gif_message(id_at(60_000, 42), GRACE));
                self.open_channel(general.clone());
                let (app, store) = (self.clone(), store.clone());
                let channel = general.id;
                glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                    eprintln!("gif-rebuild: redraw while a re-check waits");
                    let adjustment = app.messages_scroll.vadjustment();
                    adjustment.set_value(adjustment.value() - 1.0);
                    app.message_updated(channel, Snowflake::new(id_at(60_000, 42)));
                    app.message_updated(channel, Snowflake::new(id_at(120_000, 41)));
                    let (app, store) = (app.clone(), store.clone());
                    glib::timeout_add_local_once(Duration::from_millis(800), move || {
                        eprintln!("gif-rebuild: third gif");
                        store.apply("MESSAGE_CREATE", &gif_message(id_at(0, 43), 4));
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(800), move || {
                            eprintln!("gif-rebuild: scroll");
                            let adjustment = app.messages_scroll.vadjustment();
                            adjustment.set_value(adjustment.upper() - adjustment.page_size());
                        });
                    });
                });
            }
            "gif" | "gif-viewer" => {
                // A message with a real animated-GIF attachment. The still
                // placeholder, GIF tag and layout render offline; the motion
                // itself needs the network (the CDN), so a screenshot shows a
                // frame, not the animation.
                let id = id_at(0, 41);
                store.apply("MESSAGE_CREATE", &gif_message(id, ADA));
                // Seed the favourites cache so the star on the GIF shows its
                // favourited (filled, visible) state in the demo; without this
                // it is only revealed on hover, which a screenshot cannot show.
                let url = "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif";
                crate::gif_favorites::set_all(vec![kc_http::Gif {
                    id: String::new(),
                    url: url.to_owned(),
                    src: url.to_owned(),
                    gif_src: url.to_owned(),
                    preview: url.to_owned(),
                    width: 400,
                    height: 400,
                    video: false,
                }]);
                self.open_channel(general);
                // KUBECORD_AUDIT_BUSY: something always moves and every frame
                // takes this many ms, as on a computer that paints slowly.
                if let Some(busy) = std::env::var("KUBECORD_AUDIT_BUSY").ok().and_then(|ms| ms.parse().ok()) {
                    self.window.add_tick_callback(move |window, _| {
                        window.queue_draw();
                        std::thread::sleep(std::time::Duration::from_millis(busy));
                        glib::ControlFlow::Continue
                    });
                }
                if mode == "gif-viewer" {
                    // Open the GIF in the viewer (it animates there when
                    // online); the still/first frame is what a screenshot
                    // catches.
                    let url = "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif";
                    let app = self.clone();
                    let url = url.to_owned();
                    glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                        app.show_image(&url, &url);
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            let app = app.clone();
                            let url = url.clone();
                            glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                                if let Some(window) = app.window_of(&format!("image:{url}")) {
                                    let path = format!("{path}.viewer.png");
                                    let _ = crate::app::save_window_png(
                                        &window,
                                        std::path::Path::new(&path),
                                    );
                                }
                            });
                        }
                    });
                }
            }
            "gif-picker" => {
                // The GIF picker filled with made-up animated results (the
                // demo REST points nowhere, so real trending/search cannot
                // load). The popover is a separate surface, so it is saved to
                // `<screenshot>.menu.png`.
                self.open_channel(general);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    let popover = app.demo_gif_picker();
                    if let (Ok(path), Some(popover)) =
                        (std::env::var("KUBECORD_SCREENSHOT"), popover)
                    {
                        glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                            let path = format!("{path}.menu.png");
                            let _ =
                                crate::app::save_window_png(&popover, std::path::Path::new(&path));
                        });
                    }
                });
            }
            "emoji-frequent" | "emoji-complete" | "emoji-react" => {
                // The emoji picker (Frequently Used from the config dir's
                // emoji_usage.json; KUBECORD_EMOJI_SEARCH types a search),
                // saved to `<screenshot>.menu.png`; `emoji-react` shows the
                // Add Reaction picker instead, and `emoji-complete` types `:`
                // and the search in the composer and saves the suggestions.
                self.open_channel(general);
                let search = std::env::var("KUBECORD_EMOJI_SEARCH").unwrap_or_default();
                let app = self.clone();
                let complete = mode == "emoji-complete";
                let react = mode == "emoji-react";
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    let popover: gtk::Popover = if complete {
                        app.composer.buffer().set_text(&format!(":{search}"));
                        app.completion.clone()
                    } else if react {
                        // The Add Reaction picker, hung off the attach button.
                        let popover = app.reaction_picker();
                        popover.set_autohide(false);
                        popover.set_parent(&app.attach_button);
                        popover.popup();
                        popover
                    } else {
                        let Some(popover) = app.emoji_button.popover() else {
                            return;
                        };
                        // Without a real click the compositor may refuse
                        // the popover's grab: no auto-hide.
                        popover.set_autohide(false);
                        app.emoji_button.popup();
                        if !search.is_empty() {
                            glib::timeout_add_local_once(Duration::from_millis(1000), {
                                let popover = popover.clone();
                                move || {
                                    let mut next = Some(popover.upcast::<gtk::Widget>());
                                    let mut stack = Vec::new();
                                    while let Some(widget) = next.take().or_else(|| stack.pop()) {
                                        if let Some(entry) = widget.downcast_ref::<gtk::SearchEntry>()
                                            && entry.is_mapped()
                                        {
                                            entry.set_text(&search);
                                            break;
                                        }
                                        let mut child = widget.first_child();
                                        while let Some(found) = child {
                                            child = found.next_sibling();
                                            stack.push(found);
                                        }
                                    }
                                }
                            });
                        }
                        popover
                    };
                    popover.set_autohide(false);
                    if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                        glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                            let path = format!("{path}.menu.png");
                            if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&path)) {
                                eprintln!("demo: could not save the emoji popover: {error}");
                            }
                        });
                    }
                });
            }
            "viewer" => {
                self.open_channel(general);
                // KUBECORD_VIEWER_URL / _ZOOM pick another picture and zoom
                // (a tall one shows whether zooming keeps its shape).
                let url: &'static str = std::env::var("KUBECORD_VIEWER_URL")
                    .ok()
                    .map(|url| &*Box::leak(url.into_boxed_str()))
                    .unwrap_or("https://cdn.discordapp.com/embed/avatars/2.png?size=1024");
                let zoom = std::env::var("KUBECORD_VIEWER_ZOOM")
                    .ok()
                    .and_then(|zoom| zoom.parse::<f64>().ok())
                    .unwrap_or(4.0);
                self.show_image(url, url);
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    app.demo_zoom_viewer(url, zoom);
                    let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") else {
                        return;
                    };
                    let app = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        if let Some(window) = app.window_of(&format!("image:{url}")) {
                            eprintln!("demo: viewer modal={}", window.is_modal());
                            // KUBECORD_MEDIA_MENU: the right-click menu over
                            // the picture (saved as `<screenshot>.menu.png`),
                            // and its Save (with KUBECORD_SAVE_TO).
                            if std::env::var_os("KUBECORD_MEDIA_MENU").is_some() {
                                app.demo_media_menu(window.upcast_ref(), url);
                            }
                            let path = format!("{path}.viewer.png");
                            if let Err(error) =
                                crate::app::save_window_png(&window, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the viewer: {error}");
                            }
                        }
                    });
                });
            }
            "notify" => {
                self.open_channel(general);
                self.demo_notify(&store, account);
            }
            mode if mode.starts_with("account-") => {
                self.open_home();
                self.demo_account(&store, account, mode);
            }
            "sounds" => {
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                self.demo_sounds(&store, account);
            }
            mode if mode.starts_with("channel-") => {
                self.open_channel(general);
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    app.demo_channels(&mode);
                });
            }
            mode if mode.starts_with("dm-") => {
                if let Some(dm) = channel(DM) {
                    self.open_channel(dm);
                }
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    let closes: Vec<gtk::Button> =
                        descendants::<gtk::Button>(&app.channel_box.clone().upcast())
                            .into_iter()
                            .filter(|button| button.has_css_class("kc-dm-close"))
                            .collect();
                    eprintln!("demo: DM close buttons={}", closes.len());
                    match mode.as_str() {
                        "dm-hover" => {
                            for close in &closes {
                                // The overlay holding the row and its ×.
                                if let Some(row) = close.parent() {
                                    row.set_state_flags(gtk::StateFlags::PRELIGHT, false);
                                }
                            }
                        }
                        // The group is listed first (it is newer).
                        "dm-leave" => {
                            if let Some(close) = closes.first() {
                                close.emit_clicked();
                            }
                        }
                        _ => {
                            app.with_session(|session| {
                                session.store.apply(
                                    "CHANNEL_DELETE",
                                    &json!({"id": DM.to_string(), "type": 1}),
                                )
                            });
                            let selected = app
                                .with_session(|session| session.selected_channel)
                                .flatten();
                            eprintln!("demo: after delete selected={selected:?}");
                        }
                    }
                });
            }
            mode if mode.starts_with("group-") => {
                match mode {
                    "group-create" | "group-picked" | "group-search" | "group-full" => {
                        self.open_home()
                    }
                    _ => {
                        if let Some(group) = channel(GROUP) {
                            self.open_channel(group);
                        }
                    }
                }
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    app.demo_group(&mode);
                });
            }
            mode if mode.starts_with("places-") => self.demo_places(mode, &store),
            mode if mode.starts_with("mod-") => {
                if let Some(lounge) = channel(LOUNGE) {
                    self.open_channel(lounge);
                }
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    app.demo_moderation(&mode);
                });
            }
            // The account menu with its per-account Log Out buttons
            // (saved to `<screenshot>.popover.png`), or the Log Out
            // confirmation dialog (an in-window dialog, in the main shot).
            "status" => {
                // Custom statuses: yours with a Unicode emoji, Ada's with a
                // server emoji (an image, which must show), then Edit Profile.
                store.write(|state| {
                    state.custom_status = Some(kc_state::CustomStatus {
                        text: Some("Shipping kubecord".to_owned()),
                        emoji_name: Some("🚀".to_owned()),
                        emoji_id: None,
                    });
                });
                store.apply(
                    "PRESENCE_UPDATE",
                    &json!({
                        "user": {"id": ADA.to_string()}, "guild_id": GUILD.to_string(),
                        "status": "online",
                        "activities": [{"type": 4, "name": "Custom Status", "state": "in the lab",
                            "emoji": {"id": "236622542490566658", "name": "tanooki", "animated": false}}],
                    }),
                );
                self.open_channel(general);
                self.render_user_bar();
                self.render_members();
                let app = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    app.edit_profile_dialog();
                });
            }
            "accounts" | "accounts-logout" | "accounts-done" => {
                self.open_channel(general);
                let app = self.clone();
                let mode = mode.to_owned();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    app.render_account_controls();
                    if mode == "accounts-done" {
                        // Actually log the active account out and report the
                        // resulting state, to check the teardown path.
                        app.log_out_account(account);
                        let (sessions, accounts, page) = {
                            let model = app.model.borrow();
                            (
                                model.sessions.len(),
                                model.accounts.accounts().len(),
                                app.stack.visible_child_name(),
                            )
                        };
                        eprintln!(
                            "demo: after logout sessions={sessions} accounts={accounts} page={page:?}"
                        );
                        return;
                    }
                    if mode == "accounts-logout" {
                        app.confirm_log_out(account, "Demo User");
                        return;
                    }
                    if let Some(popover) = app.account_button.popover() {
                        popover.set_autohide(false);
                        popover.popup();
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                                let _ = crate::app::save_window_png(
                                    &popover,
                                    std::path::Path::new(&format!("{path}.popover.png")),
                                )
                                .map_err(|error| eprintln!("demo: account popover: {error}"));
                            });
                        }
                    }
                });
            }
            "chat-sending" => {
                self.open_channel(general);
                self.demo_chat(&store);
                // One message still sending, one that failed, as a user would
                // see just after pressing Enter and after a send failed.
                if let Some(me) = store.read(|state| state.me.clone()) {
                    let general_id = Snowflake::new(GENERAL);
                    let mut sending = kc_state::Message::pending(
                        Snowflake::from_unix_millis(unix_millis_now(), 1),
                        general_id,
                        me.clone(),
                        "sending this one…".to_owned(),
                        "demo-sending".to_owned(),
                    );
                    sending.guild_id = Some(Snowflake::new(GUILD));
                    store.add_pending(general_id, sending);
                    let mut failed = kc_state::Message::pending(
                        Snowflake::from_unix_millis(unix_millis_now(), 2),
                        general_id,
                        me,
                        "this one did not go through".to_owned(),
                        "demo-failed".to_owned(),
                    );
                    failed.guild_id = Some(Snowflake::new(GUILD));
                    store.add_pending(general_id, failed);
                    store.set_send_state(general_id, "demo-failed", kc_state::SendState::Failed);
                }
            }
            _ => {
                self.open_channel(general);
                self.demo_chat(&store);
            }
        }
    }

    /// The account features (see the `account-*` modes): gateway events
    /// go through the account's watch as the gateway task sends them.
    fn demo_account(self: &Rc<Self>, store: &kc_state::Store, account: session::AccountId, mode: &str) {
        use crate::account_watch::{Known, Saved, Snapshot, Watch, save};
        FAKE_REST.set(true);
        let watch = Rc::new(std::cell::RefCell::new(Watch::default()));
        // `apply`: whether the store takes it too (READY is already in).
        let feed = {
            let (app, store, watch) = (self.clone(), store.clone(), watch.clone());
            move |name: &str, data: Value, apply: bool| {
                let changes = watch.borrow_mut().observe(account, name, &data, &store, unix_millis_now());
                if apply {
                    store.apply(name, &data);
                }
                for change in changes {
                    eprintln!("demo: account change {change:?}");
                    app.handle_event(session::UiEvent::AccountChange { account, change });
                }
            }
        };
        let sessions = |kinds: &[(&str, &str)]| {
            let mut list = vec![json!({"session_id": "all", "status": "online", "client_info": {"client": "unknown", "os": "unknown"}})];
            for (index, (os, client)) in kinds.iter().enumerate() {
                list.push(json!({"session_id": format!("s{index}"), "status": "online",
                                 "client_info": {"client": client, "os": os, "version": 0}}));
            }
            Value::Array(list)
        };
        let mut login = ready();
        login["auth_session_id_hash"] = json!("demo-hash");
        login["sessions"] = sessions(&[("linux", "web")]);
        if mode == "account-closed" {
            // Last time, the account also had these.
            let mut before = store.read(Snapshot::of);
            let known = |name: &str| Known { name: name.to_owned(), icon: None };
            before.friends.insert("77".into(), known("Zed"));
            before.friends.insert("78".into(), known("Yuri"));
            before.groups.insert("978".into(), known("Old Gang"));
            before.guilds.insert("979".into(), known("Gone Server"));
            save(Snowflake::new(ME), &Saved { snapshot: Some(before), ..Saved::default() });
        }
        feed("READY", login, false);
        let app = self.clone();
        let mode = mode.to_owned();
        glib::timeout_add_local_once(Duration::from_millis(800), move || match mode.as_str() {
            "account-removals" => {
                // Removed from here: no notice for it.
                crate::account_watch::expect_removal(account, Snowflake::new(20));
                feed("RELATIONSHIP_REMOVE", json!({"id": "20", "type": 1}), true);
                feed("RELATIONSHIP_REMOVE", json!({"id": ADA.to_string(), "type": 1}), true);
                feed(
                    "CHANNEL_RECIPIENT_REMOVE",
                    json!({"channel_id": GROUP.to_string(), "user": {"id": ME.to_string(), "username": "demo"}}),
                    true,
                );
                feed("CHANNEL_DELETE", json!({"id": GROUP.to_string(), "type": 3}), true);
                feed("GUILD_DELETE", json!({"id": "500", "unavailable": true}), false);
                feed("GUILD_DELETE", json!({"id": GUILD.to_string()}), true);
                app.show_removals();
            }
            "account-closed" => app.show_removals(),
            "account-join" => {
                app.update_prefs(|prefs| {
                    prefs.new_server_settings = true;
                    prefs.new_server_popup = true;
                });
                let joined = format!("{}+00:00", millis_to_iso(unix_millis_now() - 2_000));
                feed(
                    "GUILD_CREATE",
                    json!({"id": "520", "name": "Rust Programming", "owner_id": OWNER.to_string(),
                           "joined_at": joined, "channels": [], "roles": []}),
                    true,
                );
            }
            "account-server-notifications" => app.show_server_notifications(Snowflake::new(GUILD)),
            "account-devices" => app.show_devices(),
            _ => feed(
                "SESSIONS_REPLACE",
                sessions(&[("linux", "web"), ("windows", "desktop")]),
                true,
            ),
        });
    }

    fn demo_notify(self: &Rc<Self>, store: &kc_state::Store, account: session::AccountId) {
        // topic-05 is muted; topic-06 is set to Nothing.
        store.apply(
            "USER_GUILD_SETTINGS_UPDATE",
            &json!({"guild_id": GUILD.to_string(), "message_notifications": 0,
            "channel_overrides": [
                {"channel_id": "607", "muted": true, "message_notifications": 3},
                {"channel_id": "608", "muted": false, "message_notifications": 2}
            ]}),
        );
        let me = json!([{"id": ME.to_string(), "username": "demo"}]);
        let arrivals = [
            (
                "plain in topic-01",
                603,
                2,
                "Anyone up for a game tonight?",
                json!({}),
            ),
            (
                "in the open channel",
                GENERAL,
                3,
                "Seen here already",
                json!({}),
            ),
            ("muted channel", 607, 4, "Muted chatter", json!({})),
            (
                "muted channel, mentioned",
                607,
                4,
                "<@1> this one is for you",
                json!({"mentions": me}),
            ),
            (
                "channel set to Nothing",
                608,
                2,
                "<@1> even this",
                json!({"mentions": me}),
            ),
            (
                "role mention",
                609,
                3,
                "<@&101> please look",
                json!({"mention_roles": ["101"]}),
            ),
            ("silent", 603, 2, "@silent hello", json!({"flags": 4096})),
            ("own message", 603, ME, "my own words", json!({})),
            ("DM", DM, 2, "Hi! Are you around?", json!({})),
        ];
        let ids: Vec<u64> = (0..arrivals.len() as u64)
            .map(|index| id_at(0, 700 + index))
            .collect();
        let dm_message = ids[arrivals.len() - 1];
        for (index, (what, channel, author, content, extra)) in arrivals.into_iter().enumerate() {
            let id = ids[index];
            let app = self.clone();
            let store = store.clone();
            glib::timeout_add_local_once(
                Duration::from_millis(1500 + index as u64 * 150),
                move || {
                    eprintln!("demo: arriving: {what}");
                    let mut value = message(id, author, content);
                    value["channel_id"] = json!(channel.to_string());
                    if channel == DM {
                        value["guild_id"] = serde_json::Value::Null;
                    }
                    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
                        for (key, item) in extra {
                            base.insert(key.clone(), item.clone());
                        }
                    }
                    store.apply("MESSAGE_CREATE", &value);
                    let _ = &app;
                },
            );
        }
        // Click the DM's notification through the real action.
        let app = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(3500), move || {
            let target = crate::notifications::action_target(
                account,
                Snowflake::new(DM),
                Snowflake::new(dm_message),
            );
            if let Some(application) = app.window.application() {
                application.activate_action(
                    crate::notifications::OPEN_ACTION,
                    Some(&target.to_variant()),
                );
            }
            let app = app.clone();
            glib::timeout_add_local_once(Duration::from_millis(500), move || {
                let open = app
                    .with_session(|session| session.selected_channel)
                    .flatten();
                eprintln!(
                    "demo: after the click the open channel is {open:?}; window title {:?}",
                    app.window.title()
                );
            });
        });
    }

    fn demo_sounds(self: &Rc<Self>, store: &kc_state::Store, account: session::AccountId) {
        type Step = Box<dyn Fn(&Rc<AppState>, &kc_state::Store)>;
        let steps: Vec<(&str, Step)> = vec![
            (
                "you join the Lounge",
                Box::new(move |app, store| {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": ME.to_string(), "channel_id": LOUNGE.to_string(),
                                "guild_id": GUILD.to_string(), "session_id": "x"}),
                    );
                    app.handle_event(session::UiEvent::VoiceJoined {
                        account,
                        channel_id: Snowflake::new(LOUNGE),
                    });
                    // Reported again once the connection is ready: no
                    // second sound.
                    app.handle_event(session::UiEvent::VoiceJoined {
                        account,
                        channel_id: Snowflake::new(LOUNGE),
                    });
                }),
            ),
            (
                "Linus joins",
                Box::new(|_, store| {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": "4", "channel_id": LOUNGE.to_string(),
                                "guild_id": GUILD.to_string(), "session_id": "y"}),
                    );
                }),
            ),
            (
                "Linus leaves",
                Box::new(|_, store| {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": "4", "channel_id": null,
                                "guild_id": GUILD.to_string(), "session_id": "y"}),
                    );
                }),
            ),
            (
                "you mute",
                Box::new(|app, _| app.voice_mute.set_active(true)),
            ),
            (
                "you unmute",
                Box::new(|app, _| app.voice_mute.set_active(false)),
            ),
            (
                "your stream: nobody, then Ada watching, then not",
                Box::new(|_, store| {
                    let key = format!("guild:{GUILD}:{LOUNGE}:{ME}");
                    for (index, viewers) in
                        [json!([]), json!(["2"]), json!([])].into_iter().enumerate()
                    {
                        let store = store.clone();
                        let key = key.clone();
                        glib::timeout_add_local_once(
                            Duration::from_millis(index as u64 * 80),
                            move || {
                                store.apply(
                                    "STREAM_UPDATE",
                                    &json!({"stream_key": key, "channel_id": LOUNGE.to_string(),
                                            "viewer_ids": viewers, "paused": false}),
                                );
                            },
                        );
                    }
                }),
            ),
            (
                "the call is lost",
                Box::new(move |app, _| {
                    app.handle_event(session::UiEvent::VoiceLeft {
                        account,
                        lost: true,
                    });
                }),
            ),
        ];
        for (index, (what, step)) in steps.into_iter().enumerate() {
            let app = self.clone();
            let store = store.clone();
            glib::timeout_add_local_once(
                Duration::from_millis(1200 + index as u64 * 300),
                move || {
                    eprintln!("demo: step: {what}");
                    step(&app, &store);
                },
            );
        }
        let app = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(3800), move || {
            app.show_settings_page("sounds");
        });
    }

    fn demo_channels(self: &Rc<Self>, mode: &str) {
        let guild = Snowflake::new(GUILD);
        match mode {
            "channel-create" => self.create_channel_dialog(guild, Some(Snowflake::new(600)), false),
            "channel-edit" => self.edit_channel_dialog(Snowflake::new(LOUNGE)),
            "channel-text" => self.edit_channel_dialog(Snowflake::new(GENERAL)),
            "channel-perms" => self.channel_permissions_dialog(Snowflake::new(GENERAL)),
            _ => {
                let Some(channel) = self
                    .with_session(|session| {
                        session
                            .store
                            .read(|state| state.channels.get(&Snowflake::new(GENERAL)).cloned())
                    })
                    .flatten()
                else {
                    return;
                };
                let popover = gtk::Popover::new();
                self.anchor_popover(&popover, &self.window, 120.0, 100.0);
                let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
                items.add_css_class("kc-menu");
                items.set_width_request(200);
                items.append(&crate::menu::menu_item("Mark As Read", false));
                self.add_channel_items(&items, &popover, &channel);
                popover.set_child(Some(&items));
                popover.popup();
                if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let path = format!("{path}.menu.png");
                        if let Err(error) =
                            crate::app::save_window_png(&popover, std::path::Path::new(&path))
                        {
                            eprintln!("demo: could not save the menu: {error}");
                        }
                    });
                }
            }
        }
    }

    fn demo_group(self: &Rc<Self>, mode: &str) {
        let group = Snowflake::new(GROUP);
        match mode {
            "group-create" | "group-picked" | "group-search" | "group-full" => {
                self.group_dm_dialog(None);
                let ticks = match mode {
                    "group-picked" => 3,
                    "group-full" => 9,
                    _ => 0,
                };
                let Some(dialog) = descendants::<adw::Dialog>(&self.window.clone().upcast()).pop()
                else {
                    return;
                };
                let dialog = dialog.upcast::<gtk::Widget>();
                let checks = descendants::<gtk::CheckButton>(&dialog);
                eprintln!("demo: group picker rows={}", checks.len());
                for check in checks.iter().take(ticks) {
                    check.set_active(true);
                }
                if mode == "group-search" {
                    for entry in descendants::<gtk::SearchEntry>(&dialog) {
                        entry.set_text("ed");
                    }
                }
                if mode == "group-full" {
                    // A tenth tick is refused.
                    if let Some(check) = checks.get(9) {
                        check.set_active(true);
                        eprintln!("demo: tenth tick kept={}", check.is_active());
                    }
                }
            }
            "group-add" => self.group_dm_dialog(Some(group)),
            "group-rename" => self.rename_group_dialog(group),
            "group-leave" => self.confirm_leave_group(group),
            "group-call" => self.toggle_dm_call(),
            "group-call-checks" => self.demo_call_question(group),
            "group-ring" | "group-ring-stop" => {
                let Some((_, _, store)) = self.active() else { return };
                let rings = if mode == "group-ring" { json!({}) } else { json!({ADA.to_string(): {}}) };
                store.apply("CALL_CREATE", &demo_call(group, ME, rings));
                self.show_members.set(true);
                self.render_members();
                self.refresh_voice_view();
                let anchor: gtk::Widget = self.window.clone().upcast();
                let text = if mode == "group-ring" { "Ring" } else { "Stop Ringing" };
                for (user, expected) in [(GRACE, false), (ME, false), (ADA, true)] {
                    let Some(menu) = self.show_user_menu(Snowflake::new(user), &anchor, 420.0, 120.0) else {
                        continue;
                    };
                    let offered = descendants::<gtk::Label>(menu.upcast_ref()).iter().any(|label| label.text() == text);
                    let fault = if offered == expected { "" } else { "FAULT " };
                    eprintln!("demo: {fault}{text} offered for {user}: {offered}");
                    if user == ADA {
                        save_menu(menu);
                    } else {
                        menu.popdown();
                    }
                }
            }
            "group-members" => {
                self.show_members.set(true);
                self.render_members();
            }
            "group-menu" => {
                let popover = self.show_group_menu(group, &self.window, 120.0, 200.0);
                if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        let path = format!("{path}.menu.png");
                        if let Err(error) =
                            crate::app::save_window_png(&popover, std::path::Path::new(&path))
                        {
                            eprintln!("demo: could not save the menu: {error}");
                        }
                    });
                }
            }
            _ => {}
        }
    }

    /// See `group-call-checks`.
    fn demo_call_question(self: &Rc<Self>, group: Snowflake) {
        use adw::prelude::AdwApplicationWindowExt;
        let Some((account, _, store)) = self.active() else { return };
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            let say = |what: &str, right: bool| {
                eprintln!("demo: {}{what}", if right { "" } else { "FAULT " });
            };
            let shown = || adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window).is_some_and(|dialog| dialog.is::<adw::AlertDialog>());
            app.composer.grab_focus();
            app.toggle_dm_call();
            wait(1000).await;
            let focus = gtk::prelude::GtkWindowExt::focus(&app.window);
            let text = focus.as_ref().map(|widget| descendants::<gtk::Label>(widget));
            let text = text.and_then(|labels| labels.first().map(|label| label.text().to_string()));
            say(&format!("the question opens, keyboard on {text:?}"), shown() && text.as_deref() == Some("Cancel"));
            // What Enter and Space do there.
            if let Some(focus) = focus {
                focus.activate();
            }
            wait(1000).await;
            say("Enter cancels it", !shown() && app.call_question.borrow().is_none());

            app.toggle_dm_call();
            wait(600).await;
            store.apply("CALL_CREATE", &demo_call(group, GRACE, json!({})));
            app.handle_store_event(account, kc_state::StoreEvent::VoiceStateUpdated { guild_id: None, user_id: Snowflake::new(GRACE) });
            wait(1000).await;
            say("someone else's call takes it away", !shown());
            let voice = |user: u64, channel: u64, muted: bool| {
                let state = json!({"user_id": user.to_string(), "channel_id": channel.to_string(), "session_id": "s", "self_mute": muted});
                store.apply("VOICE_STATE_UPDATE", &state);
                app.handle_store_event(account, kc_state::StoreEvent::VoiceStateUpdated { guild_id: None, user_id: Snowflake::new(user) });
            };
            let drawn = || app.voice_view.first_child();
            let before = drawn();
            voice(ADA, DM, false);
            say("someone in another call leaves this one alone", before.is_some() && drawn() == before);
            voice(GRACE, group.get(), true);
            say("someone muting in this one redraws it", drawn() != before);
            store.apply("CALL_DELETE", &json!({"channel_id": group.to_string()}));
            app.refresh_voice_view();

            app.toggle_dm_call();
            wait(600).await;
            if let Some(dm) = store.read(|state| state.channels.get(&Snowflake::new(DM)).cloned()) {
                app.open_channel(dm.clone());
                wait(1000).await;
                say("another channel takes it away", !shown());
                app.join_call(&dm);
                wait(600).await;
                say("a one-to-one call does not ask", !shown());
            }
        });
    }

    fn demo_moderation(self: &Rc<Self>, mode: &str) {
        let guild = Snowflake::new(GUILD);
        let ada = Snowflake::new(ADA);
        let anchor = self.window.clone().upcast::<gtk::Widget>();
        let menu = match mode {
            "mod-menu" | "mod-move" => self.show_user_menu(ada, &anchor, 420.0, 120.0),
            "mod-menu-higher" => self.show_user_menu(Snowflake::new(GRACE), &anchor, 420.0, 120.0),
            "mod-kick" => {
                self.kick_dialog(guild, ada, "Ada");
                None
            }
            "mod-ban" => {
                self.ban_dialog(guild, ada, "Ada");
                None
            }
            "mod-timeout" => {
                self.timeout_dialog(guild, ada, "Ada");
                None
            }
            "mod-roles" => {
                self.roles_dialog(guild, Snowflake::new(4));
                None
            }
            "mod-error" => {
                if let Some((_, http, _)) = self.active() {
                    self.moderate("Could not kick", "kicked".into(), async move {
                        http.kick_member(guild, ada, Some("demo")).await
                    });
                }
                None
            }
            _ => None,
        };
        if mode == "mod-move"
            && let Some(popover) = &menu
        {
            self.show_move_targets(popover, guild, ada);
        }
        if let (Some(popover), Ok(path)) = (menu, std::env::var("KUBECORD_SCREENSHOT")) {
            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                let path = format!("{path}.menu.png");
                if let Err(error) =
                    crate::app::save_window_png(&popover, std::path::Path::new(&path))
                {
                    eprintln!("demo: could not save the menu: {error}");
                }
            });
        }
    }

    /// Prints where a scrolled window stands.
    /// Opens each menu of the call bar, and the share dialog, twice, and
    /// prints how long each takes to its first painted frame and whether it
    /// is still open after the pointer has left the call.
    fn demo_call_menus(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(1500)).await;
            let painted = |app: &Rc<Self>| {
                let (tx, rx) = async_channel::bounded::<()>(1);
                if let Some(clock) = app.window.frame_clock() {
                    let id = Rc::new(std::cell::RefCell::new(None));
                    let slot = id.clone();
                    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
                        let _ = tx.try_send(());
                        if let Some(id) = slot.borrow_mut().take() {
                            clock.disconnect(id);
                        }
                    }));
                    clock.request_phase(gtk::gdk::FrameClockPhase::PAINT);
                }
                rx
            };
            for round in ["first", "again"] {
                for (name, button) in app.call_bar.menus() {
                    app.call_bar.show_now();
                    glib::timeout_future(Duration::from_millis(400)).await;
                    let start = std::time::Instant::now();
                    if let Some(menu) = button.downcast_ref::<gtk::MenuButton>() {
                        menu.popup();
                    } else if let Some(button) = button.downcast_ref::<gtk::Button>() {
                        button.emit_clicked();
                    }
                    let built = start.elapsed();
                    let _ = painted(&app).recv().await;
                    let shown = start.elapsed();
                    app.call_bar.pointer_left();
                    glib::timeout_future(Duration::from_millis(500)).await;
                    let mut open = None;
                    let mut child = button.first_child();
                    while let Some(this) = child {
                        child = this.next_sibling();
                        open = open.or(this.downcast::<gtk::Popover>().ok());
                    }
                    let open = open.filter(|popover| popover.is_mapped());
                    eprintln!("demo: menu {name} ({round}): built {built:.1?}, painted {shown:.1?}, stays open: {}", open.is_some());
                    if let Some(open) = open {
                        open.popdown();
                    }
                    glib::timeout_future(Duration::from_millis(250)).await;
                }
                let Some(account) = app.model.borrow().active else { return };
                let start = std::time::Instant::now();
                app.show_share_popup(account);
                let built = start.elapsed();
                let _ = painted(&app).recv().await;
                eprintln!("demo: share dialog ({round}): built {built:.1?}, painted {:.1?}", start.elapsed());
                glib::timeout_future(Duration::from_millis(400)).await;
                {
                    use adw::prelude::{AdwApplicationWindowExt as _, AdwDialogExt as _};
                    if let Some(dialog) = adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window) {
                        dialog.force_close();
                    }
                }
                glib::timeout_future(Duration::from_millis(400)).await;
            }
            eprintln!("demo: menus done");
        });
    }

    fn demo_report(what: &str, scroll: &gtk::ScrolledWindow) {
        let adjustment = scroll.vadjustment();
        eprintln!(
            "demo: {what}: value={:.0} upper={:.0} page={:.0} bottom_gap={:.0}",
            adjustment.value(),
            adjustment.upper(),
            adjustment.page_size(),
            adjustment.upper() - adjustment.page_size() - adjustment.value()
        );
    }

    /// Where the last message row ends, relative to the list's window.
    fn demo_last_row(&self) {
        let Some(row) = self.messages_list.last_child() else {
            return;
        };
        if let Some(bounds) = row.compute_bounds(&self.messages_scroll) {
            eprintln!(
                "demo: last row top={:.0} bottom={:.0} window_height={}",
                bounds.y(),
                bounds.y() + bounds.height(),
                self.messages_scroll.height()
            );
        }
    }

    fn demo_chat(self: &Rc<Self>, store: &kc_state::Store) {
        let send = |delay_ms: u64, content: &'static str, sequence: u64| {
            let app = self.clone();
            let store = store.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
                Self::demo_report("before sending", &app.messages_scroll);
                let id = id_at(0, 900 + sequence);
                store.apply("MESSAGE_CREATE", &message(id, ME, content));
                let app2 = app.clone();
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    Self::demo_report("after sending", &app2.messages_scroll);
                    app2.demo_last_row();
                });
                if sequence == 1 {
                    // The message grows, as when an embed or image arrives.
                    let app = app.clone();
                    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                        let mut grown = message(
                            id,
                            ME,
                            "This message grew after it was shown:\n\nline two\n\nline three\n\nline four\n\nline five",
                        );
                        grown["edited_timestamp"] = json!(iso_of(id));
                        store.apply("MESSAGE_UPDATE", &grown);
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            Self::demo_report("after it grew", &app.messages_scroll);
                            app.demo_last_row();
                        });
                    });
                }
            });
        };
        send(1500, "Hello! This is the message I just sent.", 0);
        send(3000, "And a second one.", 1);
    }

    /// `big-login`: a busy account's READY a second after the window shows,
    /// applied on another thread as the gateway task does, then the Ready
    /// the session sends the interface.
    pub(crate) fn demo_big_login(self: &Rc<Self>, account: session::AccountId, store: kc_state::Store) {
        crate::logging::set_diagnostics(true);
        let scale = std::env::var("KUBECORD_DEMO_SCALE")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1);
        let ui = self.ui_tx.clone();
        glib::timeout_add_local_once(Duration::from_millis(1000), move || {
            std::thread::spawn(move || {
                let ready = big_ready(scale);
                let started = std::time::Instant::now();
                store.apply("READY", &ready);
                eprintln!("demo: READY applied off the main thread in {:?}", started.elapsed());
                let user = store.read(|state| state.me.clone());
                let _ = ui.send_blocking(session::UiEvent::Ready { account, user });
                // Discord's second half, a moment later.
                std::thread::sleep(Duration::from_millis(150));
                let started = std::time::Instant::now();
                store.apply("READY_SUPPLEMENTAL", &big_supplemental(&ready));
                eprintln!("demo: READY_SUPPLEMENTAL applied in {:?}", started.elapsed());
            });
        });
    }

    fn demo_sidebar(self: &Rc<Self>, store: &kc_state::Store) {
        let Some(general) =
            store.read(|state| state.channels.get(&Snowflake::new(GENERAL)).cloned())
        else {
            return;
        };
        self.open_channel(general);
        let Some(scroll) = self
            .channel_box
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
        else {
            return;
        };
        let app = self.clone();
        let store = store.clone();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            let adjustment = scroll.vadjustment();
            adjustment.set_value(adjustment.upper() - adjustment.page_size());
            Self::demo_report("sidebar scrolled down", &scroll);
            let app = app.clone();
            let scroll = scroll.clone();
            glib::timeout_add_local_once(Duration::from_millis(500), move || {
                // Click a voice channel near the bottom, as a pointer would:
                // the button takes focus, then the click handler runs.
                let name = format!("channel-{EMPTY_VOICE}");
                let mut child = app.channel_box.first_child();
                while let Some(widget) = child {
                    if widget.widget_name() == name.as_str() {
                        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                            if button.gets_focus_on_click() {
                                button.grab_focus();
                            }
                            button.emit_clicked();
                        }
                        break;
                    }
                    child = widget.next_sibling();
                }
                let report = scroll.clone();
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    Self::demo_report("after the click", &report);
                });
                // Someone joins a channel: the list is redrawn again.
                let report = scroll.clone();
                glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                    store.apply(
                        "VOICE_STATE_UPDATE",
                        &json!({"user_id": "4", "channel_id": EMPTY_VOICE.to_string(),
                                "guild_id": GUILD.to_string(), "session_id": "y"}),
                    );
                    glib::timeout_add_local_once(Duration::from_millis(500), move || {
                        Self::demo_report("after a voice state update", &report);
                    });
                });
            });
        });
    }

    /// The Servers and DMs features (`places-…` modes; see the list at the
    /// top). Popovers are saved to `<screenshot>.menu.png`.
    fn demo_places(self: &Rc<Self>, mode: &str, store: &kc_state::Store) {
        let channel = |id: u64| store.read(|state| state.channels.get(&Snowflake::new(id)).cloned());
        type Step = Box<dyn FnOnce(&Rc<AppState>)>;
        let later = |delay: u64, step: Step| {
            let app = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || step(&app));
        };
        match mode {
            "places-hidden" | "places-hidden-panel" | "places-hidden-menu" => {
                // Staff-only channels: @everyone denied, the Admin role and
                // Grace allowed. You (a Moderator) can't see them.
                let deny_everyone = |extra: Value| {
                    let mut list = vec![
                        json!({"id": GUILD.to_string(), "type": 0, "allow": "0", "deny": VIEW_CHANNEL.to_string()}),
                        json!({"id": "100", "type": 0, "allow": VIEW_CHANNEL.to_string(), "deny": "0"}),
                    ];
                    list.push(extra);
                    list
                };
                store.apply(
                    "CHANNEL_CREATE",
                    &json!({"id": "640", "type": 0, "guild_id": GUILD.to_string(), "name": "staff", "position": 2,
                            "parent_id": "600", "topic": "Moderation talk. Read the pins before posting.",
                            "rate_limit_per_user": 30,
                            "permission_overwrites": deny_everyone(
                                json!({"id": GRACE.to_string(), "type": 1, "allow": VIEW_CHANNEL.to_string(), "deny": "0"}))}),
                );
                store.apply(
                    "CHANNEL_CREATE",
                    &json!({"id": "641", "type": 2, "guild_id": GUILD.to_string(), "name": "Staff Room", "position": 1,
                            "parent_id": "650",
                            "permission_overwrites": deny_everyone(
                                json!({"id": "104", "type": 0, "allow": "0", "deny": CONNECT.to_string()}))}),
                );
                self.update_prefs(|prefs| prefs.show_hidden_channels = true);
                self.features_changed();
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                if mode == "places-hidden-panel" {
                    later(1200, Box::new(|app| app.show_hidden_channel(Snowflake::new(640))));
                }
                // Its right-click menu (saved to `<screenshot>.menu.png`),
                // then View Permissions from it.
                if mode == "places-hidden-menu" {
                    later(2000, Box::new(|app| {
                        let row = descendants::<gtk::Button>(&app.channel_box.clone().upcast())
                            .into_iter()
                            .find(|button| button.widget_name() == "channel-640");
                        let Some(row) = row else {
                            eprintln!("demo: no hidden row");
                            return;
                        };
                        let popover = app.show_hidden_channel_menu(row.upcast_ref(), 40.0, 12.0, Snowflake::new(GUILD), Snowflake::new(640));
                        // Without a real click the compositor may refuse
                        // the popover's grab: no auto-hide.
                        popover.set_autohide(false);
                        popover.popup();
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                                if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.menu.png"))) {
                                    eprintln!("demo: could not save the menu: {error}");
                                }
                                popover.popdown();
                            });
                        }
                    }));
                    later(4000, Box::new(|app| {
                        let me = Snowflake::new(ME);
                        app.show_permissions(Snowflake::new(GUILD), me, Some(Snowflake::new(640)));
                    }));
                }
            }
            "places-pins" | "places-pin-menu" => {
                // More DMs, then the group and Barbara's pinned.
                for (index, friend) in [20u64, 21, 22, 23].iter().enumerate() {
                    let id = 960 + index as u64;
                    store.apply(
                        "CHANNEL_CREATE",
                        &json!({"id": id.to_string(), "type": 1,
                                "last_message_id": id_at(600_000 * (index as u64 + 1), 1).to_string(),
                                "recipients": [{"id": friend.to_string(), "username": FRIEND_NAMES[index].to_lowercase(),
                                                "global_name": FRIEND_NAMES[index]}]}),
                    );
                }
                self.toggle_dm_pin(Snowflake::new(GROUP));
                self.toggle_dm_pin(Snowflake::new(961));
                self.open_home();
                if mode == "places-pin-menu" {
                    later(
                        1200,
                        Box::new(|app| {
                            let anchor = app.window.clone().upcast::<gtk::Widget>();
                            if let Some(popover) =
                                app.show_dm_user_menu(Snowflake::new(ADA), &anchor, 320.0, 200.0, Snowflake::new(DM))
                            {
                                save_menu(popover);
                            }
                        }),
                    );
                }
            }
            "places-read-all" | "places-read-all-done" => {
                // Five more servers, each with an unread message.
                for (index, name) in ["Rust", "Gaming Night", "Speedrun", "NixOS", "Music"].iter().enumerate() {
                    let id = 520 + index as u64;
                    store.apply(
                        "GUILD_CREATE",
                        &json!({"id": id.to_string(), "name": name, "joined_at": "2024-01-01T00:00:00+00:00",
                                "roles": [{"id": id.to_string(), "name": "@everyone", "permissions": VIEW_CHANNEL.to_string(), "position": 0}],
                                "channels": [{"id": (id * 10).to_string(), "type": 0, "name": "general", "position": 0,
                                              "last_message_id": id_at(120_000, index as u64).to_string()}]}),
                    );
                }
                self.open_home();
                let unread = store.read(|state| state.unread_guilds().len());
                eprintln!("demo: unread servers={unread}");
                later(
                    1200,
                    Box::new(move |app| {
                        let button = descendants::<gtk::Button>(&app.guild_box.clone().upcast())
                            .into_iter()
                            .find(|button| button.has_css_class("kc-rail-read-all"));
                        let Some(button) = button else {
                            eprintln!("demo: no Read All button");
                            return;
                        };
                        button.emit_clicked();
                        // The confirmation's "Mark as Read".
                        let dialog = descendants::<adw::AlertDialog>(&app.window.clone().upcast()).pop();
                        eprintln!("demo: confirmation shown={}", dialog.is_some());
                        if let Some(dialog) = dialog
                            && std::env::var("KUBECORD_DEMO").as_deref() == Ok("places-read-all-done")
                        {
                            dialog.emit_by_name::<()>("response", &[&"read"]);
                            adw::prelude::AdwDialogExt::close(&dialog);
                        }
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            let left = app
                                .with_session(|session| session.store.read(|state| state.unread_guilds().len()))
                                .unwrap_or(0);
                            eprintln!("demo: unread servers after={left}");
                        });
                    }),
                );
            }
            "places-perms" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                later(
                    1200,
                    Box::new(|app| {
                        app.show_permissions(Snowflake::new(GUILD), Snowflake::new(ADA), Some(Snowflake::new(GENERAL)));
                        // `KUBECORD_DEMO_SCROLL=<px>`: scrolled down that far
                        // (Attach Files, denied by #general's overwrite).
                        let Some(by) = std::env::var("KUBECORD_DEMO_SCROLL").ok().and_then(|by| by.parse::<f64>().ok())
                        else {
                            return;
                        };
                        let window = app.window.clone().upcast::<gtk::Widget>();
                        glib::timeout_add_local_once(Duration::from_millis(800), move || {
                            for dialog in descendants::<adw::Dialog>(&window) {
                                for scroll in descendants::<gtk::ScrolledWindow>(&dialog.upcast()) {
                                    scroll.vadjustment().set_value(by);
                                }
                            }
                        });
                    }),
                );
            }
            "places-perms-admin" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                later(1200, Box::new(|app| app.show_permissions(Snowflake::new(GUILD), Snowflake::new(GRACE), None)));
            }
            "places-perms-menu" => {
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                later(
                    1200,
                    Box::new(move |app| {
                        let anchor = app.window.clone().upcast::<gtk::Widget>();
                        if let Some(popover) = app.show_user_menu(Snowflake::new(ADA), &anchor, 420.0, 60.0) {
                            save_menu(popover);
                        }
                    }),
                );
            }
            "places-groups" => {
                // Ada's profile on its Mutual Group DMs tab.
                store.apply(
                    "CHANNEL_CREATE",
                    &json!({"id": "970", "type": 3, "name": "Engine Club", "owner_id": "3",
                            "recipients": [{"id": "2", "username": "ada", "global_name": "Ada"},
                                           {"id": "3", "username": "grace", "global_name": "Grace"},
                                           {"id": "20", "username": "alan", "global_name": "Alan"}]}),
                );
                if let Some(general) = channel(GENERAL) {
                    self.open_channel(general);
                }
                later(
                    1200,
                    Box::new(|app| {
                        let anchor = app.window.clone().upcast::<gtk::Widget>();
                        app.show_profile(Snowflake::new(ADA), &anchor);
                        let window = app.window.clone().upcast::<gtk::Widget>();
                        glib::timeout_add_local_once(Duration::from_millis(500), move || {
                            for stack in descendants::<adw::ViewStack>(&window) {
                                if stack.child_by_name("groups").is_some() {
                                    stack.set_visible_child_name("groups");
                                }
                            }
                        });
                    }),
                );
            }
            _ => {}
        }
    }
}

/// Saves a popover to `<screenshot>.menu.png` a moment after it opens.
fn save_menu(popover: gtk::Popover) {
    if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            let path = format!("{path}.menu.png");
            if let Err(error) = crate::app::save_window_png(&popover, std::path::Path::new(&path)) {
                eprintln!("demo: could not save the menu: {error}");
            }
        });
    }
}

impl AppState {
    /// Development aid: watches every window for a video that has ended,
    /// clicks on it (as a person would to watch it again),
    /// and prints where it is a moment later -- moving on from 0 when the
    /// replay works.
    fn demo_replay_watch(self: &Rc<Self>) {
        let pressed = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(300), move || {
            for window in gtk::Window::list_toplevels() {
                let Some(window) = window.downcast_ref::<gtk::Window>() else {
                    continue;
                };
                for video in descendants::<crate::video_controls::Player>(&window.clone().upcast()) {
                    let Some(stream) = video.media_stream() else {
                        continue;
                    };
                    if !stream.is_ended() || video.has_css_class("kc-demo-replayed") {
                        continue;
                    }
                    video.add_css_class("kc-demo-replayed");
                    eprintln!("demo: video ended at {:.2}s; clicking the video", stream.timestamp() as f64 / 1e6);
                    video.content_clicked();
                    pressed.set(pressed.get() + 1);
                    for wait in [300u64, 1000] {
                        let stream = stream.clone();
                        glib::timeout_add_local_once(Duration::from_millis(wait), move || {
                            eprintln!(
                                "demo: {wait} ms after replay: at {:.2}s playing={} ended={}",
                                stream.timestamp() as f64 / 1e6,
                                stream.is_playing(),
                                stream.is_ended()
                            );
                        });
                    }
                }
            }
            if pressed.get() >= 3 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }
}

/// Every widget of type `T` under `root`, depth first.
/// How many page processes of WebKit there are under this one (Linux).
fn web_processes() -> usize {
    let Ok(all) = std::fs::read_dir("/proc") else { return 0 };
    let parents: std::collections::HashMap<u32, (u32, bool)> = all
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("stat")).ok())
        .filter_map(|stat| {
            let (id, rest) = stat.split_once(' ')?;
            let parent = rest.rsplit(')').next()?.split_whitespace().nth(1)?;
            Some((id.parse().ok()?, (parent.parse().ok()?, rest.starts_with("(WebKitWebProces"))))
        })
        .collect();
    let mine = |mut id: u32| {
        while let Some((parent, _)) = parents.get(&id) {
            if *parent == std::process::id() {
                return true;
            }
            id = *parent;
        }
        false
    };
    parents.iter().filter(|(id, (_, web))| *web && mine(**id)).count()
}

fn descendants<T: IsA<gtk::Widget>>(root: &gtk::Widget) -> Vec<T> {
    let mut found = Vec::new();
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(hit) = widget.downcast_ref::<T>() {
            found.push(hit.clone());
        }
        found.extend(descendants::<T>(&widget));
        child = widget.next_sibling();
    }
    found
}
