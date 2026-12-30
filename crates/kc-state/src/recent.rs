//! What someone played, heard and watched lately: the "Recent activity" of a
//! profile. Discord calls it the content inventory's outbox; what is shown of
//! it, in which order and in which words is as its web client does it.

use kc_core::Snowflake;
use serde_json::Value;

const SECOND: f64 = 1000.0;
const MINUTE: f64 = 60.0 * SECOND;
const HOUR: f64 = 60.0 * MINUTE;
const DAY: f64 = 24.0 * HOUR;
const WEEK: f64 = 7.0 * DAY;
const MONTH: f64 = 30.0 * DAY;

/// The numbers of an entry's kind and of its traits.
mod number {
    pub const PLAYED: u64 = 1;
    pub const WATCHED: u64 = 2;
    pub const TOP_GAME: u64 = 3;
    pub const HEARD: u64 = 5;
    pub const LAUNCHED: u64 = 8;

    pub const FIRST_TIME: u64 = 1;
    pub const DURATION: u64 = 2;
    pub const LIVE: u64 = 3;
    pub const RETURNED: u64 = 5;
    pub const MARATHON: u64 = 6;
    pub const STREAK: u64 = 8;
    pub const TRENDING: u64 = 9;
}

/// What the picture before a badge shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Game,
    App,
    Music,
    Screen,
    NewRelease,
    NewPlayer,
    Streak,
    Trending,
    Returned,
    Marathon,
    Trophy,
    Episode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub sign: Sign,
    pub text: String,
}

/// One card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub id: String,
    pub title: String,
    /// The artists of a song, the episode of a series.
    pub subtitle: Option<String>,
    /// Whose icon it has, when `picture` is `None`.
    pub application: Option<Snowflake>,
    /// The address of its own picture: an album's cover, a series' poster.
    pub picture: Option<String>,
    pub badges: Vec<Badge>,
    /// For what goes on now: since when, in Unix milliseconds.
    pub since: Option<u64>,
}

/// What someone does right now, as cards: every activity of a presence but
/// the custom status.
pub fn doing(activities: &[Value]) -> Vec<Recent> {
    activities
        .iter()
        .filter_map(|activity| {
            let kind = activity["type"].as_u64().unwrap_or(0);
            let name = text(&activity["name"])?;
            let (details, state) = (text(&activity["details"]), text(&activity["state"]));
            let application = id(&activity["application_id"]);
            let picture = text(&activity["assets"]["large_image"]).and_then(|image| {
                if let Some(external) = image.strip_prefix("mp:") {
                    Some(format!("https://media.discordapp.net/{external}"))
                } else if let Some(cover) = image.strip_prefix("spotify:") {
                    Some(format!("https://i.scdn.co/image/{cover}"))
                } else if image.bytes().all(|digit| digit.is_ascii_digit()) {
                    Some(format!("https://cdn.discordapp.com/app-assets/{}/{image}.png?size=160", application?))
                } else {
                    None
                }
            });
            let (title, lines, sign, verb) = match kind {
                1 => (name, [details, state], Sign::Screen, "Streaming"),
                // The song is what counts, then who sings it.
                2 => (details.unwrap_or(name), [state, None], Sign::Music, "Listening"),
                3 => (details.unwrap_or(name), [state, None], Sign::Screen, "Watching"),
                4 => return None,
                5 => (name, [details, state], Sign::Trophy, "Competing"),
                _ => (name, [details, state], Sign::Game, "Playing"),
            };
            let verb = match kind {
                2 | 3 if title != name => format!("{verb} {} {name}", if kind == 2 { "to" } else { "on" }),
                _ => verb.to_owned(),
            };
            let lines: Vec<&str> = lines.into_iter().flatten().collect();
            Some(Recent {
                id: activity["id"].as_str().unwrap_or_default().to_owned(),
                title: title.to_owned(),
                subtitle: (!lines.is_empty()).then(|| lines.join("\n")),
                application,
                picture,
                badges: vec![Badge { sign, text: verb }],
                since: activity["timestamps"]["start"]
                    .as_u64()
                    .or_else(|| activity["timestamps"]["start"].as_str()?.parse().ok())
                    .or_else(|| activity["created_at"].as_u64()),
            })
        })
        .collect()
}

/// `1:02:03` from `since` to `now_ms`.
pub fn running(since: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(since) / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn id(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

fn made_ms(id: &Value) -> Option<u64> {
    const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
    Some((id.as_str()?.parse::<u64>().ok()? >> 22) + DISCORD_EPOCH_MS)
}

/// `3h ago`, as short as the web client says it.
fn ago(passed: f64) -> String {
    let round = |unit: f64| (passed / unit).round() as u64;
    if passed < MINUTE {
        format!("{}s ago", (passed / SECOND) as u64)
    } else if passed < HOUR {
        format!("{}m ago", round(MINUTE))
    } else if passed < 12.0 * HOUR {
        format!("{}h ago", round(HOUR))
    } else if passed < 9.0 * DAY {
        format!("{}d ago", round(DAY).max(1))
    } else if passed < 4.0 * WEEK {
        format!("{}w ago", round(WEEK))
    } else {
        format!("{}mo ago", round(MONTH).max(1))
    }
}

fn returned(passed: f64) -> Option<String> {
    let (count, unit) = [(MONTH, "month"), (WEEK, "week"), (DAY, "day")]
        .into_iter()
        .map(|(unit, name)| ((passed / unit) as u64, name))
        .find(|(count, _)| *count > 0)?;
    Some(format!("Returning after {count} {unit}{}", if count == 1 { "" } else { "s" }))
}

/// `Season 1, Episode 9` as `S1 E9`.
fn episode(text: &str) -> Option<String> {
    let mut numbers = text.split(|c: char| !c.is_ascii_digit()).filter(|part| !part.is_empty());
    let (season, episode) = (numbers.next()?, numbers.next()?);
    text.contains(',').then(|| format!("S{season} E{episode}"))
}

/// Whether `entry` is one of the `activities` going on right now: those are
/// shown above, not as something that was.
fn goes_on(kind: u64, extra: &Value, activities: &[Value]) -> bool {
    activities.iter().any(|activity| match kind {
        number::HEARD => {
            activity["type"].as_u64() == Some(2)
                && activity["party"]["id"].as_str().is_some_and(|party| party.starts_with("spotify:"))
        }
        number::WATCHED => {
            activity["type"].as_u64() == Some(3)
                && text(&activity["details"]).is_some_and(|details| Some(details) == text(&extra["media_title"]))
        }
        _ => false,
    })
}

/// The cards for `outbox` (Discord's answer) at `now_ms`, for someone who is
/// doing `activities`.
pub fn recent(outbox: &Value, activities: &[Value], now_ms: u64) -> Vec<Recent> {
    let entries = outbox["entries"].as_array().map(Vec::as_slice).unwrap_or_default();
    entries.iter().filter_map(|entry| card(entry, activities, now_ms)).collect()
}

fn card(entry: &Value, activities: &[Value], now_ms: u64) -> Option<Recent> {
    // The inbox wraps an entry with its rank, the outbox does not.
    let entry = if entry["content"].is_object() { &entry["content"] } else { entry };
    let kind = entry["content_type"].as_u64()?;
    let extra = &entry["extra"];
    let traits = entry["traits"].as_array().map(Vec::as_slice).unwrap_or_default();
    let of = |number: u64, field: &str| {
        traits.iter().find(|found| found["type"].as_u64() == Some(number)).map(|found| &found[field])
    };
    let set = |number, field| of(number, field).and_then(Value::as_bool).unwrap_or(false);
    let past = |at: &Value| {
        at.as_str().and_then(crate::time::iso_to_unix_millis).is_some_and(|at| at < now_ms)
    };
    if (set(number::LIVE, "is_live") && !past(&entry["expires_at"])) || goes_on(kind, extra, activities) {
        return None;
    }

    let application = id(&extra["application_id"]);
    let (title, subtitle, picture, sign) = match kind {
        number::PLAYED | number::TOP_GAME => (text(&extra["game_name"])?.to_owned(), None, None, Sign::Game),
        number::LAUNCHED => (text(&extra["activity_name"])?.to_owned(), None, None, Sign::App),
        number::HEARD => {
            let media = &extra["entries"].as_array()?.first()?["media"];
            let artists: Vec<&str> =
                media["artists"].as_array().into_iter().flatten().filter_map(|artist| text(&artist["name"])).collect();
            let picture = text(&media["image_url"]).map(str::to_owned);
            (
                text(&media["title"])?.to_owned(),
                (!artists.is_empty()).then(|| artists.join(", ")),
                picture,
                Sign::Music,
            )
        }
        number::WATCHED => (
            text(&extra["media_title"])?.to_owned(),
            text(&extra["media_subtitle"]).map(str::to_owned),
            text(&extra["media_assets_large_image"]).and_then(|image| {
                Some(format!("https://media.discordapp.net/{}", image.strip_prefix("mp:")?))
            }),
            Sign::Screen,
        ),
        _ => return None,
    };

    let mut badges = Vec::new();
    let mut badge = |sign, text: String| badges.push(Badge { sign, text });
    let since = |then: u64| now_ms.saturating_sub(then) as f64;
    let made = made_ms(&entry["id"]);
    let seconds = of(number::DURATION, "duration_seconds").and_then(Value::as_f64).unwrap_or(0.0);
    let hours = (seconds * SECOND / HOUR).round() as u64;
    if kind == number::TOP_GAME {
        if hours > 0 {
            badge(Sign::Trophy, format!("{hours}h this week"));
        }
    } else if let Some(made) = made {
        badge(sign, ago(since(made)));
    }
    if kind == number::WATCHED
        && let Some(episode) = text(&extra["media_assets_large_text"]).and_then(episode)
    {
        badge(Sign::Episode, episode);
    }
    if matches!(kind, number::PLAYED | number::LAUNCHED) {
        if made_ms(&extra["application_id"]).is_some_and(|made| since(made) < 8.0 * DAY) {
            badge(Sign::NewRelease, "New Release".to_owned());
        }
        if kind == number::PLAYED {
            if set(number::FIRST_TIME, "first_time") {
                badge(Sign::NewPlayer, "New Player".to_owned());
            }
            if let Some(days) = of(number::STREAK, "streak_count_days").and_then(Value::as_u64)
                && days >= 3
                && made.is_some_and(|made| since(made) <= 48.0 * HOUR)
            {
                badge(Sign::Streak, format!("{days}x Streak"));
            }
        }
        if of(number::TRENDING, "trending").and_then(Value::as_u64).is_some_and(|trend| trend != 0) {
            badge(Sign::Trending, "Trending".to_owned());
        }
        if kind == number::PLAYED
            && let Some(text) = of(number::RETURNED, "resurrected_last_played")
                .and_then(Value::as_str)
                .and_then(crate::time::iso_to_unix_millis)
                .and_then(|then| returned(since(then)))
        {
            badge(Sign::Returned, text);
        }
        if set(number::MARATHON, "marathon") && hours > 0 {
            badge(Sign::Marathon, format!("{hours}h Marathon"));
        }
    }
    Some(Recent { id: entry["id"].as_str()?.to_owned(), title, subtitle, application, picture, badges, since: None })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: u64 = 1_780_000_000_000;

    fn made(before: f64) -> String {
        ((NOW - before as u64 - 1_420_070_400_000) << 22).to_string()
    }

    fn texts(card: &Recent) -> Vec<&str> {
        card.badges.iter().map(|badge| badge.text.as_str()).collect()
    }

    #[test]
    fn games_songs_and_series_read_as_in_the_web_client() {
        let outbox = json!({"entries": [
            {"id": made(3.0 * HOUR), "content_type": 5, "traits": [], "extra": {"entries": [
                {"media": {"title": "Pay & Display", "artists": [{"name": "Lovejoy"}], "image_url": "https://i.scdn.co/image/a"}}]}},
            {"id": made(4.0 * DAY), "content_type": 1, "traits": [{"type": 2, "duration_seconds": 600}, {"type": 1, "first_time": true}],
                "extra": {"game_name": "Playrooms", "application_id": "1000"}},
            {"id": made(9.0 * DAY), "content_type": 1, "traits": [{"type": 2, "duration_seconds": 14_300}, {"type": 6, "marathon": true},
                {"type": 8, "streak_count_days": 5}], "extra": {"game_name": "Island Beekeeper", "application_id": "1001"}},
            {"id": made(14.0 * DAY), "content_type": 1, "traits": [{"type": 9, "trending": 1}, {"type": 1, "first_time": true}],
                "extra": {"game_name": "Drunken Goddess Reflux", "application_id": "1002"}},
            {"id": made(DAY), "content_type": 2, "traits": [], "extra": {"media_title": "Overgeared", "media_subtitle": "Comrades",
                "media_assets_large_image": "mp:external/x/https/example.org/a.png", "media_assets_large_text": "Season 1, Episode 9"}},
            {"id": "1", "content_type": 6, "traits": [], "extra": {"artist": {"name": "not among them"}}}
        ]});
        let cards = recent(&outbox, &[], NOW);
        assert_eq!(cards.iter().map(|card| card.title.as_str()).collect::<Vec<_>>(),
            ["Pay & Display", "Playrooms", "Island Beekeeper", "Drunken Goddess Reflux", "Overgeared"]);
        assert_eq!((cards[0].subtitle.as_deref(), texts(&cards[0])), (Some("Lovejoy"), vec!["3h ago"]));
        assert_eq!(texts(&cards[1]), ["4d ago", "New Player"]);
        assert_eq!(texts(&cards[2]), ["1w ago", "4h Marathon"], "an old streak is over");
        assert_eq!(texts(&cards[3]), ["2w ago", "New Player", "Trending"]);
        assert_eq!(texts(&cards[4]), ["1d ago", "S1 E9"]);
        assert_eq!(cards[4].picture.as_deref(), Some("https://media.discordapp.net/external/x/https/example.org/a.png"));
        assert_eq!(cards[1].application, Some(Snowflake::new(1000)));
    }

    #[test]
    fn what_goes_on_now_is_not_recent() {
        let live = |expires: Option<&str>| json!({"entries": [{"id": made(HOUR), "content_type": 1, "expires_at": expires,
            "traits": [{"type": 3, "is_live": true}, {"type": 8, "streak_count_days": 4}],
            "extra": {"game_name": "Game", "application_id": "5"}}]});
        assert!(recent(&live(None), &[], NOW).is_empty());
        let over = recent(&live(Some("2020-01-01T00:00:00+00:00")), &[], NOW);
        assert_eq!(texts(&over[0]), ["1h ago", "4x Streak"]);
        let song = json!({"entries": [{"id": made(HOUR), "content_type": 5, "traits": [],
            "extra": {"entries": [{"media": {"title": "Song"}}]}}]});
        assert_eq!(recent(&song, &[], NOW).len(), 1);
        assert!(recent(&song, &[json!({"type": 2, "party": {"id": "spotify:1"}})], NOW).is_empty());
    }

    #[test]
    fn what_goes_on_has_its_picture_and_its_time() {
        let cards = doing(&[
            json!({"type": 4, "name": "Custom Status", "state": "hi"}),
            json!({"type": 0, "name": "Celeste", "application_id": "5", "details": "Chapter 7", "state": "B-Side",
                "assets": {"large_image": "77"}, "timestamps": {"start": NOW - 3_723_000}}),
            json!({"type": 2, "name": "Spotify", "details": "Song", "state": "Band", "assets": {"large_image": "spotify:abc"}}),
            json!({"type": 0, "name": "Bare", "assets": {"large_image": "a-name"}}),
        ]);
        assert_eq!(cards.len(), 3);
        assert_eq!((cards[0].title.as_str(), cards[0].subtitle.as_deref()), ("Celeste", Some("Chapter 7\nB-Side")));
        assert_eq!(cards[0].picture.as_deref(), Some("https://cdn.discordapp.com/app-assets/5/77.png?size=160"));
        assert_eq!(running(cards[0].since.unwrap(), NOW), "1:02:03");
        assert_eq!((cards[1].title.as_str(), texts(&cards[1])), ("Song", vec!["Listening to Spotify"]));
        assert_eq!(cards[1].picture.as_deref(), Some("https://i.scdn.co/image/abc"));
        assert_eq!((cards[2].picture.as_deref(), cards[2].since), (None, None));
    }

    #[test]
    fn nothing_odd_from_an_odd_answer() {
        for odd in [json!(null), json!({"entries": null}), json!({"entries": [{}, {"content_type": 1}, {"content_type": 5, "extra": {"entries": []}}, 3]})] {
            assert!(recent(&odd, &[], NOW).is_empty());
        }
        assert_eq!(returned(65.0 * DAY).as_deref(), Some("Returning after 2 months"));
        assert_eq!(returned(HOUR), None);
    }
}
