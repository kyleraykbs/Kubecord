//! What stands above the first message of a channel: that it is the first,
//! and of what.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use kc_core::Snowflake;
use kc_state::{ChannelType, State};

use crate::shell::AppState;
use crate::widgets::label;

/// Part of the chat's column at all times, shown only at the very start.
#[derive(Clone)]
pub(crate) struct ChannelStart {
    pub(crate) root: gtk::Box,
    /// The channel it tells of now.
    of: Rc<Cell<Option<Snowflake>>>,
}

/// The title and the sentence below it.
fn words(state: &State, id: Snowflake) -> Option<(String, String)> {
    let channel = state.channels.get(&id)?;
    let name = state.channel_title(channel);
    Some(match channel.kind {
        ChannelType::Dm => {
            let text = format!("This is the beginning of your direct message history with {name}.");
            (name, text)
        }
        ChannelType::GroupDm => {
            let text = format!("Welcome to the beginning of the {name} group.");
            (name, text)
        }
        kind if kind.is_thread() => {
            let forum = channel.parent_id.and_then(|parent| state.channels.get(&parent)).is_some_and(|parent| parent.kind.is_forum());
            let what = if forum { "post" } else { "thread" };
            let text = format!("This is the start of the {what}.");
            (name, text)
        }
        _ => (format!("Welcome to #{name}!"), format!("This is the start of the #{name} channel.")),
    })
}

impl ChannelStart {
    pub(crate) fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("kc-channel-start");
        root.set_visible(false);
        Self { root, of: Rc::default() }
    }
}

impl AppState {
    /// Shows it once the first message there ever was is in the list, or
    /// hides it. The messages shown stay where they are.
    pub(crate) fn sync_channel_start(&self) {
        let (channel, oldest, building) = {
            let chat = self.chat.borrow();
            (chat.channel, chat.rows.first().map(|entry| entry.id), chat.building_older)
        };
        let shown = channel.zip(oldest).filter(|(channel, oldest)| {
            let complete = || self.with_session(|session| session.history.get(channel).is_some_and(|history| history.reached_top && history.top.is_none_or(|top| *oldest <= top)));
            !building && complete().unwrap_or(false)
        });
        let start = &self.channel_start;
        let Some((channel, _)) = shown else {
            if start.root.is_visible() {
                self.take_anchor_now();
                start.root.set_visible(false);
            }
            start.of.set(None);
            return;
        };
        if start.of.get() == Some(channel) {
            return;
        }
        let Some((title, text)) = self.with_session(|session| session.store.read(|state| words(state, channel))).flatten() else {
            return;
        };
        start.of.set(Some(channel));
        while let Some(old) = start.root.first_child() {
            start.root.remove(&old);
        }
        for (text, class) in [(title, "kc-channel-start-title"), (text, "dim-label")] {
            let line = label(&text, &[class]);
            line.set_xalign(0.0);
            line.set_wrap(true);
            line.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            line.set_ellipsize(gtk::pango::EllipsizeMode::None);
            start.root.append(&line);
        }
        self.take_anchor_now();
        start.root.set_visible(true);
    }
}

/// Development aid.
impl AppState {
    /// Demo `channel-start`: a channel is scrolled to its first message. What
    /// is above it must come only then, and move nothing in view; a name
    /// must show a profile. Ends with PASS.
    pub(crate) fn channel_start_demo(self: &Rc<Self>, store: &kc_state::Store, guild: u64, person: u64) {
        use serde_json::json;
        let id = Snowflake::new(8_800_004);
        store.apply("CHANNEL_CREATE", &json!({"id": id.to_string(), "guild_id": guild.to_string(), "type": 0, "name": "beginnings", "position": 90}));
        self.with_session_mut(|session| session.fetched.insert(id));
        let first = 9_000_000_000_u64;
        let all: Vec<kc_state::Message> = (0..60)
            .filter_map(|n| {
                let mut message = json!({"id": (first + n).to_string(), "channel_id": id.to_string(), "type": 0,
                    "content": format!("Message {n}: <@{person}> and <@3>, did you see <#601>?"),
                    "author": {"id": if n % 3 == 0 { person } else { 3 }.to_string(), "username": if n % 3 == 0 { "ada" } else { "grace" }},
                    "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []});
                if n == 1 {
                    message["type"] = json!(7);
                    message["content"] = json!("");
                } else if n == 2 {
                    message["type"] = json!(19);
                    message["message_reference"] = json!({"message_id": first.to_string(), "channel_id": id.to_string()});
                    message["referenced_message"] = json!({"id": first.to_string(), "channel_id": id.to_string(), "type": 0, "content": "Message 0",
                        "author": {"id": person.to_string(), "username": "ada"}, "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []});
                }
                serde_json::from_value(message).ok()
            })
            .collect();
        let older = all.clone();
        crate::chat::set_history_source(Some(Rc::new(move |_, before: Snowflake, limit| {
            let end = older.partition_point(|message| message.id < before);
            (older[end.saturating_sub(limit as usize)..end].to_vec(), 200)
        })));
        store.load_history(id, all[30..].to_vec());
        if let Some(channel) = store.read(|state| state.channels.get(&id).cloned()) {
            self.open_channel(channel);
        }
        let app = self.clone();
        gtk::glib::spawn_future_local(async move {
            let at = app.messages_scroll.vadjustment();
            let start = app.channel_start.root.clone();
            let mut faults = 0;
            let mut check = |what: &str, good: bool| {
                faults += u32::from(!good);
                eprintln!("channel-start: {what}: {}", if good { "ok" } else { "FAULT" });
            };
            crate::steady::wait(1500).await;
            check("not shown at the newest messages", !start.is_visible());
            // Where the row in the middle of the view is, before and after.
            let place = |id: Snowflake| {
                let row = app.chat.borrow().rows.iter().find(|entry| entry.id == id).map(|entry| entry.row.clone())?;
                row.compute_bounds(&app.messages_scroll).map(|bounds| bounds.y())
            };
            let mut moved = 0.0_f32;
            for _ in 0..400 {
                if start.is_visible() && at.value() < 1.0 {
                    break;
                }
                let step = at.value().min(60.0);
                let seen = app.chat.borrow().rows.iter().map(|entry| entry.id).find(|id| place(*id).is_some_and(|y| y > 100.0));
                let before = seen.and_then(place);
                let shown = start.is_visible();
                if shown {
                    at.set_value(at.value() - step);
                }
                crate::steady::wait(30).await;
                if !shown && let (Some(before), Some(after)) = (before, seen.and_then(place)) {
                    moved = moved.max((after - before).abs());
                }
                if !shown {
                    at.set_value(at.value() - step);
                    crate::steady::wait(30).await;
                }
            }
            crate::steady::wait(500).await;
            check("shown at the first message", start.is_visible() && start.is_mapped());
            check(&format!("nothing in view moved ({moved:.1} px)"), moved < 1.5);
            // Clicks on a name over a message, and in a reply.
            for (what, class) in [("a name", "kc-author"), ("a name in a reply", "kc-reply")] {
                let row = app.chat.borrow().rows.get(if class == "kc-reply" { 2 } else { 0 }).map(|entry| entry.row.clone());
                let name = row.and_then(|row| crate::chat::find_class(row.upcast_ref(), class)).and_then(|found| crate::chat::find_class(&found, "kc-name-link"));
                let click = name.and_then(|name| name.observe_controllers().into_iter().flatten().filter_map(|one| one.downcast::<gtk::GestureClick>().ok()).find(|click| click.button() == 1));
                if let Some(click) = &click {
                    click.emit_by_name::<()>("released", &[&1_i32, &1.0_f64, &1.0_f64]);
                }
                crate::steady::wait(600).await;
                let shown = adw::prelude::AdwApplicationWindowExt::visible_dialog(&app.window);
                check(&format!("{what} shows a profile"), shown.as_ref().is_some_and(|dialog| dialog.has_css_class("kc-profile")));
                if let Some(dialog) = shown {
                    adw::prelude::AdwDialogExt::force_close(&dialog);
                }
                crate::steady::wait(400).await;
            }
            eprintln!("channel-start: {faults} faults: {}", if faults == 0 { "PASS" } else { "FAULT" });
            if std::env::var_os("KUBECORD_SCREENSHOT").is_none() {
                app.window.close();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kc_state::Store;
    use serde_json::json;

    #[test]
    fn each_kind_of_channel_says_what_begins() {
        let store = Store::default();
        store.apply("CHANNEL_CREATE", &json!({"id": "10", "type": 0, "name": "general"}));
        store.apply("CHANNEL_CREATE", &json!({"id": "11", "type": 1, "recipients": [{"id": "2", "username": "ada"}]}));
        store.read(|state| {
            let (title, text) = words(state, Snowflake::new(10)).unwrap();
            assert_eq!((title.as_str(), text.as_str()), ("Welcome to #general!", "This is the start of the #general channel."));
            let (title, text) = words(state, Snowflake::new(11)).unwrap();
            assert_eq!((title.as_str(), text.as_str()), ("ada", "This is the beginning of your direct message history with ada."));
            assert!(words(state, Snowflake::new(12)).is_none());
        });
    }
}
