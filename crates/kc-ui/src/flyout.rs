//! Menus beside a menu's item ("Mute Server ▸"): they open when the pointer
//! rests on the item or it is clicked, and go when it moves on to another.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use crate::widgets::label;

/// How long the pointer rests on an item before its menu opens.
const REST: Duration = Duration::from_millis(90);

thread_local! {
    /// The one that is open.
    static OPEN: RefCell<Option<glib::WeakRef<gtk::Popover>>> = const { RefCell::new(None) };
}

/// Adds a quieter second line to an item of a menu.
pub(crate) fn note(item: &gtk::Button, text: &str) {
    let Some(row) = item.child().and_downcast::<gtk::Box>() else { return };
    let Some(title) = row.last_child() else { return };
    row.remove(&title);
    let lines = gtk::Box::new(gtk::Orientation::Vertical, 0);
    lines.set_hexpand(true);
    lines.append(&title);
    let second = label(text, &["caption", "dim-label"]);
    second.set_xalign(0.0);
    second.set_ellipsize(gtk::pango::EllipsizeMode::End);
    second.set_max_width_chars(26);
    lines.append(&second);
    row.append(&lines);
}

/// Shows at an item's end whether it is on.
pub(crate) fn check(item: &gtk::Button, on: bool) {
    let Some(row) = item.child().and_downcast::<gtk::Box>() else { return };
    let mark = gtk::CheckButton::new();
    mark.set_active(on);
    mark.set_can_target(false);
    mark.set_focusable(false);
    mark.set_valign(gtk::Align::Center);
    mark.add_css_class("kc-menu-check");
    row.append(&mark);
    item.update_state(&[gtk::accessible::State::Checked(if on {
        gtk::AccessibleTristate::True
    } else {
        gtk::AccessibleTristate::False
    })]);
}

/// Shows before an item's name whether it is the one chosen.
pub(crate) fn chosen(item: &gtk::Button, is: bool) {
    let row = item.child().and_downcast::<gtk::Box>();
    if let Some(icon) = row.and_then(|row| row.first_child()).and_downcast::<gtk::Image>() {
        icon.set_icon_name(Some("object-select-symbolic"));
        icon.set_opacity(if is { 1.0 } else { 0.0 });
    }
}

/// Gives `item`, already in its menu, a menu of its own: `fill` puts its
/// items into the box when it opens. Its items close it all with
/// [`close_menu`].
pub(crate) fn attach(item: &gtk::Button, fill: impl Fn(&gtk::Box) + 'static) {
    if let Some(row) = item.child().and_downcast::<gtk::Box>() {
        let arrow = gtk::Image::from_icon_name(crate::widgets::first_icon(&["go-next-symbolic", "pan-end-symbolic"]));
        arrow.set_pixel_size(12);
        arrow.add_css_class("dim-label");
        row.append(&arrow);
    }
    let fill: Rc<dyn Fn(&gtk::Box)> = Rc::new(fill);
    let clicked = fill.clone();
    item.connect_clicked(move |item| open(item, &clicked));
    let motion = gtk::EventControllerMotion::new();
    let weak = item.downgrade();
    motion.connect_enter(move |_, _, _| {
        let (weak, fill) = (weak.clone(), fill.clone());
        glib::timeout_add_local_once(REST, move || {
            if let Some(item) = weak.upgrade().filter(|item| item.is_mapped() && item.state_flags().contains(gtk::StateFlags::PRELIGHT)) {
                open(&item, &fill);
            }
        });
    });
    item.add_controller(motion);
}

/// Closes the menu `inside` is in, and the one that opened it.
pub(crate) fn close_menu(inside: &impl IsA<gtk::Widget>) {
    let mut at = inside.as_ref().ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>();
    while let Some(popover) = at {
        let outer = popover.parent().and_then(|parent| parent.ancestor(gtk::Popover::static_type())).and_downcast();
        // Only menus: what they are opened from may be a popover too.
        let more = popover.has_css_class("kc-flyout");
        popover.popdown();
        at = outer.filter(|_| more);
    }
}

fn open(item: &gtk::Button, fill: &Rc<dyn Fn(&gtk::Box)>) {
    let current = OPEN.with_borrow(|open| open.as_ref().and_then(glib::WeakRef::upgrade));
    if let Some(current) = current {
        if current.parent().as_ref() == Some(item.upcast_ref()) {
            return;
        }
        current.popdown();
    }
    let Some(menu) = item.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() else { return };
    let popover = gtk::Popover::new();
    popover.add_css_class("kc-popmenu");
    popover.add_css_class("kc-flyout");
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Right);
    popover.set_valign(gtk::Align::Start);
    // The menu it comes from keeps the pointer: a click elsewhere closes
    // that, and this goes with it.
    popover.set_autohide(false);
    let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
    items.add_css_class("kc-menu");
    fill(&items);
    // A long one (folders) scrolls.
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_max_content_height(420);
    scroll.set_child(Some(&items));
    popover.set_child(Some(&scroll));
    popover.set_parent(item);
    OPEN.set(Some(popover.downgrade()));

    // Onto another item: this one goes.
    let mut watched: Vec<(glib::WeakRef<gtk::Widget>, gtk::EventControllerMotion)> = Vec::new();
    let mut sibling = item.parent().and_then(|parent| parent.first_child());
    while let Some(widget) = sibling {
        sibling = widget.next_sibling();
        if widget == *item.upcast_ref::<gtk::Widget>() || !widget.is::<gtk::Button>() {
            continue;
        }
        let motion = gtk::EventControllerMotion::new();
        let weak = popover.downgrade();
        motion.connect_enter(move |_, _, _| {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
        });
        widget.add_controller(motion.clone());
        watched.push((widget.downgrade(), motion));
    }
    let weak = popover.downgrade();
    let with_menu = Rc::new(RefCell::new(Some(menu.connect_closed(move |_| {
        if let Some(popover) = weak.upgrade() {
            popover.popdown();
        }
    }))));
    let (watched, menu, held) = (RefCell::new(watched), menu.downgrade(), item.downgrade());
    popover.connect_closed(move |popover| {
        for (widget, motion) in watched.take() {
            if let Some(widget) = widget.upgrade() {
                crate::widgets::remove_controller_later(&widget, &motion);
            }
        }
        if let (Some(menu), Some(handler)) = (menu.upgrade(), with_menu.take()) {
            menu.disconnect(handler);
        }
        if let Some(item) = held.upgrade() {
            item.remove_css_class("kc-open");
        }
        popover.unparent();
    });
    item.add_css_class("kc-open");
    popover.popup();
}
