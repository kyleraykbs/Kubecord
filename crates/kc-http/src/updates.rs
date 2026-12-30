//! Newer versions of Kubecord, from its releases on GitHub.
//!
//! This has nothing to do with Discord: a plain client of its own, without
//! Chrome's looks, cookies or anything about the account.

use std::io::Write as _;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use serde::Deserialize;
use sha2::Digest as _;

use crate::error::{Error, Result};

const RELEASES: &str = "https://api.github.com/repos/kyleraykbs/Kubecord/releases?per_page=30";
/// Files are taken from nowhere else.
const FILES: &str = "https://github.com/kyleraykbs/Kubecord/releases/download/";
/// Where a person finds them.
pub const PAGE: &str = "https://github.com/kyleraykbs/Kubecord/releases";
/// What is new in this version, as Markdown.
pub const NOTES: &str = include_str!(concat!("../../../docs/releases/", env!("CARGO_PKG_VERSION"), ".md"));
/// The largest installer taken.
const MOST: u64 = 1024 * 1024 * 1024;
/// How long GitHub may send nothing.
const SILENCE: Duration = Duration::from_secs(30);

static CLIENT: LazyLock<wreq::Client> = LazyLock::new(|| {
    wreq::Client::builder()
        .user_agent("Kubecord")
        // Tests have a server of their own on this computer.
        .https_only(!cfg!(debug_assertions))
        .redirect(wreq::redirect::Policy::limited(5))
        .build()
        .expect("update client")
});

#[derive(Debug, Clone, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// `sha256:` and the file's checksum.
    #[serde(default)]
    digest: Option<String>,
}

/// A version to update to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    /// What is new in it and in those skipped, as Markdown.
    pub notes: String,
    pub size: u64,
    url: String,
    sha256: String,
}

impl Update {
    /// The checksum its file has to have (see [`is_whole`]).
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// Whether version `one` is newer than `other`.
pub fn is_newer(one: &str, other: &str) -> bool {
    matches!((numbers(one), numbers(other)), (Some(one), Some(other)) if one > other)
}

/// Whether `file` is all there and has the checksum `sha256`. Reads all of it.
pub fn is_whole(file: &Path, sha256: &str) -> bool {
    let mut sum = sha2::Sha256::new();
    let read = std::fs::File::open(file).and_then(|mut file| std::io::copy(&mut file, &mut sum));
    read.is_ok() && hex(sum) == sha256
}

fn hex(sum: sha2::Sha256) -> String {
    sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `v2.1.0` as numbers; nothing for what is no plain version.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let numbers = [next()?, next()?, next()?];
    parts.next().is_none().then_some(numbers)
}

/// GitHub's own line about all changes is no news to a person.
fn news(body: &str) -> String {
    let lines = body.lines().filter(|line| !line.trim_start().starts_with("**Full Changelog**"));
    lines.collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// The newest of `releases` over `current` that has the file `asset`.
fn newer(releases: &[Release], current: &str, asset: &str) -> Option<Update> {
    let current = numbers(current)?;
    let mut newer: Vec<_> = releases
        .iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| Some((numbers(&release.tag_name)?, release)))
        .filter(|(version, _)| *version > current)
        .collect();
    newer.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    // One whose file is not up yet, or has no checksum, is not offered.
    let (at, file, sha256) = newer.iter().enumerate().find_map(|(at, (_, release))| {
        let file = release.assets.iter().find(|file| file.name == asset)?;
        let sha256 = file.digest.as_deref()?.strip_prefix("sha256:")?;
        Some((at, file, sha256))
    })?;
    let newer = &newer[at..];
    let name = |[major, minor, patch]: [u64; 3]| format!("{major}.{minor}.{patch}");
    let told: Vec<_> = newer
        .iter()
        .map(|(version, release)| (name(*version), news(release.body.as_deref().unwrap_or_default())))
        .filter(|(_, news)| !news.is_empty())
        .collect();
    let notes = match told.as_slice() {
        [(_, only)] if newer.len() == 1 => only.clone(),
        told => told.iter().map(|(version, news)| format!("# {version}\n\n{news}")).collect::<Vec<_>>().join("\n\n"),
    };
    Some(Update { version: name(newer[0].0), notes, size: file.size, url: file.browser_download_url.clone(), sha256: sha256.to_lowercase() })
}

async fn answered<T>(step: impl Future<Output = wreq::Result<T>>) -> Result<T> {
    match tokio::time::timeout(SILENCE, step).await {
        Ok(done) => Ok(done?),
        Err(_) => Err(Error::Other("GitHub stopped answering".to_owned())),
    }
}

/// Another place to ask, in debug builds, for tests.
fn asked() -> (String, String) {
    match std::env::var("KUBECORD_UPDATES_FROM") {
        Ok(place) if cfg!(debug_assertions) => (format!("{place}/releases"), format!("{place}/")),
        _ => (RELEASES.to_owned(), FILES.to_owned()),
    }
}

/// The version to update to from `current`, whose file is called `asset`.
pub async fn check(current: &str, asset: &str) -> Result<Option<Update>> {
    let request = CLIENT.get(asked().0).header("accept", "application/vnd.github+json");
    let response = answered(request.send()).await?.error_for_status()?;
    let bytes = answered(response.bytes()).await?;
    let releases: Vec<Release> =
        serde_json::from_slice(&bytes).map_err(|error| Error::Other(format!("GitHub's answer was not understood: {error}")))?;
    Ok(newer(&releases, current, asset))
}

/// Downloads `update` to `file`, telling how many bytes are here. What does
/// not have the checksum GitHub gives is removed again.
pub async fn download(update: &Update, file: &Path, told: impl Fn(u64) + Send) -> Result<()> {
    let result = download_to(update, file, told).await;
    if result.is_err() {
        let _ = std::fs::remove_file(file);
    }
    result
}

async fn download_to(update: &Update, file: &Path, told: impl Fn(u64) + Send) -> Result<()> {
    use futures_util::StreamExt as _;
    let failed = |error: std::io::Error| Error::Other(format!("could not save it: {error}"));
    if !update.url.starts_with(&asked().1) || update.size > MOST {
        return Err(Error::Other("the file is not one of Kubecord's".to_owned()));
    }
    let response = answered(CLIENT.get(&update.url).send()).await?.error_for_status()?;
    let mut saved = std::fs::File::create(file).map_err(failed)?;
    let mut sum = sha2::Sha256::new();
    let mut here = 0;
    let mut body = Box::pin(response.bytes_stream());
    while let Some(more) = answered(async { body.next().await.transpose() }).await? {
        here += more.len() as u64;
        if here > update.size {
            return Err(Error::TooLarge);
        }
        sum.update(&more);
        saved.write_all(&more).map_err(failed)?;
        told(here);
    }
    saved.sync_all().map_err(failed)?;
    if hex(sum) != update.sha256 {
        return Err(Error::Other("the download is damaged".to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, body: &str, files: &[&str]) -> serde_json::Value {
        let assets: Vec<_> = files
            .iter()
            .map(|name| serde_json::json!({"name": name, "size": 5, "browser_download_url": format!("{FILES}{tag}/{name}"), "digest": "sha256:AB"}))
            .collect();
        serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false, "body": body, "assets": assets})
    }

    fn pick(releases: &[serde_json::Value], current: &str) -> Option<Update> {
        let releases: Vec<Release> = serde_json::from_value(releases.to_vec().into()).unwrap();
        newer(&releases, current, "Setup.exe")
    }

    #[test]
    fn the_newest_with_a_file_is_offered_with_all_news_since() {
        let releases = [
            release("v2.9.0", "Nine", &["Setup.exe"]),
            release("v2.11.0", "Not up yet", &["other.deb"]),
            release("v2.10.0", "Ten\n\n**Full Changelog**: https://example.com", &["other.deb", "Setup.exe"]),
            release("v2.1.1", "Old", &["Setup.exe"]),
            release("nightly", "No version", &["Setup.exe"]),
        ];
        let update = pick(&releases, "2.1.1").unwrap();
        assert_eq!(update.version, "2.10.0");
        assert_eq!(update.notes, "# 2.10.0\n\nTen\n\n# 2.9.0\n\nNine");
        assert_eq!(update.sha256, "ab");
        assert_eq!(pick(&releases, "2.9.0").unwrap().notes, "Ten");
        assert_eq!(pick(&releases, "2.10.0"), None);
        assert_eq!(pick(&releases, "3.0.0"), None);
    }

    #[test]
    fn drafts_tries_and_files_without_a_checksum_are_not() {
        let with = |key: &str, value: serde_json::Value| {
            let mut release = release("v3.0.0", "", &["Setup.exe"]);
            release[key] = value;
            pick(&[release], "2.0.0")
        };
        assert!(with("body", serde_json::Value::Null).is_some_and(|update| update.notes.is_empty()));
        assert_eq!(with("draft", true.into()), None);
        assert_eq!(with("prerelease", true.into()), None);
        assert_eq!(with("assets", serde_json::json!([{"name": "Setup.exe", "size": 5, "browser_download_url": "x"}])), None);
    }

    /// A server with one file, for a download each.
    async fn serve(content: &'static [u8]) -> String {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let place = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0; 4096]).await;
                let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", content.len());
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(content).await;
            }
        });
        place
    }

    #[tokio::test]
    async fn only_the_very_file_is_kept() {
        let place = serve(b"hello").await;
        // SAFETY: no other test here reads or sets it.
        unsafe { std::env::set_var("KUBECORD_UPDATES_FROM", &place) };
        let folder = std::env::temp_dir().join(format!("kubecord-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Setup.exe");
        let right = Update {
            version: "3.0.0".into(),
            notes: String::new(),
            size: 5,
            url: format!("{place}/Setup.exe"),
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into(),
        };
        let here = std::sync::Mutex::new(0);
        download(&right, &file, |bytes| *here.lock().unwrap() = bytes).await.unwrap();
        assert_eq!((std::fs::read(&file).unwrap().as_slice(), *here.lock().unwrap()), (b"hello".as_slice(), 5));
        for wrong in [
            Update { sha256: "00".into(), ..right.clone() },
            Update { size: 4, ..right.clone() },
            Update { url: "http://127.0.0.1:1/Setup.exe".into(), ..right.clone() },
        ] {
            assert!(download(&wrong, &file, |_| {}).await.is_err());
        }
        assert!(!file.exists(), "a damaged one is left");
        let _ = std::fs::remove_dir_all(folder);
    }
}
