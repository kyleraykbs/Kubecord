//! Everything inside a conversation beyond reading and writing plain text:
//! suggestions while typing, slash commands, the pickers, apps' buttons and
//! forms, polls, pins, forwarding, searching, and moving about in the
//! history. Each does what the desktop does (kc-ui's `composer.rs`,
//! `slash.rs`, `interactions.rs`, `search.rs`, …), request for request.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kc_app::compose::{self, COMPLETIONS, Completion, MEMBER_SEARCH_PAUSE, MESSAGE_LIMIT, MESSAGE_LIMIT_NITRO};
use kc_app::session::{self, AccountId, Session};
use kc_app::share::{ExportOptions, Selection};
use kc_app::slash::{self, BUILTINS, Line};
use kc_app::{emoji_usage, forms, forward, gif_search, link_tracking, pages, polls, search};
use kc_core::Snowflake;
use kc_http::commands::context;
use kc_http::search::{Has, Scope, Sort, Tab};
use kc_http::{Command, CommandIndex, CommandOption, CommandScope, Gif, HttpClient, InteractionPlace, NewPoll, Outgoing};
use kc_state::{Channel, Message, SendState, StickerPack, StoreEvent, permissions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Draft, Inner, Shared, Upload, changed, to_json, upload};
use crate::view::{self, parts};

/// A command list is looked up again after this long.
const INDEX_MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// Typing pauses this long before an app is asked for suggestions.
const AUTOCOMPLETE_PAUSE: Duration = Duration::from_millis(250);
/// An app that has not answered by then is reported as not responding.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// Discord indexes a channel on its first search: asked again this often.
const INDEXING_PAUSE: Duration = Duration::from_secs(3);
const INDEXING_TRIES: usize = 6;
/// Places to forward to, shown at once.
const PLACES: usize = 60;
/// Messages around the one jumped to, as the web client asks.
const AROUND: u8 = 30;

/// What the chat asks for, answered at once.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// Suggestions for the text up to the cursor.
    Complete { before: String },
    /// "Mark As Read" on the new messages' bar.
    ReadNew { channel: Snowflake },
    /// What was typed and not sent, in every channel.
    Drafts,
    KeepDraft {
        /// Whose it is, as `drafts` said: a switch may come between.
        account: Option<String>,
        channel: Snowflake,
        #[serde(flatten)]
        draft: kc_app::drafts::Draft,
    },
    /// A file picked for a command's file option.
    CommandFile { option: String, file: Upload },
    /// A message's text to edit, with names for its mentions.
    EditText { channel: Snowflake, message: Snowflake },

    /// The emoji or reaction picker was opened.
    EmojiOpened,
    /// The GIF picker was opened.
    GifsOpened,
    SendGif { channel: Snowflake, gif: Gif, query: String, favorite: bool },
    /// `query`: what was searched for when it was starred.
    FavoriteGif {
        gif: Gif,
        favorite: bool,
        #[serde(default)]
        query: String,
    },
    /// The favourites that answer `query`, best first: by their links, words
    /// of your own, what they were found by and what they say.
    SearchFavorites { query: String },
    /// Your own words for a favourite.
    GifWords { gif: Gif },
    NameGif { gif: Gif, words: String },
    /// The next favourite whose writing was not read yet, and how many are left.
    UnreadGif,
    /// What was read in each picture of it; none when it cannot be read.
    GifRead { gif: Gif, texts: Option<Vec<String>> },
    CaptionsRead,
    ClearCaptions,
    /// The stickers known here so far.
    Stickers,
    SendSticker { channel: Snowflake, sticker: Snowflake, reply_to: Option<Snowflake>, mention: bool },

    /// Presses a button, or chooses from a menu (`values`).
    UseComponent { channel: Snowflake, message: Snowflake, component: u8, id: String, values: Option<Vec<String>> },
    /// An app's form, filled in; one entry for each field.
    SubmitForm { fields: Vec<Filled> },
    /// The apps' commands for a message.
    MessageCommands,
    RunMessageCommand { command: Snowflake, message: Snowflake },
    /// Puts away a message only this account sees.
    Dismiss { channel: Snowflake, message: Snowflake },

    /// Votes for these answers; none takes the vote back.
    Vote { channel: Snowflake, message: Snowflake, answers: Vec<u32> },
    EndPoll { channel: Snowflake, message: Snowflake },
    CreatePoll { channel: Snowflake, question: String, answers: Vec<PollChoice>, hours: u32, several: bool },

    Pin { channel: Snowflake, message: Snowflake, pinned: bool },
    RemovePreviews { channel: Snowflake, message: Snowflake },
    /// Where a message can be forwarded to.
    Destinations { query: String },
    Forward { channel: Snowflake, message: Snowflake, to: Vec<Snowflake>, note: String },

    /// Shows a message of the open channel, wherever it is in the history.
    Jump { channel: Snowflake, message: Snowflake },
    Newer { channel: Snowflake },
    /// Back to the newest messages.
    Present { channel: Snowflake },
    /// What could come next in the search box.
    SearchHints { text: String, cursor: usize },
    /// Joins the server of an invite under a message.
    JoinFrom {
        channel: Snowflake,
        message: Snowflake,
        code: String,
        /// The user was asked about joining many, and said yes.
        #[serde(default)]
        anyway: bool,
    },
    /// Greets someone who joined.
    Wave { channel: Snowflake, message: Snowflake },
    SetLogPrefs { prefs: kc_app::logger::LoggerPrefs },
    ClearLog,
    /// Takes a message (or only its earlier versions) out of the log.
    ForgetLogged { channel: Snowflake, message: Snowflake, edits: bool },

    /// The next choice of messages to share.
    Choose { selection: Selection, act: super::share::Act },
    /// Some of the gathered messages, to draw.
    ShareRows { from: usize, width: i32, scale: f32 },
    /// The gathered messages as text.
    ShareText { options: ExportOptions },
    ShareDone,

    /// Asks Discord something; the answer comes as an `answer` event with
    /// the same ticket.
    Later { ticket: u64, ask: Ask },
}

/// Questions Discord answers.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Ask {
    Pins { channel: Snowflake, width: i32, scale: f32 },
    /// `query`: none for the trending ones.
    Gifs { query: Option<String> },
    FavoriteGifs,
    /// Discord's own stickers, once a session.
    StickerPacks,
    /// Gets the chosen messages ready to be shared, for `shareRows` and
    /// `shareText`.
    GatherShare { channel: Snowflake, selection: Selection, leave_out_redacted: bool, date: String },
    /// The message a link leads to. `known`: only if it was asked before.
    Linked {
        channel: Snowflake,
        message: Snowflake,
        width: i32,
        scale: f32,
        #[serde(default)]
        known: bool,
    },
    Invite {
        code: String,
        #[serde(default)]
        known: bool,
    },
    Reactors { channel: Snowflake, message: Snowflake, emoji: String, burst: bool },
    /// Code in colours; null for a language nobody knows.
    Highlight { code: String, language: String, dark: bool },
    /// A recording, and the loudness (0 to 1) of each 100 ms of it.
    SendVoice { channel: Snowflake, path: String, seconds: f64, levels: Vec<f32>, reply_to: Option<Snowflake> },
    /// What the message log keeps, and what it holds.
    LogSettings,
    Search { channel: Snowflake, text: String, tab: String, sort: String, offset: u32, width: i32, scale: f32 },

    #[serde(untagged)]
    Thread(super::threads::Ask),
    #[serde(untagged)]
    Account(super::account::Ask),
}

#[derive(Deserialize)]
pub(super) struct PollChoice {
    text: String,
    emoji: Option<String>,
}

/// What was put in a form's field.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Filled {
    text: String,
    values: Vec<String>,
    files: Vec<Upload>,
}

/// An app's suggestions: (shown name, value) pairs.
type Choices = Vec<(String, Value)>;

/// What waits for an interaction's answer.
enum Waiting {
    /// A command line, put back in the box if it is refused.
    Command { channel: Snowflake, typed: String },
    /// A button or menu, greyed until then (its key in [`Talk::busy`]).
    Component(String),
    Suggestions(String),
    Other,
}

/// A form field: how what was put in it is sent.
enum Field {
    Text { id: String, labelled: bool },
    Choice { id: String, kind: u64 },
    Files { id: String },
}

struct Form {
    application: Snowflake,
    id: Snowflake,
    custom_id: String,
    fields: Vec<Field>,
}

/// The conversation's own state, for one account.
#[derive(Default)]
pub(super) struct Talk {
    /// When each channel's slowmode lets us send again.
    slow_until: HashMap<Snowflake, Instant>,
    /// The channel opened with unread messages, and the last one read.
    unread: Option<(Snowflake, Snowflake)>,
    /// A message to show once its channel is loaded.
    jump: Option<(Snowflake, Snowflake)>,
    /// Interactions sent and not yet answered, by nonce.
    waiting: HashMap<String, Waiting>,
    busy: HashSet<String>,
    form: Option<Form>,

    commands: HashMap<CommandScope, (Arc<CommandIndex>, Instant)>,
    fetching: HashSet<CommandScope>,
    /// The app's last suggestions and what for, and what is being typed now.
    suggested: Option<(String, Choices)>,
    asking: Option<String>,
    /// Suggestions picked: (option, shown name) and the value to send.
    chosen: Vec<(String, String, Value)>,
    /// Files picked for file options; the value is a place in this list.
    files: Vec<Upload>,

    member_searches: HashMap<(Snowflake, String), Instant>,
    member_search: u64,

    packs: Option<Arc<Vec<StickerPack>>>,
    pub(super) favorites: Option<Vec<Gif>>,
    /// Those whose writing could not be read since the start.
    unreadable: HashSet<String>,
    asked_gif_categories: bool,
    asked_top_emojis: HashSet<Snowflake>,
    pub(super) lookups: super::cards::Lookups,
    pub(super) gathered: Option<super::share::Gathered>,
    /// The posts whose first message was asked for.
    pub(super) previewed: HashSet<Snowflake>,
}

fn guild_of(session: &Session) -> Option<Snowflake> {
    session.selected_guild.filter(|_| !session.dm_mode)
}

fn has_nitro(session: &Session) -> bool {
    session.user.as_ref().is_some_and(|user| user.has_nitro())
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn id_of(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok().map(Snowflake)
}

/// `characters` of `text` in UTF-16 units, as Kotlin counts.
fn units(text: &str, characters: i32) -> usize {
    text.chars().take(characters.max(0) as usize).map(char::len_utf16).sum()
}

fn message_limit(inner: &Inner) -> usize {
    let nitro = inner.session.as_ref().and_then(|session| session.user.as_ref()?.premium_type) == Some(2);
    if nitro { MESSAGE_LIMIT_NITRO } else { MESSAGE_LIMIT }
}

/// As many files as one message carries.
const MOST_FILES: usize = 10;

/// A text too long for one message: how it goes is asked. As several
/// messages it is sent again with `split`; as a file, `text` is attached.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TooLong {
    length: usize,
    limit: usize,
    parts: usize,
    /// The second part would be refused.
    slowmode: bool,
    may_attach: bool,
    files_full: bool,
    text: String,
}

impl Shared {
    pub(super) fn chat_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::Complete { before } => return self.complete(&before),
            Request::ReadNew { channel } => self.read_new(channel),
            Request::Drafts => return self.drafts(),
            Request::KeepDraft { account, channel, draft } => self.keep_draft(account, channel, draft),
            Request::CommandFile { option, file } => {
                let talk = &mut self.lock().talk;
                talk.chosen.retain(|(known, shown, _)| !(*known == option && *shown == file.name));
                talk.chosen.push((option, file.name.clone(), json!(talk.files.len().to_string())));
                talk.files.push(file);
            }
            Request::EditText { channel, message } => {
                return self.draw(|session| {
                    session.store.read(|state| {
                        let Some(message) = state.messages.get(&channel).and_then(|buffer| buffer.get(message)) else {
                            return Value::Null;
                        };
                        let guild = state.channels.get(&channel).and_then(|channel| channel.guild_id);
                        let names = view::Names { state, guild, mentions: &message.mentions };
                        let (text, tokens) = compose::editable(&message.content, &names);
                        json!({"text": text, "tokens": tokens})
                    })
                });
            }

            Request::EmojiOpened => self.ask_top_emojis(),
            Request::GifsOpened => {
                if !std::mem::replace(&mut self.lock().talk.asked_gif_categories, true) {
                    self.quietly(|http| async move { http.gif_categories().await.map(|_| ()) });
                }
            }
            Request::SendGif { channel, gif, query, favorite } => self.send_gif(channel, gif, query, favorite),
            Request::FavoriteGif { gif, favorite, query } => {
                if favorite && !gif.id.is_empty() {
                    gif_search::found_by(&gif, &query);
                }
                self.set_favorite_gif(gif, favorite);
            }
            Request::SearchFavorites { query } => {
                let favorites = self.lock().talk.favorites.clone().unwrap_or_default();
                return to_json(gif_search::search(&query, &favorites));
            }
            Request::GifWords { gif } => return json!(gif_search::known(&gif).words),
            Request::NameGif { gif, words } => gif_search::set_words(&gif, &words),
            Request::UnreadGif => {
                let inner = self.lock();
                let favorites = inner.talk.favorites.as_deref().unwrap_or_default();
                let unread = |gif: &&Gif| gif_search::unread(gif) && !inner.talk.unreadable.contains(&gif_search::key(gif));
                let next = favorites.iter().find(unread);
                return json!({"gif": next.map(to_json), "left": favorites.iter().filter(unread).count(), "all": favorites.len()});
            }
            Request::GifRead { gif, texts } => match texts {
                Some(texts) => gif_search::set_caption(&gif, crate::words::caption(&texts)),
                // Tried again after the next start.
                None => {
                    self.lock().talk.unreadable.insert(gif_search::key(&gif));
                }
            },
            Request::CaptionsRead => return json!(gif_search::captions_read()),
            Request::ClearCaptions => {
                self.lock().talk.unreadable.clear();
                gif_search::clear_captions();
            }
            Request::Stickers => return self.stickers(),
            Request::SendSticker { channel, sticker, reply_to, mention } => {
                let guild_id = self.guild_of_channel(channel);
                self.act("Could not send the sticker", move |http| async move {
                    let message = Outgoing {
                        sticker_ids: vec![sticker],
                        reply_to,
                        mention_reply: mention,
                        guild_id,
                        ..Outgoing::default()
                    };
                    http.send(channel, &message).await.map(|_| ())
                });
            }

            Request::UseComponent { channel, message, component, id, values } => {
                self.use_component(channel, message, component, id, values);
            }
            Request::SubmitForm { fields } => self.submit_form(fields),
            Request::MessageCommands => return self.message_commands(),
            Request::RunMessageCommand { command, message } => self.run_message_command(command, message),
            Request::Dismiss { channel, message } => {
                let store = self.lock().session.as_ref().map(|session| session.store.clone());
                if let Some(store) = store {
                    store.apply("MESSAGE_DELETE", &json!({"id": message, "channel_id": channel}));
                }
            }

            Request::Vote { channel, message, answers } => self.act("Could not vote", move |http| async move {
                http.vote_poll(channel, message, &answers).await
            }),
            Request::EndPoll { channel, message } => self.act("Could not end the poll", move |http| async move {
                http.end_poll(channel, message).await
            }),
            Request::CreatePoll { channel, question, answers, hours, several } => {
                let poll = NewPoll {
                    question: question.chars().take(polls::MAX_QUESTION).collect(),
                    answers: answers
                        .into_iter()
                        .take(polls::MAX_ANSWERS)
                        .map(|answer| (answer.text.chars().take(polls::MAX_ANSWER).collect(), answer.emoji))
                        .collect(),
                    hours,
                    allow_multiselect: several,
                };
                self.act("Could not create the poll", move |http| async move {
                    let message =
                        Outgoing { poll: Some(poll.body()), location: "poll_creation", ..Outgoing::default() };
                    http.send(channel, &message).await.map(|_| ())
                });
            }

            Request::Pin { channel, message, pinned } => {
                let failure = if pinned { "Could not pin the message" } else { "Could not unpin the message" };
                self.act(failure, move |http| async move {
                    if pinned {
                        http.pin_message(channel, message).await
                    } else {
                        http.unpin_message(channel, message).await
                    }
                });
            }
            Request::RemovePreviews { channel, message } => {
                let flags = self.read_message(channel, message, |message| message.flags).unwrap_or(0);
                self.act("Could not remove the previews", move |http| async move {
                    http.suppress_embeds(channel, message, flags).await
                });
            }
            Request::Destinations { query } => {
                return self.draw(|session| {
                    let all = session.store.read(forward::destinations);
                    all.iter()
                        .filter(|place| forward::matches(place, &query))
                        .take(PLACES)
                        .map(|place| {
                            json!({"id": place.channel_id.to_string(), "title": place.title, "place": place.place})
                        })
                        .collect()
                });
            }
            Request::Forward { channel, message, to, note } => self.forward(channel, message, to, note),

            Request::Jump { channel, message } => self.jump(channel, message),
            Request::Newer { channel } => self.load_newer(channel),
            Request::Present { channel } => self.jump_to_present(channel),
            Request::SearchHints { text, cursor } => return self.search_hints(&text, cursor),

            Request::JoinFrom { channel, message, code, anyway } => {
                return self.join_from_card(code, channel, message, anyway);
            }
            Request::Wave { channel, message } => self.wave(channel, message),
            Request::SetLogPrefs { prefs } => self.set_log_prefs(&prefs),
            Request::ClearLog => {
                let shared = self.clone();
                self.runtime.spawn_blocking(move || shared.clear_log());
            }
            Request::ForgetLogged { channel, message, edits } => self.forget_logged(channel, message, edits),

            Request::Choose { selection, act } => return to_json(super::share::choose(selection, act)),
            Request::ShareRows { from, width, scale } => return self.share_rows(from, width, scale),
            Request::ShareText { options } => return self.share_text(options),
            Request::ShareDone => self.lock().talk.gathered = None,

            Request::Later { ticket, ask } => {
                let shared = self.clone();
                self.runtime.spawn(async move {
                    let event = match shared.answer(ask).await {
                        Ok(value) => json!({"type": "answer", "ticket": ticket, "value": value}),
                        Err(error) => json!({"type": "answer", "ticket": ticket, "error": error}),
                    };
                    shared.say(event);
                });
            }
        }
        Value::Null
    }

    async fn answer(self: &Arc<Self>, ask: Ask) -> Result<Value, String> {
        let ask = match ask {
            Ask::LogSettings => return Ok(super::log::settings().await),
            // The first block in a language takes a moment.
            Ask::Highlight { code, language, dark } => {
                let runs = tokio::task::spawn_blocking(move || kc_app::code::highlight(&code, &language, dark)).await;
                return Ok(to_json(runs.ok().flatten().map(|runs| {
                    runs.into_iter()
                        .map(|run| json!({"text": run.text, "color": run.color, "bold": run.bold, "italic": run.italic}))
                        .collect::<Vec<_>>()
                })));
            }
            Ask::Thread(ask) => return self.thread_answer(ask).await,
            Ask::Account(ask) => return self.account_answer(ask).await,
            ask => ask,
        };
        let http = self.http().ok_or("Not connected")?;
        let failed = |error: kc_http::Error| error.to_string();
        match ask {
            Ask::Pins { channel, width, scale } => {
                let messages = http.pins(channel).await.map_err(failed)?;
                Ok(self.draw(|session| to_json(parts::found(session, &messages, width, scale))))
            }
            Ask::Gifs { query } => {
                let gifs = match query {
                    Some(query) => http.gif_search(&query).await,
                    None => http.gif_trending().await,
                };
                Ok(to_json(gifs.map_err(failed)?))
            }
            Ask::FavoriteGifs => {
                let (account, known) = {
                    let inner = self.lock();
                    (inner.account, inner.talk.favorites.clone())
                };
                let gifs = match known {
                    Some(gifs) => gifs,
                    None => {
                        let gifs = http.favorite_gifs().await.map_err(failed)?;
                        let mut inner = self.lock();
                        // Theirs only: another account may be in front by now.
                        if inner.account == account {
                            inner.talk.favorites = Some(gifs.clone());
                        }
                        drop(inner);
                        gifs
                    }
                };
                Ok(to_json(gifs))
            }
            Ask::StickerPacks => {
                if self.lock().talk.packs.is_none() {
                    let packs = http.sticker_packs().await.map_err(failed)?;
                    self.lock().talk.packs = Some(Arc::new(packs));
                }
                Ok(self.stickers())
            }
            Ask::GatherShare { channel, selection, leave_out_redacted, date } => {
                self.gather_share(channel, selection, leave_out_redacted, &date).await
            }
            Ask::Linked { channel, message, width, scale, known } => {
                Ok(self.linked(channel, message, width, scale, known).await)
            },
            Ask::Invite { code, known } => Ok(self.invite(code, known).await),
            Ask::Reactors { channel, message, emoji, burst } => Ok(self.reactors(channel, message, emoji, burst).await),
            Ask::SendVoice { channel, path, seconds, levels, reply_to } => {
                let ogg = tokio::fs::read(path).await.map_err(|error| error.to_string())?;
                let waveform = kc_audio::waveform::waveform(&levels);
                http.send_voice_message(channel, ogg, seconds, &waveform, reply_to).await.map_err(failed)?;
                Ok(Value::Bool(true))
            }
            Ask::Highlight { .. } | Ask::LogSettings | Ask::Thread(_) | Ask::Account(_) => Ok(Value::Null),
            Ask::Search { channel, text, tab, sort, offset, width, scale } => {
                self.search(&http, channel, &text, &tab, &sort, offset, width, scale).await
            }
        }
    }

    // -- small things --------------------------------------------------------

    fn http(&self) -> Option<HttpClient> {
        self.lock().session.as_ref().map(|session| session.http.clone())
    }

    pub(super) fn read_message<T>(&self, channel: Snowflake, id: Snowflake, read: impl FnOnce(&Message) -> T) -> Option<T> {
        let inner = self.lock();
        inner.session.as_ref()?.store.read(|state| state.messages.get(&channel)?.get(id).map(read))
    }

    pub(super) fn guild_of_channel(&self, channel: Snowflake) -> Option<Snowflake> {
        let inner = self.lock();
        inner.session.as_ref()?.store.read(|state| state.channels.get(&channel)?.guild_id)
    }

    /// Runs a request the interface does not wait for or hear of.
    fn quietly<F>(&self, run: impl FnOnce(HttpClient) -> F)
    where
        F: Future<Output = kc_http::Result<()>> + Send + 'static,
    {
        if let Some(http) = self.http() {
            let work = run(http);
            self.runtime.spawn(async move {
                if let Err(error) = work.await {
                    tracing::debug!(%error, "a background request failed");
                }
            });
        }
    }

    fn after<F>(self: &Arc<Self>, wait: Duration, run: impl FnOnce(Arc<Self>) -> F + Send + 'static)
    where
        F: Future<Output = ()> + Send,
    {
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            run(shared).await;
        });
    }

    /// What the chat's view does not know from the store alone.
    pub(super) fn chat_view(&self, id: Snowflake, width: i32, scale: f32) -> Value {
        let inner = self.lock();
        let (Some(session), talk) = (&inner.session, &inner.talk) else { return Value::Null };
        let Some(channel) = session.store.read(|state| state.channels.get(&id).cloned()) else { return Value::Null };
        let mut chat = to_json(view::chat(session, &channel, width, scale));
        let left = talk.slow_until.get(&id).map(|until| until.saturating_duration_since(Instant::now()));
        let (detached, slowmode, granted, can_send) = session.store.read(|state| {
            (
                state.messages.get(&id).is_some_and(|buffer| buffer.is_detached()),
                state.slowmode(id),
                state.permissions_in(id),
                state.can_send(id),
            )
        });
        let private = channel.is_private();
        chat["server"] = json!(channel.guild_id.map(|id| id.to_string()));
        chat["detached"] = json!(detached);
        chat["slowmode"] = json!(slowmode);
        chat["slowUntil"] = json!(
            left.filter(|left| !left.is_zero())
                .map(|left| kc_state::time::unix_millis_now() + left.as_millis() as u64)
        );
        chat["canPin"] = json!(private || granted & (permissions::PIN_MESSAGES | permissions::MANAGE_MESSAGES) != 0);
        chat["canVoice"] =
            json!(can_send && (private || granted & permissions::SEND_VOICE_MESSAGES != 0));
        chat["canPoll"] = json!(can_send && (private || granted & permissions::SEND_POLLS != 0));
        chat["request"] = json!(channel.is_request().then(|| channel.is_spam == Some(true)));
        chat["unreadAfter"] =
            json!(talk.unread.filter(|(channel, _)| *channel == id).map(|(_, last)| last.to_string()));
        chat["busy"] = json!(talk.busy);
        chat
    }

    /// The channel is read, and its line of new messages goes.
    fn read_new(&self, channel: Snowflake) {
        let account = {
            let mut inner = self.lock();
            if inner.talk.unread.is_some_and(|(known, _)| known == channel) {
                inner.talk.unread = None;
            }
            inner.account
        };
        if let Some(account) = account
            && self.lock().session.as_ref().is_some_and(|session| session.store.read(|state| state.unread(channel)))
        {
            self.mark_read(account, channel);
        }
        self.mark(changed::MESSAGES);
    }

    /// The channel is being opened: where its unread messages start.
    pub(super) fn note_unread(&self, channel: Snowflake) {
        let mut inner = self.lock();
        let Some(session) = &inner.session else { return };
        let unread = session.store.read(|state| {
            state.unread(channel).then(|| state.read_states.get(&channel)?.last_message_id).flatten()
        });
        match unread {
            Some(last) => inner.talk.unread = Some((channel, last)),
            // Opened again: the line stays while the channel does.
            None if inner.talk.unread.is_some_and(|(known, _)| known != channel) => inner.talk.unread = None,
            None => {}
        }
    }

    pub(super) fn chat_store_event(self: &Arc<Self>, event: &StoreEvent) {
        match event {
            StoreEvent::CommandsChanged(guild) => {
                let mut inner = self.lock();
                let Some(old) = Instant::now().checked_sub(INDEX_MAX_AGE * 2) else { return };
                for (scope, (_, fetched)) in &mut inner.talk.commands {
                    if guild.is_none_or(|guild| *scope == CommandScope::Guild(guild)) {
                        *fetched = old;
                    }
                }
            }
            StoreEvent::GuildMembersUpdated(_) => self.say(json!({"type": "completions"})),
            StoreEvent::HistoryLoaded(channel) => {
                let jump = self.lock().talk.jump.take_if(|(waiting, _)| waiting == channel);
                if let Some((channel, message)) = jump {
                    self.jump(channel, message);
                }
            }
            _ => {}
        }
    }

    // -- suggestions ---------------------------------------------------------

    fn complete(self: &Arc<Self>, before: &str) -> Value {
        let (found, hint, start) = match self.slash_completions(before) {
            Some((found, hint)) => (found, hint, 0),
            None => {
                let Some((trigger, query, start)) = compose::word_at(before) else { return Value::Null };
                (self.word_completions(trigger, &query), false, start)
            }
        };
        let end = before.chars().count() as i32;
        let items: Vec<Value> = found
            .into_iter()
            .map(|item| {
                let (from, to) = item.span.unwrap_or((start, end));
                let file = item.raw.strip_prefix(slash::PICK_FILE).map(str::to_owned);
                json!({
                    "title": item.title, "detail": item.detail, "icon": item.icon, "glyph": item.glyph,
                    "display": item.display, "raw": if file.is_some() { "" } else { item.raw.as_str() },
                    "trail": item.trail, "file": file,
                    "from": units(before, from), "to": units(before, to),
                })
            })
            .collect();
        json!({"items": items, "hint": hint})
    }

    fn word_completions(self: &Arc<Self>, trigger: char, query: &str) -> Vec<Completion> {
        let mut inner = self.lock();
        let account = inner.account;
        let Some(session) = &inner.session else { return Vec::new() };
        let Some(channel) = session.selected_channel else { return Vec::new() };
        let guild = guild_of(session);
        let nitro = has_nitro(session);
        let found =
            session.store.read(|state| compose::word_matches(state, guild, channel, nitro, trigger, query));
        // Members not seen yet are asked for once typing pauses.
        inner.talk.member_search += 1;
        if trigger == '@'
            && query.chars().count() >= 2
            && found.len() < COMPLETIONS
            && let (Some(guild), Some(account)) = (guild, account)
        {
            let search = inner.talk.member_search;
            let query = query.to_owned();
            self.after(MEMBER_SEARCH_PAUSE, move |shared| async move {
                let mut inner = shared.lock();
                if inner.talk.member_search == search
                    && compose::member_search_due(&mut inner.talk.member_searches, guild, &query, Instant::now())
                    && let Some(gateway) = session::gateway(account)
                {
                    gateway.search_members(guild, &query, 10);
                }
            });
        }
        found
    }

    fn slash_completions(self: &Arc<Self>, before: &str) -> Option<(Vec<Completion>, bool)> {
        if !before.starts_with('/') {
            return None;
        }
        let index = self.commands_here();
        slash::completions(before, index.as_deref(), |line, option, typed, span| {
            if option.choices.is_empty() && option.autocomplete {
                return self.app_suggestions(line, option, typed, span);
            }
            let inner = self.lock();
            let Some(session) = &inner.session else { return Vec::new() };
            session.store.read(|state| {
                slash::known_values(state, guild_of(session), session.selected_channel, option, typed, span)
            })
        })
    }

    /// The app's own suggestions for the option being typed: the last ones
    /// if they are for this text, else asked for after a short pause.
    fn app_suggestions(
        self: &Arc<Self>,
        line: &Line,
        option: &CommandOption,
        typed: &str,
        span: (i32, i32),
    ) -> Vec<Completion> {
        let key = format!("{}\u{0}{}\u{0}{}", line.command.id, option.name, typed);
        let mut inner = self.lock();
        let talk = &mut inner.talk;
        if let Some((_, choices)) = talk.suggested.as_ref().filter(|(known, _)| *known == key) {
            let choices: Choices = choices.iter().take(slash::SHOWN).cloned().collect();
            for (name, value) in &choices {
                talk.chosen.retain(|(known, shown, _)| !(*known == option.name && shown == name));
                talk.chosen.push((option.name.clone(), name.clone(), value.clone()));
            }
            return choices
                .into_iter()
                .map(|(name, _)| Completion {
                    title: name.clone(),
                    detail: String::new(),
                    icon: None,
                    glyph: None,
                    display: name.clone(),
                    raw: name,
                    span: Some(span),
                    trail: true,
                })
                .collect();
        }
        let chosen = talk.chosen.clone();
        let Ok(options) = slash::build_options(line, &|option, shown| picked(&chosen, option, shown), Some((&option.name, typed)))
        else {
            return Vec::new();
        };
        talk.asking = Some(key.clone());
        drop(inner);
        let command = line.command.clone();
        self.after(AUTOCOMPLETE_PAUSE, move |shared| async move {
            // Typing went on: a newer request replaces this one.
            if shared.lock().talk.asking.as_ref() != Some(&key) {
                return;
            }
            let Some((http, place)) = shared.interaction_place(command.application_id) else { return };
            let nonce = HttpClient::new_nonce();
            let body = place.command(&command, options, true, &nonce);
            shared.interact(http, body, nonce, Waiting::Suggestions(key));
        });
        Vec::new()
    }

    // -- commands ------------------------------------------------------------

    fn command_scope(&self) -> Option<CommandScope> {
        let inner = self.lock();
        let session = inner.session.as_ref()?;
        match guild_of(session) {
            Some(guild) => Some(CommandScope::Guild(guild)),
            None => session.selected_channel.map(CommandScope::Channel),
        }
    }

    /// The commands usable here, if known; looked up when not, or when old.
    fn commands_here(self: &Arc<Self>) -> Option<Arc<CommandIndex>> {
        let scope = self.command_scope()?;
        let http = self.http()?;
        let known = {
            let mut inner = self.lock();
            let talk = &mut inner.talk;
            let known = talk.commands.get(&scope);
            let stale = known.is_none_or(|(_, fetched)| fetched.elapsed() > INDEX_MAX_AGE);
            let known = known.map(|(index, _)| index.clone());
            if !stale || !talk.fetching.insert(scope) {
                return known;
            }
            known
        };
        let shared = self.clone();
        let account = self.lock().account;
        self.runtime.spawn(async move {
            let index = look_up_commands(&http, scope).await;
            {
                let mut inner = shared.lock();
                if inner.account != account {
                    return;
                }
                inner.talk.fetching.remove(&scope);
                inner.talk.commands.insert(scope, (Arc::new(index), Instant::now()));
            }
            shared.say(json!({"type": "completions"}));
        });
        known
    }

    fn forget_commands_here(self: &Arc<Self>) {
        if let Some(scope) = self.command_scope()
            && let Some(old) = Instant::now().checked_sub(INDEX_MAX_AGE * 2)
            && let Some((_, fetched)) = self.lock().talk.commands.get_mut(&scope)
        {
            *fetched = old;
        }
        self.commands_here();
    }

    /// Runs the command line `text`. `Err(text)` when it is text to send
    /// after all; `Ok(false)` when it was refused and stays in the box.
    fn run_command_line(self: &Arc<Self>, channel: Snowflake, text: String, typed: &str) -> Result<bool, String> {
        let body = text.trim_start_matches('/');
        let (name, rest) = body.split_at(body.find(char::is_whitespace).unwrap_or(body.len()));
        if let Some(builtin) = BUILTINS.iter().find(|builtin| builtin.name == name) {
            let rest = rest.trim();
            if builtin.needs_text && rest.is_empty() {
                self.notice(format!("/{} needs some text", builtin.name));
                return Ok(false);
            }
            return Err((builtin.apply)(rest));
        }
        let Some(index) = self.commands_here() else { return Err(text) };
        let Some((command, name_chars)) = slash::find_command(&text, &index.commands) else { return Err(text) };
        let line = slash::split_line(&text, command, name_chars);
        let chosen = self.lock().talk.chosen.clone();
        let mut options = match slash::build_options(&line, &|option, shown| picked(&chosen, option, shown), None) {
            Ok(options) => options,
            Err(error) => {
                self.notice(format!("/{}: {error}", command.name));
                return Ok(false);
            }
        };
        let Some((http, place)) = self.interaction_place(command.application_id) else {
            self.notice("Not connected yet: try again in a moment");
            return Ok(false);
        };
        let files: Vec<Upload> = {
            let talk = &mut self.lock().talk;
            talk.chosen.clear();
            slash::number_attachments(&mut options)
                .into_iter()
                .filter_map(|file| talk.files.get(file).cloned())
                .collect()
        };
        let nonce = HttpClient::new_nonce();
        let mut request = place.command(command, options, false, &nonce);
        let waiting = Waiting::Command { channel, typed: typed.to_owned() };
        if files.is_empty() {
            self.interact(http, request, nonce, waiting);
            return Ok(true);
        }
        let shared = self.clone();
        self.runtime.spawn(async move {
            let mut uploaded = Vec::new();
            for (index, file) in files.iter().enumerate() {
                match upload_one(&http, channel, file).await {
                    Ok(name) => uploaded.push(kc_http::commands::attachment_entry(
                        index,
                        &file.name,
                        &name,
                        kc_http::client::content_type(&file.name),
                    )),
                    Err(error) => {
                        shared.lock().talk.waiting.insert(nonce.clone(), waiting);
                        return shared.finish(&nonce, Err(format!("Could not upload the file: {error}")));
                    }
                }
            }
            request["data"]["attachments"] = json!(uploaded);
            shared.interact(http, request, nonce, waiting);
        });
        Ok(true)
    }

    fn message_commands(self: &Arc<Self>) -> Value {
        let Some(index) = self.commands_here() else { return json!([]) };
        let mut found: Vec<&Command> =
            index.commands.iter().filter(|command| command.kind == Command::MESSAGE).collect();
        found.sort_by_key(|command| command.name.to_lowercase());
        found
            .into_iter()
            .map(|command| {
                let app = index.app(command.application_id).map(|app| app.name.clone());
                json!({"id": command.id.to_string(), "name": command.name, "app": app})
            })
            .collect()
    }

    fn run_message_command(self: &Arc<Self>, id: Snowflake, message: Snowflake) {
        let Some(index) = self.commands_here() else { return };
        let Some(command) = index.commands.iter().find(|command| command.id == id) else { return };
        let Some((http, place)) = self.interaction_place(command.application_id) else {
            return self.notice("Not connected yet: try again in a moment");
        };
        let nonce = HttpClient::new_nonce();
        let body = place.context_command(command, message, &nonce);
        self.interact(http, body, nonce, Waiting::Other);
    }

    // -- apps ----------------------------------------------------------------

    fn interaction_place(&self, application_id: Snowflake) -> Option<(HttpClient, InteractionPlace)> {
        let inner = self.lock();
        let session_id = session::session_id(inner.account?)?;
        let session = inner.session.as_ref()?;
        Some((
            session.http.clone(),
            InteractionPlace {
                application_id,
                guild_id: guild_of(session),
                channel_id: session.selected_channel?,
                session_id,
            },
        ))
    }

    /// Sends an interaction; its answer (or the lack of one) comes over the
    /// gateway.
    fn interact(self: &Arc<Self>, http: HttpClient, body: Value, nonce: String, waiting: Waiting) {
        let suggestions = matches!(waiting, Waiting::Suggestions(_));
        self.lock().talk.waiting.insert(nonce.clone(), waiting);
        let shared = self.clone();
        let refused = nonce.clone();
        self.runtime.spawn(async move {
            if let Err(error) = http.interact(&body).await {
                tracing::warn!(%error, "an interaction was refused");
                shared.finish(&refused, Err(error.to_string()));
            }
        });
        if !suggestions {
            self.after(ANSWER_WAIT, move |shared| async move {
                shared.finish(&nonce, Err("The application did not respond".to_owned()));
            });
        }
    }

    fn finish(self: &Arc<Self>, nonce: &str, outcome: Result<(), String>) {
        let Some(waiting) = self.lock().talk.waiting.remove(nonce) else { return };
        match waiting {
            // The text shown is a suggestion's own; nothing to say.
            Waiting::Suggestions(_) => return,
            Waiting::Component(key) => {
                self.lock().talk.busy.remove(&key);
                self.mark(changed::MESSAGES);
            }
            Waiting::Command { channel, typed } if outcome.is_err() => {
                self.say(json!({"type": "restore", "channel": channel.to_string(), "text": typed}));
                // The list may be out of date.
                self.forget_commands_here();
            }
            Waiting::Command { .. } | Waiting::Other => {}
        }
        if let Err(reason) = outcome {
            self.notice(reason);
        }
    }

    pub(super) fn interaction_event(self: &Arc<Self>, account: AccountId, name: &str, data: &Value) {
        if self.lock().account != Some(account) {
            return;
        }
        let nonce = data["nonce"].as_str().unwrap_or_default();
        match name {
            "INTERACTION_SUCCESS" => self.finish(nonce, Ok(())),
            "INTERACTION_FAILURE" => self.finish(nonce, Err("The application did not respond".to_owned())),
            "INTERACTION_MODAL_CREATE" => {
                self.finish(nonce, Ok(()));
                self.open_form(data);
            }
            "INTERACTION_IFRAME_MODAL_CREATE" => {
                self.finish(nonce, Ok(()));
                self.notice("This app opened a web view, which Kubecord cannot show");
            }
            "APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE" => {
                {
                    let mut inner = self.lock();
                    let Some(Waiting::Suggestions(key)) = inner.talk.waiting.remove(nonce) else { return };
                    let choices = data["choices"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|choice| Some((choice["name"].as_str()?.to_owned(), choice["value"].clone())))
                        .collect();
                    inner.talk.suggested = Some((key, choices));
                }
                self.say(json!({"type": "completions"}));
            }
            _ => {}
        }
    }

    fn use_component(
        self: &Arc<Self>,
        channel: Snowflake,
        id: Snowflake,
        component: u8,
        custom_id: String,
        values: Option<Vec<String>>,
    ) {
        let owner = self.read_message(channel, id, |message| {
            let bot = (message.author.bot == Some(true)).then_some(message.author.id);
            message.application_id.or(bot).map(|app| (app, message.flags))
        });
        let Some((application, flags)) = owner.flatten() else { return };
        let Some((http, place)) = self.interaction_place(application) else {
            return self.notice("Not connected yet: try again in a moment");
        };
        let key = format!("{id}:{custom_id}");
        if !self.lock().talk.busy.insert(key.clone()) {
            return;
        }
        self.mark(changed::MESSAGES);
        let nonce = HttpClient::new_nonce();
        let body = place.component(id, flags, component, &custom_id, values, &nonce);
        self.interact(http, body, nonce, Waiting::Component(key));
    }

    /// Tells the interface of a form an app opened, field by field.
    fn open_form(&self, data: &Value) {
        let (Some(id), Some(application)) = (id_of(&data["id"]), id_of(&data["application"]["id"])) else { return };
        let mut fields = Vec::new();
        let mut shown = Vec::new();
        let mut add = |heading: &Value, input: &Value, labelled: bool| {
            let custom_id = text_of(&input["custom_id"]);
            let required = input["required"].as_bool().unwrap_or(true);
            let mut field = json!({
                "label": text_of(&heading["label"]), "detail": text_of(&heading["description"]),
                "required": required, "field": fields.len(),
            });
            match input["type"].as_u64() {
                Some(4) => {
                    field["kind"] = json!("text");
                    field["value"] = json!(text_of(&input["value"]));
                    field["placeholder"] = json!(text_of(&input["placeholder"]));
                    field["long"] = json!(input["style"] == 2);
                    field["min"] = json!(input["min_length"].as_u64().unwrap_or(0));
                    field["max"] = json!(input["max_length"].as_u64().unwrap_or(4000));
                    fields.push(Field::Text { id: custom_id, labelled });
                }
                Some(kind @ (3 | 5..=8)) => {
                    let choices = self.draw(|session| {
                        session.store.read(|state| to_json(parts::choices(input, kind, state, guild_of(session))))
                    });
                    field["kind"] = json!("select");
                    field["choices"] = choices;
                    field["placeholder"] = json!(input["placeholder"].as_str().unwrap_or("Make a selection"));
                    field["min"] = json!(input["min_values"].as_u64().unwrap_or(1));
                    field["max"] = json!(input["max_values"].as_u64().unwrap_or(1).max(1));
                    fields.push(Field::Choice { id: custom_id, kind });
                }
                Some(19) => {
                    field["kind"] = json!("files");
                    field["min"] = json!(input["min_values"].as_u64().unwrap_or(1));
                    field["max"] = json!(input["max_values"].as_u64().unwrap_or(1).max(1));
                    fields.push(Field::Files { id: custom_id });
                }
                _ => {
                    field["kind"] = json!("unknown");
                    field["required"] = json!(false);
                    field["field"] = Value::Null;
                }
            }
            shown.push(field);
        };
        for component in data["components"].as_array().into_iter().flatten() {
            match component["type"].as_u64() {
                // An action row holding one text input (the older forms).
                Some(1) => {
                    for input in component["components"].as_array().into_iter().flatten() {
                        if input["type"] == 4 {
                            add(input, input, false);
                        }
                    }
                }
                Some(18) => add(component, &component["component"], true),
                _ => {}
            }
        }
        // Text between the fields goes above them.
        let text: Vec<String> = data["components"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|component| component["type"] == 10)
            .map(|component| text_of(&component["content"]))
            .collect();
        self.lock().talk.form =
            Some(Form { application, id, custom_id: text_of(&data["custom_id"]), fields });
        self.say(json!({"type": "form", "form": {
            "title": data["title"].as_str().unwrap_or("Form"),
            "app": text_of(&data["application"]["name"]),
            "text": text.join("\n\n"),
            "fields": shown,
        }}));
    }

    fn submit_form(self: &Arc<Self>, filled: Vec<Filled>) {
        let Some(form) = self.lock().talk.form.take() else { return };
        // Files are numbered across the form, uploaded, then named.
        let mut files: Vec<Upload> = Vec::new();
        let components: Vec<Value> = form
            .fields
            .iter()
            .zip(filled)
            .map(|(field, filled)| match field {
                Field::Text { id, labelled } => forms::text(id, &filled.text, *labelled),
                Field::Choice { id, kind } => forms::choice(*kind, id, &filled.values),
                Field::Files { id } => {
                    let first = files.len();
                    files.extend(filled.files);
                    let ids: Vec<String> = (first..files.len()).map(|index| index.to_string()).collect();
                    forms::files(id, &ids)
                }
            })
            .collect();
        let Some((http, place)) = self.interaction_place(form.application) else {
            return self.notice("Not connected yet: the form was not sent");
        };
        let nonce = HttpClient::new_nonce();
        let mut body = place.modal(form.id, &form.custom_id, components, &nonce);
        if files.is_empty() {
            return self.interact(http, body, nonce, Waiting::Other);
        }
        let shared = self.clone();
        self.runtime.spawn(async move {
            let mut attachments = Vec::new();
            for (index, file) in files.iter().enumerate() {
                match upload_one(&http, place.channel_id, file).await {
                    Ok(name) => attachments.push(json!({
                        "id": index.to_string(),
                        "filename": file.name,
                        "uploaded_filename": name,
                    })),
                    Err(error) => return shared.notice(format!("Could not upload the files: {error}")),
                }
            }
            body["data"]["attachments"] = json!(attachments);
            shared.interact(http, body, nonce, Waiting::Other);
        });
    }

    // -- sending -------------------------------------------------------------

    /// The desktop's `send_current`: what is typed becomes a command or one
    /// or more messages. False when it stays in the box, and a [`TooLong`]
    /// when it first has to be asked how it goes.
    pub(super) fn send_typed(
        self: &Arc<Self>,
        channel: Snowflake,
        typed: String,
        tokens: Vec<(String, String)>,
        draft: Draft,
        clean: bool,
        split: bool,
    ) -> Value {
        let Some(account) = self.lock().account else { return json!(false) };
        let mut content = self.outgoing(&typed, tokens);
        // What a file would hold: names rather than mention codes.
        let mut readable = typed.trim().to_owned();
        if draft.files.is_empty() && content.starts_with('/') {
            match self.run_command_line(channel, content, &typed) {
                Ok(run) => return json!(run),
                Err(text) => {
                    readable.clone_from(&text);
                    content = text;
                }
            }
        }
        if clean {
            content = link_tracking::strip_tracking(&content);
            readable = link_tracking::strip_tracking(&readable);
        }
        if content.is_empty() && draft.files.is_empty() {
            return json!(false);
        }
        let limit = self.message_limit();
        let mut texts = compose::split_message(&content, limit);
        if texts.is_empty() {
            texts.push(String::new());
        }
        let slowmode = self.lock().session.as_ref().and_then(|session| session.store.read(|state| state.slowmode(channel)));
        if let Some(until) = self.lock().talk.slow_until.get(&channel).copied()
            && let left = until.saturating_duration_since(Instant::now())
            && !left.is_zero()
        {
            self.notice(format!("Slowmode is on: you can send again in {} s", left.as_secs() + 1));
            return json!(false);
        }
        if texts.len() > 1 && !(split && slowmode.is_none()) {
            let may_attach = self.lock().session.as_ref().is_some_and(|session| {
                session.store.read(|state| {
                    state.channels.get(&channel).is_some_and(Channel::is_private) || state.can(channel, permissions::ATTACH_FILES)
                })
            });
            let too_long = TooLong {
                length: content.chars().count(),
                limit,
                parts: texts.len(),
                slowmode: slowmode.is_some(),
                may_attach,
                files_full: draft.files.len() >= MOST_FILES,
                text: readable,
            };
            return json!({"tooLong": too_long});
        }
        emoji_usage::record_message(&content);

        // The reply goes with the first part and the files with the last.
        let last = texts.len() - 1;
        let drafts = texts
            .into_iter()
            .enumerate()
            .map(|(index, text)| Draft {
                text,
                reply_to: draft.reply_to.filter(|_| index == 0),
                mention: draft.mention,
                files: if index == last { draft.files.clone() } else { Vec::new() },
            })
            .collect();
        let detached = self.draw(|session| {
            json!(session.store.read(|state| state.messages.get(&channel).is_some_and(|buffer| buffer.is_detached())))
        });
        if detached == true {
            self.jump_to_present(channel);
        }
        self.send_all(account, channel, drafts);
        if let Some(seconds) = slowmode {
            self.start_slowmode(account, channel, Duration::from_secs(seconds.into()));
        }
        json!(true)
    }

    /// Sends text as it is, from a notification. False when there is none.
    pub(super) fn send_plain(self: &Arc<Self>, account: AccountId, channel: Snowflake, text: &str) -> bool {
        let Some(limit) = self.lock().aside(account, |inner| message_limit(inner)) else { return false };
        let drafts: Vec<Draft> = compose::split_message(text.trim(), limit)
            .into_iter()
            .map(|text| Draft { text, reply_to: None, mention: true, files: Vec::new() })
            .collect();
        let any = !drafts.is_empty();
        self.send_all(account, channel, drafts);
        any
    }

    /// The text of an edit as it will be sent; none when it is too long.
    pub(super) fn edited_text(&self, typed: &str, tokens: Vec<(String, String)>, clean: bool) -> Option<String> {
        let mut content = self.outgoing(typed, tokens);
        if clean {
            content = link_tracking::strip_tracking(&content);
        }
        let limit = self.message_limit();
        if compose::split_message(&content, limit).len() > 1 {
            self.notice(format!("Edits are limited to {limit} characters"));
            return None;
        }
        (!content.is_empty()).then_some(content)
    }

    pub(super) fn outgoing(&self, typed: &str, mut tokens: Vec<(String, String)>) -> String {
        compose::longest_first(&mut tokens);
        let inner = self.lock();
        let emoji = inner.session.as_ref().map_or_else(Vec::new, |session| {
            session.store.read(|state| compose::server_emoji(state, guild_of(session), has_nitro(session)))
        });
        compose::outgoing(typed, &tokens, &emoji)
    }

    pub(super) fn message_limit(&self) -> usize {
        message_limit(&self.lock())
    }

    /// Sending here waits until `wait` is over, which the interface shows.
    pub(super) fn start_slowmode(&self, account: AccountId, channel: Snowflake, wait: Duration) {
        let mut inner = self.lock();
        if inner.account != Some(account) {
            return;
        }
        inner.talk.slow_until.insert(channel, Instant::now() + wait);
        drop(inner);
        self.mark(changed::MESSAGES);
    }

    /// A message was refused for another reason: nothing to wait for.
    pub(super) fn clear_slowmode(&self, account: AccountId, channel: Snowflake) {
        let cleared = {
            let mut inner = self.lock();
            inner.account == Some(account) && inner.talk.slow_until.remove(&channel).is_some()
        };
        if cleared {
            self.mark(changed::MESSAGES);
        }
    }

    // -- pickers -------------------------------------------------------------

    /// As the web client when its emoji picker opens in a server: once a
    /// session, and the answer is not used.
    fn ask_top_emojis(&self) {
        let guild = {
            let mut inner = self.lock();
            let Some(guild) = inner.session.as_ref().and_then(guild_of) else { return };
            if !inner.talk.asked_top_emojis.insert(guild) {
                return;
            }
            guild
        };
        self.quietly(move |http| async move { http.top_emojis(guild).await.map(|_| ()) });
    }

    fn send_gif(self: &Arc<Self>, channel: Snowflake, gif: Gif, query: String, favorite: bool) {
        let starred = self.lock().talk.favorites.iter().flatten().any(|known| known.url == gif.url || (!gif.src.is_empty() && known.src == gif.src));
        if starred {
            gif_search::sent(&gif);
            gif_search::found_by(&gif, &query);
        }
        // A trending or searched GIF is reported as picked just before it is
        // sent, as the web client does.
        if !favorite && !gif.id.is_empty() {
            let id = gif.id;
            self.quietly(move |http| async move { http.select_gif(&id, &query).await });
        }
        self.act("Could not send the GIF", move |http| async move {
            http.send_message(channel, &gif.url, None).await.map(|_| ())
        });
    }

    fn set_favorite_gif(self: &Arc<Self>, gif: Gif, favorite: bool) {
        let is = |known: &Gif| known.url == gif.url || (!gif.src.is_empty() && known.src == gif.src);
        let (account, before) = {
            let mut inner = self.lock();
            let before = inner.talk.favorites.clone();
            if let Some(known) = &mut inner.talk.favorites {
                known.retain(|known| !is(known));
                if favorite {
                    known.insert(0, gif.clone());
                }
            }
            (inner.account, before)
        };
        let Some(http) = self.http() else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let src = if gif.src.is_empty() { &gif.url } else { &gif.src };
            let format =
                if gif.video { kc_http::FAVORITE_GIF_FORMAT_VIDEO } else { kc_http::FAVORITE_GIF_FORMAT_IMAGE };
            if let Err(error) = http.set_favorite_gif(&gif.url, src, format, gif.width, gif.height, favorite).await {
                {
                    let mut inner = shared.lock();
                    if inner.account != account {
                        return;
                    }
                    inner.talk.favorites = before;
                }
                shared.notice(format!("Could not change the favorite: {error}"));
                shared.say(json!({"type": "favorites"}));
            }
        });
    }

    /// Stickers under headings: this server's, other servers' with Nitro,
    /// then Discord's own once they are known.
    fn stickers(&self) -> Value {
        let inner = self.lock();
        let Some(session) = &inner.session else { return json!([]) };
        let here = guild_of(session);
        let nitro = has_nitro(session);
        let choice = |sticker: &kc_state::Sticker| {
            json!({
                "id": sticker.id.to_string(), "name": sticker.name, "tags": sticker.tags,
                "sticker": to_json(view::Sticker::new(sticker.id, sticker.format_type, &sticker.name)),
            })
        };
        let mut groups: Vec<Value> = session.store.read(|state| {
            let mut guilds: Vec<_> =
                state.ordered_guilds().into_iter().filter(|guild| nitro || Some(guild.id) == here).collect();
            guilds.sort_by_key(|guild| Some(guild.id) != here);
            guilds
                .into_iter()
                .map(|guild| {
                    let stickers: Vec<Value> =
                        guild.stickers.iter().filter(|sticker| sticker.available).map(choice).collect();
                    json!({"name": guild.name, "stickers": stickers})
                })
                .collect()
        });
        for pack in inner.talk.packs.iter().flat_map(|packs| packs.iter()) {
            groups.push(json!({"name": pack.name, "stickers": pack.stickers.iter().map(choice).collect::<Vec<_>>()}));
        }
        groups.retain(|group| group["stickers"].as_array().is_some_and(|stickers| !stickers.is_empty()));
        Value::Array(groups)
    }

    fn forward(self: &Arc<Self>, channel: Snowflake, message: Snowflake, to: Vec<Snowflake>, note: String) {
        let guild = self.guild_of_channel(channel);
        let Some(http) = self.http() else { return };
        let note = note.trim().to_owned();
        let shared = self.clone();
        self.runtime.spawn(async move {
            let to = &to[..to.len().min(forward::MAX_DESTINATIONS)];
            let mut failed = 0;
            for destination in to {
                let forward = Outgoing { forward: Some((guild, channel, message)), ..Outgoing::default() };
                if http.send(*destination, &forward).await.is_err() {
                    failed += 1;
                    continue;
                }
                if !note.is_empty() {
                    let text = Outgoing { content: note.clone(), ..Outgoing::default() };
                    let _ = http.send(*destination, &text).await;
                }
            }
            shared.notice(match failed {
                0 if to.len() == 1 => "Forwarded".to_owned(),
                0 => format!("Forwarded to {} places", to.len()),
                failed => format!("Could not forward to {failed} of {}", to.len()),
            });
        });
    }

    // -- moving about --------------------------------------------------------

    fn jump(self: &Arc<Self>, channel: Snowflake, message: Snowflake) {
        let http = {
            let mut inner = self.lock();
            let inner = &mut *inner;
            let Some(session) = &inner.session else { return };
            if session.store.read(|state| state.messages.get(&channel).is_some_and(|buffer| buffer.get(message).is_some())) {
                self.mark(changed::MESSAGES);
                return self.say(json!({"type": "jump", "channel": channel.to_string(), "message": message.to_string()}));
            }
            // Its newest messages are on their way: looked for among them first.
            if session.history.get(&channel).is_some_and(|history| history.loading) {
                inner.talk.jump = Some((channel, message));
                return;
            }
            session.http.clone()
        };
        let account = self.lock().account;
        let shared = self.clone();
        self.runtime.spawn(async move {
            let messages = match http.messages_around(channel, AROUND, message).await {
                Ok(messages) => messages,
                Err(error) => return shared.notice(format!("Could not load that message: {error}")),
            };
            let found = messages.iter().any(|known| known.id == message);
            {
                let mut inner = shared.lock();
                if inner.account != account {
                    return;
                }
                let Some(session) = &mut inner.session else { return };
                session.store.write(|state| state.load_around(channel, messages));
                session.history.insert(channel, Default::default());
            }
            shared.mark(changed::MESSAGES);
            if found {
                shared.say(json!({"type": "jump", "channel": channel.to_string(), "message": message.to_string()}));
            } else {
                shared.notice("Couldn't find that message.");
            }
        });
    }

    fn load_newer(self: &Arc<Self>, channel: Snowflake) {
        let (http, newest, page, account) = {
            let mut inner = self.lock();
            let page = pages::scroll_page(inner.window_height);
            let account = inner.account;
            let Some(session) = &mut inner.session else { return };
            let newest = session.store.read(|state| {
                let buffer = state.messages.get(&channel).filter(|buffer| buffer.is_detached())?;
                buffer.messages().iter().rfind(|message| message.send_state == SendState::Sent).map(|message| message.id)
            });
            let Some(newest) = newest else { return };
            let history = session.history.entry(channel).or_default();
            if history.loading {
                return;
            }
            history.loading = true;
            (session.http.clone(), newest, page, account)
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = http.messages_after(channel, page, newest).await;
            {
                let mut inner = shared.lock();
                if inner.account != account {
                    return;
                }
                let Some(session) = &mut inner.session else { return };
                session.history.entry(channel).or_default().loading = false;
                if let Ok(messages) = &result {
                    let full = messages.len() >= usize::from(page);
                    session.store.write(|state| state.load_newer(channel, messages.clone(), full));
                }
            }
            shared.mark(changed::MESSAGES);
            match result {
                Ok(_) => shared.read_open_channel(),
                Err(error) => shared.notice(format!("Could not load newer messages: {error}")),
            }
        });
    }

    fn jump_to_present(self: &Arc<Self>, channel: Snowflake) {
        {
            let mut inner = self.lock();
            let limit = pages::initial_page(inner.window_height);
            let Some(account) = inner.account else { return };
            let Some(session) = &mut inner.session else { return };
            session.store.write(|state| state.messages.remove(&channel));
            session.history.insert(channel, Default::default());
            session.history.entry(channel).or_default().loading = true;
            self.command(session::Command::FetchHistory {
                account,
                http: session.http.clone(),
                store: session.store.clone(),
                channel,
                limit,
            });
        }
        self.mark(changed::MESSAGES);
    }

    // -- searching -----------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    async fn search(
        &self,
        http: &HttpClient,
        channel: Snowflake,
        text: &str,
        tab: &str,
        sort: &str,
        offset: u32,
        width: i32,
        scale: f32,
    ) -> Result<Value, String> {
        let guild = self.guild_of_channel(channel);
        let scope = guild.map_or(Scope::Channel(channel), Scope::Guild);
        let (filters, problems) = {
            let inner = self.lock();
            let session = inner.session.as_ref().ok_or("Not connected")?;
            session.store.read(|state| search::resolve(state, text, guild, Some(channel), &day_bounds))
        };
        if let Some(problem) = problems.first() {
            return Err(problem.clone());
        }
        let tab = Tab::ALL.into_iter().find(|known| known.label() == tab).unwrap_or_default();
        let sort = Sort::ALL.into_iter().find(|known| known.label() == sort).unwrap_or_default();
        if filters.is_empty() && tab == Tab::Messages {
            return Ok(json!({"total": 0, "next": 0, "found": []}));
        }
        for tries in 0..=INDEXING_TRIES {
            if tries > 0 {
                tokio::time::sleep(INDEXING_PAUSE).await;
            }
            let page = http
                .search(scope, &filters.params, tab, sort, offset)
                .await
                .map_err(|error| error.to_string())?;
            if !page.indexing {
                let found = self.draw(|session| to_json(parts::found(session, &page.messages, width, scale)));
                return Ok(json!({
                    "total": page.total, "next": offset + page.messages.len() as u32, "found": found,
                }));
            }
        }
        Err("Discord is still indexing these messages. Try again in a minute.".to_owned())
    }

    /// Filters to add, or values for the one being typed: each with the text
    /// it puts in place of the word at the cursor.
    fn search_hints(&self, text: &str, cursor: usize) -> Value {
        // Kotlin's cursor counts UTF-16 units.
        let mut left = cursor;
        let at = text
            .char_indices()
            .find(|(_, ch)| {
                let before = left == 0;
                left = left.saturating_sub(ch.len_utf16());
                before
            })
            .map_or(text.len(), |(index, _)| index);
        let (start, word) = search::token_at(text, at);
        let inner = self.lock();
        let Some(session) = &inner.session else { return json!([]) };
        let Some(channel) = session.selected_channel else { return json!([]) };
        let guild = session.store.read(|state| state.channels.get(&channel)?.guild_id);
        let found: Vec<(String, String, String)> = match word.split_once(':') {
            None => search::key_suggestions(&word, guild.is_some())
                .into_iter()
                .map(|(insert, about)| (insert.clone(), about, insert))
                .collect(),
            Some((key, typed)) => {
                let typed = typed.trim_matches('"').to_lowercase();
                let add = |value: &str| format!("{key}:{} ", search::quote(value));
                let list = |values: &[&str]| -> Vec<(String, String, String)> {
                    values
                        .iter()
                        .filter(|value| value.to_lowercase().starts_with(&typed))
                        .map(|value| ((*value).to_owned(), String::new(), add(value)))
                        .collect()
                };
                match search::KEYS.iter().find(|(name, _)| *name == key).map(|(_, key)| *key) {
                    Some(search::Key::From | search::Key::Mentions) => session.store.read(|state| {
                        compose::word_matches(state, guild, channel, false, '@', &typed)
                            .into_iter()
                            .map(|person| (person.title, person.detail.clone(), add(&person.detail)))
                            .collect()
                    }),
                    Some(search::Key::In) => session.store.read(|state| {
                        compose::word_matches(state, guild, channel, false, '#', &typed)
                            .into_iter()
                            .map(|place| {
                                let name = place.display.trim_start_matches('#').to_owned();
                                (place.display.clone(), String::new(), add(&name))
                            })
                            .collect()
                    }),
                    Some(search::Key::Has) => list(&Has::ALL.map(|has| has.label())),
                    Some(search::Key::Pinned) => list(&["true", "false"]),
                    Some(search::Key::AuthorType) => list(&["user", "bot", "webhook"]),
                    Some(search::Key::Before | search::Key::After | search::Key::During) => {
                        list(&["today", "yesterday"])
                    }
                    _ => Vec::new(),
                }
            }
        };
        let from = text[..start].encode_utf16().count();
        found
            .into_iter()
            .map(|(title, detail, insert)| json!({"title": title, "detail": detail, "insert": insert, "from": from, "to": cursor}))
            .collect()
    }
}

fn picked(chosen: &[(String, String, Value)], option: &str, shown: &str) -> Option<Value> {
    chosen.iter().find(|(name, display, _)| name == option && display == shown).map(|(.., value)| value.clone())
}

/// As the web client asks: in a server its commands and the user's own apps
/// together, in a DM only the user's own.
async fn look_up_commands(http: &HttpClient, scope: CommandScope) -> CommandIndex {
    let in_server = matches!(scope, CommandScope::Guild(_));
    let (mut index, mine) = if in_server {
        let (place, mine) = tokio::join!(http.command_index(scope), http.command_index(CommandScope::User));
        (place.unwrap_or_default(), mine)
    } else {
        (CommandIndex::default(), http.command_index(CommandScope::User).await)
    };
    if let Ok(mut mine) = mine {
        let here: &[u8] = if in_server { &[context::GUILD] } else { &[context::BOT_DM, context::PRIVATE_CHANNEL] };
        mine.commands.retain(|command| command.user_installed_usable_in(here));
        index.merge(mine);
    }
    index
}

/// Uploads a file; its name on Discord's side.
async fn upload_one(http: &HttpClient, channel: Snowflake, file: &Upload) -> Result<Value, String> {
    let mut uploaded = upload(http, channel, std::slice::from_ref(file)).await?;
    let _ = std::fs::remove_file(&file.path);
    Ok(uploaded[0]["uploaded_filename"].take())
}

/// The ids around a typed day (`2026-01-31`, `today`, `yesterday`), in the
/// phone's timezone: its first, and the next day's.
fn day_bounds(text: &str) -> Option<(Snowflake, Option<Snowflake>)> {
    let text = text.trim().to_ascii_lowercase();
    let (year, month, day) = match text.as_str() {
        "today" | "yesterday" => {
            let now = i64::try_from(kc_state::time::unix_millis_now() / 1000).ok()? as libc::time_t;
            // SAFETY: both pointers are to locals that live through the call.
            let mut date: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&now, &mut date) };
            (date.tm_year + 1900, date.tm_mon + 1, date.tm_mday - i32::from(text == "yesterday"))
        }
        _ => {
            let parts: Vec<&str> = text.split(['-', '/', '.']).collect();
            let [year, month, day] = parts.as_slice() else { return None };
            let date: (i32, i32, i32) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
            if !(1970..=9999).contains(&date.0) || !(1..=12).contains(&date.1) || !(1..=31).contains(&date.2) {
                return None;
            }
            date
        }
    };
    let midnight = |day: i32| {
        // SAFETY: a zeroed `tm` is valid, and mktime only reads and fills it.
        let mut date: libc::tm = unsafe { std::mem::zeroed() };
        (date.tm_year, date.tm_mon, date.tm_mday, date.tm_isdst) = (year - 1900, month - 1, day, -1);
        let unix = unsafe { libc::mktime(&mut date) };
        // Not a day of that month: it became one of the next.
        (unix != -1).then_some((unix as i64, date.tm_mday))
    };
    let (start, landed) = midnight(day)?;
    if day >= 1 && landed != day {
        return None;
    }
    Some((search::snowflake_of(start), midnight(day + 1).map(|(next, _)| search::snowflake_of(next))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_runs_from_midnight_to_midnight() {
        // Starting sets the timezone, for the whole process: not while this counts.
        let _app = app();
        let (start, next) = day_bounds("2026-01-31").unwrap();
        let hours = (next.unwrap().timestamp() - start.timestamp()) / 3_600_000;
        assert!((23..=25).contains(&hours), "{hours}");
        assert_eq!(day_bounds("2026-02-31"), None);
        assert_eq!(day_bounds("soon"), None);
        assert!(day_bounds("yesterday").unwrap().0 < day_bounds("today").unwrap().0);
    }

    #[test]
    fn places_in_text_are_counted_as_kotlin_does() {
        assert_eq!(units("a😀b", 2), 3);
        assert_eq!(units("ab", 9), 2);
    }

    /// An app with a made-up server and DM, and what it told the interface.
    /// Nothing is asked of Discord: no session is started.
    fn app() -> (crate::app::App, std::sync::mpsc::Receiver<Value>) {
        let folder = crate::app::test_folder();
        let (tell, told) = std::sync::mpsc::channel();
        let config = json!({"files": folder, "cache": folder, "timezone": "Europe/Paris", "offline": true});
        let app = crate::app::App::start(&config.to_string(), move |event| {
            let _ = tell.send(serde_json::from_str(event).unwrap());
        });
        let mut session = Session::new(kc_core::account::Account {
            user_id: None,
            token: kc_core::Token::new("not-a-token"),
            label: None,
        });
        let me = serde_json::from_value(json!({"id": "3", "username": "robin"})).unwrap();
        session.store.write(|state| state.me = Some(me));
        session.store.apply("GUILD_CREATE", &json!({
            "id": "5", "name": "Garden Club", "owner_id": "1", "roles": [{"id": "5", "name": "@everyone", "permissions": "3072"},
                {"id": "7", "name": "Growers", "permissions": "0"}],
            "channels": [{"id": "10", "type": 0, "name": "general"}, {"id": "11", "type": 0, "name": "roses", "rate_limit_per_user": 30}],
            "emojis": [{"id": "55", "name": "bee", "available": true}],
            "members": [{"user": {"id": "2", "username": "ann", "global_name": "Ann"}, "roles": []}],
        }));
        session.selected_guild = Some(Snowflake(5));
        session.dm_mode = false;
        session.selected_channel = Some(Snowflake(10));
        app.shared.lock().account = Some(1);
        app.shared.lock().session = Some(session);
        (app, told)
    }

    fn ask(app: &crate::app::App, request: Value) -> Value {
        serde_json::from_str(&app.call(&request.to_string())).unwrap()
    }

    fn events(told: &std::sync::mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
        told.try_iter().filter(|event| event["type"] == kind).collect()
    }

    #[test]
    fn people_channels_and_emoji_are_suggested_where_the_word_is() {
        let (app, _told) = app();
        let person = ask(&app, json!({"do": "complete", "before": "😀 hi @an"}));
        assert_eq!(person["items"][0]["raw"], "<@2>");
        assert_eq!(person["items"][0]["display"], "@Ann");
        // The emoji counts twice, as it does in Kotlin.
        assert_eq!((&person["items"][0]["from"], &person["items"][0]["to"]), (&json!(6), &json!(9)));
        assert_eq!(ask(&app, json!({"do": "complete", "before": "see #ros"}))["items"][0]["raw"], "<#11>");
        assert_eq!(ask(&app, json!({"do": "complete", "before": ":bee"}))["items"][0]["raw"], "<:bee:55>");
        assert_eq!(ask(&app, json!({"do": "complete", "before": "plain words"})), Value::Null);
    }

    #[test]
    fn a_command_is_suggested_taken_apart_and_kept_when_incomplete() {
        let (app, told) = app();
        let index = CommandIndex::from_value(&json!({
            "applications": [{"id": "70", "name": "Gardener"}],
            "application_commands": [{"id": "71", "application_id": "70", "version": "1", "type": 1, "name": "water",
                "description": "Waters a plant", "options": [{"type": 3, "name": "plant", "description": "Which", "required": true}]}],
        }));
        app.shared.lock().talk.commands.insert(CommandScope::Guild(Snowflake(5)), (Arc::new(index), Instant::now()));
        let found = ask(&app, json!({"do": "complete", "before": "/wat"}));
        assert_eq!(found["items"][0]["title"], "/water", "{found}");
        // A needed option is missing: said so, and the text stays.
        let sent = ask(&app, json!({"do": "send", "channel": "10", "text": "/water", "replyTo": null}));
        assert_eq!(sent, false);
        let told = events(&told, "notice");
        assert!(told[0]["text"].as_str().unwrap().starts_with("/water:"), "{told:?}");
        assert_eq!(app.shared.run_command_line(Snowflake(10), "/shrug fine".into(), ""), Err("fine ¯\\_(ツ)_/¯".into()));
        assert_eq!(app.shared.run_command_line(Snowflake(10), "/nothing".into(), ""), Err("/nothing".into()));
    }

    #[test]
    fn slowmode_keeps_the_text_and_says_when() {
        let (app, told) = app();
        let account = app.shared.lock().account.unwrap();
        app.shared.start_slowmode(account, Snowflake(11), Duration::from_secs(20));
        assert_eq!(ask(&app, json!({"do": "send", "channel": "11", "text": "again", "replyTo": null})), false);
        assert_eq!(events(&told, "notice")[0]["text"], "Slowmode is on: you can send again in 20 s");
        let chat = ask(&app, json!({"do": "chat", "channel": "11", "width": 300, "scale": 2.0}));
        assert_eq!(chat["slowmode"], 30);
        assert!(chat["slowUntil"].as_u64().unwrap() > kc_state::time::unix_millis_now());
    }

    #[test]
    fn an_apps_form_is_told_field_by_field() {
        let (app, told) = app();
        app.shared.open_form(&json!({
            "id": "80", "custom_id": "plan", "title": "Plan", "application": {"id": "70", "name": "Gardener"},
            "components": [
                {"type": 1, "components": [{"type": 4, "custom_id": "name", "label": "Name", "style": 1, "max_length": 20}]},
                {"type": 10, "content": "Fill it in."},
                {"type": 18, "label": "Who", "component": {"type": 6, "custom_id": "who", "required": false}},
            ],
        }));
        let form = &events(&told, "form")[0]["form"];
        assert_eq!(form["text"], "Fill it in.");
        assert_eq!((&form["fields"][0]["kind"], &form["fields"][0]["max"]), (&json!("text"), &json!(20)));
        let roles = form["fields"][1]["choices"].as_array().unwrap();
        assert!(roles.iter().any(|role| role["label"] == "@Growers"), "{roles:?}");
        assert_eq!(app.shared.lock().talk.form.as_ref().unwrap().fields.len(), 2);
    }

    #[test]
    fn a_search_box_offers_filters_and_values() {
        let (app, _told) = app();
        let hints = ask(&app, json!({"do": "searchHints", "text": "cats fr", "cursor": 7}));
        assert_eq!((&hints[0]["insert"], &hints[0]["from"]), (&json!("from:"), &json!(5)), "{hints}");
        let hints = ask(&app, json!({"do": "searchHints", "text": "from:an", "cursor": 7}));
        assert_eq!(hints[0]["insert"], "from:ann ");
        let hints = ask(&app, json!({"do": "searchHints", "text": "has:im", "cursor": 6}));
        assert_eq!(hints[0]["insert"], "has:Image ");
    }

    #[test]
    fn a_message_loaded_is_shown_at_once() {
        let (app, told) = app();
        let say = json!({"id": "90", "channel_id": "10", "type": 0, "content": "hi <@2>", "timestamp": "2026-12-22T10:00:00+00:00",
            "author": {"id": "2", "username": "ann", "global_name": "Ann"}});
        app.shared.lock().session.as_ref().unwrap().store.apply("MESSAGE_CREATE", &say);
        ask(&app, json!({"do": "jump", "channel": "10", "message": "90"}));
        assert_eq!(events(&told, "jump")[0]["message"], "90");
        let edit = ask(&app, json!({"do": "editText", "channel": "10", "message": "90"}));
        assert_eq!(edit, json!({"text": "hi @Ann", "tokens": [["@Ann", "<@2>"]]}));
    }
}
