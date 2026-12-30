//! Menus and dialogs let go of what is in them once closed.
//!
//! A button in a menu closes it, so its handler holds the menu, which holds
//! the button: neither is ever freed. Every menu, profile and Settings opened
//! stayed in memory that way (0.3 to 5 MB each); Kyle's Kubecord grew from 120
//! to 490 MB in 30 hours, most of it moved to swap, from where the window had
//! to wait for it. Rather than ask every handler to hold its menu weakly, a
//! closed one that is in no window any more is emptied ([`install`],
//! [`popover_shown`]). One that is opened again has to say so ([`keep`]).
//!
//! Demo `leaks` opens and closes what is opened all day and counts the widgets
//! left over, in no window and still in memory: FAULT for each part that
//! leaves more than a few, then PASS or FAIL.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;

use crate::shell::AppState;

const KEPT: &str = "kc-kept";

/// `popover` is taken out of the window when closed, and shown again later
/// with what is in it.
pub(crate) fn keep(popover: &gtk::Popover) {
    popover.add_css_class(KEPT);
}

/// Called as a popover is shown, by its class.
pub(crate) fn popover_shown(popover: &gtk::Popover) {
    // One of GTK's own menus has a child that is not ours to take.
    if popover.is::<gtk::PopoverMenu>() || popover.has_css_class(KEPT) {
        return;
    }
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let own = handler.clone();
    let id = popover.connect_closed(move |popover| {
        if let Some(own) = own.take() {
            popover.disconnect(own);
        }
        let popover = popover.clone();
        // After the chosen item's action has run, and whoever takes the
        // popover out of the window when it closes.
        glib::idle_add_local_once(move || {
            if popover.parent().is_none() {
                popover.set_child(None::<&gtk::Widget>);
            }
        });
    });
    handler.replace(Some(id));
}

/// Has `button` open the menu `make` makes, each time anew: nobody sees one
/// made ahead, and one left in the button when that goes is never freed.
pub(crate) fn menu_when_opened(button: &gtk::MenuButton, make: impl Fn() -> Option<gtk::Popover> + 'static) {
    button.set_create_popup_func(move |button| {
        let Some(popover) = make() else { return };
        button.set_popover(Some(&popover));
        let button = button.downgrade();
        popover.connect_closed(move |popover| {
            let (button, popover) = (button.clone(), popover.clone());
            glib::idle_add_local_once(move || {
                if let Some(button) = button.upgrade().filter(|button| button.popover().as_ref() == Some(&popover)) {
                    button.set_popover(None::<&gtk::Popover>);
                }
                popover.set_child(None::<&gtk::Widget>);
            });
        });
    });
}

/// Watches the dialogs of every window, those to come too.
pub(crate) fn install() {
    fn watch_from(windows: &gtk::gio::ListModel, from: u32, count: u32) {
        for position in from..from + count {
            let window = windows.item(position);
            let dialogs = window.and_then(|window| {
                window
                    .downcast_ref::<adw::ApplicationWindow>()
                    .map(AdwApplicationWindowExt::dialogs)
                    .or_else(|| window.downcast_ref::<adw::Window>().map(AdwWindowExt::dialogs))
            });
            let Some(dialogs) = dialogs else { continue };
            dialogs.connect_items_changed(|dialogs, position, _, added| {
                for dialog in (position..position + added).filter_map(|at| dialogs.item(at).and_downcast::<adw::Dialog>()) {
                    // `closed` comes before it has faded out, with what is
                    // in it still on screen.
                    dialog.connect_parent_notify(|dialog| {
                        if dialog.parent().is_none() {
                            empty_dialog(dialog);
                        }
                    });
                }
            });
            // It lives as long as something holds it: its window, here.
            // SAFETY: only ever put here, and taken out by nobody.
            if let Some(window) = windows.item(position) {
                unsafe { window.set_data("kc-dialogs", dialogs) };
            }
        }
    }
    let windows = gtk::Window::toplevels();
    watch_from(&windows, 0, windows.n_items());
    windows.connect_items_changed(|windows, position, _, added| watch_from(windows, position, added));
    // The list has to live for its signal to come.
    std::mem::forget(windows);
}

/// On a dialog that is only out of the way and will be shown again: what is
/// in it stays. (A profile whose picture was looked at came back empty.)
pub(crate) const COMES_BACK: &str = "kc-comes-back";

fn empty_dialog(dialog: &adw::Dialog) {
    let dialog = dialog.clone();
    glib::idle_add_local_once(move || {
        if dialog.parent().is_some() || dialog.has_css_class(COMES_BACK) {
            return;
        }
        match dialog.downcast_ref::<adw::AlertDialog>() {
            Some(alert) => alert.set_extra_child(None::<&gtk::Widget>),
            None => dialog.set_child(None::<&gtk::Widget>),
        }
    });
}

/// How often each is done: what it leaves is told from what it keeps ready
/// for the next time.
const TIMES: usize = 6;

/// `KUBECORD_LEAKS=<times> <part>`: only the parts whose name holds that, so
/// often.
fn asked() -> (usize, String) {
    let asked = std::env::var("KUBECORD_LEAKS").unwrap_or_default();
    let (times, part) = asked.split_once(' ').unwrap_or((&asked, ""));
    (times.parse().unwrap_or(TIMES), part.to_owned())
}

fn within(widget: &gtk::Widget, all: &mut Vec<gtk::Widget>) {
    all.push(widget.clone());
    let mut child = widget.first_child();
    while let Some(next) = child {
        within(&next, all);
        child = next.next_sibling();
    }
}

/// How long until what was closed must be gone: closing fades, and rows are
/// let go a few at a time.
const GONE_WITHIN: Duration = Duration::from_millis(900);

impl AppState {
    fn all_widgets(&self) -> Vec<gtk::Widget> {
        let mut all = Vec::new();
        within(self.window.upcast_ref(), &mut all);
        all
    }

    pub(crate) fn demo_leaks(self: &Rc<Self>, store: &kc_state::Store, (channel, other, person): (u64, u64, u64)) {
        let open = |id: u64| {
            let store = store.clone();
            move |app: &Rc<Self>| {
                if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(id)).cloned()) {
                    app.open_channel(channel);
                }
            }
        };
        let (open_first, open_other) = (open(channel), open(other));
        open_first(self);
        let close_dialog = |app: &Rc<Self>| {
            while let Some(dialog) = app.window.visible_dialog() {
                dialog.force_close();
            }
        };
        let close_popovers = |app: &Rc<Self>| {
            for popover in app.all_widgets().iter().filter_map(|widget| widget.downcast_ref::<gtk::Popover>()) {
                if popover.is_visible() {
                    popover.popdown();
                }
            }
        };
        type Act = Box<dyn Fn(&Rc<AppState>)>;
        let person = Snowflake::new(person);
        let hovered = std::cell::Cell::new(0);
        let acts: Vec<(&str, Act, Act)> = vec![
            ("the server menu", Box::new(|app| app.guild_menu.popup()), Box::new(close_popovers)),
            (
                "someone's menu",
                Box::new(move |app| {
                    app.show_user_menu(person, app.window.upcast_ref(), 420.0, 120.0);
                }),
                Box::new(close_popovers),
            ),
            ("the + menu", Box::new(|app| app.attach_button.emit_clicked()), Box::new(close_popovers)),
            ("the inbox", Box::new(|app| app.show_inbox()), Box::new(close_popovers)),
            (
                "the buttons over a message",
                Box::new(move |app| {
                    hovered.set(hovered.get() + 1);
                    app.demo_hover(hovered.get());
                }),
                Box::new(|_| {}),
            ),
            (
                "a message's menu",
                Box::new(|app| {
                    app.demo_hover(1);
                    if let Some(more) = app.toolbar.last_child().and_downcast::<gtk::MenuButton>() {
                        more.popup();
                    }
                }),
                Box::new(close_popovers),
            ),
            (
                "a question",
                Box::new(move |app| app.confirm_delete(Snowflake::new(channel), Snowflake::new(1))),
                Box::new(close_dialog),
            ),
            (
                "a profile",
                Box::new(move |app| app.show_profile(person, app.window.upcast_ref())),
                Box::new(close_dialog),
            ),
            ("Settings", Box::new(|app| app.show_settings()), Box::new(close_dialog)),
            ("Create DM", Box::new(|app| app.group_dm_dialog(None)), Box::new(close_dialog)),
            ("another channel", Box::new(open_other), Box::new(open_first)),
        ];
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |time: Duration| crate::steady::wait(time.as_millis() as u64);
            wait(Duration::from_millis(2500)).await;
            let mut faults = 0;
            let (times, part) = asked();
            for (what, show, hide) in acts.into_iter().filter(|(what, ..)| what.contains(&part)) {
                // Once for what is made the first time and kept.
                show(&app);
                wait(GONE_WITHIN).await;
                hide(&app);
                wait(GONE_WITHIN).await;
                let before: HashSet<gtk::Widget> = app.all_widgets().into_iter().collect();
                let heap = crate::memory::heap_used();
                let mut seen: Vec<glib::WeakRef<gtk::Widget>> = Vec::new();
                for _ in 0..times {
                    show(&app);
                    wait(Duration::from_millis(350)).await;
                    seen.extend(app.all_widgets().into_iter().filter(|widget| !before.contains(widget)).map(|widget| widget.downgrade()));
                    hide(&app);
                    wait(Duration::from_millis(350)).await;
                }
                drop(before);
                wait(GONE_WITHIN).await;
                let left = || -> HashSet<gtk::Widget> {
                    seen.iter().filter_map(glib::WeakRef::upgrade).filter(|widget| widget.root().is_none()).collect()
                };
                // One may be kept for the next time.
                let too_many = |left: usize| left * 2 > seen.len() / times * 3;
                // A busy computer lets go of them later. Only never is a fault.
                crate::steady::until(|| !too_many(left().len())).await;
                let left = left();
                // The outermost of them tell where they belong.
                let mut outer: BTreeMap<String, usize> = BTreeMap::new();
                for widget in left.iter().filter(|widget| widget.parent().is_none()) {
                    let classes: Vec<String> = widget.css_classes().iter().map(ToString::to_string).collect();
                    let within = widget.first_child().map(|child| format!(" > {}", child.type_())).unwrap_or_default();
                    *outer.entry(format!("{}.{}{within}", widget.type_(), classes.join("."))).or_default() += 1;
                }
                let grew = crate::memory::heap_used().zip(heap).map_or(0, |(after, before)| after as i64 - before as i64);
                let bad = too_many(left.len());
                faults += u32::from(bad);
                eprintln!(
                    "leaks: {}{what}: {} of {} widgets left after {times} times, {} KB more each time {outer:?}",
                    if bad { "FAULT " } else { "" },
                    left.len(),
                    seen.len(),
                    grew / 1024 / times as i64,
                );
            }
            eprintln!("leaks: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}
