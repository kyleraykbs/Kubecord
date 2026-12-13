//! What the account features (Settings → Features → Account) learn from the
//! gateway: being dropped by a friend, a group DM or a server, joining a
//! server, and the devices the account's sessions run on.
//!
//! [`Watch::observe`] runs in each account's gateway task, before the store
//! applies the event, because what was removed is only known until then
//! (a friend's name, a server's icon). What it notices goes to the
//! interface as [`AccountChange`]s; [`crate::removals`],
//! [`crate::new_server`] and [`crate::devices`] act on them there.
//!
//! What the account had (friends, group DMs, servers) and the device kinds
//! seen are kept per account in `$XDG_DATA_HOME/kubecord/account-watch/
//! <user id>.json`, so what went while Kubecord was closed is noticed at the
//! next login, and a device is new only once.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use kc_core::Snowflake;
use kc_state::{ChannelType, Relationship, State, Store};
use serde::{Deserialize, Serialize};
use gtk::glib;
use serde_json::Value;

use crate::session::AccountId;
use crate::shell::AppState;

/// How long a removal done from this app is waited for: its gateway event
/// does not count as being dropped.
const EXPECT_FOR: Duration = Duration::from_secs(120);
/// A server joined longer ago than this is not newly joined, whatever its
/// GUILD_CREATE says (it may only have come back after an outage we missed).
const JOINED_WITHIN_MS: u64 = 10 * 60 * 1000;
/// Removals kept in the in-app list, per account.
const KEEP_REMOVALS: usize = 200;

/// Something an account feature acts on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AccountChange {
    /// READY was applied: what is gone since the last snapshot can be
    /// worked out. Carries the hash naming this connection's own login,
    /// for the devices list.
    Ready { auth_session_id_hash: Option<String> },
    /// Dropped by a friend, a group DM or a server, just now.
    Removed(Removal),
    /// The friends, group DMs or servers changed: the snapshot is redone.
    Changed,
    /// The account joined a server just now.
    Joined { guild_id: Snowflake, name: String },
    /// The device kinds of the account's gateway sessions now.
    Sessions(Vec<DeviceKind>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RemovalKind {
    Friend,
    Group,
    Server,
}

/// A friend, group DM or server that dropped the account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Removal {
    pub kind: RemovalKind,
    pub id: String,
    pub name: String,
    /// Avatar or icon URL.
    #[serde(default)]
    pub icon: Option<String>,
    /// When it was noticed, Unix milliseconds.
    pub at: u64,
    /// Noticed at login: it happened while Kubecord was closed.
    #[serde(default)]
    pub while_closed: bool,
}

/// A kind of device a session runs on: Discord's `client_info` `os` and
/// `client` (`linux`/`web`, `android`/`mobile`, …).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct DeviceKind {
    pub os: String,
    pub client: String,
}

impl DeviceKind {
    pub fn key(&self) -> String {
        format!("{}/{}", self.os, self.client)
    }
}

/// A friend, group DM or server as last seen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Known {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

/// What the account had, by id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    #[serde(default)]
    pub friends: BTreeMap<String, Known>,
    #[serde(default)]
    pub groups: BTreeMap<String, Known>,
    #[serde(default)]
    pub guilds: BTreeMap<String, Known>,
}

impl Snapshot {
    /// What the store holds now. Servers that are unavailable have no name
    /// yet; [`Snapshot::keep_names`] fills them from the last snapshot.
    pub fn of(state: &State) -> Self {
        let mut snapshot = Self::default();
        for (relationship, user) in state.relationships_of(Relationship::FRIEND) {
            snapshot.friends.insert(
                relationship.id.to_string(),
                Known {
                    name: state.display_name(None, user),
                    icon: Some(kc_http::cdn::user_avatar(user.id, user.avatar.as_deref(), 128)),
                },
            );
        }
        for channel in state.channels.values() {
            if channel.kind == ChannelType::GroupDm {
                snapshot.groups.insert(
                    channel.id.to_string(),
                    Known {
                        name: state.channel_title(channel),
                        icon: channel
                            .icon
                            .as_deref()
                            .map(|hash| kc_http::cdn::channel_icon(channel.id, hash, 128)),
                    },
                );
            }
        }
        for guild in state.guilds.values() {
            snapshot.guilds.insert(
                guild.id.to_string(),
                Known {
                    name: guild.name.clone(),
                    icon: guild
                        .icon
                        .as_deref()
                        .map(|hash| kc_http::cdn::guild_icon(guild.id, hash, 128)),
                },
            );
        }
        snapshot
    }

    /// Servers that came without a name (unavailable) keep the one known.
    pub fn keep_names(&mut self, old: &Snapshot) {
        for (id, known) in &mut self.guilds {
            if known.name.is_empty()
                && let Some(old) = old.guilds.get(id)
            {
                *known = old.clone();
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.friends.is_empty() && self.groups.is_empty() && self.guilds.is_empty()
    }

    /// What is in `old` and not here: who dropped the account since.
    /// `still_related` are users the account still has some relationship
    /// with (blocked, a request): a friend who became one of those was not
    /// simply removed. `at` stamps the removals.
    pub fn gone_since(&self, old: &Snapshot, still_related: &HashSet<String>, at: u64) -> Vec<Removal> {
        let gone = |kind: RemovalKind, then: &BTreeMap<String, Known>, now: &BTreeMap<String, Known>| {
            then.iter()
                .filter(|(id, _)| !now.contains_key(*id))
                .filter(|(id, _)| kind != RemovalKind::Friend || !still_related.contains(*id))
                .map(|(id, known)| Removal {
                    kind,
                    id: id.clone(),
                    name: known.name.clone(),
                    icon: known.icon.clone(),
                    at,
                    while_closed: true,
                })
                .collect::<Vec<_>>()
        };
        let mut removals = gone(RemovalKind::Friend, &old.friends, &self.friends);
        removals.extend(gone(RemovalKind::Group, &old.groups, &self.groups));
        removals.extend(gone(RemovalKind::Server, &old.guilds, &self.guilds));
        removals
    }
}

/// One account's file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    /// What the account had when last connected; `None` before the first
    /// login with this feature.
    #[serde(default)]
    pub snapshot: Option<Snapshot>,
    /// Newest last.
    #[serde(default)]
    pub removals: Vec<Removal>,
    /// Device kinds seen (`os/client`); `None` until first learned.
    #[serde(default)]
    pub devices: Option<BTreeSet<String>>,
}

impl Saved {
    pub fn add_removals(&mut self, removals: impl IntoIterator<Item = Removal>) {
        self.removals.extend(removals);
        let excess = self.removals.len().saturating_sub(KEEP_REMOVALS);
        self.removals.drain(..excess);
    }
}

fn path(user_id: Snowflake) -> Option<PathBuf> {
    kc_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join("account-watch").join(format!("{user_id}.json")))
}

pub(crate) fn load(user_id: Snowflake) -> Saved {
    path(user_id)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn save(user_id: Snowflake, saved: &Saved) {
    let Some(path) = path(user_id) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if kc_core::paths::ensure_dir(dir).is_err() {
        return;
    }
    match serde_json::to_vec_pretty(saved) {
        Ok(bytes) => {
            if let Err(error) = std::fs::write(&path, bytes) {
                tracing::warn!(%error, "could not save the account watch file");
            }
            let _ = kc_core::paths::restrict(&path);
        }
        Err(error) => tracing::warn!(%error, "could not encode the account watch file"),
    }
}

/// Removals done from this app, waited for by (account, id).
static EXPECTED: LazyLock<Mutex<HashMap<(AccountId, Snowflake), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// This app is about to remove a friend, leave or delete a server, or leave
/// a group DM (`id`): its gateway event is the account's own doing, not
/// being dropped. Marked before the request, as the event can come first.
pub(crate) fn expect_removal(account: AccountId, id: Snowflake) {
    if let Ok(mut expected) = EXPECTED.lock() {
        expected.retain(|_, at| at.elapsed() < EXPECT_FOR);
        expected.insert((account, id), Instant::now());
    }
}

fn was_expected(account: AccountId, id: Snowflake) -> bool {
    EXPECTED
        .lock()
        .ok()
        .and_then(|mut expected| expected.remove(&(account, id)))
        .is_some_and(|at| at.elapsed() < EXPECT_FOR)
}

fn snowflake(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

/// The device kinds of a session list (READY's `sessions`, or
/// SESSIONS_REPLACE). Leaves out the combined `all` entry and headless
/// sessions (`h:…`, games reporting activity), and sessions Discord could
/// not place.
pub(crate) fn device_kinds(sessions: &Value) -> Vec<DeviceKind> {
    let mut kinds: Vec<DeviceKind> = sessions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|session| {
            session["session_id"]
                .as_str()
                .is_some_and(|id| id != "all" && !id.starts_with("h:"))
        })
        .filter_map(|session| {
            let field = |name: &str| {
                session["client_info"][name]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .unwrap_or("unknown")
                    .to_owned()
            };
            let kind = DeviceKind { os: field("os"), client: field("client") };
            (kind.os != "unknown" || kind.client != "unknown").then_some(kind)
        })
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// One account's view of its gateway events, in its gateway task.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    ready: bool,
    me: Option<Snowflake>,
    /// Every server of this session, available or not: a GUILD_CREATE for
    /// one of these is not a join.
    known_guilds: HashSet<Snowflake>,
    /// Group DMs already reported (removal can come as both
    /// CHANNEL_RECIPIENT_REMOVE and CHANNEL_DELETE).
    reported_groups: HashSet<Snowflake>,
}

impl Watch {
    /// Looks at a gateway event before the store applies it. `now` is Unix
    /// milliseconds.
    pub(crate) fn observe(
        &mut self,
        account: AccountId,
        name: &str,
        data: &Value,
        store: &Store,
        now: u64,
    ) -> Vec<AccountChange> {
        let mut changes = Vec::new();
        match name {
            "READY" => {
                self.ready = true;
                self.me = snowflake(&data["user"]["id"]);
                self.known_guilds = data["guilds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|guild| snowflake(&guild["id"]))
                    .collect();
                self.reported_groups.clear();
                changes.push(AccountChange::Ready {
                    auth_session_id_hash: data["auth_session_id_hash"].as_str().map(str::to_owned),
                });
                if data.get("sessions").is_some() {
                    changes.push(AccountChange::Sessions(device_kinds(&data["sessions"])));
                }
            }
            "SESSIONS_REPLACE" => changes.push(AccountChange::Sessions(device_kinds(data))),
            "GUILD_CREATE" => {
                let Some(id) = snowflake(&data["id"]) else {
                    return changes;
                };
                if !self.known_guilds.insert(id) || !self.ready {
                    return changes;
                }
                changes.push(AccountChange::Changed);
                let own = self.me.is_some() && snowflake(&data["owner_id"]) == self.me;
                let recent = data["joined_at"]
                    .as_str()
                    .and_then(kc_state::time::iso_to_unix_millis)
                    .is_some_and(|joined| now.saturating_sub(joined) < JOINED_WITHIN_MS);
                if !own && recent && !data["unavailable"].as_bool().unwrap_or(false) {
                    let name = data["name"]
                        .as_str()
                        .or_else(|| data.pointer("/properties/name").and_then(Value::as_str))
                        .unwrap_or("A server")
                        .to_owned();
                    changes.push(AccountChange::Joined { guild_id: id, name });
                }
            }
            "GUILD_DELETE" => {
                let Some(id) = snowflake(&data["id"]) else {
                    return changes;
                };
                // An outage: it comes back by itself.
                if data["unavailable"].as_bool().unwrap_or(false) {
                    return changes;
                }
                self.known_guilds.remove(&id);
                changes.push(AccountChange::Changed);
                if was_expected(account, id) {
                    return changes;
                }
                let known = store.read(|state| {
                    state.guilds.get(&id).map(|guild| Known {
                        name: guild.name.clone(),
                        icon: guild
                            .icon
                            .as_deref()
                            .map(|hash| kc_http::cdn::guild_icon(guild.id, hash, 128)),
                    })
                });
                if let Some(known) = known {
                    changes.push(removed(RemovalKind::Server, id, known, now));
                }
            }
            "RELATIONSHIP_REMOVE" => {
                let Some(id) = snowflake(&data["id"]) else {
                    return changes;
                };
                changes.push(AccountChange::Changed);
                if was_expected(account, id) {
                    return changes;
                }
                // Only a friend removing you: a request withdrawn or an
                // unblock is not being dropped.
                let known = store.read(|state| {
                    let relationship = state.relationships.get(&id)?;
                    if relationship.kind != Relationship::FRIEND {
                        return None;
                    }
                    let user = state.users.get(&id)?;
                    Some(Known {
                        name: state.display_name(None, user),
                        icon: Some(kc_http::cdn::user_avatar(user.id, user.avatar.as_deref(), 128)),
                    })
                });
                if let Some(known) = known {
                    changes.push(removed(RemovalKind::Friend, id, known, now));
                }
            }
            "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" => {
                if self.ready {
                    changes.push(AccountChange::Changed);
                }
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" => {
                if data["type"].as_u64() == Some(3) && self.ready {
                    if let Some(id) = snowflake(&data["id"]) {
                        // Added back to a group it was dropped from.
                        self.reported_groups.remove(&id);
                    }
                    changes.push(AccountChange::Changed);
                }
            }
            "CHANNEL_DELETE" => {
                if let Some(id) = snowflake(&data["id"]) {
                    self.group_gone(account, id, store, now, &mut changes);
                }
            }
            "CHANNEL_RECIPIENT_REMOVE" => {
                let removed_me = self.me.is_some() && snowflake(&data["user"]["id"]) == self.me;
                if removed_me && let Some(id) = snowflake(&data["channel_id"]) {
                    self.group_gone(account, id, store, now, &mut changes);
                }
            }
            "CHANNEL_RECIPIENT_ADD" if self.ready && snowflake(&data["user"]["id"]) == self.me => {
                if let Some(id) = snowflake(&data["channel_id"]) {
                    self.reported_groups.remove(&id);
                }
                changes.push(AccountChange::Changed);
            }
            _ => {}
        }
        changes
    }

    /// The account is out of group DM `id` (it was deleted for it, or it
    /// was taken off the recipients).
    fn group_gone(&mut self, account: AccountId, id: Snowflake, store: &Store, now: u64, changes: &mut Vec<AccountChange>) {
        let known = store.read(|state| {
            let channel = state.channels.get(&id).filter(|channel| channel.kind == ChannelType::GroupDm)?;
            Some(Known {
                name: state.channel_title(channel),
                icon: channel
                    .icon
                    .as_deref()
                    .map(|hash| kc_http::cdn::channel_icon(channel.id, hash, 128)),
            })
        });
        // Not a group (or already gone from the store: closed here).
        let Some(known) = known else {
            return;
        };
        changes.push(AccountChange::Changed);
        if was_expected(account, id) || !self.reported_groups.insert(id) {
            return;
        }
        changes.push(removed(RemovalKind::Group, id, known, now));
    }
}

fn removed(kind: RemovalKind, id: Snowflake, known: Known, at: u64) -> AccountChange {
    AccountChange::Removed(Removal {
        kind,
        id: id.to_string(),
        name: known.name,
        icon: known.icon,
        at,
        while_closed: false,
    })
}

// -- on the GTK thread -------------------------------------------------

thread_local! {
    /// Each account's file, by user id, once read.
    static SAVED: RefCell<HashMap<Snowflake, Saved>> = RefCell::new(HashMap::new());
    /// READY's `auth_session_id_hash` per account: which login is this one.
    static AUTH_HASHES: RefCell<HashMap<AccountId, String>> = RefCell::new(HashMap::new());
    /// Accounts whose snapshot is due to be redone.
    static SNAPSHOT_QUEUED: RefCell<HashSet<AccountId>> = RefCell::new(HashSet::new());
}

/// How long after a change the snapshot is redone (changes come in runs).
const SNAPSHOT_DELAY: Duration = Duration::from_secs(3);

/// Reads or changes an account's file (loaded on first use); call
/// [`write_saved`] after a change.
pub(crate) fn with_saved<R>(user_id: Snowflake, change: impl FnOnce(&mut Saved) -> R) -> R {
    SAVED.with_borrow_mut(|all| change(all.entry(user_id).or_insert_with(|| load(user_id))))
}

pub(crate) fn write_saved(user_id: Snowflake) {
    SAVED.with_borrow(|all| {
        if let Some(saved) = all.get(&user_id) {
            save(user_id, saved);
        }
    });
}

/// The `id_hash` of this connection's own login, once READY named it.
pub(crate) fn auth_session_hash(account: AccountId) -> Option<String> {
    AUTH_HASHES.with_borrow(|hashes| hashes.get(&account).cloned())
}

pub(crate) fn set_auth_session_hash(account: AccountId, hash: String) {
    AUTH_HASHES.with_borrow_mut(|hashes| hashes.insert(account, hash));
}

impl AppState {
    /// One of the account features' gateway findings arrived.
    pub(crate) fn account_change(self: &Rc<Self>, account: AccountId, change: AccountChange) {
        match change {
            AccountChange::Ready { auth_session_id_hash } => {
                if let Some(hash) = auth_session_id_hash {
                    set_auth_session_hash(account, hash);
                }
                self.removals_after_login(account);
            }
            AccountChange::Removed(removal) => self.removed(account, removal),
            AccountChange::Changed => self.queue_snapshot(account),
            AccountChange::Joined { guild_id, name } => self.joined_server(account, guild_id, name),
            AccountChange::Sessions(kinds) => self.sessions_seen(account, &kinds),
        }
    }

    /// A signed-in account's user id (once READY is in) and store.
    pub(crate) fn account_owner(&self, account: AccountId) -> Option<(Snowflake, Store)> {
        let model = self.model.borrow();
        let session = model.sessions.get(&account)?;
        let user_id = session
            .store
            .read(|state| state.me.as_ref().map(|me| me.id))
            .or(session.account.user_id)?;
        Some((user_id, session.store.clone()))
    }

    /// The account's name as the account menu shows it.
    pub(crate) fn account_label(&self, account: AccountId) -> String {
        self.model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| session.account.display_name().to_owned())
            .unwrap_or_default()
    }

    /// More than one account is signed in: notices say which.
    pub(crate) fn several_accounts(&self) -> bool {
        self.model.borrow().sessions.len() > 1
    }

    /// Redoes the account's snapshot a moment from now (once for a run of
    /// changes), so what it had stays known for the next login.
    fn queue_snapshot(self: &Rc<Self>, account: AccountId) {
        if !SNAPSHOT_QUEUED.with_borrow_mut(|queued| queued.insert(account)) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(SNAPSHOT_DELAY, move || {
            SNAPSHOT_QUEUED.with_borrow_mut(|queued| queued.remove(&account));
            if let Some(app) = app.upgrade() {
                app.retake_snapshot(account);
            }
        });
    }

    fn retake_snapshot(&self, account: AccountId) {
        let Some((user_id, store)) = self.account_owner(account) else {
            return;
        };
        let mut now = store.read(Snapshot::of);
        let changed = with_saved(user_id, |saved| {
            // Not before this login's READY was compared with it.
            let Some(old) = &saved.snapshot else {
                return false;
            };
            now.keep_names(old);
            if now.is_empty() || &now == old {
                return false;
            }
            saved.snapshot = Some(now);
            true
        });
        if changed {
            write_saved(user_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000_000;

    fn ready_store() -> (Store, Watch) {
        let store = Store::new();
        let ready = json!({
            "user": {"id": "1", "username": "me"},
            "users": [{"id": "2", "username": "ada", "global_name": "Ada"},
                      {"id": "3", "username": "grace"}],
            "guilds": [{"id": "500", "name": "Old Server", "joined_at": "2024-01-01T00:00:00+00:00",
                        "roles": [], "channels": []},
                       {"id": "501", "unavailable": true}],
            "private_channels": [{"id": "900", "type": 3, "name": "Pals", "recipient_ids": ["2", "3"]}],
            "relationships": [{"id": "2", "type": 1, "user_id": "2"},
                              {"id": "3", "type": 3, "user_id": "3"}],
            "auth_session_id_hash": "mine",
            "sessions": [{"session_id": "all", "client_info": {"client": "unknown", "os": "unknown"}},
                         {"session_id": "a", "client_info": {"client": "web", "os": "linux"}},
                         {"session_id": "b", "client_info": {"client": "mobile", "os": "android"}},
                         {"session_id": "h:x", "client_info": {"client": "unknown", "os": "windows"}}]
        });
        let mut watch = Watch::default();
        let changes = watch.observe(1, "READY", &ready, &store, NOW);
        assert_eq!(
            changes[0],
            AccountChange::Ready { auth_session_id_hash: Some("mine".to_owned()) }
        );
        assert_eq!(
            changes[1],
            AccountChange::Sessions(vec![
                DeviceKind { os: "android".into(), client: "mobile".into() },
                DeviceKind { os: "linux".into(), client: "web".into() },
            ])
        );
        store.apply("READY", &ready);
        (store, watch)
    }

    fn removals(changes: &[AccountChange]) -> Vec<(RemovalKind, String)> {
        changes
            .iter()
            .filter_map(|change| match change {
                AccountChange::Removed(removal) => Some((removal.kind, removal.name.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_friend_removing_you_is_noticed_but_not_a_request_or_your_own_removal() {
        let (store, mut watch) = ready_store();
        let changes = watch.observe(1, "RELATIONSHIP_REMOVE", &json!({"id": "2", "type": 1}), &store, NOW);
        assert_eq!(removals(&changes), [(RemovalKind::Friend, "Ada".to_owned())]);
        // An incoming request withdrawn.
        let changes = watch.observe(1, "RELATIONSHIP_REMOVE", &json!({"id": "3", "type": 3}), &store, NOW);
        assert!(removals(&changes).is_empty());
        // Removed from here.
        expect_removal(7, Snowflake::new(2));
        let changes = watch.observe(7, "RELATIONSHIP_REMOVE", &json!({"id": "2", "type": 1}), &store, NOW);
        assert!(removals(&changes).is_empty());
    }

    #[test]
    fn servers_gone_for_good_are_noticed_but_not_outages_or_leaving() {
        let (store, mut watch) = ready_store();
        let changes = watch.observe(1, "GUILD_DELETE", &json!({"id": "500", "unavailable": true}), &store, NOW);
        assert!(changes.is_empty());
        let changes = watch.observe(1, "GUILD_DELETE", &json!({"id": "500"}), &store, NOW);
        assert_eq!(removals(&changes), [(RemovalKind::Server, "Old Server".to_owned())]);
        expect_removal(8, Snowflake::new(500));
        let changes = watch.observe(8, "GUILD_DELETE", &json!({"id": "500"}), &store, NOW);
        assert!(removals(&changes).is_empty());
    }

    #[test]
    fn being_taken_out_of_a_group_is_reported_once() {
        let (store, mut watch) = ready_store();
        let changes = watch.observe(
            1,
            "CHANNEL_RECIPIENT_REMOVE",
            &json!({"channel_id": "900", "user": {"id": "1", "username": "me"}}),
            &store,
            NOW,
        );
        assert_eq!(removals(&changes), [(RemovalKind::Group, "Pals".to_owned())]);
        let changes = watch.observe(1, "CHANNEL_DELETE", &json!({"id": "900", "type": 3}), &store, NOW);
        assert!(removals(&changes).is_empty());
        // Someone else leaving is not you being removed.
        let (store, mut watch) = ready_store();
        let changes = watch.observe(
            1,
            "CHANNEL_RECIPIENT_REMOVE",
            &json!({"channel_id": "900", "user": {"id": "3", "username": "grace"}}),
            &store,
            NOW,
        );
        assert!(removals(&changes).is_empty());
    }

    #[test]
    fn joining_is_a_new_server_joined_just_now_that_is_not_yours() {
        let (store, mut watch) = ready_store();
        let joined_now = format!("{}+00:00", kc_state::time::millis_to_iso(NOW - 5_000));
        let joined = |watch: &mut Watch, id: &str, owner: &str, joined_at: &str| {
            watch
                .observe(1, "GUILD_CREATE", &json!({"id": id, "name": "New", "owner_id": owner, "joined_at": joined_at}), &store, NOW)
                .into_iter()
                .any(|change| matches!(change, AccountChange::Joined { .. }))
        };
        assert!(joined(&mut watch, "600", "9", &joined_now));
        // The same server again, an unavailable one coming back, one made
        // by the account, one joined long ago.
        assert!(!joined(&mut watch, "600", "9", &joined_now));
        assert!(!joined(&mut watch, "501", "9", &joined_now));
        assert!(!joined(&mut watch, "601", "1", &joined_now));
        assert!(!joined(&mut watch, "602", "9", "2024-01-01T00:00:00+00:00"));
        // A server that went down mid-session and came back.
        watch.observe(1, "GUILD_DELETE", &json!({"id": "500", "unavailable": true}), &store, NOW);
        assert!(!joined(&mut watch, "500", "9", &joined_now));
    }

    #[test]
    fn whats_gone_while_closed_is_worked_out_from_the_snapshot() {
        let (store, _) = ready_store();
        let before = store.read(Snapshot::of);
        assert_eq!(before.friends.len(), 1);
        assert_eq!(before.groups.len(), 1);
        assert_eq!(before.guilds.len(), 2);
        // Ada unfriended, the group and the server gone, Grace now blocked
        // (she was a request: never a friend, nothing to say).
        let mut now = before.clone();
        now.friends.clear();
        now.groups.clear();
        now.guilds.remove("500");
        let gone = now.gone_since(&before, &HashSet::new(), NOW);
        let kinds: Vec<_> = gone.iter().map(|removal| (removal.kind, removal.name.as_str())).collect();
        assert_eq!(
            kinds,
            [(RemovalKind::Friend, "Ada"), (RemovalKind::Group, "Pals"), (RemovalKind::Server, "Old Server")]
        );
        assert!(gone.iter().all(|removal| removal.while_closed));
        // A friend you blocked yourself is not someone who removed you.
        let related = HashSet::from(["2".to_owned()]);
        assert!(now.gone_since(&before, &related, NOW).iter().all(|removal| removal.kind != RemovalKind::Friend));
        // An unavailable server keeps its last name.
        let mut unnamed = before.clone();
        unnamed.guilds.insert("500".to_owned(), Known::default());
        unnamed.keep_names(&before);
        assert_eq!(unnamed.guilds["500"].name, "Old Server");
    }

    #[test]
    fn the_removal_list_is_capped() {
        let mut saved = Saved::default();
        let removal = Removal {
            kind: RemovalKind::Server,
            id: "1".into(),
            name: "x".into(),
            icon: None,
            at: 0,
            while_closed: false,
        };
        saved.add_removals(std::iter::repeat_n(removal, KEEP_REMOVALS + 5));
        assert_eq!(saved.removals.len(), KEEP_REMOVALS);
    }
}
