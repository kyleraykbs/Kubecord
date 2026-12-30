//! What is new in the open channel: the red line above the first message
//! not read yet, and the bar on top of the chat that says how many there
//! are, goes to them and marks them read.
//!
//! Opening a channel reads it at once, so what was unread is noted before
//! that ([`AppState::note_unread`]), and again for what arrives while the
//! window is out of sight ([`AppState::note_arrival`]): on another workspace,
//! minimized. Whoever has the chat in view, focused or not, scrolled up or
//! not, was there when it was written. Line and bar stay until the channel is left,
//! marked read, or answered in.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;
use kc_state::{Message, State};

use crate::content::{clock_time, day_key, long_date};
use crate::shell::AppState;
use crate::widgets::label;

/// With fewer messages than this a channel has no older ones.
const A_PAGE: usize = 10;

/// The unread part of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fresh {
    channel: Snowflake,
    /// The last message read; 0 when none was.
    after: Snowflake,
    until: Snowflake,
}

impl Fresh {
    /// What is unread in `channel` now.
    fn of(state: &State, channel: Snowflake) -> Option<Self> {
        let until = state.last_message_id(channel)?;
        let read = state.read_states.get(&channel).and_then(|read| read.last_message_id);
        let private = state.channels.get(&channel).is_some_and(|channel| channel.is_private());
        // A server's channel never opened: all of it, which says nothing.
        let after = read.or(private.then_some(Snowflake::new(0)))?;
        (after < until).then_some(Self { channel, after, until })
    }

    /// Without what was seen.
    fn after(self, seen: Option<Snowflake>) -> Option<Self> {
        let after = self.after.max(seen.unwrap_or(self.after));
        (after < self.until).then_some(Self { after, ..self })
    }

    fn holds(&self, message: &Message, me: Option<Snowflake>) -> bool {
        self.after < message.id && message.id <= self.until && Some(message.author.id) != me
    }

    /// Whether the red line goes above `message`, which follows `previous`.
    fn starts_at(&self, message: &Message, previous: Option<&Message>) -> bool {
        self.channel == message.channel_id
            && self.after < message.id
            && message.id <= self.until
            // Nothing before it: the rest may only not be loaded yet, and
            // the line would go from there, under the reader's eyes, as it is.
            && previous.is_some_and(|previous| previous.id <= self.after)
    }

    /// The bar's text, from what is loaded of the channel.
    fn told(&self, messages: &[Message], me: Option<Snowflake>, now: &str) -> Option<String> {
        let fresh: Vec<&Message> = messages.iter().filter(|message| self.holds(message, me)).collect();
        let first = fresh.first()?;
        // Never read: all of a short conversation, or a part of a long one.
        let more = messages.first().is_some_and(|oldest| oldest.id > self.after) && (self.after.0 != 0 || messages.len() >= A_PAGE);
        let since = if day_key(&first.timestamp) == day_key(now) {
            clock_time(&first.timestamp)
        } else {
            format!("{} {}", long_date(&first.timestamp), clock_time(&first.timestamp))
        };
        Some(match (fresh.len(), more) {
            (1, false) => format!("1 new message since {since}"),
            (count, false) => format!("{count} new messages since {since}"),
            // The time of the first one is not known.
            (count, true) => format!("{count}+ new messages"),
        })
    }
}

/// The bar, and what it is about.
pub(crate) struct NewMessages {
    pub bar: gtk::Box,
    text: gtk::Button,
    jump: gtk::Button,
    read: gtk::Button,
    fresh: Cell<Option<Fresh>>,
    /// The newest message that arrived in a chat in view, and which chat.
    witnessed: Cell<Option<(Snowflake, Snowflake)>>,
    /// Demos: as if the window were out of sight.
    pub away: Cell<bool>,
}

impl NewMessages {
    pub(crate) fn new() -> Self {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.add_css_class("kc-new-bar");
        bar.set_valign(gtk::Align::Start);
        bar.set_visible(false);
        let text = gtk::Button::new();
        text.add_css_class("flat");
        text.set_hexpand(true);
        text.set_tooltip_text(Some("Go to the first new message"));
        let words = label("", &[]);
        words.set_xalign(0.0);
        words.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.set_child(Some(&words));
        let action = |name: &str, icon: &str| {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            inside.append(&label(name, &[]));
            inside.append(&gtk::Image::from_icon_name(icon));
            button.set_child(Some(&inside));
            button
        };
        let jump = action("Jump to First", "go-up-symbolic");
        jump.set_tooltip_text(Some("Go to the first new message"));
        let read = action("Mark As Read", "object-select-symbolic");
        bar.append(&text);
        bar.append(&jump);
        bar.append(&read);
        Self { bar, text, jump, read, fresh: Cell::new(None), witnessed: Cell::new(None), away: Cell::new(false) }
    }

    /// As a click on the button does (for the demo that checks it).
    pub(crate) fn click_jump(&self) {
        self.jump.emit_clicked();
    }

    /// What the bar says (for the demo that checks it).
    pub(crate) fn told(&self) -> String {
        self.text.child().and_downcast::<gtk::Label>().map(|words| words.label().into()).unwrap_or_default()
    }

    /// Whether the red line goes above `message`.
    pub(crate) fn line_above(&self, message: &Message, previous: Option<&Message>) -> bool {
        self.fresh.get().is_some_and(|fresh| fresh.starts_at(message, previous))
    }
}

/// The line above a message: the day it begins, "NEW", or both in one.
pub(crate) fn line(day: Option<&str>, new: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_top(12);
    row.set_margin_start(16);
    row.set_margin_end(16);
    let rule = || {
        let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        rule.set_hexpand(true);
        rule.set_valign(gtk::Align::Center);
        rule
    };
    row.append(&rule());
    if let Some(day) = day {
        row.append(&label(day, &["kc-divider"]));
        row.append(&rule());
    }
    if new {
        row.add_css_class("kc-new-line");
        let tag = label("NEW", &["kc-new-tag"]);
        tag.set_valign(gtk::Align::Center);
        row.append(&tag);
    }
    row
}

impl AppState {
    pub(crate) fn connect_new_messages(self: &Rc<Self>) {
        for button in [&self.new_messages.text, &self.new_messages.jump] {
            let app = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(app) = app.upgrade() {
                    app.go_to_first_new();
                }
            });
        }
        let app = Rc::downgrade(self);
        self.new_messages.read.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.read_what_is_new();
            }
        });
    }

    /// Marks what is noted as new read, and takes line and bar away.
    pub(crate) fn read_what_is_new(self: &Rc<Self>) {
        if let Some(fresh) = self.new_messages.fresh.get() {
            self.ack_channel(fresh.channel);
        }
        self.forget_unread();
    }

    /// The [`line`] above a message; a click on a red one marks as read.
    pub(crate) fn line_above(self: &Rc<Self>, day: Option<&str>, new: bool) -> gtk::Box {
        let row = line(day, new);
        if new {
            row.set_tooltip_text(Some("Mark As Read"));
            row.set_cursor_from_name(Some("pointer"));
            let click = gtk::GestureClick::new();
            let app = Rc::downgrade(self);
            click.connect_released(move |click, _, _, _| {
                click.set_state(gtk::EventSequenceState::Claimed);
                // Not in the middle of its own click: the line goes with it.
                let app = app.clone();
                gtk::glib::idle_add_local_once(move || {
                    if let Some(app) = app.upgrade() {
                        app.read_what_is_new();
                    }
                });
            });
            row.add_controller(click);
        }
        row
    }

    /// Goes to where what is new in the open channel starts.
    fn go_to_first_new(self: &Rc<Self>) {
        let Some(fresh) = self.new_messages.fresh.get() else { return };
        let first = self.active().and_then(|(_, _, store)| {
            store.read(|state| {
                let messages = state.messages.get(&fresh.channel)?.messages();
                let start = messages.partition_point(|message| message.id <= fresh.after);
                // Where reading stopped, when that is further back.
                if start == 0 && fresh.after.0 != 0 { Some(fresh.after) } else { Some(messages.get(start)?.id) }
            })
        });
        self.new_messages.bar.set_visible(false);
        if let Some(first) = first {
            self.jump_or_fetch(fresh.channel, first);
        }
    }

    /// Someone else's `message` arrived in `channel`, the open one: it is new
    /// unless the chat is in view.
    pub(crate) fn note_arrival(self: &Rc<Self>, channel: Snowflake, message: Snowflake) {
        if self.window.is_suspended() || self.new_messages.away.get() {
            let witnessed = self.new_messages.witnessed.get().filter(|(of, _)| *of == channel);
            self.note_unread_after(channel, witnessed.map(|(_, message)| message));
        } else {
            self.new_messages.witnessed.set(Some((channel, message)));
        }
    }

    /// Notes what is unread in `channel`, which is about to be read. What was
    /// noted for another goes.
    pub(crate) fn note_unread(self: &Rc<Self>, channel: Snowflake) {
        // Opened again while it is open: seen, if not marked read yet.
        let open = self.chat.borrow().channel == Some(channel);
        let witnessed = self.new_messages.witnessed.get().filter(|(of, _)| open && *of == channel);
        self.note_unread_after(channel, witnessed.map(|(_, message)| message));
    }

    /// Notes what is unread in `channel` after `seen`.
    fn note_unread_after(self: &Rc<Self>, channel: Snowflake, seen: Option<Snowflake>) {
        if self.new_messages.fresh.get().is_some_and(|fresh| fresh.channel != channel) {
            self.forget_unread();
        }
        let known = self.new_messages.fresh.get();
        let now = self.active().and_then(|(_, _, store)| store.read(|state| Fresh::of(state, channel)?.after(seen)));
        if now == known || (now.is_none() && known.is_some()) {
            return;
        }
        self.new_messages.fresh.set(now);
        if let Some(old) = known.filter(|old| Some(old.after) != now.map(|now| now.after)) {
            self.redraw_first_after(old);
        }
        self.sync_new_bar();
    }

    /// Whether anything is noted as new (for the demo that checks it).
    pub(crate) fn has_unread_noted(&self) -> bool {
        self.new_messages.fresh.get().is_some()
    }

    /// Takes line and bar away.
    pub(crate) fn forget_unread(self: &Rc<Self>) {
        let old = self.new_messages.fresh.take();
        self.new_messages.bar.set_visible(false);
        if let Some(old) = old {
            self.redraw_first_after(old);
        }
    }

    /// The same for a channel being left: its messages go anyway, so the line
    /// is taken from them only if they are still there afterwards.
    pub(crate) fn leave_unread(self: &Rc<Self>) {
        let old = self.new_messages.fresh.take();
        self.new_messages.bar.set_visible(false);
        let Some(old) = old else { return };
        let app = Rc::downgrade(self);
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(app) = app.upgrade()
                && app.chat.borrow().channel == Some(old.channel)
                && app.new_messages.fresh.get().is_none_or(|fresh| fresh.channel != old.channel)
            {
                app.redraw_first_after(old);
            }
        });
    }

    fn redraw_first_after(self: &Rc<Self>, old: Fresh) {
        let first = self.chat.borrow().rows.iter().map(|row| row.id).find(|id| *id > old.after);
        if let Some(first) = first {
            self.message_updated(old.channel, first);
        }
    }

    /// Shows the bar when the chat shows a channel with something new.
    pub(crate) fn sync_new_bar(&self) {
        let shown = self.chat.borrow().channel;
        let text = self.new_messages.fresh.get().filter(|fresh| Some(fresh.channel) == shown).and_then(|fresh| {
            let (_, _, store) = self.active()?;
            let now = gtk::glib::DateTime::now_utc().ok()?.format_iso8601().ok()?;
            store.read(|state| fresh.told(state.messages.get(&fresh.channel)?.messages(), state.my_id(), &now))
        });
        if let Some(text) = &text
            && let Some(words) = self.new_messages.text.child().and_downcast::<gtk::Label>()
        {
            words.set_label(text);
        }
        self.new_messages.bar.set_visible(text.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u64, author: u64) -> Message {
        serde_json::from_value(serde_json::json!({"id": id.to_string(), "channel_id": "5", "type": 0, "content": "x",
            "author": {"id": author.to_string(), "username": "a"}, "timestamp": "2026-12-28T12:00:00+00:00",
            "attachments": [], "embeds": [], "mentions": []}))
        .unwrap()
    }

    const ME: Option<Snowflake> = Some(Snowflake::new(1));
    const FRESH: Fresh = Fresh { channel: Snowflake::new(5), after: Snowflake::new(20), until: Snowflake::new(40) };

    #[test]
    fn the_line_is_above_the_first_unread_only() {
        let all: Vec<Message> = [10, 20, 30, 40, 50].map(|id| message(id, 2)).into();
        let lines: Vec<u64> = (0..5)
            .filter(|at| FRESH.starts_at(&all[*at], at.checked_sub(1).map(|before| &all[before])))
            .map(|at| all[at].id.0)
            .collect();
        assert_eq!(lines, [30]);
        assert!(!FRESH.starts_at(&all[2], None), "what is before it is not loaded yet");
        let never_read = Fresh { after: Snowflake::new(0), ..FRESH };
        assert!(!never_read.starts_at(&all[2], None), "it would jump away as older ones load");
    }

    #[test]
    fn what_was_seen_is_not_new() {
        let seen = |id: u64| FRESH.after(Some(Snowflake::new(id)));
        assert_eq!(FRESH.after(None), Some(FRESH));
        assert_eq!(seen(10), Some(FRESH), "read further than that already");
        assert_eq!(seen(30), Some(Fresh { after: Snowflake::new(30), ..FRESH }));
        assert_eq!(seen(40), None);
    }

    #[test]
    fn the_bar_counts_what_others_wrote() {
        let now = "2026-12-28T12:30:00+00:00";
        let all = [message(20, 2), message(30, 2), message(35, 1), message(40, 3), message(50, 2)];
        assert!(FRESH.told(&all, ME, now).unwrap().starts_with("2 new messages since "));
        assert!(FRESH.told(&all[..2], ME, now).unwrap().starts_with("1 new message since "));
        assert_eq!(FRESH.told(&all[1..], ME, now).unwrap(), "2+ new messages");
        assert_eq!(FRESH.told(&all[..1], ME, now), None);
        let never_read = Fresh { after: Snowflake::new(0), ..FRESH };
        assert!(never_read.told(&all[..2], ME, now).unwrap().starts_with("2 new messages since "));
        let long: Vec<Message> = (10..30).map(|id| message(id, 2)).collect();
        assert_eq!(never_read.told(&long, ME, now).unwrap(), "20+ new messages");
    }
}
