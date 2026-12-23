//! Sharing messages: the choice (kc-app's rules), getting the chosen ones as
//! the desktop does, and handing them to Kotlin a few at a time to draw, or
//! as text. Nothing of a redacted message goes there but how long it was.

use std::collections::BTreeSet;
use std::sync::Arc;

use kc_app::share::{self, ExportOptions, Mark, Selection};
use kc_core::Snowflake;
use kc_state::Message;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Shared;
use crate::view;

/// Messages handed over at once.
const AT_ONCE: usize = 10;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Act {
    /// While picking, the first or the last message; after that, one more
    /// message, or one less.
    Tap(Snowflake),
    /// The range, from one message to another.
    Range(Snowflake, Snowflake),
}

pub(super) fn choose(mut selection: Selection, act: Act) -> Selection {
    match act {
        Act::Tap(id) if selection.range.is_none() => selection.click(id),
        Act::Tap(id) => selection.toggle(id),
        Act::Range(from, to) => selection.finish(from, to),
    }
    selection
}

/// What is about to be shared.
pub(super) struct Gathered {
    channel: Snowflake,
    items: Vec<(Message, Mark)>,
    redacted: BTreeSet<Snowflake>,
    leave_out: bool,
}

impl Shared {
    pub(super) async fn gather_share(
        self: &Arc<Self>,
        channel: Snowflake,
        selection: Selection,
        leave_out: bool,
        date: &str,
    ) -> Result<Value, String> {
        let (low, high) = selection.bounds().ok_or("Nothing to share")?;
        let (http, account, loaded, name) = {
            let mut inner = self.lock();
            inner.talk.gathered = None;
            let session = inner.session.as_ref().ok_or("Not connected")?;
            let (loaded, name) = session.store.read(|state| {
                let name = state.channels.get(&channel).map(|channel| channel.display_name());
                (share::loaded(state, channel, low, high), name)
            });
            (session.http.clone(), inner.account, loaded, name)
        };
        let messages = match loaded {
            Some(messages) => messages,
            None => share::fetch(&http, channel, low, high)
                .await
                .map_err(|error| format!("Could not get the messages: {error}"))?,
        };
        let items = share::export_items(messages, &selection, leave_out);
        if items.is_empty() {
            return Err("Nothing to share".to_owned());
        }
        let count = items.len();
        let mut inner = self.lock();
        if inner.account != account {
            return Err("Another account was opened".to_owned());
        }
        inner.talk.gathered = Some(Gathered { channel, items, redacted: selection.excluded, leave_out });
        Ok(json!({"count": count, "name": share::file_stem(name.as_deref().unwrap_or("messages"), date)}))
    }

    /// The next few from `from`, as they are drawn.
    pub(super) fn share_rows(&self, from: usize, width: i32, scale: f32) -> Value {
        let inner = self.lock();
        let (Some(session), Some(gathered)) = (&inner.session, &inner.talk.gathered) else { return Value::Null };
        let Gathered { channel, items, redacted, leave_out } = gathered;
        let end = items.len().min(from.saturating_add(AT_ONCE));
        session.store.read(|state| {
            let guild = state.channels.get(channel).and_then(|channel| channel.guild_id);
            (from..end)
                .map(|index| match &items[index] {
                    (_, Mark::Skipped(count)) => json!({"skipped": share::skipped_text(*count)}),
                    (message, Mark::In) => {
                        let above = index.checked_sub(1).map(|above| &items[above]);
                        let above = above.filter(|(_, mark)| *mark == Mark::In).map(|(message, _)| message);
                        let hidden = view::share::Hidden { messages: redacted, leave_out: *leave_out };
                        json!({"row": view::share::row(state, guild, message, above, hidden, width, scale)})
                    }
                    (message, Mark::Redacted | Mark::Out) => json!({"redacted": share::redacted_bars(message, 270)}),
                })
                .collect()
        })
    }

    /// The text, in pieces: times are Kotlin's to write, as the phone does.
    pub(super) fn share_text(&self, options: ExportOptions) -> Value {
        let inner = self.lock();
        let (Some(session), Some(gathered)) = (&inner.session, &inner.talk.gathered) else { return Value::Null };
        session.store.read(|state| {
            let guild = state.channels.get(&gathered.channel).and_then(|channel| channel.guild_id);
            view::share::text(state, guild, &gathered.items, options)
        })
    }
}
