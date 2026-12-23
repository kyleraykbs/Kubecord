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

mod calls;
mod people;
mod servers;
#[cfg(test)]
mod people_tests;

/// How long changes gather before the interface hears of them, so a burst
/// (READY, a busy channel) is drawn once.
const GATHER: Duration = Duration::from_millis(30);
/// Typing notices, read marks and the typing line keep the desktop's times.
const TYPING_THROTTLE: Duration = Duration::from_secs(8);
const TYPING_TIMEOUT: Duration = Duration::from_secs(10);
const ACK_DELAY: Duration = Duration::from_secs(3);
/// How long a reply from a notification waits for the connection.
const REPLY_PATIENCE: Duration = Duration::from_secs(20);
/// The longest message Discord takes without Nitro.
const LONGEST: usize = 2000;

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
    pub const ALL: u32 = (1 << 11) - 1;
    pub const NAMES: [(u32, &str); 11] = [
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
    ];
}

/// A request from the interface.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Request {
    /// Signs in with the token kept from last time.
    Resume { token: String, name: Option<String> },
    LogOut,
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
        #[serde(default)]
        files: Vec<Upload>,
    },
    Edit { channel: Snowflake, message: Snowflake, text: String },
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
    Retry { channel: Snowflake, nonce: String },
    Discard { channel: Snowflake, nonce: String },

    /// The network in use: another name is another network, none is none.
    Network { id: Option<String> },
    /// The phone was woken for the connection.
    Awake,
    /// The channels with a notification up, once after a start.
    Notified { channels: Vec<Snowflake> },
    /// A reply written in a notification.
    Reply { channel: Snowflake, text: String },
    MarkRead { channel: Snowflake },
    /// The server a channel is in.
    ServerOf { channel: Snowflake },

    #[serde(untagged)]
    People(people::Request),
    #[serde(untagged)]
    Server(servers::Request),
    #[serde(untagged)]
    Call(calls::Request),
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
    account: Option<AccountId>,
    session: Option<Session>,
    sign_in: SignIn,
    acks: HashMap<Snowflake, AckSlot>,
    /// Failed or unconfirmed sends, to try again: text and reply target.
    unsent: HashMap<String, Draft>,
    window_height: i32,
    focused: bool,
    reading: bool,
    /// Whether the open channel's chat is what the app shows.
    shown: bool,
    network: Option<String>,
    /// Channels that may have a notification up.
    notified: HashSet<Snowflake>,
    /// Messages told of lately, so none is told twice.
    told: VecDeque<Snowflake>,
    seen: Seen,
    calls: calls::Calls,
    people: people::People,
    servers: servers::Servers,
}

struct Shared {
    inner: Mutex<Inner>,
    commands: async_channel::Sender<Command>,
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
        // The message log has no screen here yet, so it keeps nothing.
        kc_app::logger::set_prefs(keep_nothing(), Default::default());

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("tokio runtime");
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
                session: None,
                sign_in: SignIn::default(),
                acks: HashMap::new(),
                unsent: HashMap::new(),
                window_height: 800,
                focused,
                reading: false,
                shown: false,
                network: None,
                notified: HashSet::new(),
                told: VecDeque::new(),
                seen: Seen::default(),
                calls: Default::default(),
                people: Default::default(),
                servers: Default::default(),
            }),
            commands,
            runtime: runtime.handle().clone(),
            tell: Box::new(tell),
            dirty: AtomicU32::new(0),
            wake: Notify::new(),
            ready: Notify::new(),
            seen_file: PathBuf::from(config["files"].as_str().unwrap_or_default()).join("newest-message"),
        });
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

fn keep_nothing() -> kc_app::logger::LoggerPrefs {
    use kc_app::logger::{Keep, KeepPair, LoggerPrefs};
    const OFF: KeepPair = KeepPair {
        text: Keep::Off,
        media: Keep::Off,
    };
    LoggerPrefs {
        viewed: OFF,
        notifying: OFF,
        other: OFF,
        pinned_servers: OFF,
        pinned_dms: OFF,
        pinned_people: OFF,
        ..LoggerPrefs::default()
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
        let _ = self.commands.try_send(command);
    }

    fn request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::Resume { token, name } => self.start_account(Token::new(token), None, name),
            Request::LogOut => self.log_out(),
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
            Request::Servers => return self.draw(|session| to_json(session.store.read(view::servers))),
            Request::Channels { server } => {
                return self.draw(|session| to_json(session.store.read(|state| view::channels(state, server))));
            }
            Request::Dms => return self.draw(|session| to_json(session.store.read(|state| view::dms(state, &pins(state))))),
            Request::OpenServer { server } => return self.open_server(server),
            Request::OpenChannel { channel } => self.open_channel(channel),
            Request::Reading { reading, shown } => self.set_reading(reading, shown),
            Request::Chat { channel, width, scale } => {
                return self.draw(|session| {
                    let channel = session.store.read(|state| state.channels.get(&channel).cloned());
                    channel.map_or(Value::Null, |channel| {
                        to_json(view::chat(session, &channel, width, scale))
                    })
                });
            }
            Request::Older { channel } => self.load_older(channel),
            Request::Typing => self.send_typing(),
            Request::TypingLine => return self.typing_line(),
            Request::Send { channel, text, reply_to, files } => {
                return Value::Bool(self.send(channel, Draft { text, reply_to, files }));
            }
            Request::Edit { channel, message, text } => return Value::Bool(self.edit(channel, message, &text)),
            Request::Delete { channel, message } => self.act("Could not delete the message", move |http| async move {
                http.delete_message(channel, message).await
            }),
            Request::React { channel, message, emoji, add, inline } => {
                let place = if inline { "Message Inline Button" } else { "Message Reaction Picker" };
                self.act("Reaction failed", move |http| async move {
                    if add {
                        http.add_reaction(channel, message, &emoji, place).await
                    } else {
                        http.remove_reaction(channel, message, &emoji, place).await
                    }
                });
            }
            Request::Emojis => return self.draw(|session| to_json(view::emojis(session))),
            Request::Retry { channel, nonce } => {
                let draft = self.lock().unsent.remove(&nonce);
                self.drop_pending(channel, &nonce);
                if let Some(draft) = draft {
                    self.send(channel, draft);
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
            Request::Notified { channels } => {
                for channel in channels {
                    self.lock().notified.insert(channel);
                    self.tell_read(channel);
                }
            }
            Request::Reply { channel, text } => self.reply(channel, text),
            Request::MarkRead { channel } => self.mark_read(channel),
            Request::ServerOf { channel } => {
                return self.draw(|session| {
                    to_json(session.store.read(|state| {
                        state.channels.get(&channel)?.guild_id.map(|id| id.to_string())
                    }))
                });
            }

            Request::People(request) => return self.people_request(request),
            Request::Server(request) => return self.server_request(request),
            Request::Call(request) => return self.call_request(request),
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

    fn start_account(self: &Arc<Self>, token: Token, user_id: Option<Snowflake>, label: Option<String>) {
        let id = session::account_id(&token);
        let store = {
            let mut inner = self.lock();
            if inner.account == Some(id) {
                return;
            }
            if let Some(account) = inner.account.take() {
                self.command(Command::StopAccount { account });
            }
            let session = Session::new(Account {
                user_id,
                token: token.clone(),
                label,
            });
            let store = session.store.clone();
            inner.account = Some(id);
            inner.session = Some(session);
            inner.people = Default::default();
            inner.servers = Default::default();
            inner.acks.clear();
            inner.unsent.clear();
            inner.seen = Seen::load(self.seen_file.clone());
            store
        };
        self.forget_calls();
        self.command(Command::StartAccount {
            account: id,
            token,
            store,
        });
        self.mark(changed::ALL);
    }

    fn log_out(self: &Arc<Self>) {
        self.forget_calls();
        let mut inner = self.lock();
        if let Some(account) = inner.account.take() {
            self.command(Command::StopAccount { account });
        }
        inner.session = None;
        inner.people = Default::default();
        inner.servers = Default::default();
        inner.acks.clear();
        inner.unsent.clear();
        inner.notified.clear();
        inner.told.clear();
        inner.seen.forget();
        kc_core::page::show_home();
        self.mark(changed::ALL);
    }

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
                let name = user.display_name().to_owned();
                {
                    let mut inner = self.lock();
                    // Cancelled while Discord was asked who this is.
                    if !inner.sign_in.busy {
                        return;
                    }
                    inner.sign_in = SignIn::default();
                }
                self.say(json!({"type": "signedIn", "token": token.expose(), "name": name}));
                self.start_account(token, Some(user.id), Some(name));
            }
            UiEvent::LoginFailed { message } => {
                self.lock().sign_in.busy = false;
                self.show_feedback(login::general(message));
            }
            UiEvent::Connected { account } => self.set_connection(account, ConnState::Connected),
            UiEvent::Resumed { account } => self.set_connection(account, ConnState::Ready),
            UiEvent::Ready { account, user } => {
                if self.lock().account != Some(account) {
                    return;
                }
                self.set_connection(account, ConnState::Ready);
                if let (Some(user), Some(session)) = (user, &mut self.lock().session) {
                    session.user = Some(user);
                }
                self.after_ready(account);
                self.tell_missed();
                self.ready.notify_waiters();
                self.mark(changed::ALL & !changed::LOGIN);
            }
            UiEvent::GatewayClosed {
                account,
                code,
                reason,
                fatal,
            } => {
                let signed_out = fatal && code == Some(4004);
                if fatal && self.lock().account == Some(account) {
                    let state = if signed_out { "signedOut" } else { "stopped" };
                    self.say(json!({"type": "link", "state": state}));
                }
                self.set_connection(
                    account,
                    match (signed_out, fatal) {
                        (true, _) => ConnState::SignedOut,
                        (_, true) => ConnState::Stopped,
                        _ => ConnState::Disconnected,
                    },
                );
                if fatal && !signed_out {
                    self.notice(format!("Discord closed the connection: {reason}"));
                }
            }
            UiEvent::StoreEvent { account, event } => {
                if self.lock().account == Some(account) {
                    self.store_event(event);
                }
            }
            UiEvent::Error { account, message } => {
                {
                    let mut inner = self.lock();
                    if account.is_some() && account != inner.account {
                        return;
                    }
                    // A channel whose first messages did not come may be
                    // tried again by opening it again.
                    if let Some(session) = &mut inner.session
                        && let Some(channel) = session.selected_channel
                        && session.store.read(|state| state.messages(channel).is_empty())
                    {
                        session.fetched.remove(&channel);
                        session.history.entry(channel).or_default().loading = false;
                    }
                }
                self.mark(changed::MESSAGES);
                self.notice(message);
            }
            UiEvent::AccountChange { account, change } => self.account_change(account, change),
            // Video has no screen here yet.
            other => self.call_event(other),
        }
    }

    fn set_connection(&self, account: AccountId, connection: ConnState) {
        let mut inner = self.lock();
        if inner.account == Some(account)
            && let Some(session) = &mut inner.session
        {
            session.connection = connection;
            self.mark(changed::SESSION);
        }
    }

    /// A new gateway session (not a resumed one, so after a while away) has
    /// no subscriptions and has missed messages: the open server's
    /// subscription comes back, and the open channel is loaded afresh (the
    /// others when they are next opened).
    fn after_ready(&self, account: AccountId) {
        if let Some(me) = self.me() {
            kc_app::safety::logged_in(me);
        }
        self.restore_channel(account);
        Self::members_again(&mut self.lock());
    }

    fn restore_channel(&self, account: AccountId) {
        let mut inner = self.lock();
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
        session.history.entry(channel).or_default().loading = true;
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

    fn store_event(self: &Arc<Self>, event: StoreEvent) {
        self.call_store_event(&event);
        let people = self.people_event(&event);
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
                self.notify(channel_id, message_id);
                if selected == Some(channel_id) {
                    self.read_open_channel();
                    changed::MESSAGES | changed::TYPING | changed::LISTS
                } else {
                    changed::LISTS
                }
            }
            StoreEvent::MessageUpdated { channel_id, .. } | StoreEvent::MessageDeleted { channel_id, .. } => {
                if let StoreEvent::MessageDeleted { message_id, .. } = event
                    && self.lock().notified.contains(&channel_id)
                {
                    self.say(to_json(Notice::Deleted {
                        channel: channel_id.to_string(),
                        message: message_id.to_string(),
                    }));
                }
                if selected != Some(channel_id) {
                    return;
                }
                changed::MESSAGES
            }
            StoreEvent::HistoryLoaded(channel_id) => {
                self.history_loaded(channel_id);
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
            StoreEvent::ReadStateUpdated(channel) => {
                self.tell_read(channel);
                changed::LISTS | changed::INBOX
            }
            StoreEvent::SettingsUpdated
            | StoreEvent::GuildAdded(_)
            | StoreEvent::GuildUpdated(_)
            | StoreEvent::GuildRemoved(_)
            | StoreEvent::GuildChannelsLoaded(_)
            | StoreEvent::ChannelAdded(_)
            | StoreEvent::ChannelUpdated(_)
            | StoreEvent::ChannelRemoved(_) => changed::LISTS,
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
                let mut inner = self.lock();
                inner.seen.save();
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

    /// Whether this channel's chat is on this phone's screen.
    fn viewing(&self, channel: Snowflake) -> bool {
        let inner = self.lock();
        let open = inner.session.as_ref().and_then(|session| session.selected_channel);
        inner.focused && inner.shown && open == Some(channel)
    }

    /// A message arrived: tell the phone, if it should be told.
    fn notify(&self, channel: Snowflake, message: Snowflake) {
        let viewing = self.viewing(channel);
        let mut inner = self.lock();
        let Some(session) = &inner.session else { return };
        let notice = session.store.read(|state| notify::message(state, channel, message, viewing));
        // Pending messages have ids of their own making.
        let real = session.store.read(|state| {
            let message = state.messages.get(&channel)?.get(message)?;
            Some(message.send_state == SendState::Sent)
        });
        if real != Some(true) {
            return;
        }
        inner.seen.note(message, notice.is_some());
        let Some(notice) = notice else { return };
        if inner.told.contains(&message) {
            return;
        }
        inner.told.push_back(message);
        if inner.told.len() > 64 {
            inner.told.pop_front();
        }
        inner.notified.insert(channel);
        drop(inner);
        self.say(to_json(notice));
    }

    /// After a session that could not be resumed: what came in meanwhile.
    fn tell_missed(&self) {
        let missed = {
            let mut inner = self.lock();
            let Some(session) = &inner.session else { return };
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
        };
        for notice in missed {
            self.say(to_json(notice));
        }
        // Kotlin answers with what it still shows, to clear what was read.
        self.say(json!({"type": "synced"}));
    }

    /// A channel's read mark moved: its notification goes, or loses what
    /// was read.
    fn tell_read(&self, channel: Snowflake) {
        let up_to = {
            let mut inner = self.lock();
            if !inner.notified.contains(&channel) {
                return;
            }
            let Some(session) = &inner.session else { return };
            let (read, newest) = session.store.read(|state| {
                let read = state.read_states.get(&channel).and_then(|read| read.last_message_id);
                (read, state.last_message_id(channel))
            });
            let Some(read) = read else { return };
            if Some(read) >= newest {
                inner.notified.remove(&channel);
            }
            read
        };
        self.say_read(channel, up_to);
    }

    fn say_read(&self, channel: Snowflake, up_to: Snowflake) {
        self.say(to_json(Notice::Read {
            channel: channel.to_string(),
            up_to: up_to.to_string(),
        }));
    }

    /// "Mark as read" on a notification, as the desktop's menu does it.
    fn mark_read(&self, channel: Snowflake) {
        let mut inner = self.lock();
        let Some(session) = &inner.session else { return };
        let (http, store) = (session.http.clone(), session.store.clone());
        let Some(message_id) = store.read(|state| state.last_message_id(channel)) else { return };
        store.mark_read(channel, message_id);
        inner.notified.remove(&channel);
        drop(inner);
        self.command(Command::Ack {
            http,
            channel,
            message_id,
        });
        self.say_read(channel, message_id);
        self.mark(changed::LISTS);
    }

    /// Sends a reply from a notification, which may have started the app:
    /// then it waits for the connection first.
    fn reply(self: &Arc<Self>, channel: Snowflake, text: String) {
        let shared = self.clone();
        self.runtime.spawn(async move {
            let known = tokio::time::timeout(REPLY_PATIENCE, async {
                loop {
                    let ready = shared.ready.notified();
                    tokio::pin!(ready);
                    // Counts from here on, so a READY just now is not missed.
                    ready.as_mut().enable();
                    let found = shared.lock().session.as_ref().is_some_and(|session| {
                        session.store.read(|state| state.channels.contains_key(&channel))
                    });
                    if found {
                        return;
                    }
                    ready.await;
                }
            })
            .await;
            if known.is_err() || !shared.send(channel, Draft { text: text.clone(), reply_to: None, files: Vec::new() }) {
                shared.say(to_json(Notice::Unsent {
                    channel: channel.to_string(),
                    text,
                }));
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
                .channel_tree(server)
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
                gateway.call_connect(id);
                if let Some(recipient) = channel.dm_recipient().map(|user| user.id) {
                    let http = session.http.clone();
                    self.runtime.spawn(async move {
                        let _ = http.open_dm_profiles(recipient).await;
                    });
                }
            }
            session.selected_channel = Some(id);
            if !already_open {
                session.last_typing = None;
            }
            session.dm_mode = channel.is_private();
            session.selected_guild = channel.guild_id;
            if let Some(guild) = channel.guild_id {
                session.last_channel.insert(guild, id);
            }
            if session.fetched.insert(id) {
                session.history.entry(id).or_default().loading = true;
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
        self.mark(changed::MESSAGES | changed::TYPING);
    }

    fn history_loaded(&self, channel: Snowflake) {
        let mut inner = self.lock();
        let first_page = usize::from(pages::initial_page(inner.window_height));
        let Some(session) = &mut inner.session else { return };
        let count = session.store.read(|state| {
            state.messages.get(&channel).map_or(0, |buffer| {
                buffer
                    .messages()
                    .iter()
                    .filter(|message| message.send_state == SendState::Sent)
                    .count()
            })
        });
        let history = session.history.entry(channel).or_default();
        history.loading = false;
        // Fewer than were asked for: that is all there is.
        history.reached_top |= count < first_page;
    }

    fn load_older(self: &Arc<Self>, channel: Snowflake) {
        let mut inner = self.lock();
        let account = inner.account;
        let page = pages::scroll_page(inner.window_height);
        let Some(session) = &mut inner.session else { return };
        let oldest = session.store.read(|state| {
            let messages = state.messages.get(&channel)?.messages();
            messages
                .iter()
                .find(|message| message.send_state == SendState::Sent)
                .map(|message| message.id)
        });
        let Some(oldest) = oldest else { return };
        let history = session.history.entry(channel).or_default();
        if history.loading || history.reached_top {
            return;
        }
        history.loading = true;
        let (http, store) = (session.http.clone(), session.store.clone());
        drop(inner);
        self.mark(changed::MESSAGES);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let result = http.messages(channel, page, Some(oldest)).await;
            {
                let mut inner = shared.lock();
                // Logged out meanwhile.
                if inner.account != account {
                    return;
                }
                let Some(session) = &mut inner.session else { return };
                let history = session.history.entry(channel).or_default();
                history.loading = false;
                if let Ok(messages) = &result {
                    history.reached_top = messages.len() < usize::from(page);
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
        }
        self.read_open_channel();
    }

    /// Marks the open channel read up to its newest message while it is in
    /// view: at once here, and on Discord at once too unless an ack of it
    /// went out less than [`ACK_DELAY`] ago, when the newest one read goes
    /// out as that time runs out.
    fn read_open_channel(self: &Arc<Self>) {
        let mut inner = self.lock();
        if !inner.focused || !inner.reading {
            return;
        }
        let account = inner.account;
        let Some(session) = &inner.session else { return };
        let Some(channel) = session.selected_channel else { return };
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
            self.say_read(channel, message_id);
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
            let mut inner = shared.lock();
            if inner.account != account {
                return;
            }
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

    /// The desktop's `dispatch_send`: shown at once under the web client's
    /// nonce, then confirmed or marked failed. False when nothing was sent
    /// (the text stays in the message box).
    fn send(self: &Arc<Self>, channel: Snowflake, draft: Draft) -> bool {
        let content = draft.text.trim().to_owned();
        let reply_to = draft.reply_to;
        if content.is_empty() && draft.files.is_empty() || self.too_long(&content) {
            return false;
        }
        let mut inner = self.lock();
        let account = inner.account;
        let Some(session) = &inner.session else { return false };
        let (http, store) = (session.http.clone(), session.store.clone());
        let nonce = store.read(|state| state.me.clone()).map(|me| {
            let nonce = kc_http::HttpClient::new_nonce();
            let id = Snowflake(nonce.parse().unwrap_or_default());
            let mut message = Message::pending(id, channel, me, content.clone(), nonce.clone());
            message.attachments = pending_attachments(&draft.files);
            if let Some(target) = reply_to {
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
            nonce
        });
        if let Some(nonce) = &nonce {
            inner.unsent.insert(nonce.clone(), draft.clone());
        }
        drop(inner);
        self.mark(changed::MESSAGES);

        // A reply's reference names the server, as the web client's does.
        let guild_id = store.read(|state| state.channels.get(&channel)?.guild_id);
        let shared = self.clone();
        self.runtime.spawn(async move {
            let sent = async {
                let outgoing = Outgoing {
                    content,
                    reply_to,
                    mention_reply: true,
                    attachments: upload(&http, channel, &draft.files).await?,
                    nonce: nonce.clone(),
                    guild_id,
                    ..Outgoing::default()
                };
                http.send(channel, &outgoing).await.map_err(|error| match error.slowmode_wait() {
                    Some(wait) => {
                        format!("slowmode is on, you can send again in {} s", wait.max(1.0).ceil())
                    }
                    None => error.to_string(),
                })
            };
            match sent.await {
                Ok(message) => {
                    draft.forget_files();
                    if let Some(nonce) = &nonce {
                        shared.lock().unsent.remove(nonce);
                    }
                    // Reconciled at once; the gateway's echo is idempotent.
                    if let Ok(value) = serde_json::to_value(&message) {
                        store.apply("MESSAGE_CREATE", &value);
                    }
                }
                Err(error) => {
                    if let Some(nonce) = &nonce {
                        store.set_send_state(channel, nonce, SendState::Failed);
                    }
                    if shared.lock().account != account {
                        return;
                    }
                    if !shared.viewing(channel) {
                        shared.say(to_json(Notice::Unsent {
                            channel: channel.to_string(),
                            text: draft.text,
                        }));
                    } else {
                        shared.notice(format!("Message not sent: {error}"));
                    }
                }
            }
        });
        true
    }

    fn too_long(&self, content: &str) -> bool {
        let length = content.chars().count();
        if length > LONGEST {
            self.notice(format!("That message is {} characters too long", length - LONGEST));
        }
        length > LONGEST
    }

    /// Changes a message's text. False when it cannot be sent as it is (the
    /// text stays in the message box).
    fn edit(self: &Arc<Self>, channel: Snowflake, id: Snowflake, text: &str) -> bool {
        let content = text.trim().to_owned();
        if content.is_empty() || self.too_long(&content) {
            return false;
        }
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
