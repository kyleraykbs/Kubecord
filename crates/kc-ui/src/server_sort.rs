//! Keeping the server list sorted by how often each server is used
//! (Settings → Server List → Keep Sorted by Use).
//!
//! A server's use is Discord's own record of the servers the account opens
//! on any client (`guild_and_channel_frecency`, fetched once a session) and
//! the servers opened here, scored the way Discord scores frecency: each
//! recent use weighs by its age, times how often it was used in all.
//!
//! Pinned items (servers or folders, pinned with the pin on their icon while
//! sorting is on) stay first, in the order they are dragged to; everything
//! else follows by score. A folder ranks by its most used server and keeps
//! its own order inside. The list re-sorts when the window loses focus (so
//! nothing moves under the pointer) and the order is saved to Discord as
//! the rail's drags are, but at most every few minutes
//! ([`AppState::save_guild_folders_quietly`]).
//!
//! Pins and the uses counted here are kept per account in
//! `server_sort.json` in the data folder.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use serde::{Deserialize, Serialize};

use kc_core::Snowflake;
use kc_state::GuildFolder;
use kc_state::settings_proto::FrecencyUse;

use crate::rail_drag::{RailDrop, RailItem};
use crate::shell::AppState;

const FILE: &str = "server_sort.json";
/// The recent uses kept per server (Discord keeps about as many).
const RECENT_KEPT: usize = 50;

#[derive(Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    accounts: HashMap<String, AccountRecord>,
}

#[derive(Default, Serialize, Deserialize)]
struct AccountRecord {
    /// `guild:<id>` and `folder:<id>`.
    #[serde(default)]
    pinned: Vec<String>,
    /// Servers opened here, by id.
    #[serde(default)]
    uses: HashMap<String, LocalUse>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct LocalUse {
    total: u32,
    /// Milliseconds since the epoch, oldest first.
    recent: Vec<u64>,
}

thread_local! {
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
    /// Discord's record, per account (by user id), once fetched this run.
    static DISCORD: RefCell<HashMap<Snowflake, HashMap<Snowflake, FrecencyUse>>> =
        RefCell::new(HashMap::new());
    /// Accounts whose record has been asked for this run.
    static ASKED: RefCell<HashSet<Snowflake>> = RefCell::new(HashSet::new());
}

fn path() -> Option<std::path::PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join(FILE))
}

fn with_record<R>(f: impl FnOnce(&mut Record) -> R) -> R {
    RECORD.with_borrow_mut(|slot| {
        let record = slot.get_or_insert_with(|| {
            path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        });
        f(record)
    })
}

fn save_record() {
    let Some(path) = path() else {
        return;
    };
    let text = RECORD.with_borrow(|record| record.as_ref().and_then(|record| serde_json::to_string(record).ok()));
    if let Some(text) = text {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(error) = std::fs::write(&path, text) {
            tracing::debug!(%error, "could not save the server sort record");
        }
    }
}

fn key(item: RailItem) -> String {
    match item {
        RailItem::Guild(id) => format!("guild:{id}"),
        RailItem::Folder(id) => format!("folder:{id}"),
    }
}

fn item_of(key: &str) -> Option<RailItem> {
    if let Some(id) = key.strip_prefix("guild:") {
        return id.parse().ok().map(RailItem::Guild);
    }
    key.strip_prefix("folder:")?.parse().ok().map(RailItem::Folder)
}

/// The servers pinned items stand for: a pinned server, and every server in
/// a pinned folder.
pub(crate) fn pinned_guilds(items: &[RailItem], folders: &[kc_state::GuildFolder]) -> HashSet<Snowflake> {
    let mut guilds = HashSet::new();
    for item in items {
        match item {
            RailItem::Guild(id) => {
                guilds.insert(*id);
            }
            RailItem::Folder(id) => {
                for folder in folders.iter().filter(|folder| folder.id == Some(*id)) {
                    guilds.extend(folder.guild_ids.iter().copied());
                }
            }
        }
    }
    guilds
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Discord's frecency: each recent use weighs by its age (100 within 3
/// days, 70 within 15, 50 within 30, 30 within 45, 10 within 80, then
/// nothing), and the average weight is multiplied by the uses in all.
pub(crate) fn frecency(total: u32, recent: &[u64], now_ms: u64) -> f64 {
    if recent.is_empty() {
        return 0.0;
    }
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let weight: f64 = recent
        .iter()
        .map(|at| match now_ms.saturating_sub(*at) / DAY {
            0..=3 => 100.0,
            4..=15 => 70.0,
            16..=30 => 50.0,
            31..=45 => 30.0,
            46..=80 => 10.0,
            _ => 0.0,
        })
        .sum();
    f64::from(total.max(recent.len() as u32)) * weight / recent.len() as f64
}

/// Scores close together rank the same, so two servers used about as much
/// do not swap places back and forth.
fn rank(score: f64) -> i64 {
    if score <= 0.0 { -1 } else { (score.ln() / 1.25f64.ln()).floor() as i64 }
}

/// The top-level items of a saved list, one per entry (a folder, or a lone
/// server; an id-less entry with several servers is split up).
fn split(list: &[GuildFolder]) -> Vec<GuildFolder> {
    list.iter()
        .flat_map(|entry| {
            if entry.is_folder() || entry.guild_ids.len() <= 1 {
                vec![entry.clone()]
            } else {
                entry
                    .guild_ids
                    .iter()
                    .map(|id| GuildFolder {
                        guild_ids: vec![*id],
                        ..GuildFolder::default()
                    })
                    .collect()
            }
        })
        .filter(|entry| !entry.guild_ids.is_empty())
        .collect()
}

fn item(entry: &GuildFolder) -> Option<RailItem> {
    if entry.is_folder() {
        entry.id.map(RailItem::Folder)
    } else {
        entry.guild_ids.first().copied().map(RailItem::Guild)
    }
}

/// The list sorted: pinned items first, as they are, then the rest by
/// score, most used first (a folder by its most used server), ties left in
/// their order.
pub(crate) fn auto_order(
    list: &[GuildFolder],
    pinned: &HashSet<RailItem>,
    score: &dyn Fn(Snowflake) -> f64,
) -> Vec<GuildFolder> {
    let (mut first, mut rest): (Vec<GuildFolder>, Vec<GuildFolder>) = split(list)
        .into_iter()
        .partition(|entry| item(entry).is_some_and(|item| pinned.contains(&item)));
    rest.sort_by_cached_key(|entry| {
        let best = entry.guild_ids.iter().map(|id| score(*id)).fold(0.0, f64::max);
        std::cmp::Reverse(rank(best))
    });
    first.append(&mut rest);
    first
}

/// The pins after `dragged` is dropped at `drop` with sorting on: put among
/// pinned items it is pinned, among the others unpinned; a folder made by
/// dropping onto a pinned server is pinned in its place.
pub(crate) fn pins_after_drop(
    pins: &HashSet<RailItem>,
    top_level: &dyn Fn(RailItem) -> bool,
    dragged: RailItem,
    drop: RailDrop,
    new_folder: Option<i64>,
) -> HashSet<RailItem> {
    let mut pins = pins.clone();
    match drop {
        RailDrop::Before(target) | RailDrop::After(target) => {
            if top_level(target) && pins.contains(&target) {
                pins.insert(dragged);
            } else {
                pins.remove(&dragged);
            }
        }
        RailDrop::Join(target) => {
            pins.remove(&dragged);
            if let (RailItem::Guild(_), Some(folder)) = (target, new_folder)
                && pins.remove(&target)
            {
                pins.insert(RailItem::Folder(folder));
            }
        }
    }
    pins
}

impl AppState {
    fn account_user(&self) -> Option<Snowflake> {
        self.with_session(|session| session.user.as_ref().map(|user| user.id))
            .flatten()
    }

    /// Whether the server list keeps itself sorted.
    pub(crate) fn auto_sort_servers(&self) -> bool {
        self.capture.borrow().auto_sort_servers
    }

    /// The pinned items of the account.
    pub(crate) fn server_pins(&self) -> HashSet<RailItem> {
        let Some(user) = self.account_user() else {
            return HashSet::new();
        };
        with_record(|record| {
            record
                .accounts
                .get(&user.to_string())
                .map(|account| account.pinned.iter().filter_map(|key| item_of(key)).collect())
                .unwrap_or_default()
        })
    }

    pub(crate) fn set_server_pins(&self, pins: &HashSet<RailItem>) {
        let Some(user) = self.account_user() else {
            return;
        };
        with_record(|record| {
            let account = record.accounts.entry(user.to_string()).or_default();
            let mut keys: Vec<String> = pins.iter().map(|item| key(*item)).collect();
            keys.sort();
            account.pinned = keys;
        });
        save_record();
        self.sync_logger_pins();
    }

    /// Tells the message logger every signed-in account's pinned servers
    /// (a pinned folder's servers included) and pinned DMs (while Pin DMs
    /// is on), for their longer keep times.
    pub(crate) fn sync_logger_pins(&self) {
        let pin_dms = self.capture.borrow().pin_dms;
        let model = self.model.borrow();
        for (account, session) in &model.sessions {
            let Some(user) = session.user.as_ref().map(|user| user.id) else {
                continue;
            };
            let items: Vec<RailItem> = with_record(|record| {
                record
                    .accounts
                    .get(&user.to_string())
                    .map(|account| account.pinned.iter().filter_map(|key| item_of(key)).collect())
                    .unwrap_or_default()
            });
            let servers = session.store.read(|state| pinned_guilds(&items, &state.guild_folders));
            let dms: HashSet<Snowflake> = if pin_dms {
                crate::dm_pins::pinned_dms_of(user).into_iter().collect()
            } else {
                HashSet::new()
            };
            // The people in those DMs (groups' members too), not yourself.
            let people = session.store.read(|state| {
                dms.iter()
                    .filter_map(|id| state.channels.get(id))
                    .flat_map(|channel| channel.recipients.iter().flatten().map(|person| person.id))
                    .filter(|id| *id != user)
                    .collect()
            });
            crate::logger::set_pins(*account, crate::logger::Pins { servers, dms, people });
        }
    }

    /// Pins or unpins an item, and puts the list in its new order.
    pub(crate) fn toggle_server_pin(self: &Rc<Self>, item: RailItem) {
        let mut pins = self.server_pins();
        if !pins.remove(&item) {
            pins.insert(item);
        }
        self.set_server_pins(&pins);
        self.sort_servers(true);
    }

    /// A server was opened here: one more use.
    pub(crate) fn note_server_opened(&self, guild: Snowflake) {
        let Some(user) = self.account_user() else {
            return;
        };
        with_record(|record| {
            let account = record.accounts.entry(user.to_string()).or_default();
            let used = account.uses.entry(guild.to_string()).or_default();
            used.total += 1;
            used.recent.push(now_ms());
            let extra = used.recent.len().saturating_sub(RECENT_KEPT);
            used.recent.drain(..extra);
        });
        save_record();
    }

    /// How much each server is used: Discord's record plus the uses here.
    fn server_scores(&self) -> impl Fn(Snowflake) -> f64 + use<> {
        let user = self.account_user();
        let local: HashMap<String, LocalUse> = user
            .and_then(|user| with_record(|record| record.accounts.get(&user.to_string()).map(|account| account.uses.clone())))
            .unwrap_or_default();
        let discord: HashMap<Snowflake, FrecencyUse> = user
            .and_then(|user| DISCORD.with_borrow(|known| known.get(&user).cloned()))
            .unwrap_or_default();
        let now = now_ms();
        move |guild| {
            let here = local.get(&guild.to_string());
            let there = discord.get(&guild);
            let total = here.map_or(0, |used| used.total) + there.map_or(0, |used| used.total);
            let mut recent: Vec<u64> = here
                .map(|used| used.recent.clone())
                .unwrap_or_default()
                .into_iter()
                .chain(there.map(|used| used.recent.clone()).unwrap_or_default())
                .collect();
            recent.sort_unstable();
            let extra = recent.len().saturating_sub(RECENT_KEPT * 2);
            recent.drain(..extra);
            frecency(total, &recent, now)
        }
    }

    /// The list as sorting would order it now. Pins count only while
    /// sorting is kept on.
    pub(crate) fn sorted_servers(&self, list: &[GuildFolder]) -> Vec<GuildFolder> {
        let pins = if self.auto_sort_servers() { self.server_pins() } else { HashSet::new() };
        auto_order(list, &pins, &self.server_scores())
    }

    /// Puts the server list in sorted order, if that changes it. `now`
    /// (something the person did: Sort Now, a pin) saves it at once; else
    /// it is saved when the quiet interval allows.
    pub(crate) fn sort_servers(self: &Rc<Self>, now: bool) {
        let entries = self
            .with_session(|session| session.store.read(|state| state.guild_entries()))
            .unwrap_or_default();
        if entries.is_empty() {
            return;
        }
        let current = crate::rail_drag::as_saved(&entries);
        let sorted = self.sorted_servers(&current);
        if split(&current) == sorted {
            // Unchanged; a pin still needs its icon redrawn.
            self.render_guilds();
            return;
        }
        if now {
            self.save_guild_folders(sorted);
        } else {
            self.save_guild_folders_quietly(sorted);
        }
    }

    /// Fetches Discord's record of the servers the account opens, once a
    /// run, and sorts with it.
    pub(crate) fn ensure_server_usage(self: &Rc<Self>) {
        if !self.auto_sort_servers() {
            return;
        }
        let Some(user) = self.account_user() else {
            return;
        };
        if !ASKED.with_borrow_mut(|asked| asked.insert(user)) {
            return;
        }
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.spawn(async move { http.guild_frecency().await }, move |app, result| match result {
            Ok(uses) => {
                DISCORD.with_borrow_mut(|known| known.insert(user, uses));
                app.sort_servers(false);
            }
            Err(error) => tracing::debug!(%error, "could not fetch how often servers are opened"),
        });
    }

    /// Sorting follows the window: when it loses focus (nothing then moves
    /// under the pointer), the list re-sorts.
    pub(crate) fn install_server_sort(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            if window.is_active() {
                return;
            }
            if let Some(app) = app.upgrade()
                && app.auto_sort_servers()
            {
                app.sort_servers(false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const NOW: u64 = 1000 * DAY;

    fn lone(id: u64) -> GuildFolder {
        GuildFolder {
            guild_ids: vec![Snowflake::new(id)],
            ..GuildFolder::default()
        }
    }

    fn folder(id: i64, guilds: &[u64]) -> GuildFolder {
        GuildFolder {
            id: Some(id),
            guild_ids: guilds.iter().map(|id| Snowflake::new(*id)).collect(),
            ..GuildFolder::default()
        }
    }

    fn ids(list: &[GuildFolder]) -> Vec<String> {
        list.iter()
            .map(|entry| match entry.id {
                Some(id) => format!("f{id}"),
                None => entry.guild_ids[0].to_string(),
            })
            .collect()
    }

    #[test]
    fn recent_uses_count_most() {
        assert_eq!(frecency(0, &[], NOW), 0.0);
        let fresh = frecency(3, &[NOW - DAY, NOW - DAY, NOW - DAY], NOW);
        let stale = frecency(3, &[NOW - 40 * DAY, NOW - 40 * DAY, NOW - 40 * DAY], NOW);
        assert_eq!(fresh, 300.0);
        assert!(stale < fresh);
        assert_eq!(frecency(3, &[NOW - 100 * DAY], NOW), 0.0);
    }

    #[test]
    fn pinned_first_then_most_used() {
        let list = [lone(1), lone(2), folder(7, &[3, 4]), lone(5)];
        let scores: HashMap<u64, f64> = [(2, 50.0), (4, 900.0), (5, 300.0)].into();
        let score = |id: Snowflake| scores.get(&id.get()).copied().unwrap_or(0.0);
        let pins = HashSet::from([RailItem::Guild(Snowflake::new(1))]);
        assert_eq!(ids(&auto_order(&list, &pins, &score)), ["1", "f7", "5", "2"]);
        // Nothing pinned: the folder (by its server 4) leads.
        assert_eq!(ids(&auto_order(&list, &HashSet::new(), &score)), ["f7", "5", "2", "1"]);
    }

    #[test]
    fn near_scores_keep_their_order() {
        let list = [lone(1), lone(2)];
        let score = |id: Snowflake| if id.get() == 1 { 100.0 } else { 105.0 };
        assert_eq!(ids(&auto_order(&list, &HashSet::new(), &score)), ["1", "2"]);
    }

    #[test]
    fn drops_pin_and_unpin() {
        let g = |id: u64| RailItem::Guild(Snowflake::new(id));
        let pins = HashSet::from([g(1)]);
        let top = |_: RailItem| true;
        // Next to a pinned server: pinned.
        assert!(pins_after_drop(&pins, &top, g(3), RailDrop::After(g(1)), None).contains(&g(3)));
        // Next to an unpinned one: unpinned.
        assert!(!pins_after_drop(&pins, &top, g(1), RailDrop::Before(g(2)), None).contains(&g(1)));
        // A folder made on a pinned server is pinned in its place.
        let made = pins_after_drop(&pins, &top, g(3), RailDrop::Join(g(1)), Some(9));
        assert_eq!(made, HashSet::from([RailItem::Folder(9)]));
    }
}

#[cfg(test)]
mod logger_pin_tests {
    use super::*;

    #[test]
    fn a_pinned_folder_stands_for_its_servers() {
        let folders: Vec<kc_state::GuildFolder> = serde_json::from_value(serde_json::json!([
            {"id": 7, "name": "Friends", "guild_ids": ["10", "11"]},
            {"guild_ids": ["12"]},
            {"id": 8, "guild_ids": ["13"]}
        ]))
        .unwrap();
        let items = [RailItem::Folder(7), RailItem::Guild(Snowflake::new(12))];
        let guilds = pinned_guilds(&items, &folders);
        let mut ids: Vec<u64> = guilds.iter().map(|id| id.get()).collect();
        ids.sort();
        assert_eq!(ids, [10, 11, 12]);
    }
}
