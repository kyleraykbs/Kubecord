//! What the phone draws from a store filled as Discord would, and the
//! requests Kotlin makes, without a network or a phone.

use kubecord::{app::App, view};
use kc_app::session::Session;
use kc_core::account::Account;
use kc_core::{Snowflake, Token};
use serde_json::{Value, json};

fn session() -> Session {
    let session = Session::new(Account { user_id: None, token: Token::new("not-a-token"), label: None });
    session.store.apply(
        "CHANNEL_CREATE",
        &json!({"id": "10", "type": 1, "recipients": [{"id": "2", "username": "ann"}]}),
    );
    session
}

fn say(session: &Session, id: u64, author: u64, extra: Value) {
    let mut message = json!({
        "id": (id << 22).to_string(), "channel_id": "10", "type": 0, "content": "hi",
        "timestamp": "2026-12-22T10:00:00.000000+00:00",
        "author": {"id": author.to_string(), "username": "ann"},
    });
    message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    session.store.apply("MESSAGE_CREATE", &message);
}

fn chat(session: &Session) -> Value {
    let channel = session.store.read(|state| state.channels[&Snowflake(10)].clone());
    serde_json::to_value(view::chat(session, &channel, 320, 2.0)).unwrap()
}

#[test]
fn messages_close_together_share_a_header() {
    let session = session();
    say(&session, 1_000, 2, json!({}));
    say(&session, 2_000, 2, json!({}));
    say(&session, 3_000, 3, json!({}));
    say(&session, 9_000_000, 3, json!({}));
    let rows = chat(&session);
    let continued: Vec<bool> =
        rows["messages"].as_array().unwrap().iter().map(|row| row["continued"].as_bool().unwrap()).collect();
    assert_eq!(continued, [false, true, false, false]);
}

#[test]
fn pictures_fit_the_column_and_files_are_listed() {
    let session = session();
    let picture = |id: u64, width: u32, height: u32| {
        json!({"id": id.to_string(), "filename": "a.png", "content_type": "image/png", "size": 1,
            "url": "https://cdn.discordapp.com/a.png", "proxy_url": "https://media.discordapp.net/a.png",
            "width": width, "height": height})
    };
    let file = json!({"id": "9", "filename": "notes.txt", "size": 5, "url": "https://cdn.discordapp.com/notes.txt"});
    say(&session, 1, 2, json!({"attachments": [picture(1, 1600, 900), picture(2, 900, 1600), picture(3, 800, 800), file]}));
    say(&session, 2, 2, json!({"attachments": [picture(4, 4000, 1000)]}));
    say(&session, 3, 2, json!({"attachments": [picture(5, 100, 60)]}));
    let rows = chat(&session);
    let several = &rows["messages"][0];
    assert_eq!(several["files"][0]["name"], "notes.txt");
    let tiles = several["pictures"].as_array().unwrap();
    assert_eq!(tiles.len(), 3);
    for tile in tiles {
        assert!(tile["x"].as_i64().unwrap() + tile["width"].as_i64().unwrap() <= 320, "{tile}");
        assert!(tile["y"].as_i64().unwrap() + tile["height"].as_i64().unwrap() <= several["picturesHeight"].as_i64().unwrap());
    }
    // A wide one is shrunk to the column, and asked for at the screen's pixels.
    let wide = &rows["messages"][1]["pictures"][0];
    assert_eq!((wide["width"].as_i64(), wide["height"].as_i64()), (Some(320), Some(80)));
    assert!(wide["url"].as_str().unwrap().contains("width=640&height=160"), "{wide}");
    // A small one keeps its size.
    assert_eq!(rows["messages"][2]["pictures"][0]["width"], 100);
}

#[test]
fn text_keeps_its_styles_and_names_its_mentions() {
    let session = session();
    say(&session, 1, 2, json!({
        "content": "**bold** <@2> <:wave:55> <t:1700000000:R>",
        "mentions": [{"id": "2", "username": "ann"}],
    }));
    let text = chat(&session)["messages"][0]["text"].clone();
    let spans = text.as_array().unwrap();
    assert!(spans.iter().any(|span| span["text"] == "bold" && span["style"] == view::style::BOLD));
    assert!(spans.iter().any(|span| span["text"] == "@ann" && span["mention"] == 0));
    assert!(spans.iter().any(|span| span["text"] == ":wave:" && span["emoji"].is_string()));
    assert!(spans.iter().any(|span| span["time"] == 1_700_000_000i64 && span["format"] == "R"));
}

#[test]
fn a_poll_says_it_cannot_be_shown() {
    let session = session();
    say(&session, 1, 2, json!({"content": ""}));
    assert_eq!(chat(&session)["messages"][0]["unsupported"], true);
}

#[test]
fn a_sent_message_keeps_its_row_once_confirmed() {
    let session = session();
    session.store.write(|state| {
        state.me = Some(serde_json::from_value(json!({"id": "7", "username": "me"})).unwrap());
    });
    let me = session.store.read(|state| state.me.clone()).unwrap();
    let pending =
        kc_state::Message::pending(Snowflake(5 << 22), Snowflake(10), me, "hi".into(), "nonce-1".into());
    session.store.add_pending(Snowflake(10), pending);
    let before = chat(&session)["messages"][0].clone();
    assert_eq!(before["sent"], "sending");
    say(&session, 6, 7, json!({"nonce": "nonce-1"}));
    let rows = chat(&session);
    assert_eq!(rows["messages"].as_array().unwrap().len(), 1);
    assert_eq!(rows["messages"][0]["sent"], "sent");
    assert_eq!(rows["messages"][0]["key"], before["key"]);
}

/// Every request without an account does nothing and never panics; the
/// sign-in form checks what it can before anything is sent.
#[test]
fn requests_are_understood() {
    let folder = std::env::temp_dir().join(format!("kc-android-test-{}", std::process::id()));
    let config = json!({"files": folder, "cache": folder, "timezone": "Europe/Berlin", "offline": true}).to_string();
    let app = App::start(&config, |_| {});
    let ask = |request: Value| -> Value { serde_json::from_str(&app.call(&request.to_string())).unwrap() };
    assert_eq!(ask(json!({"do": "session"})), json!({"signedIn": false}));
    for request in [
        json!({"do": "servers"}),
        json!({"do": "channels", "server": "5"}),
        json!({"do": "openServer", "server": "5"}),
        json!({"do": "openChannel", "channel": "5"}),
        json!({"do": "chat", "channel": "5", "width": 300, "scale": 2.5}),
        json!({"do": "focus", "focused": true}),
        json!({"do": "window", "height": 800}),
        json!({"do": "network", "id": "100"}),
        json!({"do": "awake"}),
        json!({"do": "notified", "channels": ["5"]}),
        json!({"do": "markRead", "channel": "5"}),
        json!({"do": "serverOf", "channel": "5"}),
        json!({"do": "reading", "reading": false, "shown": false}),
        json!({"do": "retry", "channel": "5", "nonce": "1"}),
        json!({"do": "nonsense"}),
    ] {
        assert_eq!(ask(request.clone()), Value::Null, "{request}");
    }
    assert_eq!(ask(json!({"do": "send", "channel": "5", "text": "hi", "replyTo": null})), false);
    ask(json!({"do": "loginPassword", "login": " ", "password": ""}));
    let form = ask(json!({"do": "login"}));
    assert_eq!(form["busy"], false);
    assert!(form["loginError"].is_string() && form["passwordError"].is_string(), "{form}");
    let _ = std::fs::remove_dir_all(folder);
}
