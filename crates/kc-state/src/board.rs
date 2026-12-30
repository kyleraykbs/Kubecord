//! The Board of a profile: the widgets someone put on it, as the profile's
//! `widgets` list them. The names and covers of the games come separately.

use kc_core::Snowflake;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Favorite,
    Current,
    WantToPlay,
    Played,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Favorite => "Favorite game",
            Self::Current => "Games in rotation",
            Self::WantToPlay => "Want to play",
            Self::Played => "Games I like",
        }
    }

    /// Whether each game has a line of its own, with what they say about it,
    /// or only its cover among others.
    pub fn in_lines(self) -> bool {
        matches!(self, Self::Favorite | Self::Current)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub id: Snowflake,
    pub comment: Option<String>,
    /// In words, as Discord's window has them.
    pub tags: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    pub kind: Kind,
    pub games: Vec<Game>,
}

/// A game's name and pictures, from `GET /games`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    pub id: Snowflake,
    pub name: String,
    pub cover: Option<String>,
    pub icon: Option<String>,
    pub about: Option<String>,
    /// Who made it and the year it came out: "ConcernedApe · 2016".
    pub made: Option<String>,
    pub themes: Vec<String>,
}

fn tag(name: &str) -> Option<&'static str> {
    Some(match name {
        "better_than_you" => "Better than you",
        "casual" => "Casual",
        "intermediate" => "Intermediate",
        "expert" => "Expert",
        "skilled" => "Skilled",
        "master" => "Master",
        "love_it" => "Love it",
        "obsessed" => "Obsessed",
        "kind_of_love_it" => "Kind of love it",
        "kind_of_hate_it" => "Kind of hate it",
        "rage_quitting" => "Rage quitting",
        "open_to_play" => "Open to play",
        "open_to_teach" => "Open to teach",
        "looking_for_group" | "lfg" => "Looking for group",
        "looking_for_tips" => "Looking for tips",
        "looking_to_discuss" => "Looking to discuss",
        "looking_to_learn" => "Looking to learn",
        "noob" => "n00b",
        "learning_the_ropes" => "Learning the ropes",
        "getting_good" => "Getting good",
        "like_it" => "Like it",
        "frustrated" => "Frustrated",
        "too_easy" => "Too easy",
        _ => return None,
    })
}

fn id(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The widgets of `profile` that hold a game, in the order they stand.
pub fn widgets(profile: &Value) -> Vec<Widget> {
    list(&profile["widgets"])
        .filter_map(|widget| {
            let kind = match widget["data"]["type"].as_str()? {
                "favorite_games" => Kind::Favorite,
                "current_games" => Kind::Current,
                "want_to_play_games" => Kind::WantToPlay,
                "played_games" => Kind::Played,
                _ => return None,
            };
            let mut games: Vec<Game> = Vec::new();
            for game in list(&widget["data"]["games"]) {
                let Some(id) = id(&game["game_id"]) else { continue };
                if games.iter().all(|known| known.id != id) {
                    games.push(Game {
                        id,
                        comment: game["comment"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned),
                        tags: list(&game["tags"]).filter_map(|name| tag(name.as_str()?)).collect(),
                    });
                }
            }
            if kind == Kind::Favorite {
                games.truncate(1);
            }
            (!games.is_empty()).then_some(Widget { kind, games })
        })
        .collect()
}

/// A game's cover: by its address, or by the hash of one Discord keeps.
fn cover(id: Snowflake, media: &Value) -> Option<String> {
    let by_hash = |hash: &str| format!("https://cdn.discordapp.com/app-icons/{id}/{hash}.webp?size=256&keep_aspect_ratio=true");
    let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    let value = text(&media["cover"]["value"]);
    match media["cover"]["type"].as_str() {
        Some("url") if value.is_some() => value,
        Some("hash") if value.is_some() => value.as_deref().map(by_hash),
        _ => text(&media["cover_url"]).or_else(|| text(&media["cover_hash"]).as_deref().map(by_hash)),
    }
}

fn made(game: &Value) -> Option<String> {
    const DEVELOPER: u64 = 2;
    let maker = list(&game["companies"])
        .find(|company| list(&company["roles"]).any(|role| role.as_u64() == Some(DEVELOPER)))
        .and_then(|company| company["name"].as_str());
    let year = game["first_release_date"].as_str().and_then(|date| date.get(..4));
    let parts: Vec<&str> = [maker, year].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The games of an answer to `GET /games`.
pub fn games(answer: &Value) -> Vec<GameInfo> {
    list(answer)
        .filter_map(|game| {
            let id = id(&game["id"])?;
            Some(GameInfo {
                id,
                name: game["name"].as_str()?.to_owned(),
                cover: cover(id, &game["media"]),
                icon: game["icon_hash"].as_str().map(str::to_owned),
                about: game["description"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned),
                made: made(game),
                themes: list(&game["themes"]).filter_map(|theme| Some(theme.as_str()?.to_owned())).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_board_is_read_in_its_order() {
        let profile = json!({"widgets": [
            {"id": "1", "data": {"type": "played_games", "games": [
                {"game_id": "5", "comment": null, "tags": []}, {"game_id": "5"}, {"game_id": "6"}]}},
            {"id": "2", "data": {"type": "favorite_games", "games": [
                {"game_id": "7", "comment": " the best ", "tags": ["love_it", "unheard_of", "noob"]}, {"game_id": "8"}]}},
            {"id": "3", "data": {"type": "application", "application_id": "9"}},
            {"id": "4", "data": {"type": "want_to_play_games", "games": []}}
        ]});
        let board = widgets(&profile);
        assert_eq!(board.iter().map(|widget| widget.kind.title()).collect::<Vec<_>>(), ["Games I like", "Favorite game"]);
        assert_eq!(board[0].games.len(), 2, "each game once");
        assert_eq!(board[1].games, [Game { id: Snowflake::new(7), comment: Some("the best".to_owned()), tags: vec!["Love it", "n00b"] }]);
        assert!(widgets(&json!({})).is_empty() && widgets(&json!({"widgets": null})).is_empty());
    }

    #[test]
    fn a_cover_kept_by_its_hash_is_found() {
        let found = games(&json!([{"id": "5", "name": "Valley", "icon_hash": "a", "description": " Farm. ",
            "companies": [{"name": "Seller", "roles": [1]}, {"name": "Maker", "roles": [1, 2]}],
            "first_release_date": "2016-02-26T00:00:00+00:00", "themes": ["Sandbox"],
            "media": {"cover_hash": "ff", "cover": {"type": "hash", "value": "ff"}}}]));
        assert_eq!(found[0].cover.as_deref(), Some("https://cdn.discordapp.com/app-icons/5/ff.webp?size=256&keep_aspect_ratio=true"));
        assert_eq!((found[0].made.as_deref(), found[0].about.as_deref()), (Some("Maker · 2016"), Some("Farm.")));
        assert_eq!(found[0].themes, ["Sandbox"]);
    }

    #[test]
    fn a_game_without_a_cover_still_has_a_name() {
        let found = games(&json!([{"id": "5", "name": "Game", "icon_hash": "a", "media": {"cover_url": "https://x/y"}}, {"id": "6", "name": "Other"}, {}]));
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].cover.as_deref(), found[1].cover.as_deref()), (Some("https://x/y"), None));
    }
}
