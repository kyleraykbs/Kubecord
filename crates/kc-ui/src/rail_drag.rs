//! Drag and drop in the server rail, as the web client does it: a server
//! dropped above or below another (or a folder) moves there; dropped onto a
//! server it makes a folder of the two; dropped onto a folder it joins it.
//! A folder moves among the servers and folders but never into another
//! folder, and an emptied folder goes away.
//!
//! A drop saves the whole list to Discord (the `guild_folders` setting,
//! one PATCH) and shows it at once; a failed save puts the old list back.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_state::{GuildEntry, GuildFolder};

use crate::shell::AppState;

/// What a dragged rail item carries.
const GUILD_DRAG: &str = "kc-rail-guild:";
const FOLDER_DRAG: &str = "kc-rail-folder:";

/// One thing in the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RailItem {
    Guild(Snowflake),
    Folder(i64),
}

impl RailItem {
    fn payload(self) -> String {
        match self {
            Self::Guild(id) => format!("{GUILD_DRAG}{id}"),
            Self::Folder(id) => format!("{FOLDER_DRAG}{id}"),
        }
    }

    fn parse(value: &glib::Value) -> Option<Self> {
        let text = value.get::<String>().ok()?;
        if let Some(id) = text.strip_prefix(GUILD_DRAG) {
            return id.parse().ok().map(Self::Guild);
        }
        text.strip_prefix(FOLDER_DRAG)?.parse().ok().map(Self::Folder)
    }
}

/// Where a dragged item lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RailDrop {
    Before(RailItem),
    After(RailItem),
    /// Onto a server (the two become a new folder) or a folder (joins it,
    /// last).
    Join(RailItem),
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Guild(Snowflake),
    Folder {
        id: i64,
        name: Option<String>,
        color: Option<u32>,
        guilds: Vec<Snowflake>,
    },
}

fn nodes(entries: &[GuildEntry]) -> Vec<Node> {
    entries
        .iter()
        .map(|entry| match entry {
            GuildEntry::Guild(id) => Node::Guild(*id),
            GuildEntry::Folder { id, name, color, guild_ids } => Node::Folder {
                id: *id,
                name: name.clone(),
                color: *color,
                guilds: guild_ids.clone(),
            },
        })
        .collect()
}

/// The folder a server is in, if any.
fn folder_of(entries: &[GuildEntry], guild: Snowflake) -> Option<i64> {
    entries.iter().find_map(|entry| match entry {
        GuildEntry::Folder { id, guild_ids, .. } if guild_ids.contains(&guild) => Some(*id),
        _ => None,
    })
}

/// What dropping `dragged` on `target` at `fraction` of its height (0 top,
/// 1 bottom) does. `None` where it cannot go.
pub(crate) fn drop_for(
    entries: &[GuildEntry],
    dragged: RailItem,
    target: RailItem,
    fraction: f64,
    open: bool,
) -> Option<RailDrop> {
    if dragged == target {
        return None;
    }
    let upper = fraction < 0.5;
    let half = |item| if upper { RailDrop::Before(item) } else { RailDrop::After(item) };
    let thirds = |item| {
        if fraction < 0.25 {
            RailDrop::Before(item)
        } else if fraction > 0.75 {
            RailDrop::After(item)
        } else {
            RailDrop::Join(item)
        }
    };
    match (dragged, target) {
        // A folder moves among the top-level items only.
        (RailItem::Folder(_), RailItem::Guild(guild)) if folder_of(entries, guild).is_some() => None,
        (RailItem::Folder(_), _) => Some(half(target)),
        // Inside a folder: above or below.
        (RailItem::Guild(_), RailItem::Guild(guild)) if folder_of(entries, guild).is_some() => {
            Some(half(target))
        }
        // An open folder's header: above it, or into it (first, as its
        // servers show under the header).
        (RailItem::Guild(_), RailItem::Folder(folder)) if open => {
            if fraction < 0.35 {
                return Some(RailDrop::Before(target));
            }
            let first = entries.iter().find_map(|entry| match entry {
                GuildEntry::Folder { id, guild_ids, .. } if *id == folder => guild_ids.first().copied(),
                _ => None,
            });
            Some(match first {
                Some(first) if RailItem::Guild(first) != dragged => RailDrop::Before(RailItem::Guild(first)),
                _ => RailDrop::Join(target),
            })
        }
        (RailItem::Guild(_), _) => Some(thirds(target)),
    }
}

/// The rail after `dragged` is dropped at `drop`, as the `guild_folders`
/// setting saves it, or `None` when nothing would change (or it cannot go
/// there). `new_folder` is the id for a folder the drop makes.
pub(crate) fn plan_rail_move(
    entries: &[GuildEntry],
    dragged: RailItem,
    drop: RailDrop,
    new_folder: i64,
) -> Option<Vec<GuildFolder>> {
    let before = nodes(entries);
    let mut list = before.clone();

    // Take the dragged item out.
    let moving = match dragged {
        RailItem::Guild(guild) => {
            if let Some(index) = list.iter().position(|node| *node == Node::Guild(guild)) {
                list.remove(index);
            } else {
                let folder = list.iter_mut().find_map(|node| match node {
                    Node::Folder { guilds, .. } if guilds.contains(&guild) => Some(guilds),
                    _ => None,
                })?;
                folder.retain(|id| *id != guild);
            }
            Node::Guild(guild)
        }
        RailItem::Folder(folder) => {
            let index = list
                .iter()
                .position(|node| matches!(node, Node::Folder { id, .. } if *id == folder))?;
            list.remove(index)
        }
    };

    let top_level = |list: &[Node], item: RailItem| {
        list.iter().position(|node| match (node, item) {
            (Node::Guild(id), RailItem::Guild(guild)) => *id == guild,
            (Node::Folder { id, .. }, RailItem::Folder(folder)) => *id == folder,
            _ => false,
        })
    };
    match drop {
        RailDrop::Before(target) | RailDrop::After(target) => {
            let after = usize::from(matches!(drop, RailDrop::After(_)));
            if let Some(index) = top_level(&list, target) {
                list.insert(index + after, moving);
            } else {
                // A server inside a folder: the dragged server goes beside
                // it; a folder cannot.
                let (RailItem::Guild(target), Node::Guild(guild)) = (target, &moving) else {
                    return None;
                };
                let guilds = list.iter_mut().find_map(|node| match node {
                    Node::Folder { guilds, .. } if guilds.contains(&target) => Some(guilds),
                    _ => None,
                })?;
                let index = guilds.iter().position(|id| *id == target)?;
                guilds.insert(index + after, *guild);
            }
        }
        RailDrop::Join(target) => {
            let Node::Guild(guild) = moving else {
                return None;
            };
            let index = top_level(&list, target)?;
            match &mut list[index] {
                Node::Guild(other) => {
                    let other = *other;
                    list[index] = Node::Folder {
                        id: new_folder,
                        name: None,
                        color: None,
                        guilds: vec![other, guild],
                    };
                }
                Node::Folder { guilds, .. } => guilds.push(guild),
            }
        }
    }

    list.retain(|node| !matches!(node, Node::Folder { guilds, .. } if guilds.is_empty()));
    if list == before {
        return None;
    }
    Some(
        list.into_iter()
            .map(|node| match node {
                Node::Guild(id) => GuildFolder {
                    guild_ids: vec![id],
                    ..GuildFolder::default()
                },
                Node::Folder { id, name, color, guilds } => GuildFolder {
                    id: Some(id),
                    name,
                    color,
                    guild_ids: guilds,
                },
            })
            .collect(),
    )
}

/// The rail as the `guild_folders` setting saves it, unchanged.
pub(crate) fn as_saved(entries: &[GuildEntry]) -> Vec<GuildFolder> {
    nodes(entries)
        .into_iter()
        .map(|node| match node {
            Node::Guild(id) => GuildFolder {
                guild_ids: vec![id],
                ..GuildFolder::default()
            },
            Node::Folder { id, name, color, guilds } => GuildFolder {
                id: Some(id),
                name,
                color,
                guild_ids: guilds,
            },
        })
        .collect()
}

/// A folder id no folder has, as the web client picks one (a random 32-bit
/// number).
fn fresh_folder_id(entries: &[GuildEntry]) -> i64 {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(glib::monotonic_time() as u64);
        let id = i64::from(hasher.finish() as u32);
        let taken = entries
            .iter()
            .any(|entry| matches!(entry, GuildEntry::Folder { id: used, .. } if *used == id));
        if id != 0 && !taken {
            return id;
        }
    }
}

fn clear_marks(widget: &gtk::Widget) {
    for class in ["kc-drop-above", "kc-drop-below", "kc-drop-into"] {
        widget.remove_css_class(class);
    }
}

fn fraction(drop: &gtk::DropTarget, y: f64) -> f64 {
    drop.widget()
        .map(|widget| y / f64::from(widget.height().max(1)))
        .unwrap_or(0.5)
}

impl AppState {
    fn rail_entries(&self) -> Vec<GuildEntry> {
        self.with_session(|session| session.store.read(|state| state.guild_entries()))
            .unwrap_or_default()
    }

    /// Lets a rail button be dragged; `card` is what the pointer carries.
    pub(crate) fn attach_rail_drag(
        self: &Rc<Self>,
        button: &gtk::Button,
        item: RailItem,
        card: impl Fn() -> gtk::Widget + 'static,
    ) {
        let source = gtk::DragSource::new();
        source.set_actions(gtk::gdk::DragAction::MOVE);
        source.connect_prepare(move |_, _, _| {
            Some(gtk::gdk::ContentProvider::for_value(&item.payload().to_value()))
        });
        source.connect_drag_begin(move |source, drag| {
            // The press before it opens nothing then.
            tracing::info!("dragged on the rail");
            crate::wobble::carry(source, drag, &card());
            if let Some(widget) = source.widget() {
                widget.add_css_class("kc-dragging");
            }
        });
        source.connect_drag_end(|source, _, _| {
            if let Some(widget) = source.widget() {
                widget.remove_css_class("kc-dragging");
            }
        });
        button.add_controller(source);
    }

    /// Takes drops on a rail slot showing `target` (`open`: an open
    /// folder's header).
    pub(crate) fn attach_rail_drop(self: &Rc<Self>, slot: &gtk::Overlay, target: RailItem, open: bool) {
        slot.add_css_class("kc-rail-slot");
        let drop = gtk::DropTarget::new(String::static_type(), gtk::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let app = self.clone();
        drop.connect_motion(move |drop, _, y| {
            let Some(widget) = drop.widget() else {
                return gtk::gdk::DragAction::empty();
            };
            clear_marks(&widget);
            let Some(dragged) = drop.value().as_ref().and_then(RailItem::parse) else {
                // Not loaded yet.
                return gtk::gdk::DragAction::MOVE;
            };
            match drop_for(&app.rail_entries(), dragged, target, fraction(drop, y), open) {
                Some(RailDrop::Before(item)) if item == target => widget.add_css_class("kc-drop-above"),
                // Before an open folder's first server: just under its header.
                Some(RailDrop::Before(_)) => widget.add_css_class("kc-drop-below"),
                Some(RailDrop::After(_)) => widget.add_css_class("kc-drop-below"),
                Some(RailDrop::Join(_)) => widget.add_css_class("kc-drop-into"),
                None => return gtk::gdk::DragAction::empty(),
            }
            gtk::gdk::DragAction::MOVE
        });
        drop.connect_leave(|drop| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
        });
        let app = self.clone();
        drop.connect_drop(move |drop, value, _, y| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
            let Some(dragged) = RailItem::parse(value) else {
                return false;
            };
            let entries = app.rail_entries();
            let Some(place) = drop_for(&entries, dragged, target, fraction(drop, y), open) else {
                return false;
            };
            let Some(mut folders) = plan_rail_move(&entries, dragged, place, fresh_folder_id(&entries)) else {
                return false;
            };
            let made = new_folder_of(&entries, &folders);
            // A server dropped onto another opens the folder they make.
            if let (RailDrop::Join(RailItem::Guild(_)), Some(id)) = (place, made) {
                app.with_session_mut(|session| {
                    session.open_folders.insert(id);
                });
            }
            // Sorting by use: where it lands pins or unpins it, and the
            // unpinned part stays sorted.
            if app.auto_sort_servers() {
                let top_level = |item: RailItem| match item {
                    RailItem::Folder(_) => true,
                    RailItem::Guild(guild) => folder_of(&entries, guild).is_none(),
                };
                let pins = crate::server_sort::pins_after_drop(&app.server_pins(), &top_level, dragged, place, made);
                app.set_server_pins(&pins);
                folders = app.sorted_servers(&folders);
                if folders == as_saved(&entries) {
                    app.render_guilds();
                    return true;
                }
            }
            app.save_guild_folders(folders);
            true
        });
        slot.add_controller(drop);
    }

    /// Development aid (`rail-drag`): what a drag marks, against where the
    /// pointer is as the system says.
    pub(crate) fn say_rail_marks(&self) {
        let window = self.window.upcast_ref::<gtk::Widget>();
        let place = |widget: &gtk::Widget| widget.compute_bounds(window).map(|bounds| (f64::from(bounds.y()), f64::from(bounds.y() + bounds.height())));
        let all = crate::rail::descendants(window);
        let Some(surface) = self.window.surface() else { return };
        let Some(pointer) = surface.display().default_seat().and_then(|seat| seat.pointer()) else { return };
        let Some((x, y, _)) = surface.device_position(&pointer) else { return };
        let (off_x, off_y) = self.window.surface_transform();
        let (x, y) = (x - off_x, y - off_y);
        if !all.iter().any(|widget| widget.has_css_class("kc-dragging")) {
            let first = all.iter().find(|widget| widget.has_css_class("kc-rail-slot")).and_then(place);
            eprintln!("rail-drag: nothing dragged, the pointer at {x:.0},{y:.0}, the first server at {first:?}");
            return;
        }
        let marked = |widget: &&gtk::Widget| ["kc-drop-above", "kc-drop-into", "kc-drop-below"].iter().any(|class| widget.has_css_class(class));
        if !all.iter().any(|widget| marked(&widget)) {
            eprintln!("rail-drag: dragged, nothing marked, the pointer at {x:.0},{y:.0}");
        }
        for slot in all.iter().filter(|widget| widget.has_css_class("kc-rail-slot")) {
            let Some(mark) = ["kc-drop-above", "kc-drop-into", "kc-drop-below"].into_iter().find(|class| slot.has_css_class(class)) else { continue };
            let Some((top, bottom)) = place(slot) else { continue };
            let right = y >= top - 6.0 && y <= bottom + 6.0;
            eprintln!("rail-drag: {}{mark} at {top:.0}..{bottom:.0}, the pointer at {x:.0},{y:.0}", if right { "" } else { "FAULT " });
        }
    }

    /// Shows `folders` as the rail at once and saves it to Discord shortly
    /// after (a burst of drags or pins is one save).
    pub(crate) fn save_guild_folders(self: &Rc<Self>, folders: Vec<GuildFolder>) {
        self.queue_guild_folders(folders, true);
    }

    /// Shows `folders` as the rail at once and saves it when the quiet
    /// interval allows: for the order sorting by use changes on its own,
    /// which must not send a request each time it moves something.
    pub(crate) fn save_guild_folders_quietly(self: &Rc<Self>, folders: Vec<GuildFolder>) {
        self.queue_guild_folders(folders, false);
    }

    fn queue_guild_folders(self: &Rc<Self>, folders: Vec<GuildFolder>, soon: bool) {
        let Some((account, _, store)) = self.active() else {
            return;
        };
        store.write(|state| state.guild_folders = folders.clone());
        self.render_guilds();
        let delay = SAVE.with_borrow_mut(|queue| {
            queue.pending = Some((account, folders));
            if soon {
                if let Some(timer) = queue.timer.take() {
                    timer.remove();
                }
                Some(SAVE_SOON)
            } else if queue.timer.is_some() {
                // A save is already on its way; it takes this list.
                None
            } else {
                Some(queue.last.map_or(std::time::Duration::ZERO, |last| {
                    SAVE_QUIETLY_EVERY.saturating_sub(last.elapsed())
                }))
            }
        });
        if let Some(delay) = delay {
            let app = self.clone();
            let timer = glib::timeout_add_local_once(delay, move || app.flush_guild_folders());
            SAVE.with_borrow_mut(|queue| queue.timer = Some(timer));
        }
    }

    /// Sends the list waiting to be saved.
    fn flush_guild_folders(self: &Rc<Self>) {
        let pending = SAVE.with_borrow_mut(|queue| {
            queue.timer = None;
            queue.last = Some(std::time::Instant::now());
            queue.pending.take()
        });
        let Some((account, folders)) = pending else {
            return;
        };
        let Some((active, http, _)) = self.active() else {
            return;
        };
        if active != account {
            return;
        }
        self.spawn(async move { http.set_guild_folders(&folders).await }, |app, result| {
            if let Err(error) = result {
                app.report_failure("Could not save the server list", &error);
            }
        });
    }
}

/// How long after a drag or pin the list is saved (more within it join in).
const SAVE_SOON: std::time::Duration = std::time::Duration::from_millis(1500);
/// The least time between saves of an order sorting changed on its own.
const SAVE_QUIETLY_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

#[derive(Default)]
struct SaveQueue {
    pending: Option<(crate::session::AccountId, Vec<GuildFolder>)>,
    timer: Option<glib::SourceId>,
    last: Option<std::time::Instant>,
}

thread_local! {
    static SAVE: std::cell::RefCell<SaveQueue> = std::cell::RefCell::new(SaveQueue::default());
}

/// The id of a folder in `after` that `entries` did not have.
fn new_folder_of(entries: &[GuildEntry], after: &[GuildFolder]) -> Option<i64> {
    after.iter().filter(|folder| folder.is_folder()).find_map(|folder| {
        let id = folder.id?;
        let known = entries
            .iter()
            .any(|entry| matches!(entry, GuildEntry::Folder { id: old, .. } if *old == id));
        (!known).then_some(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(id: u64) -> GuildEntry {
        GuildEntry::Guild(Snowflake::new(id))
    }

    fn f(id: i64, guilds: &[u64]) -> GuildEntry {
        GuildEntry::Folder {
            id,
            name: Some("Games".into()),
            color: Some(0xff0000),
            guild_ids: guilds.iter().map(|id| Snowflake::new(*id)).collect(),
        }
    }

    fn guild(id: u64) -> RailItem {
        RailItem::Guild(Snowflake::new(id))
    }

    /// The saved list, written as the rail: `1` a server, `[7: 2 3]` a folder.
    fn shape(folders: &[GuildFolder]) -> String {
        folders
            .iter()
            .map(|folder| {
                let ids: Vec<String> = folder.guild_ids.iter().map(|id| id.to_string()).collect();
                match folder.id {
                    Some(id) => format!("[{id}: {}]", ids.join(" ")),
                    None => ids.join(" "),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn plan(entries: &[GuildEntry], dragged: RailItem, drop: RailDrop) -> Option<String> {
        plan_rail_move(entries, dragged, drop, 99).map(|folders| shape(&folders))
    }

    #[test]
    fn servers_move_above_and_below() {
        let rail = [g(1), g(2), g(3)];
        assert_eq!(plan(&rail, guild(3), RailDrop::Before(guild(1))).as_deref(), Some("3 1 2"));
        assert_eq!(plan(&rail, guild(1), RailDrop::After(guild(2))).as_deref(), Some("2 1 3"));
        // Where it already is: nothing to save.
        assert_eq!(plan(&rail, guild(1), RailDrop::Before(guild(2))), None);
    }

    #[test]
    fn a_server_dropped_on_another_makes_a_folder() {
        let rail = [g(1), g(2), g(3)];
        assert_eq!(plan(&rail, guild(3), RailDrop::Join(guild(1))).as_deref(), Some("[99: 1 3] 2"));
    }

    #[test]
    fn servers_join_and_leave_folders() {
        let rail = [g(1), f(7, &[2, 3])];
        assert_eq!(
            plan(&rail, guild(1), RailDrop::Join(RailItem::Folder(7))).as_deref(),
            Some("[7: 2 3 1]")
        );
        assert_eq!(plan(&rail, guild(1), RailDrop::Before(guild(3))).as_deref(), Some("[7: 2 1 3]"));
        assert_eq!(plan(&rail, guild(3), RailDrop::Before(guild(1))).as_deref(), Some("3 1 [7: 2]"));
        // The folder's name and colour stay.
        let kept = plan_rail_move(&rail, guild(3), RailDrop::Before(guild(1)), 99).unwrap();
        assert_eq!(kept[2].name.as_deref(), Some("Games"));
        assert_eq!(kept[2].color, Some(0xff0000));
    }

    #[test]
    fn an_emptied_folder_goes_away() {
        let rail = [g(1), f(7, &[2])];
        assert_eq!(plan(&rail, guild(2), RailDrop::Before(guild(1))).as_deref(), Some("2 1"));
    }

    #[test]
    fn folders_move_but_never_into_folders() {
        let rail = [g(1), f(7, &[2, 3]), f(8, &[4])];
        assert_eq!(
            plan(&rail, RailItem::Folder(8), RailDrop::Before(guild(1))).as_deref(),
            Some("[8: 4] 1 [7: 2 3]")
        );
        assert_eq!(plan(&rail, RailItem::Folder(8), RailDrop::Before(guild(2))), None);
        assert_eq!(plan(&rail, RailItem::Folder(8), RailDrop::Join(guild(1))), None);
        assert_eq!(drop_for(&rail, RailItem::Folder(8), guild(2), 0.1, false), None);
        assert_eq!(drop_for(&rail, RailItem::Folder(8), guild(1), 0.5, false), Some(RailDrop::After(guild(1))));
    }

    #[test]
    fn where_on_an_icon_decides_the_drop() {
        let rail = [g(1), g(2), f(7, &[3, 4])];
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.1, false), Some(RailDrop::Before(guild(2))));
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.5, false), Some(RailDrop::Join(guild(2))));
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.9, false), Some(RailDrop::After(guild(2))));
        // Inside a folder there is no joining, only above or below.
        assert_eq!(drop_for(&rail, guild(1), guild(3), 0.5, false), Some(RailDrop::After(guild(3))));
        // An open folder's header: below it means first inside it.
        assert_eq!(
            drop_for(&rail, guild(1), RailItem::Folder(7), 0.8, true),
            Some(RailDrop::Before(guild(3)))
        );
        assert_eq!(drop_for(&rail, guild(1), guild(1), 0.5, false), None);
    }
}
