//! Threads, and the posts of forums and media channels: listing, making,
//! closing and following them. What Discord is asked is kc-app's
//! `threads.rs`, as on the desktop.

use kc_app::{compose, link_tracking, threads};
use kc_core::Snowflake;
use kc_http::threads::location;
use kc_state::{PostFilter, PostOrder, ThreadPage};

use super::*;
use crate::view::threads::{Wanted, filter, forum};

/// Posts drawn when it is not said how many.
const MOST: usize = 40;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// A forum's list comes on screen.
    OpenForum { channel: Snowflake },
    /// It goes away; the chat may come over it without this.
    CloseForum,
    /// The posts of a forum, or the threads of a text channel.
    Forum {
        channel: Snowflake,
        #[serde(default)]
        order: Option<Order>,
        #[serde(default)]
        tags: Vec<Snowflake>,
        #[serde(default)]
        most: Option<usize>,
        /// The closed ones answered so far, and those that were open.
        #[serde(default)]
        closed: Vec<Snowflake>,
        #[serde(default)]
        found: Option<Vec<Snowflake>>,
        #[serde(default)]
        scale: Option<f32>,
    },
    /// Asks how these posts start; the forum is told as changed.
    PostPreviews { channel: Snowflake, posts: Vec<Snowflake> },
    /// What a thread about a message is called at first.
    ThreadName { channel: Snowflake, message: Snowflake },
    SetThread { thread: Snowflake, act: Act, place: Place },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Order {
    Activity,
    Creation,
}

impl From<Order> for PostOrder {
    fn from(order: Order) -> Self {
        match order {
            Order::Activity => Self::Activity,
            Order::Creation => Self::Creation,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Act {
    Follow,
    Unfollow,
    Close,
    Open,
    Lock,
    Unlock,
    Pin,
    Unpin,
}

/// The menu it was chosen in, as the web client reports it.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Place {
    /// The one in the top bar.
    Header,
    /// The one from holding it in a list.
    List,
}

/// Questions Discord answers.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Ask {
    /// A page of closed ones, after the first `offset`: `{threads, more}`.
    ClosedThreads {
        channel: Snowflake,
        #[serde(default)]
        tags: Vec<Snowflake>,
        offset: usize,
    },
    /// Those with this in their name, open and closed.
    FindThreads {
        channel: Snowflake,
        #[serde(default)]
        tags: Vec<Snowflake>,
        name: String,
    },
    /// Answers `{thread, failed}`: `failed` says why the first message was
    /// not sent, though the thread is there.
    StartThread {
        channel: Snowflake,
        /// The message it is about.
        from: Option<Snowflake>,
        name: String,
        #[serde(default)]
        private: bool,
        #[serde(default)]
        text: String,
        #[serde(default = "yes")]
        clean: bool,
    },
    /// Answers `{thread}`.
    MakePost {
        channel: Snowflake,
        name: String,
        text: String,
        #[serde(default)]
        tags: Vec<Snowflake>,
        #[serde(default)]
        files: Vec<Upload>,
        #[serde(default = "yes")]
        clean: bool,
    },
}

fn page(page: ThreadPage) -> Value {
    json!({"threads": page.threads.iter().map(ToString::to_string).collect::<Vec<_>>(), "more": page.more})
}

impl Shared {
    pub(super) fn thread_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::OpenForum { channel } => self.open_forum(channel),
            Request::CloseForum => self.lock().forum = None,
            Request::Forum { channel, order, tags, most, closed, found, scale } => {
                let wanted = Wanted { order: order.map(Into::into), tags, most: most.unwrap_or(MOST), closed, found };
                return self.draw(|session| to_json(forum(session, channel, wanted, scale.unwrap_or(1.0))));
            }
            Request::PostPreviews { channel, posts } => self.preview_posts(channel, posts),
            Request::ThreadName { channel, message } => {
                return self.draw(|session| {
                    session.store.read(|state| {
                        let Some(message) = state.messages.get(&channel).and_then(|buffer| buffer.get(message)) else {
                            return json!("");
                        };
                        let guild = state.channels.get(&channel).and_then(|channel| channel.guild_id);
                        let names = view::Names { state, guild, mentions: &message.mentions };
                        json!(threads::suggested_name(&compose::editable(&message.content, &names).0))
                    })
                });
            }
            Request::SetThread { thread, act, place } => self.set_thread(thread, act, place),
        }
        Value::Null
    }

    pub(super) async fn thread_answer(self: &Arc<Self>, ask: Ask) -> Result<Value, String> {
        let known = self.lock().session.as_ref().map(|session| (session.http.clone(), session.store.clone()));
        let (http, store) = known.ok_or("Not connected")?;
        let listed = |channel: Snowflake, tags: Vec<Snowflake>| -> PostFilter {
            store.read(|state| state.channels.get(&channel).map(|forum| filter(forum, None, tags))).unwrap_or_default()
        };
        let is_forum = |channel: Snowflake| store.read(|state| state.channels.get(&channel).is_some_and(|channel| channel.kind.is_forum()));
        match ask {
            Ask::ClosedThreads { channel, tags, offset } => threads::closed(&http, &store, channel, &listed(channel, tags), offset)
                .await
                .map(page)
                .map_err(|error| threads::failure(&error, is_forum(channel))),
            Ask::FindThreads { channel, tags, name } => threads::search(&http, &store, channel, name.trim(), &listed(channel, tags))
                .await
                .map(page)
                .map_err(|error| threads::failure(&error, is_forum(channel))),
            Ask::StartThread { channel, from, name, private, text, clean } => {
                let text = self.first_text(&text, clean)?;
                let (thread, failed) = threads::start(&http, &store, channel, from, &name, private, &text)
                    .await
                    .map_err(|error| threads::failure(&error, false))?;
                Ok(json!({"thread": thread.to_string(), "failed": failed.map(|error| threads::failure(&error, false))}))
            }
            Ask::MakePost { channel, name, text, tags, files, clean } => {
                let text = self.first_text(&text, clean)?;
                let mut read = Vec::with_capacity(files.len());
                for file in &files {
                    let bytes = tokio::fs::read(&file.path).await.map_err(|_| format!("{} could not be read", file.name))?;
                    read.push((file.name.clone(), bytes));
                }
                let post = threads::post(&http, &store, channel, &name, &text, tags, read)
                    .await
                    .map_err(|error| threads::failure(&error, true))?;
                for file in &files {
                    let _ = std::fs::remove_file(&file.path);
                }
                Ok(json!({"thread": post.to_string()}))
            }
        }
    }

    /// The first message of a thread as it will be sent.
    fn first_text(&self, typed: &str, clean: bool) -> Result<String, String> {
        let mut text = self.outgoing(typed, Vec::new());
        if clean {
            text = link_tracking::strip_tracking(&text);
        }
        let (length, limit) = (text.chars().count(), self.message_limit());
        if length > limit { Err(format!("The text has {length} characters and can have at most {limit}.")) } else { Ok(text) }
    }

    /// What opening any other channel also does: a forum has no messages of
    /// its own, but its posts are told of only once its server is subscribed
    /// to.
    fn open_forum(self: &Arc<Self>, id: Snowflake) {
        let mut inner = self.lock();
        inner.forum = Some(id);
        let account = inner.account;
        let Some(session) = &mut inner.session else { return };
        let Some(guild) = session.store.read(|state| state.channels.get(&id)?.guild_id) else { return };
        kc_core::page::show_channel(Some(guild), id);
        if let Some(gateway) = account.and_then(session::gateway)
            && session.subscribed_guilds.insert(guild)
        {
            gateway.subscribe_guild(guild);
        }
        drop(inner);
        self.read_open_channel();
    }

    /// Each is asked for once, also while the answer is on its way.
    fn preview_posts(self: &Arc<Self>, forum: Snowflake, mut posts: Vec<Snowflake>) {
        {
            let mut inner = self.lock();
            posts.retain(|post| inner.talk.previewed.insert(*post));
        }
        if posts.is_empty() {
            return;
        }
        let Some((account, http, store)) = ({
            let inner = self.lock();
            inner.account.zip(inner.session.as_ref()).map(|(account, session)| (account, session.http.clone(), session.store.clone()))
        }) else {
            return;
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = threads::previews(&http, &store, forum, &posts).await {
                tracing::debug!(%error, "how posts start is not known");
                // Asked again when the forum is next opened.
                shared.lock().aside(account, |inner| inner.talk.previewed.retain(|post| !posts.contains(post)));
            }
        });
    }

    fn set_thread(self: &Arc<Self>, thread: Snowflake, act: Act, place: Place) {
        let (http, store, account, post) = {
            let inner = self.lock();
            let (Some(account), Some(session)) = (inner.account, &inner.session) else { return };
            let post = session.store.read(|state| {
                let parent = state.channels.get(&thread)?.parent_id?;
                Some(state.channels.get(&parent)?.kind.is_forum())
            });
            (session.http.clone(), session.store.clone(), account, post == Some(true))
        };
        let place = match place {
            Place::Header => location::OVERFLOW,
            Place::List => location::CONTEXT_MENU,
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let (verb, done) = match act {
                Act::Follow => ("follow", threads::set_joined(&http, thread, true, place).await),
                Act::Unfollow => ("leave", threads::set_joined(&http, thread, false, place).await),
                Act::Close => ("close", threads::set_closed(&http, &store, thread, true).await),
                Act::Open => ("reopen", threads::set_closed(&http, &store, thread, false).await),
                Act::Lock => ("lock", threads::set_locked(&http, &store, thread, true).await),
                Act::Unlock => ("unlock", threads::set_locked(&http, &store, thread, false).await),
                Act::Pin => ("pin", threads::set_pinned(&http, &store, thread, true).await),
                Act::Unpin => ("unpin", threads::set_pinned(&http, &store, thread, false).await),
            };
            if let Err(error) = done
                && shared.lock().account == Some(account)
            {
                let what = if post { "post" } else { "thread" };
                shared.notice(format!("Could not {verb} the {what}: {}", threads::failure(&error, post)));
            }
        });
    }
}
