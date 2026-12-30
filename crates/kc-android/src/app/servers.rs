//! Servers: their notification settings, reading and leaving them, invites,
//! and the inbox. Each request to Discord is the one the desktop makes.

use kc_app::inbox::{self, Filters, Notified};
use kc_app::{account_watch, invites, safety};
use kc_http::client::{InviteFrom, channel_level_payload, channel_override, guild_mute_payload, mute_for_payload};
use kc_state::settings::level;
use kc_state::settings_proto::InboxTab;
use kc_state::{GuildSettings, permissions};

use super::*;
use crate::people;

/// How long after a switch the inbox's tab is saved, as on the desktop.
const SAVE_TAB_AFTER: Duration = Duration::from_secs(5);
/// Discord gives this many mentions at a time.
const MENTIONS_PAGE: usize = 25;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// What a server's menu offers, with its notification settings.
    ServerMenu { server: Snowflake },
    SetServer { server: Snowflake, setting: Setting, on: bool },
    ReadServers { servers: Vec<Snowflake> },
    LeaveServer { server: Snowflake },

    ChannelMenu { channel: Snowflake },
    /// A server, or with `channel` one of its channels or categories, or a
    /// DM, for `seconds` (-1: until it is turned back on); none unmutes.
    MuteFor { server: Option<Snowflake>, channel: Option<Snowflake>, seconds: Option<i64> },
    /// What of a server notifies: 0 all, 1 mentions, 2 nothing.
    ServerLevel { server: Snowflake, level: u8 },
    ChannelLevel { channel: Snowflake, level: u8 },

    InviteChoices { server: Snowflake, channel: Option<Snowflake> },
    /// Answered with an `invite` event.
    CreateInvite { channel: Snowflake, age: usize, uses: usize },
    /// Looks up what was pasted: an `invited` event says where it leads.
    LookUpInvite { text: String },
    /// Joins the server looked up last.
    JoinServer {
        #[serde(default)]
        anyway: bool,
    },
    CreateServer {
        name: String,
        #[serde(default)]
        community: bool,
    },

    /// The inbox opens or its tab changes.
    InboxTab { mentions: Option<bool> },
    Unreads,
    /// Loads a channel's unread messages for its card.
    ShowUnread { channel: Snowflake },
    Mentions,
    MoreMentions,
    FilterMentions { server: Option<Snowflake>, notified: Sieve, roles: bool, everyone: bool },
    RemoveMention { message: Snowflake },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Setting {
    SuppressEveryone,
    SuppressRoles,
    MuteEvents,
    MobilePush,
    HideMuted,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Sieve {
    Any,
    On,
    Off,
}

#[derive(Default)]
pub(super) struct Servers {
    /// The invite looked up last, and its code.
    invite: Option<(String, kc_http::client::Invite)>,
    filters: Filters,
    mentions: Vec<Message>,
    /// Nothing older.
    all: bool,
    asked: bool,
    loading: bool,
    error: Option<String>,
    /// Counts loads, so an answer for other filters is dropped.
    load: u64,
    /// The tab saved last; what the settings say until then.
    tab: Option<InboxTab>,
    switches: u64,
    /// When the next mute ends, and what waits for it.
    mute_ends: Option<(u64, tokio::task::AbortHandle)>,
}

/// When a mute ends (Unix ms); none if it is for good.
fn ends(mute: Option<kc_state::settings::Mute>) -> Option<u64> {
    kc_state::time::iso_to_unix_millis(mute?.end_time.as_deref()?)
}

impl Shared {
    pub(super) fn server_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::ServerMenu { server } => return self.server_menu(server),
            Request::SetServer { server, setting, on } => {
                let payload = match setting {
                    Setting::SuppressEveryone => json!({"suppress_everyone": on}),
                    Setting::SuppressRoles => json!({"suppress_roles": on}),
                    Setting::MuteEvents => json!({"mute_scheduled_events": on}),
                    Setting::MobilePush => json!({"mobile_push": on}),
                    Setting::HideMuted => json!({"hide_muted_channels": on}),
                };
                self.change_notifications(Some(server), payload);
            }
            Request::ReadServers { servers } => self.read_servers(&servers),
            Request::LeaveServer { server } => {
                if let Some(account) = self.lock().account {
                    account_watch::expect_removal(account, server);
                }
                self.act("Could not leave", move |http| async move { http.leave_guild(server).await });
            }

            Request::ChannelMenu { channel } => return self.channel_menu(channel),
            Request::MuteFor { server, channel, seconds } => {
                let entry = match seconds {
                    Some(seconds) => mute_for_payload(seconds, kc_state::time::unix_millis_now()),
                    None => guild_mute_payload(false),
                };
                match channel {
                    Some(channel) => self.change_notifications(self.server_of(channel), channel_override(channel, entry)),
                    None if server.is_some() => self.change_notifications(server, entry),
                    None => {}
                }
            }
            Request::ServerLevel { server, level } => {
                if level < level::INHERIT {
                    self.change_notifications(Some(server), json!({"message_notifications": level}));
                }
            }
            Request::ChannelLevel { channel, level } => {
                if level <= level::INHERIT {
                    self.change_notifications(self.server_of(channel), channel_level_payload(channel, level));
                }
            }

            Request::InviteChoices { server, channel } => {
                let names = |list: &'static [(&'static str, u32)]| list.iter().map(|(name, _)| *name).collect::<Vec<_>>();
                return self.draw(|session| {
                    let channels = session.store.read(|state| invites::channels(state, server, channel));
                    let channels: Vec<Value> = channels
                        .into_iter()
                        .map(|(id, name)| json!({"id": id.to_string(), "name": name}))
                        .collect();
                    json!({
                        "channels": channels,
                        "ages": names(invites::INVITE_AGES),
                        "age": invites::DEFAULT_AGE,
                        "uses": names(invites::INVITE_USES),
                    })
                });
            }
            Request::CreateInvite { channel, age, uses } => self.create_invite(channel, age, uses),
            Request::LookUpInvite { text } => self.look_up_invite(&text),
            Request::JoinServer { anyway } => return self.join_server(anyway),
            Request::CreateServer { name, community } => {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Value::Null;
                }
                let shared = self.clone();
                self.act("Could not create the server", move |http| async move {
                    let server = http.create_guild(&name, None).await?;
                    shared.say(json!({"type": "openServer", "server": server.to_string()}));
                    if community {
                        shared.community_when_ready(server);
                    }
                    Ok(())
                });
            }

            Request::InboxTab { mentions } => return self.inbox_tab(mentions),
            Request::Unreads => return self.unreads(),
            Request::ShowUnread { channel } => {
                let shared = self.clone();
                self.act_on("Could not load the messages", move |http, store| async move {
                    let messages = http.messages(channel, inbox::UNREAD_PAGE, None).await?;
                    store.load_history(channel, messages);
                    shared.mark(changed::INBOX);
                    Ok(())
                });
            }
            Request::Mentions => {
                let first = !std::mem::replace(&mut self.lock().servers.asked, true);
                if first {
                    self.load_mentions(true);
                }
                return self.mentions();
            }
            Request::MoreMentions => self.load_mentions(false),
            Request::FilterMentions { server, notified, roles, everyone } => {
                let filters = Filters {
                    guild: server,
                    notified: match notified {
                        Sieve::Any => Notified::Any,
                        Sieve::On => Notified::On,
                        Sieve::Off => Notified::Off,
                    },
                    roles,
                    everyone,
                };
                if std::mem::replace(&mut self.lock().servers.filters, filters.clone()) != filters {
                    self.load_mentions(true);
                }
            }
            Request::RemoveMention { message } => {
                self.lock().servers.mentions.retain(|mention| mention.id != message);
                self.mark(changed::INBOX);
                self.act("Could not remove the mention", move |http| async move { http.delete_mention(message).await });
            }
        }
        Value::Null
    }

    fn server_of(&self, channel: Snowflake) -> Option<Snowflake> {
        self.lock().session.as_ref()?.store.read(|state| state.channels.get(&channel)?.guild_id)
    }

    // -- settings and reading ------------------------------------------------

    fn server_menu(&self, server: Snowflake) -> Value {
        self.draw(|session| {
            session.store.read(|state| {
                let Some(guild) = state.guilds.get(&server) else { return Value::Null };
                let settings = state.guild_settings.get(&Some(server));
                let now = |read: fn(&GuildSettings) -> bool| settings.is_some_and(read);
                json!({
                    "id": server.to_string(),
                    "name": guild.name,
                    "icon": guild.icon.as_deref().map(|hash| kc_http::cdn::guild_icon(server, hash, 128)),
                    "owner": guild.owner_id.is_some() && guild.owner_id == state.my_id(),
                    "canInvite": !invites::channels(state, server, None).is_empty(),
                    "settings": !kc_app::server_settings::pages(state, server).is_empty(),
                    "channels": state.can_in_guild(server, permissions::MANAGE_CHANNELS),
                    "me": state.my_id().map(|me| me.to_string()),
                    "unread": state.unread_guilds().contains(&server),
                    "muted": state.mute_of(Some(server), None).is_some(),
                    "mutedUntil": ends(state.mute_of(Some(server), None)),
                    "level": match settings.map(|settings| settings.message_notifications) {
                        Some(chosen) if chosen < level::INHERIT => chosen,
                        _ => guild.default_message_notifications.map_or(level::ALL_MESSAGES, |level| level as u8),
                    },
                    "suppressEveryone": now(|settings| settings.suppress_everyone),
                    "suppressRoles": now(|settings| settings.suppress_roles),
                    "muteEvents": now(|settings| settings.mute_scheduled_events),
                    "hideMuted": now(|settings| settings.hide_muted_channels),
                    "mobilePush": GuildSettings::mobile_push_of(settings),
                })
            })
        })
    }

    fn channel_menu(&self, channel: Snowflake) -> Value {
        self.draw(|session| {
            session.store.read(|state| {
                let Some(known) = state.channels.get(&channel) else { return Value::Null };
                let own = state
                    .guild_settings
                    .get(&known.guild_id)
                    .and_then(|settings| settings.channel_overrides.get(&channel));
                json!({
                    "id": channel.to_string(),
                    "name": state.channel_title(known),
                    "category": known.kind.is_category(),
                    "unread": state.unread(channel),
                    "muted": state.mute_of(known.guild_id, Some(channel)).is_some(),
                    "mutedUntil": ends(state.mute_of(known.guild_id, Some(channel))),
                    "level": own.map_or(level::INHERIT, |own| own.message_notifications),
                    "canInvite": known.guild_id.is_some()
                        && !known.kind.is_category()
                        && state.can(channel, permissions::CREATE_INSTANT_INVITE),
                    "thread": crate::view::threads::thread(state, known),
                    "threads": crate::view::threads::has_threads(known.kind),
                    "manage": known.guild_id.is_some() && state.can(channel, permissions::MANAGE_CHANNELS),
                    "roles": known.guild_id.is_some() && state.can(channel, permissions::MANAGE_ROLES),
                    "me": state.my_id().map(|me| me.to_string()),
                    "server": known.guild_id.map(|guild| guild.to_string()),
                })
            })
        })
    }

    /// Has the lists drawn anew when the next mute ends by itself: nothing is
    /// sent for it, on any client.
    pub(super) fn watch_mutes(self: &Arc<Self>) {
        let now = kc_state::time::unix_millis_now();
        let mut inner = self.lock();
        let end = inner.session.as_ref().and_then(|session| session.store.read(|state| state.next_mute_end(now)));
        if inner.servers.mute_ends.as_ref().map(|(at, _)| *at) == end {
            return;
        }
        if let Some((_, waiting)) = inner.servers.mute_ends.take() {
            waiting.abort();
        }
        let Some(end) = end else { return };
        let shared = self.clone();
        // At most an hour at once: a phone that slept wakes late.
        let wait = Duration::from_millis((end - now).min(3_600_000) + 1000);
        let waiting = self.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            shared.lock().servers.mute_ends = None;
            shared.mark(changed::LISTS);
        });
        inner.servers.mute_ends = Some((end, waiting.abort_handle()));
    }

    /// Changes notification settings on Discord (`None`: DMs) and takes its
    /// answer into the store at once. The official apps show the same.
    fn change_notifications(self: &Arc<Self>, server: Option<Snowflake>, payload: Value) {
        self.act_on("Could not change notification settings", move |http, store| async move {
            let settings = http.patch_guild_settings(server, payload).await?;
            if settings.is_object() {
                store.apply("USER_GUILD_SETTINGS_UPDATE", &settings);
            }
            Ok(())
        });
    }

    /// Marks servers read, here at once and on Discord in one bulk ack.
    fn read_servers(self: &Arc<Self>, servers: &[Snowflake]) {
        let now = Snowflake::from_unix_millis(kc_state::time::unix_millis_now(), 0);
        let (account, store) = {
            let inner = self.lock();
            let (Some(account), Some(session)) = (inner.account, &inner.session) else { return };
            (account, session.store.clone())
        };
        let acks = store.read(|state| state.guild_read_acks(servers, now));
        if acks.is_empty() {
            return;
        }
        for (channel, message) in &acks {
            store.mark_read(*channel, *message);
            self.tell_read(account, *channel);
        }
        self.mark(changed::LISTS | changed::INBOX);
        self.act("Could not mark as read", move |http| async move { http.ack_bulk(&acks).await });
    }

    // -- invites -------------------------------------------------------------

    fn create_invite(self: &Arc<Self>, channel: Snowflake, age: usize, uses: usize) {
        let age = invites::INVITE_AGES.get(age).map_or(86_400, |(_, seconds)| *seconds);
        let uses = invites::INVITE_USES.get(uses).map_or(0, |(_, count)| *count);
        let last = invites::last(channel);
        let shared = self.clone();
        self.act("Could not create an invite", move |http| async move {
            let code = http.create_invite_with(channel, last.as_deref(), age, uses).await?;
            if code.is_empty() {
                shared.notice("Discord returned no invite");
            } else {
                invites::note(channel, &code);
                shared.say(json!({"type": "invite", "link": invites::link(&code)}));
            }
            Ok(())
        });
    }

    fn look_up_invite(self: &Arc<Self>, text: &str) {
        let code = invites::invite_code(text);
        if code.is_empty() {
            return;
        }
        self.lock().servers.invite = None;
        let shared = self.clone();
        self.runtime.spawn(async move {
            let Some(http) = shared.lock().session.as_ref().map(|session| session.http.clone()) else { return };
            match http.resolve_invite(&code).await {
                Ok(invite) => {
                    let server = invite.guild.as_ref();
                    let joined = server.is_some_and(|server| {
                        shared.lock().session.as_ref().is_some_and(|session| {
                            session.store.read(|state| state.guilds.contains_key(&server.id))
                        })
                    });
                    shared.say(json!({
                        "type": "invited",
                        "server": server.map(|server| server.id.to_string()),
                        "name": server.map(|server| server.name.clone()),
                        "icon": server.and_then(|server| {
                            server.icon.as_deref().map(|hash| kc_http::cdn::guild_icon(server.id, hash, 256))
                        }),
                        "members": invite.approximate_member_count,
                        "online": invite.approximate_presence_count,
                        "joined": joined,
                    }));
                    shared.lock().servers.invite = Some((code, invite));
                }
                Err(error) => shared.say(json!({"type": "invited", "error": error.to_string()})),
            }
        });
    }

    fn join_server(self: &Arc<Self>, anyway: bool) -> Value {
        let (http, attempt, session_id, invite) = {
            let inner = self.lock();
            let (Some(session), Some(invite)) = (&inner.session, &inner.servers.invite) else { return Value::Null };
            let session_id = session.store.read(|state| state.session_id.clone());
            (session.http.clone(), inner.sign_in.attempt, session_id, invite.clone())
        };
        if let Err(stopped) = self.guard(safety::Action::JoinServer, anyway) {
            return stopped;
        }
        let shared = self.clone();
        self.runtime.spawn(async move {
            let (code, invite) = &invite;
            let joined = shared
                .with_captcha(attempt, |captcha| {
                    let (http, session_id) = (&http, session_id.as_deref());
                    async move {
                        http.accept_invite(code, session_id, InviteFrom::Dialog(Some(invite)), captcha.as_ref()).await
                    }
                })
                .await;
            match joined {
                // It also comes over the gateway; it opens once it is in.
                Ok(Some(server)) => shared.say(json!({"type": "openServer", "server": server.to_string()})),
                Ok(None) => shared.notice("Joined the server."),
                Err(error) if error.is_captcha() => {
                    shared.notice("Not joined: Discord wants its captcha solved first");
                }
                Err(error) => shared.notice(format!("Could not join that server: {error}")),
            }
        });
        Value::Null
    }

    // -- the inbox -----------------------------------------------------------

    /// Answers whether the inbox opens on Mentions, or notes a switch: the
    /// tab is saved a few seconds later if it is still the one.
    fn inbox_tab(self: &Arc<Self>, mentions: Option<bool>) -> Value {
        let saved = |inner: &Inner| {
            inner.servers.tab.or_else(|| inner.session.as_ref()?.store.read(|state| state.inbox_tab))
        };
        let Some(mentions) = mentions else {
            return Value::Bool(saved(&self.lock()) == Some(InboxTab::Mentions));
        };
        let tab = if mentions { InboxTab::Mentions } else { InboxTab::Unreads };
        let switch = {
            let mut inner = self.lock();
            inner.servers.switches += 1;
            inner.servers.switches
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SAVE_TAB_AFTER).await;
            let http = {
                let mut inner = shared.lock();
                if inner.servers.switches != switch || saved(&inner) == Some(tab) {
                    return;
                }
                inner.servers.tab = Some(tab);
                inner.session.as_ref().map(|session| session.http.clone())
            };
            if let Some(http) = http
                && let Err(error) = http.set_inbox_tab(tab).await
            {
                tracing::debug!(%error, "could not save the inbox tab");
            }
        });
        Value::Null
    }

    fn unreads(&self) -> Value {
        self.draw(|session| {
            session.store.read(|state| {
                inbox::unread_channels(state, &HashSet::new())
                    .into_iter()
                    .map(|channel| {
                        let guild = state.channels.get(&channel).and_then(|channel| channel.guild_id);
                        let unread = inbox::unread_messages(state, channel);
                        let skipped = unread.len().saturating_sub(inbox::MAX_UNREAD_MESSAGES);
                        json!({
                            "channel": channel.to_string(),
                            "place": inbox::place(state, channel, guild),
                            "mentions": state.mention_count(channel),
                            "earlier": skipped,
                            "messages": unread[skipped..]
                                .iter()
                                .map(|message| to_json(people::letter(state, guild, message)))
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect()
            })
        })
    }

    fn mentions(&self) -> Value {
        let inner = self.lock();
        let servers = &inner.servers;
        let Some(session) = &inner.session else { return Value::Null };
        session.store.read(|state| {
            let list: Vec<Value> = servers
                .mentions
                .iter()
                .filter(|mention| inbox::shown(state, &servers.filters, mention))
                .map(|mention| {
                    let guild = mention
                        .guild_id
                        .or_else(|| state.channels.get(&mention.channel_id).and_then(|channel| channel.guild_id));
                    json!({
                        "channel": mention.channel_id.to_string(),
                        "place": inbox::place(state, mention.channel_id, guild),
                        "message": to_json(people::letter(state, guild, mention)),
                    })
                })
                .collect();
            json!({
                "mentions": list,
                "loading": servers.loading,
                "more": !servers.all && servers.asked,
                "error": servers.error,
                "server": servers.filters.guild.map(|guild| guild.to_string()),
                "notified": match servers.filters.notified {
                    Notified::Any => "any",
                    Notified::On => "on",
                    Notified::Off => "off",
                },
                "roles": servers.filters.roles,
                "everyone": servers.filters.everyone,
            })
        })
    }

    /// Afresh, or the page after those shown; a few pages at most while the
    /// filters Discord cannot apply hide most of what comes.
    fn load_mentions(self: &Arc<Self>, afresh: bool) {
        let (http, filters, load) = {
            let mut inner = self.lock();
            let Some(http) = inner.session.as_ref().map(|session| session.http.clone()) else { return };
            let servers = &mut inner.servers;
            if servers.loading && !afresh {
                return;
            }
            if afresh {
                servers.mentions.clear();
                servers.all = false;
            }
            servers.load += 1;
            servers.loading = true;
            servers.error = None;
            (http, servers.filters.clone(), servers.load)
        };
        self.mark(changed::INBOX);
        let shared = self.clone();
        self.runtime.spawn(async move {
            for page in 1..=inbox::MAX_PAGES {
                let before = shared.lock().servers.mentions.last().map(|mention| mention.id);
                let answer = http.mentions(before, filters.guild, filters.roles, filters.everyone).await;
                let mut inner = shared.lock();
                if inner.servers.load != load {
                    return;
                }
                let more = match answer {
                    Ok(mentions) => {
                        inner.servers.all = mentions.len() < MENTIONS_PAGE;
                        inner.servers.mentions.extend(mentions);
                        let shown = inner.session.as_ref().map_or(0, |session| {
                            session.store.read(|state| {
                                let mentions = inner.servers.mentions.iter();
                                mentions.filter(|mention| inbox::shown(state, &filters, mention)).count()
                            })
                        });
                        shown < inbox::ENOUGH && !inner.servers.all && page < inbox::MAX_PAGES
                    }
                    Err(error) => {
                        inner.servers.error = Some(format!("Could not load mentions: {error}"));
                        false
                    }
                };
                inner.servers.loading = more;
                drop(inner);
                shared.mark(changed::INBOX);
                if !more {
                    return;
                }
            }
        });
    }
}
