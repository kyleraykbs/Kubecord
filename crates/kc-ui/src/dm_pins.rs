//! Settings → Features → Pin DMs: DMs and group DMs pinned (from their
//! right-click menu) to a Pinned section at the top of the DM list. kc-app's
//! `dm_pins` keeps them.

use std::rc::Rc;

use gtk::prelude::*;

use kc_app::dm_pins::moved;
pub(crate) use kc_app::dm_pins::pinned as pinned_dms_of;
use kc_core::Snowflake;

use crate::shell::AppState;

/// What a pinned DM's row carries while dragged.
const DRAG: &str = "kubecord-dm-pin:";

impl AppState {
    fn dm_pin_account(&self) -> Option<Snowflake> {
        self.with_session(|session| session.user.as_ref().map(|user| user.id)).flatten()
    }

    /// The account's pinned DMs in order; none while Pin DMs is off.
    pub(crate) fn dm_pins(&self) -> Vec<Snowflake> {
        if !self.capture.borrow().pin_dms {
            return Vec::new();
        }
        self.dm_pin_account().map(pinned_dms_of).unwrap_or_default()
    }

    fn set_dm_pins(self: &Rc<Self>, pins: &[Snowflake]) {
        let Some(account) = self.dm_pin_account() else {
            return;
        };
        kc_app::dm_pins::set(account, pins);
        self.queue_sidebar();
        self.sync_logger_pins();
    }

    /// Pins a DM at the end of the pinned ones, or unpins it.
    pub(crate) fn toggle_dm_pin(self: &Rc<Self>, channel: Snowflake) {
        let mut pins = self.dm_pins();
        if pins.contains(&channel) {
            pins.retain(|id| *id != channel);
        } else {
            pins.push(channel);
        }
        self.set_dm_pins(&pins);
    }

    /// "Pin DM" or "Unpin DM" for a DM's menu, while Pin DMs is on.
    pub(crate) fn dm_pin_label(&self, channel: Snowflake) -> Option<&'static str> {
        if !self.capture.borrow().pin_dms {
            return None;
        }
        Some(if self.dm_pins().contains(&channel) { "Unpin DM" } else { "Pin DM" })
    }

    /// The pin on a pinned DM's row (`item`, laid over it): the server
    /// pins' look, in the same corner. Clicking it unpins. The row can be
    /// dragged onto another pinned row to reorder the pins.
    pub(crate) fn decorate_pinned_dm(self: &Rc<Self>, item: &gtk::Overlay, button: &gtk::Button, channel: Snowflake, title: &str) {
        let pin = gtk::Button::new();
        let image = gtk::Image::from_icon_name(crate::widgets::first_icon(&["view-pin-symbolic", "pin-symbolic"]));
        image.set_pixel_size(10);
        pin.set_child(Some(&image));
        pin.add_css_class("kc-pin");
        pin.add_css_class("kc-pinned");
        pin.set_halign(gtk::Align::Start);
        pin.set_valign(gtk::Align::Start);
        pin.set_margin_start(6);
        pin.set_margin_top(2);
        pin.set_focus_on_click(false);
        pin.set_tooltip_text(Some("Unpin"));
        let app = self.clone();
        pin.connect_clicked(move |_| app.toggle_dm_pin(channel));
        item.add_overlay(&pin);

        let source = gtk::DragSource::new();
        source.set_actions(gtk::gdk::DragAction::MOVE);
        source.connect_prepare(move |_, _, _| {
            Some(gtk::gdk::ContentProvider::for_value(&format!("{DRAG}{channel}").to_value()))
        });
        let title = title.to_owned();
        source.connect_drag_begin(move |source, drag| {
            let icon = gtk::Image::from_icon_name(crate::widgets::first_icon(&["view-pin-symbolic", "pin-symbolic"]));
            let card = crate::channel_drag::drag_card(icon.upcast(), &title);
            crate::wobble::carry(source, drag, &card);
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

        let drop = gtk::DropTarget::new(String::static_type(), gtk::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let dragged = |drop: &gtk::DropTarget| -> Option<Snowflake> {
            drop.value()?.get::<String>().ok()?.strip_prefix(DRAG)?.parse().ok()
        };
        let below = |drop: &gtk::DropTarget, y: f64| {
            drop.widget().is_some_and(|widget| y > f64::from(widget.height()) / 2.0)
        };
        let clear = |widget: &gtk::Widget| {
            widget.remove_css_class("kc-drop-above");
            widget.remove_css_class("kc-drop-below");
        };
        drop.connect_motion(move |drop, _, y| {
            let Some(widget) = drop.widget() else {
                return gtk::gdk::DragAction::empty();
            };
            clear(&widget);
            match drop.value() {
                // Not loaded yet.
                None => return gtk::gdk::DragAction::MOVE,
                Some(_) if dragged(drop).is_none_or(|id| id == channel) => return gtk::gdk::DragAction::empty(),
                Some(_) => {}
            }
            widget.add_css_class(if below(drop, y) { "kc-drop-below" } else { "kc-drop-above" });
            gtk::gdk::DragAction::MOVE
        });
        drop.connect_leave(move |drop| {
            if let Some(widget) = drop.widget() {
                clear(&widget);
            }
        });
        let app = self.clone();
        drop.connect_drop(move |drop, _, _, y| {
            if let Some(widget) = drop.widget() {
                clear(&widget);
            }
            let Some(id) = dragged(drop) else {
                return false;
            };
            let pins = app.dm_pins();
            let order = moved(&pins, id, channel, below(drop, y));
            if order != pins {
                app.set_dm_pins(&order);
            }
            true
        });
        item.add_controller(drop);
    }
}
