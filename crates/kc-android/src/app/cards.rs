//! What a message's cards ask Discord once they are on screen: the message
//! a link leads to, the server an invite leads to, who reacted. Each is
//! asked once a session, failures included, as on the desktop.

use std::collections::HashMap;
use std::sync::Arc;

use kc_app::{greeting, message_links, safety};
use kc_core::Snowflake;
use kc_http::client::{Invite, InviteFrom};
use kc_state::{Message, User};
use serde_json::{Value, json};

use super::{Shared, to_json};
use crate::view::cards;

/// How many people are asked for (the web client's tooltip asks for 3).
const REACTORS: u8 = 3;

/// One reaction of one message: the emoji's REST form, and whether super.
type Reaction = (Snowflake, String, bool);

#[derive(Default)]
pub(super) struct Lookups {
    /// Taken while asking, so the same thing is never asked for twice.
    turn: Arc<tokio::sync::Mutex<()>>,
    linked: HashMap<Snowflake, Option<Message>>,
    invites: HashMap<String, Option<Invite>>,
    /// The first people, and the count they were asked for at.
    reactors: HashMap<Reaction, (u32, Vec<User>)>,
}

impl Shared {
    /// `known`, or what `ask` finds out (kept by `keep` while the same
    /// account is open).
    async fn look_up<T, F>(
        &self,
        known: impl Fn(&Lookups) -> Option<T>,
        ask: impl FnOnce(kc_http::HttpClient) -> F,
        keep: impl FnOnce(&mut Lookups, T),
    ) -> Option<T>
    where
        T: Clone,
        F: Future<Output = T>,
    {
        let turn = {
            let inner = self.lock();
            if let Some(known) = known(&inner.talk.lookups) {
                return Some(known);
            }
            inner.talk.lookups.turn.clone()
        };
        let _turn = turn.lock().await;
        let (http, account) = {
            let inner = self.lock();
            if let Some(known) = known(&inner.talk.lookups) {
                return Some(known);
            }
            (inner.session.as_ref()?.http.clone(), inner.account)
        };
        let found = ask(http).await;
        let mut inner = self.lock();
        if inner.account != account {
            return None;
        }
        keep(&mut inner.talk.lookups, found.clone());
        Some(found)
    }

    /// The message a link leads to; null when it is gone or not readable.
    /// `known`: asks Discord nothing.
    pub(super) async fn linked(&self, channel: Snowflake, message: Snowflake, width: i32, scale: f32, known: bool) -> Value {
        // The store's copy first: it is the newest.
        let here = self.draw(|session| {
            session.store.read(|state| {
                if !message_links::readable(state, channel) {
                    return Value::Bool(false);
                }
                let found = state.messages.get(&channel).and_then(|buffer| buffer.get(message));
                found.map_or(Value::Null, |found| to_json(cards::linked(state, found, width, scale)))
            })
        });
        if !here.is_null() {
            return if here == false { Value::Null } else { here };
        }
        if known && !self.lock().talk.lookups.linked.contains_key(&message) {
            return Value::Null;
        }
        let found = self
            .look_up(
                |known| known.linked.get(&message).cloned(),
                // The web client's fetchMessage: one message around the id.
                // "Around" answers with a neighbour when it is gone.
                |http| async move {
                    let around = http.messages_around(channel, 1, message).await.ok()?;
                    around.into_iter().find(|found| found.id == message && found.channel_id == channel)
                },
                |lookups, found| {
                    lookups.linked.insert(message, found);
                },
            )
            .await
            .flatten();
        let Some(found) = found else { return Value::Null };
        self.draw(|session| session.store.read(|state| to_json(cards::linked(state, &found, width, scale))))
    }

    /// The server an invite leads to; null when it is no longer good.
    pub(super) async fn invite(&self, code: String, known: bool) -> Value {
        if known && !self.lock().talk.lookups.invites.contains_key(&code) {
            return Value::Bool(false);
        }
        let asked = code.clone();
        let found = self
            .look_up(
                |known| known.invites.get(&code).cloned(),
                |http| async move { http.resolve_invite(&asked).await.ok() },
                |lookups, found| {
                    lookups.invites.insert(code.clone(), found);
                },
            )
            .await
            .flatten();
        let Some(found) = found else { return Value::Null };
        self.draw(|session| session.store.read(|state| to_json(cards::invited(state, &code, &found))))
    }

    /// Joins the server of an invite card under `message`.
    pub(super) fn join_from_card(self: &Arc<Self>, code: String, channel: Snowflake, message: Snowflake, anyway: bool) -> Value {
        let (http, attempt, session_id, place) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return Value::Null };
            let found = session.store.read(|state| {
                let channel = state.channels.get(&channel)?;
                Some((state.session_id.clone(), channel.guild_id, channel.kind.as_u8()))
            });
            let Some((session_id, guild_id, channel_type)) = found else { return Value::Null };
            let place = InviteFrom::Embed { guild_id, channel_id: channel, channel_type, message_id: message };
            (session.http.clone(), inner.sign_in.attempt, session_id, place)
        };
        if let Err(stopped) = self.guard(safety::Action::JoinServer, anyway) {
            return stopped;
        }
        let shared = self.clone();
        self.runtime.spawn(async move {
            let joined = shared
                .with_captcha(attempt, |captcha| {
                    let (http, code, session_id) = (&http, &code, session_id.as_deref());
                    async move { http.accept_invite(code, session_id, place, captcha.as_ref()).await }
                })
                .await;
            match joined {
                // It also comes over the gateway; it opens once it is in.
                Ok(Some(server)) => shared.say(json!({"type": "openServer", "server": server.to_string()})),
                Ok(None) => shared.notice("Joined the server."),
                Err(error) if error.is_captcha() => {
                    shared.notice("Not joined: Discord wants its captcha solved first");
                }
                Err(error) => shared.notice(format!("Could not join that server: {error}")),
            }
        });
        Value::Null
    }

    /// Who reacted with an emoji, asked for again once the count changed.
    pub(super) async fn reactors(&self, channel: Snowflake, message: Snowflake, emoji: String, burst: bool) -> Value {
        let count = self
            .read_message(channel, message, |message| {
                message
                    .reactions
                    .iter()
                    .find(|reaction| match reaction.emoji.id {
                        Some(id) => emoji.ends_with(&format!(":{id}")),
                        None => reaction.emoji.name.as_deref() == Some(&emoji),
                    })
                    .map(|reaction| reaction.count)
            })
            .flatten()
            .unwrap_or(0);
        let key: Reaction = (message, emoji.clone(), burst);
        let found = self
            .look_up(
                |known| known.reactors.get(&key).filter(|known| known.0 == count).cloned(),
                |http| async move {
                    let users = http.reactors(channel, message, &emoji, REACTORS, burst).await;
                    (count, users.unwrap_or_default())
                },
                |lookups, found| {
                    lookups.reactors.insert(key.clone(), found);
                },
            )
            .await;
        let Some((count, users)): Option<(u32, Vec<User>)> = found else { return Value::Null };
        self.draw(|session| session.store.read(|state| to_json(cards::reactors(state, channel, &users, count))))
    }

    /// Greets someone who joined with the sticker their message offers.
    pub(super) fn wave(self: &Arc<Self>, channel: Snowflake, message: Snowflake) {
        let guild = self.guild_of_channel(channel);
        let me = self.lock().session.as_ref().and_then(|session| session.store.read(|state| state.my_id()));
        let (sticker, _) = greeting::greet_sticker(me, message);
        self.act("Could not wave", move |http| async move {
            http.greet(channel, sticker, Some((guild, message))).await.map(|_| ())
        });
    }
}
