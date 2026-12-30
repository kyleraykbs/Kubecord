//! Discord's shop and the fonts of names: what a profile's effect and frame
//! are made of, and the server behind a tag. Each is asked for once, when
//! something shows that needs it, as on the desktop.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use kc_app::shop::{self, Layer, Place};
use kc_app::web_fonts::{self, NAME_FONTS};
use kc_http::cdn;
use serde::Serialize;

use super::*;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// The pictures of a profile's effect, or none yet: `shop` says when.
    /// With `still`, the one picture for people who want no motion.
    ProfileEffect { sku: Snowflake, still: bool },
    ProfileFrame { sku: Snowflake },
    /// The fonts of names that are on this phone, by their number; asks for
    /// those that are not, and `fonts` says when they are.
    NameFonts,
    /// The server behind a tag, or none yet: `shop` says when.
    ServerCard { server: Snowflake },
}

/// What could not be had is asked for again after this long.
const AGAIN: Duration = Duration::from_secs(600);

/// Something Discord was asked for.
enum Asked {
    Coming,
    Here(Arc<Value>),
    Missing(Instant),
}

/// What does not differ between accounts.
#[derive(Default)]
pub(super) struct Shop {
    products: HashMap<Snowflake, Asked>,
    /// Servers behind tags.
    servers: HashMap<Snowflake, Asked>,
    fonts_failed: Option<Instant>,
    /// Of what people do, and of the games on Boards.
    pub(super) apps: super::board::Known,
    pub(super) games: super::board::Known,
}

static FETCHING_FONTS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
enum Kind {
    Product,
    Server,
}

impl Shop {
    fn of(&mut self, kind: Kind) -> &mut HashMap<Snowflake, Asked> {
        match kind {
            Kind::Product => &mut self.products,
            Kind::Server => &mut self.servers,
        }
    }
}

/// A picture of a profile, as Kotlin draws it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Picture {
    url: String,
    #[serde(flatten)]
    place: Spot,
    /// In milliseconds; `again` is the pause before it plays again.
    start: u64,
    lasts: u64,
    again: Option<u64>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Spot {
    x: f32,
    y: f32,
    piece: Option<shop::Piece>,
    at: Option<shop::Anchor>,
    only_tall: bool,
}

fn drawn(layers: Vec<Layer>) -> Vec<Picture> {
    layers
        .into_iter()
        .filter_map(|layer| {
            let timing = layer.timing.unwrap_or_default();
            let millis = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
            Some(Picture {
                url: layer.moving.or(layer.still)?,
                place: match layer.place {
                    Place::Top { x, y } => Spot { x, y, ..Spot::default() },
                    Place::Frame { piece, at, only_tall, .. } => Spot { piece: Some(piece), at: Some(at), only_tall, ..Spot::default() },
                    _ => Spot::default(),
                },
                start: millis(timing.start),
                lasts: millis(timing.lasts),
                again: timing.again.map(millis),
            })
        })
        .collect()
}

impl Shared {
    pub(super) fn nitro_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::ProfileEffect { sku, still } => {
                let Some(product) = self.asked(Kind::Product, sku) else { return Value::Null };
                let pick = |many: usize| kc_state::time::unix_millis_now() as usize % many;
                json!({"pictures": drawn(shop::effect_layers(&product, still, pick).unwrap_or_default())})
            }
            Request::ProfileFrame { sku } => {
                let Some(product) = self.asked(Kind::Product, sku) else { return Value::Null };
                let (behind, before) = shop::frame_layers(sku, &product).unwrap_or_default();
                let room = behind.iter().chain(&before).find_map(|layer| match layer.place {
                    Place::Frame { beside, above, below, .. } => Some([beside, above, below]),
                    _ => None,
                });
                let [beside, above, below] = room.unwrap_or_default();
                json!({"behind": drawn(behind), "before": drawn(before), "beside": beside, "above": above, "below": below})
            }
            Request::ServerCard { server } => {
                let Some(profile) = self.asked(Kind::Server, server) else {
                    let missing = matches!(self.lock().shop.servers.get(&server), Some(Asked::Missing(_)));
                    return json!({"missing": missing});
                };
                let count = |key: &str| profile[key].as_u64().unwrap_or(0);
                json!({
                    "name": profile["name"].as_str().unwrap_or("Server"),
                    "icon": profile["icon_hash"].as_str().map(|hash| cdn::guild_icon(server, hash, 96)),
                    "online": count("online_count"),
                    "members": count("member_count"),
                    "about": profile["description"].as_str().unwrap_or(""),
                    "joined": self.draw(|session| Value::Bool(session.store.read(|state| state.guilds.contains_key(&server)))) == true,
                })
            }
            Request::NameFonts => self.name_fonts(),
        }
    }

    /// What is known of it; else asks, once.
    fn asked(self: &Arc<Self>, kind: Kind, id: Snowflake) -> Option<Arc<Value>> {
        let http = {
            let mut inner = self.lock();
            match inner.shop.of(kind).get(&id) {
                Some(Asked::Here(there)) => return Some(there.clone()),
                Some(Asked::Coming) => return None,
                Some(Asked::Missing(when)) if when.elapsed() < AGAIN => return None,
                _ => {}
            }
            let http = inner.session.as_ref()?.http.clone();
            inner.shop.of(kind).insert(id, Asked::Coming);
            http
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let answer = match kind {
                Kind::Product => http.shop_product(id).await,
                Kind::Server => http.guild_profile(id).await,
            };
            let there = match answer {
                Ok(answer) => Asked::Here(Arc::new(answer)),
                Err(error) => {
                    tracing::info!(%error, "something of a profile did not come");
                    Asked::Missing(Instant::now())
                }
            };
            shared.lock().shop.of(kind).insert(id, there);
            shared.mark(changed::SHOP);
        });
        None
    }

    fn name_fonts(self: &Arc<Self>) -> Value {
        let Some(dir) = web_fonts::font_dir() else { return Value::Null };
        let here: serde_json::Map<String, Value> = NAME_FONTS
            .iter()
            .filter_map(|font| {
                let file = web_fonts::name_font_file(&dir, font);
                file.exists().then(|| (font.id.to_string(), json!({"file": file, "weight": font.weight, "spacing": font.spacing})))
            })
            .collect();
        let waits = self.lock().shop.fonts_failed.is_some_and(|when| when.elapsed() < AGAIN);
        if here.len() < NAME_FONTS.len() && !waits && !FETCHING_FONTS.swap(true, Ordering::AcqRel) {
            let shared = self.clone();
            self.runtime.spawn(async move {
                if let Err(error) = web_fonts::download_name_fonts(dir.clone()).await {
                    tracing::warn!(%error, "the fonts of names did not come");
                }
                // One Discord no longer has is not asked for all the time.
                if NAME_FONTS.iter().any(|font| !web_fonts::name_font_file(&dir, font).exists()) {
                    shared.lock().shop.fonts_failed = Some(Instant::now());
                }
                FETCHING_FONTS.store(false, Ordering::Release);
                shared.mark(changed::FONTS);
            });
        }
        Value::Object(here)
    }
}

#[cfg(test)]
mod tests {
    use super::people_tests::Phone;
    use super::*;

    #[test]
    fn a_profile_with_nitro_has_all_of_it_and_the_shop_is_asked_once() {
        let phone = Phone::new(1101, vec![
            ("GET /users/2/profile", json!({
                "user": {"id": "2", "username": "ann", "banner": "a_beef", "avatar_decoration_data": {"asset": "a_1", "sku_id": "70"}},
                "user_profile": {"theme_colors": [0xffd6e0, 0xfff1c9], "collectibles": [{"type": 1, "sku_id": "71"}, {"type": 3, "sku_id": "72"}]},
                "guild_member_profile": {"theme_colors": [0x101030, 0x300010]}})),
            ("GET /collectibles-products/71", json!({"items": [{"reducedMotionSrc": "https://cdn.discordapp.com/still.png", "effects": [
                {"src": "https://cdn.discordapp.com/a.png", "duration": 2000, "start": 100, "loop": true, "loopDelay": 500, "position": {"x": 1, "y": 2}, "zIndex": 1}]}]})),
            ("GET /collectibles-products/72", json!({"items": [{"inner_width": 1000, "overflow_horizontal": 100, "overflow_top": 200, "overflow_bottom": 50,
                "layers": [{"id": "l1", "type": "rail", "order": "back"}, {"id": "l2", "type": "staple", "anchor": "top", "order": "front", "responsive": true}]}]})),
            ("GET /guilds/8/profile", json!({"name": "Far Away", "icon_hash": "aa", "online_count": 3, "member_count": 9, "description": "A place"})),
        ]);
        phone.store().apply("USER_UPDATE", &json!({"id": "1101", "username": "robin"}));
        phone.ask(json!({"do": "openProfile", "user": "2", "server": "5"}));
        let whole = || phone.ask(json!({"do": "profile"}));
        Phone::wait("the profile", || whole()["loading"] == false);
        let whole = whole();
        assert_eq!((&whole["global"]["theme"]["light"], &whole["server"]["theme"]["light"]), (&json!(true), &json!(false)));
        assert_eq!((&whole["global"]["effect"], &whole["server"]["frame"]), (&json!("71"), &json!("72")));
        assert!(whole["server"]["around"].as_str().unwrap().contains("/70/"));

        let effect = |still: bool| phone.ask(json!({"do": "profileEffect", "sku": "71", "still": still}));
        assert_eq!(effect(false), Value::Null, "on its way");
        Phone::wait("the effect", || !effect(false).is_null());
        assert_eq!(effect(false)["pictures"], json!([{"url": "https://cdn.discordapp.com/a.png", "x": 1.0, "y": 2.0, "piece": null, "at": null,
            "onlyTall": false, "start": 600, "lasts": 2000, "again": 500}]));
        assert_eq!(effect(true)["pictures"][0]["url"], "https://cdn.discordapp.com/still.png");
        let frame = || phone.ask(json!({"do": "profileFrame", "sku": "72"}));
        Phone::wait("the frame", || !frame().is_null());
        let frame = frame();
        assert_eq!((&frame["behind"][0]["piece"], &frame["before"][0]["at"], &frame["before"][0]["onlyTall"]), (&json!("Rail"), &json!("Top"), &json!(true)));
        assert!((frame["beside"].as_f64().unwrap() - 0.1).abs() < 1e-6);
        let card = || phone.ask(json!({"do": "serverCard", "server": "8"}));
        assert_eq!(card(), json!({"missing": false}));
        Phone::wait("the server", || card()["name"] == "Far Away");
        assert_eq!((&card()["members"], &card()["joined"]), (&json!(9), &json!(false)));
        let asked = phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("collectibles") || asked.contains("/guilds/8")).count();
        assert_eq!(asked, 3, "each once");
        assert!(phone.said.lock().unwrap().iter().any(|said| said["type"] == "changed" && said["what"].as_array().unwrap().contains(&json!("shop"))));
    }

    #[test]
    fn the_fonts_here_are_told_with_how_they_are_drawn() {
        let phone = Phone::new(1102, vec![]);
        // All of them, so none is asked for.
        let dir = web_fonts::font_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        for font in &NAME_FONTS {
            std::fs::write(web_fonts::name_font_file(&dir, font), "a font").unwrap();
        }
        let fonts = phone.ask(json!({"do": "nameFonts"}));
        assert_eq!(fonts.as_object().unwrap().len(), NAME_FONTS.len());
        assert_eq!((&fonts["12"]["weight"], &fonts["12"]["spacing"]), (&json!(600), &json!(30)));
        assert!(fonts["12"]["file"].as_str().unwrap().ends_with("fonts/name-12.ttf"));
    }
}
