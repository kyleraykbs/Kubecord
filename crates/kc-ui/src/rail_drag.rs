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

pub(crate) use kc_app::server_order::{RailDrop, RailItem, as_saved};
use kc_app::server_order::{drop_for, folder_of, fresh_folder_id, new_folder_of, plan_rail_move};
use kc_state::{GuildEntry, GuildFolder};

use crate::shell::AppState;

/// What a dragged rail item carries.
const GUILD_DRAG: &str = "kc-rail-guild:";
const FOLDER_DRAG: &str = "kc-rail-folder:";

fn payload(item: RailItem) -> String {
    match item {
        RailItem::Guild(id) => format!("{GUILD_DRAG}{id}"),
        RailItem::Folder(id) => format!("{FOLDER_DRAG}{id}"),
    }
}

fn parse(value: &glib::Value) -> Option<RailItem> {
    let text = value.get::<String>().ok()?;
    if let Some(id) = text.strip_prefix(GUILD_DRAG) {
        return id.parse().ok().map(RailItem::Guild);
    }
    text.strip_prefix(FOLDER_DRAG)?.parse().ok().map(RailItem::Folder)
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
            Some(gtk::gdk::ContentProvider::for_value(&payload(item).to_value()))
        });
        source.connect_drag_begin(move |source, drag| {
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
            let Some(dragged) = drop.value().as_ref().and_then(parse) else {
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
            let Some(dragged) = parse(value) else {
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
