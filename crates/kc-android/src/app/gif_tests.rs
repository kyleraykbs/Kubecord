//! Favourite GIFs, found by what is known of them.

use super::people_tests::Phone;
use super::*;

#[test]
fn a_favorite_is_found_by_its_caption_and_by_words_of_your_own() {
    let gif = |name: &str| json!({"id": "", "url": format!("https://tenor.com/view/{name}-gif-11111"), "src": format!("https://media.tenor.com/x/{name}.mp4"),
        "gif_src": "", "preview": "", "width": 10, "height": 10, "video": true});
    let phone = Phone::new(1201, vec![("POST /channels/20/messages", json!({"id": "1", "channel_id": "20", "content": "", "author": {"id": "1201", "username": "robin"}, "timestamp": "2026-12-01T00:00:00+00:00"}))]);
    let favorites: Vec<kc_http::Gif> = serde_json::from_value(json!([gif("cat-dance"), gif("office-tired")])).unwrap();
    phone.app.shared.lock().talk.favorites = Some(favorites);
    phone.ask(json!({"do": "clearCaptions"}));
    let found = |query: &str| {
        let found = phone.ask(json!({"do": "searchFavorites", "query": query}));
        found.as_array().unwrap().iter().map(|gif| gif["url"].as_str().unwrap().rsplit('/').next().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(found("").len(), 2);
    assert_eq!(found("dance"), ["cat-dance-gif-11111"]);
    assert_eq!(found("monday"), Vec::<String>::new());
    let next = || phone.ask(json!({"do": "unreadGif"}));
    assert_eq!((&next()["left"], &next()["all"], &next()["gif"]["url"]), (&json!(2), &json!(2), &json!("https://tenor.com/view/cat-dance-gif-11111")));
    phone.ask(json!({"do": "gifRead", "gif": gif("cat-dance"), "texts": ["WHEN IT IS\nMONDAY", "o ¥ i)"]}));
    assert_eq!(found("monday"), ["cat-dance-gif-11111"]);
    assert_eq!((&next()["left"], phone.ask(json!({"do": "captionsRead"}))), (&json!(1), json!(1)));
    // One that cannot be read is not waited for.
    phone.ask(json!({"do": "gifRead", "gif": gif("office-tired"), "texts": null}));
    assert_eq!((&next()["left"], &next()["gif"]), (&json!(0), &Value::Null));
    phone.ask(json!({"do": "nameGif", "gif": gif("office-tired"), "words": "me at work"}));
    assert_eq!(phone.ask(json!({"do": "gifWords", "gif": gif("office-tired")})), "me at work");
    assert_eq!(found("work me"), ["office-tired-gif-11111"]);
    // What was searched for when it was sent finds it too.
    phone.ask(json!({"do": "sendGif", "channel": "20", "gif": gif("office-tired"), "query": "exhausted", "favorite": true}));
    assert_eq!(found("exhausted"), ["office-tired-gif-11111"]);
    phone.ask(json!({"do": "clearCaptions"}));
    assert_eq!((found("monday").len(), found("work").len()), (0, 1));
}
