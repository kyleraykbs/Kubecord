//! Running a server: what is done on the screens of [`crate::admin`]. Each
//! request to Discord is the one the desktop makes.

use kc_app::channel_settings::{self, SLOWMODES, Tri, set_tri, slots, text_channel_name};
use kc_app::moderation::{BAN_HISTORY, TIMEOUTS, timeout_until};
use kc_app::server_order::{self, RailItem};
use kc_app::server_settings::{
    AFK_TIMEOUTS, CommunitySetup, EMOJI_BYTES, MODERATION, SOUND_BYTES, STICKER_BYTES, emoji_name, mfa_methods, swap_positions,
};
use kc_app::account_watch;
use kc_http::client::SettingsRead;
use kc_http::{ChannelEdit, CommunityChange, HttpClient, MemberEdit, RoleEdit};
use kc_state::time::unix_millis_now;
use kc_state::{ChannelType, GuildFolder, State, Store};

use super::*;
use crate::admin::{self, Held, Place};

/// How long after a change the server list is saved, so several make one
/// request, as on the desktop.
const SAVE_LIST_AFTER: Duration = Duration::from_millis(1500);
const ICON_BYTES: usize = 10 * 1024 * 1024;
/// How often, and how long apart, a server just made is looked for before
/// Community is turned on.
const NEW_SERVER_TRIES: u32 = 40;
const NEW_SERVER_WAIT: Duration = Duration::from_millis(250);

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// A screen opens: what it needs from Discord is asked for.
    AdminOpen { place: Place },
    Admin {
        place: Place,
        #[serde(default)]
        query: String,
    },
    /// The row `id` was changed to `value`, or tapped; `submit` for a form,
    /// with every row's value.
    AdminDo {
        place: Place,
        id: String,
        #[serde(default)]
        value: Value,
    },
    /// Searches for members once typing pauses.
    AdminSearch { place: Place, query: String },
    /// Discord's two-factor question is answered; none when it is closed.
    Mfa { method: Option<String>, code: Option<String> },
    /// Drops a channel or category on another (`fraction` of its height).
    MoveChannel { server: Snowflake, dragged: String, target: String, fraction: f64 },
    /// Drops a server or folder of the list on another.
    MoveServer { dragged: Rail, target: Rail, fraction: f64, open: bool },
    /// Whether channels the account may not view are listed too.
    ShowHidden { on: bool },
}

/// A server or a folder in the list.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Rail {
    Server(Snowflake),
    Folder(#[serde(deserialize_with = "number")] i64),
}

fn number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<i64, D::Error> {
    String::deserialize(from)?.parse().map_err(serde::de::Error::custom)
}

impl From<Rail> for RailItem {
    fn from(item: Rail) -> Self {
        match item {
            Rail::Server(id) => Self::Guild(id),
            Rail::Folder(id) => Self::Folder(id),
        }
    }
}

/// A file picked, copied where only this app can read it; it goes once read.
#[derive(Deserialize)]
struct Picked {
    path: String,
    name: String,
    /// A still picture made ready for an emoji.
    ready: Option<String>,
}

impl Picked {
    fn read(&self, most: usize, too_large: &str) -> Result<Vec<u8>, String> {
        let bytes = std::fs::read(&self.path).map_err(|_| "the file could not be read".to_owned())?;
        if bytes.len() > most { Err(too_large.to_owned()) } else { Ok(bytes) }
    }
}

impl Drop for Picked {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(ready) = &self.ready {
            let _ = std::fs::remove_file(ready);
        }
    }
}

#[derive(Default)]
pub(super) struct Admin {
    held: Held,
    drawn: u64,
    /// The server whose settings are open, and the reads made for them.
    reads: HashSet<(Snowflake, &'static str)>,
    mfa: Option<oneshot::Sender<Option<(String, String)>>>,
    /// Counts changes to the server list; the last is saved.
    list: u64,
    pub(super) show_hidden: bool,
}

impl Admin {
    /// Another account comes in front: only the preference stays.
    pub(super) fn leave(&mut self) {
        *self = Self { show_hidden: self.show_hidden, drawn: self.drawn, list: self.list, ..Self::default() };
    }
}

type Outcome<T = ()> = Result<T, String>;

fn said(error: kc_http::Error) -> String {
    error.describe()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_owned()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap_or(0) as usize
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// The id after `kind:`.
fn id_after<T: std::str::FromStr>(id: &str, kind: &str) -> Option<T> {
    id.strip_prefix(kind)?.strip_prefix(':')?.parse().ok()
}

impl Shared {
    pub(super) fn admin_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::AdminOpen { place } => self.admin_open(place),
            Request::Admin { place, query } => return self.admin_page(place, &query),
            Request::AdminDo { place, id, value } => return self.admin_do(place, &id, value),
            Request::AdminSearch { place, query } => {
                let (server, limit) = match place {
                    Place::Members { server } => (server, 100),
                    Place::Heirs { server } if query.chars().count() >= 2 => (server, 10),
                    _ => return Value::Null,
                };
                let gateway = self.lock().account.and_then(session::gateway);
                if let Some(gateway) = gateway.filter(|_| !query.trim().is_empty()) {
                    gateway.search_members(server, query.trim(), limit);
                }
            }
            Request::Mfa { method, code } => {
                if let Some(asked) = self.lock().admin.mfa.take() {
                    let _ = asked.send(method.zip(code.map(|code| code.trim().replace(' ', ""))));
                }
            }
            Request::MoveChannel { server, dragged, target, fraction } => self.move_channel(server, &dragged, &target, fraction),
            Request::MoveServer { dragged, target, fraction, open } => {
                return self.move_server(dragged.into(), target.into(), fraction, open);
            }
            Request::ShowHidden { on } => {
                self.lock().admin.show_hidden = on;
                self.mark(changed::CHANNELS);
            }
        }
        Value::Null
    }

    /// What changed in the store that these screens show.
    pub(super) fn admin_event(self: &Arc<Self>, event: &StoreEvent) {
        match event {
            StoreEvent::BansUpdated(server) if self.lock().admin.held.bans.is_some() => self.load_bans(*server),
            StoreEvent::GuildUpdated(_)
            | StoreEvent::GuildMembersUpdated(_)
            | StoreEvent::GuildRemoved(_)
            | StoreEvent::ChannelAdded(_)
            | StoreEvent::ChannelUpdated(_)
            | StoreEvent::ChannelRemoved(_)
            | StoreEvent::SettingsUpdated => self.mark(changed::ADMIN),
            _ => {}
        }
    }

    fn admin_page(&self, place: Place, query: &str) -> Value {
        let mut inner = self.lock();
        inner.admin.drawn += 1;
        let Some(session) = &inner.session else { return Value::Null };
        let page = session.store.read(|state| admin::page(state, &inner.admin.held, place, query.trim()));
        page.map_or(Value::Null, |page| to_json(admin::Page { drawn: inner.admin.drawn, ..page }))
    }

    // -- what a screen reads as it opens -------------------------------------

    fn admin_open(self: &Arc<Self>, place: Place) {
        match place {
            // The web client reads these as its settings open; the desktop
            // asks the same, once each time they are opened.
            Place::Server { server } => {
                {
                    let mut inner = self.lock();
                    inner.admin.reads.clear();
                    inner.admin.held = Held::default();
                }
                self.settings_reads(server, "open", &[SettingsRead::NewMemberWelcome, SettingsRead::Templates]);
            }
            Place::Roles { server } => {
                self.lock().admin.held.role = None;
                self.settings_reads(server, "roles", &[SettingsRead::Integrations, SettingsRead::RoleMemberCounts]);
            }
            Place::Emoji { server } => self.settings_reads(server, "emoji", &[SettingsRead::Emojis]),
            Place::Stickers { server } => self.settings_reads(server, "stickers", &[SettingsRead::Stickers]),
            Place::Soundboard { server } => {
                let gateway = self.lock().account.and_then(session::gateway);
                if let Some(gateway) = gateway {
                    gateway.request_soundboard_sounds(&[server]);
                }
            }
            Place::Role { .. } => self.lock().admin.held.role = None,
            Place::MemberRoles { .. } => self.lock().admin.held.roles = None,
            Place::Overwrites { .. } => self.lock().admin.held.overwrite = None,
            Place::Bans { server } => {
                self.lock().admin.held.bans = None;
                self.load_bans(server);
            }
            Place::Invites { server } => {
                self.lock().admin.held.invites = None;
                self.load_invites(server);
            }
            Place::Audit { server } => self.load_audit(server),
            _ => {}
        }
    }

    fn settings_reads(self: &Arc<Self>, server: Snowflake, page: &'static str, reads: &'static [SettingsRead]) {
        let http = {
            let mut inner = self.lock();
            if !inner.admin.reads.insert((server, page)) {
                return;
            }
            inner.session.as_ref().map(|session| session.http.clone())
        };
        let Some(http) = http else { return };
        for read in reads {
            let http = http.clone();
            self.runtime.spawn(async move {
                let _ = http.server_settings_read(server, *read).await;
            });
        }
    }

    /// Asks Discord for a list and puts it where the screens read it.
    fn load<T, F>(self: &Arc<Self>, ask: impl FnOnce(HttpClient) -> F, put: impl FnOnce(&mut Held, Outcome<T>) + Send + 'static)
    where
        T: Send + 'static,
        F: Future<Output = kc_http::Result<T>> + Send + 'static,
    {
        let (http, account) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            (session.http.clone(), inner.account)
        };
        let ask = ask(http);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let answer = ask.await.map_err(said);
            let mut inner = shared.lock();
            if inner.account == account {
                put(&mut inner.admin.held, answer);
                drop(inner);
                shared.mark(changed::ADMIN);
            }
        });
    }

    fn load_bans(self: &Arc<Self>, server: Snowflake) {
        self.load(move |http| async move { http.bans(server).await }, |held, bans| held.bans = Some(bans));
    }

    fn load_invites(self: &Arc<Self>, server: Snowflake) {
        self.load(move |http| async move { http.guild_invites(server).await }, |held, invites| held.invites = Some(invites));
    }

    fn load_audit(self: &Arc<Self>, server: Snowflake) {
        self.lock().admin.held.audit = None;
        self.load(move |http| async move { http.audit_log(server, 50).await }, |held, log| held.audit = Some(log));
    }

    // -- what is done on them ------------------------------------------------

    /// Does `work`, then says `done` or why it failed. The screen is drawn
    /// again either way, which puts a refused control back.
    fn carry_out<F>(self: &Arc<Self>, failure: impl Into<String>, done: impl Into<String>, work: impl FnOnce(HttpClient, Store) -> F)
    where
        F: Future<Output = Outcome> + Send + 'static,
    {
        self.carry_out_or(failure, done, |_| {}, work);
    }

    /// [`Self::carry_out`], with what to take back when it fails.
    fn carry_out_or<F>(
        self: &Arc<Self>,
        failure: impl Into<String>,
        done: impl Into<String>,
        undo: impl FnOnce(&mut Held) + Send + 'static,
        work: impl FnOnce(HttpClient, Store) -> F,
    ) where
        F: Future<Output = Outcome> + Send + 'static,
    {
        let (http, store, account) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            (session.http.clone(), session.store.clone(), inner.account)
        };
        let (failure, done) = (failure.into(), done.into());
        let work = work(http, store);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = work.await;
            let mut inner = shared.lock();
            if inner.account != account {
                return;
            }
            if result.is_err() {
                undo(&mut inner.admin.held);
            }
            drop(inner);
            match result {
                Ok(()) if done.is_empty() => {}
                Ok(()) => shared.notice(done),
                Err(error) => shared.notice(format!("{failure}: {error}")),
            }
            shared.mark(changed::ADMIN);
        });
    }

    /// Runs a request; if Discord wants two-factor, asks for the code and
    /// runs it again with the token that gives. The code goes to Discord
    /// only and is never kept.
    pub(super) async fn with_mfa<T, F>(&self, http: &HttpClient, what: &str, request: impl Fn(Option<String>) -> F) -> Outcome<T>
    where
        F: Future<Output = kc_http::Result<T>>,
    {
        let error = match request(None).await {
            Ok(done) => return Ok(done),
            Err(error) => error,
        };
        let Error::Mfa { ticket, methods } = &error else { return Err(said(error)) };
        let methods = mfa_methods(methods);
        if methods.is_empty() {
            return Err(said(error));
        }
        let (asked, answer) = oneshot::channel();
        self.lock().admin.mfa = Some(asked);
        let methods: Vec<Value> = methods.iter().map(|(id, name)| json!({"id": id, "name": name})).collect();
        self.say(json!({"type": "mfa", "text": format!("Discord wants your two-factor code to {what}."), "methods": methods}));
        let Ok(Some((method, code))) = answer.await else { return Err(said(error)) };
        let token = http
            .verify_mfa(ticket, &method, &code)
            .await
            .map_err(|error| format!("that code didn't work: {}", error.describe()))?;
        request(Some(token)).await.map_err(said)
    }

    fn read_state<T>(&self, read: impl FnOnce(&State) -> T) -> Option<T> {
        self.lock().session.as_ref().map(|session| session.store.read(read))
    }

    /// Answers `false` when what was filled in will not do (and says why).
    fn admin_do(self: &Arc<Self>, place: Place, id: &str, value: Value) -> Value {
        match self.admin_act(place, id, value) {
            Ok(()) => Value::Bool(true),
            Err(problem) => {
                if !problem.is_empty() {
                    self.notice(problem);
                }
                self.mark(changed::ADMIN);
                Value::Bool(false)
            }
        }
    }

    fn admin_act(self: &Arc<Self>, place: Place, id: &str, value: Value) -> Outcome {
        match place {
            Place::Overview { server } => self.edit_server(server, id, value)?,
            Place::Roles { server } => self.roles_act(server, id),
            Place::Role { server, role } => self.edit_role(server, role, id, &value)?,
            Place::MemberRoles { server, user } => {
                let role: Snowflake = id.parse().map_err(|_| String::new())?;
                self.give_role(server, user, role, value == true);
            }
            Place::Invites { server } => {
                if let Some(code) = id.strip_prefix("revoke:").map(str::to_owned) {
                    let shared = self.clone();
                    self.carry_out("Could not revoke the invite", "Invite revoked", move |http, _| async move {
                        http.delete_invite(&code, None).await.map_err(said)?;
                        shared.load_invites(server);
                        Ok(())
                    });
                }
            }
            Place::Emoji { server } => self.emoji_act(server, id, value)?,
            Place::Stickers { server } => {
                if let Some(sticker) = id_after(id, "delete") {
                    self.carry_out("Could not delete the sticker", "", move |http, _| async move {
                        http.delete_sticker(server, sticker).await.map_err(said)
                    });
                }
            }
            Place::Sticker { server, sticker } => self.save_sticker(server, sticker, value)?,
            Place::Soundboard { server } => {
                if let Some(sound) = id_after(id, "delete") {
                    self.carry_out("Could not delete the sound", "", move |http, _| async move {
                        http.delete_soundboard_sound(server, sound).await.map_err(said)
                    });
                }
            }
            Place::Sound { server, sound } => self.save_sound(server, sound, value)?,
            Place::Bans { server } => {
                if let Some(user) = id_after::<Snowflake>(id, "unban") {
                    let shared = self.clone();
                    self.carry_out("Could not revoke the ban", "The ban was revoked", move |http, _| async move {
                        http.unban_member(server, user, None).await.map_err(said)?;
                        if let Some(Ok(bans)) = &mut shared.lock().admin.held.bans {
                            bans.retain(|ban| ban.user.id != user);
                        }
                        Ok(())
                    });
                }
            }
            Place::Audit { server } => {
                self.load_audit(server);
                self.mark(changed::ADMIN);
            }
            Place::Community { server } => self.community_act(server, id, &value),
            Place::Heir { server, user } => self.give_server(server, user, id, &value)?,
            Place::DeleteServer { server } => self.delete_server(server, &value)?,

            Place::Member { server, user } => self.member_act(server, user, id, &value),
            Place::MoveTo { server, user } => {
                let channel: Snowflake = id.parse().map_err(|_| String::new())?;
                self.voice_edit(server, user, MemberEdit::Move(Some(channel)));
            }
            Place::Timeout { server, user } => {
                let (length, seconds) = TIMEOUTS.get(index(&value["length"])).copied().unwrap_or(TIMEOUTS[0]);
                let until = timeout_until(unix_millis_now(), seconds);
                let reason = some(text(&value["reason"]));
                let done = format!("{} is timed out for {}", self.member_name(server, user), length.to_lowercase());
                self.carry_out("Could not time out", done, move |http, _| async move {
                    http.edit_member(server, user, &MemberEdit::Timeout(Some(until)), reason.as_deref()).await.map_err(said)
                });
            }
            Place::Kick { server, user } => {
                let reason = some(text(&value["reason"]));
                let done = format!("{} was kicked", self.member_name(server, user));
                self.carry_out("Could not kick", done, move |http, _| async move {
                    http.kick_member(server, user, reason.as_deref()).await.map_err(said)
                });
            }
            Place::Ban { server, user } => {
                let seconds = BAN_HISTORY.get(index(&value["history"])).map_or(0, |(_, seconds)| *seconds);
                let reason = some(text(&value["reason"]));
                let done = format!("{} was banned", self.member_name(server, user));
                self.carry_out("Could not ban", done, move |http, _| async move {
                    http.ban_member(server, user, seconds, reason.as_deref()).await.map_err(said)
                });
            }

            Place::NewChannel { server, .. } => self.create_channel(server, &value)?,
            Place::NewCategory { server } => {
                let name = text(&value["name"]);
                self.carry_out("Could not create the channel", "Channel created", move |http, _| async move {
                    http.create_channel(server, &name, ChannelType::GuildCategory.as_u8(), None).await.map(|_| ()).map_err(said)
                });
            }
            Place::Channel { channel } => self.edit_channel(channel, id, &value)?,
            Place::Overwrites { channel } => {
                if let Some(target) = id_after::<Snowflake>(id, "remove") {
                    let shared = self.clone();
                    self.carry_out("Could not remove it", "Overwrite removed", move |http, _| async move {
                        http.delete_overwrite(channel, target).await.map_err(said)?;
                        let held = &mut shared.lock().admin.held;
                        held.overwrite.take_if(|(_, own)| own.id == target);
                        Ok(())
                    });
                }
            }
            Place::Overwrite { channel, target } => {
                let bit = id_after(id, "bit").ok_or("")?;
                self.set_overwrite(channel, target, bit, value.as_i64().unwrap_or(0));
            }
            Place::Folder { folder } => self.folder_act(folder, id, &value),
            _ => {}
        }
        Ok(())
    }

    fn member_name(&self, server: Snowflake, user: Snowflake) -> String {
        self.read_state(|state| state.users.get(&user).map(|known| state.display_name(Some(server), known)))
            .flatten()
            .unwrap_or_else(|| user.to_string())
    }

    fn edit_server(self: &Arc<Self>, server: Snowflake, id: &str, value: Value) -> Outcome {
        let channel_at = |kind: ChannelType| {
            let from = self.read_state(|state| admin::of_kind(state, server, kind)).unwrap_or_default();
            index(&value).checked_sub(1).and_then(|at| from.get(at)).map_or(Value::Null, |(id, _)| json!(id.to_string()))
        };
        let (body, done) = match id {
            "name" | "description" => {
                let typed = text(&value);
                let naming = id == "name";
                if naming && typed.chars().count() < 2 {
                    return Err("A server name needs at least 2 characters".to_owned());
                }
                let done = if naming { "Server name saved" } else { "Description saved" };
                self.carry_out("Could not save", done, move |http, _| async move {
                    // As the web client: the profile is read and sent back
                    // whole with the change.
                    let profile = http.guild_profile(server).await.map_err(said)?;
                    let now = |key: &str| profile[key].as_str().unwrap_or_default().to_owned();
                    let (name, description) = if naming { (typed, now("description")) } else { (now("name"), typed) };
                    http.edit_guild_profile(server, &profile, &name, &description).await.map(|_| ()).map_err(said)
                });
                return Ok(());
            }
            "icon" => {
                let file: Picked = serde_json::from_value(value).map_err(|_| String::new())?;
                self.carry_out("Could not set the icon", "Server icon saved", move |http, _| async move {
                    let bytes = file.read(ICON_BYTES, "the image is larger than 10 MB")?;
                    let icon = kc_http::image_data_uri(&bytes);
                    http.edit_guild(server, json!({"icon": icon})).await.map(|_| ()).map_err(said)
                });
                return Ok(());
            }
            "noIcon" => (json!({"icon": null}), "Icon removed"),
            "afkChannel" => (json!({"afk_channel_id": channel_at(ChannelType::GuildVoice)}), "Inactive channel saved"),
            "afkTimeout" => {
                let seconds = AFK_TIMEOUTS.get(index(&value)).map_or(300, |(_, seconds)| *seconds);
                (json!({"afk_timeout": seconds}), "Inactive timeout saved")
            }
            "system" => (json!({"system_channel_id": channel_at(ChannelType::GuildText)}), "System messages channel saved"),
            "notifications" => (json!({"default_message_notifications": index(&value)}), "Default notifications saved"),
            _ => return Ok(()),
        };
        self.carry_out("Could not save", done, move |http, _| async move {
            http.edit_guild(server, body).await.map(|_| ()).map_err(said)
        });
        Ok(())
    }

    // -- roles ---------------------------------------------------------------

    fn roles_act(self: &Arc<Self>, server: Snowflake, id: &str) {
        if id == "create" {
            let shared = self.clone();
            return self.carry_out("Could not create a role", "", move |http, store| async move {
                let edit = RoleEdit { name: Some("new role".to_owned()), ..RoleEdit::default() };
                let role = http.create_role(server, &edit).await.map_err(said)?;
                let made = role.id;
                // Discord's own word of it may come later.
                store.write(|state| {
                    if let Some(guild) = state.guilds.get_mut(&server)
                        && !guild.roles.iter().any(|known| known.id == made)
                    {
                        guild.roles.push(role);
                    }
                });
                shared.say(json!({"type": "adminGo", "place": Place::Role { server, role: made }}));
                Ok(())
            });
        }
        let (role, up) = match (id_after::<Snowflake>(id, "up"), id_after::<Snowflake>(id, "down")) {
            (Some(role), _) => (role, true),
            (_, Some(role)) => (role, false),
            _ => return,
        };
        let positions = self.read_state(|state| {
            let mut ranked = state.roles_by_rank(server);
            ranked.retain(|role| role.id != server);
            let at = ranked.iter().position(|known| known.id == role)?;
            swap_positions(&ranked, at, up)
        });
        if let Some(positions) = positions.flatten() {
            self.carry_out("Could not move the role", "", move |http, _| async move {
                http.reorder_roles(server, &positions).await.map(|_| ()).map_err(said)
            });
        }
    }

    fn edit_role(self: &Arc<Self>, server: Snowflake, id: Snowflake, what: &str, value: &Value) -> Outcome {
        if what == "delete" {
            let shared = self.clone();
            self.carry_out("Could not delete the role", "Role deleted", move |http, _| async move {
                http.delete_role(server, id).await.map_err(said)?;
                shared.say(json!({"type": "adminGone", "place": Place::Role { server, role: id }}));
                Ok(())
            });
            return Ok(());
        }
        let known = self.read_state(|state| state.role(server, id).cloned()).flatten().ok_or("That role no longer exists")?;
        // The web client sends the whole role with every change.
        let before = self.lock().admin.held.role.clone().filter(|role| role.id == id).unwrap_or(known);
        let on = value == true;
        let mut edit = RoleEdit::default();
        match what {
            "name" => {
                let name = text(value);
                if name.is_empty() {
                    return Err(String::new());
                }
                edit.name = Some(name);
            }
            "color" => edit.color = Some(value.as_u64().unwrap_or(0) as u32 & 0xff_ffff),
            "hoist" => edit.hoist = Some(on),
            "mentionable" => edit.mentionable = Some(on),
            _ => {
                let bit: u64 = id_after(what, "bit").ok_or("")?;
                edit.permissions = Some(if on { before.permissions | bit } else { before.permissions & !bit });
            }
        }
        let after = edit.apply(&before);
        self.lock().admin.held.role = Some(after.clone());
        let undo = move |held: &mut Held| {
            if held.role.as_ref().is_some_and(|role| role.id == id) {
                held.role = Some(before);
            }
        };
        self.carry_out_or("Could not save", "", undo, move |http, store| async move {
            let saved = http.edit_role(server, &after).await.map_err(said)?;
            store.write(|state| {
                if let Some(known) =
                    state.guilds.get_mut(&server).and_then(|guild| guild.roles.iter_mut().find(|known| known.id == saved.id))
                {
                    *known = saved;
                }
            });
            Ok(())
        });
        Ok(())
    }

    /// Gives or takes a role by sending the member's whole list, as the web
    /// client does.
    fn give_role(self: &Arc<Self>, server: Snowflake, user: Snowflake, role: Snowflake, give: bool) {
        let known = self.read_state(|state| state.member(server, user).map(|member| member.roles.clone())).flatten();
        let change = move |roles: &mut Vec<Snowflake>, give: bool| {
            roles.retain(|held| *held != role);
            if give {
                roles.push(role);
            }
        };
        let roles = {
            let held = &mut self.lock().admin.held;
            let now = held.roles.take().filter(|(of, who, _)| (*of, *who) == (server, user)).map(|(_, _, roles)| roles);
            let mut roles = now.or(known).unwrap_or_default();
            change(&mut roles, give);
            held.roles = Some((server, user, roles.clone()));
            roles
        };
        let undo = move |held: &mut Held| {
            if let Some((of, who, roles)) = &mut held.roles
                && (*of, *who) == (server, user)
            {
                change(roles, !give);
            }
        };
        let failure = if give { "Could not give the role" } else { "Could not remove the role" };
        self.carry_out_or(failure, "", undo, move |http, _| async move {
            http.edit_member(server, user, &MemberEdit::Roles(roles), None).await.map_err(said)
        });
    }

    // -- members -------------------------------------------------------------

    fn member_act(self: &Arc<Self>, server: Snowflake, user: Snowflake, id: &str, value: &Value) {
        let on = value == true;
        match id {
            "mute" => self.voice_edit(server, user, MemberEdit::Mute(on)),
            "deafen" => self.voice_edit(server, user, MemberEdit::Deafen(on)),
            "disconnect" => self.voice_edit(server, user, MemberEdit::Move(None)),
            "nickname" => {
                self.people_request(people::Request::Nickname { server, user, name: text(value) });
            }
            "untimeout" => {
                let done = format!("{}'s timeout was removed", self.member_name(server, user));
                self.carry_out("Could not remove the timeout", done, move |http, _| async move {
                    http.edit_member(server, user, &MemberEdit::Timeout(None), None).await.map_err(said)
                });
            }
            _ => {}
        }
    }

    fn voice_edit(self: &Arc<Self>, server: Snowflake, user: Snowflake, edit: MemberEdit) {
        let name = self.member_name(server, user);
        let (failure, done) = match &edit {
            MemberEdit::Mute(true) => ("Could not server mute", format!("{name} is server muted")),
            MemberEdit::Mute(false) => ("Could not unmute", format!("{name} is no longer server muted")),
            MemberEdit::Deafen(true) => ("Could not server deafen", format!("{name} is server deafened")),
            MemberEdit::Deafen(false) => ("Could not undeafen", format!("{name} is no longer server deafened")),
            MemberEdit::Move(Some(_)) => ("Could not move", format!("{name} was moved")),
            _ => ("Could not disconnect", format!("{name} was disconnected")),
        };
        self.carry_out(failure, done, move |http, _| async move {
            http.edit_member(server, user, &edit, None).await.map_err(said)
        });
    }

    // -- emoji, stickers and sounds ------------------------------------------

    fn emoji_act(self: &Arc<Self>, server: Snowflake, id: &str, value: Value) -> Outcome {
        if let Some(emoji) = id_after(id, "delete") {
            self.carry_out("Could not delete the emoji", "", move |http, _| async move {
                http.delete_emoji(server, emoji).await.map_err(said)
            });
        } else if let Some(emoji) = id_after(id, "rename") {
            let name = emoji_name(&text(&value));
            self.carry_out("Could not rename the emoji", "", move |http, _| async move {
                http.rename_emoji(server, emoji, &name).await.map_err(said)
            });
        } else if id == "upload" {
            let file: Picked = serde_json::from_value(value).map_err(|_| String::new())?;
            let name = emoji_name(&file.name);
            let done = format!("Added :{name}:");
            self.carry_out("Could not add the emoji", done, move |http, _| async move {
                const TOO_LARGE: &str = "the image is larger than 256 KB";
                let original = file.read(usize::MAX, TOO_LARGE)?;
                // A still picture goes up as a 128x128 PNG, as the web
                // client's Emoji Studio sends it; an animated one as it is.
                let (bytes, sent) = match &file.ready {
                    Some(ready) => {
                        let stem = file.name.rsplit_once('.').map_or(file.name.as_str(), |(stem, _)| stem);
                        let bytes = std::fs::read(ready).map_err(|_| "the file could not be read".to_owned())?;
                        (bytes, format!("{stem}.png"))
                    }
                    None => (original.clone(), file.name.clone()),
                };
                if bytes.len() > EMOJI_BYTES {
                    return Err(TOO_LARGE.to_owned());
                }
                http.create_emoji(server, &name, &bytes, &sent, &original).await.map(|_| ()).map_err(said)
            });
        }
        Ok(())
    }

    fn save_sticker(self: &Arc<Self>, server: Snowflake, sticker: Option<Snowflake>, value: Value) -> Outcome {
        let (name, tags, description) = (text(&value["name"]), text(&value["tags"]), text(&value["description"]));
        if name.chars().count() < 2 || tags.is_empty() {
            return Err("A sticker needs a name (2 or more characters) and an emoji".to_owned());
        }
        if let Some(id) = sticker {
            self.carry_out("Could not save the sticker", "", move |http, _| async move {
                http.edit_sticker(server, id, &name, &description, &tags).await.map_err(said)
            });
            return Ok(());
        }
        let file: Picked = serde_json::from_value(value["file"].clone()).map_err(|_| "Choose the sticker's file first")?;
        let done = format!("Added the sticker {name}");
        self.carry_out("Could not add the sticker", done, move |http, _| async move {
            let bytes = file.read(STICKER_BYTES, "the file is larger than 512 KB")?;
            http.create_sticker(server, &name, &description, &tags, bytes, &file.name).await.map(|_| ()).map_err(said)
        });
        Ok(())
    }

    fn save_sound(self: &Arc<Self>, server: Snowflake, sound: Option<Snowflake>, value: Value) -> Outcome {
        let (name, emoji) = (text(&value["name"]), some(text(&value["emoji"])));
        let volume = value["volume"].as_f64().unwrap_or(100.0).clamp(1.0, 100.0) / 100.0;
        if name.chars().count() < 2 {
            return Err("A sound needs a name of 2 or more characters".to_owned());
        }
        if let Some(id) = sound {
            self.carry_out("Could not save the sound", "", move |http, _| async move {
                http.edit_soundboard_sound(server, id, &name, volume, emoji.as_deref()).await.map_err(said)
            });
            return Ok(());
        }
        let file: Picked = serde_json::from_value(value["file"].clone()).map_err(|_| "Choose the sound's file first")?;
        let done = format!("Added the sound {name}");
        self.carry_out("Could not add the sound", done, move |http, _| async move {
            let bytes = file.read(SOUND_BYTES, "the file is larger than 512 KB")?;
            http.create_soundboard_sound(server, &name, &bytes, &file.name, volume, emoji.as_deref()).await.map(|_| ()).map_err(said)
        });
        Ok(())
    }

    // -- Community and ownership ---------------------------------------------

    fn community_act(self: &Arc<Self>, server: Snowflake, id: &str, value: &Value) {
        let text_channels = self.read_state(|state| admin::of_kind(state, server, ChannelType::GuildText)).unwrap_or_default();
        let shared = self.clone();
        match id {
            "submit" => {
                let channel = |key: &str| index(&value[key]).checked_sub(1).and_then(|at| text_channels.get(at)).map(|(id, _)| *id);
                let setup = CommunitySetup {
                    rules: channel("rules"),
                    updates: channel("updates"),
                    mentions_only: value["mentionsOnly"] == true,
                    strip_everyone: value["strip"] == true,
                };
                self.carry_out("Could not turn on Community", "Community is on", move |http, store| async move {
                    shared.enable_community(&http, &store, server, setup).await
                });
            }
            "disable" => {
                self.carry_out("Could not turn off Community", "Community is off", move |http, store| async move {
                    let features =
                        store.read(|state| state.guilds.get(&server).map(|guild| guild.features.clone())).unwrap_or_default();
                    let change = CommunityChange { enable: false, features, ..CommunityChange::default() };
                    let (http, change) = (&http, &change);
                    shared
                        .with_mfa(http, "turn off Community", |mfa| async move {
                            http.set_community(server, change, mfa.as_deref()).await
                        })
                        .await
                        .map(|_| ())
                });
            }
            "rules" | "updates" => {
                let Some((channel, _)) = text_channels.into_iter().nth(index(value)) else { return };
                let field = if id == "rules" { "rules_channel_id" } else { "public_updates_channel_id" };
                self.carry_out("Could not change the channel", "Saved", move |http, _| async move {
                    http.edit_guild(server, json!({ field: channel })).await.map(|_| ()).map_err(said)
                });
            }
            _ => {}
        }
    }

    async fn enable_community(&self, http: &HttpClient, store: &Store, server: Snowflake, setup: CommunitySetup) -> Outcome {
        let (features, level, everyone) = store
            .read(|state| {
                let guild = state.guilds.get(&server)?;
                let everyone = guild.roles.iter().find(|role| role.id == server).cloned();
                Some((guild.features.clone(), guild.verification_level.unwrap_or(0), everyone))
            })
            .ok_or("the server isn't loaded yet")?;
        let change = CommunityChange {
            enable: true,
            features,
            verification_level: level,
            rules_channel: setup.rules,
            updates_channel: setup.updates,
            mentions_only: setup.mentions_only,
        };
        let change = &change;
        self.with_mfa(http, "turn on Community", |mfa| async move { http.set_community(server, change, mfa.as_deref()).await }).await?;
        if let Some(role) = everyone.filter(|role| setup.strip_everyone && role.permissions & MODERATION != 0) {
            let edit = RoleEdit { permissions: Some(role.permissions & !MODERATION), ..RoleEdit::default() };
            http.edit_role(server, &edit.apply(&role))
                .await
                .map_err(|error| format!("Community is on, but @everyone kept its permissions: {}", error.describe()))?;
        }
        Ok(())
    }

    /// For a server just made: waits until it is here, then turns Community
    /// on with Discord's recommendations.
    pub(super) fn community_when_ready(self: &Arc<Self>, server: Snowflake) {
        let shared = self.clone();
        self.carry_out("Could not turn on Community", "Community server ready", move |http, store| async move {
            for _ in 0..NEW_SERVER_TRIES {
                if store.read(|state| state.guilds.get(&server).is_some_and(|guild| !guild.roles.is_empty())) {
                    return shared.enable_community(&http, &store, server, CommunitySetup::RECOMMENDED).await;
                }
                tokio::time::sleep(NEW_SERVER_WAIT).await;
            }
            Err("the server didn't load in time".to_owned())
        });
    }

    fn give_server(self: &Arc<Self>, server: Snowflake, user: Snowflake, id: &str, value: &Value) -> Outcome {
        if id == "send" {
            self.carry_out("Could not send the code", "Code sent: check your email", move |http, _| async move {
                http.request_transfer_code(server).await.map_err(said)
            });
            return Ok(());
        }
        let needs_code = self.read_state(admin::needs_code).unwrap_or(false);
        let code = needs_code.then(|| text(&value["code"]));
        if value["agree"] != true || code.as_ref().is_some_and(String::is_empty) {
            return Err(String::new());
        }
        let shared = self.clone();
        self.carry_out("Could not transfer ownership", "Ownership transferred", move |http, _| async move {
            let (http, code) = (&http, code.as_deref());
            shared
                .with_mfa(http, "give this server away", |mfa| async move {
                    http.transfer_ownership(server, user, code, mfa.as_deref()).await
                })
                .await?;
            shared.say(json!({"type": "adminGone", "place": Place::Owner { server }}));
            Ok(())
        });
        Ok(())
    }

    fn delete_server(self: &Arc<Self>, server: Snowflake, value: &Value) -> Outcome {
        let name = self.read_state(|state| state.guilds.get(&server).map(|guild| guild.name.clone())).flatten().unwrap_or_default();
        if text(&value["name"]) != name.trim() {
            return Err("That isn't the server's name".to_owned());
        }
        if let Some(account) = self.lock().account {
            account_watch::expect_removal(account, server);
        }
        let shared = self.clone();
        self.carry_out("Could not delete the server", "Server deleted", move |http, _| async move {
            let http = &http;
            shared
                .with_mfa(http, "delete this server", |mfa| async move { http.delete_guild(server, mfa.as_deref()).await })
                .await?;
            shared.say(json!({"type": "adminGone", "place": Place::Server { server }}));
            Ok(())
        });
        Ok(())
    }

    // -- channels ------------------------------------------------------------

    fn create_channel(self: &Arc<Self>, server: Snowflake, value: &Value) -> Outcome {
        let typed = text(&value["name"]);
        let kind = [ChannelType::GuildText, ChannelType::GuildVoice, ChannelType::GuildStageVoice]
            .get(index(&value["kind"]))
            .copied()
            .unwrap_or(ChannelType::GuildText);
        let name = if kind == ChannelType::GuildText { text_channel_name(&typed) } else { typed };
        if name.is_empty() {
            return Err(String::new());
        }
        let categories = self.read_state(|state| admin::of_kind(state, server, ChannelType::GuildCategory)).unwrap_or_default();
        let category = index(&value["category"]).checked_sub(1).and_then(|at| categories.get(at)).map(|(id, _)| *id);
        self.carry_out("Could not create the channel", "Channel created", move |http, _| async move {
            http.create_channel(server, &name, kind.as_u8(), category).await.map(|_| ()).map_err(said)
        });
        Ok(())
    }

    fn edit_channel(self: &Arc<Self>, channel: Snowflake, id: &str, value: &Value) -> Outcome {
        let known = self
            .read_state(|state| {
                let known = state.channels.get(&channel)?;
                Some((known.kind, known.bitrate.unwrap_or(64_000), known.display_name()))
            })
            .flatten();
        let Some((kind, bitrate, shown)) = known else { return Err("That channel no longer exists".to_owned()) };
        if id == "delete" {
            let shared = self.clone();
            self.carry_out("Could not delete", format!("{shown} was deleted"), move |http, _| async move {
                http.delete_channel(channel).await.map(|_| ()).map_err(said)?;
                shared.say(json!({"type": "adminGone", "place": Place::Channel { channel }}));
                Ok(())
            });
            return Ok(());
        }
        let mut edit = ChannelEdit::default();
        match id {
            "name" => {
                let typed = text(value);
                let name = if admin::is_text(kind) { text_channel_name(&typed) } else { typed };
                if name.is_empty() {
                    return Err(String::new());
                }
                edit.name = Some(name);
            }
            "topic" => edit.topic = Some(text(value)),
            "slowmode" => edit.rate_limit_per_user = Some(SLOWMODES.get(index(value)).map_or(0, |(_, seconds)| *seconds)),
            "nsfw" => edit.nsfw = Some(value == true),
            "bitrate" => edit.bitrate = Some(admin::bitrates(bitrate).get(index(value)).ok_or("")?.1),
            "limit" => edit.user_limit = Some(index(value).min(99) as u32),
            _ => return Ok(()),
        }
        self.carry_out("Could not save", "Saved", move |http, _| async move {
            http.edit_channel(channel, &edit).await.map(|_| ()).map_err(said)
        });
        Ok(())
    }

    fn set_overwrite(self: &Arc<Self>, channel: Snowflake, target: Snowflake, bit: u64, wanted: i64) {
        let wanted = match wanted {
            ..0 => Tri::Deny,
            0 => Tri::Inherit,
            1.. => Tri::Allow,
        };
        let (before, own) = {
            let mut inner = self.lock();
            let inner = &mut *inner;
            let Some(session) = &inner.session else { return };
            let mut own = session.store.read(|state| admin::own_overwrite(state, &inner.admin.held, channel, target));
            let before = Tri::of(own.allow, own.deny, bit);
            (own.allow, own.deny) = set_tri(own.allow, own.deny, bit, wanted);
            inner.admin.held.overwrite = Some((channel, own.clone()));
            (before, own)
        };
        let undo = move |held: &mut Held| {
            if let Some((of, own)) = &mut held.overwrite
                && (*of, own.id) == (channel, target)
            {
                (own.allow, own.deny) = set_tri(own.allow, own.deny, bit, before);
            }
        };
        self.carry_out_or("Could not save", "", undo, move |http, _| async move {
            http.set_overwrite(channel, target, own.kind, own.allow, own.deny).await.map_err(said)
        });
    }

    /// `dragged` and `target` are `channel:id` or `category:id`.
    fn move_channel(self: &Arc<Self>, server: Snowflake, dragged: &str, target: &str, fraction: f64) {
        use channel_settings::Place;
        let parse = |item: &str| {
            let (kind, id) = item.split_once(':')?;
            Some((kind == "category", id.parse::<Snowflake>().ok()?))
        };
        let (Some((moving_category, dragged)), Some((onto_category, target))) = (parse(dragged), parse(target)) else { return };
        let place = match (moving_category, onto_category) {
            (false, true) => Place::Into(target),
            (true, false) => return self.mark(changed::ADMIN),
            _ if fraction > 0.5 => Place::After(target),
            _ => Place::Before(target),
        };
        let moves = self.read_state(|state| channel_settings::plan_move(&slots(state, server), dragged, place)).flatten();
        let Some(moves) = moves else { return self.mark(changed::ADMIN) };
        self.carry_out("Could not move the channel", "", move |http, _| async move {
            http.reorder_channels(server, &moves).await.map_err(said)
        });
    }

    // -- the server list -----------------------------------------------------

    /// Answers the folder a drop made, to open it.
    fn move_server(self: &Arc<Self>, dragged: RailItem, target: RailItem, fraction: f64, open: bool) -> Value {
        let Some(entries) = self.read_state(|state| state.guild_entries()) else { return Value::Null };
        let Some(place) = server_order::drop_for(&entries, dragged, target, fraction, open) else { return Value::Null };
        let fresh = server_order::fresh_folder_id(&entries);
        let Some(folders) = server_order::plan_rail_move(&entries, dragged, place, fresh) else { return Value::Null };
        let made = server_order::new_folder_of(&entries, &folders);
        self.save_list(folders);
        made.map_or(Value::Null, |id| json!(id.to_string()))
    }

    fn folder_act(self: &Arc<Self>, id: i64, what: &str, value: &Value) {
        let Some(entries) = self.read_state(|state| state.guild_entries()) else { return };
        let mut folders = server_order::as_saved(&entries);
        let Some(at) = folders.iter().position(|folder| folder.id == Some(id)) else { return };
        match what {
            "name" => folders[at].name = some(text(value)),
            "color" => {
                let color = value.as_u64().unwrap_or(0) as u32;
                // The first is the default, saved as no colour.
                folders[at].color = Some(color).filter(|color| *color != server_order::FOLDER_COLORS[0]);
            }
            "read" => {
                self.server_request(servers::Request::ReadServers { servers: folders[at].guild_ids.clone() });
                return;
            }
            "ungroup" => {
                let folder = folders.remove(at);
                let alone = |guild| GuildFolder { guild_ids: vec![guild], ..GuildFolder::default() };
                folders.splice(at..at, folder.guild_ids.into_iter().map(alone));
            }
            _ => return,
        }
        if folders != server_order::as_saved(&entries) {
            self.save_list(folders);
        }
    }

    /// Shows the list at once and saves it a moment after the last change.
    fn save_list(self: &Arc<Self>, folders: Vec<GuildFolder>) {
        let (http, account, change) = {
            let mut inner = self.lock();
            inner.admin.list += 1;
            let Some(session) = &inner.session else { return };
            session.store.write(|state| state.guild_folders = folders.clone());
            (session.http.clone(), inner.account, inner.admin.list)
        };
        self.mark(changed::SERVERS | changed::ADMIN);
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SAVE_LIST_AFTER).await;
            let current = {
                let inner = shared.lock();
                inner.admin.list == change && inner.account == account
            };
            if current && let Err(error) = http.set_guild_folders(&folders).await {
                shared.notice(format!("Could not save the server list: {}", error.describe()));
            }
        });
    }
}
