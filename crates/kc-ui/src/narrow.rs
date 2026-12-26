//! A window too narrow for everything at once, as a tiling window manager
//! makes it. The servers, the channels, a chat and its buttons need 780 to
//! 880 pixels: narrower, the window was cut off at its edge. Now the lists
//! step aside there: either they show or what is open does, as on a phone.
//! Opening something shows it; a button in its header (and F9) goes back.
//! Narrower still, the member list and the search results lie over the chat
//! instead of beside it, and the search box is a button until it is used: a
//! DM's name was cut to "…" beside it.

use std::cell::Cell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::BreakpointBinExt;

use crate::shell::AppState;
use crate::widgets::{first_icon, icon_button};

/// Narrower than this, the lists step aside: where the window's smallest
/// size was, with the search results open.
const LISTS_BESIDE: f64 = 880.0;
/// Narrower than this, the member list lies over the chat.
const MEMBERS_BESIDE: f64 = 640.0;
/// The title bar over all this, at most.
const TITLE_BAR: i32 = 60;
/// The search box beside a DM's many buttons.
const SEARCH_WIDTH: i32 = 180;
const SEARCH_WIDTH_NARROW: i32 = 60;

#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    /// Room for both.
    Beside,
    Lists,
    Open,
}

pub(crate) struct Panes {
    /// Watches its own width: in the interface's pixels, whatever its size.
    pub bin: adw::BreakpointBin,
    /// In the open chat's header: to the lists.
    pub to_lists: gtk::Button,
    /// In the channels' header: back to what is open.
    pub to_open: gtk::Button,
    lists: [gtk::Widget; 2],
    open: gtk::Widget,
    view: Cell<View>,
    /// The member list was hidden for want of room, not by the user.
    members_hidden: Cell<bool>,
    /// The side is being shown or hidden by us, not by a click beside it.
    ours: Cell<bool>,
}

impl Panes {
    pub(crate) fn new(body: &gtk::Box, rail: &gtk::ScrolledWindow, channels: &adw::ToolbarView, open: &adw::ToolbarView) -> Self {
        let bin = adw::BreakpointBin::new();
        bin.set_child(Some(body));
        let (width, height) = crate::window_size::SMALLEST;
        bin.set_size_request(width, height - TITLE_BAR);
        let to_lists = icon_button(
            first_icon(&["go-previous-symbolic", "sidebar-show-symbolic", "view-list-symbolic"]),
            "Channels (F9)",
        );
        let to_open = icon_button(first_icon(&["go-next-symbolic", "pan-end-symbolic"]), "Back to the Chat (F9)");
        to_lists.set_visible(false);
        to_open.set_visible(false);
        Self {
            bin,
            to_lists,
            to_open,
            lists: [rail.clone().upcast(), channels.clone().upcast()],
            open: open.clone().upcast(),
            view: Cell::new(View::Beside),
            members_hidden: Cell::new(false),
            ours: Cell::new(false),
        }
    }

    fn show(&self, view: View) {
        if self.view.replace(view) == view {
            return;
        }
        for list in &self.lists {
            list.set_visible(view != View::Open);
        }
        self.open.set_visible(view != View::Lists);
        self.to_lists.set_visible(view == View::Open);
        self.to_open.set_visible(view == View::Lists);
    }

    /// Runs `change`, which shows or hides the side by its own reasons.
    pub(crate) fn changing_side(&self, change: impl FnOnce()) {
        let before = self.ours.replace(true);
        change();
        self.ours.set(before);
    }
}

impl AppState {
    /// Something was opened: it shows, where the lists cover it.
    pub(crate) fn show_opened(&self) {
        if self.panes.view.get() == View::Lists {
            self.panes.show(View::Open);
        }
    }

    /// Runs `change`, which opens something only for want of a choice (a
    /// server's last channel): the lists stay if they show.
    pub(crate) fn keeping_lists(&self, change: impl FnOnce()) {
        let before = self.panes.view.get();
        change();
        if before == View::Lists && self.panes.view.get() == View::Open {
            self.panes.show(before);
        }
    }

    /// Whether the search box may show: always, but in the narrowest window
    /// only while something is searched.
    pub(crate) fn room_for_search(&self) -> bool {
        !self.split.is_collapsed() || self.search_open() || !self.search_entry.text().is_empty()
    }

    /// Hides the search box where it is in the way, and shows it again.
    pub(crate) fn fit_search_entry(&self) {
        // Its button shows wherever there is something to search.
        let show = self.search_button.is_visible() && self.room_for_search();
        if self.search_entry.is_visible() == show {
            return;
        }
        let focused = self.search_entry.focus_child().is_some();
        self.search_entry.set_visible(show);
        if focused && !show {
            self.composer.grab_focus();
        }
    }

    /// The keyboard to the search box, from wherever it is.
    pub(crate) fn focus_search(&self) {
        self.show_opened();
        self.search_entry.set_visible(true);
        self.search_entry.grab_focus();
    }

    /// F9 and the two buttons. Whether there was anything to switch.
    pub(crate) fn switch_panes(&self) -> bool {
        match self.panes.view.get() {
            View::Beside => return false,
            View::Open => self.panes.show(View::Lists),
            View::Lists => self.panes.show(View::Open),
        }
        // The keyboard goes along: what had it is hidden.
        if self.panes.view.get() == View::Lists {
            self.channel_box.child_focus(gtk::DirectionType::TabForward);
        } else {
            self.composer.grab_focus();
        }
        true
    }

    pub(crate) fn connect_panes(self: &Rc<Self>) {
        for button in [&self.panes.to_lists, &self.panes.to_open] {
            let app = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(app) = app.upgrade() {
                    app.switch_panes();
                }
            });
        }
        // The last one that holds is in force.
        let below = |width| {
            adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                width,
                adw::LengthUnit::Px,
            ))
        };
        let (narrow, small) = (below(LISTS_BESIDE), below(MEMBERS_BESIDE));
        self.panes.bin.add_breakpoint(narrow);
        self.panes.bin.add_breakpoint(small.clone());
        let app = Rc::downgrade(self);
        self.panes.bin.connect_current_breakpoint_notify(move |_| {
            // Said in the middle of laying the window out: done right after.
            let (app, small) = (app.clone(), small.clone());
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                if let Some(app) = app.upgrade() {
                    let now = app.panes.bin.current_breakpoint();
                    app.fit_panes(now.is_some(), now.as_ref() == Some(&small));
                }
                glib::ControlFlow::Break
            });
        });

        // Over the chat, a click beside the side closes it: for good, not
        // until the next member comes online.
        let app = Rc::downgrade(self);
        self.split.connect_show_sidebar_notify(move |split| {
            let Some(app) = app.upgrade() else { return };
            if split.shows_sidebar() || !split.is_collapsed() || app.panes.ours.get() {
                return;
            }
            if app.search_open() {
                app.close_search();
            } else {
                app.members_toggle.set_active(false);
            }
        });
    }

    /// Lays the lists, the chat and its side out for the room there is.
    fn fit_panes(self: &Rc<Self>, narrow: bool, small: bool) {
        let panes = &self.panes;
        let showing = panes.view.get();
        match (narrow, showing) {
            (true, View::Beside) => panes.show(View::Open),
            (false, View::Lists | View::Open) => panes.show(View::Beside),
            _ => {}
        }
        self.search_entry.set_width_request(if narrow { SEARCH_WIDTH_NARROW } else { SEARCH_WIDTH });
        // It took room its channel's name needed.
        self.channel_topic_label.set_visible(!small);
        panes.changing_side(|| self.split.set_collapsed(small));
        self.fit_search_entry();
        if small && self.members_toggle.is_active() {
            panes.members_hidden.set(true);
            self.members_toggle.set_active(false);
        } else if !small && panes.members_hidden.replace(false) {
            self.members_toggle.set_active(true);
        }
    }
}

/// Demo `narrow`: the window made narrower and wider, in a channel and a DM,
/// with members and search results. Prints FAULT for what is wrong, then PASS
/// or FAIL.
impl AppState {
    pub(crate) fn demo_narrow(self: &Rc<Self>, store: &kc_state::Store, channel: u64, dm: u64) {
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let faults = Cell::new(0);
            // A busy machine takes its time over a frame: wait for it.
            async fn expect(faults: &Cell<u32>, what: &str, holds: impl Fn() -> bool) {
                for _ in 0..60 {
                    if holds() {
                        break;
                    }
                    glib::timeout_future(std::time::Duration::from_millis(100)).await;
                }
                let holds = holds();
                eprintln!("narrow: {}{what}", if holds { "" } else { "FAULT not so: " });
                faults.set(faults.get() + u32::from(!holds));
            }
            let get = |id: u64| store.read(|state| state.channels.get(&kc_core::Snowflake::new(id)).cloned()).unwrap();
            let laid_out = || glib::timeout_future(std::time::Duration::from_millis(700));
            let measured = std::cell::RefCell::new(String::new());
            // As wide as asked, and nothing wider in it than its room.
            let fits = |width: i32| {
                let title = app.channel_title_label.layout().is_ellipsized();
                // Where the icon theme lacks an icon, its button is a word, which
                // leaves the title less room.
                let words = [&app.pins_button, &app.share_button, &app.inbox_button].iter().any(|button| button.label().is_some())
                    || app.members_toggle.label().is_some();
                let end = app.inbox_button.compute_bounds(&app.window).map_or(0.0, |at| at.x() + at.width());
                measured.replace(format!("window {}, header to {end}, title cut {title}, words {words}", app.window.width()));
                if title && !words {
                    return false;
                }
                let room = app.window.width() as f32;
                let mut last: Option<gtk::Widget> = Some(app.inbox_button.clone().upcast());
                last = last.filter(|button| button.is_mapped());
                app.window.width() == width
                    && last.and_then(|button| button.compute_bounds(&app.window)).is_none_or(|at| at.x() + at.width() <= room)
            };
            let shows = |lists: bool, open: bool| {
                app.panes.lists.iter().all(|list| list.is_visible() == lists) && app.panes.open.is_visible() == open
            };
            let size = |width: i32| app.window.set_default_size(width, 700);

            app.open_channel(get(channel));
            size(1100);
            laid_out().await;
            let members = app.members_toggle.is_active();
            expect(&faults, "1100: the lists beside the chat", || shows(true, true) && fits(1100)).await;
            eprintln!("narrow: ({})", measured.borrow());
            expect(&faults, "1100: the members beside it too", || app.split.shows_sidebar() && members).await;
            size(800);
            laid_out().await;
            expect(&faults, "800: only the chat", || shows(false, true) && fits(800)).await;
            expect(&faults, "800: a button to the lists", || app.panes.to_lists.is_mapped()).await;
            app.panes.to_lists.emit_clicked();
            laid_out().await;
            expect(&faults, "800: the lists instead of the chat", || shows(true, false) && fits(800)).await;
            app.select_guild(get(channel).guild_id.unwrap());
            laid_out().await;
            expect(&faults, "a server chosen: the lists stay", || shows(true, false)).await;
            app.open_channel(get(dm));
            laid_out().await;
            expect(&faults, "a DM opened: it shows", || shows(false, true) && fits(800)).await;
            size(500);
            laid_out().await;
            expect(&faults, "500: the DM fits", || shows(false, true) && fits(500)).await;
            app.search_button.emit_clicked();
            laid_out().await;
            expect(&faults, "500: searching shows the box", || app.search_entry.is_mapped() && app.split.shows_sidebar()).await;
            app.close_search();
            laid_out().await;
            expect(&faults, "500: and closing it hides it", || !app.search_entry.is_visible() && fits(500)).await;
            app.open_channel(get(channel));
            laid_out().await;
            expect(&faults, "500: the chat without the members", || fits(500) && !app.split.shows_sidebar()).await;
            app.members_toggle.set_active(true);
            laid_out().await;
            expect(&faults, "500: the members over the chat", || app.split.shows_sidebar() && app.split.is_collapsed()).await;
            // What a click beside it does.
            app.split.set_show_sidebar(false);
            laid_out().await;
            app.render_members();
            expect(&faults, "500: closed, they stay closed", || !app.split.shows_sidebar() && !app.members_toggle.is_active()).await;
            size(1100);
            laid_out().await;
            expect(&faults, "1100 again: everything as before", || shows(true, true) && fits(1100) && app.split.shows_sidebar()).await;
            expect(&faults, "the channels as wide as set", || app.sidebar_paned.position() == app.capture.borrow().sidebar_width).await;
            eprintln!("narrow: {}", if faults.get() == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults.get() > 0));
        });
    }
}
