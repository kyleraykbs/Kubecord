//! The cookies a browser keeps for discord.com, one jar per account.
//!
//! Chrome sends the cookies discord.com set on every API call: the device
//! cookies `__dcfduid` / `__sdcfduid` (set on the first response, tied to the
//! fingerprint), Cloudflare's `_cfuvid`, and after a two-factor login
//! `__Secure-recent_mfa` (captures `01-login-cold`, `02-startup-warm`: every
//! request carries them). They outlive a page load and a browser restart, so
//! a client that starts each run (or each request path) with an empty jar
//! looks like a new browser every time.
//!
//! So every client for an account shares one [`CookieJar`], kept on disk in
//! the account's data directory, and the jar of the logged-out sign-in is
//! copied into it when the sign-in gives a token. The file holds one
//! `Set-Cookie` line per cookie (as Discord sent it, with the absolute
//! expiry a `Max-Age` came to), owner-only, rewritten whenever Discord sets
//! a cookie.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};

use base64::Engine as _;
use kc_core::{Snowflake, Token};
use parking_lot::Mutex;
use wreq::cookie::{CookieStore, Cookies, Jar};
use wreq::header::HeaderValue;
use wreq::{Uri, Version};

/// Where a cookie with no `Domain` attribute came from: every request with
/// a cookie jar goes to discord.com.
const ORIGIN: &str = "https://discord.com/";

/// A cookie jar shared by every client of one account (clones share it).
#[derive(Clone)]
pub struct CookieJar(Arc<Shared>);

struct Shared {
    jar: Jar,
    /// The file the jar is kept in; `None` keeps it in memory only.
    path: Option<PathBuf>,
    /// What was last written, so an unchanged jar is not written again.
    saved: Mutex<String>,
}

/// The jars handed out so far, by account, so every client made for an
/// account in this run shares the same one.
static ACCOUNTS: LazyLock<Mutex<HashMap<Snowflake, Weak<Shared>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl std::fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the values: `__Secure-recent_mfa` stands in for a recent
        // two-factor check.
        f.debug_struct("CookieJar")
            .field("cookies", &self.0.jar.len())
            .field("persisted", &self.0.path.is_some())
            .finish()
    }
}

impl CookieJar {
    /// A jar that lives only as long as its clients (the logged-out sign-in,
    /// tests).
    pub fn in_memory() -> Self {
        Self(Arc::new(Shared {
            jar: Jar::default(),
            path: None,
            saved: Mutex::new(String::new()),
        }))
    }

    /// A jar kept in `path`, starting with what the file holds (if
    /// anything).
    pub fn at(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let jar = Jar::default();
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        load_lines(&jar, &saved);
        Self(Arc::new(Shared {
            jar,
            path: Some(path),
            saved: Mutex::new(saved),
        }))
    }

    /// The account's jar: the one already in use this run, else the one in
    /// its data directory (`accounts/<user id>/cookies.txt`). Without a data
    /// directory it lives in memory.
    pub fn for_account(user_id: Snowflake) -> Self {
        let mut accounts = ACCOUNTS.lock();
        if let Some(shared) = accounts.get(&user_id).and_then(Weak::upgrade) {
            return Self(shared);
        }
        let jar = match account_cookie_path(user_id) {
            Some(path) => Self::at(path),
            None => Self::in_memory(),
        };
        accounts.retain(|_, shared| shared.strong_count() > 0);
        accounts.insert(user_id, Arc::downgrade(&jar.0));
        jar
    }

    /// The jar of the account `token` belongs to, or a jar of its own when
    /// the token names no account (a bot or test token).
    pub fn for_token(token: &Token) -> Self {
        match user_id_of(token) {
            Some(user_id) => Self::for_account(user_id),
            None => Self::in_memory(),
        }
    }

    /// Copies `other`'s cookies in (replacing any of the same name), as the
    /// browser carries the cookies of the login page into the app.
    pub fn absorb(&self, other: &CookieJar) {
        if Arc::ptr_eq(&self.0, &other.0) {
            return;
        }
        for cookie in other.0.jar.get_all() {
            add_line(&self.0.jar, &cookie.to_string());
        }
        self.0.save();
    }

    /// The number of unexpired cookies.
    pub fn len(&self) -> usize {
        self.0.jar.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether a cookie of this name would go with a request to discord.com.
    pub fn has(&self, name: &str) -> bool {
        self.0.jar.matches(ORIGIN).any(|cookie| cookie.name() == name)
    }

    /// The store a wreq client is built with.
    pub(crate) fn store(&self) -> Arc<dyn CookieStore> {
        self.0.clone()
    }
}

impl Shared {
    /// Writes the jar to its file if it changed. Best effort: a jar that
    /// cannot be written still works for this run.
    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let text = to_lines(&self.jar);
        let mut saved = self.saved.lock();
        if *saved == text {
            return;
        }
        match write_private(path, &text) {
            Ok(()) => *saved = text,
            Err(error) => tracing::warn!(%error, "could not keep the account's cookies"),
        }
    }
}

impl CookieStore for Shared {
    fn set_cookies(&self, cookie_headers: &mut dyn Iterator<Item = &HeaderValue>, uri: &Uri) {
        self.jar.set_cookies(cookie_headers, uri);
        self.save();
    }

    fn cookies(&self, uri: &Uri, version: Version) -> Cookies {
        self.jar.cookies(uri, version)
    }
}

/// `accounts/<user id>/cookies.txt` in Kubecord's data directory.
pub fn account_cookie_path(user_id: Snowflake) -> Option<PathBuf> {
    let dir = kc_core::paths::data_dir()
        .ok()?
        .join("accounts")
        .join(user_id.to_string());
    Some(dir.join("cookies.txt"))
}

/// The account a user token belongs to: its first part is the user id in
/// base64.
pub fn user_id_of(token: &Token) -> Option<Snowflake> {
    let first = token.expose().split('.').next()?;
    let first = first.trim_end_matches('=');
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(first)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(first))
        .ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|id| *id > 0).map(Snowflake::new)
}

fn to_lines(jar: &Jar) -> String {
    let mut text = String::new();
    for cookie in jar.get_all() {
        text.push_str(&cookie.to_string());
        text.push('\n');
    }
    text
}

fn load_lines(jar: &Jar, text: &str) {
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        add_line(jar, line);
    }
}

/// Adds one `Set-Cookie` line as if discord.com (or the cookie's own domain)
/// had just sent it.
fn add_line(jar: &Jar, line: &str) {
    let domain = line.split(';').skip(1).find_map(|attribute| {
        let (name, value) = attribute.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("domain")
            .then(|| value.trim().trim_start_matches('.').to_owned())
    });
    let origin = match domain {
        Some(domain) if !domain.is_empty() => format!("https://{domain}/"),
        _ => ORIGIN.to_owned(),
    };
    jar.add(line, origin.as_str());
}

/// Writes `text` to `path` readable by the owner only, replacing it whole.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let _ = kc_core::paths::restrict(dir);
    let temporary = path.with_extension("txt.tmp");
    {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(jar: &CookieJar, lines: &[&str]) {
        let values: Vec<HeaderValue> = lines
            .iter()
            .map(|line| HeaderValue::from_str(line).unwrap())
            .collect();
        let uri: Uri = "https://discord.com/api/v9/experiments".parse().unwrap();
        jar.0.set_cookies(&mut values.iter(), &uri);
    }

    fn sent(jar: &CookieJar) -> Vec<String> {
        let uri: Uri = "https://discord.com/api/v9/users/@me".parse().unwrap();
        match jar.0.cookies(&uri, Version::HTTP_2) {
            Cookies::Uncompressed(values) => values
                .iter()
                .map(|value| value.to_str().unwrap().to_owned())
                .collect(),
            Cookies::Compressed(value) => vec![value.to_str().unwrap().to_owned()],
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_kept_jar_comes_back_from_its_file() {
        let dir = std::env::temp_dir().join(format!("kc-cookies-{}", std::process::id()));
        let path = dir.join("cookies.txt");
        let _ = std::fs::remove_file(&path);
        let jar = CookieJar::at(&path);
        set(
            &jar,
            &[
                "__dcfduid=aaa; Expires=Wed, 01 Dec 2027 00:00:00 GMT; Max-Age=31536000; Secure; HttpOnly; Path=/; SameSite=Lax",
                "__sdcfduid=bbb; Expires=Wed, 01 Dec 2027 00:00:00 GMT; Max-Age=31536000; Secure; HttpOnly; Path=/; SameSite=Lax",
                "_cfuvid=ccc; path=/; domain=.discord.com; HttpOnly; Secure; SameSite=None",
            ],
        );
        assert_eq!(sent(&jar), ["__dcfduid=aaa", "__sdcfduid=bbb", "_cfuvid=ccc"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let again = CookieJar::at(&path);
        assert_eq!(sent(&again), sent(&jar));
        // An expired cookie is dropped, from the file too.
        set(&jar, &["__sdcfduid=gone; Max-Age=0; Path=/"]);
        assert_eq!(sent(&CookieJar::at(&path)), ["__dcfduid=aaa", "_cfuvid=ccc"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sign_in_jar_carries_over() {
        let login = CookieJar::in_memory();
        set(&login, &["__dcfduid=aaa; Path=/; Secure", "__Secure-recent_mfa=m; Path=/; Secure; HttpOnly"]);
        let account = CookieJar::in_memory();
        set(&account, &["__dcfduid=old; Path=/; Secure"]);
        account.absorb(&login);
        assert_eq!(sent(&account), ["__dcfduid=aaa", "__Secure-recent_mfa=m"]);
        assert!(account.has("__Secure-recent_mfa"));
        assert!(!format!("{account:?}").contains("aaa"));
    }

    #[test]
    fn the_account_comes_from_the_token() {
        // "123456789012345678" in base64, as Discord's user tokens start.
        let token = Token::new("MTIzNDU2Nzg5MDEyMzQ1Njc4.GabcDE.signature");
        assert_eq!(user_id_of(&token), Some(Snowflake::new(123456789012345678)));
        assert_eq!(user_id_of(&Token::new("test-token")), None);
        assert_eq!(user_id_of(&Token::new("")), None);
    }
}
