use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use kc_core::super_properties::SuperProperties;
use kc_core::{Snowflake, Token};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wreq::ws::message::{CloseFrame, Message};
use tracing::{debug, error, info, warn};

use crate::compress::ZlibStream;
use crate::link::{self, Link, Moment, News, Pulse};
use crate::{DEFAULT_GATEWAY, GATEWAY_VERSION};

/// Guild subscriptions (the web client's op 37; op 14 is deprecated).
const GUILD_SUBSCRIPTIONS_BULK: i64 = 37;
/// The heartbeat the web client sends: op 1 plus whether the user is there.
const QOS_HEARTBEAT: i64 = 40;
/// The version of the heartbeat's QoS payload the web client sends.
const QOS_VERSION: u64 = 31;
/// The time-spent message. The web client sends it right after READY
/// (together with a heartbeat) and otherwise only when its analytics session
/// rotates; it never resends it on a timer (Chrome captures, 2026-11-23).
const UPDATE_TIME_SPENT_SESSION_ID: i64 = 41;
/// After READY the web client first sets its voice state and presence, then
/// (about half a second later) sends the time-spent message and a heartbeat.
const AFTER_READY: Duration = Duration::from_millis(600);
/// How long a connection may take to open and say HELLO, and how long an old
/// one has to answer once the network under it changed.
const OPENING: Duration = Duration::from_secs(30);
const STILL_THERE: Duration = Duration::from_secs(15);
/// The waits between attempts, doubling from the first to the last.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LAST_WAIT: Duration = Duration::from_secs(30);

/// How long to wait before the next connection, given how the last one
/// ended. `backoff` is the wait that is due by itself.
fn wait_after(outcome: Outcome, established: bool, backoff: &mut Duration) -> Duration {
    // A connection that got as far as READY or RESUMED was healthy: the next
    // drop starts the backoff over.
    if established {
        *backoff = FIRST_WAIT;
    }
    // Discord answered, so it can be reached: only the old session is gone.
    // A new one may be asked for after 1 to 5 s (Discord's documentation;
    // the Chrome captures hold no refused resume). If that is refused too,
    // the backoff grows again.
    if matches!(outcome, Outcome::ResumeRefused) {
        *backoff = FIRST_WAIT * 2;
        return Duration::from_secs(1) + Duration::from_secs(4).mul_f64(random_fraction());
    }
    let wait = *backoff;
    *backoff = (wait * 2).min(LAST_WAIT);
    wait
}

/// What an invalid session (op 9) means for the connection it came on.
fn invalid_session(resumable: bool, resuming: bool, established: bool) -> Outcome {
    if !resumable && resuming && !established {
        Outcome::ResumeRefused
    } else {
        Outcome::Reconnect { resumable }
    }
}

/// The member-list range the web client asks for first: the top hundred
/// rows, and only those until the list is scrolled (Chrome captures,
/// 2026-11-23).
const FIRST_MEMBER_RANGE: [[u32; 2]; 1] = [[0, 99]];

/// The `client_launch_id` of the fast-connect identify. The web client's
/// gateway socket makes its own random id per page load, separate from the
/// one its REST requests and the time-spent message carry (in all seven
/// Chrome identifies, 2026-11-23, the two differ).
static IDENTIFY_LAUNCH_ID: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| uuid::Uuid::new_v4().to_string());

/// A random number in `[0, 1)`, for timing jitter.
fn random_fraction() -> f64 {
    // The low 53 bits of a v4 UUID are all random (its version and variant
    // bits sit higher up).
    const BITS: u64 = (1 << 53) - 1;
    (uuid::Uuid::new_v4().as_u128() as u64 & BITS) as f64 / (BITS + 1) as f64
}

/// Discord closes a connection that sends more than this many messages in
/// [`SEND_WINDOW`] (close code 4008).
const SEND_LIMIT: usize = 120;
const SEND_WINDOW: Duration = Duration::from_secs(60);
/// Kept free of commands, so heartbeats always fit.
const HEARTBEAT_RESERVE: usize = 10;

/// What one connection has sent in the last minute.
#[derive(Default)]
struct SendBudget {
    sent: VecDeque<Instant>,
}

impl SendBudget {
    fn record(&mut self, now: Instant) {
        self.sent.push_back(now);
    }

    /// How long until another command may go, or `None` if it may now. Only
    /// `SEND_LIMIT - HEARTBEAT_RESERVE` of the window go to commands.
    fn command_wait(&mut self, now: Instant) -> Option<Duration> {
        while self
            .sent
            .front()
            .is_some_and(|sent| *sent + SEND_WINDOW <= now)
        {
            self.sent.pop_front();
        }
        let allowed = SEND_LIMIT - HEARTBEAT_RESERVE;
        if self.sent.len() < allowed {
            return None;
        }
        // The oldest sends must age out until one slot is free.
        let freeing = self.sent[self.sent.len() - allowed];
        Some((freeing + SEND_WINDOW).saturating_duration_since(now))
    }
}

/// Queues a command, folding it into one already waiting where only the
/// newest matters: one presence update, one voice state per server (or for
/// DMs), and guild subscriptions of the same shape folded into one message
/// with the channels merged. Subscriptions of different shapes (a server's
/// typing and activities, its member list) stay apart, as the web client
/// sends them apart.
fn enqueue(pending: &mut VecDeque<Value>, payload: Value) {
    let op = payload["op"].as_i64();
    let guild = payload["d"]["guild_id"].clone();
    match op {
        Some(3) => {
            pending.retain(|queued| queued["op"].as_i64() != Some(3));
        }
        Some(4) => {
            pending.retain(|queued| {
                !(queued["op"].as_i64() == Some(4) && queued["d"]["guild_id"] == guild)
            });
        }
        Some(GUILD_SUBSCRIPTIONS_BULK) => {
            if let Some(queued) = pending.iter_mut().find(|queued| {
                queued["op"].as_i64() == Some(GUILD_SUBSCRIPTIONS_BULK)
                    && same_shape(&queued["d"]["subscriptions"], &payload["d"]["subscriptions"])
            }) {
                merge_subscriptions(&mut queued["d"]["subscriptions"], &payload["d"]["subscriptions"]);
                return;
            }
        }
        _ => {}
    }
    pending.push_back(payload);
}

/// Whether two guild subscription messages can fold into one: every guild
/// both name subscribes to the same fields, and they share a field shape.
fn same_shape(into: &Value, from: &Value) -> bool {
    let keys = |entry: &Value| -> Vec<String> {
        entry.as_object().map(|entry| entry.keys().cloned().collect()).unwrap_or_default()
    };
    let (Some(into), Some(from)) = (into.as_object(), from.as_object()) else {
        return false;
    };
    let shape = |subscriptions: &serde_json::Map<String, Value>| {
        subscriptions.values().next().map(keys)
    };
    shape(into) == shape(from)
        && from
            .iter()
            .all(|(guild, entry)| into.get(guild).is_none_or(|queued| keys(queued) == keys(entry)))
}

/// Folds guild subscriptions into ones already waiting: per guild, the
/// channel ranges merge and the newest feature flags win.
fn merge_subscriptions(into: &mut Value, from: &Value) {
    let (Some(into), Some(from)) = (into.as_object_mut(), from.as_object()) else {
        return;
    };
    for (guild, update) in from {
        let entry = into.entry(guild.clone()).or_insert_with(|| json!({}));
        let Some(update) = update.as_object() else {
            continue;
        };
        for (key, value) in update {
            match (entry.get_mut(key), key.as_str()) {
                (Some(Value::Object(channels)), "channels") => {
                    if let Some(new) = value.as_object() {
                        for (channel, ranges) in new {
                            channels.insert(channel.clone(), ranges.clone());
                        }
                    }
                }
                _ => {
                    entry[key] = value.clone();
                }
            }
        }
    }
}

/// Whether the user is at the app, for the heartbeat's QoS payload and
/// whether to send one at once when the user comes back.
#[derive(Default)]
struct Activity {
    focused: AtomicBool,
    rtc_connected: AtomicBool,
    /// What the last heartbeat sent (or queued) said about `active`.
    reported_active: AtomicBool,
}

impl Activity {
    fn qos(&self) -> Value {
        let mut reasons = Vec::new();
        if self.focused.load(Ordering::Relaxed) {
            reasons.push("foregrounded");
        }
        if self.rtc_connected.load(Ordering::Relaxed) {
            reasons.push("rtc_connected");
        }
        json!({"active": !reasons.is_empty(), "ver": QOS_VERSION, "reasons": reasons})
    }

    fn active(&self) -> bool {
        self.focused.load(Ordering::Relaxed) || self.rtc_connected.load(Ordering::Relaxed)
    }
}

/// Events a gateway connection publishes to its consumer.
#[derive(Clone, Debug)]
pub enum GatewayEvent {
    /// The socket is up and HELLO has been processed.
    Hello { heartbeat_interval: u64 },
    /// A dispatch with `op: 0`.
    Dispatch { name: String, data: Value },
    /// Session resumed after a reconnect.
    Resumed,
    /// Discord asked us to reconnect (op 7).
    Reconnect,
    /// Session is not resumable (op 9).
    InvalidSession { resumable: bool },
    /// The connection is gone; another follows by itself.
    Dropped,
    /// Discord closed the socket. When `fatal` (bad token, invalid
    /// intents, ...) the loop stops; otherwise it reconnects by itself.
    Closed {
        code: Option<u16>,
        reason: String,
        fatal: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Reconnect { resumable: bool },
    /// Discord answered, but the old session cannot be resumed.
    ResumeRefused,
    Fatal,
}

/// A single account's gateway connection.
#[derive(Clone)]
pub struct Gateway {
    token: Token,
    activity: Arc<Activity>,
}

#[derive(Default)]
struct Session {
    id: Option<String>,
    resume_url: Option<String>,
    seq: Option<u64>,
    /// READY's `qos_token`, handed back in the next identify.
    qos_token: Option<String>,
    /// Identifies sent so far; the first is a cold start.
    identifies: u32,
    /// The presence last sent (op 3), which a new identify repeats.
    presence: Option<Value>,
    /// Commands over the send budget, taken before READY, or lost with the
    /// connection they were written to: the next one sends them.
    pending: VecDeque<Value>,
}

/// A handle for sending payloads (voice state, streams, presence) over the
/// gateway connection owned by the run loop.
#[derive(Clone)]
pub struct GatewayHandle {
    tx: mpsc::UnboundedSender<Value>,
    activity: Arc<Activity>,
}

impl GatewayHandle {
    /// A handle attached to no connection: what it sends arrives on the
    /// returned receiver. For tests of what would be sent.
    pub fn detached() -> (Self, mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            Self {
                tx,
                activity: Arc::default(),
            },
            rx,
        )
    }

    /// Whether a window of the app has focus. Becoming active sends a
    /// heartbeat at once, as the web client does.
    pub fn set_focused(&self, focused: bool) {
        self.set_activity(&self.activity.focused, focused);
    }

    /// Whether the account is in a call or voice channel.
    pub fn set_rtc_connected(&self, connected: bool) {
        self.set_activity(&self.activity.rtc_connected, connected);
    }

    /// Becoming active sends a heartbeat at once only when the last one sent
    /// said `active: false`; the web client stays quiet when Discord already
    /// knows (Chrome captures, 2026-11-23).
    fn set_activity(&self, flag: &AtomicBool, value: bool) {
        if flag.swap(value, Ordering::Relaxed) != value
            && self.activity.active()
            && !self.activity.reported_active.swap(true, Ordering::Relaxed)
        {
            self.send(json!({"op": QOS_HEARTBEAT}));
        }
    }

    pub fn send(&self, payload: Value) {
        let _ = self.tx.send(payload);
    }

    pub fn update_voice_state(
        &self,
        guild_id: Option<Snowflake>,
        channel_id: Option<Snowflake>,
        self_mute: bool,
        self_deaf: bool,
        self_video: bool,
    ) {
        self.set_rtc_connected(channel_id.is_some());
        self.send(json!({
            "op": 4,
            "d": {
                "guild_id": guild_id,
                "channel_id": channel_id,
                "self_mute": self_mute,
                "self_deaf": self_deaf,
                "self_video": self_video,
                "flags": 2,
            }
        }));
    }

    /// Starts a Go Live stream. In a guild voice channel pass the guild id;
    /// in a DM or group-DM call pass `None`, which starts a `call` stream.
    pub fn stream_create(&self, guild_id: Option<Snowflake>, channel_id: Snowflake) {
        let data = match guild_id {
            Some(guild_id) => json!({
                "type": "guild",
                "guild_id": guild_id,
                "channel_id": channel_id,
                "preferred_region": null,
            }),
            None => json!({
                "type": "call",
                "channel_id": channel_id,
                "preferred_region": null,
            }),
        };
        self.send(json!({ "op": 18, "d": data }));
    }

    pub fn stream_delete(&self, stream_key: &str) {
        self.send(json!({"op": 19, "d": {"stream_key": stream_key}}));
    }

    pub fn stream_watch(&self, stream_key: &str) {
        self.send(json!({"op": 20, "d": {"stream_key": stream_key}}));
    }

    pub fn stream_pause(&self, stream_key: &str, paused: bool) {
        self.send(json!({"op": 22, "d": {"stream_key": stream_key, "paused": paused}}));
    }

    /// Announces the account's status for this session. `status` is
    /// `online`, `idle`, `dnd` or `invisible`; `custom` is the custom status
    /// text and optional unicode emoji. Limited to 5 updates per 20 seconds.
    /// Sends the account's presence: its status and, if set, its custom
    /// status -- text plus an emoji, given by name (Unicode, or a server
    /// emoji's name) and, for a server emoji, its id.
    pub fn update_presence(
        &self,
        status: &str,
        custom: Option<(&str, Option<&str>, Option<Snowflake>)>,
        afk: bool,
    ) {
        self.update_presence_since(status, custom, 0, afk);
    }

    /// [`Self::update_presence`] with `since`: when the user went idle, in
    /// Unix milliseconds (0 when not idle).
    pub fn update_presence_since(
        &self,
        status: &str,
        custom: Option<(&str, Option<&str>, Option<Snowflake>)>,
        since: u64,
        afk: bool,
    ) {
        let activities = match custom {
            // The web client's custom status activity, in its order: an
            // emoji (null without one) and empty metadata.
            Some((text, emoji_name, emoji_id)) => {
                let emoji = (emoji_name.is_some() || emoji_id.is_some()).then(|| {
                    json!({
                        "name": emoji_name.unwrap_or(""),
                        "id": emoji_id.map(|id| id.to_string()),
                    })
                });
                vec![json!({
                    "name": "Custom Status",
                    "type": 4,
                    "state": text,
                    "emoji": emoji,
                    "metadata": {},
                })]
            }
            None => Vec::new(),
        };
        self.send(json!({
            "op": 3,
            "d": { "status": status, "since": since, "activities": activities, "afk": afk }
        }));
    }

    /// Asks for specific guild members (answered by GUILD_MEMBERS_CHUNK).
    /// The REST member endpoints are not safe for user accounts.
    pub fn request_members(&self, guild_id: Snowflake, user_ids: &[Snowflake]) {
        if user_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = user_ids
            .iter()
            .take(100)
            .map(Snowflake::to_string)
            .collect();
        self.send(json!({
            "op": 8,
            "d": { "guild_id": [guild_id.to_string()], "user_ids": ids, "presences": false }
        }));
    }

    /// Stops the subscriptions of `guild_ids` (typing, activities, member
    /// lists), as the web client does when the user goes idle; threads stay.
    pub fn unsubscribe_guilds(&self, guild_ids: &[Snowflake]) {
        if guild_ids.is_empty() {
            return;
        }
        let mut subscriptions = serde_json::Map::new();
        for guild_id in guild_ids {
            subscriptions.insert(
                guild_id.to_string(),
                json!({
                    "typing": false,
                    "threads": true,
                    "activities": false,
                    "members": [],
                    "member_updates": false,
                    "channels": {},
                    "thread_member_lists": [],
                }),
            );
        }
        self.send(json!({
            "op": GUILD_SUBSCRIPTIONS_BULK,
            "d": { "subscriptions": subscriptions }
        }));
    }

    /// Opening a DM: asks whether a call is going on in it (op 13), as the
    /// web client does when it shows a DM.
    pub fn call_connect(&self, channel_id: Snowflake) {
        self.send(json!({"op": 13, "d": {"channel_id": channel_id.to_string()}}));
    }

    /// Opening a server: asks for its voice channels' statuses and call
    /// start times (op 43), as the web client does.
    pub fn request_channel_info(&self, guild_id: Snowflake) {
        self.send(json!({
            "op": 43,
            "d": {"guild_id": guild_id.to_string(), "fields": ["status", "voice_start_time"]}
        }));
    }

    /// Asks for these servers' soundboards (op 31); each answers with
    /// SOUNDBOARD_SOUNDS, as the web client does when its soundboard opens.
    pub fn request_soundboard_sounds(&self, guild_ids: &[Snowflake]) {
        if guild_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = guild_ids.iter().map(Snowflake::to_string).collect();
        self.send(json!({"op": 31, "d": {"guild_ids": ids}}));
    }

    /// Searches guild members by name prefix, for @mention autocomplete.
    pub fn search_members(&self, guild_id: Snowflake, query: &str, limit: u8) {
        self.send(json!({
            "op": 8,
            "d": {
                "guild_id": [guild_id.to_string()],
                "query": query,
                "limit": limit.clamp(1, 100),
                "presences": true,
            }
        }));
    }

    /// Subscribes to a server's typing, activities and threads, as the web
    /// client does once per server the first time it is opened in a session
    /// (and again when the user comes back from idle). Its message has no
    /// channels, and its keys come in this order (Chrome captures,
    /// 2026-11-23).
    pub fn subscribe_guild(&self, guild_id: Snowflake) {
        self.send(json!({
            "op": GUILD_SUBSCRIPTIONS_BULK,
            "d": { "subscriptions": { guild_id.to_string(): {
                "typing": true,
                "activities": true,
                "threads": true,
            } } }
        }));
    }

    /// Subscribes to a channel's member list (GUILD_MEMBER_LIST_UPDATE), its
    /// first hundred rows. The web client sends this on its own, apart from
    /// the server's subscription, and only while the member list shows.
    pub fn subscribe_member_list(&self, guild_id: Snowflake, channel_id: Snowflake) {
        self.subscribe_member_ranges(guild_id, channel_id, &FIRST_MEMBER_RANGE);
    }

    /// The same with these rows of it, as the list is scrolled
    /// (`kc_state::member_list::ranges`): they replace the ones before.
    pub fn subscribe_member_ranges(&self, guild_id: Snowflake, channel_id: Snowflake, ranges: &[[u32; 2]]) {
        self.send(json!({
            "op": GUILD_SUBSCRIPTIONS_BULK,
            "d": { "subscriptions": { guild_id.to_string(): {
                "channels": { channel_id.to_string(): ranges },
            } } }
        }));
    }

    /// Subscribes to a server and one channel's member list:
    /// [`Self::subscribe_guild`] then [`Self::subscribe_member_list`].
    pub fn subscribe_channel(&self, guild_id: Snowflake, channel_id: Snowflake) {
        self.subscribe_guild(guild_id);
        self.subscribe_member_list(guild_id, channel_id);
    }
}

impl Gateway {
    pub fn new(token: Token) -> Self {
        Self {
            token,
            activity: Arc::default(),
        }
    }

    /// Starts the connection on a Tokio task and returns the command handle
    /// plus the event stream.
    pub fn start(
        self,
    ) -> (
        GatewayHandle,
        mpsc::UnboundedReceiver<GatewayEvent>,
        tokio::task::JoinHandle<()>,
    ) {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let activity = self.activity.clone();
        let task = tokio::spawn(self.run_with(event_tx, command_rx));
        (
            GatewayHandle {
                tx: command_tx,
                activity,
            },
            event_rx,
            task,
        )
    }

    /// Connects and publishes events until the connection ends. Reconnects with
    /// backoff internally; returns only on a fatal close.
    pub async fn run(self, events: mpsc::UnboundedSender<GatewayEvent>) {
        let (_command_tx, command_rx) = mpsc::unbounded_channel();
        self.run_with(events, command_rx).await;
    }

    async fn run_with(
        self,
        events: mpsc::UnboundedSender<GatewayEvent>,
        commands: mpsc::UnboundedReceiver<Value>,
    ) {
        self.run_session(Session::default(), events, commands).await;
    }

    async fn run_session(
        self,
        mut session: Session,
        events: mpsc::UnboundedSender<GatewayEvent>,
        mut commands: mpsc::UnboundedReceiver<Value>,
    ) {
        let mut backoff = FIRST_WAIT;
        let mut link = Link::new();

        loop {
            if link.online().await {
                backoff = FIRST_WAIT;
            }
            link::tell(Pulse::Connecting);
            let mut established = false;
            let outcome = self
                .connect_once(&mut session, &events, &mut commands, &mut established, &mut link)
                .await;
            link::tell(Pulse::Down);
            let resumable = match outcome {
                Outcome::Fatal => {
                    info!("gateway stopped after fatal close");
                    return;
                }
                Outcome::ResumeRefused => false,
                Outcome::Reconnect { resumable } => resumable,
            };
            let _ = events.send(GatewayEvent::Dropped);
            if !resumable {
                session.id = None;
                session.resume_url = None;
                session.seq = None;
                // Said anew once the new session is ready.
                session.pending.retain(|command| {
                    !matches!(command["op"].as_i64(), Some(3 | GUILD_SUBSCRIPTIONS_BULK))
                });
            }
            let wait = wait_after(outcome, established, &mut backoff);
            warn!(wait_ms = wait.as_millis() as u64, resumable, "gateway reconnecting");
            if link.rest(wait).await {
                backoff = FIRST_WAIT;
            }
        }
    }

    async fn connect_once(
        &self,
        session: &mut Session,
        events: &mpsc::UnboundedSender<GatewayEvent>,
        commands: &mut mpsc::UnboundedReceiver<Value>,
        established: &mut bool,
        link: &mut Link,
    ) -> Outcome {
        let resuming = session.id.is_some();
        let url = match (&session.id, &session.resume_url) {
            (Some(_), Some(resume)) => gateway_url(resume),
            _ => gateway_url(DEFAULT_GATEWAY),
        };
        debug!(url, "gateway connecting");

        link::tell(Pulse::Due(OPENING));
        let opening = tokio::select! {
            stream = kc_http::browser::websocket(&url) => stream.map_err(|error| error.to_string()),
            () = link.another_network() => Err("the network changed".to_owned()),
            () = tokio::time::sleep(OPENING) => Err("no answer".to_owned()),
        };
        let stream = match opening {
            Ok(connection) => connection,
            Err(error) => {
                warn!(error, "gateway connect failed");
                return Outcome::Reconnect { resumable: true };
            }
        };
        let (mut write, mut read) = stream.split();
        let mut inflate = ZlibStream::new();

        // The web client identifies (or resumes) the moment the socket opens,
        // without waiting for HELLO, which then arrives 0-58 ms later (all
        // seven Chrome connections, 2026-11-23).
        if let Some(_session_id) = &session.id {
            info!(seq = ?session.seq, "gateway resuming the session");
            let payload = json!({
                "op": 6,
                "d": {
                    "token": self.token.expose(),
                    "session_id": session.id,
                    "seq": session.seq,
                }
            });
            if let Err(error) = write.send(Message::Text(payload.to_string().into())).await {
                warn!(%error, "gateway resume send failed");
                return Outcome::Reconnect { resumable: true };
            }
        } else {
            info!("gateway identifying (new session)");
            // Built now, so it carries the current build number and focus.
            let payload = identify_payload(&self.token, &SuperProperties::new(), &self.activity, session);
            session.identifies += 1;
            if let Err(error) = write.send(Message::Text(payload.into())).await {
                warn!(%error, "gateway identify send failed");
                return Outcome::Reconnect { resumable: true };
            }
        }
        // Discord's send limit, per connection: the identify/resume counts.
        let mut budget = SendBudget::default();
        budget.record(Instant::now());

        // HELLO says how often to beat.
        let silence = tokio::time::sleep(OPENING);
        tokio::pin!(silence);
        let hello = loop {
            let message = tokio::select! {
                message = read.next() => message,
                () = link.another_network() => return Outcome::Reconnect { resumable: true },
                () = &mut silence => {
                    warn!("gateway said no HELLO");
                    return Outcome::Reconnect { resumable: true };
                }
            };
            match message {
                Some(Ok(Message::Binary(bytes))) => {
                    if let Ok(Some(text)) = inflate.feed(&bytes)
                        && let Ok(value) = serde_json::from_str::<Value>(&text)
                        && value["op"].as_i64() == Some(10)
                    {
                        break value["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250);
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&text)
                        && value["op"].as_i64() == Some(10)
                    {
                        break value["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250);
                    }
                }
                Some(Ok(Message::Close(frame))) => {
                    return closed(frame, events);
                }
                Some(Ok(_)) => continue,
                Some(Err(error)) => {
                    warn!(%error, "gateway read failed before HELLO");
                    return Outcome::Reconnect { resumable: true };
                }
                None => return Outcome::Reconnect { resumable: true },
            }
        };

        let _ = events.send(GatewayEvent::Hello {
            heartbeat_interval: hello,
        });

        // The web client's first beat comes a random part of the interval
        // after HELLO (34.2, 17.3, 3.28 and 2.46 s of 41.25 s in the Chrome
        // captures, 2026-11-23), then exactly every interval, whatever extra
        // beats go out in between.
        let interval = Duration::from_millis(hello);
        let first = interval.mul_f64(random_fraction());
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + first, interval);
        // The same beat on the clock that goes on while a phone sleeps.
        let mut next_beat = Moment::now() + first;
        link::tell(Pulse::Due(first));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Since when a heartbeat has gone unacknowledged. Extra beats (after
        // READY, on coming back) can be in flight when a tick is due, so only
        // one left unanswered for a whole interval means a dead connection.
        let mut unacked_since: Option<Moment> = None;
        // By when a beat sent because the network changed must be answered.
        let mut answer_by: Option<Moment> = None;
        // When to send the time-spent message and a heartbeat after READY.
        let mut after_ready: Option<tokio::time::Instant> = None;

        loop {
            // Send what the budget allows; a timer wakes for the rest.
            // Nothing goes before READY (or RESUMED): the web client sends
            // no command before then.
            while *established && !session.pending.is_empty() && budget.command_wait(Instant::now()).is_none() {
                let Some(payload) = session.pending.pop_front() else {
                    break;
                };
                budget.record(Instant::now());
                if payload["op"].as_i64() == Some(3) {
                    session.presence = Some(payload["d"].clone());
                }
                if let Err(error) = write.send(Message::Text(payload.to_string().into())).await {
                    warn!(%error, "gateway command send failed");
                    session.pending.push_front(payload);
                    return Outcome::Reconnect { resumable: true };
                }
            }
            let throttled = if session.pending.is_empty() {
                None
            } else {
                budget.command_wait(Instant::now())
            };
            if let Some(wait) = throttled {
                debug!(queued = session.pending.len(), ?wait, "gateway send budget spent; holding commands");
            }
            let mut beat = false;
            tokio::select! {
                command = commands.recv(), if !commands.is_closed() => {
                    let Some(payload) = command else {
                        continue;
                    };
                    // The user came back: tell Discord now, not at the next beat.
                    if payload["op"].as_i64() == Some(QOS_HEARTBEAT) {
                        if !*established {
                            continue;
                        }
                        let payload = heartbeat_payload(session.seq, &self.activity);
                        budget.record(Instant::now());
                        if write.send(Message::Text(payload.to_string().into())).await.is_err() {
                            return Outcome::Reconnect { resumable: true };
                        }
                        unacked_since.get_or_insert_with(Moment::now);
                        continue;
                    }
                    enqueue(&mut session.pending, payload);
                }
                _ = tokio::time::sleep(throttled.unwrap_or(Duration::ZERO)), if throttled.is_some() => {}
                _ = tokio::time::sleep_until(after_ready.unwrap_or_else(tokio::time::Instant::now)), if after_ready.is_some() => {
                    after_ready = None;
                    for payload in [time_spent_payload(), heartbeat_payload(session.seq, &self.activity)] {
                        budget.record(Instant::now());
                        if write.send(Message::Text(payload.to_string().into())).await.is_err() {
                            return Outcome::Reconnect { resumable: true };
                        }
                    }
                    unacked_since.get_or_insert_with(Moment::now);
                }
                _ = heartbeat.tick() => beat = true,
                () = tokio::time::sleep(answer_by.map_or(Duration::ZERO, Moment::until)), if answer_by.is_some() => {
                    warn!("gateway did not outlive the network it was on; reconnecting");
                    return Outcome::Reconnect { resumable: true };
                }
                news = link.news() => match news {
                    News::Back => {}
                    // Asleep, the timers above stood still.
                    News::Woken => {
                        if answer_by.is_some_and(|by| by.until().is_zero()) {
                            return Outcome::Reconnect { resumable: true };
                        }
                        if next_beat.until().is_zero() {
                            heartbeat.reset_after(interval);
                            beat = true;
                        } else {
                            link::tell(Pulse::Due(next_beat.until()));
                            link::tell(Pulse::Quiet);
                        }
                    }
                    News::Network if !*established => return Outcome::Reconnect { resumable: true },
                    News::Network => {
                        let payload = heartbeat_payload(session.seq, &self.activity);
                        budget.record(Instant::now());
                        if write.send(Message::Text(payload.to_string().into())).await.is_err() {
                            return Outcome::Reconnect { resumable: true };
                        }
                        unacked_since.get_or_insert_with(Moment::now);
                        answer_by = Some(Moment::now() + STILL_THERE);
                        link::tell(Pulse::Due(STILL_THERE));
                    }
                },
                message = read.next() => {
                    let Some(message) = message else {
                        warn!("gateway connection ended without a close");
                        return Outcome::Reconnect { resumable: true };
                    };
                    let message = match message {
                        Ok(message) => message,
                        Err(error) => {
                            warn!(%error, "gateway read failed");
                            return Outcome::Reconnect { resumable: true };
                        }
                    };
                    let message = match message {
                        Message::Binary(bytes) => match inflate.feed(&bytes) {
                            Ok(Some(text)) => Message::Text(text.into()),
                            Ok(None) => continue,
                            Err(error) => {
                                warn!(%error, "gateway sent a frame that does not inflate");
                                return Outcome::Reconnect { resumable: false };
                            }
                        },
                        other => other,
                    };
                    match message {
                        Message::Text(text) => {
                            let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
                                debug!("gateway sent non-JSON text frame");
                                continue;
                            };
                            let op = value["op"].as_i64().unwrap_or(-1);
                            match op {
                                0 => {
                                    if let Some(seq) = value["s"].as_u64() {
                                        session.seq = Some(seq);
                                    }
                                    let name = value["t"].as_str().unwrap_or("UNKNOWN").to_owned();
                                    // Moved, not copied: READY is megabytes.
                                    let data = value["d"].take();
                                    if name == "READY" {
                                        session.id = data["session_id"].as_str().map(str::to_owned);
                                        session.resume_url = data["resume_gateway_url"]
                                            .as_str()
                                            .map(str::to_owned);
                                        session.qos_token = data["qos_token"].as_str().map(str::to_owned);
                                        after_ready = Some(tokio::time::Instant::now() + AFTER_READY);
                                        *established = true;
                                        link::tell(Pulse::Up);
                                        info!(
                                            user = data.pointer("/user/username").and_then(|value| value.as_str()).unwrap_or("?"),
                                            "gateway ready"
                                        );
                                    }
                                    if name == "RESUMED" {
                                        *established = true;
                                        link::tell(Pulse::Up);
                                        link::tell(Pulse::Quiet);
                                        info!(seq = ?session.seq, "gateway resumed");
                                        let _ = events.send(GatewayEvent::Resumed);
                                    }
                                    dump_dispatch(&name, &data);
                                    let _ = events.send(GatewayEvent::Dispatch {
                                        name,
                                        data,
                                    });
                                }
                                1 => {
                                    let payload = heartbeat_payload(session.seq, &self.activity);
                                    budget.record(Instant::now());
                                    if write.send(Message::Text(payload.to_string().into())).await.is_err() {
                                        return Outcome::Reconnect { resumable: true };
                                    }
                                    unacked_since.get_or_insert_with(Moment::now);
                                }
                                7 => {
                                    info!("gateway asked us to reconnect");
                                    let _ = events.send(GatewayEvent::Reconnect);
                                    return Outcome::Reconnect { resumable: true };
                                }
                                9 => {
                                    let resumable = value["d"].as_bool().unwrap_or(false);
                                    warn!(resumable, "gateway invalidated the session");
                                    let _ = events.send(GatewayEvent::InvalidSession { resumable });
                                    return invalid_session(resumable, resuming, *established);
                                }
                                10 => {}
                                11 => {
                                    unacked_since = None;
                                    if answer_by.take().is_some() {
                                        link::tell(Pulse::Due(next_beat.until()));
                                    }
                                    link::tell(Pulse::Quiet);
                                }
                                _ => {}
                            }
                        }
                        Message::Binary(_) => {}
                        Message::Close(frame) => {
                            return closed(frame, events);
                        }
                        Message::Ping(payload) => {
                            let _ = write.send(Message::Pong(payload)).await;
                        }
                        Message::Pong(_) => {}
                    }
                }
            }
            if beat {
                if unacked_since.is_some_and(|since| since.elapsed() >= interval) {
                    warn!("gateway heartbeat not acknowledged; reconnecting");
                    return Outcome::Reconnect { resumable: true };
                }
                let payload = heartbeat_payload(session.seq, &self.activity);
                budget.record(Instant::now());
                if let Err(error) = write.send(Message::Text(payload.to_string().into())).await {
                    warn!(%error, "gateway heartbeat send failed");
                    return Outcome::Reconnect { resumable: true };
                }
                unacked_since.get_or_insert_with(Moment::now);
                next_beat = Moment::now() + interval;
                link::tell(Pulse::Due(interval));
            }
        }
    }
}

/// Development aid: with `KUBECORD_DUMP_DISPATCH=<dir>` every dispatch is
/// written to `<dir>/<EVENT>.json` (the latest payload per event name), so
/// reducers can be written against real payload shapes. The files contain
/// account data; the directory is the caller's responsibility.
fn dump_dispatch(name: &str, data: &Value) {
    let Some(directory) = std::env::var_os("KUBECORD_DUMP_DISPATCH") else {
        return;
    };
    let path = std::path::Path::new(&directory).join(format!("{name}.json"));
    if let Ok(bytes) = serde_json::to_vec_pretty(data) {
        let _ = std::fs::write(path, bytes);
    }
}

/// The gateway URL, with the query the web client sends: JSON over one
/// zlib stream.
fn gateway_url(base: &str) -> String {
    format!(
        "{}/?encoding=json&v={GATEWAY_VERSION}&compress=zlib-stream",
        base.trim_end_matches('/')
    )
}

/// The time-spent message (op 41): this launch's start, its analytics
/// session and its launch id.
fn time_spent_payload() -> Value {
    use kc_core::super_properties as identity;
    json!({
        "op": UPDATE_TIME_SPENT_SESSION_ID,
        "d": {
            "initialization_timestamp": identity::launched_ms(),
            "session_id": identity::heartbeat_session_id(),
            "client_launch_id": identity::launch_id(),
        }
    })
}

/// A heartbeat as the web client sends it: op 40, with whether the user is
/// at the app.
fn heartbeat_payload(seq: Option<u64>, activity: &Activity) -> Value {
    let qos = activity.qos();
    activity
        .reported_active
        .store(qos["active"] == true, Ordering::Relaxed);
    json!({"op": QOS_HEARTBEAT, "d": {"seq": seq, "qos": qos}})
}

/// The identify. The first of a launch is the web client's "fast connect"
/// identify, which every page load sends (all seven Chrome identifies,
/// 2026-11-23, page reloads included); a new session later in the same
/// launch sends the app's full identify.
fn identify_payload(
    token: &Token,
    properties: &SuperProperties,
    activity: &Activity,
    session: &Session,
) -> String {
    if session.identifies == 0 {
        fast_connect_identify(token, properties)
    } else {
        app_identify(token, properties, activity, session)
    }
}

/// The fast-connect identify, field for field and in its order: only the
/// token, capabilities, properties and an empty client state. No presence
/// (the status follows READY in an op 3), no `compress` and no `qos_token`.
/// Its properties are the browser's identity without the session fields
/// (`launch_signature`, `client_heartbeat_session_id`, `client_app_state`,
/// `gateway_connect_reasons`), with a `client_launch_id` of the socket's own
/// and `is_fast_connect: true`.
fn fast_connect_identify(token: &Token, properties: &SuperProperties) -> String {
    #[derive(serde::Serialize)]
    struct Properties<'a> {
        os: &'a str,
        browser: &'a str,
        device: &'a str,
        device_model_name: &'a str,
        system_locale: &'a str,
        has_client_mods: bool,
        browser_user_agent: &'a str,
        browser_version: &'a str,
        os_version: &'a str,
        referrer: &'a str,
        referring_domain: &'a str,
        referrer_current: &'a str,
        referring_domain_current: &'a str,
        release_channel: &'a str,
        client_build_number: u64,
        client_event_source: Option<()>,
        client_launch_id: &'a str,
        is_fast_connect: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        installation_id: Option<String>,
    }
    let properties = Properties {
        os: properties.os,
        browser: properties.browser,
        device: properties.device,
        device_model_name: properties.device_model_name,
        system_locale: properties.system_locale,
        has_client_mods: properties.has_client_mods,
        browser_user_agent: properties.browser_user_agent,
        browser_version: properties.browser_version,
        os_version: properties.os_version,
        referrer: properties.referrer,
        referring_domain: properties.referring_domain,
        referrer_current: properties.referrer_current,
        referring_domain_current: properties.referring_domain_current,
        release_channel: properties.release_channel,
        client_build_number: properties.client_build_number,
        client_event_source: properties.client_event_source,
        client_launch_id: &IDENTIFY_LAUNCH_ID,
        is_fast_connect: true,
        installation_id: kc_core::super_properties::installation_id(),
    };
    json!({
        "op": 2,
        "d": {
            "token": token.expose(),
            "capabilities": kc_core::super_properties::CAPABILITIES,
            "properties": properties,
            "client_state": { "guild_versions": {} },
        }
    })
    .to_string()
}

/// The app's full identify, as the web client sends it for a new session
/// within a page load: its capabilities (which shape READY and some
/// events), its properties plus the connection's, its presence and no
/// cached client state.
fn app_identify(
    token: &Token,
    properties: &SuperProperties,
    activity: &Activity,
    session: &Session,
) -> String {
    #[derive(serde::Serialize)]
    struct Properties<'a> {
        #[serde(flatten)]
        base: &'a SuperProperties,
        is_fast_connect: bool,
        gateway_connect_reasons: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        installation_id: Option<String>,
    }
    let properties = Properties {
        base: properties,
        is_fast_connect: false,
        // Never the launch's first identify (that one is fast connect).
        gateway_connect_reasons: "NO_REASONS",
        installation_id: kc_core::super_properties::installation_id(),
    };
    let payload = json!({
        "op": 2,
        "d": {
            "token": token.expose(),
            "capabilities": kc_core::super_properties::CAPABILITIES,
            "properties": properties,
            // Until the account's status is known the web client says
            // "unknown"; after that, what it last set.
            "presence": session.presence.clone().unwrap_or_else(|| json!({
                "status": "unknown",
                "since": 0,
                "activities": [],
                "afk": false
            })),
            "compress": false,
            "client_state": { "guild_versions": {} },
            "qos_token": qos_token(activity.active(), session.qos_token.as_deref()),
        }
    });
    payload.to_string()
}

/// The identify's `qos_token`: base64 of a `QosToken` protobuf holding
/// whether the user is active (field 1) and the token READY last gave
/// (field 2, its bytes as sent).
fn qos_token(active: bool, derived: Option<&str>) -> String {
    use base64::Engine;
    let engine = &base64::engine::general_purpose::STANDARD;
    let mut bytes = vec![0x0a];
    if active {
        bytes.extend([0x02, 0x08, 0x01]);
    } else {
        bytes.push(0x00);
    }
    if let Some(derived) = derived.and_then(|token| engine.decode(token).ok())
        && !derived.is_empty()
    {
        bytes.push(0x12);
        let mut length = derived.len();
        loop {
            let byte = (length & 0x7f) as u8;
            length >>= 7;
            if length == 0 {
                bytes.push(byte);
                break;
            }
            bytes.push(byte | 0x80);
        }
        bytes.extend(derived);
    }
    engine.encode(bytes)
}

fn close_parts(frame: Option<CloseFrame>) -> (Option<u16>, String) {
    match frame {
        Some(frame) => (Some(frame.code.into()), frame.reason.to_string()),
        None => (None, String::new()),
    }
}

/// Discord closed the socket: says so, and what follows.
fn closed(frame: Option<CloseFrame>, events: &mpsc::UnboundedSender<GatewayEvent>) -> Outcome {
    let (code, reason) = close_parts(frame);
    error!(?code, reason, "gateway closed");
    let outcome = fatal_or_reconnect(code, reason.clone());
    let _ = events.send(GatewayEvent::Closed {
        code,
        reason,
        fatal: matches!(outcome, Outcome::Fatal),
    });
    outcome
}

fn fatal_or_reconnect(code: Option<u16>, reason: String) -> Outcome {
    match code {
        // Authentication failed, invalid shard, sharding required, invalid
        // API version, invalid intents, disallowed intents.
        Some(4004 | 4010 | 4011 | 4012 | 4013 | 4014) => Outcome::Fatal,
        // The resume named a sequence number Discord never sent: the same
        // resume would be refused for ever.
        Some(4007) => Outcome::Reconnect { resumable: false },
        _ => {
            warn!(?code, reason, "gateway connection closed; reconnecting");
            Outcome::Reconnect { resumable: true }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_stop_short_of_the_limit_leaving_room_for_heartbeats() {
        let mut budget = SendBudget::default();
        let start = Instant::now();
        for _ in 0..SEND_LIMIT - HEARTBEAT_RESERVE - 1 {
            budget.record(start);
        }
        assert_eq!(budget.command_wait(start), None, "one command slot left");
        budget.record(start);
        let wait = budget.command_wait(start).expect("commands must wait now");
        assert!(wait <= SEND_WINDOW && wait > SEND_WINDOW - Duration::from_secs(1));
        // Once the window has passed, the old sends age out.
        assert_eq!(budget.command_wait(start + SEND_WINDOW), None);
    }

    #[test]
    fn queued_commands_fold_where_only_the_newest_matters() {
        let mut pending = VecDeque::new();
        let subscribe = |guild: &str, channel: &str| {
            json!({"op": 37, "d": {"subscriptions": {guild: {"typing": true, "channels": {channel: [[0, 99]]}}}}})
        };
        enqueue(&mut pending, subscribe("1", "10"));
        enqueue(&mut pending, subscribe("1", "11"));
        enqueue(&mut pending, subscribe("2", "20"));
        enqueue(&mut pending, json!({"op": 37, "d": {"subscriptions": {"1": {"typing": false, "channels": {}}}}}));
        enqueue(&mut pending, json!({"op": 3, "d": {"status": "idle"}}));
        enqueue(&mut pending, json!({"op": 3, "d": {"status": "online"}}));
        enqueue(&mut pending, json!({"op": 4, "d": {"guild_id": "1", "channel_id": "5"}}));
        enqueue(&mut pending, json!({"op": 4, "d": {"guild_id": "1", "channel_id": null}}));
        // One bulk subscription, channels merged per server; the newest
        // presence and voice state only.
        assert_eq!(pending.len(), 3, "{pending:?}");
        let subscriptions = &pending.iter().find(|p| p["op"] == 37).unwrap()["d"]["subscriptions"];
        assert!(subscriptions["1"]["channels"]["10"].is_array() && subscriptions["1"]["channels"]["11"].is_array());
        assert_eq!(subscriptions["1"]["typing"], false);
        assert!(subscriptions["2"]["channels"]["20"].is_array());
        assert_eq!(pending.iter().find(|p| p["op"] == 3).unwrap()["d"]["status"], "online");
        assert!(pending.iter().find(|p| p["op"] == 4).unwrap()["d"]["channel_id"].is_null());
    }

    #[test]
    fn server_and_member_list_subscriptions_stay_apart_as_the_web_client_sends_them() {
        let (handle, mut sent) = GatewayHandle::detached();
        handle.subscribe_channel(Snowflake::new(1), Snowflake::new(10));
        let guild = sent.try_recv().unwrap();
        let members = sent.try_recv().unwrap();
        assert_eq!(
            guild.to_string(),
            r#"{"op":37,"d":{"subscriptions":{"1":{"typing":true,"activities":true,"threads":true}}}}"#
        );
        assert_eq!(
            members.to_string(),
            r#"{"op":37,"d":{"subscriptions":{"1":{"channels":{"10":[[0,99]]}}}}}"#
        );
        // Held back together, they still go as two messages; another
        // server's subscription folds into the first.
        let mut pending = VecDeque::new();
        enqueue(&mut pending, guild);
        enqueue(&mut pending, members);
        handle.subscribe_guild(Snowflake::new(2));
        enqueue(&mut pending, sent.try_recv().unwrap());
        assert_eq!(pending.len(), 2, "{pending:?}");
        let keys: Vec<_> = pending[0]["d"]["subscriptions"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["1", "2"]);
    }

    #[test]
    fn a_refused_resume_starts_the_backoff_over() {
        // Grown over drops before it.
        let mut backoff = LAST_WAIT;
        let outcome = invalid_session(false, true, false);
        assert!(matches!(outcome, Outcome::ResumeRefused));
        for _ in 0..50 {
            let wait = wait_after(outcome, false, &mut backoff);
            assert!((1.0..=5.0).contains(&wait.as_secs_f64()), "{wait:?}");
        }
        assert_eq!(backoff, FIRST_WAIT * 2);
    }

    #[test]
    fn a_refused_identify_keeps_backing_off() {
        let mut backoff = FIRST_WAIT * 2;
        let waits: Vec<u64> = (0..6)
            .map(|_| wait_after(invalid_session(false, false, false), false, &mut backoff).as_secs())
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30]);
        // "Try the resume again" does not start it over either.
        assert_eq!(wait_after(invalid_session(true, true, false), false, &mut backoff), LAST_WAIT);
        // Once a connection was healthy, it does.
        assert_eq!(wait_after(Outcome::Reconnect { resumable: true }, true, &mut backoff), FIRST_WAIT);
    }

    #[test]
    fn heartbeat_jitter_spans_the_interval() {
        let draws: Vec<f64> = (0..200).map(|_| random_fraction()).collect();
        assert!(draws.iter().all(|draw| (0.0..1.0).contains(draw)));
        assert!(draws.iter().any(|draw| *draw < 0.25) && draws.iter().any(|draw| *draw > 0.75));
    }

    fn session() -> Session {
        Session::default()
    }

    #[test]
    fn the_first_identify_is_the_web_clients_fast_connect() {
        let token = Token::new("abc");
        let activity = Activity::default();
        activity.focused.store(true, Ordering::Relaxed);
        let text = identify_payload(&token, &SuperProperties::new(), &activity, &session());
        assert!(text.starts_with(r#"{"op":2,"d":{"token":"abc""#), "{text}");
        let payload: Value = serde_json::from_str(&text).unwrap();
        let d = &payload["d"];
        // Exactly these fields, in this order (Chrome captures, 2026-11-23).
        let keys: Vec<_> = d.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["token", "capabilities", "properties", "client_state"]);
        assert_eq!(d["capabilities"], 1_767_421);
        assert_eq!(d["client_state"], json!({"guild_versions": {}}));
        let properties = d["properties"].as_object().unwrap();
        let mut keys: Vec<_> = properties.keys().cloned().collect();
        if kc_core::super_properties::installation_id().is_some() {
            assert_eq!(keys.pop().as_deref(), Some("installation_id"));
        }
        assert_eq!(
            keys,
            [
                "os", "browser", "device", "device_model_name", "system_locale", "has_client_mods",
                "browser_user_agent", "browser_version", "os_version", "referrer", "referring_domain",
                "referrer_current", "referring_domain_current", "release_channel", "client_build_number",
                "client_event_source", "client_launch_id", "is_fast_connect",
            ]
        );
        assert_eq!(properties["browser"], "Chrome");
        assert_eq!(properties["is_fast_connect"], true);
        assert!(properties["client_event_source"].is_null());
        // The socket's own launch id: a UUID, fixed for the launch, and not
        // the one REST requests carry.
        let launch_id = properties["client_launch_id"].as_str().unwrap();
        assert_eq!(uuid::Uuid::parse_str(launch_id).unwrap().get_version_num(), 4);
        assert_ne!(launch_id, kc_core::super_properties::launch_id());
        let again: Value =
            serde_json::from_str(&identify_payload(&token, &SuperProperties::new(), &activity, &session())).unwrap();
        assert_eq!(again["d"]["properties"]["client_launch_id"], launch_id);
    }

    #[test]
    fn a_new_session_later_in_the_launch_sends_the_app_identify() {
        let token = Token::new("abc");
        let activity = Activity::default();
        activity.focused.store(true, Ordering::Relaxed);
        let mut second = session();
        second.identifies = 1;
        let text = identify_payload(&token, &SuperProperties::new(), &activity, &second);
        // Field order follows the web client's.
        let order: Vec<_> = ["\"token\"", "\"capabilities\"", "\"properties\"", "\"presence\"", "\"compress\"", "\"client_state\"", "\"qos_token\""]
            .iter()
            .map(|key| text.find(key).unwrap())
            .collect();
        assert!(order.is_sorted(), "{text}");
        assert!(text.starts_with(r#"{"op":2,"d":{"token":"abc""#), "{text}");
        let payload: Value = serde_json::from_str(&text).unwrap();
        let d = &payload["d"];
        assert_eq!(d["capabilities"], 1_767_421);
        assert_eq!(d["compress"], false);
        assert!(d.get("intents").is_none());
        assert_eq!(d["properties"]["browser"], "Chrome");
        assert_eq!(d["properties"]["client_app_state"], "focused");
        assert_eq!(d["properties"]["client_launch_id"], kc_core::super_properties::launch_id());
        assert_eq!(d["properties"]["is_fast_connect"], false);
        assert_eq!(d["properties"]["gateway_connect_reasons"], "NO_REASONS");
        assert_eq!(d["client_state"], json!({"guild_versions": {}}));
        assert_eq!(d["qos_token"], "CgIIAQ==");
        assert_eq!(d["presence"]["status"], "unknown");

        let mut later = session();
        later.identifies = 1;
        later.qos_token = Some("AQID".into());
        later.presence = Some(json!({"status": "dnd", "since": 0, "activities": [], "afk": false}));
        let mut unfocused = SuperProperties::new();
        unfocused.client_app_state = "unfocused";
        let payload: Value =
            serde_json::from_str(&identify_payload(&token, &unfocused, &Activity::default(), &later)).unwrap();
        assert_eq!(payload["d"]["properties"]["client_app_state"], "unfocused");
        // Once only: the properties do not repeat a key.
        assert_eq!(
            identify_payload(&token, &unfocused, &Activity::default(), &later).matches("client_app_state").count(),
            1
        );
        assert_eq!(payload["d"]["properties"]["gateway_connect_reasons"], "NO_REASONS");
        assert_eq!(payload["d"]["presence"]["status"], "dnd");
        use base64::Engine;
        let token = base64::engine::general_purpose::STANDARD
            .decode(payload["d"]["qos_token"].as_str().unwrap())
            .unwrap();
        assert_eq!(token, [0x0a, 0x00, 0x12, 0x03, 1, 2, 3]);
    }

    #[test]
    fn heartbeats_carry_whether_the_user_is_there() {
        let activity = Activity::default();
        assert_eq!(
            heartbeat_payload(Some(7), &activity),
            json!({"op": 40, "d": {"seq": 7, "qos": {"active": false, "ver": 31, "reasons": []}}})
        );
        activity.focused.store(true, Ordering::Relaxed);
        activity.rtc_connected.store(true, Ordering::Relaxed);
        assert_eq!(
            heartbeat_payload(None, &activity)["d"]["qos"]["reasons"],
            json!(["foregrounded", "rtc_connected"])
        );
        assert_eq!(
            gateway_url("wss://gateway.discord.gg/"),
            "wss://gateway.discord.gg/?encoding=json&v=9&compress=zlib-stream"
        );
    }

    #[test]
    fn the_time_spent_message_names_this_launch() {
        let payload = time_spent_payload();
        assert_eq!(payload["op"], 41);
        let keys: Vec<_> = payload["d"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["initialization_timestamp", "session_id", "client_launch_id"]);
        assert_eq!(payload["d"]["client_launch_id"], kc_core::super_properties::launch_id());
    }

    #[test]
    fn coming_back_sends_a_heartbeat_at_once() {
        let (handle, mut sent) = GatewayHandle::detached();
        handle.set_focused(true);
        assert_eq!(sent.try_recv().unwrap()["op"], 40);
        handle.set_rtc_connected(true);
        handle.set_focused(false);
        assert!(sent.try_recv().is_err(), "still active: nothing to say");
        // Away and back before a heartbeat said so: Discord never heard the
        // user was gone, so nothing goes at once.
        handle.set_rtc_connected(false);
        handle.set_focused(true);
        assert!(sent.try_recv().is_err(), "the last heartbeat said active");
        // Once a heartbeat has said `active: false`, coming back sends one.
        handle.set_focused(false);
        assert_eq!(heartbeat_payload(Some(1), &handle.activity)["d"]["qos"]["active"], false);
        handle.set_focused(true);
        assert_eq!(sent.try_recv().unwrap()["op"], 40);
    }

    #[test]
    fn fatal_close_codes() {
        assert_eq!(
            fatal_or_reconnect(Some(4004), String::new()),
            Outcome::Fatal
        );
        assert!(matches!(
            fatal_or_reconnect(Some(1000), String::new()),
            Outcome::Reconnect { resumable: true }
        ));
        // An API version Discord no longer takes: no later try is accepted.
        assert_eq!(fatal_or_reconnect(Some(4012), String::new()), Outcome::Fatal);
        // A sequence number Discord does not know: only a new session helps.
        assert_eq!(
            fatal_or_reconnect(Some(4007), String::new()),
            Outcome::Reconnect { resumable: false }
        );
    }

    type Served = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

    /// A gateway on this machine, and a session that resumes at it.
    async fn local_gateway() -> (tokio::net::TcpListener, Session) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let session = Session {
            id: Some("old".to_owned()),
            resume_url: Some(format!("ws://{}", listener.local_addr().unwrap())),
            seq: Some(3),
            ..Session::default()
        };
        (listener, session)
    }

    async fn accept(listener: &tokio::net::TcpListener) -> Served {
        let (stream, _) = listener.accept().await.unwrap();
        tokio_tungstenite::accept_async(stream).await.unwrap()
    }

    async fn say(socket: &mut Served, value: Value) {
        socket
            .send(tokio_tungstenite::tungstenite::Message::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    /// The next thing the client sends.
    async fn hear(socket: &mut Served) -> Value {
        let message = tokio::time::timeout(Duration::from_secs(300), socket.next()).await;
        let message = message.expect("the client said nothing").unwrap().unwrap();
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    /// Hanging up while the connection was being made again: Discord must
    /// hear of it from whichever connection gets through.
    #[tokio::test]
    async fn a_command_outlives_the_connection_that_took_it() {
        let (listener, session) = local_gateway().await;
        let (events, _heard) = mpsc::unbounded_channel();
        let (commands, taken) = mpsc::unbounded_channel();
        let gateway = Gateway::new(Token::new("t"));
        let running = tokio::spawn(gateway.run_session(session, events, taken));

        let mut first = accept(&listener).await;
        assert_eq!(hear(&mut first).await["op"], 6);
        say(&mut first, json!({"op": 10, "d": {"heartbeat_interval": 41_250}})).await;
        commands.send(json!({"op": 4, "d": {"guild_id": null, "channel_id": null}})).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        say(&mut first, json!({"op": 7, "d": null})).await;

        let mut second = accept(&listener).await;
        assert_eq!(hear(&mut second).await["op"], 6);
        say(&mut second, json!({"op": 10, "d": {"heartbeat_interval": 41_250}})).await;
        say(&mut second, json!({"op": 0, "s": 4, "t": "RESUMED", "d": {}})).await;
        assert_eq!(hear(&mut second).await["op"], 4);
        running.abort();
    }

    #[tokio::test]
    async fn a_fatal_close_before_hello_is_told() {
        use tokio_tungstenite::tungstenite::protocol::CloseFrame;
        let (listener, session) = local_gateway().await;
        let (events, mut heard) = mpsc::unbounded_channel();
        let (_commands, taken) = mpsc::unbounded_channel();
        let gateway = Gateway::new(Token::new("t"));
        let running = tokio::spawn(gateway.run_session(session, events, taken));

        let mut socket = accept(&listener).await;
        assert_eq!(hear(&mut socket).await["op"], 6);
        let frame = CloseFrame { code: 4004.into(), reason: "Authentication failed.".into() };
        socket.close(Some(frame)).await.unwrap();
        tokio::time::timeout(Duration::from_secs(300), running).await.unwrap().unwrap();
        assert!(matches!(
            heard.recv().await,
            Some(GatewayEvent::Closed { code: Some(4004), fatal: true, .. })
        ));
    }
}
