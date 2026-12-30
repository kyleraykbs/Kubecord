//! What an effect or a frame of a profile is made of, from Discord's shop:
//! pictures, where each goes and when it plays.

use std::time::Duration;

use kc_core::Snowflake;
use kc_http::cdn;
use serde::Serialize;
use serde_json::Value;

/// Where in the scene a picture goes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Place {
    /// All of it, the picture cut to fit.
    Fill,
    /// All of it, cut to an avatar's shape.
    Face,
    /// Around it: this many times its size.
    Around(f32),
    /// As wide as it, from the top, moved by this much.
    Top { x: f32, y: f32 },
    /// A piece of a frame, which is wider than the scene by `beside` on each
    /// side and higher by `above` and `below`, for each unit of its width.
    Frame { piece: Piece, at: Anchor, only_tall: bool, beside: f32, above: f32, below: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Piece {
    Staple,
    Rail,
    Border,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Anchor {
    Top,
    Middle,
    Bottom,
}

/// When a picture of an effect plays. Without one it plays all the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub start: Duration,
    pub lasts: Duration,
    /// Plays again and again, with this long between.
    pub again: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// What moves, if it does.
    pub moving: Option<String>,
    /// Shown while that does not play.
    pub still: Option<String>,
    pub place: Place,
    pub timing: Option<Timing>,
}

fn milliseconds(value: &Value) -> Option<Duration> {
    value.as_f64().filter(|time| time.is_finite() && *time >= 0.0).map(|time| Duration::from_secs_f64(time / 1000.0))
}

/// Discord waits this long after the profile opened.
const FIRST: Duration = Duration::from_millis(500);

/// The pictures of an effect, the lowest first. `still` has the one picture
/// for people who want no motion; `pick` picks one of so many.
pub fn effect_layers(product: &Value, still: bool, pick: impl FnOnce(usize) -> usize) -> Option<Vec<Layer>> {
    let item = product["items"].as_array()?.iter().find(|item| item["effects"].is_array())?;
    if still {
        let picture = item["reducedMotionSrc"].as_str()?.to_owned();
        return Some(vec![Layer { moving: None, still: Some(picture), place: Place::Top { x: 0.0, y: 0.0 }, timing: None }]);
    }
    let mut parts: Vec<&Value> = item["effects"].as_array()?.iter().collect();
    parts.sort_by_key(|part| part["zIndex"].as_i64().unwrap_or(0));
    // The same one of the choices for every part, as they belong together.
    let choices = parts.iter().filter_map(|part| part["randomizedSources"].as_array().map(Vec::len)).filter(|many| *many > 0).min();
    let choice = choices.map_or(0, |many| pick(many).min(many - 1));
    let layers: Vec<Layer> = parts
        .into_iter()
        .filter_map(|part| {
            let source = part["randomizedSources"][choice]["src"].as_str().or_else(|| part["src"].as_str())?;
            let at = |side: &str| part["position"][side].as_f64().unwrap_or(0.0) as f32;
            let lasts = milliseconds(&part["duration"]).unwrap_or_default();
            let again = part["loop"].as_bool().unwrap_or(false).then(|| milliseconds(&part["loopDelay"]).unwrap_or_default());
            Some(Layer {
                moving: Some(source.to_owned()),
                still: None,
                place: Place::Top { x: at("x"), y: at("y") },
                timing: Some(Timing { start: FIRST + milliseconds(&part["start"]).unwrap_or_default(), lasts, again }),
            })
        })
        .filter(|layer| layer.timing.is_some_and(|timing| !timing.lasts.is_zero() || timing.again == Some(Duration::ZERO)))
        .collect();
    (!layers.is_empty()).then_some(layers)
}

/// The pictures of a frame: those behind the card, and those before it.
pub fn frame_layers(sku: Snowflake, product: &Value) -> Option<(Vec<Layer>, Vec<Layer>)> {
    let item = product["items"].as_array()?.iter().find(|item| item["layers"].is_array())?;
    let number = |names: [&str; 2], usual: f64| names.iter().find_map(|name| item[*name].as_f64()).unwrap_or(usual) as f32;
    let width = number(["inner_width", "innerWidth"], 1200.0).max(1.0);
    let beside = number(["overflow_horizontal", "overflowHorizontal"], 56.0) / width;
    let above = number(["overflow_top", "overflowTop"], 304.0) / width;
    let below = number(["overflow_bottom", "overflowBottom"], 212.0) / width;
    let (mut behind, mut before) = (Vec::new(), Vec::new());
    for part in item["layers"].as_array()? {
        let (Some(id), Some(kind)) = (part["id"].as_str(), part["type"].as_str()) else { continue };
        let piece = match kind {
            "staple" => Piece::Staple,
            "rail" => Piece::Rail,
            "border" => Piece::Border,
            _ => continue,
        };
        let at = match part["anchor"].as_str() {
            Some("top") => Anchor::Top,
            Some("bottom") => Anchor::Bottom,
            _ => Anchor::Middle,
        };
        // The card ends with the window, so there is no room below it.
        if piece == Piece::Staple && at == Anchor::Bottom {
            continue;
        }
        let only_tall = part["responsive"].as_bool().unwrap_or(false);
        let layer = Layer {
            moving: None,
            still: Some(cdn::shop_picture(sku, Some(id), false)),
            place: Place::Frame { piece, at, only_tall, beside, above, below },
            timing: None,
        };
        if part["order"].as_str() == Some("back") { behind.push(layer) } else { before.push(layer) }
    }
    (!behind.is_empty() || !before.is_empty()).then_some((behind, before))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_effect_opens_once_and_then_goes_on() {
        let product = json!({"items": [{"type": 1, "reducedMotionSrc": "still", "effects": [
            {"src": "idle", "loop": true, "loopDelay": 0, "duration": 4000, "start": 3000, "position": {"x": 0, "y": 0}, "zIndex": 101},
            {"src": "intro", "loop": false, "loopDelay": 0, "duration": 3000, "start": 0, "position": {"x": 0, "y": -5}, "zIndex": 100},
            {"src": "never", "loop": false, "duration": 0, "start": 0},
        ]}]});
        let layers = effect_layers(&product, false, |_| 0).unwrap();
        let names: Vec<_> = layers.iter().filter_map(|layer| layer.moving.as_deref()).collect();
        assert_eq!(names, ["intro", "idle"]);
        assert_eq!(layers[0].place, Place::Top { x: 0.0, y: -5.0 });
        let time = Duration::from_millis;
        assert_eq!(layers[0].timing, Some(Timing { start: time(500), lasts: time(3000), again: None }));
        assert_eq!(layers[1].timing, Some(Timing { start: time(3500), lasts: time(4000), again: Some(Duration::ZERO) }));
        let still = effect_layers(&product, true, |_| 0).unwrap();
        assert!(still.len() == 1 && still[0].moving.is_none());
        assert_eq!(effect_layers(&json!({"items": []}), false, |_| 0), None);
    }

    #[test]
    fn a_frame_has_a_part_behind_the_card_and_one_before_it() {
        let product = json!({"items": [{"type": 3, "inner_width": 1200, "overflow_top": 300, "overflow_horizontal": 60, "layers": [
            {"id": "1", "type": "staple", "order": "front", "anchor": "top", "responsive": false},
            {"id": "2", "type": "staple", "order": "front", "anchor": "bottom", "responsive": false},
            {"id": "3", "type": "border", "order": "back", "anchor": "center"},
            {"id": "4", "type": "something new", "order": "back"},
        ]}]});
        let (behind, before) = frame_layers(Snowflake::new(9), &product).unwrap();
        assert_eq!((behind.len(), before.len()), (1, 1));
        assert_eq!(before[0].still.as_deref(), Some("https://cdn.discordapp.com/media/v1/collectibles-shop/9/1/static"));
        let Place::Frame { above, beside, .. } = before[0].place else { panic!() };
        assert_eq!((above, beside), (0.25, 0.05));
    }
}
