//! Settings → Features → Pin DMs: DMs and group DMs pinned (from their
//! right-click menu) to a Pinned section at the top of the DM list, in the
//! order they were pinned or dragged to. Discord has no such thing, so the
//! pins are local: kept per account (by user id) in `dm_pins.json` in the
//! data folder, as the server pins are in `server_sort.json`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use serde::{Deserialize, Serialize};

use kc_core::Snowflake;

use crate::shell::AppState;

const FILE: &str = "dm_pins.json";
/// What a pinned DM's row carries while dragged.
const DRAG: &str = "kubecord-dm-pin:";

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// Per account (its user id): the pinned channels' ids, in order.
    #[serde(default)]
    accounts: HashMap<String, Vec<String>>,
}

thread_local! {
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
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
            tracing::debug!(%error, "could not save the DM pins");
        }
    }
}

/// `pins` with `moved` taken out and put back before `target`, or after it
/// with `after`. Unchanged when either is not pinned.
pub(crate) fn moved(pins: &[Snowflake], moved: Snowflake, target: Snowflake, after: bool) -> Vec<Snowflake> {
    if moved == target || !pins.contains(&moved) || !pins.contains(&target) {
        return pins.to_vec();
    }
    let mut list: Vec<Snowflake> = pins.iter().copied().filter(|id| *id != moved).collect();
    let at = list.iter().position(|id| *id == target).unwrap_or(list.len());
    list.insert(if after { at + 1 } else { at }, moved);
    list
}

/// The pinned DMs saved for the account of user `user`.
pub(crate) fn pinned_dms_of(user: Snowflake) -> Vec<Snowflake> {
    with_record(|record| {
        record
            .accounts
            .get(&user.to_string())
            .map(|pins| pins.iter().filter_map(|id| id.parse().ok()).collect())
            .unwrap_or_default()
    })
}

impl AppState {
    fn dm_pin_account(&self) -> Option<String> {
        self.with_session(|session| session.user.as_ref().map(|user| user.id.to_string()))
            .flatten()
    }

    /// The account's pinned DMs in order; none while Pin DMs is off.
    pub(crate) fn dm_pins(&self) -> Vec<Snowflake> {
        if !self.capture.borrow().pin_dms {
            return Vec::new();
        }
        let Some(account) = self.dm_pin_account() else {
            return Vec::new();
        };
        with_record(|record| {
            record
                .accounts
                .get(&account)
                .map(|pins| pins.iter().filter_map(|id| id.parse().ok()).collect())
                .unwrap_or_default()
        })
    }

    fn set_dm_pins(self: &Rc<Self>, pins: &[Snowflake]) {
        let Some(account) = self.dm_pin_account() else {
            return;
        };
        with_record(|record| {
            let list: Vec<String> = pins.iter().map(Snowflake::to_string).collect();
            if list.is_empty() {
                record.accounts.remove(&account);
            } else {
                record.accounts.insert(account, list);
            }
        });
        save_record();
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
            gtk::DragIcon::for_drag(drag).set_child(Some(&card));
            drag.set_hotspot(6, 6);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[u64]) -> Vec<Snowflake> {
        list.iter().map(|id| Snowflake::new(*id)).collect()
    }

    #[test]
    fn moving_a_pin_puts_it_beside_the_target() {
        let pins = ids(&[1, 2, 3, 4]);
        let s = Snowflake::new;
        assert_eq!(moved(&pins, s(4), s(1), false), ids(&[4, 1, 2, 3]));
        assert_eq!(moved(&pins, s(1), s(3), true), ids(&[2, 3, 1, 4]));
        assert_eq!(moved(&pins, s(2), s(4), true), ids(&[1, 3, 4, 2]));
        // Onto itself, or something not pinned: nothing moves.
        assert_eq!(moved(&pins, s(2), s(2), true), pins);
        assert_eq!(moved(&pins, s(9), s(2), true), pins);
    }
}
