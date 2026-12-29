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
fn a_poll_shows_its_answers_and_votes() {
    let session = session();
    say(&session, 1, 2, json!({"content": "", "poll": {
        "question": {"text": "Roses?"}, "allow_multiselect": false,
        "answers": [{"answer_id": 1, "poll_media": {"text": "Yes", "emoji": {"name": "🌹"}}}, {"answer_id": 2, "poll_media": {"text": "No"}}],
        "results": {"is_finalized": true, "answer_counts": [{"id": 1, "count": 2, "me_voted": true}, {"id": 2, "count": 1}]},
    }}));
    let row = &chat(&session)["messages"][0];
    assert_eq!(row["unsupported"], false);
    let poll = &row["poll"];
    assert_eq!((&poll["question"], &poll["votes"], &poll["closed"]), (&json!("Roses?"), &json!("3 votes"), &json!(true)));
    assert_eq!(poll["answers"][0], json!({"id": 1, "text": "Yes", "emoji": {"text": "🌹", "url": null},
        "votes": "2 votes", "percent": 67, "mine": true, "won": true}));
}

#[test]
fn an_apps_layout_keeps_its_shape() {
    let session = session();
    say(&session, 1, 2, json!({"content": "", "components": [
        {"type": 17, "accent_color": 255, "components": [
            {"type": 9, "components": [{"type": 10, "content": "**Plants**"}], "accessory": {"type": 11, "media": {"url": "https://x.test/a.png"}}},
            {"type": 14, "divider": true, "spacing": 2},
            {"type": 12, "items": [{"media": {"url": "https://x.test/b.png", "width": 400, "height": 300, "content_type": "image/png"}, "spoiler": true}]},
        ]},
        {"type": 1, "components": [
            {"type": 2, "style": 4, "label": "Pull", "custom_id": "pull"},
            {"type": 3, "custom_id": "pick", "max_values": 2, "options": [{"label": "Rose", "value": "r", "default": true}, {"label": "Fern", "value": "f"}]},
        ]},
    ]}));
    let row = &chat(&session)["messages"][0];
    assert_eq!(row["unsupported"], false);
    let card = &row["parts"][0];
    assert_eq!((&card["kind"], &card["color"]), (&json!("container"), &json!(255)));
    assert_eq!(card["parts"][0]["accessory"]["kind"], "thumbnail");
    assert_eq!(card["parts"][0]["parts"][0]["text"][0]["text"], "Plants");
    assert_eq!((&card["parts"][1]["line"], &card["parts"][1]["large"]), (&json!(true), &json!(true)));
    assert_eq!(card["parts"][2]["pictures"][0]["spoiler"], true);
    let buttons = &row["parts"][1]["parts"];
    assert_eq!((&buttons[0]["style"], &buttons[0]["id"]), (&json!("danger"), &json!("pull")));
    assert_eq!((&buttons[1]["label"], &buttons[1]["max"], &buttons[1]["choices"][1]["value"]), (&json!("Rose"), &json!(2), &json!("f")));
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

#[test]
fn gifs_of_each_kind_name_what_to_play() {
    let session = session();
    let media = |url: &str| json!({"url": url, "proxy_url": format!("https://images-ext-1.discordapp.net/{}", url.len()), "width": 400, "height": 200});
    // From the GIF picker: a video with a still, and its link as the text.
    let page = "https://tenor.com/view/cat-1";
    say(&session, 1_000, 2, json!({"content": page, "embeds": [{"type": "gifv", "url": page,
        "thumbnail": media("https://media.tenor.com/cat.png"), "video": media("https://media.tenor.com/cat.mp4")}]}));
    // An uploaded GIF.
    say(&session, 2_000, 2, json!({"attachments": [{"id": "1", "filename": "a.gif", "content_type": "image/gif", "size": 1,
        "url": "https://cdn.discordapp.com/a.gif", "proxy_url": "https://media.discordapp.net/a.gif", "width": 100, "height": 100}]}));
    // A link to a GIF, with words beside it.
    say(&session, 3_000, 2, json!({"content": "look https://example.com/b.gif", "embeds": [{"type": "image",
        "url": "https://example.com/b.gif", "thumbnail": media("https://example.com/b.gif")}]}));
    // A link to a GIF site's video file.
    let file = "https://static.klipy.com/c.mp4";
    say(&session, 4_000, 2, json!({"content": file, "embeds": [{"type": "video", "url": file, "video": media(file)}]}));
    // A real video still opens instead.
    say(&session, 5_000, 2, json!({"content": "x", "embeds": [{"type": "video", "url": "https://youtu.be/1", "title": "Talk",
        "thumbnail": media("https://i.ytimg.com/1.jpg"), "video": media("https://www.youtube.com/embed/1")}]}));
    // Videos played here: an upload, and a bare link to a file.
    say(&session, 6_000, 2, json!({"attachments": [{"id": "2", "filename": "v.mp4", "content_type": "video/mp4", "size": 1,
        "url": "https://cdn.discordapp.com/v.mp4", "proxy_url": "https://media.discordapp.net/v.mp4", "width": 640, "height": 360}]}));
    let link = "https://example.com/w.mp4";
    say(&session, 7_000, 2, json!({"content": link, "embeds": [{"type": "video", "url": link, "video": media(link)}]}));
    let rows = chat(&session);
    let row = |index: usize| &rows["messages"][index];
    let card = |index: usize| &row(index)["cards"][0]["picture"];
    assert_eq!(card(0)["clip"], "https://images-ext-1.discordapp.net/31");
    assert_eq!(card(0)["video"], false);
    assert_eq!(row(0)["text"], json!([]));
    assert_eq!(row(1)["pictures"][0]["moving"], "https://cdn.discordapp.com/a.gif");
    assert_eq!(card(2)["moving"], "https://example.com/b.gif");
    assert_ne!(row(2)["text"], json!([]));
    assert_eq!(card(3)["clip"], file);
    assert_eq!(row(3)["text"], json!([]));
    assert_eq!(card(4)["video"], true);
    assert_eq!(card(4)["clip"], Value::Null);
    assert_eq!(card(4)["full"], "https://youtu.be/1");
    assert_eq!(card(4)["play"], Value::Null);
    assert_eq!(row(5)["pictures"][0]["play"], "https://cdn.discordapp.com/v.mp4");
    assert_eq!(card(6)["play"], link);
    assert_eq!(card(6)["clip"], Value::Null);
}

#[test]
fn a_linked_upload_has_a_still_and_keeps_the_words_under_it() {
    let session = session();
    let link = "https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1&hm=2";
    let shown = json!({"type": "video", "url": link, "video": {"url": link, "proxy_url": link, "width": 2560, "height": 720}});
    say(&session, 1_000, 2, json!({"content": format!("{link}\n\nlook at this"), "embeds": [shown]}));
    let rows = chat(&session);
    let row = &rows["messages"][0];
    let still = row["cards"][0]["picture"]["url"].as_str().unwrap();
    assert!(still.starts_with("https://media.discordapp.net/attachments/1/2/clip.mp4?ex=1"), "{still}");
    assert_eq!(row["cards"][0]["picture"]["play"], link);
    assert!(row["text"].to_string().contains("look at this"));
}

#[test]
fn a_preview_made_of_components_is_drawn_from_them() {
    let session = session();
    say(&session, 1_000, 2, json!({"content": "https://example.com/item", "embeds": [{"type": "components",
        "url": "https://example.com/item", "components": [{"type": 17, "components": [
            {"type": 10, "content": "## A thing"}, {"type": 10, "content": "What it is for"}]}]}]}));
    let row = &chat(&session)["messages"][0];
    let drawn = row.to_string();
    assert!(drawn.contains("A thing") && drawn.contains("What it is for"), "{drawn}");
    assert_eq!(row["cards"], json!([]), "no empty card beside it");
}

#[test]
fn own_messages_can_be_edited_and_reactions_say_what_to_send() {
    let session = session();
    session.store.apply("READY", &json!({"user": {"id": "2", "username": "ann"}, "guilds": [], "private_channels": [
        {"id": "10", "type": 1, "recipients": [{"id": "3", "username": "sam"}]}]}));
    say(&session, 1_000, 2, json!({"content": "**mine**"}));
    say(&session, 2_000, 3, json!({"content": "theirs", "reactions": [
        {"count": 2, "me": true, "emoji": {"id": null, "name": "🌱"}},
        {"count": 1, "me": false, "emoji": {"id": "77", "name": "rose"}}]}));
    let rows = chat(&session);
    assert_eq!(rows["messages"][0]["raw"], "**mine**");
    assert_eq!(rows["messages"][1]["raw"], Value::Null);
    assert_eq!(rows["messages"][1]["reactions"][0]["key"], "🌱");
    assert_eq!(rows["messages"][1]["reactions"][1]["key"], "rose:77");
    assert_eq!(rows["canReact"], true);
    assert_eq!(rows["canAttach"], true);
    assert_eq!(rows["canManage"], false);
    assert_eq!(rows["uploadLimit"], 10 * 1024 * 1024);
}

#[test]
fn standard_emoji_are_found_by_name() {
    let groups = serde_json::to_value(view::emojis(&session())).unwrap();
    let all: Vec<&Value> = groups.as_array().unwrap().iter().flat_map(|group| group["emojis"].as_array().unwrap()).collect();
    assert!(all.len() > 1000);
    assert!(all.iter().any(|emoji| emoji["key"] == "👍" && emoji["name"].as_str().unwrap().contains("thumbs")));
}
