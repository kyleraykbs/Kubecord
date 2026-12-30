//! People: the member list, profiles, friends, DMs and groups, and the
//! account's own status and profile. Each request to Discord is the one the
//! desktop makes for the same action, with the place it says it came from.

use std::collections::HashSet;

use kc_app::account_watch::{self, AccountChange, Removal};
use kc_app::group_dm::{self, Submit};
use kc_app::own;
use kc_app::safety::{self, Verdict};
use kc_app::{dm_pins, removals};
use kc_http::client::ProfileKind;
use kc_http::{AvatarEdit, HttpClient, ServerProfileEdit};
use kc_state::{Relationship, Store};

use super::board::Lately;
use super::*;
use crate::people;

/// How long after a change what the account has is written down again.
const SNAPSHOT_DELAY: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// A channel's member list, on screen until `membersClosed`.
    Members { channel: Snowflake },
    /// Its rows `first` to `last` show: those around them are asked for.
    MembersSeen { channel: Snowflake, first: usize, last: usize },
    MembersClosed,
    /// Who an open one-to-one DM is with, and how they are; `partner` says
    /// when that changed.
    Partner { channel: Snowflake },

    /// Opens someone's profile: `profile` then draws it.
    OpenProfile {
        user: Snowflake,
        server: Option<Snowflake>,
        /// The account's own, from the user bar.
        #[serde(default)]
        own: bool,
    },
    Profile,
    /// "Load it anyway", after the safety limits asked.
    LoadProfile,
    CloseProfile,
    SetNote { user: Snowflake, text: String },
    FriendNickname { user: Snowflake, name: String },
    Nickname { server: Snowflake, user: Snowflake, name: String },

    /// Opens the DM with someone: answers `{"channel"}` when there is one;
    /// a new one comes as an `openChannel` event.
    Message {
        user: Snowflake,
        #[serde(default)]
        anyway: bool,
    },
    Friends,
    AddFriend {
        name: String,
        #[serde(default)]
        anyway: bool,
    },
    /// Sends a friend request to someone known, or accepts theirs.
    Befriend {
        user: Snowflake,
        place: Place,
        #[serde(default)]
        anyway: bool,
    },
    /// Removes a friend, declines or takes back a request, or unblocks.
    Unfriend { user: Snowflake, place: Place },
    Block { user: Snowflake, place: Place },

    /// The app of the bot whose profile is open: asks where it can go.
    AddApp,
    /// Adds it to a server, or to the account without one.
    InstallApp { server: Option<Snowflake> },

    MessageRequests,
    AnswerRequest { channel: Snowflake, accept: bool },

    PickFriends { group: Option<Snowflake>, with: Option<Snowflake> },
    /// Starts a DM or a group with those picked, or adds them to `group`.
    Gather {
        group: Option<Snowflake>,
        people: Vec<Snowflake>,
        #[serde(default)]
        anyway: bool,
    },
    RenameGroup { channel: Snowflake, name: String },
    RemoveFromGroup { channel: Snowflake, user: Snowflake },
    /// Closes a DM or leaves a group.
    CloseDm { channel: Snowflake },
    PinDm { channel: Snowflake },
    /// Moves a pinned DM beside another.
    MovePin { channel: Snowflake, target: Snowflake, after: bool },

    SetStatus { status: String },
    SetCustomStatus { text: String, emoji: Option<String> },
    /// The account's own profile (in a server), to edit.
    MyProfile { server: Option<Snowflake> },
    /// What changed in it; the rest is left out.
    SaveProfile {
        server: Option<Snowflake>,
        name: Option<String>,
        bio: Option<String>,
        pronouns: Option<String>,
        /// A picture's path, or empty to take the avatar away.
        avatar: Option<String>,
    },

    Removals,
    ClearRemovals,
}

/// Where something was done, as the web client reports it.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Place {
    Friends,
    Menu,
    DmMenu,
    Profile,
}

impl Place {
    fn name(self) -> &'static str {
        match self {
            Self::Friends => "Friends",
            Self::Menu => "ContextMenu",
            Self::DmMenu => "DMUserContextMenu",
            Self::Profile => "User Profile",
        }
    }
}

/// What is on screen about people.
#[derive(Default)]
pub(super) struct People {
    /// The channel whose member list shows.
    members: Option<Snowflake>,
    /// The open DM, and what its top bar was last given (see `partner`).
    partner: Option<(Snowflake, Value)>,
    profile: Option<Open>,
    /// Counts profiles opened, so a late answer finds its own.
    opened: u64,
    /// The first message of each message request.
    previews: Vec<(Snowflake, String)>,
    /// What the account has is due to be written down.
    snapshot_due: bool,
    /// The app being added, and its name.
    pub(super) adding: Option<(kc_app::add_app::Install, String)>,
}

/// The profile on screen.
struct Open {
    number: u64,
    user: Snowflake,
    guild: Option<Snowflake>,
    kind: ProfileKind,
    note: Option<String>,
    answer: Option<Value>,
    lately: Lately,
    state: Loading,
}

enum Loading {
    Asked,
    Done,
    /// The safety limits want a yes first.
    Ask { title: &'static str, text: String },
    Failed(String),
}

impl People {
    /// The profile on screen, with what Discord has said of it.
    pub(super) fn model(&self, state: &kc_state::State) -> Option<kc_app::profile::Model> {
        let open = self.profile.as_ref()?;
        let mut model = kc_app::profile::model(state, open.guild, open.user)?;
        if let Some(answer) = &open.answer {
            model.apply(answer);
        }
        Some(model)
    }
}

impl Shared {
    pub(super) fn people_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::Members { channel } => return self.members(channel),
            Request::MembersSeen { channel, first, last } => self.members_seen(channel, first, last),
            Request::MembersClosed => self.lock().people.members = None,
            Request::Partner { channel } => return self.partner(channel),

            Request::OpenProfile { user, server, own } => self.open_profile(user, server, own),
            Request::Profile => return self.profile(),
            Request::LoadProfile => {
                if let Some(me) = self.me() {
                    safety::record(me, safety::Action::ViewProfile);
                }
                self.fetch_profile();
            }
            Request::CloseProfile => self.lock().people.profile = None,
            Request::SetNote { user, text } => {
                if let Some(open) = &mut self.lock().people.profile
                    && open.user == user
                {
                    open.note = Some(text.clone());
                }
                self.act("Could not save the note", move |http| async move { http.set_note(user, &text).await });
            }
            Request::FriendNickname { user, name } => {
                self.act("Could not set the friend nickname", move |http| async move {
                    http.set_friend_nickname(user, name.trim()).await
                });
            }
            Request::Nickname { server, user, name } => self.set_nickname(server, user, name.trim().to_owned()),

            Request::Message { user, anyway } => return self.message(user, anyway),
            Request::Friends => return self.draw(|session| to_json(session.store.read(people::friends))),
            Request::AddFriend { name, anyway } => {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Value::Null;
                }
                if let Err(stopped) = self.guard(safety::Action::FriendRequest, anyway) {
                    return stopped;
                }
                let sent = format!("Friend request sent to {name}");
                self.ask_friend(sent, move |http, captcha| {
                    let name = name.clone();
                    async move { http.add_friend(&name, captcha.as_ref()).await }
                });
            }
            Request::Befriend { user, place, anyway } => {
                // Accepting someone's request is not sending one: only a new
                // one counts towards the safety limits.
                let accepting = self.draw(|session| {
                    Value::Bool(session.store.read(|state| {
                        state.relationships.get(&user).is_some_and(|other| other.kind == Relationship::INCOMING_REQUEST)
                    }))
                }) == true;
                if !accepting && let Err(stopped) = self.guard(safety::Action::FriendRequest, anyway) {
                    return stopped;
                }
                let done = if accepting { "Friend request accepted" } else { "Friend request sent" };
                self.ask_friend(done.to_owned(), move |http, captcha| async move {
                    http.accept_friend(user, place.name(), captcha.as_ref()).await
                });
            }
            Request::Unfriend { user, place } => {
                self.expect_removal(user);
                self.act("Request failed", move |http| async move {
                    http.remove_relationship(user, place.name()).await
                });
            }
            Request::Block { user, place } => {
                self.act("Could not block", move |http| async move { http.block_user(user, place.name()).await });
            }

            Request::AddApp => self.add_app(),
            Request::InstallApp { server } => self.install_app(server),

            Request::MessageRequests => return self.message_requests(),
            Request::AnswerRequest { channel, accept } => {
                let failure = if accept { "Could not accept the request" } else { "Could not ignore the request" };
                self.act(failure, move |http| async move {
                    if accept {
                        http.accept_message_request(channel).await
                    } else {
                        http.reject_message_request(channel).await
                    }
                });
            }

            Request::PickFriends { group, with } => {
                return self.draw(|session| to_json(session.store.read(|state| people::picking(state, group, with))));
            }
            Request::Gather { group, people, anyway } => return self.gather(group, &people, anyway),
            Request::RenameGroup { channel, name } => {
                self.act_on("Could not rename the group", move |http, store| async move {
                    let channel = http.rename_group_dm(channel, &name).await?;
                    store.apply("CHANNEL_UPDATE", &to_json(&channel));
                    Ok(())
                });
            }
            Request::RemoveFromGroup { channel, user } => {
                self.act_on("Could not remove from the group", move |http, store| async move {
                    let person = store.read(|state| state.users.get(&user).cloned());
                    http.remove_group_recipient(channel, user).await?;
                    if let Some(person) = person {
                        store.apply(
                            "CHANNEL_RECIPIENT_REMOVE",
                            &json!({"channel_id": channel.to_string(), "user": person}),
                        );
                    }
                    Ok(())
                });
            }
            Request::CloseDm { channel } => {
                self.expect_removal(channel);
                self.act_on("Could not close the conversation", move |http, store| async move {
                    http.close_dm(channel).await?;
                    // The gateway's CHANNEL_DELETE does the same again.
                    store.apply("CHANNEL_DELETE", &json!({"id": channel.to_string()}));
                    Ok(())
                });
            }
            Request::PinDm { channel } => {
                if let Some(me) = self.me() {
                    let mut pins = dm_pins::pinned(me);
                    if pins.contains(&channel) {
                        pins.retain(|pin| *pin != channel);
                    } else {
                        pins.push(channel);
                    }
                    dm_pins::set(me, &pins);
                    self.pins_changed();
                    self.mark(changed::DMS);
                }
            }
            Request::MovePin { channel, target, after } => {
                if let Some(me) = self.me() {
                    dm_pins::set(me, &dm_pins::moved(&dm_pins::pinned(me), channel, target, after));
                    self.mark(changed::DMS);
                }
            }

            Request::SetStatus { status } => {
                if ["online", "idle", "dnd", "invisible"].contains(&status.as_str()) {
                    self.save_status("Could not save status", |store, gateway| own::set_status(store, gateway, &status));
                }
            }
            Request::SetCustomStatus { text, emoji } => {
                let emoji = emoji.as_deref().and_then(people::picked_emoji);
                self.save_status("Could not save custom status", |store, gateway| {
                    own::set_custom_status(store, gateway, &text, emoji)
                });
            }
            Request::MyProfile { server } => return self.my_profile(server),
            Request::SaveProfile { server, name, bio, pronouns, avatar } => {
                self.save_profile(server, name, bio, pronouns, avatar);
            }

            Request::Removals => {
                return self.me().map_or(Value::Null, |me| {
                    let list = account_watch::with_saved(me, |saved| saved.removals.clone());
                    list.iter()
                        .rev()
                        .map(|removal| {
                            json!({
                                "name": removal.name,
                                "icon": removal.icon,
                                "what": removals::what(removal),
                                "at": removal.at,
                                "whileClosed": removal.while_closed,
                            })
                        })
                        .collect()
                });
            }
            Request::ClearRemovals => {
                if let Some(me) = self.me() {
                    account_watch::with_saved(me, |saved| saved.removals.clear());
                    account_watch::write_saved(me);
                }
            }
        }
        Value::Null
    }

    pub(super) fn me(&self) -> Option<Snowflake> {
        let inner = self.lock();
        let session = inner.session.as_ref()?;
        session.store.read(|state| state.my_id()).or(session.account.user_id)
    }

    /// Whether the safety limits let `action` happen now (`anyway`: the
    /// user was asked and said yes); otherwise what to say.
    pub(super) fn guard(&self, action: safety::Action, anyway: bool) -> Result<(), Value> {
        let Some(me) = self.me() else { return Ok(()) };
        match safety::verdict(me, action) {
            Verdict::Block(reason) => Err(json!({"refused": reason})),
            Verdict::Warn(reason) if !anyway => Err(json!({"ask": {"title": action.verb(), "text": reason}})),
            _ => {
                safety::record(me, action);
                Ok(())
            }
        }
    }

    /// [`Self::act`], with the store.
    pub(super) fn act_on<F>(self: &Arc<Self>, failure: &'static str, run: impl FnOnce(HttpClient, Store) -> F)
    where
        F: Future<Output = kc_http::Result<()>> + Send + 'static,
    {
        let store = self.lock().session.as_ref().map(|session| session.store.clone());
        if let Some(store) = store {
            self.act(failure, |http| run(http, store));
        }
    }

    fn expect_removal(&self, id: Snowflake) {
        if let Some(account) = self.lock().account {
            account_watch::expect_removal(account, id);
        }
    }

    // -- the member list -----------------------------------------------------

    /// Its first hundred people are asked for once a session, and only when
    /// the list is looked at, as on the desktop.
    fn members(&self, channel: Snowflake) -> Value {
        let mut inner = self.lock();
        inner.people.members = Some(channel);
        let account = inner.account;
        let Some(session) = &mut inner.session else { return Value::Null };
        let guild = session.store.read(|state| state.channels.get(&channel)?.guild_id);
        if let (Some(guild), Some(gateway)) = (guild, account.and_then(session::gateway))
            && session.subscribed.insert(channel)
        {
            gateway.subscribe_member_list(guild, channel);
        }
        to_json(session.store.read(|state| people::members(state, channel)))
    }

    /// The rest of a big server's list comes as it is scrolled.
    fn members_seen(&self, channel: Snowflake, first: usize, last: usize) {
        let mut inner = self.lock();
        let account = inner.account;
        let Some(session) = &mut inner.session else { return };
        // Not before the list is subscribed to at all.
        if !session.subscribed.contains(&channel) {
            return;
        }
        let Some((guild, total)) = session.store.read(|state| {
            let guild = state.channels.get(&channel)?.guild_id?;
            Some((guild, state.member_list_for(guild, channel)?.total()))
        }) else {
            return;
        };
        let total = total.min(kc_app::members::MAX_MEMBER_ROWS);
        let ranges = kc_state::member_list::ranges(first, last, total);
        let before = session.member_ranges.insert(channel, ranges.clone());
        if before.map_or(ranges.len() > 1, |before| before != ranges)
            && let Some(gateway) = account.and_then(session::gateway)
        {
            gateway.subscribe_member_ranges(guild, channel, &ranges);
        }
    }

    /// After a new gateway session: the list on screen is asked for again.
    pub(super) fn members_again(inner: &mut Inner) {
        let shown = inner.people.members;
        let account = inner.account;
        let Some(session) = &mut inner.session else { return };
        session.subscribed.clear();
        session.member_ranges.clear();
        let Some(channel) = shown else { return };
        let guild = session.store.read(|state| state.channels.get(&channel)?.guild_id);
        if let (Some(guild), Some(gateway)) = (guild, account.and_then(session::gateway)) {
            session.subscribed.insert(channel);
            gateway.subscribe_member_list(guild, channel);
        }
    }

    /// The open DM's other person, as the top bar has them.
    fn partner(&self, channel: Snowflake) -> Value {
        let mut inner = self.lock();
        let Some(session) = &inner.session else { return Value::Null };
        let partner = to_json(session.store.read(|state| people::partner(state, channel)));
        if session.selected_channel == Some(channel) {
            inner.people.partner = Some((channel, partner.clone()));
        }
        partner
    }

    /// Whether what the top bar has of the open DM's other person is out of
    /// date. Compared, not taken from the event: their presence comes with a
    /// server's as well as with the friends', and in member lists.
    pub(super) fn partner_event(&self, event: &StoreEvent) -> u32 {
        if !matches!(
            event,
            StoreEvent::PresenceUpdated { .. } | StoreEvent::GuildMembersUpdated(_) | StoreEvent::GuildAdded(_) | StoreEvent::GuildUpdated(_)
                // Someone "offline" who writes was seen just now.
                | StoreEvent::MessageAdded { .. }
        ) {
            return 0;
        }
        let inner = self.lock();
        let (Some(session), Some((channel, known))) = (&inner.session, &inner.people.partner) else { return 0 };
        if known.is_null() || session.selected_channel != Some(*channel) {
            return 0;
        }
        let now = to_json(session.store.read(|state| people::partner(state, *channel)));
        if now == *known { 0 } else { changed::PARTNER }
    }

    /// What an event changes on the screens about people that are up.
    pub(super) fn people_event(&self, event: &StoreEvent) -> u32 {
        let inner = self.lock();
        let people = &inner.people;
        let Some(session) = &inner.session else { return 0 };
        let listed = |guild: Option<Snowflake>| {
            let Some(channel) = people.members else { return 0 };
            let of = session.store.read(|state| state.channels.get(&channel).and_then(|channel| channel.guild_id));
            if of == guild { changed::MEMBERS } else { 0 }
        };
        let profile = |user: Option<Snowflake>| match &people.profile {
            Some(open) if user.is_none_or(|user| user == open.user) => changed::PROFILE,
            _ => 0,
        };
        match event {
            StoreEvent::Ready => changed::ALL & !changed::LOGIN,
            StoreEvent::MemberListUpdated(guild) => listed(Some(*guild)),
            StoreEvent::GuildMembersUpdated(guild) => listed(Some(*guild)) | profile(None),
            StoreEvent::PresenceUpdated { guild_id, user_id } => {
                let friends = if guild_id.is_none() { changed::PEOPLE } else { 0 };
                listed(*guild_id) | profile(Some(*user_id)) | friends
            }
            StoreEvent::RelationshipsUpdated => changed::PEOPLE | changed::MEMBERS | profile(None),
            StoreEvent::ChannelAdded(_) | StoreEvent::ChannelRemoved(_) | StoreEvent::ChannelUpdated(_) => {
                changed::PEOPLE | listed(None)
            }
            // The account's own status among them.
            StoreEvent::SettingsUpdated => changed::SESSION,
            _ => 0,
        }
    }

    // -- profiles ------------------------------------------------------------

    fn open_profile(self: &Arc<Self>, user: Snowflake, server: Option<Snowflake>, own: bool) {
        let (http, number, me) = {
            let mut inner = self.lock();
            let Some(session) = &inner.session else { return };
            let model = session.store.read(|state| kc_app::profile::model(state, server, user));
            // Someone the store does not know has no profile to show.
            let Some(model) = model else {
                drop(inner);
                return self.notice("That person isn't known yet");
            };
            let http = session.http.clone();
            inner.people.opened += 1;
            let number = inner.people.opened;
            inner.people.profile = Some(Open {
                number,
                user,
                guild: server,
                kind: model.kind(own),
                note: None,
                answer: None,
                lately: Lately::Asked,
                state: Loading::Asked,
            });
            // What did not come before is tried again.
            inner.shop.apps.retain(|_, known| known.is_some());
            inner.shop.games.retain(|_, known| known.is_some());
            (http, number, model.is_me)
        };
        self.mark(changed::PROFILE);
        // The note comes separately, each time a profile opens, and with it
        // the badges (the account's own as `/users/%40me/badges`).
        let shared = self.clone();
        let asks = http.clone();
        self.runtime.spawn(async move {
            if me {
                let _ = asks.badges(None).await;
                return;
            }
            let (note, _) = tokio::join!(asks.note(user), asks.badges(Some(user)));
            if let Ok(note) = note {
                shared.with_profile(number, |open| open.note = Some(note.unwrap_or_default()));
            }
        });
        // Shown in the last few minutes: no need to ask Discord again.
        if let Some(answer) = http.cached_profile(user, server) {
            self.ask_lately(http, user, number);
            return self.with_profile(number, |open| {
                open.answer = Some(answer);
                open.state = Loading::Done;
            });
        }
        // Fetching many people's profiles fast is what scrapers do.
        match if me { Ok(()) } else { self.guard(safety::Action::ViewProfile, false) } {
            Ok(()) => self.fetch_profile(),
            Err(stopped) => self.with_profile(number, |open| {
                open.state = match stopped["refused"].as_str() {
                    Some(reason) => Loading::Failed(reason.to_owned()),
                    None => Loading::Ask {
                        title: safety::Action::ViewProfile.verb(),
                        text: stopped["ask"]["text"].as_str().unwrap_or_default().to_owned(),
                    },
                };
            }),
        }
    }

    fn with_profile(&self, number: u64, change: impl FnOnce(&mut Open)) {
        let mut inner = self.lock();
        if let Some(open) = &mut inner.people.profile
            && open.number == number
        {
            change(open);
            self.mark(changed::PROFILE);
        }
    }

    fn ask_lately(self: &Arc<Self>, http: HttpClient, user: Snowflake, number: u64) {
        let shared = self.clone();
        self.runtime.spawn(async move {
            let outbox = http.user_outbox(user).await;
            shared.with_profile(number, |open| open.lately = outbox.map_or(Lately::Failed, Lately::Here));
        });
    }

    fn fetch_profile(self: &Arc<Self>) {
        let (http, user, kind, number) = {
            let mut inner = self.lock();
            let Some(http) = inner.session.as_ref().map(|session| session.http.clone()) else { return };
            let Some(open) = &mut inner.people.profile else { return };
            open.state = Loading::Asked;
            (http, open.user, open.kind, open.number)
        };
        self.mark(changed::PROFILE);
        self.ask_lately(http.clone(), user, number);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let answer = http.open_profile(user, kind).await;
            shared.with_profile(number, |open| match answer {
                Ok(answer) => {
                    open.answer = Some(answer);
                    open.state = Loading::Done;
                }
                Err(_) => open.state = Loading::Failed("Could not load the profile".to_owned()),
            });
        });
    }

    fn profile(self: &Arc<Self>) -> Value {
        let mut inner = self.lock();
        let inner = &mut *inner;
        let (Some(session), Some(open)) = (&inner.session, &inner.people.profile) else { return Value::Null };
        let mut missing = None;
        let drawn = session.store.read(|state| {
            let Some(model) = inner.people.model(state) else { return Value::Null };
            let mut drawn = to_json(people::profile(state, &model, open.note.as_deref(), open.answer.as_ref()));
            drawn["loading"] = Value::Bool(matches!(open.state, Loading::Asked));
            match &open.state {
                Loading::Ask { title, text } => drawn["ask"] = json!({"title": title, "text": text}),
                Loading::Failed(error) => drawn["error"] = json!(error),
                Loading::Asked | Loading::Done => {}
            }
            missing = Some(Self::add_doing(state, open.user, &open.lately, open.answer.as_ref(), &mut inner.shop, &mut drawn));
            drawn
        });
        if let Some(missing) = missing {
            self.ask_missing(&session.http, missing);
        }
        drawn
    }

    fn set_nickname(self: &Arc<Self>, server: Snowflake, user: Snowflake, name: String) {
        let me = self.me() == Some(user);
        let shared = self.clone();
        self.act("Could not set the server nickname", move |http| async move {
            http.set_nickname(server, user, me, &name).await?;
            // The answer kept would show the old one.
            if let Some(open) = &mut shared.lock().people.profile
                && open.user == user
                && let Some(member) = open.answer.as_mut().and_then(|answer| answer.get_mut("guild_member"))
                && member.is_object()
            {
                member["nick"] = json!(name);
            }
            shared.mark(changed::PROFILE);
            Ok(())
        });
    }

    // -- friends, DMs and groups ---------------------------------------------

    fn message(self: &Arc<Self>, user: Snowflake, anyway: bool) -> Value {
        let known = self.draw(|session| {
            to_json(session.store.read(|state| state.dm_with(user).map(|channel| channel.id.to_string())))
        });
        if known.is_string() {
            return json!({"channel": known});
        }
        if let Err(stopped) = self.guard(safety::Action::NewDm, anyway) {
            return stopped;
        }
        let shared = self.clone();
        self.act_on("Could not open the conversation", move |http, store| async move {
            let channel = http.create_dm(user).await?;
            shared.open_new(&store, &channel);
            Ok(())
        });
        Value::Null
    }

    /// Shows a DM or group just made. The gateway also announces it; storing
    /// it now lets it open without waiting for that.
    fn open_new(&self, store: &Store, channel: &Channel) {
        store.apply("CHANNEL_CREATE", &to_json(channel));
        self.say(json!({"type": "openChannel", "channel": channel.id.to_string()}));
    }

    /// Runs a request Discord may want a captcha for, and says how it went.
    fn ask_friend<F>(
        self: &Arc<Self>,
        done: String,
        request: impl Fn(HttpClient, Option<CaptchaAnswer>) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = kc_http::Result<()>> + Send,
    {
        let (http, attempt) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            (session.http.clone(), inner.sign_in.attempt)
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            match shared.with_captcha(attempt, |captcha| request(http.clone(), captcha)).await {
                Ok(()) => shared.notice(done),
                Err(error) if error.is_captcha() => {
                    shared.notice("Not sent: Discord wants its captcha solved first");
                }
                Err(error) => shared.notice(format!("Friend request failed: {error}")),
            }
        });
    }

    fn message_requests(self: &Arc<Self>) -> Value {
        let (drawn, missing) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return Value::Null };
            let previews = &inner.people.previews;
            session.store.read(|state| {
                let missing: Vec<Snowflake> = [false, true]
                    .into_iter()
                    .flat_map(|spam| state.message_requests(spam))
                    .map(|channel| channel.id)
                    .filter(|id| !previews.iter().any(|(known, _)| known == id))
                    .collect();
                (to_json(people::message_requests(state, previews)), missing)
            })
        };
        if !missing.is_empty() {
            // Asked for once: one with no answer stays without a preview.
            let blank = missing.iter().map(|id| (*id, String::new()));
            self.lock().people.previews.extend(blank);
            let shared = self.clone();
            self.act("Could not load the message requests", move |http| async move {
                let answers = http.message_request_previews(&missing).await?;
                for (channel, message) in answers {
                    let text = if message.content.is_empty() { "Sent an attachment".into() } else { message.content };
                    if let Some(preview) =
                        shared.lock().people.previews.iter_mut().find(|(id, _)| *id == channel)
                    {
                        preview.1 = text;
                    }
                }
                shared.mark(changed::PEOPLE);
                Ok(())
            });
        }
        drawn
    }

    fn gather(self: &Arc<Self>, group: Option<Snowflake>, people: &[Snowflake], anyway: bool) -> Value {
        match group_dm::submit_plan(group, people) {
            Submit::Nothing => {}
            Submit::OpenDm(user) => return self.message(user, anyway),
            Submit::CreateGroup(users) => {
                if let Err(stopped) = self.guard(safety::Action::GroupDm, anyway) {
                    return stopped;
                }
                let shared = self.clone();
                self.act_on("Could not create the group", move |http, store| async move {
                    let channel = http.create_group_dm(&users).await?;
                    shared.open_new(&store, &channel);
                    Ok(())
                });
            }
            Submit::AddTo(group, users) => {
                self.act_on("Could not add to the group", move |http, store| async move {
                    // In order, stopping at the first failure; only those
                    // Discord took show as added.
                    for user in users {
                        http.add_group_recipient(group, user).await?;
                        if let Some(person) = store.read(|state| state.users.get(&user).cloned()) {
                            store.apply(
                                "CHANNEL_RECIPIENT_ADD",
                                &json!({"channel_id": group.to_string(), "user": person}),
                            );
                        }
                    }
                    Ok(())
                });
            }
        }
        Value::Null
    }

    // -- the account's own ---------------------------------------------------

    fn save_status(
        self: &Arc<Self>,
        failure: &'static str,
        set: impl FnOnce(&Store, Option<&kc_gateway::session::GatewayHandle>) -> kc_state::settings_proto::StatusSettings,
    ) {
        let (account, store) = {
            let inner = self.lock();
            let (Some(account), Some(session)) = (inner.account, &inner.session) else { return };
            (account, session.store.clone())
        };
        let settings = set(&store, session::gateway(account).as_ref());
        self.mark(changed::SESSION);
        self.act(failure, move |http| async move { http.set_status_settings(&settings).await });
    }

    /// As the web client's profile settings, this fetches no profile: the
    /// bio comes from `/users/@me` (as a `myBio` event), the rest from a
    /// profile fetched lately, else it starts empty.
    fn my_profile(self: &Arc<Self>, server: Option<Snowflake>) -> Value {
        let drawn = self.draw(|session| {
            session.store.read(|state| {
                let Some(me) = &state.me else { return Value::Null };
                let kept = session.http.cached_profile(me.id, server);
                let field = |path: &str| {
                    kept.as_ref().and_then(|kept| kept.pointer(path)).and_then(Value::as_str).unwrap_or("").to_owned()
                };
                let custom = state.custom_status.as_ref().map(kc_state::CustomStatus::line);
                let member = server.and_then(|server| state.member(server, me.id));
                let avatar = kc_http::cdn::user_avatar(me.id, me.avatar.as_deref(), 256);
                let page = if server.is_some() { "guild_member_profile" } else { "user_profile" };
                json!({
                    "username": me.username,
                    "globalName": me.display_name(),
                    "name": match server {
                        Some(_) => member.and_then(|member| member.nick.clone()).unwrap_or_default(),
                        None => me.display_name().to_owned(),
                    },
                    "avatar": match (server, member.and_then(|member| member.avatar.as_deref())) {
                        (Some(server), Some(hash)) => kc_http::cdn::member_avatar(server, me.id, hash, 256),
                        _ => avatar,
                    },
                    "pronouns": field(&format!("/{page}/pronouns")),
                    "bio": server.map(|_| field(&format!("/{page}/bio"))),
                    "status": custom.as_ref().map(|line| line.text.clone()).unwrap_or_default(),
                    "emoji": custom.as_ref().and_then(|line| line.emoji.as_ref()).map(people::emoji_key),
                })
            })
        });
        if server.is_none() && !drawn.is_null() {
            let shared = self.clone();
            self.act("Could not load your profile", move |http| async move {
                let me = http.get_raw("/users/@me").await?;
                shared.say(json!({"type": "myBio", "text": me["bio"].as_str().unwrap_or("")}));
                Ok(())
            });
        }
        drawn
    }

    fn save_profile(
        self: &Arc<Self>,
        server: Option<Snowflake>,
        name: Option<String>,
        bio: Option<String>,
        pronouns: Option<String>,
        avatar: Option<String>,
    ) {
        let Some(me) = self.me() else { return };
        let shared = self.clone();
        self.act("Could not update the profile", move |http| async move {
            let avatar = match avatar.as_deref() {
                None => AvatarEdit::Keep,
                Some("") => AvatarEdit::Remove,
                Some(path) => {
                    let bytes = tokio::fs::read(path).await;
                    let _ = tokio::fs::remove_file(path).await;
                    match bytes {
                        Ok(bytes) => AvatarEdit::Set(bytes),
                        Err(_) => {
                            shared.notice("The picture could not be read");
                            return Ok(());
                        }
                    }
                }
            };
            match server {
                Some(server) => {
                    let edit = ServerProfileEdit { bio, pronouns, avatar, nick: None };
                    own::save_server_profile(&http, server, me, name, edit).await?;
                    shared.notice("Server profile updated");
                }
                None => {
                    own::save_user_profile(&http, own::UserProfileEdit { name, bio, pronouns, avatar }).await?;
                    shared.notice("Profile updated");
                }
            }
            Ok(())
        });
    }

    // -- being dropped -------------------------------------------------------

    /// What the account watch noticed, on any account signed in.
    pub(super) fn account_change(self: &Arc<Self>, account: AccountId, change: AccountChange) {
        let Some((me, store)) = self.owner(account) else { return };
        match change {
            AccountChange::Ready { .. } => {
                let (now, related) = store.read(|state| {
                    let related: HashSet<String> = state.relationships.keys().map(Snowflake::to_string).collect();
                    (account_watch::Snapshot::of(state), related)
                });
                let found = removals::after_login(me, now, &related, |_| true);
                for (title, text, icon) in removals::notices(&found) {
                    self.tell_removal(account, &title, &text, icon);
                }
            }
            AccountChange::Removed(removal) => {
                removals::dropped(me, &removal, true);
                let Removal { icon, .. } = &removal;
                self.tell_removal(account, &removals::headline(&removal), &removals::details(&removal), icon.clone());
            }
            AccountChange::Changed => {
                if std::mem::replace(&mut self.lock().people.snapshot_due, true) {
                    return;
                }
                let shared = self.clone();
                self.runtime.spawn(async move {
                    tokio::time::sleep(SNAPSHOT_DELAY).await;
                    shared.lock().people.snapshot_due = false;
                    removals::retake(me, store.read(account_watch::Snapshot::of));
                });
            }
            AccountChange::Joined { .. } | AccountChange::Sessions(_) => {}
        }
    }

    fn tell_removal(&self, account: AccountId, title: &str, text: &str, icon: Option<String>) {
        let key = self.lock().key_of(account);
        self.say(json!({"type": "removal", "account": key, "title": title, "text": text, "picture": icon}));
    }

    /// A signed-in account's user id and store.
    pub(super) fn owner(&self, account: AccountId) -> Option<(Snowflake, Store)> {
        self.lock()
            .aside(account, |inner| {
                let session = inner.session.as_ref()?;
                let me = session.store.read(|state| state.my_id()).or(session.account.user_id)?;
                Some((me, session.store.clone()))
            })
            .flatten()
    }
}
