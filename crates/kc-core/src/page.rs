//! Where in the app the user is, as the web client's URL: what Chrome sends
//! as `referer` with each request (the page's full URL, as discord.com is
//! the same origin), and the timezone it reports.

use std::sync::{LazyLock, RwLock};

use crate::Snowflake;

const HOME: &str = "https://discord.com/channels/@me";

static CURRENT: LazyLock<RwLock<String>> = LazyLock::new(|| RwLock::new(HOME.to_owned()));

/// The page now shown, as its discord.com URL.
pub fn referer() -> String {
    CURRENT.read().map(|page| page.clone()).unwrap_or_else(|_| HOME.to_owned())
}

/// The friends page / DM list (`/channels/@me`).
pub fn show_home() {
    set(HOME.to_owned());
}

/// A channel: `/channels/{guild}/{channel}`, or `/channels/@me/{channel}`
/// for a DM or group DM.
pub fn show_channel(guild_id: Option<Snowflake>, channel_id: Snowflake) {
    set(channel_url(guild_id, channel_id));
}

fn channel_url(guild_id: Option<Snowflake>, channel_id: Snowflake) -> String {
    match guild_id {
        Some(guild) => format!("https://discord.com/channels/{guild}/{channel_id}"),
        None => format!("{HOME}/{channel_id}"),
    }
}

fn set(url: String) {
    if let Ok(mut page) = CURRENT.write() {
        *page = url;
    }
}

/// The system's IANA timezone, as a browser reports it
/// (`Intl.DateTimeFormat().resolvedOptions().timeZone`): `TZ` if it names
/// one, else what `/etc/localtime` links to (on Windows, what the system
/// says), else `UTC`.
pub fn timezone() -> &'static str {
    static ZONE: LazyLock<String> = LazyLock::new(|| {
        std::env::var("TZ")
            .ok()
            .map(|tz| tz.trim_start_matches(':').to_owned())
            .and_then(|tz| zone_from_path(&tz).or(Some(tz)))
            .filter(|tz| looks_like_zone(tz))
            .or_else(|| {
                let target = std::fs::read_link("/etc/localtime").ok()?;
                // NixOS links through /etc/zoneinfo; follow to the end.
                let target = std::fs::canonicalize(&target).unwrap_or(target);
                zone_from_path(&target.to_string_lossy()).or_else(|| {
                    zone_from_path(&std::fs::read_link("/etc/localtime").ok()?.to_string_lossy())
                })
            })
            .or_else(system_zone)
            .or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_owned()))
            .filter(|tz| looks_like_zone(tz))
            .unwrap_or_else(|| "UTC".to_owned())
    });
    &ZONE
}

/// The zone by its IANA name, from Windows (which has names of its own).
#[cfg(windows)]
fn system_zone() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

#[cfg(not(windows))]
fn system_zone() -> Option<String> {
    None
}

/// `America/Los_Angeles` from `/usr/share/zoneinfo/America/Los_Angeles`.
fn zone_from_path(path: &str) -> Option<String> {
    let (_, zone) = path.rsplit_once("zoneinfo/")?;
    Some(zone.trim_start_matches("posix/").trim_start_matches("right/").to_owned())
}

fn looks_like_zone(tz: &str) -> bool {
    !tz.is_empty()
        && !tz.starts_with('/')
        && tz.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-+".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_the_web_clients() {
        assert_eq!(channel_url(None, Snowflake(5)), "https://discord.com/channels/@me/5");
        assert_eq!(channel_url(Some(Snowflake(1)), Snowflake(5)), "https://discord.com/channels/1/5");
    }

    #[test]
    fn zones_are_read_from_zoneinfo_paths() {
        assert_eq!(zone_from_path("/usr/share/zoneinfo/America/Los_Angeles").as_deref(), Some("America/Los_Angeles"));
        assert_eq!(zone_from_path("/etc/zoneinfo/posix/Europe/Berlin").as_deref(), Some("Europe/Berlin"));
        assert_eq!(zone_from_path("/etc/localtime"), None);
        assert!(looks_like_zone("UTC") && looks_like_zone("America/Argentina/Buenos_Aires"));
        assert!(!looks_like_zone("/etc/x") && !looks_like_zone(""));
        assert!(looks_like_zone(timezone()));
    }
}
