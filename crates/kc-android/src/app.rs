//! The phone's side of what kc-ui's `AppState` does on the desktop: it owns
//! the account's session, turns the interface's requests into the same
//! commands in the same order, and says what changed.
//!
//! One account at a time so far. The token comes from Kotlin (which keeps it
//! encrypted with a Keystore key) and goes back to it once, on signing in; it
//! is never written to disk or logged here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use kc_app::login::{self, Failure, Feedback, Next, Step};
use kc_app::session::{self, AccountId, Command, ConnState, Session, UiEvent};
use kc_app::web_video::{self, WebVideo};
use kc_app::{captcha, pages};
use kc_core::account::Account;
use kc_core::{Snowflake, Token};
use kc_gateway::link::{self, Pulse};
use kc_http::auth::{AuthClient, AuthResponse, Password};
use kc_http::client::CaptchaAnswer;
use kc_http::{Error, Outgoing};
use kc_state::{Channel, Message, SendState, StoreEvent};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

use crate::notify::{self, Notice, Seen};
use crate::view;

mod call_sounds;
mod calls;
mod account;
mod accounts;
mod add_app;
mod admin;
mod board;
mod cards;
mod chat;
mod drafts;
mod log;
mod nitro;
mod people;
mod servers;
mod privacy;
mod share;
mod soundboard;
mod stage;
mod threads;
#[cfg(test)]
mod admin_tests;
#[cfg(test)]
mod people_tests;
#[cfg(test)]
mod gif_tests;
#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod share_tests;
#[cfg(test)]
mod thread_tests;

/// How long changes gather before the interface hears of them, so a burst
/// (READY, a busy channel) is drawn once.
const GATHER: Duration = Duration::from_millis(30);
/// Typing notices, read marks and the typing line keep the desktop's times.
const TYPING_THROTTLE: Duration = Duration::from_secs(8);
const TYPING_TIMEOUT: Duration = Duration::from_secs(10);
const ACK_DELAY: Duration = Duration::from_secs(3);
/// How long a reply from a notification waits for the connection.
const REPLY_PATIENCE: Duration = Duration::from_secs(20);

/// What changed, as bits; the names go to Kotlin.
mod changed {
    pub const SESSION: u32 = 1;
    pub const SERVERS: u32 = 1 << 1;
    pub const CHANNELS: u32 = 1 << 2;
    pub const DMS: u32 = 1 << 3;
    pub const MESSAGES: u32 = 1 << 4;
    pub const TYPING: u32 = 1 << 5;
    pub const LOGIN: u32 = 1 << 6;
    pub const LISTS: u32 = SERVERS | CHANNELS | DMS;
    /// The member list on screen.
    pub const MEMBERS: u32 = 1 << 7;
    /// Friends, requests and those blocked.
    pub const PEOPLE: u32 = 1 << 8;
    /// The profile on screen.
    pub const PROFILE: u32 = 1 << 9;
    pub const INBOX: u32 = 1 << 10;
    /// A server's or channel's settings on screen.
    pub const ADMIN: u32 = 1 << 11;
    /// The other person of the open DM.
    pub const PARTNER: u32 = 1 << 12;
    /// Something of Discord's shop, or a server behind a tag, is here.
    pub const SHOP: u32 = 1 << 13;
    /// The fonts of names.
    pub const FONTS: u32 = 1 << 14;
    pub const ALL: u32 = (1 << 15) - 1;
    pub const NAMES: [(u32, &str); 15] = [
        (SESSION, "session"),
        (SERVERS, "servers"),
        (CHANNELS, "channels"),
        (DMS, "dms"),
        (MESSAGES, "messages"),
        (TYPING, "typing"),
        (LOGIN, "login"),
        (MEMBERS, "members"),
        (PEOPLE, "people"),
        (PROFILE, "profile"),
        (INBOX, "inbox"),
        (ADMIN, "admin"),
        (PARTNER, "partner"),
        (SHOP, "shop"),
        (FONTS, "fonts"),
    ];
}

/// A request from the interface.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Request {
    /// A newer version of the app, see `updates`.
    LookForUpdate,
    /// Answered with what is new in this version.
    ReleaseNotes,
    FetchUpdate { path: std::path::PathBuf },
    StopUpdate,

    /// Name, address, telephone and two-factor of the account shown.
    OwnAccount,
    /// Something Kotlin wants in the log.
    Log { text: String },
    /// This run's log, or the last one's: `{"text", "cut"}`, or none.
    LogText { last: bool },
    /// Both in one file.
    LogFile { path: std::path::PathBuf },

    /// Whether the app is in front.
    Focus { focused: bool },
    /// The height of the app's window, in dp.
    Window { height: i32 },

    LoginOpen,
    LoginPassword { login: String, password: String },
    LoginCode { code: String },
    LoginSms,
    LoginToken { token: String },
    /// The captcha's answer; none when it was closed.
    LoginCaptcha { key: Option<String> },
    LoginCancel,
    Login,

    Session,
    Servers,
    Channels { server: Snowflake },
    Dms,
    /// Opening a server: answers the channel to show in it.
    OpenServer { server: Snowflake },
    OpenChannel { channel: Snowflake },
    /// Whether the open channel is on screen (`shown`), and its newest
    /// message with it (`reading`).
    Reading { reading: bool, shown: bool },
    Chat { channel: Snowflake, width: i32, scale: f32 },
    Older { channel: Snowflake },
    Typing,
    TypingLine,
    Send {
        channel: Snowflake,
        text: String,
        reply_to: Option<Snowflake>,
        /// Whether a reply pings who it answers.
        #[serde(default = "yes")]
        mention: bool,
        /// What was completed in the text: what it shows, and what that is
        /// sent as.
        #[serde(default)]
        tokens: Vec<(String, String)>,
        #[serde(default)]
        files: Vec<Upload>,
        /// Whether trackers are taken off the links.
        #[serde(default = "yes")]
        clean: bool,
        /// Too long for one message: send several, as was chosen.
        #[serde(default)]
        split: bool,
    },
    Edit {
        channel: Snowflake,
        message: Snowflake,
        text: String,
        #[serde(default)]
        tokens: Vec<(String, String)>,
        #[serde(default = "yes")]
        clean: bool,
    },
    Delete { channel: Snowflake, message: Snowflake },
    React {
        channel: Snowflake,
        message: Snowflake,
        /// `name:id` for a server's emoji, the character otherwise.
        emoji: String,
        add: bool,
        /// Whether a reaction already there was tapped.
        inline: bool,
    },
    /// The emoji to react with here.
    Emojis,
    /// The page a website's video plays in, calling `tell` (JavaScript) with
    /// what the player says; and what that means.
    WebPage { video: WebVideo, tell: String },
    WebTold { text: String },
    Retry { channel: Snowflake, nonce: String },
    Discard { channel: Snowflake, nonce: String },

    /// The network in use: another name is another network, none is none.
    Network { id: Option<String> },
    /// The phone was woken for the connection.
    Awake,
    /// The channels of an account with a notification up, once after a start.
    Notified { account: Option<String>, channels: Vec<Snowflake> },
    /// A reply written in a notification.
    Reply { account: Option<String>, channel: Snowflake, text: String },
    MarkRead { account: Option<String>, channel: Snowflake },
    /// The server a channel is in.
    ServerOf { channel: Snowflake },

    #[serde(untagged)]
    Account(accounts::Request),
    #[serde(untagged)]
    Nitro(nitro::Request),
    #[serde(untagged)]
    People(people::Request),
    #[serde(untagged)]
    Server(servers::Request),
    #[serde(untagged)]
    Admin(admin::Request),
    #[serde(untagged)]
    Call(calls::Request),
    #[serde(untagged)]
    Stage(stage::Request),
    #[serde(untagged)]
    Privacy(privacy::Request),
    #[serde(untagged)]
    Soundboard(soundboard::Request),
    #[serde(untagged)]
    Thread(threads::Request),
    #[serde(untagged)]
    Talk(chat::Request),
}

/// Where the tests' apps keep their files: one place for all of them, as
/// starting an app sets it for the whole process.
#[cfg(test)]
fn test_folder() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("kc-android-tests-{}", std::process::id()))
}

/// Held by a test that sets volumes: they are in one file for all of them.
#[cfg(test)]
static VOLUMES: Mutex<()> = Mutex::new(());

fn yes() -> bool {
    true
}

/// A file picked to send, copied where only this app can read it. The copy
/// goes once it is sent or given up.
#[derive(Clone, Deserialize)]
struct Upload {
    path: String,
    name: String,
    size: u64,
    /// A picture's size, to show it while it is sent.
    width: Option<u32>,
    height: Option<u32>,
}

/// What a message that is not confirmed yet was made from, to try it again.
#[derive(Clone)]
struct Draft {
    text: String,
    reply_to: Option<Snowflake>,
    mention: bool,
    files: Vec<Upload>,
}

impl Draft {
    fn forget_files(&self) {
        for file in &self.files {
            let _ = std::fs::remove_file(&file.path);
        }
    }
}

/// An ack already sent for a channel, and whether another waits.
struct AckSlot {
    sent_at: Instant,
    sent: Snowflake,
    waiting: bool,
}

/// The sign-in form.
struct SignIn {
    step: Step,
    feedback: Feedback,
    busy: bool,
    client: Option<Arc<AuthClient>>,
    /// Counts attempts, so an answer to a cancelled one is dropped.
    attempt: u64,
    captcha: Option<oneshot::Sender<Option<String>>>,
}

impl Default for SignIn {
    fn default() -> Self {
        Self {
            step: Step::Credentials,
            feedback: Feedback::default(),
            busy: false,
            client: None,
            attempt: 0,
            captcha: None,
        }
    }
}

struct Inner {
    /// The account in front, and what Kotlin calls it.
    account: Option<AccountId>,
    key: String,
    session: Option<Session>,
    /// The others signed in.
    parked: HashMap<AccountId, accounts::Side>,
    sign_in: SignIn,
    acks: HashMap<Snowflake, AckSlot>,
    /// Failed or unconfirmed sends, to try again: text and reply target.
    unsent: HashMap<String, Draft>,
    window_height: i32,
    focused: bool,
    reading: bool,
    /// Whether the open channel's chat is what the app shows.
    shown: bool,
    /// The forum whose posts are listed, where the chat is not over them.
    forum: Option<Snowflake>,
    network: Option<String>,
    /// Channels that may have a notification up.
    notified: HashSet<Snowflake>,
    /// Messages told of lately, so none is told twice.
    told: VecDeque<Snowflake>,
    seen: Seen,
    calls: calls::Calls,
    talk: chat::Talk,
    kept: drafts::Kept,
    people: people::People,
    shop: nitro::Shop,
    /// The sounds to play in a call.
    board: soundboard::Board,
    /// The privacy settings on their way to Discord.
    privacy: HashMap<AccountId, privacy::Saving>,
    servers: servers::Servers,
    admin: admin::Admin,
}

struct Shared {
    inner: Mutex<Inner>,
    commands: async_channel::Sender<Command>,
    /// What was asked of which account's call.
    #[cfg(test)]
    sent: Mutex<Vec<(AccountId, &'static str)>>,
    runtime: tokio::runtime::Handle,
    tell: Box<dyn Fn(&str) + Send + Sync>,
    dirty: AtomicU32,
    wake: Notify,
    /// A session became ready.
    ready: Notify,
    /// Where the newest message seen is written down.
    seen_file: PathBuf,
}

pub struct App {
    shared: Arc<Shared>,
    runtime: tokio::runtime::Runtime,
}

impl App {
    /// Starts the core. `config` is `{"files", "cache", "timezone"}`, with
    /// `"focused": false` when no screen is up yet (and
    /// `"offline": true` in tests, to ask nothing of discord.com); `tell`
    /// gets events as JSON, from any thread.
    pub fn start(config: &str, tell: impl Fn(&str) + Send + Sync + 'static) -> Self {
        let config: Value = serde_json::from_str(config).unwrap_or_default();
        // The phone has none of the desktop's folders or its timezone file.
        for (variable, value) in [
            ("XDG_CONFIG_HOME", &config["files"]),
            ("XDG_DATA_HOME", &config["files"]),
            ("XDG_CACHE_HOME", &config["cache"]),
            ("TZ", &config["timezone"]),
        ] {
            if let Some(value) = value.as_str() {
                // SAFETY: set before this library starts a thread of its own
                // or reads the environment.
                unsafe { std::env::set_var(variable, value) };
            }
        }
        let focused = config["focused"] != false;
        kc_app::focus::set_window_focused(focused);
        kc_core::super_properties::set_app_focused(focused);

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("tokio runtime");
        log::start(runtime.handle());
        // As the desktop at launch: the web client's build number and
        // Chrome's version, last known first, then the live ones.
        kc_core::super_properties::load_cached_build_number();
        let _ = kc_core::super_properties::launched_ms();
        if config["offline"] != true {
            runtime.spawn(kc_http::client::refresh_build_number());
            runtime.spawn(kc_http::client::refresh_chrome_version());
        }

        let (ui_tx, ui_rx) = async_channel::unbounded::<UiEvent>();
        let (commands, command_rx) = async_channel::unbounded::<Command>();
        session::spawn_dispatcher(&runtime, command_rx, ui_tx);
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                account: None,
                key: String::new(),
                session: None,
                parked: HashMap::new(),
                sign_in: SignIn::default(),
                acks: HashMap::new(),
                unsent: HashMap::new(),
                window_height: 800,
                focused,
                reading: false,
                shown: false,
                forum: None,
                network: None,
                notified: HashSet::new(),
                told: VecDeque::new(),
                seen: Seen::default(),
                calls: Default::default(),
                talk: Default::default(),
                kept: Default::default(),
                people: Default::default(),
                shop: Default::default(),
                board: Default::default(),
                privacy: Default::default(),
                servers: Default::default(),
                admin: Default::default(),
            }),
            commands,
            #[cfg(test)]
            sent: Mutex::default(),
            runtime: runtime.handle().clone(),
            tell: Box::new(tell),
            dirty: AtomicU32::new(0),
            wake: Notify::new(),
            ready: Notify::new(),
            seen_file: PathBuf::from(config["files"].as_str().unwrap_or_default()).join("newest-message"),
        });
        shared.lock().calls.sounds.offline = config["offline"] == true;
        let pulses = shared.clone();
        link::on_pulse(move |pulse| pulses.pulse(pulse));
        let events = shared.clone();
        runtime.spawn(async move {
            while let Ok(event) = ui_rx.recv().await {
                events.event(event);
            }
        });
        let changes = shared.clone();
        runtime.spawn(async move {
            loop {
                changes.wake.notified().await;
                tokio::time::sleep(GATHER).await;
                let bits = changes.dirty.swap(0, Ordering::AcqRel);
                let what: Vec<&str> = changed::NAMES
                    .iter()
                    .filter(|(bit, _)| bits & bit != 0)
                    .map(|(_, name)| *name)
                    .collect();
                if !what.is_empty() {
                    changes.say(json!({"type": "changed", "what": what}));
                }
            }
        });
        Self { shared, runtime }
    }

    /// One request, answered at once: what to draw, or `null` when there is
    /// nothing to say (what it leads to comes as events).
    pub fn call(&self, request: &str) -> String {
        match serde_json::from_str::<Request>(request) {
            Ok(request) => self.shared.request(request).to_string(),
            Err(error) => {
                // Where it went wrong, never the text (it may hold a
                // password).
                tracing::warn!(column = error.column(), "a request was not understood");
                "null".to_owned()
            }
        }
    }

    /// A picture's bytes. Blocks until they are in.
    pub fn media(&self, url: &str) -> Option<Vec<u8>> {
        self.runtime.block_on(kc_http::cdn::fetch(url)).ok()
    }

    /// Downloads a file to `path`, as the desktop does to save it. Blocks.
    pub fn save(&self, url: &str, path: &str) -> bool {
        let saved = self.runtime.block_on(kc_http::cdn::save(url, std::path::Path::new(path)));
        if let Err(error) = &saved {
            tracing::warn!(error = %error.to_string().replace(url, "the file"), "a file was not saved");
            let _ = std::fs::remove_file(path);
        }
        saved.is_ok()
    }

    /// Bytes `start..=end` of a video, after the whole file's length (8
    /// bytes, big-endian; 0 when the server did not say). Blocks.
    pub fn media_part(&self, url: &str, start: u64, end: u64) -> Option<Vec<u8>> {
        self.runtime.block_on(async {
            let mut piece = kc_http::cdn::fetch_range(url, &[], start, end).await.ok()?;
            let mut bytes = piece.total.unwrap_or(0).to_be_bytes().to_vec();
            // A server that ignores the range sends the file from its start.
            let most = usize::try_from(end - start + 1).ok()? + 8;
            while bytes.len() < most
                && let Some(more) = piece.next().await.ok()?
            {
                bytes.extend(more);
            }
            bytes.truncate(most);
            Some(bytes)
        })
    }
}

/// The account's pinned DMs, in order.
fn pins(state: &kc_state::State) -> Vec<Snowflake> {
    state.my_id().map(kc_app::dm_pins::pinned).unwrap_or_default()
}

fn to_json(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn say(&self, event: Value) {
        (self.tell)(&event.to_string());
    }

    fn notice(&self, text: impl Into<String>) {
        self.say(json!({"type": "notice", "text": text.into()}));
    }

    fn mark(&self, bits: u32) {
        self.dirty.fetch_or(bits, Ordering::AcqRel);
        self.wake.notify_one();
    }

    fn command(&self, command: Command) {
        #[cfg(test)]
        self.sent.lock().unwrap().extend(calls::told_to(&command));
        let _ = self.commands.try_send(command);
    }

    fn request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::ReleaseNotes => return json!(kc_http::updates::NOTES),
            Request::LookForUpdate => {
                let shared = self.clone();
                crate::updates::look(&self.runtime, move |event| shared.say(event));
            }
            Request::FetchUpdate { path } => {
                let shared = self.clone();
                crate::updates::fetch(&self.runtime, path, move |event| shared.say(event));
            }
            Request::StopUpdate => crate::updates::stop(),

            Request::Focus { focused } => self.set_focused(focused),
            Request::Window { height } => self.lock().window_height = height,

            Request::LoginOpen => self.open_login(),
            Request::LoginPassword { login, password } => self.sign_in(login, Password::new(password)),
            Request::LoginCode { code } => self.submit_code(&code),
            Request::LoginSms => self.send_sms(),
            Request::LoginToken { token } => self.sign_in_with_token(&token),
            Request::LoginCaptcha { key } => {
                let waiting = self.lock().sign_in.captcha.take();
                if let Some(waiting) = waiting {
                    let _ = waiting.send(key);
                }
            }
            Request::LoginCancel => {
                let mut inner = self.lock();
                let attempt = inner.sign_in.attempt + 1;
                inner.sign_in = SignIn {
                    attempt,
                    ..SignIn::default()
                };
                self.mark(changed::LOGIN);
            }
            Request::Login => return self.login_state(),

            Request::Session => return self.session_state(),
            Request::Servers => {
                self.watch_mutes();
                return self.draw(|session| to_json(session.store.read(view::servers)));
            }
            Request::Channels { server } => {
                let hidden = self.lock().admin.show_hidden;
                return self.draw(|session| {
                    let voice = session.voice.as_ref().map(|voice| voice.channel_id);
                    let open: Vec<Snowflake> = session.selected_channel.into_iter().chain(voice).collect();
                    to_json(session.store.read(|state| view::channels(state, server, hidden, &open)))
                });
            }
            Request::Dms => return self.draw(|session| to_json(session.store.read(|state| view::dms(state, &pins(state))))),
            Request::OpenServer { server } => return self.open_server(server),
            Request::OpenChannel { channel } => self.open_channel(channel),
            Request::Reading { reading, shown } => self.set_reading(reading, shown),
            Request::Chat { channel, width, scale } => return self.chat_view(channel, width, scale),
            Request::Older { channel } => self.load_older(channel),
            Request::Typing => self.send_typing(),
            Request::TypingLine => return self.typing_line(),
            Request::Send { channel, text, reply_to, mention, tokens, files, clean, split } => {
                let draft = Draft { text: String::new(), reply_to, mention, files };
                return self.send_typed(channel, text, tokens, draft, clean, split);
            }
            Request::Edit { channel, message, text, tokens, clean } => {
                let text = self.edited_text(&text, tokens, clean);
                return Value::Bool(text.is_some_and(|text| self.edit(channel, message, text)));
            }
            Request::Delete { channel, message } => self.act("Could not delete the message", move |http| async move {
                http.delete_message(channel, message).await
            }),
            Request::React { channel, message, emoji, add, inline } => {
                let place = if inline { "Message Inline Button" } else { "Message Reaction Picker" };
                if add {
                    kc_app::emoji_usage::record_reaction(&emoji);
                }
                self.act("Reaction failed", move |http| async move {
                    if add {
                        http.add_reaction(channel, message, &emoji, place).await
                    } else {
                        http.remove_reaction(channel, message, &emoji, place).await
                    }
                });
            }
            Request::WebPage { video, tell } => return json!({"page": video.page(&tell), "site": video.site(), "address": web_video::PAGE_ADDRESS}),
            Request::WebTold { text } => {
                if text.starts_with("error:") {
                    let text: String = text.chars().take(24).collect();
                    tracing::info!(text, "a video's player reported an error");
                }
                return to_json(web_video::told(&text));
            }
            Request::Emojis => return self.draw(|session| to_json(view::emojis(session))),
            Request::Retry { channel, nonce } => {
                let (account, draft) = {
                    let mut inner = self.lock();
                    (inner.account, inner.unsent.remove(&nonce))
                };
                self.drop_pending(channel, &nonce);
                if let (Some(account), Some(draft)) = (account, draft) {
                    self.send_all(account, channel, vec![draft]);
                }
            }
            Request::Discard { channel, nonce } => {
                if let Some(draft) = self.lock().unsent.remove(&nonce) {
                    draft.forget_files();
                }
                self.drop_pending(channel, &nonce);
            }

            Request::Network { id } => self.set_network(id),
            Request::Awake => link::woke(),
            Request::Notified { account, channels } => {
                let Some(account) = self.lock().named(account.as_deref()) else { return Value::Null };
                for channel in channels {
                    self.lock().aside(account, |inner| inner.notified.insert(channel));
                    self.tell_read(account, channel);
                }
            }
            Request::Reply { account, channel, text } => self.reply(account, channel, text),
            Request::MarkRead { account, channel } => {
                let account = self.lock().named(account.as_deref());
                if let Some(account) = account {
                    self.mark_read(account, channel);
                }
            }
            Request::ServerOf { channel } => {
                return self.draw(|session| {
                    to_json(session.store.read(|state| {
                        state.channels.get(&channel)?.guild_id.map(|id| id.to_string())
                    }))
                });
            }

            Request::Account(request) => return self.account_request(request),
            Request::Nitro(request) => return self.nitro_request(request),
            Request::People(request) => return self.people_request(request),
            Request::Server(request) => return self.server_request(request),
            Request::Admin(request) => return self.admin_request(request),
            Request::Call(request) => return self.call_request(request),
            Request::OwnAccount => return self.own_account(),
            // Not a word of it waits for a lock: the app may be going down.
            Request::Log { text } => tracing::warn!("{text}"),
            Request::LogText { last } => match crate::logging::text(last) {
                Ok((text, cut)) => return json!({"text": text, "cut": cut}),
                Err(_) => return Value::Null,
            },
            Request::LogFile { path } => return Value::Bool(crate::logging::both(&path).is_ok()),
            Request::Stage(request) => return self.stage_request(request),
            Request::Privacy(request) => return self.privacy_request(request),
            Request::Soundboard(request) => return self.soundboard_request(request),
            Request::Thread(request) => return self.thread_request(request),
            Request::Talk(request) => return self.chat_request(request),
        }
        Value::Null
    }

    fn draw(&self, draw: impl FnOnce(&Session) -> Value) -> Value {
        self.lock().session.as_ref().map_or(Value::Null, draw)
    }

    // -- signing in ----------------------------------------------------------

    fn login_state(&self) -> Value {
        let inner = self.lock();
        let SignIn {
            step, feedback, busy, ..
        } = &inner.sign_in;
        let (prompt, can_text) = match step {
            Step::Credentials => (None, false),
            Step::Code { challenge, sms } => {
                (Some(login::code_prompt(challenge, sms.is_some()).0), challenge.sms)
            }
        };
        json!({
            "code": prompt.is_some(),
            "prompt": prompt,
            "canText": can_text,
            "busy": busy,
            "loginError": feedback.login,
            "passwordError": feedback.password,
            "codeError": feedback.code,
            "error": feedback.general,
        })
    }

    /// The form is shown: the login page "loads", once, with the client
    /// every attempt on it then uses.
    fn open_login(&self) {
        let client = {
            let mut inner = self.lock();
            if inner.sign_in.client.is_some() {
                return;
            }
            let client = Arc::new(AuthClient::new());
            inner.sign_in.client = Some(client.clone());
            client
        };
        self.runtime.spawn(async move { client.open_login_page().await });
    }

    fn show_feedback(&self, feedback: Feedback) {
        self.lock().sign_in.feedback = feedback;
        self.mark(changed::LOGIN);
    }

    /// Marks an attempt as started. `None` while another is on its way.
    fn begin(&self) -> Option<(Arc<AuthClient>, u64)> {
        let mut inner = self.lock();
        let sign_in = &mut inner.sign_in;
        if sign_in.busy {
            return None;
        }
        sign_in.busy = true;
        sign_in.feedback = Feedback::default();
        sign_in.attempt += 1;
        self.mark(changed::LOGIN);
        let client = sign_in
            .client
            .get_or_insert_with(|| Arc::new(AuthClient::new()))
            .clone();
        Some((client, sign_in.attempt))
    }

    /// Runs a request, showing Discord's captcha and trying once more with
    /// its answer if it wants one.
    async fn with_captcha<T, F>(
        &self,
        attempt: u64,
        request: impl Fn(Option<CaptchaAnswer>) -> F,
    ) -> kc_http::Result<T>
    where
        F: Future<Output = kc_http::Result<T>>,
    {
        let error = match request(None).await {
            Err(error @ Error::Captcha { .. }) => error,
            other => return other,
        };
        let Error::Captcha {
            sitekey,
            rqdata,
            rqtoken,
            ..
        } = &error
        else {
            return Err(error);
        };
        let (answered, answer) = oneshot::channel();
        {
            let mut inner = self.lock();
            if inner.sign_in.attempt != attempt {
                return Err(error);
            }
            inner.sign_in.captcha = Some(answered);
        }
        self.say(json!({
            "type": "captcha",
            "page": captcha::captcha_page(sitekey, rqdata.as_deref(), true),
            "userAgent": kc_core::super_properties::user_agent(),
        }));
        match answer.await {
            Ok(Some(key)) => {
                request(Some(CaptchaAnswer {
                    key,
                    rqtoken: rqtoken.clone(),
                }))
                .await
            }
            _ => Err(error),
        }
    }

    fn sign_in(self: &Arc<Self>, name: String, password: Password) {
        let name = name.trim().to_owned();
        if let Some(feedback) = login::check_credentials(&name, password.is_empty()) {
            return self.show_feedback(feedback);
        }
        let Some((client, attempt)) = self.begin() else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = shared
                .with_captcha(attempt, |captcha| {
                    let (client, name, password) = (&client, &name, &password);
                    async move { client.login(name, password, captcha.as_ref()).await }
                })
                .await;
            shared.answered(attempt, result);
        });
    }

    fn submit_code(self: &Arc<Self>, text: &str) {
        let step = self.lock().sign_in.step.clone();
        let Step::Code { challenge, sms } = step else { return };
        let (method, code) = match login::code_method(&challenge, sms.is_some(), text) {
            Ok(found) => found,
            Err(problem) => {
                return self.show_feedback(Feedback {
                    code: Some(problem),
                    ..Feedback::default()
                });
            }
        };
        let Some((client, attempt)) = self.begin() else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = shared
                .with_captcha(attempt, |captcha| {
                    let (client, code, challenge) = (&client, &code, &challenge);
                    async move { client.submit_code(method, code, challenge, captcha.as_ref()).await }
                })
                .await;
            shared.answered(attempt, result);
        });
    }

    fn send_sms(self: &Arc<Self>) {
        let step = self.lock().sign_in.step.clone();
        let Step::Code { challenge, .. } = step else { return };
        let Some((client, attempt)) = self.begin() else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = shared
                .with_captcha(attempt, |captcha| {
                    let (client, ticket) = (&client, &challenge.ticket);
                    async move { client.send_sms(ticket, captcha.as_ref()).await }
                })
                .await;
            match result {
                Ok(Ok(phone)) => {
                    let mut inner = shared.lock();
                    if inner.sign_in.attempt == attempt {
                        inner.sign_in.busy = false;
                        inner.sign_in.step = Step::Code {
                            challenge,
                            sms: Some(phone.unwrap_or_default()),
                        };
                        shared.mark(changed::LOGIN);
                    }
                }
                Ok(Err(rejection)) => shared.answered(attempt, Ok(AuthResponse::Rejected(rejection))),
                Err(error) => shared.answered(attempt, Err(error)),
            }
        });
    }

    fn answered(&self, attempt: u64, result: kc_http::Result<AuthResponse>) {
        let mut inner = self.lock();
        let sign_in = &mut inner.sign_in;
        if sign_in.attempt != attempt {
            return;
        }
        match login::advance(&sign_in.step, result.map_err(|error| Failure::of(&error))) {
            // Still busy: the account is looked up before anything is kept.
            Next::SignedIn(token) => self.command(Command::Login { token, label: None }),
            Next::Show(step, feedback) => {
                sign_in.busy = false;
                sign_in.step = step;
                sign_in.feedback = feedback;
            }
        }
        self.mark(changed::LOGIN);
    }

    fn sign_in_with_token(&self, token: &str) {
        let token = token.trim();
        if token.is_empty() {
            return self.show_feedback(login::general("Enter a token."));
        }
        if self.begin().is_some() {
            self.command(Command::Login {
                token: Token::new(token),
                label: None,
            });
        }
    }

    // -- the account ---------------------------------------------------------

    fn session_state(&self) -> Value {
        let inner = self.lock();
        let Some(session) = &inner.session else {
            return json!({"signedIn": false});
        };
        let me = session
            .user
            .clone()
            .or_else(|| session.store.read(|state| state.me.clone()));
        json!({
            "signedIn": true,
            "account": inner.key,
            "ready": matches!(session.connection, ConnState::Ready),
            // Discord no longer takes the token: sign in again.
            "signedOut": matches!(session.connection, ConnState::SignedOut),
            "connection": session.connection.label(),
            "name": me.as_ref().map(|me| me.display_name().to_owned()).or_else(|| session.account.label.clone()),
            "avatar": me.as_ref().map(|me| kc_http::cdn::user_avatar(me.id, me.avatar.as_deref(), 128)),
            "id": me.as_ref().map(|me| me.id.to_string()),
            "username": me.map(|me| me.username),
            "status": session.store.read(|state| state.status.clone().unwrap_or_else(|| "online".to_owned())),
            "line": session.store.read(|state| state.custom_status.as_ref().map(|custom| crate::people::status(&custom.line()))),
            // As picking an emoji gives it, to edit.
            "emoji": session.store.read(|state| {
                state.custom_status.as_ref().and_then(|custom| custom.line().emoji.as_ref().map(crate::people::emoji_key))
            }),
        })
    }

    /// Discord's heartbeats and request headers say whether the user is at
    /// the app.
    fn set_focused(self: &Arc<Self>, focused: bool) {
        self.lock().focused = focused;
        if kc_app::focus::set_window_focused(focused) == focused {
            return;
        }
        kc_core::super_properties::set_app_focused(focused);
        if focused {
            link::came_back();
        }
        if let Ok(gateways) = session::GATEWAYS.lock() {
            for gateway in gateways.values() {
                gateway.set_focused(focused);
            }
        }
        self.read_open_channel();
    }

    // -- events --------------------------------------------------------------

    fn event(self: &Arc<Self>, event: UiEvent) {
        match event {
            UiEvent::LoginSuccess { user, token, .. } => {
                {
                    let mut inner = self.lock();
                    // Cancelled while Discord was asked who this is.
                    if !inner.sign_in.busy {
                        return;
                    }
                    inner.sign_in = SignIn::default();
                }
                self.signed_in(user, token);
            }
            UiEvent::LoginFailed { message } => {
                self.lock().sign_in.busy = false;
                self.show_feedback(login::general(message));
            }
            UiEvent::Connected { account } => self.set_connection(account, ConnState::Connected),
            UiEvent::Resumed { account } => self.set_connection(account, ConnState::Ready),
            UiEvent::Ready { account, user } => {
                self.set_connection(account, ConnState::Ready);
                let known = self.lock().aside(account, |inner| {
                    if let (Some(user), Some(session)) = (user, &mut inner.session) {
                        session.user = Some(user);
                    }
                });
                if known.is_none() {
                    return;
                }
                self.after_ready(account);
                self.tell_missed(account);
                self.ready.notify_waiters();
                let front = self.lock().account == Some(account);
                self.mark(if front { changed::ALL & !changed::LOGIN } else { changed::SESSION });
            }
            UiEvent::GatewayClosed {
                account,
                code,
                reason,
                fatal,
            } => {
                let signed_out = fatal && code == Some(4004);
                if fatal {
                    self.end_calls_of(account, false);
                    let (key, others) = {
                        let inner = self.lock();
                        (inner.key_of(account), inner.others_live(account))
                    };
                    // The connection is only over when no account has one.
                    if !others {
                        self.say(json!({"type": "link", "state": if signed_out { "signedOut" } else { "stopped" }}));
                    }
                    if signed_out {
                        self.say(json!({"type": "tokenRefused", "account": key}));
                    }
                }
                self.set_connection(
                    account,
                    match (signed_out, fatal) {
                        (true, _) => ConnState::SignedOut,
                        (_, true) => ConnState::Stopped,
                        _ => ConnState::Disconnected,
                    },
                );
                self.ready.notify_waiters();
                if fatal && !signed_out {
                    self.notice(format!("Discord closed the connection: {reason}"));
                }
            }
            UiEvent::StoreEvent { account, event } => {
                let front = self.lock().account;
                if front == Some(account) {
                    self.store_event(account, event);
                } else {
                    self.event_aside(account, event);
                }
            }
            UiEvent::Error { account, message } => {
                if account.is_some() && account != self.lock().account {
                    return;
                }
                self.notice(message);
            }
            UiEvent::HistoryFailed { account, channel, refused } => {
                self.lock().aside(account, |inner| {
                    let Some(session) = &mut inner.session else { return };
                    // Not opened yet, then: opening it again asks again.
                    session.fetched.remove(&channel);
                    let history = session.history.entry(channel).or_default();
                    (history.loading, history.failed, history.refused) = (false, true, refused);
                });
                self.mark(changed::MESSAGES);
            }
            UiEvent::Interaction { account, name, data } => self.interaction_event(account, &name, &data),
            UiEvent::AccountChange { account, change } => self.account_change(account, change),
            other => self.call_event(other),
        }
    }

    fn set_connection(&self, account: AccountId, connection: ConnState) {
        self.lock().aside(account, |inner| {
            if let Some(session) = &mut inner.session {
                session.connection = connection;
                self.mark(changed::SESSION);
            }
        });
    }

    /// A new gateway session (not a resumed one, so after a while away) has
    /// no subscriptions and has missed messages: the open server's
    /// subscription comes back, and the open channel is loaded afresh (the
    /// others when they are next opened).
    fn after_ready(&self, account: AccountId) {
        if let Some((me, _)) = self.owner(account) {
            kc_app::safety::logged_in(me);
        }
        self.lock().aside(account, |inner| {
            self.restore_channel(inner, account);
            Self::members_again(inner);
        });
    }

    fn restore_channel(&self, inner: &mut Inner, account: AccountId) {
        let limit = pages::initial_page(inner.window_height);
        let Some(session) = &mut inner.session else { return };
        session.subscribed_guilds.clear();
        // The launch's first READY has nothing to restore.
        if session.fetched.is_empty() {
            return;
        }
        session.fetched.clear();
        session.history.clear();
        // Messages on their way out, or that failed, stay.
        session.store.write(|state| {
            for buffer in state.messages.values_mut() {
                let sent: Vec<Snowflake> = buffer
                    .messages()
                    .iter()
                    .filter(|message| message.send_state == SendState::Sent)
                    .map(|message| message.id)
                    .collect();
                for id in sent {
                    buffer.remove(id);
                }
            }
        });
        let Some(channel) = session.selected_channel else { return };
        session.fetched.insert(channel);
        session.history.insert(channel, session::History { loading: true, ..Default::default() });
        self.command(Command::FetchHistory {
            account,
            http: session.http.clone(),
            store: session.store.clone(),
            channel,
            limit,
        });
        let guild = session.store.read(|state| state.channels.get(&channel)?.guild_id);
        if let (Some(guild), Some(gateway)) = (guild, session::gateway(account)) {
            session.subscribed_guilds.insert(guild);
            gateway.subscribe_guild(guild);
        }
    }

    fn store_event(self: &Arc<Self>, account: AccountId, event: StoreEvent) {
        self.call_store_event(account, &event);
        self.admin_event(&event);
        if matches!(event, StoreEvent::SettingsUpdated | StoreEvent::Ready) && self.lock().account == Some(account) {
            self.say(json!({"type": "privacyChanged"}));
        }
        if !matches!(event, StoreEvent::HistoryLoaded(_)) {
            self.chat_store_event(&event);
        }
        // A new post in the forum that is listed is read.
        if matches!(event, StoreEvent::ChannelAdded(_) | StoreEvent::ChannelUpdated(_) | StoreEvent::GuildChannelsLoaded(_)) && self.lock().forum.is_some() {
            self.read_open_channel();
        }
        let people = self.people_event(&event) | self.partner_event(&event);
        if people != 0 {
            self.mark(people);
        }
        let selected = self.draw_selected();
        let bits = match event {
            StoreEvent::Ready => changed::ALL & !changed::LOGIN,
            StoreEvent::MessageAdded {
                channel_id,
                message_id,
            } => {
                self.stopped_typing(channel_id, message_id);
                self.notify(account, channel_id, message_id);
                if selected == Some(channel_id) {
                    self.read_open_channel();
                    changed::MESSAGES | changed::TYPING | changed::LISTS
                } else {
                    changed::LISTS
                }
            }
            StoreEvent::MessageUpdated { channel_id, .. } | StoreEvent::MessageDeleted { channel_id, .. } => {
                if let StoreEvent::MessageDeleted { message_id, .. } = event {
                    self.tell_deleted(account, channel_id, message_id);
                }
                match event {
                    StoreEvent::MessageDeleted { message_id, .. } => self.keep_deleted(channel_id, message_id),
                    StoreEvent::MessageUpdated { message_id, .. } => self.attach_edits(channel_id, message_id),
                    _ => {}
                }
                if selected != Some(channel_id) {
                    return;
                }
                changed::MESSAGES
            }
            StoreEvent::HistoryLoaded(channel_id) => {
                self.history_loaded(account, channel_id);
                self.merge_logged(channel_id);
                self.chat_store_event(&event);
                if selected != Some(channel_id) {
                    return;
                }
                self.read_open_channel();
                changed::MESSAGES
            }
            StoreEvent::Typing { channel_id, user_id } => {
                {
                    let mut inner = self.lock();
                    let Some(session) = &mut inner.session else { return };
                    let list = session.typing.entry(channel_id).or_default();
                    list.retain(|(id, _)| *id != user_id);
                    list.push((user_id, Instant::now()));
                }
                if selected != Some(channel_id) {
                    return;
                }
                let shared = self.clone();
                self.runtime.spawn(async move {
                    tokio::time::sleep(TYPING_TIMEOUT + Duration::from_millis(200)).await;
                    shared.mark(changed::TYPING);
                });
                changed::TYPING
            }
            // Names and colours in the open channel.
            StoreEvent::GuildMembersUpdated(_) => changed::MESSAGES,
            StoreEvent::PresenceUpdated { guild_id: None, .. } | StoreEvent::RelationshipsUpdated => changed::DMS,
            // Someone who is no friend: known from a server we share.
            StoreEvent::PresenceUpdated { user_id, .. } => {
                let dm = self.draw(|session| Value::Bool(session.store.read(|state| state.dm_with(user_id).is_some())));
                if dm != true {
                    return;
                }
                changed::DMS
            }
            StoreEvent::ReadStateUpdated(channel) => {
                self.tell_read(account, channel);
                changed::LISTS | changed::INBOX
            }
            // The open thread was closed, say, or a thread was started from a
            // message of the open channel.
            StoreEvent::ChannelUpdated(id) if selected == Some(id) => changed::LISTS | changed::MESSAGES,
            StoreEvent::GuildChannelsLoaded(_) | StoreEvent::ChannelAdded(_) | StoreEvent::ChannelRemoved(_) => {
                changed::LISTS | changed::MESSAGES
            }
            StoreEvent::SettingsUpdated
            | StoreEvent::GuildAdded(_)
            | StoreEvent::GuildUpdated(_)
            | StoreEvent::GuildRemoved(_)
            | StoreEvent::ChannelUpdated(_) => changed::LISTS,
            _ => return,
        };
        self.mark(bits);
    }

    fn draw_selected(&self) -> Option<Snowflake> {
        self.lock().session.as_ref()?.selected_channel
    }

    /// Someone stops typing once their message arrives.
    fn stopped_typing(&self, channel: Snowflake, message: Snowflake) {
        let mut inner = self.lock();
        let Some(session) = &mut inner.session else { return };
        let author = session
            .store
            .read(|state| Some(state.messages.get(&channel)?.get(message)?.author.id));
        if let (Some(author), Some(typing)) = (author, session.typing.get_mut(&channel)) {
            typing.retain(|(id, _)| *id != author);
        }
    }

    // -- the connection and notifications -------------------------------------

    /// What the gateway is up to, passed on for the alarm, the wakelock and
    /// the "connected" notification.
    fn pulse(&self, pulse: Pulse) {
        let state = match pulse {
            Pulse::Due(wait) => {
                return self.say(json!({"type": "due", "inMs": wait.as_millis() as u64}));
            }
            Pulse::Quiet => return self.say(json!({"type": "quiet"})),
            Pulse::Connecting => "connecting",
            Pulse::Up => "connected",
            Pulse::Down => {
                // Which account's is not said: writing them all costs little.
                let everyone: Vec<AccountId> = {
                    let inner = self.lock();
                    inner.account.into_iter().chain(inner.parked.keys().copied()).collect()
                };
                for account in everyone {
                    self.lock().aside(account, |inner| inner.seen.save());
                }
                "down"
            }
        };
        self.say(json!({"type": "link", "state": state}));
    }

    fn set_network(&self, id: Option<String>) {
        link::set_online(id.is_some());
        let Some(id) = id else { return };
        let before = self.lock().network.replace(id.clone());
        if before.is_some_and(|before| before != id) {
            link::network_changed();
        }
    }

    /// An account's notice, saying whose it is.
    fn tell_of(&self, account: AccountId, notice: Notice) {
        let mut event = to_json(notice);
        event["account"] = json!(self.lock().key_of(account));
        self.say(event);
    }

    /// Whether this channel's chat is on this phone's screen.
    fn viewing(&self, account: AccountId, channel: Snowflake) -> bool {
        let inner = self.lock();
        let open = inner.session.as_ref().and_then(|session| session.selected_channel);
        inner.account == Some(account) && inner.focused && inner.shown && open == Some(channel)
    }

    /// A message arrived: tell the phone, if it should be told.
    fn notify(&self, account: AccountId, channel: Snowflake, message: Snowflake) {
        let viewing = self.viewing(account, channel);
        let notice = self.lock().aside(account, |inner| {
            let session = inner.session.as_ref()?;
            let notice = session.store.read(|state| notify::message(state, channel, message, viewing));
            // Pending messages have ids of their own making.
            let real = session.store.read(|state| {
                let message = state.messages.get(&channel)?.get(message)?;
                Some(message.send_state == SendState::Sent)
            });
            if real != Some(true) {
                return None;
            }
            inner.seen.note(message, notice.is_some());
            let notice = notice?;
            if inner.told.contains(&message) {
                return None;
            }
            inner.told.push_back(message);
            if inner.told.len() > 64 {
                inner.told.pop_front();
            }
            inner.notified.insert(channel);
            Some(notice)
        });
        if let Some(notice) = notice.flatten() {
            self.tell_of(account, notice);
        }
    }

    fn tell_deleted(&self, account: AccountId, channel: Snowflake, message: Snowflake) {
        if self.lock().aside(account, |inner| inner.notified.contains(&channel)) == Some(true) {
            self.tell_of(
                account,
                Notice::Deleted {
                    channel: channel.to_string(),
                    message: message.to_string(),
                },
            );
        }
    }

    /// After a session that could not be resumed: what came in meanwhile.
    fn tell_missed(&self, account: AccountId) {
        self.note_pins(account);
        let missed = self.lock().aside(account, |inner| {
            let Some(session) = &inner.session else { return Vec::new() };
            let seen = inner.seen.newest();
            let (missed, newest) = session.store.read(|state| {
                let newest = state.channels.values().filter_map(|channel| channel.last_message_id).max();
                // Nothing seen yet: a new login, and all of it is old.
                (seen.map(|seen| notify::missed(state, seen)).unwrap_or_default(), newest)
            });
            for notice in &missed {
                if let Notice::Missed { place, .. } = notice
                    && let Ok(channel) = place.channel.parse()
                {
                    inner.notified.insert(channel);
                }
            }
            if let Some(newest) = newest {
                inner.seen.note(newest, true);
            }
            missed
        });
        for notice in missed.unwrap_or_default() {
            self.tell_of(account, notice);
        }
        // Kotlin answers with what it still shows, to clear what was read.
        let key = self.lock().key_of(account);
        self.say(json!({"type": "synced", "account": key}));
    }

    /// A channel's read mark moved: its notification goes, or loses what
    /// was read.
    fn tell_read(&self, account: AccountId, channel: Snowflake) {
        let read = self.lock().aside(account, |inner| {
            if !inner.notified.contains(&channel) {
                return None;
            }
            let (read, newest) = inner.session.as_ref()?.store.read(|state| {
                let read = state.read_states.get(&channel).and_then(|read| read.last_message_id);
                (read, state.last_message_id(channel))
            });
            if read.is_some() && read >= newest {
                inner.notified.remove(&channel);
            }
            read
        });
        if let Some(up_to) = read.flatten() {
            self.say_read(account, channel, up_to);
        }
    }

    fn say_read(&self, account: AccountId, channel: Snowflake, up_to: Snowflake) {
        self.tell_of(
            account,
            Notice::Read {
                channel: channel.to_string(),
                up_to: up_to.to_string(),
            },
        );
    }

    /// "Mark as read" on a notification, as the desktop's menu does it.
    fn mark_read(&self, account: AccountId, channel: Snowflake) {
        let read = self.lock().aside(account, |inner| {
            let session = inner.session.as_ref()?;
            let (http, store) = (session.http.clone(), session.store.clone());
            let message_id = store.read(|state| state.last_message_id(channel))?;
            store.mark_read(channel, message_id);
            inner.notified.remove(&channel);
            self.command(Command::Ack {
                http,
                channel,
                message_id,
            });
            Some(message_id)
        });
        if let Some(message_id) = read.flatten() {
            self.say_read(account, channel, message_id);
            self.mark(changed::LISTS | changed::SESSION);
        }
    }

    /// Sends a reply from a notification, which may have started the app:
    /// then it waits for the connection first.
    fn reply(self: &Arc<Self>, key: Option<String>, channel: Snowflake, text: String) {
        let shared = self.clone();
        self.runtime.spawn(async move {
            let known = tokio::time::timeout(REPLY_PATIENCE, async {
                loop {
                    let ready = shared.ready.notified();
                    tokio::pin!(ready);
                    // Counts from here on, so a READY just now is not missed.
                    ready.as_mut().enable();
                    let found = {
                        let mut inner = shared.lock();
                        inner.named(key.as_deref()).filter(|account| {
                            let known = inner.aside(*account, |inner| {
                                inner.session.as_ref().is_some_and(|session| {
                                    session.store.read(|state| state.channels.contains_key(&channel))
                                })
                            });
                            known == Some(true)
                        })
                    };
                    if let Some(account) = found {
                        return account;
                    }
                    ready.await;
                }
            })
            .await;
            let sent = known.is_ok_and(|account| shared.send_plain(account, channel, &text));
            if !sent {
                let mut event = to_json(Notice::Unsent {
                    channel: channel.to_string(),
                    text,
                });
                event["account"] = json!(key.unwrap_or_default());
                shared.say(event);
            }
        });
    }

    // -- servers and channels ------------------------------------------------

    fn open_server(&self, server: Snowflake) -> Value {
        let mut inner = self.lock();
        let account = inner.account;
        let Some(session) = &mut inner.session else { return Value::Null };
        // The web client asks for the server's voice channel statuses as it
        // opens one.
        if let Some(gateway) = account.and_then(session::gateway) {
            gateway.request_channel_info(server);
        }
        session.dm_mode = false;
        session.selected_guild = Some(server);
        let last = session.last_channel.get(&server).copied();
        session.store.read(|state| {
            let channels: Vec<Channel> = state
                .channel_list(server, &[])
                .into_iter()
                .flat_map(|section| section.channels)
                .collect();
            last.and_then(|last| channels.iter().find(|channel| channel.id == last))
                .or_else(|| channels.iter().find(|channel| view::opens(channel.kind)))
                .map_or(Value::Null, |channel| Value::String(channel.id.to_string()))
        })
    }

    /// The desktop's `open_channel`, request for request.
    fn open_channel(self: &Arc<Self>, id: Snowflake) {
        self.note_unread(id);
        self.merge_logged(id);
        {
            let mut inner = self.lock();
            let limit = pages::initial_page(inner.window_height);
            let Some(account) = inner.account else { return };
            let Some(session) = &mut inner.session else { return };
            let Some(channel) = session.store.read(|state| state.channels.get(&id).cloned()) else {
                return;
            };
            let gateway = session::gateway(account);
            let already_open = session.selected_channel == Some(id);
            kc_core::page::show_channel(channel.guild_id, id);
            // Opening a DM, the web client asks whether a call is going on in
            // it and for the other person's profile.
            if channel.is_private()
                && !already_open
                && let Some(gateway) = &gateway
            {
                if session.store.write(|state| state.ask_for_call(id)) {
                    gateway.call_connect(id);
                }
                if let Some(recipient) = channel.dm_recipient().map(|user| user.id) {
                    let http = session.http.clone();
                    self.runtime.spawn(async move {
                        let _ = http.open_dm_profiles(recipient).await;
                    });
                }
            }
            session.selected_channel = Some(id);
            session.visit(id);
            if !already_open {
                session.last_typing = None;
            }
            session.dm_mode = channel.is_private();
            session.selected_guild = channel.guild_id;
            if let Some(guild) = channel.guild_id {
                session.last_channel.insert(guild, id);
            }
            if session.fetched.insert(id) {
                session.history.insert(id, session::History { loading: true, ..Default::default() });
                self.command(Command::FetchHistory {
                    account,
                    http: session.http.clone(),
                    store: session.store.clone(),
                    channel: id,
                    limit,
                });
            }
            // A server's typing, activities and threads, once per session.
            if let (Some(guild), Some(gateway)) = (channel.guild_id, &gateway)
                && session.subscribed_guilds.insert(guild)
            {
                gateway.subscribe_guild(guild);
            }
            inner.reading = true;
            inner.shown = true;
        }
        self.read_open_channel();
        // The list keeps the open channel, picked or not.
        self.mark(changed::MESSAGES | changed::TYPING | changed::CHANNELS);
    }

    fn history_loaded(&self, account: AccountId, channel: Snowflake) {
        self.lock().aside(account, |inner| Self::note_history(inner, channel));
    }

    fn note_history(inner: &mut Inner, channel: Snowflake) {
        let first_page = usize::from(pages::initial_page(inner.window_height));
        let Some(session) = &mut inner.session else { return };
        let (count, oldest) = session.store.read(|state| {
            let messages = state.messages.get(&channel).map(|buffer| buffer.messages()).unwrap_or_default();
            (messages.iter().filter(|message| message.send_state == SendState::Sent).count(), view::oldest(messages))
        });
        let history = session.history.entry(channel).or_default();
        history.loading = false;
        history.failed = false;
        // Fewer than were asked for: that is all there is.
        if count < first_page {
            history.reached_top = true;
            history.top = oldest;
        }
    }

    fn load_older(self: &Arc<Self>, channel: Snowflake) {
        let mut inner = self.lock();
        let account = inner.account;
        let page = pages::scroll_page(inner.window_height);
        let Some(session) = &mut inner.session else { return };
        let Some(oldest) = session.store.read(|state| view::oldest(state.messages.get(&channel)?.messages())) else { return };
        let history = session.history.entry(channel).or_default();
        if history.loading || view::at_top(history, Some(oldest)) {
            return;
        }
        history.loading = true;
        let (http, store) = (session.http.clone(), session.store.clone());
        drop(inner);
        self.mark(changed::MESSAGES);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = pages::messages(&http, channel, page, Some(oldest)).await;
            {
                let mut inner = shared.lock();
                let known = account.and_then(|account| {
                    inner.aside(account, |inner| {
                        let history = inner.session.as_mut()?.history.entry(channel).or_default();
                        history.loading = false;
                        if let Ok(messages) = &result {
                            history.reached_top = messages.len() < usize::from(page);
                            history.top = messages.iter().map(|message| message.id).min().or(Some(oldest));
                        }
                        Some(())
                    })
                });
                // Logged out meanwhile.
                if known.is_none() {
                    return;
                }
            }
            match result {
                // Emits HistoryLoaded.
                Ok(messages) => store.load_history(channel, messages),
                Err(error) => {
                    shared.mark(changed::MESSAGES);
                    shared.notice(format!("Could not load older messages: {error}"));
                }
            }
        });
    }

    fn set_reading(self: &Arc<Self>, reading: bool, shown: bool) {
        {
            let mut inner = self.lock();
            inner.reading = reading;
            inner.shown = shown;
            // A forum is a page of its own: from it to the chat, or back.
            if let Some(session) = &inner.session
                && let Some(open) = if shown { session.selected_channel } else { inner.forum }
            {
                let guild = session.store.read(|state| state.channels.get(&open).and_then(|channel| channel.guild_id));
                kc_core::page::show_channel(guild, open);
            }
        }
        self.note_viewed(shown);
        self.read_open_channel();
    }

    /// Marks the open channel read up to its newest message while it is in
    /// view, or the forum that is (its newest message is its newest post): at once here, and on Discord at once too unless an ack of it
    /// went out less than [`ACK_DELAY`] ago, when the newest one read goes
    /// out as that time runs out.
    fn read_open_channel(self: &Arc<Self>) {
        let mut inner = self.lock();
        if !inner.focused {
            return;
        }
        let Some(account) = inner.account else { return };
        let Some(session) = &inner.session else { return };
        let in_view = if inner.reading { session.selected_channel } else { inner.forum.filter(|_| !inner.shown) };
        let Some(channel) = in_view else { return };
        let (http, store) = (session.http.clone(), session.store.clone());
        let newest = store.read(|state| {
            let newest = state.last_message_id(channel);
            let read = state
                .read_states
                .get(&channel)
                .and_then(|read| read.last_message_id);
            newest.filter(|_| read < newest || state.mention_count(channel) > 0)
        });
        let Some(message_id) = newest else { return };
        store.mark_read(channel, message_id);
        self.mark(changed::LISTS);
        if inner.notified.remove(&channel) {
            let up_to = message_id.to_string();
            let mut read = to_json(Notice::Read { channel: channel.to_string(), up_to });
            read["account"] = json!(inner.key);
            self.say(read);
        }
        let wait = match inner.acks.get_mut(&channel) {
            None => Duration::ZERO,
            // It sends what is read by then.
            Some(slot) if slot.waiting => return,
            Some(slot) => {
                let wait = ACK_DELAY.saturating_sub(slot.sent_at.elapsed());
                slot.waiting = !wait.is_zero();
                wait
            }
        };
        if wait.is_zero() {
            inner.acks.insert(
                channel,
                AckSlot {
                    sent_at: Instant::now(),
                    sent: message_id,
                    waiting: false,
                },
            );
            self.command(Command::Ack {
                http,
                channel,
                message_id,
            });
            return;
        }
        drop(inner);
        let shared = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            shared.lock().aside(account, |inner| {
                let Some(slot) = inner.acks.get_mut(&channel) else { return };
                slot.waiting = false;
                let read = store.read(|state| state.read_states.get(&channel)?.last_message_id);
                if let Some(message_id) = read.filter(|read| *read > slot.sent) {
                    slot.sent = message_id;
                    slot.sent_at = Instant::now();
                    shared.command(Command::Ack {
                        http,
                        channel,
                        message_id,
                    });
                }
            });
        });
    }

    // -- writing -------------------------------------------------------------

    fn send_typing(&self) {
        let mut inner = self.lock();
        let Some(account) = inner.account else { return };
        let Some(session) = &mut inner.session else { return };
        let Some(channel) = session.selected_channel else { return };
        if session
            .last_typing
            .is_some_and(|last| last.elapsed() < TYPING_THROTTLE)
        {
            return;
        }
        session.last_typing = Some(Instant::now());
        self.command(Command::SendTyping {
            account,
            http: session.http.clone(),
            channel,
        });
    }

    fn typing_line(&self) -> Value {
        let mut inner = self.lock();
        let Some(session) = &mut inner.session else { return json!("") };
        let Some(channel) = session.selected_channel else { return json!("") };
        let Some(list) = session.typing.get_mut(&channel) else { return json!("") };
        list.retain(|(_, seen)| seen.elapsed() < TYPING_TIMEOUT);
        let guild = session.selected_guild;
        let names: Vec<String> = session.store.read(|state| {
            list.iter()
                .filter(|(id, _)| state.my_id() != Some(*id))
                .filter_map(|(id, _)| state.users.get(id))
                .map(|user| state.display_name(guild, user))
                .collect()
        });
        Value::String(view::typing_text(&names))
    }

    /// Sends messages one after another. If one is not taken, those after it
    /// are kept as not sent too, so they stay in order.
    fn send_all(self: &Arc<Self>, account: AccountId, channel: Snowflake, drafts: Vec<Draft>) {
        let mut drafts = drafts.into_iter();
        let Some(first) = drafts.next() else { return };
        // Shown before this returns.
        let nonce = self.show_pending(account, channel, &first);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let mut taken = shared.deliver(account, channel, first, nonce).await;
            for draft in drafts {
                let nonce = shared.show_pending(account, channel, &draft);
                if taken {
                    taken = shared.deliver(account, channel, draft, nonce).await;
                } else if let Some(nonce) = nonce {
                    shared.lock().aside(account, |inner| {
                        if let Some(session) = &inner.session {
                            session.store.set_send_state(channel, &nonce, SendState::Failed);
                        }
                    });
                }
            }
        });
    }

    /// Shows a message as being sent, under the web client's nonce. None
    /// when it cannot be: the channel shows older messages.
    fn show_pending(&self, account: AccountId, channel: Snowflake, draft: &Draft) -> Option<String> {
        let store = self.lock().aside(account, |inner| inner.session.as_ref().map(|session| session.store.clone()))??;
        let me = store.read(|state| {
            let detached = state.messages.get(&channel).is_some_and(|buffer| buffer.is_detached());
            state.me.clone().filter(|_| !detached)
        })?;
        let nonce = kc_http::HttpClient::new_nonce();
        let id = Snowflake(nonce.parse().unwrap_or_default());
        let mut message = Message::pending(id, channel, me, draft.text.clone(), nonce.clone());
        message.attachments = pending_attachments(&draft.files);
        if let Some(target) = draft.reply_to {
            message.kind = Message::REPLY;
            message.message_reference = Some(kc_state::MessageReference {
                message_id: Some(target),
                channel_id: Some(channel),
                guild_id: None,
            });
            message.referenced_message = store
                .read(|state| state.messages.get(&channel)?.get(target).cloned())
                .map(Box::new);
        }
        store.add_pending(channel, message);
        self.lock().aside(account, |inner| inner.unsent.insert(nonce.clone(), draft.clone()));
        self.mark(changed::MESSAGES);
        Some(nonce)
    }

    /// The desktop's `dispatch_send`: the message shown under `nonce` is
    /// confirmed, or marked failed. Whether Discord took it.
    async fn deliver(self: &Arc<Self>, account: AccountId, channel: Snowflake, draft: Draft, nonce: Option<String>) -> bool {
        // The one it was written on, whichever is in front by now.
        let known = self.lock().aside(account, |inner| {
            inner.session.as_ref().map(|session| (session.http.clone(), session.store.clone()))
        });
        let Some((http, store)) = known.flatten() else { return false };
        // A reply's reference names the server, as the web client's does.
        let guild_id = store.read(|state| state.channels.get(&channel)?.guild_id);
        let sent = async {
            let outgoing = Outgoing {
                content: draft.text.clone(),
                reply_to: draft.reply_to,
                mention_reply: draft.mention,
                attachments: upload(&http, channel, &draft.files).await?,
                nonce: nonce.clone(),
                guild_id,
                ..Outgoing::default()
            };
            http.send(channel, &outgoing).await.map_err(|error| match error.slowmode_wait() {
                Some(wait) => {
                    self.start_slowmode(account, channel, Duration::from_secs_f64(wait.max(1.0)));
                    format!("slowmode is on, you can send again in {} s", wait.max(1.0).ceil())
                }
                None => {
                    self.clear_slowmode(account, channel);
                    error.to_string()
                }
            })
        };
        let error = match sent.await {
            Ok(message) => {
                draft.forget_files();
                if let Some(nonce) = &nonce {
                    self.lock().aside(account, |inner| inner.unsent.remove(nonce));
                }
                // Reconciled at once; the gateway's echo is idempotent.
                if let Ok(value) = serde_json::to_value(&message) {
                    store.apply("MESSAGE_CREATE", &value);
                }
                return true;
            }
            Err(error) => error,
        };
        if let Some(nonce) = &nonce {
            store.set_send_state(channel, nonce, SendState::Failed);
        }
        // Logged out meanwhile.
        if self.lock().aside(account, |_| ()).is_none() {
            return false;
        }
        if !self.viewing(account, channel) {
            self.tell_of(account, Notice::Unsent { channel: channel.to_string(), text: draft.text });
            return false;
        }
        if nonce.is_none() {
            self.say(json!({"type": "restore", "channel": channel.to_string(), "text": draft.text}));
        }
        self.notice(format!("Could not send: {error}"));
        false
    }

    /// Changes a message's text. False when it cannot be sent as it is (the
    /// text stays in the message box).
    fn edit(self: &Arc<Self>, channel: Snowflake, id: Snowflake, content: String) -> bool {
        let known = self.draw(|session| {
            session.store.read(|state| {
                let Some(message) = state.messages.get(&channel).and_then(|buffer| buffer.get(id)) else {
                    return Value::Null;
                };
                // A reply that did not ping its author: the web client says so
                // again with the edit.
                let ping_off = message.kind == Message::REPLY
                    && message.referenced_message.as_ref().is_some_and(|replied| {
                        Some(replied.author.id) != state.my_id()
                            && !message.mentions.iter().any(|user| user.id == replied.author.id)
                    });
                json!({"same": message.content == content, "pingOff": ping_off})
            })
        });
        if known["same"] != true {
            let ping_off = known["pingOff"] == true;
            self.act("Could not edit the message", move |http| async move {
                http.edit_message(channel, id, &content, ping_off).await.map(|_| ())
            });
        }
        true
    }

    /// Runs a request whose result comes over the gateway; a failure is told.
    fn act<F>(self: &Arc<Self>, failure: &'static str, run: impl FnOnce(kc_http::HttpClient) -> F)
    where
        F: Future<Output = kc_http::Result<()>> + Send + 'static,
    {
        let (http, account) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            (session.http.clone(), inner.account)
        };
        let work = run(http);
        let shared = self.clone();
        self.runtime.spawn(async move {
            if let Err(error) = work.await
                && shared.lock().account == account
            {
                shared.notice(format!("{failure}: {error}"));
            }
        });
    }

    fn drop_pending(&self, channel: Snowflake, nonce: &str) {
        let store = self.lock().session.as_ref().map(|session| session.store.clone());
        if let Some(store) = store {
            store.drop_pending(channel, nonce);
        }
        self.mark(changed::MESSAGES);
    }
}

/// Uploads the files in order, as the desktop does; what the message says of
/// each.
async fn upload(http: &kc_http::HttpClient, channel: Snowflake, files: &[Upload]) -> Result<Vec<Value>, String> {
    let mut attachments = Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        let bytes = tokio::fs::read(&file.path).await.map_err(|_| format!("{} could not be read", file.name))?;
        let mut handle =
            http.upload_attachment(channel, &file.name, bytes).await.map_err(|error| error.to_string())?;
        attachments.push(json!({
            "id": index.to_string(),
            "filename": file.name,
            "uploaded_filename": handle["upload_filename"].take(),
            "original_content_type": kc_http::client::content_type(&file.name),
        }));
    }
    Ok(attachments)
}

/// The files as the message shows them until Discord has them.
fn pending_attachments(files: &[Upload]) -> Vec<kc_state::Attachment> {
    files
        .iter()
        .enumerate()
        .filter_map(|(index, file)| {
            let known = kc_http::client::content_type(&file.name);
            let kind = if known.is_empty() && file.width.is_some() { "image/png" } else { known };
            serde_json::from_value(json!({
                "id": index.to_string(),
                "filename": file.name,
                "size": file.size,
                "url": format!("file://{}", file.path),
                "content_type": (!kind.is_empty()).then_some(kind),
                "width": file.width,
                "height": file.height,
            }))
            .ok()
        })
        .collect()
}
