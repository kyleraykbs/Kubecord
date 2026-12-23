//! Messages as they are shared: the chat's rows without what only makes
//! sense in the chat, and the export as text.

use std::cell::RefCell;
use std::collections::BTreeSet;

use kc_app::rich::Resolver;
use kc_app::share::{self, ExportOptions, Mark};
use kc_core::Snowflake;
use kc_state::{Message, State};
use serde_json::{Value, json};

use super::{MessageRow, Names, Reply, Screen};

/// The redacted messages, which others may quote.
#[derive(Clone, Copy)]
pub struct Hidden<'a> {
    pub messages: &'a BTreeSet<Snowflake>,
    /// Not shown at all, so not mentioned either.
    pub leave_out: bool,
}

pub fn row(
    state: &State,
    guild: Option<Snowflake>,
    message: &Message,
    above: Option<&Message>,
    hidden: Hidden,
    width: i32,
    scale: f32,
) -> MessageRow {
    let mut row = super::row(state, guild, message, above, Screen::new(width, scale));
    let is_hidden = |id: &str| id.parse().is_ok_and(|id| hidden.messages.contains(&Snowflake::new(id)));
    if row.reply.as_ref().is_some_and(|reply| reply.id.as_deref().is_some_and(is_hidden)) {
        row.reply = (!hidden.leave_out)
            .then(|| Reply { id: None, name: String::new(), text: "↱ Redacted".to_owned() });
    }
    row.extras.linked.retain(|link| !is_hidden(&link.message));
    row.extras.wave = None;
    row.mentions_me = false;
    row
}

/// Names as in the chat, and a place kept for each time.
struct Slots<'a> {
    names: Names<'a>,
    times: &'a RefCell<Vec<Value>>,
}

/// Discord takes no NUL in a message, so one always marks a time.
fn slot(times: &RefCell<Vec<Value>>, time: Value) -> String {
    let mut times = times.borrow_mut();
    times.push(time);
    format!("\0{}\0", times.len() - 1)
}

impl Resolver for Slots<'_> {
    fn user(&self, id: Snowflake) -> Option<String> {
        self.names.user(id)
    }

    fn role(&self, id: Snowflake) -> Option<(String, u32)> {
        self.names.role(id)
    }

    fn channel(&self, id: Snowflake) -> Option<String> {
        self.names.channel(id)
    }

    fn timestamp(&self, unix: i64, format: char) -> String {
        slot(self.times, json!({"time": unix, "format": format}))
    }
}

/// The export as text: pieces of it, with the times between them.
pub fn text(state: &State, guild: Option<Snowflake>, items: &[(Message, Mark)], options: ExportOptions) -> Value {
    let times = RefCell::new(Vec::new());
    let name = |message: &Message| state.display_name(guild, &message.author);
    let text = share::format_text(
        items,
        &name,
        &|message| {
            let names = Names { state, guild, mentions: &message.mentions };
            share::message_text(message, &Slots { names, times: &times })
        },
        &|message| slot(&times, json!({"millis": kc_state::time::iso_to_unix_millis(&message.timestamp).unwrap_or(0)})),
        &|message| message.is_system().then(|| super::system_text(message, &name(message))),
        options,
    );
    let times = times.into_inner();
    text.split('\0')
        .enumerate()
        .filter(|(_, piece)| !piece.is_empty())
        .map(|(index, piece)| match piece.parse::<usize>().ok().filter(|_| index % 2 == 1).and_then(|at| times.get(at)) {
            Some(time) => time.clone(),
            None => json!({"text": piece}),
        })
        .collect()
}
