//! What someone does now and did lately, and the Board they made of their
//! games. What is shown and in which words is `kc_state::recent` and
//! `kc_state::board`; the names and pictures of apps and games are asked for
//! once each, all that are missing in one request.

use kc_http::{HttpClient, cdn};
use kc_state::board::{self, GameInfo, Widget};
use kc_state::recent::{self, Recent, Sign};
use serde::Serialize;

use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Card {
    title: String,
    subtitle: Option<String>,
    picture: Option<String>,
    badges: Vec<Badge>,
    since: Option<u64>,
}

#[derive(Serialize)]
struct Badge {
    sign: &'static str,
    text: String,
}

fn sign(sign: Sign) -> &'static str {
    match sign {
        Sign::Game => "game",
        Sign::App => "app",
        Sign::Music => "music",
        Sign::Screen => "screen",
        Sign::NewRelease => "newRelease",
        Sign::NewPlayer => "newPlayer",
        Sign::Streak => "streak",
        Sign::Trending => "trending",
        Sign::Returned => "returned",
        Sign::Marathon => "marathon",
        Sign::Trophy => "trophy",
        Sign::Episode => "episode",
    }
}

/// Apps or games by their number; none for those asked for that have not
/// come (yet).
pub(super) type Known = HashMap<Snowflake, Option<GameInfo>>;

fn icon(info: &GameInfo) -> Option<String> {
    Some(cdn::app_icon(info.id, info.icon.as_deref()?, 128))
}

fn cards(cards: Vec<Recent>, apps: &Known) -> Value {
    to_json(
        cards
            .into_iter()
            .map(|card| Card {
                picture: card.picture.or_else(|| icon(apps.get(&card.application?)?.as_ref()?)),
                title: card.title,
                subtitle: card.subtitle,
                badges: card.badges.into_iter().map(|badge| Badge { sign: sign(badge.sign), text: badge.text }).collect(),
                since: card.since,
            })
            .collect::<Vec<_>>(),
    )
}

fn drawn(widgets: &[Widget], games: &Known) -> Value {
    let shown = |widget: &Widget| {
        let games: Vec<Value> = widget
            .games
            .iter()
            .map(|game| {
                let info = games.get(&game.id).and_then(Option::as_ref);
                json!({
                    "name": info.map_or("Unknown game", |info| &info.name),
                    "cover": info.and_then(|info| info.cover.clone().or_else(|| icon(info))),
                    // Only an icon: not to be stretched over the tile.
                    "small": info.is_some_and(|info| info.cover.is_none()),
                    "made": info.and_then(|info| info.made.as_deref()),
                    "about": info.and_then(|info| info.about.as_deref()),
                    "themes": info.map(|info| info.themes.join(", ")).filter(|themes| !themes.is_empty()),
                    "comment": game.comment,
                    "tags": game.tags,
                })
            })
            .collect();
        json!({"title": widget.kind.title(), "lines": widget.kind.in_lines(), "games": games})
    };
    Value::Array(widgets.iter().map(shown).collect())
}

/// Those of `wanted` not asked for yet, each once; they are now.
fn missing(known: &mut Known, wanted: impl Iterator<Item = Snowflake>) -> Vec<Snowflake> {
    let mut missing = Vec::new();
    for id in wanted {
        known.entry(id).or_insert_with(|| {
            missing.push(id);
            None
        });
    }
    missing
}

/// The `apps` of an answer to `GET /applications/public`.
fn apps(answer: &Value) -> Vec<GameInfo> {
    let read = |app: &Value| {
        Some(GameInfo {
            id: app["id"].as_str()?.parse().ok()?,
            name: app["name"].as_str().unwrap_or_default().to_owned(),
            icon: app["icon"].as_str().map(str::to_owned),
            ..GameInfo::default()
        })
    };
    answer.as_array().into_iter().flatten().filter_map(read).collect()
}

/// What Discord said someone did lately.
pub(super) enum Lately {
    Asked,
    Here(Value),
    Failed,
}

impl Shared {
    /// Adds to a drawn profile what `user` does and did, and the Board in
    /// `answer`; gives what must be asked for to draw them whole.
    pub(super) fn add_doing(
        state: &kc_state::State,
        user: Snowflake,
        lately: &Lately,
        answer: Option<&Value>,
        shop: &mut nitro::Shop,
        to: &mut Value,
    ) -> Missing {
        let activities = state.presence(user).map(|presence| presence.activities.as_slice()).unwrap_or_default();
        // Activities of someone who left stay in their last presence.
        let activities = if state.dot_status(user) == "offline" { &[] } else { activities };
        let now = recent::doing(activities);
        let past = match lately {
            Lately::Here(outbox) => Some(recent::recent(outbox, activities, kc_state::time::unix_millis_now())),
            Lately::Asked | Lately::Failed => None,
        };
        let pictureless = now.iter().chain(past.iter().flatten()).filter(|card| card.picture.is_none());
        let widgets = answer.map(board::widgets).unwrap_or_default();
        let missing = Missing {
            apps: missing(&mut shop.apps, pictureless.filter_map(|card| card.application)),
            games: missing(&mut shop.games, widgets.iter().flat_map(|widget| &widget.games).map(|game| game.id)),
        };
        to["doing"] = cards(now, &shop.apps);
        to["recent"] = past.map_or(Value::Null, |past| cards(past, &shop.apps));
        to["recentFailed"] = Value::Bool(matches!(lately, Lately::Failed));
        to["board"] = drawn(&widgets, &shop.games);
        missing
    }

    /// Asks for those apps and games; the open profile is drawn again then.
    pub(super) fn ask_missing(self: &Arc<Self>, http: &HttpClient, missing: Missing) {
        if !missing.apps.is_empty() {
            let (http, shared) = (http.clone(), self.clone());
            self.runtime.spawn(async move {
                if let Ok(answer) = http.public_applications(&missing.apps).await {
                    shared.lock().shop.apps.extend(apps(&answer).into_iter().map(|app| (app.id, Some(app))));
                    shared.mark(changed::PROFILE);
                }
            });
        }
        if !missing.games.is_empty() {
            let (http, shared) = (http.clone(), self.clone());
            self.runtime.spawn(async move {
                if let Ok(answer) = http.games(&missing.games).await {
                    shared.lock().shop.games.extend(board::games(&answer).into_iter().map(|game| (game.id, Some(game))));
                    shared.mark(changed::PROFILE);
                }
            });
        }
    }
}

pub(super) struct Missing {
    apps: Vec<Snowflake>,
    games: Vec<Snowflake>,
}

#[cfg(test)]
mod tests {
    use super::super::people_tests::Phone;
    use super::*;

    #[test]
    fn a_profile_has_what_someone_does_did_and_put_on_their_board() {
        let id = |hours: u64| Snowflake::from_unix_millis(kc_state::time::unix_millis_now() - hours * 3_600_000, 0).to_string();
        let phone = Phone::new(1301, vec![
            ("GET /users/2/profile", json!({"user": {"id": "2", "username": "ann"}, "user_profile": {}, "widgets": [
                {"id": "1", "data": {"type": "favorite_games", "games": [{"game_id": "71", "comment": "Never bored", "tags": ["obsessed"]}]}},
                {"id": "2", "data": {"type": "played_games", "games": [{"game_id": "71"}, {"game_id": "72"}]}}]})),
            ("GET /content-inventory/users/2/outbox", json!({"entries": [
                {"id": id(3), "content_type": 1, "traits": [{"type": 1, "first_time": true}], "extra": {"game_name": "Celeste", "application_id": "61"}},
                {"id": id(30), "content_type": 1, "traits": [], "extra": {"game_name": "Tetris", "application_id": "62"}}]})),
            ("GET /applications/public", json!([{"id": "61", "name": "Celeste", "icon": "ab"}, {"id": "62", "name": "Tetris", "icon": null}])),
            ("GET /games", json!([{"id": "71", "name": "Chess", "description": "Two armies.", "first_release_date": "1475-01-01", "themes": ["War", "Board"], "media": {"cover_url": "https://x/cover"}}, {"id": "72", "name": "Go", "icon_hash": "cd"}])),
        ]);
        let whole = || phone.ask(json!({"do": "profile"}));
        phone.ask(json!({"do": "openProfile", "user": "2", "server": null}));
        assert_eq!((&whole()["doing"][0]["title"], &whole()["doing"][0]["badges"][0]), (&json!("A Song"), &json!({"sign": "music", "text": "Listening to Spotify"})));
        Phone::wait("the games and apps", || {
            let whole = whole();
            whole["board"][0]["games"][0]["name"] == "Chess" && whole["recent"][0]["picture"].is_string()
        });
        let whole = whole();
        assert_eq!(whole["recent"][0]["badges"], json!([{"sign": "game", "text": "3h ago"}, {"sign": "newPlayer", "text": "New Player"}]));
        assert_eq!((&whole["recent"][1]["title"], &whole["recent"][1]["picture"]), (&json!("Tetris"), &Value::Null));
        let board = &whole["board"];
        assert_eq!((&board[0]["title"], &board[0]["lines"], &board[1]["lines"]), (&json!("Favorite game"), &json!(true), &json!(false)));
        assert_eq!(board[0]["games"][0], json!({"name": "Chess", "cover": "https://x/cover", "small": false, "made": "1475", "about": "Two armies.", "themes": "War, Board", "comment": "Never bored", "tags": ["Obsessed"]}));
        assert!(board[1]["games"][1]["cover"].as_str().unwrap().contains("/app-icons/72/cd"));
        assert_eq!((&board[1]["games"][1]["small"], &board[1]["games"][1]["about"]), (&json!(true), &Value::Null));
        // Each thing once, and all that were missing together.
        let asked = phone.asked.lock().unwrap().clone();
        let of = |start: &str| asked.iter().filter(|asked| asked.starts_with(start)).cloned().collect::<Vec<_>>();
        assert_eq!(of("GET /applications/public"), ["GET /applications/public?application_ids=61&application_ids=62"]);
        assert_eq!(of("GET /games"), ["GET /games?game_ids=71&game_ids=72"]);
        assert_eq!(of("GET /content-inventory").len(), 1);
    }
}
