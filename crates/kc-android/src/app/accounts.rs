//! More than one account. One is in front, and everything the app shows is
//! its; the others stay connected beside it, so their messages and calls are
//! told all the same.
//!
//! Kotlin knows an account by its key, a word it keeps with the login and
//! that every event about one account carries.

use kc_app::logger;

use super::*;

/// How long the others wait for the first to be ready, as on the desktop.
const FIRST_ALONE: Duration = Duration::from_secs(10);

/// The key of a login kept since before there could be several.
const FIRST: &str = "main";

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// Signs in with a login kept from last time; `front`: it is the one
    /// shown.
    Resume {
        token: String,
        name: Option<String>,
        #[serde(default)]
        key: String,
        #[serde(default = "yes")]
        front: bool,
    },
    Accounts,
    /// Answered with a `switched` event.
    SwitchAccount { account: String },
    /// Without an account: the one in front.
    LogOut { account: Option<String> },
}

/// A key as files know it: the first login has none in some places.
pub(super) fn stored_key(key: &str) -> &str {
    if key.is_empty() { FIRST } else { key }
}

fn yes() -> bool {
    true
}

/// What the bridge keeps of one account.
pub(super) struct Side {
    pub key: String,
    pub session: Session,
    acks: HashMap<Snowflake, AckSlot>,
    unsent: HashMap<String, Draft>,
    notified: HashSet<Snowflake>,
    told: VecDeque<Snowflake>,
    seen: Seen,
}

impl Inner {
    /// Puts the account in front aside.
    pub(super) fn park(&mut self) {
        let (Some(account), Some(session)) = (self.account.take(), self.session.take()) else { return };
        let side = Side {
            key: std::mem::take(&mut self.key),
            session,
            acks: std::mem::take(&mut self.acks),
            unsent: std::mem::take(&mut self.unsent),
            notified: std::mem::take(&mut self.notified),
            told: std::mem::take(&mut self.told),
            seen: std::mem::take(&mut self.seen),
        };
        self.parked.insert(account, side);
    }

    /// Brings an account that is aside to the front, where nobody is now.
    pub(super) fn unpark(&mut self, account: AccountId) {
        let Some(side) = self.parked.remove(&account) else { return };
        self.account = Some(account);
        self.key = side.key;
        self.session = Some(side.session);
        self.acks = side.acks;
        self.unsent = side.unsent;
        self.notified = side.notified;
        self.told = side.told;
        self.seen = side.seen;
    }

    /// Does something for an account as if it were in front, whichever it
    /// is. None when it is signed out.
    pub(super) fn aside<R>(&mut self, account: AccountId, what: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if self.account == Some(account) {
            return Some(what(self));
        }
        if !self.parked.contains_key(&account) {
            return None;
        }
        let front = self.account;
        self.park();
        self.unpark(account);
        let done = what(self);
        self.park();
        if let Some(front) = front {
            self.unpark(front);
        }
        Some(done)
    }

    /// Everyone signed in, in no order.
    pub(super) fn everyone(&self) -> impl Iterator<Item = (AccountId, &str, &Session)> {
        let front = self.account.zip(self.session.as_ref()).map(|(id, session)| (id, self.key.as_str(), session));
        front.into_iter().chain(self.parked.iter().map(|(id, side)| (*id, side.key.as_str(), &side.session)))
    }

    /// The account with this key; the one in front when no key is given.
    pub(super) fn named(&self, key: Option<&str>) -> Option<AccountId> {
        match key.filter(|key| !key.is_empty()) {
            Some(key) => self.everyone().find(|(_, own, _)| *own == key).map(|(id, ..)| id),
            None => self.account,
        }
    }

    pub(super) fn key_of(&self, account: AccountId) -> String {
        self.everyone().find(|(id, ..)| *id == account).map(|(_, key, _)| key.to_owned()).unwrap_or_default()
    }

    /// Whether any account but this one still has, or is making, a
    /// connection.
    pub(super) fn others_live(&self, account: AccountId) -> bool {
        self.everyone().any(|(id, _, session)| {
            id != account && !matches!(session.connection, ConnState::SignedOut | ConnState::Stopped)
        })
    }
}

/// The lock, with another account in front for as long as it is held.
pub(super) struct OnSide<'a> {
    inner: MutexGuard<'a, Inner>,
    /// Who was in front, where someone else is now.
    front: Option<Option<AccountId>>,
}

impl<'a> OnSide<'a> {
    /// With `account` in front: nobody when it is signed out, so that what
    /// was meant for it is not done as another.
    pub(super) fn new(mut inner: MutexGuard<'a, Inner>, account: Option<AccountId>) -> Self {
        let front = (inner.account != account).then_some(inner.account);
        if front.is_some() {
            inner.park();
            if let Some(account) = account {
                inner.unpark(account);
            }
        }
        Self { inner, front }
    }
}

impl std::ops::Deref for OnSide<'_> {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.inner
    }
}

impl std::ops::DerefMut for OnSide<'_> {
    fn deref_mut(&mut self) -> &mut Inner {
        &mut self.inner
    }
}

impl Drop for OnSide<'_> {
    fn drop(&mut self) {
        if let Some(front) = self.front {
            self.inner.park();
            if let Some(front) = front {
                self.inner.unpark(front);
            }
        }
    }
}

pub(super) fn name(session: &Session) -> Option<String> {
    let me = session.user.clone().or_else(|| session.store.read(|state| state.me.clone()));
    me.map(|me| me.display_name().to_owned()).or_else(|| session.account.label.clone())
}

impl Shared {
    pub(super) fn account_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::Resume { token, name, key, front } => {
                self.start_account(Token::new(token), None, name, key, front);
            }
            Request::Accounts => {
                let inner = self.lock();
                let mut list: Vec<_> = inner.everyone().collect();
                list.sort_by_key(|(_, key, _)| key.to_owned());
                return list
                    .into_iter()
                    .map(|(id, key, session)| {
                        let (unread, mentions) = session.store.read(|state| {
                            let dms = state.dm_channels();
                            let mentions: u32 = dms.iter().map(|dm| state.mention_count(dm.id)).sum::<u32>()
                                + state.guilds.keys().map(|guild| state.guild_unread(*guild).1).sum::<u32>();
                            (dms.iter().any(|dm| state.unread(dm.id)) || !state.unread_guilds().is_empty(), mentions)
                        });
                        let me = session.user.clone().or_else(|| session.store.read(|state| state.me.clone()));
                        json!({
                            "key": key,
                            "front": inner.account == Some(id),
                            "name": name(session),
                            "username": me.as_ref().map(|me| me.username.clone()),
                            "avatar": me.as_ref().map(|me| kc_http::cdn::user_avatar(me.id, me.avatar.as_deref(), 128)),
                            "signedOut": matches!(session.connection, ConnState::SignedOut),
                            "unread": unread,
                            "mentions": mentions,
                        })
                    })
                    .collect();
            }
            Request::SwitchAccount { account } => {
                let account = self.lock().named(Some(&account));
                if let Some(account) = account {
                    self.switch(account);
                }
            }
            Request::LogOut { account } => self.log_out(account.as_deref()),
        }
        Value::Null
    }

    /// A login to connect. In front, the one there goes aside and stays
    /// connected; otherwise it waits for that one to be ready.
    pub(super) fn start_account(
        self: &Arc<Self>,
        token: Token,
        user_id: Option<Snowflake>,
        label: Option<String>,
        key: String,
        front: bool,
    ) {
        let id = session::account_id(&token);
        let session = Session::new(Account { user_id, token: token.clone(), label });
        let store = session.store.clone();
        logger::set_owner(id, stored_key(&key));
        // The first login's file has its name from when there was only one.
        let file = match key.as_str() {
            "" | FIRST => self.seen_file.clone(),
            key => self.seen_file.with_file_name(format!("newest-message-{key}")),
        };
        let side = Side {
            key,
            session,
            acks: HashMap::new(),
            unsent: HashMap::new(),
            notified: HashSet::new(),
            told: VecDeque::new(),
            seen: Seen::load(file),
        };
        {
            let mut inner = self.lock();
            if inner.everyone().any(|(known, ..)| known == id) {
                return;
            }
            inner.parked.insert(id, side);
            let front = front || inner.account.is_none();
            if !front {
                drop(inner);
                let shared = self.clone();
                self.runtime.spawn(async move {
                    let ready = async {
                        loop {
                            let ready = shared.ready.notified();
                            tokio::pin!(ready);
                            ready.as_mut().enable();
                            let done = {
                                let inner = shared.lock();
                                // It may have been switched to meanwhile.
                                inner.account == Some(id)
                                    || inner.session.as_ref().is_none_or(|session| {
                                        !matches!(session.connection, ConnState::Connecting | ConnState::Connected)
                                    })
                            };
                            if done {
                                return;
                            }
                            ready.await;
                        }
                    };
                    let _ = tokio::time::timeout(FIRST_ALONE, ready).await;
                    // Logged out while it waited.
                    if shared.lock().aside(id, |_| ()).is_some() {
                        shared.command(Command::StartAccount { account: id, token, store });
                    }
                });
                return self.mark(changed::SESSION);
            }
        }
        self.command(Command::StartAccount { account: id, token, store });
        self.bring_forward(id);
    }

    /// Shows an account. A call goes on, on the account it is on.
    pub(super) fn bring_forward(self: &Arc<Self>, account: AccountId) {
        let key = {
            let mut inner = self.lock();
            if let Some(before) = inner.account {
                logger::set_viewed(before, None);
            }
            inner.park();
            inner.unpark(account);
            inner.talk = Default::default();
            inner.people = Default::default();
            inner.servers = Default::default();
            inner.admin.leave();
            inner.reading = false;
            inner.shown = false;
            inner.forum = None;
            if let Some(session) = &mut inner.session {
                // Nothing of it is on screen yet.
                session.selected_channel = None;
            }
            inner.key.clone()
        };
        self.ready.notify_waiters();
        kc_core::page::show_home();
        self.say(json!({"type": "switched", "account": key}));
        self.mark(changed::ALL);
        self.calls_changed();
    }

    pub(super) fn switch(self: &Arc<Self>, account: AccountId) {
        {
            let inner = self.lock();
            if inner.account == Some(account) || !inner.parked.contains_key(&account) {
                return;
            }
        }
        self.bring_forward(account);
    }

    /// The account's connection, and what was kept of it, go. Another one
    /// comes to the front if this was.
    fn log_out(self: &Arc<Self>, key: Option<&str>) {
        let Some(account) = self.lock().named(key) else { return };
        let front = self.lock().account == Some(account);
        self.end_calls_of(account, true);
        self.command(Command::StopAccount { account });
        let key = self.lock().key_of(account);
        let next = {
            let mut inner = self.lock();
            inner.aside(account, |inner| inner.seen.forget());
            if front {
                inner.park();
            }
            inner.parked.remove(&account);
            if !front {
                None
            } else {
                // The one longest here, among those Discord still takes.
                let mut left: Vec<_> = inner
                    .parked
                    .iter()
                    .map(|(id, side)| (matches!(side.session.connection, ConnState::SignedOut), side.key.clone(), *id))
                    .collect();
                left.sort();
                left.first().map(|(_, _, id)| *id)
            }
        };
        self.say(json!({"type": "loggedOut", "account": key}));
        self.forget_drafts(&key);
        logger::disown(account);
        let owner = stored_key(&key).to_owned();
        self.runtime.spawn_blocking(move || logger::forget_owner(&owner));
        match next {
            Some(next) => self.bring_forward(next),
            None if front => {
                {
                    let mut inner = self.lock();
                    inner.talk = Default::default();
                    inner.people = Default::default();
                    inner.servers = Default::default();
                    inner.admin.leave();
                }
                kc_core::page::show_home();
                self.mark(changed::ALL);
            }
            None => self.mark(changed::SESSION),
        }
    }

    /// The user signed in: where the same person was signed in before (their
    /// token no longer good, say), this takes its place.
    pub(super) fn signed_in(self: &Arc<Self>, user: kc_state::User, token: Token) {
        let name = user.display_name().to_owned();
        let before = {
            let inner = self.lock();
            inner
                .everyone()
                .find(|(_, _, session)| {
                    session.account.user_id == Some(user.id) || session.store.read(|state| state.my_id()) == Some(user.id)
                })
                .map(|(id, key, _)| (id, key.to_owned()))
        };
        let key = before.as_ref().map_or_else(|| user.id.to_string(), |(_, key)| key.clone());
        self.say(json!({"type": "signedIn", "token": token.expose(), "name": name, "account": key}));
        if let Some((before, _)) = before {
            if before == session::account_id(&token) {
                return self.switch(before);
            }
            self.end_calls_of(before, true);
            self.command(Command::StopAccount { account: before });
            let mut inner = self.lock();
            if inner.account == Some(before) {
                inner.park();
            }
            inner.parked.remove(&before);
        }
        self.start_account(token, Some(user.id), Some(name), key, true);
    }

    /// An event of an account that is not in front: what notifies does, the
    /// rest waits until it is.
    pub(super) fn event_aside(self: &Arc<Self>, account: AccountId, event: StoreEvent) {
        self.call_store_event(account, &event);
        match event {
            StoreEvent::MessageAdded { channel_id, message_id } => {
                self.notify(account, channel_id, message_id);
                self.mark(changed::SESSION);
            }
            StoreEvent::MessageDeleted { channel_id, message_id } => self.tell_deleted(account, channel_id, message_id),
            StoreEvent::ReadStateUpdated(channel) => {
                self.tell_read(account, channel);
                self.mark(changed::SESSION);
            }
            StoreEvent::HistoryLoaded(channel) => self.history_loaded(account, channel),
            _ => {}
        }
    }
}
