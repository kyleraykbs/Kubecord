use std::collections::HashMap;

use kc_core::{Snowflake, Token};
use kc_state::{Channel, Guild, Message, User};
use wreq::header::HeaderMap;
use wreq::{Method, StatusCode};
use serde_json::{Value, json};
use tracing::debug;

use crate::API_BASE;
use crate::error::{ApiErrorBody, Error, Result};
use crate::rate_limit::{RateLimiter, normalise_route};

const MAX_ATTEMPTS: usize = 5;

/// Everything the composer can put in one message.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub content: String,
    pub reply_to: Option<Snowflake>,
    /// Whether a reply pings the author of the message replied to.
    pub mention_reply: bool,
    /// Attachment descriptors returned by [`HttpClient::upload_attachment`].
    pub attachments: Vec<Value>,
    pub sticker_ids: Vec<Snowflake>,
    /// Client-chosen id echoed back on the gateway, to match a pending row.
    pub nonce: Option<String>,
    /// `@silent`: deliver without a notification.
    pub silent: bool,
    /// A poll to send (see [`NewPoll::body`]).
    pub poll: Option<Value>,
    /// Forwards this message (its guild, channel and id); Discord wants no
    /// content with it, so a note goes in a message of its own.
    pub forward: Option<(Option<Snowflake>, Snowflake, Snowflake)>,
    /// A voice message: the one attachment is its recording.
    pub voice: bool,
    /// The server the message's channel is in (`None` in a DM): a reply's
    /// `message_reference` names it, as the web client's does.
    pub guild_id: Option<Snowflake>,
    /// Where the message was written, for `X-Context-Properties`: the
    /// message box is `chat_input`, the poll form `poll_creation` (captures
    /// of 2026-12-02).
    pub location: &'static str,
}

/// A poll to create: a question, two to ten answers, how long it runs and
/// whether several answers may be chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewPoll {
    pub question: String,
    /// Each answer's text and, optionally, a Unicode emoji.
    pub answers: Vec<(String, Option<String>)>,
    /// How long voting runs, in hours (Discord allows 1 to 768).
    pub hours: u32,
    pub allow_multiselect: bool,
}

impl NewPoll {
    /// The message's `poll` field, as the web client sends it.
    pub fn body(&self) -> Value {
        let answers: Vec<Value> = self
            .answers
            .iter()
            .filter(|(text, _)| !text.trim().is_empty())
            .map(|(text, emoji)| {
                let mut media = json!({ "text": text.trim() });
                if let Some(emoji) = emoji.as_deref().filter(|emoji| !emoji.is_empty()) {
                    media["emoji"] = json!({ "name": emoji });
                }
                json!({ "poll_media": media })
            })
            .collect();
        json!({
            "question": { "text": self.question.trim() },
            "answers": answers,
            "allow_multiselect": self.allow_multiselect,
            "duration": self.hours.clamp(1, 768),
            "layout_type": 1,
        })
    }
}

impl Default for Outgoing {
    fn default() -> Self {
        Self {
            content: String::new(),
            reply_to: None,
            mention_reply: true,
            attachments: Vec::new(),
            sticker_ids: Vec::new(),
            nonce: None,
            silent: false,
            poll: None,
            forward: None,
            voice: false,
            guild_id: None,
            location: "chat_input",
        }
    }
}

/// One page of message search results.
#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub total: u64,
    pub messages: Vec<Message>,
    /// Discord is still indexing this guild; retry shortly.
    pub indexing: bool,
}

/// Discord's `FavoriteGif.format` for a real `image/gif` (animated from its
/// own bytes).
pub const FAVORITE_GIF_FORMAT_IMAGE: u32 = 2;
/// Discord's `FavoriteGif.format` for a video (an MP4 `gifv`).
pub const FAVORITE_GIF_FORMAT_VIDEO: u32 = 3;

/// A GIF from Discord's picker endpoints.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Gif {
    #[serde(default)]
    pub id: String,
    /// The provider page URL; this is what gets sent as the message.
    #[serde(default)]
    pub url: String,
    /// Media URL in the requested format.
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub gif_src: String,
    /// Still preview image.
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// Set when `src` is a video rather than a GIF: a favourite saved as a
    /// video (an MP4 gifv), or a trending/search result (asked for as WebM,
    /// as the web client does), so the picker plays it like a `gifv` and a
    /// favourite of it is saved as a video.
    #[serde(default)]
    pub video: bool,
}

/// Trending or search results, each marked as video unless its media is a
/// `.gif`.
fn picker_gifs(value: Value) -> Vec<Gif> {
    let mut gifs: Vec<Gif> = serde_json::from_value(value).unwrap_or_default();
    for gif in &mut gifs {
        let path = gif.src.split(['?', '#']).next().unwrap_or_default();
        gif.video = !gif.src.is_empty() && !path.to_ascii_lowercase().ends_with(".gif");
    }
    gifs
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct GifCategory {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub src: String,
}

/// A REST client authenticated as one user account.
#[derive(Clone)]
pub struct HttpClient {
    http: wreq::Client,
    token: Token,
    base: String,
    locale: String,
    limiter: RateLimiter,
    profiles: ProfileCache,
    /// What people did lately, by user, with when it was fetched.
    outboxes: std::sync::Arc<std::sync::Mutex<HashMap<Snowflake, (std::time::Instant, Value)>>>,
    /// The token the last ack's answer carried; the next ack sends it back,
    /// as the web client does (`null` until there is one).
    ack_token: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The account's cookies, shared with its other clients and kept on
    /// disk (see [`crate::cookies`]).
    cookies: crate::cookies::CookieJar,
}

/// `path` with its snowflakes replaced by `{id}`, for logs.
fn redact_ids(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut digits = String::new();
    for ch in path.chars().chain(std::iter::once('/')) {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        if digits.len() >= 15 {
            out.push_str("{id}");
        } else {
            out.push_str(&digits);
        }
        digits.clear();
        out.push(ch);
    }
    out.pop();
    out
}

/// Days since Discord's epoch (2015-01-01), rounded up: the `last_viewed`
/// the web client sends with an ack.
fn days_since_discord_epoch(now_ms: u64) -> u64 {
    const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
    const DAY_MS: u64 = 86_400_000;
    now_ms.saturating_sub(DISCORD_EPOCH_MS).div_ceil(DAY_MS)
}

/// Profiles fetched lately, by user and server, with when they were
/// fetched. The web client keeps profiles for a while too: fetching the same
/// one again and again is what scrapers do.
type ProfileCache =
    std::sync::Arc<std::sync::Mutex<HashMap<(Snowflake, Option<Snowflake>), (std::time::Instant, Value)>>>;

/// How long a fetched profile is shown again without asking Discord.
pub const PROFILE_KEEP: std::time::Duration = std::time::Duration::from_secs(5 * 60);

impl HttpClient {
    /// A client for the account `token` belongs to, sending that account's
    /// cookies: every client made for it shares one jar, kept on disk, as
    /// a browser keeps discord.com's cookies (see [`crate::cookies`]).
    pub fn new(token: Token) -> Self {
        let cookies = crate::cookies::CookieJar::for_token(&token);
        Self::with_cookies(token, cookies)
    }

    /// A client for the account, with the account's cookie jar given
    /// explicitly ([`CookieJar::for_account`](crate::cookies::CookieJar::for_account)).
    pub fn with_cookies(token: Token, cookies: crate::cookies::CookieJar) -> Self {
        Self::with_base_and_cookies(token, API_BASE, cookies)
    }

    /// A client for another API base (tests, the demo), with a jar of its
    /// own that is never written to disk. Only a loopback address may be
    /// plain HTTP, as for [`AuthClient`](crate::auth::AuthClient).
    pub fn with_base(token: Token, base: impl Into<String>) -> Self {
        Self::with_base_and_cookies(token, base, crate::cookies::CookieJar::in_memory())
    }

    fn with_base_and_cookies(
        token: Token,
        base: impl Into<String>,
        cookies: crate::cookies::CookieJar,
    ) -> Self {
        let base = base.into().trim_end_matches('/').to_owned();
        let http = crate::browser::client_builder()
            .https_only(!base.starts_with("http://127.0.0.1:"))
            // A browser keeps the cookies discord.com sets (`__dcfduid`,
            // `__sdcfduid`, `_cfuvid`, `__Secure-recent_mfa`) and sends them
            // back on every API call.
            .cookie_provider(cookies.store())
            .build()
            .expect("wreq client");

        Self {
            http,
            token,
            base,
            locale: "en-US".to_owned(),
            limiter: RateLimiter::default(),
            profiles: ProfileCache::default(),
            outboxes: std::sync::Arc::default(),
            ack_token: Default::default(),
            cookies,
        }
    }

    /// The account's cookie jar.
    pub fn cookies(&self) -> &crate::cookies::CookieJar {
        &self.cookies
    }

    fn request(&self, method: Method, path: &str) -> wreq::RequestBuilder {
        tracing::debug!(target: "kc_http::requests", %method, path = %redact_ids(path), "request");
        // A change to the account's own profile (name, bio, avatar, a
        // server profile) makes the kept copy of it stale.
        if method != Method::GET
            && (path == "/users/@me"
                || path.starts_with("/users/@me/profile")
                || path.starts_with("/users/%40me/profile")
                || path.contains("/members/@me")
                || path.contains("/profile/@me"))
            && let Ok(mut cache) = self.profiles.lock()
        {
            cache.clear();
        }
        let referer = kc_core::page::referer();
        let mut request = self.http.request(method.clone(), format!("{}{}", self.base, path));
        // Chrome sends `content-length: 0` with a POST, PUT or PATCH that
        // has no body; a body set later replaces this empty one.
        if method == Method::POST || method == Method::PUT || method == Method::PATCH {
            request = request.body(Vec::<u8>::new());
        }
        browser_headers(request, &method, &referer, &self.locale)
            .header("authorization", self.token.expose())
    }

    pub(crate) async fn request_json(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        self.request_json_in(method, path, body, None).await
    }

    /// Like [`request_json`](Self::request_json), with the
    /// `X-Context-Properties` header the web client attaches to actions taken
    /// from a particular place in its interface (`{"location": "Friends"}`).
    async fn request_json_in(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        context: Option<&Value>,
    ) -> Result<Value> {
        self.request_json_full(method, path, body, context, None)
            .await
    }

    /// A moderation request: `reason` (if any) goes to the audit log
    /// through the `X-Audit-Log-Reason` header.
    async fn request_json_reason(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        reason: Option<&str>,
    ) -> Result<Value> {
        let reason = reason.and_then(audit_log_reason);
        self.send_with_retries(method, path, body, None, None, reason.as_deref())
            .await
    }

    /// A request that may carry a solved captcha, for retrying one that
    /// Discord answered with [`Error::Captcha`].
    async fn request_json_full(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        context: Option<&Value>,
        captcha: Option<&CaptchaAnswer>,
    ) -> Result<Value> {
        self.send_with_retries(method, path, body, context, captcha, None)
            .await
    }

    async fn send_with_retries(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        context: Option<&Value>,
        captcha: Option<&CaptchaAnswer>,
        // The `X-Audit-Log-Reason` value as sent (already encoded, see
        // [`audit_log_reason`]); `Some("")` sends the header empty.
        reason: Option<&str>,
    ) -> Result<Value> {
        let route = normalise_route(method.as_str(), path);

        for attempt in 0..MAX_ATTEMPTS {
            self.limiter.acquire(&route).await;

            let mut request = self.request(method.clone(), path);
            if let Some(body) = body {
                request = request.json(body);
            }
            if let Some(context) = context {
                request = request.header("x-context-properties", base64_json(context));
            }
            if let Some(reason) = reason {
                request = request.header("x-audit-log-reason", reason);
            }
            if let Some(captcha) = captcha {
                request = request.header("x-captcha-key", &captcha.key);
                if let Some(rqtoken) = &captcha.rqtoken {
                    request = request.header("x-captcha-rqtoken", rqtoken);
                }
            }

            let response = crate::browser::send(request).await?;
            let status = response.status();
            let headers = response.headers().clone();
            self.limiter.update(&route, &headers);

            if status == StatusCode::TOO_MANY_REQUESTS {
                let (retry_after, body) = parse_retry_after(&headers, response).await;
                // Slowmode (or a channel write limit) is not a pacing problem
                // to wait out and retry: the person has to wait. Hand it back
                // at once with its wait, rather than sending the message late.
                if let Some(body) = &body
                    && matches!(body.code, Some(20016 | 20028))
                {
                    debug!(route, retry_after, code = body.code, "slowmode");
                    return Err(Error::Api {
                        status,
                        code: body.code,
                        message: body.message.clone(),
                        retry_after: Some(retry_after),
                    });
                }
                let global_header = headers.get("x-ratelimit-global").is_some_and(|value| value == "true");
                if global_header || body.as_ref().is_some_and(|body| body.global == Some(true)) {
                    self.limiter.set_global(retry_after);
                }
                debug!(route, retry_after, attempt, "rate limited");
                if attempt + 1 == MAX_ATTEMPTS {
                    return Err(Error::Api {
                        status,
                        code: None,
                        message: "rate limited".to_owned(),
                        retry_after: Some(retry_after),
                    });
                }
                tokio::time::sleep(crate::rate_limit::wait_time((retry_after + 0.05).min(60.0))).await;
                continue;
            }

            if !status.is_success() {
                let bytes = response.bytes().await.unwrap_or_default();
                return Err(error_from_body(status, &bytes));
            }

            if status == StatusCode::NO_CONTENT {
                return Ok(Value::Null);
            }

            let bytes = response.bytes().await?;
            if bytes.is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_slice(&bytes)
                .map_err(|source| Error::Decode { status, source });
        }

        unreachable!("rate-limit loop returns")
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.request_json(Method::GET, path, None).await
    }

    /// A GET of an API path (`/channels/1/messages?limit=5`) returning the
    /// raw JSON, for diagnostics.
    pub async fn get_raw(&self, path: &str) -> Result<Value> {
        self.get(path).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request_json(Method::POST, path, Some(&body)).await
    }

    async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.request_json(Method::PATCH, path, Some(&body)).await
    }

    async fn delete(&self, path: &str) -> Result<Value> {
        self.request_json(Method::DELETE, path, None).await
    }

    pub(crate) fn parse<T: serde::de::DeserializeOwned>(value: Value, status: StatusCode) -> Result<T> {
        serde_json::from_value(value).map_err(|source| Error::Decode { status, source })
    }

    // -- identity --------------------------------------------------------

    pub async fn current_user(&self) -> Result<User> {
        let value = self.get("/users/@me").await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Partial guilds (id, name, icon, owner, permissions) in sidebar order.
    pub async fn current_user_guilds(&self) -> Result<Vec<Guild>> {
        let value = self.get("/users/@me/guilds").await?;
        Self::parse(value, StatusCode::OK)
    }

    pub async fn gateway_url(&self) -> Result<String> {
        let value = self.get("/gateway").await?;
        value["url"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::Api {
                status: StatusCode::OK,
                code: None,
                message: "gateway response has no url".to_owned(),
                retry_after: None,
            })
    }

    // -- guilds and channels --------------------------------------------

    /// Creates a new guild owned by the account, from Discord's default
    /// "Create My Own" template (a general text and voice channel). Returns the
    /// new guild's id. `icon` is an optional base64 data URI.
    pub async fn create_guild(&self, name: &str, icon: Option<&str>) -> Result<Snowflake> {
        let value = self
            .post(
                "/guilds",
                json!({
                    "name": name,
                    "icon": icon,
                    "channels": [],
                    "system_channel_id": null,
                    // The stable code for the official "Create My Own" template.
                    "guild_template_code": "2TffvPucqHkN",
                }),
            )
            .await?;
        value["id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| Error::Other("Discord did not return the new server".to_owned()))
    }

    /// Looks up an invite without accepting it, with member/online counts, so
    /// the client can render an invite card; the query is the web client's
    /// (captures of 2026-12-02).
    pub async fn resolve_invite(&self, code: &str) -> Result<Invite> {
        let value = self
            .get(&format!(
                "/invites/{}?with_counts=true&with_expiration=true&with_permissions=true",
                percent_encode(code)
            ))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Joins the guild an invite points to by accepting it, as the website
    /// does: with the gateway session's ID, and where it was accepted from
    /// (see [`InviteFrom`]). Returns the guild's id when the response
    /// carries one (so the client can navigate to it).
    pub async fn accept_invite(
        &self,
        code: &str,
        session_id: Option<&str>,
        from: InviteFrom<'_>,
        captcha: Option<&CaptchaAnswer>,
    ) -> Result<Option<Snowflake>> {
        let (body, context) = accept_invite_body(code, session_id, from);
        let value = self
            .request_json_full(
                Method::POST,
                &format!("/invites/{}", percent_encode(code)),
                Some(&body),
                Some(&context),
                captcha,
            )
            .await?;
        Ok(value["guild"]["id"].as_str().and_then(|id| id.parse().ok()))
    }

    pub async fn guild(&self, guild_id: Snowflake) -> Result<Guild> {
        let value = self
            .get(&format!("/guilds/{guild_id}?with_counts=true"))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    pub async fn guild_channels(&self, guild_id: Snowflake) -> Result<Vec<Channel>> {
        let value = self.get(&format!("/guilds/{guild_id}/channels")).await?;
        Self::parse(value, StatusCode::OK)
    }

    pub async fn channel(&self, channel_id: Snowflake) -> Result<Channel> {
        let value = self.get(&format!("/channels/{channel_id}")).await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Opens (or reopens) the DM with a user. Discord limits how many new
    /// DMs an account may start, so callers should prefer an existing channel.
    /// The web client sends no `x-context-properties` with it (capture
    /// `10-guild-membership-part1`).
    pub async fn create_dm(&self, recipient: Snowflake) -> Result<Channel> {
        let value = self
            .post("/users/@me/channels", recipients_body(&[recipient]))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Starts a group DM with `recipients` (the account is added itself).
    /// Discord allows ten people in a group, the account included.
    pub async fn create_group_dm(&self, recipients: &[Snowflake]) -> Result<Channel> {
        let value = self
            .post("/users/@me/channels", recipients_body(recipients))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Adds a friend to a group DM. See [`Self::add_group_recipient_to`],
    /// which also gives the new group when the channel was a 1:1 DM.
    pub async fn add_group_recipient(
        &self,
        channel_id: Snowflake,
        user_id: Snowflake,
    ) -> Result<()> {
        self.add_group_recipient_to(channel_id, user_id).await?;
        Ok(())
    }

    /// Adds a friend to a group DM, or to a 1:1 DM, which makes a new group
    /// of the three. As the web client's "Add Friends to DM" does it: a PUT
    /// with no body (`content-length: 0`, no `content-type`) and
    /// `{"location":"Add Friends to DM"}` (capture `12-group-dm`). Discord
    /// answers 204 for a group, and 201 with the new group channel for a
    /// 1:1 DM (`Some`).
    pub async fn add_group_recipient_to(
        &self,
        channel_id: Snowflake,
        user_id: Snowflake,
    ) -> Result<Option<Channel>> {
        let value = self
            .request_json_in(
                Method::PUT,
                &format!("/channels/{channel_id}/recipients/{user_id}"),
                None,
                Some(&json!({ "location": "Add Friends to DM" })),
            )
            .await?;
        if value.is_null() {
            return Ok(None);
        }
        Self::parse(value, StatusCode::CREATED).map(Some)
    }

    /// Removes someone from a group DM; only its owner may.
    pub async fn remove_group_recipient(
        &self,
        channel_id: Snowflake,
        user_id: Snowflake,
    ) -> Result<()> {
        self.delete(&format!("/channels/{channel_id}/recipients/{user_id}"))
            .await?;
        Ok(())
    }

    /// Renames a group DM; an empty name goes back to the members' names.
    pub async fn rename_group_dm(&self, channel_id: Snowflake, name: &str) -> Result<Channel> {
        let value = self
            .patch(&format!("/channels/{channel_id}"), group_name_body(name))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Closes a DM (it can be reopened) or leaves a group DM.
    pub async fn close_dm(&self, channel_id: Snowflake) -> Result<()> {
        self.delete(&format!("/channels/{channel_id}?silent=false"))
            .await?;
        Ok(())
    }

    // -- calls -----------------------------------------------------------

    /// Rings a DM or group DM so its other members get an incoming call.
    /// `recipients: null` rings everyone, as the web client sends it
    /// (captures of 2026-12-02).
    pub async fn ring_call(&self, channel_id: Snowflake) -> Result<()> {
        self.post(&format!("/channels/{channel_id}/call/ring"), json!({ "recipients": null }))
            .await?;
        Ok(())
    }

    /// Rings one person in a call already going on, as the web client's user
    /// menu does.
    pub async fn ring_person(&self, channel_id: Snowflake, user_id: Snowflake) -> Result<()> {
        self.post(&format!("/channels/{channel_id}/call/ring"), ring_person_body(user_id))
            .await?;
        Ok(())
    }

    /// Stops a DM call ringing: for `recipients` (declining is stopping it
    /// for yourself), or for everyone when `None`.
    pub async fn stop_ringing(
        &self,
        channel_id: Snowflake,
        recipients: Option<&[Snowflake]>,
    ) -> Result<()> {
        let recipients = recipients.map(|recipients| {
            recipients
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        });
        self.post(
            &format!("/channels/{channel_id}/call/stop-ringing"),
            json!({ "recipients": recipients }),
        )
        .await?;
        Ok(())
    }

    // -- members ---------------------------------------------------------

    /// Sets a guild nickname. `me` picks the `@me` route (always allowed);
    /// otherwise the member route, which needs Manage Nicknames.
    pub async fn set_nickname(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        me: bool,
        nick: &str,
    ) -> Result<()> {
        let path = if me {
            format!("/guilds/{guild_id}/members/@me")
        } else {
            format!("/guilds/{guild_id}/members/{user_id}")
        };
        self.patch(&path, json!({ "nick": nick })).await?;
        Ok(())
    }

    // -- guild management ------------------------------------------------

    /// Creates a channel, or a category when `kind` is `GuildCategory` (4).
    /// The body is the web client's, in its order, with no context header
    /// (captures of 2026-12-02).
    pub async fn create_channel(
        &self,
        guild_id: Snowflake,
        name: &str,
        kind: u8,
        parent_id: Option<Snowflake>,
    ) -> Result<Channel> {
        let value = self
            .post(
                &format!("/guilds/{guild_id}/channels"),
                create_channel_body(name, kind, parent_id),
            )
            .await?;
        Self::parse(value, StatusCode::CREATED)
    }

    /// Creates a one-day invite to a group DM and returns its code, as the
    /// web client's group DM invite dialog does (captures of 2026-12-02).
    pub async fn create_invite(&self, channel_id: Snowflake) -> Result<String> {
        let value = self
            .request_json_in(
                Method::POST,
                &format!("/channels/{channel_id}/invites"),
                Some(&json!({ "max_age": 86_400 })),
                Some(&json!({ "location": "Group DM Invite Create" })),
            )
            .await?;
        Ok(value["code"].as_str().unwrap_or_default().to_owned())
    }

    /// Creates a server invite with a chosen lifetime (seconds, 0 = never)
    /// and use limit (0 = unlimited) and returns its code. `validate` is the
    /// code made last time for this channel, which Discord hands back while
    /// it is still good, as from the web client's invite dialog.
    pub async fn create_invite_with(
        &self,
        channel_id: Snowflake,
        validate: Option<&str>,
        max_age: u32,
        max_uses: u32,
    ) -> Result<String> {
        let value = self
            .request_json_in(
                Method::POST,
                &format!("/channels/{channel_id}/invites"),
                Some(&invite_body(validate, max_age, max_uses)),
                Some(&json!({ "location": "Guild Header" })),
            )
            .await?;
        Ok(value["code"].as_str().unwrap_or_default().to_owned())
    }

    /// Every invite of a guild (needs Manage Server).
    pub async fn guild_invites(&self, guild_id: Snowflake) -> Result<Vec<Invite>> {
        let value = self.get(&format!("/guilds/{guild_id}/invites")).await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Revokes an invite.
    pub async fn delete_invite(&self, code: &str, reason: Option<&str>) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/invites/{}", percent_encode(code)),
            None,
            reason,
        )
        .await?;
        Ok(())
    }

    // -- moderation ------------------------------------------------------

    /// Removes a member from a guild (they may join again). The web client
    /// puts the reason in the query, empty when none is given, and sends no
    /// audit-log header (captures of 2026-12-02).
    pub async fn kick_member(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_json(
            Method::DELETE,
            &kick_path(guild_id, user_id, reason),
            None,
        )
        .await?;
        Ok(())
    }

    /// Bans a user, deleting their messages of the last
    /// `delete_message_seconds` (0 to 604800).
    pub async fn ban_member(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        delete_message_seconds: u32,
        reason: Option<&str>,
    ) -> Result<()> {
        // The web client always sends the audit-log header with a ban, empty
        // when no reason is given (captures of 2026-12-02).
        let reason = reason.and_then(audit_log_reason).unwrap_or_default();
        self.send_with_retries(
            Method::PUT,
            &format!("/guilds/{guild_id}/bans/{user_id}"),
            Some(&ban_body(delete_message_seconds)),
            None,
            None,
            Some(&reason),
        )
        .await?;
        Ok(())
    }

    pub async fn unban_member(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/guilds/{guild_id}/bans/{user_id}"),
            None,
            reason,
        )
        .await?;
        Ok(())
    }

    /// A guild's bans (needs Ban Members), up to 1000.
    pub async fn bans(&self, guild_id: Snowflake) -> Result<Vec<Ban>> {
        let value = self
            .get(&format!("/guilds/{guild_id}/bans?limit=1000"))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Changes one thing about a member: timeout, voice channel, server
    /// mute or deafen, nickname, or their whole role list.
    pub async fn edit_member(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        edit: &MemberEdit,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_json_reason(
            Method::PATCH,
            &format!("/guilds/{guild_id}/members/{user_id}"),
            Some(&edit.body()),
            reason,
        )
        .await?;
        Ok(())
    }

    /// Gives a member one role.
    pub async fn add_member_role(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_json_reason(
            Method::PUT,
            &format!("/guilds/{guild_id}/members/{user_id}/roles/{role_id}"),
            None,
            reason,
        )
        .await?;
        Ok(())
    }

    /// Takes one role off a member.
    pub async fn remove_member_role(
        &self,
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/guilds/{guild_id}/members/{user_id}/roles/{role_id}"),
            None,
            reason,
        )
        .await?;
        Ok(())
    }

    /// The most recent audit log entries (needs View Audit Log), with the
    /// users they refer to.
    pub async fn audit_log(&self, guild_id: Snowflake, limit: u8) -> Result<Value> {
        let limit = limit.clamp(1, 100);
        self.get(&format!("/guilds/{guild_id}/audit-logs?limit={limit}"))
            .await
    }

    // -- roles -----------------------------------------------------------

    pub async fn create_role(
        &self,
        guild_id: Snowflake,
        edit: &RoleEdit,
    ) -> Result<kc_state::Role> {
        let value = self
            .request_json_reason(
                Method::POST,
                &format!("/guilds/{guild_id}/roles"),
                Some(&edit.create_body()),
                None,
            )
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Saves `role` as it now is (see [`RoleEdit::apply`]): the web client
    /// sends the whole role, not just what changed.
    pub async fn edit_role(
        &self,
        guild_id: Snowflake,
        role: &kc_state::Role,
    ) -> Result<kc_state::Role> {
        let value = self
            .request_json_reason(
                Method::PATCH,
                &format!("/guilds/{guild_id}/roles/{}", role.id),
                Some(&role_body(role)),
                None,
            )
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    pub async fn delete_role(&self, guild_id: Snowflake, role_id: Snowflake) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/guilds/{guild_id}/roles/{role_id}"),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    /// Sets role positions: `(role, position)` pairs.
    pub async fn reorder_roles(
        &self,
        guild_id: Snowflake,
        positions: &[(Snowflake, i32)],
    ) -> Result<()> {
        self.request_json_reason(
            Method::PATCH,
            &format!("/guilds/{guild_id}/roles"),
            Some(&positions_body(positions)),
            None,
        )
        .await?;
        Ok(())
    }

    // -- channels --------------------------------------------------------

    pub async fn edit_channel(&self, channel_id: Snowflake, edit: &ChannelEdit) -> Result<Channel> {
        let value = self
            .request_json_reason(
                Method::PATCH,
                &format!("/channels/{channel_id}"),
                Some(&edit.body()),
                None,
            )
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Moves channels: each one's new position, and its new category when
    /// it changes (`Some(None)` takes it out of any). Needs Manage Channels.
    pub async fn reorder_channels(
        &self,
        guild_id: Snowflake,
        moves: &[ChannelMove],
    ) -> Result<()> {
        self.request_json_reason(
            Method::PATCH,
            &format!("/guilds/{guild_id}/channels"),
            Some(&channel_moves_body(moves)),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_channel(&self, channel_id: Snowflake) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/channels/{channel_id}"),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    /// Sets a channel's permission overwrite for a role (`kind` 0) or a
    /// member (1).
    pub async fn set_overwrite(
        &self,
        channel_id: Snowflake,
        target: Snowflake,
        kind: u8,
        allow: u64,
        deny: u64,
    ) -> Result<()> {
        self.request_json_reason(
            Method::PUT,
            &format!("/channels/{channel_id}/permissions/{target}"),
            Some(&overwrite_body(target, kind, allow, deny)),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_overwrite(&self, channel_id: Snowflake, target: Snowflake) -> Result<()> {
        self.request_json_reason(
            Method::DELETE,
            &format!("/channels/{channel_id}/permissions/{target}"),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    /// Leaves a guild, with the web client's body (captures of 2026-12-02).
    pub async fn leave_guild(&self, guild_id: Snowflake) -> Result<()> {
        self.request_json(
            Method::DELETE,
            &format!("/users/@me/guilds/{guild_id}"),
            Some(&json!({ "lurking": false })),
        )
        .await?;
        Ok(())
    }

    /// Edits a guild (e.g. rename). Needs Manage Server.
    // -- owner-only server actions ---------------------------------------

    /// One request that may need a two-factor token (`mfa`, from
    /// [`verify_mfa`](Self::verify_mfa)) in `X-Discord-MFA-Authorization`.
    async fn request_with_mfa(&self, method: Method, path: &str, body: Option<&Value>, mfa: Option<&str>) -> Result<Value> {
        let route = normalise_route(method.as_str(), path);
        self.limiter.acquire(&route).await;
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(body);
        }
        if let Some(token) = mfa {
            request = request.header("x-discord-mfa-authorization", token);
        }
        let response = crate::browser::send(request).await?;
        let status = response.status();
        self.limiter.update(&route, response.headers());
        let bytes = response.bytes().await.unwrap_or_default();
        if !status.is_success() {
            return Err(error_from_body(status, &bytes));
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|source| Error::Decode { status, source })
    }

    /// Answers a two-factor prompt: `mfa_type` is `totp` (an authenticator
    /// or backup code), `backup` or `password`. Returns the token that
    /// lets the request through (for five minutes).
    pub async fn verify_mfa(&self, ticket: &str, mfa_type: &str, data: &str) -> Result<String> {
        let value = self
            .post("/mfa/finish", json!({ "ticket": ticket, "mfa_type": mfa_type, "data": data }))
            .await?;
        value["token"].as_str().map(str::to_owned).ok_or_else(|| Error::Api {
            status: StatusCode::OK,
            code: None,
            message: "two-factor check returned no token".to_owned(),
            retry_after: None,
        })
    }

    /// Deletes a server for good (its owner only).
    pub async fn delete_guild(&self, guild_id: Snowflake, mfa: Option<&str>) -> Result<()> {
        self.request_with_mfa(Method::DELETE, &format!("/guilds/{guild_id}"), None, mfa).await?;
        Ok(())
    }

    /// Emails the owner the code that confirms an ownership transfer
    /// (needed only when the account has an email and no two-factor).
    pub async fn request_transfer_code(&self, guild_id: Snowflake) -> Result<()> {
        self.request_json(Method::PUT, &format!("/guilds/{guild_id}/pincode"), None).await?;
        Ok(())
    }

    /// Gives the server to another member (its owner only); `code` is the
    /// emailed one, when asked for.
    pub async fn transfer_ownership(&self, guild_id: Snowflake, user_id: Snowflake, code: Option<&str>, mfa: Option<&str>) -> Result<()> {
        let mut body = json!({ "owner_id": user_id });
        if let Some(code) = code {
            body["code"] = json!(code);
        }
        self.request_with_mfa(Method::PATCH, &format!("/guilds/{guild_id}"), Some(&body), mfa).await?;
        Ok(())
    }

    /// Turns a server into a Community server (or back, with `enable` off).
    pub async fn set_community(&self, guild_id: Snowflake, change: &CommunityChange, mfa: Option<&str>) -> Result<Guild> {
        let value = self
            .request_with_mfa(Method::PATCH, &format!("/guilds/{guild_id}"), Some(&change.body()), mfa)
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    pub async fn edit_guild(&self, guild_id: Snowflake, payload: Value) -> Result<Guild> {
        let value = self.patch(&format!("/guilds/{guild_id}"), payload).await?;
        Self::parse(value, StatusCode::OK)
    }

    /// What the web client reads as Server Settings pages open (captures of
    /// 2026-12-02): the settings themselves (`new-member-welcome`,
    /// `templates`), the Roles page (`integrations…`, `roles/member-counts`),
    /// and the Emoji and Stickers pages (`emojis`, `stickers`).
    pub async fn server_settings_read(&self, guild_id: Snowflake, what: SettingsRead) -> Result<Value> {
        let tail = match what {
            SettingsRead::NewMemberWelcome => "new-member-welcome",
            SettingsRead::Templates => "templates",
            SettingsRead::Integrations => {
                "integrations?include_applications=true&include_role_connections_metadata=true"
            }
            SettingsRead::RoleMemberCounts => "roles/member-counts",
            SettingsRead::Emojis => "emojis",
            SettingsRead::Stickers => "stickers",
        };
        self.get(&format!("/guilds/{guild_id}/{tail}")).await
    }

    /// A product of Discord's shop, by its number: what a profile's effect
    /// or frame is made of. The web client asks for each once, when a
    /// profile with it opens.
    pub async fn shop_product(&self, sku: Snowflake) -> Result<Value> {
        self.get(&format!("/collectibles-products/{sku}?locale={}", self.locale)).await
    }

    /// A server's profile (name, description, traits and the like), which
    /// the web client reads before renaming the server.
    pub async fn guild_profile(&self, guild_id: Snowflake) -> Result<Value> {
        self.get(&format!("/guilds/{guild_id}/profile")).await
    }

    /// Renames a server and sets its description the way the web client
    /// does: through its profile, sending back the rest of `profile` (from
    /// [`guild_profile`](Self::guild_profile)) as it was (captures of
    /// 2026-12-02).
    pub async fn edit_guild_profile(
        &self,
        guild_id: Snowflake,
        profile: &Value,
        name: &str,
        description: &str,
    ) -> Result<Value> {
        self.patch(
            &format!("/guilds/{guild_id}/profile"),
            guild_profile_body(profile, name, description),
        )
        .await
    }

    /// Changes the account's notification settings for a guild (`None`:
    /// the DM settings), e.g. the payloads from [`guild_mute_payload`],
    /// [`channel_level_payload`] or [`channel_mute_payload`]. Answers with
    /// the guild's whole settings object (and Discord sends a
    /// `USER_GUILD_SETTINGS_UPDATE`).
    ///
    /// The web client's `saveUserGuildSettings` sends a guild's change
    /// through the bulk route, `PATCH /users/@me/guilds/settings
    /// {"guilds":{"<id>":payload}}`, which answers with a list (capture
    /// `08-profile-settings`), and only the DM settings through
    /// `/users/@me/guilds/@me/settings`.
    pub async fn patch_guild_settings(
        &self,
        guild_id: Option<Snowflake>,
        payload: Value,
    ) -> Result<Value> {
        let Some(guild_id) = guild_id else {
            return self.patch(&user_guild_settings_path(None), payload).await;
        };
        let answer = self
            .patch(
                &user_guild_settings_path(Some(guild_id)),
                bulk_guild_settings_body(guild_id, payload),
            )
            .await?;
        Ok(guild_settings_from_bulk(answer, guild_id))
    }

    // -- relationships ---------------------------------------------------

    /// Sends a friend request by unique username.
    pub async fn add_friend(&self, username: &str, captcha: Option<&CaptchaAnswer>) -> Result<()> {
        self.request_json_full(
            Method::POST,
            "/users/@me/relationships",
            Some(&json!({ "username": username, "discriminator": null })),
            Some(&json!({ "location": "Add Friend" })),
            captcha,
        )
        .await?;
        Ok(())
    }

    /// Accepts an incoming request or sends one to a known user. `location`
    /// is where in the app it was done, as the web client reports it
    /// ("Friends", "ContextMenu", "User Profile").
    pub async fn accept_friend(
        &self,
        user_id: Snowflake,
        location: &str,
        captcha: Option<&CaptchaAnswer>,
    ) -> Result<()> {
        self.request_json_full(
            Method::PUT,
            &format!("/users/@me/relationships/{user_id}"),
            Some(&accept_friend_body(location)),
            Some(&json!({ "location": location })),
            captcha,
        )
        .await?;
        Ok(())
    }

    /// Blocks a user; `location` as for [`Self::accept_friend`]
    /// (`ContextMenu`, or `DMUserContextMenu` from a DM's row, capture
    /// `09-relationships`).
    pub async fn block_user(&self, user_id: Snowflake, location: &str) -> Result<()> {
        self.request_json_in(
            Method::PUT,
            &format!("/users/@me/relationships/{user_id}"),
            Some(&json!({ "type": 2 })),
            Some(&json!({ "location": location })),
        )
        .await?;
        Ok(())
    }

    /// Sets the private nickname shown for a friend; empty clears it.
    pub async fn set_friend_nickname(&self, user_id: Snowflake, nickname: &str) -> Result<()> {
        let nickname = (!nickname.is_empty()).then_some(nickname);
        self.patch(
            &format!("/users/@me/relationships/{user_id}"),
            json!({ "nickname": nickname }),
        )
        .await?;
        Ok(())
    }

    /// Removes a friend, declines or cancels a request, or unblocks;
    /// `location` as for [`Self::block_user`] (`Friends` from the Friends
    /// tab's buttons).
    pub async fn remove_relationship(&self, user_id: Snowflake, location: &str) -> Result<()> {
        self.request_json_in(
            Method::DELETE,
            &format!("/users/@me/relationships/{user_id}"),
            None,
            Some(&json!({ "location": location })),
        )
        .await?;
        Ok(())
    }

    // -- devices ---------------------------------------------------------

    /// Where the account is logged in, as Settings → Devices lists it:
    /// `GET /auth/sessions` (the bundle's `AUTH_SESSIONS`), answered with
    /// `{"user_sessions": [...]}`, newest use not guaranteed first.
    pub async fn auth_sessions(&self) -> Result<Vec<AuthSession>> {
        let answer = self.get("/auth/sessions").await?;
        Ok(auth_sessions_from(answer))
    }

    /// Logs devices out, by their sessions' `id_hash`:
    /// `POST /auth/sessions/logout {"session_id_hashes": [...]}` (the
    /// bundle's `AUTH_SESSIONS_LOGOUT`). Discord may ask for two-factor
    /// first; `mfa` is the token from that.
    pub async fn logout_auth_sessions(&self, id_hashes: &[String], mfa: Option<&str>) -> Result<()> {
        self.request_with_mfa(
            Method::POST,
            "/auth/sessions/logout",
            Some(&json!({ "session_id_hashes": id_hashes })),
            mfa,
        )
        .await?;
        Ok(())
    }

    // -- users -----------------------------------------------------------

    /// A user's profile (bio, pronouns, badges and, as `kind` asks, mutual
    /// guilds and friends), asked for the way the web client asks from that
    /// place (see [`ProfileKind`]). Profiles with their mutuals are kept for
    /// a few minutes ([`Self::cached_profile`]).
    pub async fn user_profile(&self, user_id: Snowflake, kind: ProfileKind) -> Result<Value> {
        let profile = self
            .get(&format!("/users/{user_id}/profile?{}", kind.query()))
            .await?;
        if kind.kept()
            && let Ok(mut cache) = self.profiles.lock()
        {
            cache.retain(|_, (fetched, _)| fetched.elapsed() < PROFILE_KEEP);
            cache.insert((user_id, kind.guild()), (std::time::Instant::now(), profile.clone()));
        }
        Ok(profile)
    }

    /// What opening a profile popout asks for at once: the profile and the
    /// user's application identities, side by side (captures `03-navigation`,
    /// `08-profile-settings`, `12-group-dm`). The note and the badges follow
    /// when the popout is drawn ([`Self::note`], [`Self::badges`]).
    pub async fn open_profile(&self, user_id: Snowflake, kind: ProfileKind) -> Result<Value> {
        let (profile, _) = tokio::join!(
            self.user_profile(user_id, kind),
            self.application_identities(user_id),
        );
        profile
    }

    /// `GET /users/{id}/application-identities?with_profiles=true`, which the
    /// web client asks for with every profile popout. Only asked, for the
    /// look of it: Kubecord shows nothing from it yet.
    pub async fn application_identities(&self, user_id: Snowflake) -> Result<Value> {
        self.get(&format!(
            "/users/{user_id}/application-identities?with_profiles=true"
        ))
        .await
    }

    /// A user's badges, `GET /users/{id}/badges`, asked for with each
    /// profile (and the account's own, `/users/%40me/badges` with the `@`
    /// escaped, at startup: capture `01-login-cold`). `None`: the account.
    pub async fn badges(&self, user_id: Option<Snowflake>) -> Result<Value> {
        match user_id {
            Some(user_id) => self.get(&format!("/users/{user_id}/badges")).await,
            None => self.get("/users/%40me/badges").await,
        }
    }

    // -- startup ---------------------------------------------------------

    /// The account's security keys, `GET /users/@me/mfa/webauthn/credentials`,
    /// which the web client asks for a few seconds into every start
    /// (captures `01-login-cold`, `02-startup-warm`).
    pub async fn webauthn_credentials(&self) -> Result<Value> {
        self.get("/users/@me/mfa/webauthn/credentials").await
    }

    /// `GET /users/@me/saved-messages?bookmark_ids=true`, asked for with the
    /// security keys at every start. Discord answers 404 for accounts
    /// without saved messages (all of them, in the captures), which is not
    /// an error here: `None`.
    pub async fn saved_messages(&self) -> Result<Option<Value>> {
        match self.get("/users/@me/saved-messages?bookmark_ids=true").await {
            Ok(value) => Ok(Some(value)),
            Err(Error::Api { status, .. }) if status == StatusCode::NOT_FOUND => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// `GET /users/@me/affinities/guilds`, asked for right after a fresh
    /// sign-in (capture `01-login-cold`), not on a warm start.
    pub async fn guild_affinities(&self) -> Result<Value> {
        self.get("/users/@me/affinities/guilds").await
    }

    /// `GET /users/@me/affinities/v2/users`, with [`Self::guild_affinities`]
    /// after a fresh sign-in.
    pub async fn user_affinities(&self) -> Result<Value> {
        self.get("/users/@me/affinities/v2/users").await
    }

    /// The account-level calls the web client makes as it starts, at about
    /// its times after the app connects (captures `01-login-cold`,
    /// `02-startup-warm`): after a fresh sign-in the affinities at once;
    /// the account's badges (`/users/%40me/badges`) at about half a second;
    /// the security keys and saved messages together at about four seconds.
    /// Answers are not used and failures only logged. Spawn it once per
    /// start, when the gateway is ready.
    pub async fn startup_calls(&self, fresh_login: bool) {
        use std::time::Duration;
        let started = tokio::time::Instant::now();
        let affinities = async {
            if fresh_login {
                let _ = self.guild_affinities().await;
                tokio::time::sleep_until(started + Duration::from_millis(300)).await;
                let _ = self.user_affinities().await;
            }
        };
        let badges = async {
            tokio::time::sleep_until(started + Duration::from_millis(500)).await;
            let _ = self.badges(None).await;
        };
        let later = async {
            tokio::time::sleep_until(started + Duration::from_millis(3800)).await;
            let (keys, saved) = tokio::join!(self.webauthn_credentials(), self.saved_messages());
            if let Err(error) = keys.and(saved) {
                debug!(%error, "a startup call failed");
            }
        };
        tokio::join!(affinities, badges, later);
    }

    /// What opening a one-to-one DM asks for about the other person: the
    /// profile without a `type` (no mutuals), then together the note, the
    /// badges and the profile for the DM's side panel (`type=sidebar`, with
    /// mutuals) (captures `03-navigation`, `07-search`, `09-relationships`).
    /// Gives the side panel's profile.
    pub async fn open_dm_profiles(&self, user_id: Snowflake) -> Result<Value> {
        self.user_profile(user_id, ProfileKind::DmOpen).await?;
        let (_, _, sidebar) = tokio::join!(
            self.note(user_id),
            self.badges(Some(user_id)),
            self.user_profile(user_id, ProfileKind::Sidebar),
        );
        sidebar
    }

    /// What `user_id` played, heard and watched in the last 30 days, for the
    /// Activity tab (read with `kc_state::recent`). The web client asks when
    /// it opens someone's full profile, unless it did so less than a minute
    /// ago (captures `03-navigation`, `08-profile-settings`).
    pub async fn user_outbox(&self, user_id: Snowflake) -> Result<Value> {
        const KEEP: std::time::Duration = std::time::Duration::from_secs(60);
        if let Ok(mut kept) = self.outboxes.lock() {
            kept.retain(|_, (fetched, _)| fetched.elapsed() < KEEP);
            if let Some((_, outbox)) = kept.get(&user_id) {
                return Ok(outbox.clone());
            }
        }
        let outbox = self.get(&format!("/content-inventory/users/{user_id}/outbox")).await?;
        self.seed_outbox(user_id, outbox.clone());
        Ok(outbox)
    }

    /// Keeps `outbox` as if just fetched: see [`Self::seed_profile`].
    pub fn seed_outbox(&self, user_id: Snowflake, outbox: Value) {
        if let Ok(mut kept) = self.outboxes.lock() {
            kept.insert(user_id, (std::time::Instant::now(), outbox));
        }
    }

    /// The profile fetched for `user_id` (in `guild_id`) in the last few
    /// minutes, if any.
    pub fn cached_profile(&self, user_id: Snowflake, guild_id: Option<Snowflake>) -> Option<Value> {
        let cache = self.profiles.lock().ok()?;
        let (fetched, profile) = cache.get(&(user_id, guild_id))?;
        (fetched.elapsed() < PROFILE_KEEP).then(|| profile.clone())
    }

    /// Keeps `profile` as if just fetched for `user_id` (in `guild_id`):
    /// the offline demo shows a profile this way, without asking Discord.
    pub fn seed_profile(&self, user_id: Snowflake, guild_id: Option<Snowflake>, profile: Value) {
        if let Ok(mut cache) = self.profiles.lock() {
            cache.insert((user_id, guild_id), (std::time::Instant::now(), profile));
        }
    }

    /// Forgets the kept profiles of `user_id` (after it changed).
    pub fn forget_profile(&self, user_id: Snowflake) {
        if let Ok(mut cache) = self.profiles.lock() {
            cache.retain(|(user, _), _| *user != user_id);
        }
    }

    /// The note on `user_id`, if there is one (Discord answers 404 when
    /// there is none). READY no longer carries notes (the LAZY_USER_NOTES
    /// capability), so the web client fetches the note with the profile.
    pub async fn note(&self, user_id: Snowflake) -> Result<Option<String>> {
        match self.get(&format!("/users/@me/notes/{user_id}")).await {
            Ok(value) => Ok(value["note"].as_str().map(str::to_owned)),
            Err(Error::Api { status, .. }) if status == StatusCode::NOT_FOUND => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn set_note(&self, user_id: Snowflake, note: &str) -> Result<()> {
        self.request_json(
            Method::PUT,
            &format!("/users/@me/notes/{user_id}"),
            Some(&json!({ "note": note })),
        )
        .await?;
        Ok(())
    }

    /// Sets the account's display (global) name.
    pub async fn set_global_name(&self, name: &str) -> Result<()> {
        self.patch("/users/@me", json!({ "global_name": name }))
            .await?;
        Ok(())
    }

    /// Changes the account's bio and/or pronouns (the user profile); `None`
    /// leaves one alone, and nothing is sent when both are. The web client
    /// sends only what changed, to `/users/%40me/profile` with the `@`
    /// escaped (capture `08-profile-settings`).
    pub async fn set_profile(&self, bio: Option<&str>, pronouns: Option<&str>) -> Result<()> {
        let Some(body) = profile_body(bio, pronouns) else {
            return Ok(());
        };
        self.patch("/users/%40me/profile", body).await?;
        Ok(())
    }

    /// Sets (`Some`) or removes (`None`) the account's avatar. The bytes are
    /// sent as a `data:` URI; `None` sends a null to clear it.
    pub async fn set_avatar(&self, image: Option<&[u8]>) -> Result<()> {
        self.patch("/users/@me", avatar_body(image)).await?;
        Ok(())
    }

    /// Edits the per-server profile: nickname, bio, pronouns and avatar.
    /// Each `None` field is left untouched; `Some(None)`-style clears
    /// (empty text, null avatar) are encoded by the callers through
    /// [`ServerProfileEdit`]. The nickname rides the member route so it is
    /// shown to everyone, matching [`Self::set_nickname`].
    pub async fn set_server_profile(
        &self,
        guild_id: Snowflake,
        edit: &ServerProfileEdit,
    ) -> Result<()> {
        self.patch(&format!("/guilds/{guild_id}/profile/@me"), edit.body())
            .await?;
        Ok(())
    }

    /// Saves the account's status and custom status, so other sessions and
    /// the next login use them. The web client sends the whole
    /// `StatusSettings` (and nothing else) as a settings proto:
    /// `PATCH /users/@me/settings-proto/1 {"settings": "<base64>"}`
    /// (capture `08-profile-settings`); the legacy
    /// `PATCH /users/@me/settings` is not something it sends any more.
    /// Build `settings` from the kept copy with
    /// [`StatusSettings::with_status`](kc_state::settings_proto::StatusSettings::with_status)
    /// or [`with_custom_status`](kc_state::settings_proto::StatusSettings::with_custom_status).
    pub async fn set_status_settings(
        &self,
        settings: &kc_state::settings_proto::StatusSettings,
    ) -> Result<()> {
        self.patch(
            "/users/@me/settings-proto/1",
            status_settings_body(settings),
        )
        .await?;
        Ok(())
    }

    /// Saves which inbox tab is open, as the web client does a few seconds
    /// after a switch: `PATCH /users/@me/settings-proto/1` with only the
    /// inbox settings (capture `07-search`).
    pub async fn set_inbox_tab(&self, tab: kc_state::settings_proto::InboxTab) -> Result<()> {
        self.patch("/users/@me/settings-proto/1", json!({ "settings": tab.to_settings_base64() }))
            .await?;
        Ok(())
    }

    /// Saves the privacy settings, all of them, as the web client does:
    /// `PATCH /users/@me/settings-proto/1` with only `privacy`.
    pub async fn set_privacy(&self, privacy: &kc_state::privacy::PrivacySettings) -> Result<()> {
        self.patch("/users/@me/settings-proto/1", json!({ "settings": privacy.to_settings_base64() }))
            .await?;
        Ok(())
    }

    /// How often each server and channel was opened, on any of the
    /// account's clients: `guild_and_channel_frecency` of `GET
    /// /users/@me/settings-proto/2` (which the web client fetches at login).
    pub async fn guild_frecency(
        &self,
    ) -> Result<std::collections::HashMap<Snowflake, kc_state::settings_proto::FrecencyUse>> {
        let value = self.get("/users/@me/settings-proto/2").await?;
        Ok(value["settings"]
            .as_str()
            .map(kc_state::settings_proto::guild_and_channel_frecency)
            .unwrap_or_default())
    }

    /// Saves the server list (order and folders), as the web client does
    /// when a drag in it ends: `PATCH /users/@me/settings-proto/1` with only
    /// `guild_folders`, the whole list.
    pub async fn set_guild_folders(&self, folders: &[kc_state::GuildFolder]) -> Result<()> {
        let settings = kc_state::settings_proto::guild_folders_to_settings_base64(folders);
        self.patch("/users/@me/settings-proto/1", json!({ "settings": settings }))
            .await?;
        Ok(())
    }

    // -- messages --------------------------------------------------------

    pub async fn messages(
        &self,
        channel_id: Snowflake,
        limit: u8,
        before: Option<Snowflake>,
    ) -> Result<Vec<Message>> {
        let value = self.get(&history_path(channel_id, limit, before)).await?;
        parse_page(value)
    }

    /// Messages after an id, oldest first as Discord returns newest first.
    pub async fn messages_after(
        &self,
        channel_id: Snowflake,
        limit: u8,
        after: Snowflake,
    ) -> Result<Vec<Message>> {
        let limit = limit.clamp(1, 100);
        let value = self
            .get(&format!(
                "/channels/{channel_id}/messages?limit={limit}&after={after}"
            ))
            .await?;
        parse_page(value)
    }

    /// A window of messages centred on an id (used to jump to a message).
    pub async fn messages_around(
        &self,
        channel_id: Snowflake,
        limit: u8,
        around: Snowflake,
    ) -> Result<Vec<Message>> {
        let limit = limit.clamp(1, 100);
        let value = self
            .get(&format!(
                "/channels/{channel_id}/messages?limit={limit}&around={around}"
            ))
            .await?;
        parse_page(value)
    }

    /// The commands apps offer in `scope`.
    pub async fn command_index(
        &self,
        scope: crate::commands::CommandScope,
    ) -> Result<crate::commands::CommandIndex> {
        let value = self.request_json(Method::GET, &scope.path(), None).await?;
        Ok(crate::commands::CommandIndex::from_value(&value))
    }

    /// Sends an interaction built by [`crate::InteractionPlace`]. Discord
    /// answers with no content; the outcome arrives on the gateway.
    pub async fn interact(&self, body: &Value) -> Result<()> {
        self.request_json(Method::POST, "/interactions", Some(body))
            .await
            .map(|_| ())
    }

    /// The Activities this account can launch (the web client's shelf),
    /// for a server when given: `{activities, applications, assets}`.
    pub async fn activity_shelf(&self, guild_id: Option<Snowflake>) -> Result<Value> {
        let path = match guild_id {
            Some(guild) => format!("/activities/shelf?guild_id={guild}"),
            None => "/activities/shelf".to_owned(),
        };
        self.request_json(Method::GET, &path, None).await
    }

    /// Public details (name, icon) of apps, as the web client looks up an
    /// Activity it sees running: `GET /applications/public`.
    pub async fn public_applications(&self, ids: &[Snowflake]) -> Result<Value> {
        let query = ids
            .iter()
            .map(|id| format!("application_ids={id}"))
            .collect::<Vec<_>>()
            .join("&");
        self.request_json(Method::GET, &format!("/applications/public?{query}"), None)
            .await
    }

    /// Names, icons and covers of games (read with `kc_state::board::games`),
    /// up to 20 in one request, as the web client asks for those on a Board.
    pub async fn games(&self, ids: &[Snowflake]) -> Result<Value> {
        let mut all = Vec::new();
        for some in ids.chunks(20) {
            let query = some.iter().map(|id| format!("game_ids={id}")).collect::<Vec<_>>().join("&");
            if let Value::Array(games) = self.request_json(Method::GET, &format!("/games?{query}"), None).await? {
                all.extend(games);
            }
        }
        Ok(Value::Array(all))
    }

    /// A ticket the Activity's proxy accepts as this user, passed to its
    /// frame as `discord_proxy_ticket`.
    pub async fn activity_proxy_ticket(
        &self,
        application_id: Snowflake,
        channel_id: Snowflake,
    ) -> Result<Option<String>> {
        let body = json!({ "use_stateless_ticket": true, "channel_id": channel_id });
        let answer = self
            .request_json(
                Method::POST,
                &format!("/applications/{application_id}/proxy-tickets"),
                Some(&body),
            )
            .await?;
        Ok(answer["ticket"].as_str().map(str::to_owned))
    }

    /// Joins the Activity `application_id` running in `channel_id` (or
    /// starts one when none is). The instance arrives on the gateway.
    pub async fn join_activity(
        &self,
        channel_id: Snowflake,
        application_id: Snowflake,
        session_id: &str,
        guild_id: Option<Snowflake>,
    ) -> Result<()> {
        let mut body = json!({ "session_id": session_id });
        if let Some(guild) = guild_id {
            body["guild_id"] = json!(guild);
        }
        self.request_json(
            Method::POST,
            &format!("/activities/{channel_id}/{application_id}"),
            Some(&body),
        )
        .await
        .map(|_| ())
    }

    /// Leaves an Activity instance: `location_id` as `gc-…`/`pc-…`, and the
    /// instance's launch id.
    pub async fn leave_activity(
        &self,
        application_id: Snowflake,
        location_id: &str,
        launch_id: &str,
        session_id: &str,
    ) -> Result<()> {
        self.request_json(
            Method::POST,
            &format!(
                "/applications/{application_id}/activities/{}/instances/{}/leave",
                percent_encode(location_id),
                percent_encode(launch_id)
            ),
            Some(&json!({ "session_id": session_id })),
        )
        .await
        .map(|_| ())
    }

    /// What an app asks for in an OAuth2 authorization, and whether this
    /// account already granted it. `query` is the URL-encoded request.
    pub async fn oauth2_authorize_preview(&self, query: &str) -> Result<Value> {
        self.request_json(Method::GET, &format!("/oauth2/authorize?{query}"), None)
            .await
    }

    /// Grants an OAuth2 authorization; the answer's `location` holds the
    /// code (or an error) in its query.
    pub async fn oauth2_authorize(&self, query: &str, body: &Value) -> Result<Value> {
        self.request_json(
            Method::POST,
            &format!("/oauth2/authorize?{query}"),
            Some(body),
        )
        .await
    }

    /// Who an app's OAuth2 `access_token` belongs to (`GET /oauth2/@me`), as
    /// an Activity asks when it authenticates. Sent like every other call
    /// from the page (browser headers, super properties, the current page as
    /// `referer`, the account's cookies: capture `14-activities`), but with
    /// that bearer token as the `authorization`, never the account's.
    pub async fn oauth2_me(&self, access_token: &str) -> Result<Value> {
        let method = Method::GET;
        let request = browser_headers(
            self.http
                .request(method.clone(), format!("{}/oauth2/@me", self.base)),
            &method,
            &kc_core::page::referer(),
            &self.locale,
        )
        .header("authorization", format!("Bearer {access_token}"));
        let response = crate::browser::send(request).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            return Err(error_from_body(status, &bytes));
        }
        serde_json::from_slice(&bytes).map_err(|source| Error::Decode { status, source })
    }

    /// An app's public page, `GET /applications/{id}/public?with_guild=false`,
    /// which the web client asks for when Add App is clicked (capture
    /// `15-oauth`).
    pub async fn application_public(&self, application_id: Snowflake) -> Result<Value> {
        self.get(&format!(
            "/applications/{application_id}/public?with_guild=false"
        ))
        .await
    }

    /// The disclosures an app's authorization shows, asked for with it
    /// (`GET /applications/{id}/disclosures`, capture `15-oauth`).
    pub async fn application_disclosures(&self, application_id: Snowflake) -> Result<Value> {
        self.get(&format!("/applications/{application_id}/disclosures"))
            .await
    }

    /// Says the app's disclosures were seen, after a bot was added:
    /// `POST /applications/{id}/disclosures {"disclosures": []}` (capture
    /// `15-oauth`).
    pub async fn ack_application_disclosures(&self, application_id: Snowflake) -> Result<()> {
        self.post(
            &format!("/applications/{application_id}/disclosures"),
            json!({ "disclosures": [] }),
        )
        .await?;
        Ok(())
    }

    /// Installs an app, to a server or to this account: an OAuth2
    /// authorization with no redirect. Adding a bot can come back asking for
    /// a captcha, which `captcha` answers on the retry.
    pub async fn install_application(
        &self,
        query: &str,
        body: &Value,
        captcha: Option<&CaptchaAnswer>,
    ) -> Result<Value> {
        self.request_json_full(
            Method::POST,
            &format!("/oauth2/authorize?{query}"),
            Some(body),
            None,
            captcha,
        )
        .await
    }

    /// A fresh nonce, to match an interaction with its answer.
    pub fn new_nonce() -> String {
        nonce().to_string()
    }

    pub async fn send_message(
        &self,
        channel_id: Snowflake,
        content: &str,
        reply_to: Option<Snowflake>,
    ) -> Result<Message> {
        self.send(
            channel_id,
            &Outgoing {
                content: content.to_owned(),
                reply_to,
                ..Outgoing::default()
            },
        )
        .await
    }

    /// Sends a message with every option the composer supports.
    pub async fn send(&self, channel_id: Snowflake, message: &Outgoing) -> Result<Message> {
        let nonce = message.nonce.clone().unwrap_or_else(|| nonce().to_string());
        let value = self
            .request_json_in(
                Method::POST,
                &format!("/channels/{channel_id}/messages"),
                Some(&message_body(channel_id, message, &nonce)),
                Some(&json!({ "location": message.location })),
            )
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    // -- soundboard ------------------------------------------------------

    /// Discord's own soundboard sounds, from the catalog the web client
    /// reads (`{default_sounds, premium_sounds}`, captures of 2026-12-02).
    pub async fn default_soundboard_sounds(&self) -> Result<Vec<kc_state::SoundboardSound>> {
        let body = self.get("/soundboard-sounds/catalog").await?;
        Ok(serde_json::from_value(body["default_sounds"].clone()).unwrap_or_default())
    }

    /// Plays a sound to the voice channel we are in (its emoji shows as
    /// the effect), as the web client sends it.
    pub async fn send_soundboard_sound(&self, channel_id: Snowflake, sound: &kc_state::SoundboardSound) -> Result<()> {
        let mut body = json!({ "sound_id": sound.sound_id, "emoji_id": sound.emoji_id, "emoji_name": sound.emoji_name });
        if let Some(guild_id) = sound.guild_id.filter(|guild| guild.0 != 0) {
            body["source_guild_id"] = json!(guild_id);
        }
        self.post(&format!("/channels/{channel_id}/send-soundboard-sound"), body).await?;
        Ok(())
    }

    /// Adds a sound to a server's soundboard: an MP3 or OGG up to 512 KiB
    /// and 5.2 seconds.
    pub async fn create_soundboard_sound(
        &self,
        guild_id: Snowflake,
        name: &str,
        bytes: &[u8],
        filename: &str,
        volume: f64,
        emoji_name: Option<&str>,
    ) -> Result<()> {
        use base64::Engine as _;
        let sound = format!(
            "data:{};base64,{}",
            content_type(filename),
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        self.post(
            &format!("/guilds/{guild_id}/soundboard-sounds"),
            soundboard_sound_body(name, &sound, volume, emoji_name),
        )
        .await?;
        Ok(())
    }

    pub async fn edit_soundboard_sound(&self, guild_id: Snowflake, sound_id: Snowflake, name: &str, volume: f64, emoji_name: Option<&str>) -> Result<()> {
        self.request_json(
            Method::PATCH,
            &format!("/guilds/{guild_id}/soundboard-sounds/{sound_id}"),
            Some(&json!({ "name": name, "volume": volume, "emoji_name": emoji_name })),
        )
        .await?;
        Ok(())
    }

    pub async fn delete_soundboard_sound(&self, guild_id: Snowflake, sound_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/guilds/{guild_id}/soundboard-sounds/{sound_id}"), None)
            .await?;
        Ok(())
    }

    // -- stages ----------------------------------------------------------

    /// Starts a stage in a stage channel, with its topic (server members
    /// only; `notify` tells the server's members it started).
    pub async fn start_stage(&self, channel_id: Snowflake, topic: &str, notify: bool) -> Result<()> {
        self.post(
            "/stage-instances",
            json!({ "channel_id": channel_id, "topic": topic, "privacy_level": 2, "send_start_notification": notify }),
        )
        .await?;
        Ok(())
    }

    pub async fn edit_stage(&self, channel_id: Snowflake, topic: &str) -> Result<()> {
        self.request_json(Method::PATCH, &format!("/stage-instances/{channel_id}"), Some(&json!({ "topic": topic })))
            .await?;
        Ok(())
    }

    pub async fn end_stage(&self, channel_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/stage-instances/{channel_id}"), None)
            .await?;
        Ok(())
    }

    /// This account on a stage: become a speaker (`suppress: false`) or go
    /// back to the audience, and raise (`Some(true)`) or lower the hand.
    pub async fn set_stage_self(
        &self,
        guild_id: Snowflake,
        channel_id: Snowflake,
        suppress: Option<bool>,
        hand: Option<bool>,
    ) -> Result<()> {
        let mut body = json!({ "channel_id": channel_id });
        if let Some(suppress) = suppress {
            body["suppress"] = json!(suppress);
        }
        if let Some(hand) = hand {
            body["request_to_speak_timestamp"] =
                if hand { json!(kc_state::time::now_iso() + "Z") } else { Value::Null };
        }
        self.request_json(Method::PATCH, &format!("/guilds/{guild_id}/voice-states/@me"), Some(&body))
            .await?;
        Ok(())
    }

    /// A stage moderator inviting someone up to speak (`suppress: false`)
    /// or moving them to the audience.
    pub async fn set_stage_speaker(&self, guild_id: Snowflake, user_id: Snowflake, channel_id: Snowflake, suppress: bool) -> Result<()> {
        self.request_json(
            Method::PATCH,
            &format!("/guilds/{guild_id}/voice-states/{user_id}"),
            Some(&json!({ "channel_id": channel_id, "suppress": suppress })),
        )
        .await?;
        Ok(())
    }

    // -- message requests ------------------------------------------------

    /// Accepts a message request: it becomes an ordinary DM.
    pub async fn accept_message_request(&self, channel_id: Snowflake) -> Result<()> {
        self.request_json(
            Method::PUT,
            &format!("/channels/{channel_id}/recipients/@me"),
            Some(&json!({ "consent_status": 2 })),
        )
        .await?;
        Ok(())
    }

    /// Ignores (rejects and removes) a message request.
    pub async fn reject_message_request(&self, channel_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/channels/{channel_id}/recipients/@me"), None)
            .await?;
        Ok(())
    }

    /// Where a Go Live stream's latest preview still is (a CDN URL). Needs
    /// Connect in the stream's channel, not being in the call. As the web
    /// client asks: the key percent-encoded, and `version` the time in
    /// milliseconds.
    pub async fn stream_preview(&self, stream_key: &str) -> Result<String> {
        let version = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let body = self
            .get(&format!("/streams/{}/preview?version={version}", percent_encode(stream_key)))
            .await?;
        body["url"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::Other("Discord returned no stream preview".to_owned()))
    }

    /// Sets the preview still of our own Go Live stream: a JPEG, sent as a
    /// data URL in `thumbnail` as the web client does (512×288, about once
    /// a minute at most; Discord answers more often with 429).
    pub async fn upload_stream_preview(&self, stream_key: &str, jpeg: &[u8]) -> Result<()> {
        use base64::Engine;
        let thumbnail = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        );
        self.post(
            &format!("/streams/{}/preview", percent_encode(stream_key)),
            json!({ "thumbnail": thumbnail }),
        )
        .await?;
        Ok(())
    }

    /// The message that started each request (up to 25).
    pub async fn message_request_previews(&self, channel_ids: &[Snowflake]) -> Result<Vec<(Snowflake, Message)>> {
        if channel_ids.is_empty() {
            return Ok(Vec::new());
        }
        let query: Vec<String> = channel_ids.iter().take(25).map(|id| format!("channel_ids={id}")).collect();
        let body = self
            .get(&format!("/users/@me/message-requests/supplemental-data?{}", query.join("&")))
            .await?;
        Ok(body
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let channel = entry["channel_id"].as_str()?.parse::<u64>().ok()?;
                        let message = serde_json::from_value::<Message>(entry["message_preview"].clone()).ok()?;
                        Some((Snowflake(channel), message))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    // -- recent mentions -------------------------------------------------

    /// Messages that mention this account, newest first: 25 before
    /// `before`, in one server or all, with or without role and
    /// @everyone/@here mentions.
    pub async fn mentions(
        &self,
        before: Option<Snowflake>,
        guild_id: Option<Snowflake>,
        roles: bool,
        everyone: bool,
    ) -> Result<Vec<Message>> {
        let mut path = String::from("/users/@me/mentions?");
        if let Some(before) = before {
            path.push_str(&format!("before={before}&"));
        }
        path.push_str("limit=25");
        if let Some(guild_id) = guild_id {
            path.push_str(&format!("&guild_id={guild_id}"));
        }
        path.push_str(&format!("&roles={roles}&everyone={everyone}"));
        let body = self.get(&path).await?;
        Ok(body
            .as_array()
            .map(|messages| {
                messages
                    .iter()
                    .filter_map(|message| serde_json::from_value::<Message>(message.clone()).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Takes a mention out of the inbox.
    pub async fn delete_mention(&self, message_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/users/@me/mentions/{message_id}"), None)
            .await?;
        Ok(())
    }

    // -- stickers and server emoji ---------------------------------------

    /// Discord's own sticker packs (the free ones everyone may send).
    pub async fn sticker_packs(&self) -> Result<Vec<kc_state::StickerPack>> {
        let body = self.get("/sticker-packs?locale=en-US").await?;
        Ok(serde_json::from_value(body["sticker_packs"].clone()).unwrap_or_default())
    }

    /// Greets someone with a sticker (the "Wave to say hi" on a join
    /// message), replying to `reply_to`: the channel's server and the
    /// message's id.
    pub async fn greet(
        &self,
        channel_id: Snowflake,
        sticker_id: Snowflake,
        reply_to: Option<(Option<Snowflake>, Snowflake)>,
    ) -> Result<Message> {
        let body = greet_body(channel_id, sticker_id, reply_to);
        let value = self
            .request_json_in(
                Method::POST,
                &format!("/channels/{channel_id}/greet"),
                Some(&body),
                Some(&json!({ "location": "Greet" })),
            )
            .await?;
        serde_json::from_value(value).map_err(|source| Error::Decode { status: StatusCode::OK, source })
    }

    /// Adds a server emoji from an image (PNG, JPEG, GIF or WebP; Discord
    /// takes up to 256 KiB). `bytes` is the image as sent (the web client's
    /// Emoji Studio sends a still image as a 128x128 PNG), `original` the
    /// file as picked: its MD5 goes in `x-discord-original-md5`, with the
    /// Emoji Studio context, as the web client sends them (captures of
    /// 2026-12-02).
    pub async fn create_emoji(
        &self,
        guild_id: Snowflake,
        name: &str,
        bytes: &[u8],
        filename: &str,
        original: &[u8],
    ) -> Result<Value> {
        use base64::Engine as _;
        let image = format!(
            "data:{};base64,{}",
            content_type(filename),
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let path = format!("/guilds/{guild_id}/emojis");
        let request = self
            .request(Method::POST, &path)
            .json(&json!({ "image": image, "name": name }))
            .header("x-discord-original-md5", md5_hex(original))
            .header(
                "x-context-properties",
                base64_json(&json!({ "client_event_source": "Emoji Studio" })),
            );
        self.send_built(&path, request).await
    }

    pub async fn rename_emoji(&self, guild_id: Snowflake, emoji_id: Snowflake, name: &str) -> Result<()> {
        self.request_json(Method::PATCH, &format!("/guilds/{guild_id}/emojis/{emoji_id}"), Some(&json!({ "name": name })))
            .await?;
        Ok(())
    }

    pub async fn delete_emoji(&self, guild_id: Snowflake, emoji_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/guilds/{guild_id}/emojis/{emoji_id}"), None)
            .await?;
        Ok(())
    }

    /// Adds a server sticker (PNG, APNG, GIF or Lottie JSON, up to 512 KiB),
    /// sent as a form as the web client does. `tags` is the emoji it stands
    /// for.
    pub async fn create_sticker(
        &self,
        guild_id: Snowflake,
        name: &str,
        description: &str,
        tags: &str,
        bytes: Vec<u8>,
        filename: &str,
    ) -> Result<Value> {
        let path = format!("/guilds/{guild_id}/stickers");
        let route = normalise_route("POST", &path);
        self.limiter.acquire(&route).await;
        let original_md5 = md5_hex(&bytes);
        let file = wreq::multipart::Part::bytes(bytes)
            .file_name(filename.to_owned())
            .mime_str(content_type(filename))
            .map_err(|error| Error::Api {
                status: StatusCode::BAD_REQUEST,
                code: None,
                message: error.to_string(),
                retry_after: None,
            })?;
        let form = wreq::multipart::Form::new()
            .text("name", name.to_owned())
            .text("tags", tags.to_owned())
            .text("description", description.to_owned())
            .part("file", file);
        // The web client names the file's MD5 (captures of 2026-12-02).
        let response = crate::browser::send(
            self.request(Method::POST, &path)
                .multipart(form)
                .header("x-discord-original-md5", original_md5),
        )
        .await?;
        let status = response.status();
        self.limiter.update(&route, response.headers());
        let bytes = response.bytes().await.unwrap_or_default();
        if !status.is_success() {
            return Err(error_from_body(status, &bytes));
        }
        serde_json::from_slice(&bytes).map_err(|source| Error::Decode { status, source })
    }

    /// Sends a request built by hand (for headers the shared path does not
    /// set), once, within the route's rate limit.
    async fn send_built(&self, path: &str, request: wreq::RequestBuilder) -> Result<Value> {
        let route = normalise_route("POST", path);
        self.limiter.acquire(&route).await;
        let response = crate::browser::send(request).await?;
        let status = response.status();
        self.limiter.update(&route, response.headers());
        let bytes = response.bytes().await.unwrap_or_default();
        if !status.is_success() {
            return Err(error_from_body(status, &bytes));
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|source| Error::Decode { status, source })
    }

    pub async fn edit_sticker(&self, guild_id: Snowflake, sticker_id: Snowflake, name: &str, description: &str, tags: &str) -> Result<()> {
        self.request_json(
            Method::PATCH,
            &format!("/guilds/{guild_id}/stickers/{sticker_id}"),
            Some(&json!({ "name": name, "description": description, "tags": tags })),
        )
        .await?;
        Ok(())
    }

    pub async fn delete_sticker(&self, guild_id: Snowflake, sticker_id: Snowflake) -> Result<()> {
        self.request_json(Method::DELETE, &format!("/guilds/{guild_id}/stickers/{sticker_id}"), None)
            .await?;
        Ok(())
    }

    // -- polls -----------------------------------------------------------

    /// Votes in a poll: these answers replace any earlier vote, and none
    /// takes the vote back.
    pub async fn vote_poll(&self, channel_id: Snowflake, message_id: Snowflake, answers: &[u32]) -> Result<()> {
        let ids: Vec<String> = answers.iter().map(u32::to_string).collect();
        self.request_json(
            Method::PUT,
            &format!("/channels/{channel_id}/polls/{message_id}/answers/@me"),
            Some(&json!({ "answer_ids": ids })),
        )
        .await?;
        Ok(())
    }

    /// Ends a poll now (its author only).
    /// Sent with no body, as the web client does (captures of 2026-12-02).
    pub async fn end_poll(&self, channel_id: Snowflake, message_id: Snowflake) -> Result<()> {
        self.request_json(Method::POST, &format!("/channels/{channel_id}/polls/{message_id}/expire"), None)
            .await?;
        Ok(())
    }

    // -- pins and search -------------------------------------------------

    /// A channel's pinned messages (the first 25), from the routes the web
    /// client uses (captures of 2026-12-02). Discord answers
    /// `{items: [{pinned_at, message}], has_more}`.
    pub async fn pins(&self, channel_id: Snowflake) -> Result<Vec<Message>> {
        let value = self
            .get(&format!("/channels/{channel_id}/messages/pins?limit=25"))
            .await?;
        let messages = value["items"]
            .as_array()
            .map(|items| items.iter().map(|item| item["message"].clone()).collect())
            .unwrap_or_default();
        Self::parse(Value::Array(messages), StatusCode::OK)
    }

    pub async fn pin_message(&self, channel_id: Snowflake, message_id: Snowflake) -> Result<()> {
        self.put_empty(&format!("/channels/{channel_id}/messages/pins/{message_id}"))
            .await
    }

    pub async fn unpin_message(&self, channel_id: Snowflake, message_id: Snowflake) -> Result<()> {
        self.delete(&format!("/channels/{channel_id}/messages/pins/{message_id}"))
            .await?;
        Ok(())
    }

    /// Searches messages in a server or a DM (see [`crate::search`]).
    /// Returns the total hit count and one page of hits. Discord answers
    /// 202 while it is still indexing; that surfaces as an empty page with
    /// `indexing` set.
    pub async fn search(
        &self,
        scope: crate::search::Scope,
        params: &crate::search::SearchParams,
        tab: crate::search::Tab,
        sort: crate::search::Sort,
        offset: u32,
    ) -> Result<SearchPage> {
        // NSFW channels only for someone who has agreed to see them in that
        // server, which Kubecord does not track: left out, as the web client
        // does until then.
        let value = self.get(&params.path(scope, tab, sort, offset, false)).await?;
        let Some(groups) = value["messages"].as_array() else {
            return Ok(SearchPage {
                total: 0,
                messages: Vec::new(),
                indexing: value.get("retry_after").is_some() || value["code"] == 110000,
            });
        };
        // Each hit comes with the messages around it; the hit is marked.
        let messages = groups
            .iter()
            .filter_map(|group| {
                group
                    .as_array()?
                    .iter()
                    .find(|hit| hit["hit"] == true)
                    .or(group.get(0))
            })
            .filter_map(|message| serde_json::from_value::<Message>(message.clone()).ok())
            .collect();
        Ok(SearchPage {
            total: value["total_results"].as_u64().unwrap_or(0),
            messages,
            indexing: false,
        })
    }

    // -- read states -----------------------------------------------------

    /// Marks several channels read at once (used for "mark server as read").
    /// As the web client sends a bulk ack (its `BULK_ACK` queue): at most
    /// 100 read states a request, one request at a time, a second apart.
    pub async fn ack_bulk(&self, read_states: &[(Snowflake, Snowflake)]) -> Result<()> {
        for (index, chunk) in read_states.chunks(100).enumerate() {
            if index > 0 {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            let entries: Vec<Value> = chunk
                .iter()
                .map(|(channel_id, message_id)| {
                    json!({ "channel_id": channel_id, "message_id": message_id, "read_state_type": 0 })
                })
                .collect();
            self.post("/read-states/ack-bulk", json!({ "read_states": entries }))
                .await?;
        }
        Ok(())
    }

    // -- gifs ------------------------------------------------------------

    /// GIF categories, which the web client asks for when its picker opens
    /// (captures of 2026-12-02: no provider, WebM media).
    pub async fn gif_categories(&self) -> Result<Vec<GifCategory>> {
        let value = self
            .get("/gifs/trending?locale=en-US&media_format=webm")
            .await?;
        Ok(serde_json::from_value(value["categories"].clone()).unwrap_or_default())
    }

    /// Trending GIFs, as the web client asks when its Trending tile is
    /// clicked (captures of 2026-12-02). Their media is WebM video.
    pub async fn gif_trending(&self) -> Result<Vec<Gif>> {
        let value = self
            .get("/gifs/trending-gifs?media_format=webm&locale=en-US")
            .await?;
        Ok(picker_gifs(value))
    }

    /// GIFs matching `query`, as the web client searches (captures of
    /// 2026-12-02: no provider or limit). Their media is WebM video.
    pub async fn gif_search(&self, query: &str) -> Result<Vec<Gif>> {
        let value = self
            .get(&format!(
                "/gifs/search?q={}&media_format=webm&locale=en-US",
                percent_encode(query)
            ))
            .await?;
        Ok(picker_gifs(value))
    }

    /// Tells Discord which trending or searched GIF was picked (`query` is
    /// empty for a trending one), as the web client does just before
    /// sending it; not for a favourite (captures of 2026-12-02).
    pub async fn select_gif(&self, id: &str, query: &str) -> Result<()> {
        self.post("/gifs/select", json!({ "id": id, "q": query }))
            .await?;
        Ok(())
    }

    /// The emoji most used in a server, which the web client reads when its
    /// emoji or reaction picker opens there (captures of 2026-12-02).
    pub async fn top_emojis(&self, guild_id: Snowflake) -> Result<Value> {
        self.get(&format!("/guilds/{guild_id}/top-emojis")).await
    }

    /// The GIFs the user has favourited (on any client). Read-only: fetches
    /// the `FrecencyUserSettings` protobuf from `GET
    /// /users/@me/settings-proto/2`, base64-decodes it and reads the
    /// `favorite_gifs` field. Ordered by the saved order. Favourites whose
    /// format is a video are flagged so the picker plays them as a gifv.
    ///
    /// Fails soft: a settings blob that cannot be fetched, decoded or parsed
    /// yields an empty list (logged), never an error the picker shows.
    pub async fn favorite_gifs(&self) -> Result<Vec<Gif>> {
        let value = match self.get("/users/@me/settings-proto/2").await {
            Ok(value) => value,
            Err(error) => {
                tracing::debug!(%error, "could not fetch favourite gifs");
                return Ok(Vec::new());
            }
        };
        let Some(encoded) = value["settings"].as_str() else {
            return Ok(Vec::new());
        };
        use base64::Engine;
        let bytes = match base64::engine::general_purpose::STANDARD.decode(encoded) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, "favourite gifs settings were not valid base64");
                return Ok(Vec::new());
            }
        };
        let favorites = crate::favorites::parse_settings_proto(&bytes);
        Ok(favorites
            .into_iter()
            .filter(|gif| !gif.src.is_empty())
            .map(|gif| Gif {
                id: String::new(),
                // Sent as the message when picked: the favourite's key, a GIF
                // page Discord previews properly (as its own client sends),
                // or the media itself when that is all the key is.
                url: if gif.url.is_empty() { gif.src.clone() } else { gif.url.clone() },
                src: gif.src.clone(),
                gif_src: gif.src.clone(),
                preview: gif.src.clone(),
                width: gif.width,
                height: gif.height,
                // Discord's FavoriteGif format: 3 is a video (gifv/MP4).
                video: gif.format == FAVORITE_GIF_FORMAT_VIDEO,
            })
            .collect())
    }

    /// Favourites (`favorite = true`) or unfavourites (`false`) the GIF at
    /// `url`, syncing with the official client via the `FrecencyUserSettings`
    /// proto.
    ///
    /// This GETs the current settings proto, applies the change to only the
    /// `favorite_gifs` map (every other setting -- favourite emoji/stickers,
    /// all frecency data, unknown fields -- is preserved byte-for-byte), then
    /// `PATCH`es the whole proto back to `/users/@me/settings-proto/2`.
    ///
    /// `url` is the media URL used as the map key (and, for a favourite, as the
    /// `src` if `src` is empty). `format` is Discord's `FavoriteGif.format`
    /// (2 = image/real GIF, 3 = video/gifv); it is ignored when unfavouriting.
    ///
    /// Errors (rather than silently dropping settings) if the proto cannot be
    /// fetched, decoded or safely rewritten.
    pub async fn set_favorite_gif(
        &self,
        url: &str,
        src: &str,
        format: u32,
        width: u32,
        height: u32,
        favorite: bool,
    ) -> Result<()> {
        use base64::Engine;
        let value = self.get("/users/@me/settings-proto/2").await?;
        // A missing/empty settings proto decodes to empty bytes: favouriting
        // then creates a fresh favorite_gifs; unfavouriting is a no-op.
        let encoded = value["settings"].as_str().unwrap_or_default();
        let bytes = if encoded.is_empty() {
            Vec::new()
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| {
                    Error::Other(format!("settings proto was not valid base64: {error}"))
                })?
        };

        let src = if src.is_empty() { url } else { src };
        let updated = if favorite {
            crate::favorites::add_favorite(&bytes, url, src, format, width, height)
        } else {
            crate::favorites::remove_favorite(&bytes, url)
        }
        .ok_or_else(|| {
            Error::Other(
                "could not rewrite the favourites proto safely; not changing settings".to_owned(),
            )
        })?;

        let settings = base64::engine::general_purpose::STANDARD.encode(updated);
        self.patch(
            "/users/@me/settings-proto/2",
            json!({ "settings": settings }),
        )
        .await?;
        Ok(())
    }

    /// Convenience for favouriting a GIF (see [`Self::set_favorite_gif`]).
    pub async fn favorite_gif(
        &self,
        url: &str,
        src: &str,
        format: u32,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.set_favorite_gif(url, src, format, width, height, true)
            .await
    }

    /// Convenience for unfavouriting a GIF (see [`Self::set_favorite_gif`]).
    pub async fn unfavorite_gif(&self, url: &str) -> Result<()> {
        self.set_favorite_gif(url, "", 0, 0, 0, false).await
    }

    /// The first `limit` people who reacted with an emoji: normal
    /// reactions, or super (burst) ones. Pointing at a reaction, the web
    /// client asks for 3 (`MessageReactionsStore.getReactions(…, 3, type)`,
    /// query `limit`, then `type`: 0 normal, 1 burst).
    pub async fn reactors(
        &self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &str,
        limit: u8,
        burst: bool,
    ) -> Result<Vec<User>> {
        let value = self
            .get(&format!(
                "/channels/{channel_id}/messages/{message_id}/reactions/{}?limit={limit}&type={}",
                encode_emoji(emoji),
                u8::from(burst)
            ))
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Edits a message's text. `reply_ping_off` is for a reply that did not
    /// ping its author: the web client then sends `allowed_mentions` again,
    /// so the edit does not ping them either (captures of 2026-12-02).
    pub async fn edit_message(
        &self,
        channel_id: Snowflake,
        message_id: Snowflake,
        content: &str,
        reply_ping_off: bool,
    ) -> Result<Message> {
        let mut body = json!({ "content": content });
        if reply_ping_off {
            body["allowed_mentions"] = self::reply_ping_off();
        }
        let value = self
            .patch(&format!("/channels/{channel_id}/messages/{message_id}"), body)
            .await?;
        Self::parse(value, StatusCode::OK)
    }

    /// Removes a message's embeds (link previews) for everyone: sets its
    /// suppress-embeds flag, keeping the rest of `flags`.
    pub async fn suppress_embeds(&self, channel_id: Snowflake, message_id: Snowflake, flags: u64) -> Result<()> {
        self.patch(
            &format!("/channels/{channel_id}/messages/{message_id}"),
            json!({ "flags": flags | (1 << 2) }),
        )
        .await?;
        Ok(())
    }

    pub async fn delete_message(&self, channel_id: Snowflake, message_id: Snowflake) -> Result<()> {
        self.delete(&format!("/channels/{channel_id}/messages/{message_id}"))
            .await?;
        Ok(())
    }

    /// Sent with no body, as the web client does (captures of 2026-12-02).
    pub async fn send_typing(&self, channel_id: Snowflake) -> Result<()> {
        self.request_json(Method::POST, &format!("/channels/{channel_id}/typing"), None)
            .await?;
        Ok(())
    }

    /// Marks a channel read up to `message_id`, with the body the web client
    /// sends: the previous ack's token and the day the channel was viewed.
    pub async fn ack_message(&self, channel_id: Snowflake, message_id: Snowflake) -> Result<()> {
        let token = self.ack_token.lock().ok().and_then(|token| token.clone());
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let answer = self
            .post(
                &format!("/channels/{channel_id}/messages/{message_id}/ack"),
                json!({ "token": token, "last_viewed": days_since_discord_epoch(now_ms) }),
            )
            .await?;
        if let Ok(mut kept) = self.ack_token.lock() {
            *kept = answer["token"].as_str().map(str::to_owned);
        }
        Ok(())
    }

    // -- reactions -------------------------------------------------------

    /// Adds a reaction. `location` is where it was picked, as the web client
    /// reports it: "Message Inline Button" (an existing reaction clicked) or
    /// "Message Reaction Picker" (captures of 2026-12-02).
    pub async fn add_reaction(
        &self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &str,
        location: &str,
    ) -> Result<()> {
        self.put_empty(&add_reaction_path(channel_id, message_id, emoji, location))
            .await
    }

    /// Takes the account's (normal, not burst) reaction off, as the web
    /// client does: through the type-0 route, saying where (captures of
    /// 2026-12-02).
    pub async fn remove_reaction(
        &self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &str,
        location: &str,
    ) -> Result<()> {
        self.delete(&remove_reaction_path(channel_id, message_id, emoji, location))
            .await?;
        Ok(())
    }

    async fn put_empty(&self, path: &str) -> Result<()> {
        let route = normalise_route("PUT", path);
        self.limiter.acquire(&route).await;
        let response = crate::browser::send(self.request(Method::PUT, path)).await?;
        self.limiter.update(&route, response.headers());
        let status = response.status();
        if response.status().is_success() {
            Ok(())
        } else {
            let bytes = response.bytes().await.unwrap_or_default();
            let parsed = serde_json::from_slice::<ApiErrorBody>(&bytes).ok();
            Err(Error::Api {
                status,
                code: parsed.as_ref().and_then(|body| body.code),
                message: parsed
                    .as_ref()
                    .map(|body| body.message.clone())
                    .unwrap_or_else(|| status.to_string()),
                retry_after: parsed.as_ref().and_then(|body| body.retry_after),
            })
        }
    }

    // -- attachments -----------------------------------------------------

    /// Uploads one file and returns the attachment id/handle the message send
    /// expects. Discord uses a three-step flow: reserve, upload, send.
    pub async fn upload_attachment(
        &self,
        channel_id: Snowflake,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<Value> {
        let size = bytes.len();
        // The web client numbers the files it has picked this session and
        // names their type (empty when the browser does not know it).
        static PICKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let picked = PICKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reserved = self
            .post(
                &format!("/channels/{channel_id}/attachments"),
                json!({
                    "files": [{
                        "filename": filename,
                        "file_size": size,
                        "id": picked.to_string(),
                        "is_clip": false,
                        "original_content_type": content_type(filename),
                    }]
                }),
            )
            .await?;

        let upload = reserved["attachments"]
            .get(0)
            .cloned()
            .ok_or_else(|| Error::Api {
                status: StatusCode::OK,
                code: None,
                message: "attachment reservation returned no attachments".to_owned(),
                retry_after: None,
            })?;

        let upload_url = upload["upload_url"].as_str().ok_or_else(|| Error::Api {
            status: StatusCode::OK,
            code: None,
            message: "attachment reservation has no upload_url".to_owned(),
            retry_after: None,
        })?;

        let response = self
            .http
            .put(upload_url)
            .header("content-type", "application/octet-stream")
            .header("origin", "https://discord.com")
            .header("referer", "https://discord.com/")
            .body(bytes)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Error::Api {
                status: response.status(),
                code: None,
                message: "attachment upload failed".to_owned(),
                retry_after: None,
            });
        }

        Ok(upload)
    }

    /// Sends a voice message: uploads the recording, then posts it with its
    /// length and waveform, as the web client does.
    pub async fn send_voice_message(
        &self,
        channel_id: Snowflake,
        ogg: Vec<u8>,
        duration_secs: f64,
        waveform: &[u8],
        reply_to: Option<Snowflake>,
    ) -> Result<Message> {
        use base64::Engine as _;
        let filename = "voice-message.ogg";
        let upload = self.upload_attachment(channel_id, filename, ogg).await?;
        let attachment = json!({
            "id": "0",
            "filename": filename,
            "uploaded_filename": upload["upload_filename"],
            "duration_secs": (duration_secs * 100.0).round() / 100.0,
            "waveform": base64::engine::general_purpose::STANDARD.encode(waveform),
        });
        self.send(
            channel_id,
            &Outgoing {
                attachments: vec![attachment],
                reply_to,
                voice: true,
                ..Outgoing::default()
            },
        )
        .await
    }

    pub async fn send_message_with_attachments(
        &self,
        channel_id: Snowflake,
        content: &str,
        attachments: Vec<Value>,
        reply_to: Option<Snowflake>,
    ) -> Result<Message> {
        self.send(
            channel_id,
            &Outgoing {
                content: content.to_owned(),
                reply_to,
                attachments,
                ..Outgoing::default()
            },
        )
        .await
    }

    pub fn token(&self) -> &Token {
        &self.token
    }

    #[cfg(test)]
    fn build_request(&self, method: Method, path: &str) -> wreq::Request {
        self.request(method, path).build().expect("request builds")
    }
}

/// The headers the web client's browser sends with every API request (all
/// but `authorization`). `referer` is the page the request comes from.
pub(crate) fn browser_headers(
    request: wreq::RequestBuilder,
    method: &Method,
    referer: &str,
    locale: &str,
) -> wreq::RequestBuilder {
    use kc_core::super_properties as identity;
    // Built for each request: the build number and the window's focus change.
    let super_properties = identity::SuperProperties::new().as_header();
    let mut request = request
        .orig_headers(crate::browser::fetch_order())
        .header("user-agent", identity::user_agent())
        .header("accept", "*/*")
        .header("accept-language", crate::browser::ACCEPT_LANGUAGE)
        .header("priority", "u=1, i")
        .header("referer", referer)
        .header("sec-ch-ua", identity::sec_ch_ua())
        .header("sec-ch-ua-mobile", "?0")
        .header("sec-ch-ua-platform", "\"Windows\"")
        .header("sec-fetch-dest", "empty")
        .header("sec-fetch-mode", "cors")
        .header("sec-fetch-site", "same-origin")
        .header("x-discord-locale", locale)
        .header("x-discord-timezone", kc_core::page::timezone())
        .header("x-super-properties", super_properties)
        .header("x-debug-options", "bugReporterEnabled");
    // Chrome sends `origin` with every same-origin request but a GET or HEAD.
    if *method != Method::GET && *method != Method::HEAD {
        request = request.header("origin", "https://discord.com");
    }
    match identity::installation_id() {
        Some(id) => request.header("x-installation-id", id),
        None => request,
    }
}

impl HttpClient {
    /// Sends one request of each shape Kubecord makes (to a path that
    /// doesn't exist, so nothing happens), for comparing the headers on the
    /// wire with Chrome's (`kc-probe wire-probe`, `tools/wirecheck`).
    #[doc(hidden)]
    pub async fn wire_probe(&self) {
        let ctx = json!({"location": "Add Friend"});
        let base = "/kubecord-probe";
        let cases: [(&str, Method, Option<Value>, Option<&Value>, Option<&str>); 9] = [
            ("get-std", Method::GET, None, None, None),
            ("post-json", Method::POST, Some(json!({})), None, None),
            ("post-json-ctx", Method::POST, Some(json!({})), Some(&ctx), None),
            ("patch-json", Method::PATCH, Some(json!({})), None, None),
            ("put-nobody", Method::PUT, None, None, None),
            ("put-json", Method::PUT, Some(json!({})), None, None),
            ("delete", Method::DELETE, None, None, None),
            ("post-nobody", Method::POST, None, None, None),
            ("audit", Method::PUT, Some(json!({})), None, Some("test")),
        ];
        for (name, method, body, context, reason) in cases {
            let path = format!("{base}/{name}");
            let result = self
                .send_with_retries(method, &path, body.as_ref(), context, None, reason)
                .await;
            println!("{name}: {}", if result.is_ok() { "ok".into() } else { format!("{:?}", result.err().map(|e| e.to_string())) });
        }
    }

    /// Asks for the account's experiment assignments, as the web client does
    /// on load, and keeps the installation id Discord hands out with them.
    pub async fn fetch_installation_id(&self) {
        match self.get("/apex/experiments?surface=2").await {
            Ok(body) => {
                if let Some(id) = body["installation"].as_str()
                    && kc_core::super_properties::set_installation_id(id)
                {
                    tracing::info!("Discord gave this install its installation id");
                }
            }
            Err(error) => tracing::debug!(%error, "could not read the experiment assignments"),
        }
    }
}

/// The wait a 429 asks for (the body's precise `retry_after`, else the
/// header's, else a second) and its body, which names the cause (slowmode's
/// code 20016, for instance).
async fn parse_retry_after(
    headers: &HeaderMap,
    response: wreq::Response,
) -> (f64, Option<ApiErrorBody>) {
    let from_header = headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<f64>().ok());
    let body = response.json::<ApiErrorBody>().await.ok();
    let wait = body
        .as_ref()
        .and_then(|body| body.retry_after)
        .or(from_header)
        .unwrap_or(1.0);
    (wait, body)
}

/// Discord's snowflake epoch is 1420070400000 ms; a locally unique nonce only
/// needs to be recent and unique, so reuse it with a counter.
/// Percent-encodes a query-string value.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn base64_json(value: &Value) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(value.to_string())
}

/// A message nonce as the web client makes it: the snowflake for now
/// (milliseconds since Discord's epoch, shifted 22 bits). Two in the same
/// millisecond would clash, so a later one moves on a millisecond.
fn nonce() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
        .saturating_sub(DISCORD_EPOCH_MS);
    let millis = LAST
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(now.max(last + 1)))
        .map_or(now, |last| now.max(last + 1));
    millis << 22
}

/// The MIME type a browser gives a file, from its extension; empty when it
/// does not know it (as the web client then sends).
pub fn content_type(filename: &str) -> &'static str {
    let extension = filename.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        _ => "",
    }
}

/// An emoji in a reaction path, percent-encoded as the web client sends it:
/// `name%3Aid` for a custom emoji, encoded UTF-8 for a standard one
/// (captures of 2026-12-02).
fn encode_emoji(emoji: &str) -> String {
    percent_encode(emoji)
}

/// Adding a reaction: `@me` encoded, where it was picked, `type=0` (a
/// normal reaction), as the web client sends it (captures of 2026-12-02).
fn add_reaction_path(channel_id: Snowflake, message_id: Snowflake, emoji: &str, location: &str) -> String {
    format!(
        "/channels/{channel_id}/messages/{message_id}/reactions/{}/%40me?location={}&type=0",
        encode_emoji(emoji),
        percent_encode(location),
    )
}

/// Removing one: the type (0) in the path, then `@me` encoded, where it was
/// clicked and `burst=false` (captures of 2026-12-02).
fn remove_reaction_path(channel_id: Snowflake, message_id: Snowflake, emoji: &str, location: &str) -> String {
    format!(
        "/channels/{channel_id}/messages/{message_id}/reactions/{}/0/%40me?location={}&burst=false",
        encode_emoji(emoji),
        percent_encode(location),
    )
}

/// One change to a guild member (`PATCH /guilds/{guild}/members/{user}`).
#[derive(Clone, Debug, PartialEq)]
pub enum MemberEdit {
    /// `None` clears the nickname.
    Nick(Option<String>),
    /// Replaces the member's whole role list.
    Roles(Vec<Snowflake>),
    /// Times out until this ISO 8601 moment; `None` removes the timeout.
    Timeout(Option<String>),
    /// Moves to a voice channel; `None` disconnects.
    Move(Option<Snowflake>),
    Mute(bool),
    Deafen(bool),
}

impl MemberEdit {
    pub fn body(&self) -> Value {
        match self {
            Self::Nick(nick) => json!({ "nick": nick.as_deref().unwrap_or("") }),
            Self::Roles(roles) => {
                json!({ "roles": roles.iter().map(ToString::to_string).collect::<Vec<_>>() })
            }
            Self::Timeout(until) => json!({ "communication_disabled_until": until }),
            Self::Move(channel) => json!({ "channel_id": channel.map(|id| id.to_string()) }),
            Self::Mute(mute) => json!({ "mute": mute }),
            Self::Deafen(deaf) => json!({ "deaf": deaf }),
        }
    }
}

/// One change to an avatar field (`/users/@me` or a server profile).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum AvatarEdit {
    /// Leave the avatar as it is (field omitted).
    #[default]
    Keep,
    /// Remove the avatar (field sent as `null`).
    Remove,
    /// Replace the avatar with these image bytes (sent as a `data:` URI).
    Set(Vec<u8>),
}

impl AvatarEdit {
    /// The field value, if the edit changes it: `Some(Value::Null)` to
    /// clear, `Some(data uri)` to set, `None` to leave it out.
    fn value(&self) -> Option<Value> {
        match self {
            Self::Keep => None,
            Self::Remove => Some(Value::Null),
            Self::Set(bytes) => Some(json!(image_data_uri(bytes))),
        }
    }
}

/// Where a profile is opened from, which decides how the web client asks
/// for it (`GET /users/{id}/profile?...`, captures `01-login-cold`,
/// `03-navigation`, `05-commands`, `08-profile-settings`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    /// Someone's popout from the member list or chat: `type=popout` with
    /// their mutual servers and friends (a bot has no mutual friends), in
    /// the server it was opened in.
    Popout { guild: Option<Snowflake>, bot: bool },
    /// The account's own popout from the member list or chat: no mutuals.
    SelfPopout { guild: Option<Snowflake> },
    /// The account's own profile from the user bar (`type=account_popout`).
    AccountPopout,
    /// A one-to-one DM's side panel (`type=sidebar`, with mutuals).
    Sidebar,
    /// Opening a one-to-one DM: no `type`, no mutuals.
    DmOpen,
}

impl ProfileKind {
    /// The query string, in the web client's order.
    pub fn query(self) -> String {
        let flags = |guilds: bool, friends: bool| {
            format!(
                "with_mutual_guilds={guilds}&with_mutual_friends={friends}&with_mutual_friends_count=false"
            )
        };
        let in_guild = |guild: Option<Snowflake>| {
            guild.map(|guild| format!("&guild_id={guild}")).unwrap_or_default()
        };
        match self {
            Self::Popout { guild, bot } => {
                format!("type=popout&{}{}", flags(true, !bot), in_guild(guild))
            }
            Self::SelfPopout { guild } => {
                format!("type=popout&{}{}", flags(false, false), in_guild(guild))
            }
            Self::AccountPopout => format!("type=account_popout&{}", flags(false, false)),
            Self::Sidebar => format!("type=sidebar&{}", flags(true, true)),
            Self::DmOpen => flags(false, false),
        }
    }

    /// The server the profile is asked for in.
    pub fn guild(self) -> Option<Snowflake> {
        match self {
            Self::Popout { guild, .. } | Self::SelfPopout { guild } => guild,
            _ => None,
        }
    }

    /// Whether the answer is what a profile popout shows again: not the
    /// bare one asked for when a DM opens.
    fn kept(self) -> bool {
        self != Self::DmOpen
    }
}

/// Fields to set on the per-server profile
/// (`PATCH /guilds/{guild}/profile/@me`). `None`/`Keep` leaves a field
/// untouched; empty `nick`/`bio`/`pronouns` strings clear those fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerProfileEdit {
    pub nick: Option<String>,
    pub bio: Option<String>,
    pub pronouns: Option<String>,
    pub avatar: AvatarEdit,
}

impl ServerProfileEdit {
    pub fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(nick) = &self.nick {
            body.insert("nick".into(), json!(nick));
        }
        if let Some(bio) = &self.bio {
            body.insert("bio".into(), json!(bio));
        }
        if let Some(pronouns) = &self.pronouns {
            body.insert("pronouns".into(), json!(pronouns));
        }
        if let Some(avatar) = self.avatar.value() {
            body.insert("avatar".into(), avatar);
        }
        Value::Object(body)
    }

    /// Whether anything would actually be sent.
    pub fn is_empty(&self) -> bool {
        self.nick.is_none()
            && self.bio.is_none()
            && self.pronouns.is_none()
            && self.avatar == AvatarEdit::Keep
    }
}

/// The `PATCH /users/@me` body for an avatar change: the image as a `data:`
/// URI, or `null` to remove it.
fn avatar_body(image: Option<&[u8]>) -> Value {
    match image {
        Some(bytes) => json!({ "avatar": image_data_uri(bytes) }),
        None => json!({ "avatar": null }),
    }
}

/// Fields to set on a role; `None` leaves a field alone.
/// Turning Community on or off, as the web client's Enable Community does
/// it: one change to the server with its features and what Community
/// requires (a verification level of at least Low, media scanned for
/// everyone, a rules channel and a channel for Discord's notices).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommunityChange {
    pub enable: bool,
    /// The server's features now.
    pub features: Vec<String>,
    pub verification_level: u8,
    /// `None`: Discord makes a new one.
    pub rules_channel: Option<Snowflake>,
    pub updates_channel: Option<Snowflake>,
    /// New members get notified of mentions only (Discord recommends it).
    pub mentions_only: bool,
}

impl CommunityChange {
    pub fn body(&self) -> Value {
        let mut features: Vec<String> = self
            .features
            .iter()
            // Discovery needs Community; it goes when Community does.
            .filter(|feature| self.enable || !matches!(feature.as_str(), "COMMUNITY" | "DISCOVERABLE"))
            .cloned()
            .collect();
        if !self.enable {
            return json!({ "features": features });
        }
        if !features.iter().any(|feature| feature == "COMMUNITY") {
            features.push("COMMUNITY".to_owned());
        }
        // "1" has Discord make a new #rules or #moderator-only channel.
        let channel = |id: Option<Snowflake>| id.map_or_else(|| "1".to_owned(), |id| id.to_string());
        let mut body = json!({
            "features": features,
            "verification_level": self.verification_level.max(1),
            "explicit_content_filter": 2,
            "rules_channel_id": channel(self.rules_channel),
            "public_updates_channel_id": channel(self.updates_channel),
        });
        if self.mentions_only {
            body["default_message_notifications"] = json!(1);
        }
        body
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoleEdit {
    pub name: Option<String>,
    /// RGB; 0 is no colour.
    pub color: Option<u32>,
    pub hoist: Option<bool>,
    pub mentionable: Option<bool>,
    pub permissions: Option<u64>,
}

impl RoleEdit {
    /// A new role's body as the web client's "Create Role" sends it
    /// (captures of 2026-12-02): "new role", no colour, no permissions,
    /// unless this edit says otherwise.
    pub fn create_body(&self) -> Value {
        let color = self.color.unwrap_or(0);
        json!({
            "name": self.name.as_deref().unwrap_or("new role"),
            "color": color,
            "colors": { "primary_color": color, "secondary_color": null, "tertiary_color": null },
            // A bit field wider than JSON numbers: Discord takes a string.
            "permissions": self.permissions.unwrap_or(0).to_string(),
        })
    }

    /// `role` with this edit's changes made. A new colour is a solid one:
    /// it replaces any gradient.
    pub fn apply(&self, role: &kc_state::Role) -> kc_state::Role {
        let mut role = role.clone();
        if let Some(name) = &self.name {
            role.name = name.clone();
        }
        if let Some(color) = self.color {
            role.color = color;
            role.colors = Some(kc_state::guild::RoleColors {
                primary_color: color,
                secondary_color: None,
                tertiary_color: None,
            });
        }
        if let Some(hoist) = self.hoist {
            role.hoist = hoist;
        }
        if let Some(mentionable) = self.mentionable {
            role.mentionable = mentionable;
        }
        if let Some(permissions) = self.permissions {
            role.permissions = permissions;
        }
        role
    }
}

/// A role edit's body: the web client sends the whole role on save, in this
/// order (captures of 2026-12-02).
pub fn role_body(role: &kc_state::Role) -> Value {
    let colors = role.colors.clone().unwrap_or(kc_state::guild::RoleColors {
        primary_color: role.color,
        secondary_color: None,
        tertiary_color: None,
    });
    json!({
        "name": role.name,
        "permissions": role.permissions.to_string(),
        "color": role.color,
        "colors": {
            "primary_color": colors.primary_color,
            "secondary_color": colors.secondary_color,
            "tertiary_color": colors.tertiary_color,
        },
        "hoist": role.hoist,
        "mentionable": role.mentionable,
        "icon": role.icon,
        "unicode_emoji": role.unicode_emoji,
    })
}

/// Fields to set on a guild channel; `None` leaves a field alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelEdit {
    pub name: Option<String>,
    /// Empty clears the topic.
    pub topic: Option<String>,
    /// Slowmode in seconds (0 to 21600).
    pub rate_limit_per_user: Option<u32>,
    pub nsfw: Option<bool>,
    pub bitrate: Option<u32>,
    /// 0 is no limit.
    pub user_limit: Option<u32>,
}

impl ChannelEdit {
    pub fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".into(), json!(name));
        }
        if let Some(topic) = &self.topic {
            body.insert("topic".into(), json!(topic));
        }
        if let Some(seconds) = self.rate_limit_per_user {
            body.insert("rate_limit_per_user".into(), json!(seconds));
        }
        if let Some(nsfw) = self.nsfw {
            body.insert("nsfw".into(), json!(nsfw));
        }
        if let Some(bitrate) = self.bitrate {
            body.insert("bitrate".into(), json!(bitrate));
        }
        if let Some(limit) = self.user_limit {
            body.insert("user_limit".into(), json!(limit));
        }
        Value::Object(body)
    }
}

/// One place the account is logged in (`GET /auth/sessions`).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct AuthSession {
    /// What `logout_auth_sessions` takes, and what READY's
    /// `auth_session_id_hash` names for this connection's own session.
    pub id_hash: String,
    /// ISO 8601, rounded by Discord.
    #[serde(default)]
    pub approx_last_used_time: Option<String>,
    #[serde(default)]
    pub client_info: AuthClientInfo,
}

/// The device of an [`AuthSession`], as far as Discord knows it.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct AuthClientInfo {
    #[serde(default)]
    pub os: Option<String>,
    /// The browser or app (`Chrome`, `Discord Client`, `Discord Android`).
    #[serde(default)]
    pub platform: Option<String>,
    /// Roughly where, from the address it last used (`City, Region, Country`).
    #[serde(default)]
    pub location: Option<String>,
}

/// The sessions out of `GET /auth/sessions`'s answer.
pub fn auth_sessions_from(answer: Value) -> Vec<AuthSession> {
    answer["user_sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|session| serde_json::from_value(session.clone()).ok())
        .collect()
}

/// A ban: who, and the reason given.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Ban {
    pub user: User,
    #[serde(default)]
    pub reason: Option<String>,
}

/// A server's settings read as a Server Settings page opens (see
/// [`HttpClient::server_settings_read`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsRead {
    NewMemberWelcome,
    Templates,
    Integrations,
    RoleMemberCounts,
    Emojis,
    Stickers,
}

/// Where an invite is accepted from, which the web client reports with it.
#[derive(Clone, Copy, Debug)]
pub enum InviteFrom<'a> {
    /// The "Join a Server" dialog (a pasted code), with the invite as looked
    /// up first.
    Dialog(Option<&'a Invite>),
    /// The Join button on an invite card under a message: the chat it is in
    /// (`guild_id` is `None` in a DM) and the message.
    Embed {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
        channel_type: u8,
        message_id: Snowflake,
    },
}

/// The body and `X-Context-Properties` of accepting an invite. From an
/// invite card the web client names the card's instance
/// (`"<message id>:<code>"`) in both, and sends the chat's guild as null in
/// a DM rather than leaving it out (captures of 2026-12-02).
fn accept_invite_body(code: &str, session_id: Option<&str>, from: InviteFrom<'_>) -> (Value, Value) {
    let mut body = match session_id {
        Some(session_id) => json!({ "session_id": session_id }),
        None => json!({}),
    };
    match from {
        InviteFrom::Dialog(invite) => {
            // The invite's instance id when the resolved invite has one.
            if let Some(instance) = invite.and_then(|invite| invite.invite_instance_id.as_deref()) {
                body["invite_instance_id"] = json!(instance);
            }
            let mut context = json!({ "location": "Join Guild" });
            if let Some(invite) = invite {
                if let Some(guild) = &invite.guild {
                    context["location_guild_id"] = json!(guild.id.to_string());
                }
                if let Some(channel) = &invite.channel {
                    context["location_channel_id"] = json!(channel.id.to_string());
                    context["location_channel_type"] = json!(channel.kind);
                }
            }
            (body, context)
        }
        InviteFrom::Embed { guild_id, channel_id, channel_type, message_id } => {
            let instance = format!("{message_id}:{code}");
            body["invite_instance_id"] = json!(instance);
            let context = json!({
                "location": "Invite Button Embed",
                "location_guild_id": guild_id.map(|guild| guild.to_string()),
                "location_channel_id": channel_id.to_string(),
                "location_channel_type": channel_type,
                "location_message_id": message_id.to_string(),
                "invite_instance_id": instance,
            });
            (body, context)
        }
    }
}

/// An invite of a guild, as `GET /guilds/{guild}/invites` lists it.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Invite {
    pub code: String,
    /// Sent back when accepting, as the web client does.
    #[serde(default)]
    pub invite_instance_id: Option<String>,
    #[serde(default)]
    pub inviter: Option<User>,
    /// The server the invite leads to (present when resolving an invite).
    #[serde(default)]
    pub guild: Option<InviteGuild>,
    /// Approximate total members / online members, with `with_counts=true`.
    #[serde(default)]
    pub approximate_member_count: u32,
    #[serde(default)]
    pub approximate_presence_count: u32,
    #[serde(default)]
    pub channel: Option<InviteChannel>,
    #[serde(default)]
    pub uses: u32,
    /// 0 is unlimited.
    #[serde(default)]
    pub max_uses: u32,
    /// Seconds from creation; 0 never expires.
    #[serde(default)]
    pub max_age: u32,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct InviteChannel {
    pub id: Snowflake,
    #[serde(default)]
    pub name: Option<String>,
    /// The channel's type (0 for a text channel).
    #[serde(rename = "type", default)]
    pub kind: u8,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct InviteGuild {
    pub id: Snowflake,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

/// The body that opens a DM (one recipient) or a group DM (several).
/// The body of a profile change: only the fields given, or `None` when
/// there are none.
fn profile_body(bio: Option<&str>, pronouns: Option<&str>) -> Option<Value> {
    let mut body = serde_json::Map::new();
    if let Some(bio) = bio {
        body.insert("bio".into(), json!(bio));
    }
    if let Some(pronouns) = pronouns {
        body.insert("pronouns".into(), json!(pronouns));
    }
    (!body.is_empty()).then_some(Value::Object(body))
}

/// The body of a friend request or an acceptance. The web client's
/// `addRelationship` sends `{type, from_friend_suggestion,
/// confirm_stranger_request, ...}` with the unset ones left out: accepting
/// from the Friends tab sends `{"confirm_stranger_request": false}`, a
/// request from a context menu `{}` (capture `09-relationships`).
fn accept_friend_body(location: &str) -> Value {
    if location == "Friends" {
        json!({ "confirm_stranger_request": false })
    } else {
        json!({})
    }
}

/// The body of a status change: the `StatusSettings` alone, as a settings
/// proto.
fn status_settings_body(settings: &kc_state::settings_proto::StatusSettings) -> Value {
    json!({ "settings": settings.to_settings_base64() })
}

fn recipients_body(recipients: &[Snowflake]) -> Value {
    let ids: Vec<String> = recipients.iter().map(ToString::to_string).collect();
    json!({ "recipients": ids })
}

fn ring_person_body(user_id: Snowflake) -> Value {
    json!({ "recipients": [user_id.to_string()], "analytics_location": "user_context_menu" })
}

fn group_name_body(name: &str) -> Value {
    let name = name.trim();
    json!({ "name": (!name.is_empty()).then_some(name) })
}

/// The `allowed_mentions` of a reply that does not ping its author: everyone
/// else mentioned still is. The web client sends it only with the ping off
/// (captures of 2026-12-02).
fn reply_ping_off() -> Value {
    json!({ "parse": ["users", "roles", "everyone"], "replied_user": false })
}

/// A message's body as the web client sends it (captures of 2026-12-02):
/// A greet's body, as the web client's `sendGreetMessage` builds it:
/// `sticker_ids`, then the reply's `message_reference` (`guild_id` - the
/// channel's server, left out in a DM - `channel_id`, `message_id`). Its
/// `allowed_mentions` is unset for a greet, which pings, so it is left out.
fn greet_body(
    channel_id: Snowflake,
    sticker_id: Snowflake,
    reply_to: Option<(Option<Snowflake>, Snowflake)>,
) -> Value {
    let mut body = json!({ "sticker_ids": [sticker_id] });
    if let Some((guild_id, message_id)) = reply_to {
        let mut reference = json!({});
        if let Some(guild_id) = guild_id {
            reference["guild_id"] = json!(guild_id);
        }
        reference["channel_id"] = json!(channel_id);
        reference["message_id"] = json!(message_id);
        body["message_reference"] = reference;
    }
    body
}

/// `mobile_network_type, content, nonce, tts`, then a reply's reference
/// (`guild_id` only in a server) and, when the reply does not ping,
/// `allowed_mentions`, then `flags`; attachments, stickers and a poll come
/// after `flags`.
fn message_body(channel_id: Snowflake, message: &Outgoing, nonce: &str) -> Value {
    let mut body = json!({
        "mobile_network_type": "unknown",
        "content": message.content,
        "nonce": nonce,
        "tts": false,
    });
    if let Some((guild_id, source_channel, message_id)) = message.forward {
        let mut reference = json!({});
        if let Some(guild_id) = guild_id {
            reference["guild_id"] = json!(guild_id);
        }
        reference["channel_id"] = json!(source_channel);
        reference["message_id"] = json!(message_id);
        reference["type"] = json!(1);
        body["message_reference"] = reference;
    } else if let Some(reply_to) = message.reply_to {
        let mut reference = json!({});
        if let Some(guild_id) = message.guild_id {
            reference["guild_id"] = json!(guild_id);
        }
        reference["channel_id"] = json!(channel_id);
        reference["message_id"] = json!(reply_to);
        body["message_reference"] = reference;
        if !message.mention_reply {
            body["allowed_mentions"] = reply_ping_off();
        }
    }
    body["flags"] =
        json!(if message.silent { 1 << 12 } else { 0 } | if message.voice { 1 << 13 } else { 0 });
    if !message.attachments.is_empty() {
        body["attachments"] = Value::Array(message.attachments.clone());
    }
    if !message.sticker_ids.is_empty() {
        body["sticker_ids"] = json!(message.sticker_ids);
    }
    if let Some(poll) = &message.poll {
        body["poll"] = poll.clone();
    }
    body
}

/// A new soundboard sound's body. The web client leaves out an emoji it
/// does not have (no `emoji_id` for a standard emoji; captures of
/// 2026-12-02).
fn soundboard_sound_body(name: &str, sound: &str, volume: f64, emoji_name: Option<&str>) -> Value {
    let mut body = json!({ "name": name, "sound": sound, "volume": volume });
    if let Some(emoji) = emoji_name {
        body["emoji_name"] = json!(emoji);
    }
    body
}

/// The MD5 of `data` in lowercase hex, for `x-discord-original-md5` (a
/// checksum Discord asks for, not a security measure, so a small local
/// implementation of RFC 1321 rather than another dependency).
fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for chunk in message.chunks_exact(64) {
        let words: Vec<u32> = chunk
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(words[g])
                .rotate_left(S[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    state
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The body that renames a server through its profile, in the web client's
/// order (captures of 2026-12-02), the rest filled from the profile as read.
/// The web client sent `icon` and `custom_banner` as null for a server that
/// had neither; whether null would clear a set one is not known, so for a
/// server that has one they are left out (unchanged) instead.
fn guild_profile_body(profile: &Value, name: &str, description: &str) -> Value {
    let or = |value: &Value, fallback: Value| if value.is_null() { fallback } else { value.clone() };
    let mut body = json!({ "name": name, "description": description });
    if profile["icon_hash"].is_null() {
        body["icon"] = Value::Null;
    }
    if profile["custom_banner_hash"].is_null() {
        body["custom_banner"] = Value::Null;
    }
    body["visibility"] = or(&profile["visibility"], json!(2));
    body["brand_color_primary"] = profile["brand_color_primary"].clone();
    body["traits"] = or(&profile["traits"], json!([]));
    body["game_application_ids"] = or(&profile["game_application_ids"], json!([]));
    body
}

/// A page of messages. One this client cannot read keeps its place, with
/// what can be read of it: failing the whole page would end the scroll
/// there, and leaving it out would make the page look like the last.
fn parse_page(value: Value) -> Result<Vec<Message>> {
    let entries: Vec<Value> = HttpClient::parse(value, StatusCode::OK)?;
    entries
        .into_iter()
        .map(|entry| Message::read(&entry).map_err(|source| Error::Decode { status: StatusCode::OK, source }))
        .collect()
}

/// A page of a channel's history: `?limit=N` for the newest, and
/// `?before=X&limit=N` (in that order) for older ones, as the web client
/// asks (captures of 2026-12-02).
fn history_path(channel_id: Snowflake, limit: u8, before: Option<Snowflake>) -> String {
    let limit = limit.clamp(1, 100);
    match before {
        Some(before) => format!("/channels/{channel_id}/messages?before={before}&limit={limit}"),
        None => format!("/channels/{channel_id}/messages?limit={limit}"),
    }
}

/// A kick's path: the reason (trimmed, at most 512 characters) rides in
/// the query, `reason=` when there is none (captures of 2026-12-02).
fn kick_path(guild_id: Snowflake, user_id: Snowflake, reason: Option<&str>) -> String {
    let reason: String = reason.unwrap_or_default().trim().chars().take(512).collect();
    format!("/guilds/{guild_id}/members/{user_id}?reason={}", percent_encode(&reason))
}

/// A new channel's body as the web client sends it (captures of
/// 2026-12-02); `parent_id` is null for one outside any category.
fn create_channel_body(name: &str, kind: u8, parent_id: Option<Snowflake>) -> Value {
    json!({
        "type": kind,
        "name": name,
        "permission_overwrites": [],
        "parent_id": parent_id.map(|parent| parent.to_string()),
    })
}

/// A server invite's body as the web client's invite dialog sends it
/// (captures of 2026-12-02): `validate` is the code it made last time for
/// this channel (Discord hands that one back while it is still good), or
/// null the first time.
fn invite_body(validate: Option<&str>, max_age: u32, max_uses: u32) -> Value {
    json!({
        "validate": validate,
        "max_age": max_age,
        "max_uses": max_uses,
        "target_type": null,
        "temporary": false,
        "flags": 0,
    })
}

fn ban_body(delete_message_seconds: u32) -> Value {
    json!({ "delete_message_seconds": delete_message_seconds.min(604_800) })
}

/// One channel's place after a drag in the channel list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelMove {
    pub id: Snowflake,
    pub position: i32,
    /// The new category, when it changes (`Some(None)`: none).
    pub parent: Option<Option<Snowflake>>,
}

/// A channel keeps its own permissions when it changes category
/// (`lock_permissions: false`), as the web client sends it.
fn channel_moves_body(moves: &[ChannelMove]) -> Value {
    Value::Array(
        moves
            .iter()
            .map(|entry| {
                let mut item = json!({ "id": entry.id.to_string(), "position": entry.position });
                if let Some(parent) = entry.parent {
                    item["parent_id"] = parent.map_or(Value::Null, |id| Value::String(id.to_string()));
                    item["lock_permissions"] = Value::Bool(false);
                }
                item
            })
            .collect(),
    )
}

fn positions_body(positions: &[(Snowflake, i32)]) -> Value {
    Value::Array(
        positions
            .iter()
            .map(|(id, position)| json!({ "id": id.to_string(), "position": position }))
            .collect(),
    )
}

/// A permission overwrite as the web client sends it, naming its target
/// first (captures of 2026-12-02).
fn overwrite_body(target: Snowflake, kind: u8, allow: u64, deny: u64) -> Value {
    json!({
        "id": target.to_string(),
        "type": kind,
        "allow": allow.to_string(),
        "deny": deny.to_string(),
    })
}

/// The `X-Audit-Log-Reason` value: percent-encoded UTF-8, at most 512
/// characters of reason. Blank reasons send no header.
fn audit_log_reason(reason: &str) -> Option<String> {
    let reason = reason.trim();
    if reason.is_empty() {
        return None;
    }
    let reason: String = reason.chars().take(512).collect();
    Some(percent_encode(&reason))
}

/// A `data:` URI for an image upload (guild icons).
pub fn image_data_uri(bytes: &[u8]) -> String {
    use base64::Engine;
    let mime = match bytes {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xFF, 0xD8, ..] => "image/jpeg",
        [b'G', b'I', b'F', ..] => "image/gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        _ => "image/png",
    };
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// A solved captcha: the widget's response token, and the request token
/// from the challenge.
#[derive(Clone, Debug)]
pub struct CaptchaAnswer {
    pub key: String,
    pub rqtoken: Option<String>,
}

/// The error for a failed response. A captcha challenge has its own shape
/// (no `message` or `code`); other unexpected bodies are kept in the message
/// rather than dropped.
fn error_from_body(status: StatusCode, bytes: &[u8]) -> Error {
    let value = serde_json::from_slice::<Value>(bytes).ok();
    if let Some(value) = &value
        && value.get("captcha_key").is_some()
    {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        return Error::Captcha {
            service: text("captcha_service").unwrap_or_else(|| "hcaptcha".to_owned()),
            sitekey: text("captcha_sitekey").unwrap_or_default(),
            rqdata: text("captcha_rqdata"),
            rqtoken: text("captcha_rqtoken"),
        };
    }
    if let Some(value) = &value
        && value["code"].as_i64() == Some(60003)
        && let Some(ticket) = value.pointer("/mfa/ticket").and_then(Value::as_str)
    {
        return Error::Mfa {
            ticket: ticket.to_owned(),
            methods: value
                .pointer("/mfa/methods")
                .and_then(Value::as_array)
                .map(|methods| methods.iter().filter_map(|method| method["type"].as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
        };
    }
    let detail = value
        .as_ref()
        .and_then(|value| value.get("errors"))
        .and_then(|errors| first_form_error(errors, ""));
    let parsed = value.and_then(|value| serde_json::from_value::<ApiErrorBody>(value).ok());
    let message = parsed
        .as_ref()
        .map(|body| match &detail {
            Some(detail) => format!("{} ({detail})", body.message),
            None => body.message.clone(),
        })
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| {
            let body = String::from_utf8_lossy(bytes);
            let body: String = body.trim().chars().take(200).collect();
            if body.is_empty() {
                status.to_string()
            } else {
                format!("{status}: {body}")
            }
        });
    Error::Api {
        status,
        code: parsed.as_ref().and_then(|body| body.code),
        message,
        retry_after: parsed.as_ref().and_then(|body| body.retry_after),
    }
}

/// The first field error of a 50035 "Invalid Form Body", as
/// `field.path: message`.
fn first_form_error(errors: &Value, path: &str) -> Option<String> {
    let object = errors.as_object()?;
    if let Some(message) = object
        .get("_errors")
        .and_then(|list| list.get(0))
        .and_then(|error| error["message"].as_str())
    {
        return Some(if path.is_empty() {
            message.to_owned()
        } else {
            format!("{path}: {message}")
        });
    }
    object.iter().find_map(|(key, value)| {
        let path = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        first_form_error(value, &path)
    })
}

/// `/users/@me/guilds/{guild}/settings`, with `@me` for DMs.
pub fn user_guild_settings_path(guild_id: Option<Snowflake>) -> String {
    match guild_id {
        Some(_) => "/users/@me/guilds/settings".to_owned(),
        None => "/users/@me/guilds/@me/settings".to_owned(),
    }
}

/// The bulk route's body for one guild's change.
fn bulk_guild_settings_body(guild_id: Snowflake, payload: Value) -> Value {
    let mut guilds = serde_json::Map::new();
    guilds.insert(guild_id.to_string(), payload);
    json!({ "guilds": guilds })
}

/// The guild's settings out of the bulk route's list.
fn guild_settings_from_bulk(answer: Value, guild_id: Snowflake) -> Value {
    match answer {
        Value::Array(list) => {
            let wanted = guild_id.to_string();
            let mut list = list.into_iter();
            let mut first = None;
            for settings in list.by_ref() {
                if settings["guild_id"].as_str() == Some(wanted.as_str()) {
                    return settings;
                }
                first.get_or_insert(settings);
            }
            first.unwrap_or(Value::Null)
        }
        other => other,
    }
}

/// Mutes or unmutes a whole guild until it is turned back on.
pub fn guild_mute_payload(muted: bool) -> Value {
    if muted {
        json!({"muted": true, "mute_config": {"selected_time_window": -1, "end_time": null}})
    } else {
        json!({"muted": false})
    }
}

/// How long the web client offers to mute for, in seconds; -1 is until it is
/// turned back on.
pub const MUTE_TIMES: [i64; 6] = [900, 3600, 3 * 3600, 8 * 3600, 24 * 3600, -1];

/// Mutes for `seconds` from `now_ms` on (negative: until it is turned back
/// on), as the web client's mute menu does: the window, and when it ends.
pub fn mute_for_payload(seconds: i64, now_ms: u64) -> Value {
    if seconds <= 0 {
        return guild_mute_payload(true);
    }
    let end = now_ms + seconds.unsigned_abs() * 1000;
    let end = format!("{}.{:03}Z", kc_state::time::millis_to_iso(end), end % 1000);
    json!({"muted": true, "mute_config": {"selected_time_window": seconds, "end_time": end}})
}

/// A channel's notification level (0 all, 1 mentions, 2 nothing, 3 the
/// server's): the web client sends the level alone in the channel's
/// override (capture `08-profile-settings`).
pub fn channel_level_payload(channel_id: Snowflake, level: u8) -> Value {
    channel_override(channel_id, json!({"message_notifications": level}))
}

/// Mutes a channel until it is turned back on, or unmutes it: the same
/// shape as a guild's mute, inside the channel's override.
pub fn channel_mute_payload(channel_id: Snowflake, muted: bool) -> Value {
    channel_override(channel_id, guild_mute_payload(muted))
}

pub fn channel_override(channel_id: Snowflake, entry: Value) -> Value {
    let mut overrides = serde_json::Map::new();
    overrides.insert(channel_id.to_string(), entry);
    json!({"channel_overrides": overrides})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_sessions_are_read_from_their_list() {
        let sessions = auth_sessions_from(json!({"user_sessions": [
            {"id_hash": "abc", "approx_last_used_time": "2026-12-01T10:00:00+00:00",
             "client_info": {"os": "Linux", "platform": "Chrome", "location": "Berlin, Germany"}},
            {"id_hash": "def", "client_info": {}},
            {"no_hash": true}
        ]}));
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].client_info.platform.as_deref(), Some("Chrome"));
        assert_eq!(sessions[1].client_info.os, None);
    }

    #[test]
    fn nonces_are_snowflakes_for_now_and_never_repeat() {
        let first = nonce();
        let second = nonce();
        assert!(second > first);
        // A snowflake's low 22 bits are zero, as the web client's are.
        assert_eq!(first & ((1 << 22) - 1), 0);
        let millis = (first >> 22) + 1_420_070_400_000;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert!(now.abs_diff(millis) < 5_000);
        assert_eq!(first.to_string().len(), 19);
    }

    #[test]
    fn a_two_factor_prompt_becomes_an_mfa_error() {
        let body = br#"{"message": "Two factor is required for this operation", "code": 60003,
            "mfa": {"ticket": "abc", "methods": [{"type": "totp", "backup_codes_allowed": true}, {"type": "password"}]}}"#;
        match error_from_body(StatusCode::UNAUTHORIZED, body) {
            Error::Mfa { ticket, methods } => {
                assert_eq!(ticket, "abc");
                assert_eq!(methods, vec!["totp", "password"]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn community_changes_are_what_the_web_client_sends() {
        let on = CommunityChange {
            enable: true,
            features: vec!["NEWS".into()],
            verification_level: 0,
            rules_channel: Some(Snowflake(7)),
            updates_channel: None,
            mentions_only: true,
        };
        assert_eq!(
            on.body(),
            json!({"features": ["NEWS", "COMMUNITY"], "verification_level": 1, "explicit_content_filter": 2,
                "rules_channel_id": "7", "public_updates_channel_id": "1", "default_message_notifications": 1})
        );
        let off = CommunityChange {
            enable: false,
            features: vec!["COMMUNITY".into(), "DISCOVERABLE".into(), "NEWS".into()],
            ..CommunityChange::default()
        };
        assert_eq!(off.body(), json!({"features": ["NEWS"]}));
    }

    #[test]
    fn content_types_are_what_a_browser_names() {
        assert_eq!(content_type("cat.PNG"), "image/png");
        assert_eq!(content_type("clip.mp4"), "video/mp4");
        assert_eq!(content_type("notes"), "");
        assert_eq!(content_type("weird.xyz"), "");
    }

    #[test]
    fn last_viewed_counts_days_since_discords_epoch() {
        // 2026-11-23 06:00 UTC is in day 4345 since 2015-01-01 (rounded up).
        assert_eq!(days_since_discord_epoch(1_795_413_600_000), 4345);
        assert_eq!(days_since_discord_epoch(1_420_070_400_000), 0);
        assert_eq!(days_since_discord_epoch(1_420_070_400_001), 1);
    }

    #[test]
    fn relationship_and_profile_bodies_are_the_web_clients() {
        // `09-relationships`: accepting from the Friends tab, and a request
        // from a context menu.
        assert_eq!(
            accept_friend_body("Friends").to_string(),
            r#"{"confirm_stranger_request":false}"#
        );
        assert_eq!(accept_friend_body("ContextMenu"), json!({}));
        // `08-profile-settings`: only what changed.
        assert_eq!(
            profile_body(None, Some("He/Him")).unwrap().to_string(),
            r#"{"pronouns":"He/Him"}"#
        );
        assert_eq!(profile_body(Some(""), None).unwrap(), json!({"bio": ""}));
        assert_eq!(profile_body(None, None), None);
        // `08-profile-settings`: clearing the custom status.
        let mut status = kc_state::settings_proto::StatusSettings::default();
        status.status = Some("online".into());
        status.show_current_game = Some(false);
        status.status_created_at_ms = Some(1794968486010);
        assert_eq!(
            status_settings_body(&status).to_string(),
            r#"{"settings":"WhUKCAoGb25saW5lGgAqBwj6gNbjnjQ="}"#
        );
    }

    #[test]
    fn profiles_are_asked_for_as_the_web_client_does() {
        let guild = Some(Snowflake(1573530897859223742));
        // Someone's popout in a server (`08-profile-settings`), a bot's
        // (`05-commands`), your own (`08-profile-settings`).
        assert_eq!(
            ProfileKind::Popout { guild, bot: false }.query(),
            "type=popout&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=false&guild_id=1573530897859223742"
        );
        assert_eq!(
            ProfileKind::Popout { guild, bot: true }.query(),
            "type=popout&with_mutual_guilds=true&with_mutual_friends=false&with_mutual_friends_count=false&guild_id=1573530897859223742"
        );
        assert_eq!(
            ProfileKind::SelfPopout { guild }.query(),
            "type=popout&with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false&guild_id=1573530897859223742"
        );
        // A group DM's member (`12-group-dm`): no server.
        assert_eq!(
            ProfileKind::Popout { guild: None, bot: false }.query(),
            "type=popout&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=false"
        );
        // The user bar (`01-login-cold`), a DM's side panel and opening a
        // DM (`03-navigation`).
        assert_eq!(
            ProfileKind::AccountPopout.query(),
            "type=account_popout&with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false"
        );
        assert_eq!(
            ProfileKind::Sidebar.query(),
            "type=sidebar&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=false"
        );
        assert_eq!(
            ProfileKind::DmOpen.query(),
            "with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false"
        );
    }

    #[test]
    fn notification_settings_payloads() {
        assert_eq!(
            user_guild_settings_path(Some(Snowflake(5))),
            "/users/@me/guilds/settings"
        );
        // As `08-profile-settings` sends them.
        assert_eq!(
            bulk_guild_settings_body(Snowflake(5), channel_level_payload(Snowflake(9), 1))
                .to_string(),
            r#"{"guilds":{"5":{"channel_overrides":{"9":{"message_notifications":1}}}}}"#
        );
        assert_eq!(
            bulk_guild_settings_body(Snowflake(5), guild_mute_payload(true)).to_string(),
            r#"{"guilds":{"5":{"muted":true,"mute_config":{"selected_time_window":-1,"end_time":null}}}}"#
        );
        assert_eq!(
            guild_settings_from_bulk(
                json!([{"guild_id": "4", "muted": true}, {"guild_id": "5", "muted": false}]),
                Snowflake(5)
            ),
            json!({"guild_id": "5", "muted": false})
        );
        assert_eq!(
            user_guild_settings_path(None),
            "/users/@me/guilds/@me/settings"
        );
        assert_eq!(
            guild_mute_payload(true),
            json!({"muted": true, "mute_config": {"selected_time_window": -1, "end_time": null}})
        );
        assert_eq!(guild_mute_payload(false), json!({"muted": false}));
        assert_eq!(
            mute_for_payload(3600, 1_795_000_000_123).to_string(),
            r#"{"muted":true,"mute_config":{"selected_time_window":3600,"end_time":"2026-11-18T12:06:40.123Z"}}"#
        );
        assert_eq!(mute_for_payload(-1, 5), guild_mute_payload(true));
        assert_eq!(
            channel_mute_payload(Snowflake(9), true).to_string(),
            r#"{"channel_overrides":{"9":{"muted":true,"mute_config":{"selected_time_window":-1,"end_time":null}}}}"#
        );
        assert_eq!(
            channel_mute_payload(Snowflake(9), false),
            json!({"channel_overrides": {"9": {"muted": false}}})
        );
    }

    #[test]
    fn a_captcha_challenge_is_its_own_error() {
        let body = br#"{"captcha_key":["captcha-required"],"captcha_sitekey":"site","captcha_service":"hcaptcha","captcha_rqdata":"data","captcha_rqtoken":"token"}"#;
        match error_from_body(StatusCode::BAD_REQUEST, body) {
            Error::Captcha {
                service,
                sitekey,
                rqdata,
                rqtoken,
            } => {
                assert_eq!(service, "hcaptcha");
                assert_eq!(sitekey, "site");
                assert_eq!(rqdata.as_deref(), Some("data"));
                assert_eq!(rqtoken.as_deref(), Some("token"));
            }
            other => panic!("expected a captcha error, got {other:?}"),
        }
    }

    #[test]
    fn api_errors_keep_code_and_message_and_odd_bodies_are_shown() {
        let body = br#"{"message":"Unknown User","code":10013}"#;
        let error = error_from_body(StatusCode::NOT_FOUND, body);
        assert!(
            matches!(error, Error::Api { code: Some(10013), ref message, .. } if message == "Unknown User")
        );
        let error = error_from_body(StatusCode::BAD_REQUEST, b"something else");
        assert!(error.to_string().contains("something else"), "{error}");
        assert!(!error.is_captcha());
    }

    #[test]
    fn request_carries_user_headers() {
        let client = HttpClient::new(Token::new("test-token"));
        let request = client.build_request(Method::GET, "/users/@me");
        let headers = request.headers();
        assert_eq!(headers["authorization"], "test-token");
        assert!(headers.contains_key("x-super-properties"));
        assert_eq!(headers["x-discord-locale"], "en-US");
        // Chrome sends `origin` with a same-origin request but not a GET.
        assert!(!headers.contains_key("origin"));
        let post = client.build_request(Method::POST, "/users/@me/channels");
        assert_eq!(post.headers()["origin"], "https://discord.com");
        assert!(headers["user-agent"].to_str().unwrap().contains("Chrome/"));
    }

    #[test]
    fn emoji_encoding() {
        assert_eq!(encode_emoji("👍"), "%F0%9F%91%8D");
        assert_eq!(
            encode_emoji("HUH:1464839301748621312"),
            "HUH%3A1464839301748621312"
        );
    }

    /// Reaction paths as the web client sends them (captures of 2026-12-02).
    #[test]
    fn reaction_paths_match_the_web_client() {
        let (channel, message) = (Snowflake::new(10), Snowflake::new(20));
        assert_eq!(
            add_reaction_path(channel, message, "🧡", "Message Reaction Picker"),
            "/channels/10/messages/20/reactions/%F0%9F%A7%A1/%40me?location=Message%20Reaction%20Picker&type=0"
        );
        assert_eq!(
            remove_reaction_path(channel, message, "HUH:1464839301748621312", "Message Inline Button"),
            "/channels/10/messages/20/reactions/HUH%3A1464839301748621312/0/%40me?location=Message%20Inline%20Button&burst=false"
        );
    }

    #[test]
    fn a_message_that_cannot_be_read_does_not_fail_its_page() {
        let page = serde_json::json!([
            {"id": "3", "channel_id": "9", "content": "c", "author": {"id": "1", "username": "ada"}},
            {"id": "2", "channel_id": "9", "content": "b", "author": {"id": "1", "username": "ada"}, "embeds": "?"},
            {"id": "1", "channel_id": "9", "content": "a", "author": {"id": "1", "username": "ada"}},
        ]);
        let read = parse_page(page).unwrap();
        let text: Vec<&str> = read.iter().map(|message| message.content.as_str()).collect();
        assert_eq!(text, ["c", "b", "a"]);
        assert!(parse_page(serde_json::json!({"message": "no"})).is_err());
    }

    #[test]
    fn history_and_kick_paths_match_the_web_client() {
        let channel = Snowflake::new(10);
        assert_eq!(history_path(channel, 10, None), "/channels/10/messages?limit=10");
        assert_eq!(
            history_path(channel, 20, Some(Snowflake::new(5))),
            "/channels/10/messages?before=5&limit=20"
        );
        let (guild, user) = (Snowflake::new(1), Snowflake::new(2));
        assert_eq!(kick_path(guild, user, None), "/guilds/1/members/2?reason=");
        assert_eq!(kick_path(guild, user, Some("  ")), "/guilds/1/members/2?reason=");
        assert_eq!(kick_path(guild, user, Some("spam bot")), "/guilds/1/members/2?reason=spam%20bot");
    }

    fn keys(value: &Value) -> Vec<&str> {
        value.as_object().unwrap().keys().map(String::as_str).collect()
    }

    /// A wave on a join message names the channel's server first, as the
    /// web client's `getSendMessageOptionsForReply` does; a DM's names none.
    #[test]
    fn greet_bodies_match_the_web_client() {
        let (channel, sticker) = (Snowflake::new(10), Snowflake::new(749_054_660_769_218_631));
        let reply = greet_body(channel, sticker, Some((Some(Snowflake::new(1)), Snowflake::new(30))));
        assert_eq!(keys(&reply), ["sticker_ids", "message_reference"]);
        assert_eq!(reply["sticker_ids"][0], "749054660769218631");
        assert_eq!(keys(&reply["message_reference"]), ["guild_id", "channel_id", "message_id"]);
        assert_eq!(reply["message_reference"]["guild_id"], "1");
        let dm = greet_body(channel, sticker, Some((None, Snowflake::new(30))));
        assert_eq!(keys(&dm["message_reference"]), ["channel_id", "message_id"]);
        assert_eq!(keys(&greet_body(channel, sticker, None)), ["sticker_ids"]);
    }

    /// Message bodies in the web client's key order (captures of
    /// 2026-12-02): a reply's reference before `flags`, `allowed_mentions`
    /// only with the ping off, attachments, stickers and polls after `flags`.
    #[test]
    fn message_bodies_match_the_web_client() {
        let channel = Snowflake::new(10);
        let plain = message_body(channel, &Outgoing { content: "hi".into(), ..Outgoing::default() }, "1");
        assert_eq!(keys(&plain), ["mobile_network_type", "content", "nonce", "tts", "flags"]);

        let reply = Outgoing {
            content: "reply".into(),
            reply_to: Some(Snowflake::new(30)),
            guild_id: Some(Snowflake::new(5)),
            ..Outgoing::default()
        };
        let pinging = message_body(channel, &reply, "1");
        assert_eq!(
            keys(&pinging),
            ["mobile_network_type", "content", "nonce", "tts", "message_reference", "flags"]
        );
        assert_eq!(keys(&pinging["message_reference"]), ["guild_id", "channel_id", "message_id"]);
        assert_eq!(pinging["message_reference"]["message_id"], "30");

        let quiet_dm = Outgoing { mention_reply: false, guild_id: None, ..reply };
        let quiet = message_body(channel, &quiet_dm, "1");
        assert_eq!(
            keys(&quiet),
            ["mobile_network_type", "content", "nonce", "tts", "message_reference", "allowed_mentions", "flags"]
        );
        assert_eq!(keys(&quiet["message_reference"]), ["channel_id", "message_id"]);
        assert_eq!(
            quiet["allowed_mentions"],
            json!({"parse": ["users", "roles", "everyone"], "replied_user": false})
        );

        let sticker = message_body(
            channel,
            &Outgoing { sticker_ids: vec![Snowflake::new(7)], ..Outgoing::default() },
            "1",
        );
        assert_eq!(keys(&sticker), ["mobile_network_type", "content", "nonce", "tts", "flags", "sticker_ids"]);
        assert_eq!(Outgoing::default().location, "chat_input");
    }

    #[test]
    fn invite_bodies_match_the_web_client() {
        let (body, context) = accept_invite_body(
            "cbQ3CZpcx",
            Some("sess"),
            InviteFrom::Embed {
                guild_id: None,
                channel_id: Snowflake::new(10),
                channel_type: 1,
                message_id: Snowflake::new(20),
            },
        );
        assert_eq!(body, json!({"session_id": "sess", "invite_instance_id": "20:cbQ3CZpcx"}));
        assert_eq!(
            context.to_string(),
            r#"{"location":"Invite Button Embed","location_guild_id":null,"location_channel_id":"10","location_channel_type":1,"location_message_id":"20","invite_instance_id":"20:cbQ3CZpcx"}"#
        );
        let (body, context) = accept_invite_body("abc", Some("sess"), InviteFrom::Dialog(None));
        assert_eq!(body, json!({"session_id": "sess"}));
        assert_eq!(context, json!({"location": "Join Guild"}));
        assert_eq!(
            invite_body(Some("cbQ3CZpcx"), 2_592_000, 0).to_string(),
            r#"{"validate":"cbQ3CZpcx","max_age":2592000,"max_uses":0,"target_type":null,"temporary":false,"flags":0}"#
        );
        assert_eq!(invite_body(None, 0, 1)["validate"], Value::Null);
    }

    #[test]
    fn server_admin_bodies_match_the_web_client() {
        assert_eq!(
            create_channel_body("test", 0, Some(Snowflake::new(4))).to_string(),
            r#"{"type":0,"name":"test","permission_overwrites":[],"parent_id":"4"}"#
        );
        assert_eq!(create_channel_body("cat", 4, None)["parent_id"], Value::Null);
        assert_eq!(
            soundboard_sound_body("test", "data:x", 0.5, Some("🔥")).to_string(),
            r#"{"name":"test","sound":"data:x","volume":0.5,"emoji_name":"🔥"}"#
        );
        assert_eq!(
            soundboard_sound_body("test", "data:x", 1.0, None).to_string(),
            r#"{"name":"test","sound":"data:x","volume":1.0}"#
        );
        let profile = json!({"id": "1", "name": "Old", "icon_hash": null, "description": null,
            "traits": [], "visibility": 2, "custom_banner_hash": null, "game_application_ids": []});
        assert_eq!(
            guild_profile_body(&profile, "Kubecords", "").to_string(),
            r#"{"name":"Kubecords","description":"","icon":null,"custom_banner":null,"visibility":2,"brand_color_primary":null,"traits":[],"game_application_ids":[]}"#
        );
        // A server with an icon keeps it: the key is left out, not nulled.
        let with_icon = json!({"icon_hash": "abc", "custom_banner_hash": null, "visibility": 1});
        let body = guild_profile_body(&with_icon, "N", "D");
        assert!(body.get("icon").is_none());
        assert_eq!(body["visibility"], 1);
    }

    #[test]
    fn md5_matches_the_rfc_test_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn picker_gifs_mark_video_media() {
        let gifs = picker_gifs(json!([
            {"id": "a", "url": "https://klipy.com/gifs/a", "src": "https://media.example/a.webm"},
            {"id": "b", "url": "https://tenor.com/b", "src": "https://media.example/b.gif?x=1"}
        ]));
        assert!(gifs[0].video);
        assert!(!gifs[1].video);
    }

    #[test]
    fn attachment_flow_builds() {
        let client = HttpClient::new(Token::new("test-token"));
        let request = client.build_request(Method::POST, "/channels/10/attachments");
        assert_eq!(request.method(), Method::POST);
    }

    #[test]
    fn audit_log_reasons_are_percent_encoded_and_bounded() {
        assert_eq!(audit_log_reason("  "), None);
        assert_eq!(
            audit_log_reason("spam & raids: 2/3 ✓").as_deref(),
            Some("spam%20%26%20raids%3A%202%2F3%20%E2%9C%93")
        );
        let long = "x".repeat(600);
        assert_eq!(audit_log_reason(&long).unwrap().len(), 512);
    }

    #[test]
    fn member_edits_build_discords_payloads() {
        assert_eq!(
            MemberEdit::Timeout(Some("2030-01-01T00:00:00+00:00".into())).body(),
            json!({"communication_disabled_until": "2030-01-01T00:00:00+00:00"})
        );
        assert_eq!(
            MemberEdit::Timeout(None).body(),
            json!({"communication_disabled_until": null})
        );
        assert_eq!(
            MemberEdit::Move(Some(Snowflake::new(5))).body(),
            json!({"channel_id": "5"})
        );
        assert_eq!(MemberEdit::Move(None).body(), json!({"channel_id": null}));
        assert_eq!(MemberEdit::Mute(true).body(), json!({"mute": true}));
        assert_eq!(MemberEdit::Deafen(false).body(), json!({"deaf": false}));
        assert_eq!(MemberEdit::Nick(None).body(), json!({"nick": ""}));
        assert_eq!(
            MemberEdit::Roles(vec![Snowflake::new(1), Snowflake::new(2)]).body(),
            json!({"roles": ["1", "2"]})
        );
    }

    #[test]
    fn role_channel_and_overwrite_payloads() {
        // Creating and saving a role, as the web client does (captures of
        // 2026-12-02).
        assert_eq!(
            RoleEdit::default().create_body().to_string(),
            r#"{"name":"new role","color":0,"colors":{"primary_color":0,"secondary_color":null,"tertiary_color":null},"permissions":"0"}"#
        );
        let role = kc_state::Role {
            id: Snowflake::new(7),
            name: "new role".into(),
            ..kc_state::Role::default()
        };
        let recoloured = RoleEdit { color: Some(15_844_367), ..RoleEdit::default() }.apply(&role);
        assert_eq!(
            role_body(&recoloured).to_string(),
            r#"{"name":"new role","permissions":"0","color":15844367,"colors":{"primary_color":15844367,"secondary_color":null,"tertiary_color":null},"hoist":false,"mentionable":false,"icon":null,"unicode_emoji":null}"#
        );
        let edit = RoleEdit {
            name: Some("Mods".into()),
            permissions: Some(1 << 40 | 1 << 1),
            hoist: Some(true),
            ..RoleEdit::default()
        };
        let mods = role_body(&edit.apply(&recoloured));
        assert_eq!(mods["name"], "Mods");
        assert_eq!(mods["permissions"], "1099511627778");
        assert_eq!(mods["hoist"], true);
        assert_eq!(mods["color"], 15_844_367);
        let edit = ChannelEdit {
            topic: Some(String::new()),
            rate_limit_per_user: Some(30),
            user_limit: Some(0),
            ..ChannelEdit::default()
        };
        assert_eq!(
            edit.body(),
            json!({"topic": "", "rate_limit_per_user": 30, "user_limit": 0})
        );
        assert_eq!(
            overwrite_body(Snowflake::new(9), 0, 1 << 10, 1 << 11).to_string(),
            r#"{"id":"9","type":0,"allow":"1024","deny":"2048"}"#
        );
        assert_eq!(
            positions_body(&[(Snowflake::new(3), 2)]),
            json!([{"id": "3", "position": 2}])
        );
        assert_eq!(
            ban_body(9_999_999),
            json!({"delete_message_seconds": 604800})
        );
    }

    #[test]
    fn private_channel_payloads() {
        assert_eq!(
            recipients_body(&[Snowflake::new(5)]),
            json!({"recipients": ["5"]})
        );
        assert_eq!(
            recipients_body(&[Snowflake::new(5), Snowflake::new(80000000000000001)]),
            json!({"recipients": ["5", "80000000000000001"]})
        );
        assert_eq!(
            group_name_body(" Night Crew "),
            json!({"name": "Night Crew"})
        );
        assert_eq!(group_name_body("  "), json!({"name": null}));
        assert_eq!(
            ring_person_body(Snowflake::new(5)).to_string(),
            r#"{"recipients":["5"],"analytics_location":"user_context_menu"}"#
        );
    }

    #[test]
    fn image_uploads_are_data_uris_with_their_type() {
        assert!(image_data_uri(&[0x89, b'P', b'N', b'G', 1]).starts_with("data:image/png;base64,"));
        assert!(image_data_uri(&[0xFF, 0xD8, 0xFF]).starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn avatar_bodies_set_or_null_the_field() {
        // Removing sends an explicit null, not an omitted field.
        assert_eq!(avatar_body(None), json!({ "avatar": null }));
        // Setting sends a data URI of the image's detected type.
        let body = avatar_body(Some(&[0x89, b'P', b'N', b'G', 1]));
        let uri = body["avatar"].as_str().unwrap();
        assert!(uri.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn server_profile_edits_build_discords_payload() {
        // Keep everything: nothing is sent.
        let empty = ServerProfileEdit::default();
        assert!(empty.is_empty());
        assert_eq!(empty.body(), json!({}));

        // A nickname change only.
        let nick_only = ServerProfileEdit {
            nick: Some("Night Owl".into()),
            ..ServerProfileEdit::default()
        };
        assert!(!nick_only.is_empty());
        assert_eq!(nick_only.body(), json!({ "nick": "Night Owl" }));

        // Clearing text fields sends empty strings; removing the avatar
        // sends null.
        let clear = ServerProfileEdit {
            nick: Some(String::new()),
            bio: Some(String::new()),
            pronouns: Some(String::new()),
            avatar: AvatarEdit::Remove,
        };
        assert_eq!(
            clear.body(),
            json!({ "nick": "", "bio": "", "pronouns": "", "avatar": null })
        );

        // Setting an avatar yields a data URI; untouched text fields are
        // omitted.
        let set = ServerProfileEdit {
            bio: Some("per-server bio".into()),
            avatar: AvatarEdit::Set(vec![0x89, b'P', b'N', b'G', 1]),
            ..ServerProfileEdit::default()
        };
        let body = set.body();
        assert_eq!(body["bio"], json!("per-server bio"));
        assert!(body.get("nick").is_none());
        assert!(body.get("pronouns").is_none());
        assert!(
            body["avatar"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
    }

    #[test]
    fn form_errors_name_the_field() {
        let body = br#"{"message":"Invalid Form Body","code":50035,"errors":{"name":{"_errors":[{"code":"BASE_TYPE_REQUIRED","message":"This field is required"}]}}}"#;
        let error = error_from_body(StatusCode::BAD_REQUEST, body);
        assert!(
            error.to_string().contains("name: This field is required"),
            "{error}"
        );
    }
}

/// Reads the web client's current build number from discord.com's app page
/// (as a browser opening Discord loads it) and sends it from now on, keeping
/// it for the next start. A stale build number marks a client as not the
/// website. On failure the last one known stays.
pub async fn refresh_build_number() {
    use kc_core::super_properties as identity;
    let client = match crate::browser::client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "no client to read the build number");
            return;
        }
    };
    let response = client
        .get("https://discord.com/app")
        .header("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("accept-language", "en-US,en;q=0.9")
        .header("sec-ch-ua", identity::sec_ch_ua())
        .header("sec-ch-ua-mobile", "?0")
        .header("sec-ch-ua-platform", "\"Windows\"")
        .header("sec-fetch-dest", "document")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-site", "none")
        .header("sec-fetch-user", "?1")
        .header("upgrade-insecure-requests", "1")
        .send()
        .await;
    let html = match response {
        Ok(response) => {
            tracing::info!(version = ?response.version(), status = %response.status(), "read the app page");
            response.text().await.unwrap_or_default()
        }
        Err(error) => {
            tracing::warn!(%error, "could not read the build number");
            return;
        }
    };
    match identity::parse_build_number(&html) {
        Some(number) => {
            tracing::info!(number, "web client build number");
            identity::set_build_number(number);
            identity::save_build_number(number);
        }
        None => tracing::warn!("no build number in the app page"),
    }
}

/// Reads Chrome's current stable version from Google's version history and
/// keeps it for the next start, so the user agent follows Chrome's releases.
pub async fn refresh_chrome_version() {
    use kc_core::super_properties as identity;
    let client = match crate::browser::client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "no client to read Chrome's version");
            return;
        }
    };
    let response = client
        .get("https://versionhistory.googleapis.com/v1/chrome/platforms/win/channels/stable/versions?pageSize=5")
        .send()
        .await;
    let body = match response {
        Ok(response) => response.text().await.unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "could not read Chrome's version");
            return;
        }
    };
    match identity::parse_chrome_major(&body) {
        Some(major) => {
            tracing::info!(major, using = identity::chrome_major(), "Chrome's stable version");
            if major > identity::chrome_major() {
                identity::save_chrome_major(major);
            }
        }
        None => tracing::warn!("no version in Chrome's version history"),
    }
}
