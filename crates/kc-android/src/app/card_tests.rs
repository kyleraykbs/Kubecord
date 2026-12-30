//! What a message's cards look up, the drafts and the message log, against
//! the pretend Discord of [`super::people_tests`]. All made up.

use kc_app::logger;

use super::people_tests::{ME, Phone};
use super::*;

impl Phone {
    /// Asks something that is answered later, and waits for it.
    pub(super) fn later(&self, ask: Value) -> Value {
        static TICKETS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let ticket = TICKETS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.ask(json!({"do": "later", "ticket": ticket, "ask": ask}));
        let find = || {
            let said = self.said.lock().unwrap();
            said.iter().find(|event| event["type"] == "answer" && event["ticket"] == ticket).cloned()
        };
        Self::wait("an answer", || find().is_some());
        find().unwrap()["value"].clone()
    }

    pub(super) fn apply(&self, event: &str, data: Value) {
        let store = self.app.shared.lock().session.as_ref().unwrap().store.clone();
        logger::observe(ME, event, &data, &store);
        store.apply(event, &data);
    }

    fn rows(&self, channel: &str) -> Vec<Value> {
        let chat = self.ask(json!({"do": "chat", "channel": channel, "width": 360, "scale": 2.0}));
        chat["messages"].as_array().cloned().unwrap_or_default()
    }
}

pub(super) fn message(id: &str, channel: &str, text: &str) -> Value {
    json!({"id": id, "channel_id": channel, "type": 0, "content": text, "timestamp": "2026-05-06T07:08:09+00:00",
        "author": {"id": "2", "username": "ann", "global_name": "Ann"}, "attachments": [], "embeds": [], "mentions": []})
}

#[test]
fn links_and_invites_are_looked_up_once_and_joining_is_guarded() {
    let invite = json!({"code": "roses", "approximate_presence_count": 4, "approximate_member_count": 9,
        "guild": {"id": "777", "name": "Rose Growers"}, "channel": {"id": "778", "type": 0, "name": "hi"}});
    let phone = Phone::new(7301, vec![
        ("GET /channels/10/messages", json!([message("4000", "10", "the old one")])),
        ("GET /invites/roses", invite.clone()),
        ("POST /invites/roses", json!({"code": "roses", "guild": {"id": "777", "name": "Rose Growers"}, "new_member": true})),
    ]);
    phone.apply("MESSAGE_CREATE", message("5000", "10",
        "look https://discord.com/channels/@me/10/4000 and https://discord.gg/roses"));
    let row = &phone.rows("10")[0];
    assert_eq!(row["linked"], json!([{"channel": "10", "message": "4000"}]));
    assert_eq!(row["invites"], json!(["roses"]));

    for _ in 0..2 {
        let linked = phone.later(json!({"do": "linked", "channel": "10", "message": "4000", "width": 360, "scale": 2.0}));
        assert_eq!((&linked["name"], &linked["text"][0]["text"]), (&json!("Ann"), &json!("the old one")));
        let invited = phone.later(json!({"do": "invite", "code": "roses"}));
        assert_eq!((&invited["name"], &invited["members"], &invited["joined"]), (&json!("Rose Growers"), &json!(9), &json!(false)));
    }
    let count = |start: &str| phone.asked.lock().unwrap().iter().filter(|asked| asked.starts_with(start)).count();
    assert_eq!((count("GET /channels/10/messages"), count("GET /invites/roses")), (1, 1));

    let join = |anyway: bool| phone.ask(json!({"do": "joinFrom", "channel": "10", "message": "5000", "code": "roses", "anyway": anyway}));
    let first = join(false);
    if !first.is_null() {
        // Joining right after the start is asked about.
        assert!(first["ask"]["title"].is_string(), "{first}");
        assert_eq!(join(true), Value::Null);
    }
    phone.asked("POST /invites/roses");
    Phone::wait("the server opening", || {
        phone.said.lock().unwrap().iter().any(|event| event["type"] == "openServer" && event["server"] == "777")
    });
    let mut stopped = false;
    for _ in 0..4 {
        stopped |= join(false)["ask"].is_object() || join(false)["refused"].is_string();
    }
    assert!(stopped, "joining over and over is not stopped");
}

#[test]
fn who_reacted_is_asked_again_only_when_the_count_changed() {
    let phone = Phone::new(7302, vec![
        ("GET /channels/20/messages/5100/reactions", json!([{"id": "2", "username": "ann", "global_name": "Ann"}])),
    ]);
    let mut reacted = message("5100", "20", "hello");
    reacted["reactions"] = json!([{"count": 3, "count_details": {"normal": 3, "burst": 0}, "me": false, "emoji": {"id": null, "name": "🌹"}}]);
    phone.apply("MESSAGE_CREATE", reacted);
    let ask = json!({"do": "reactors", "channel": "20", "message": "5100", "emoji": "🌹", "burst": false});
    let found = phone.later(ask.clone());
    assert_eq!((&found["people"][0]["name"], &found["more"]), (&json!("Annie"), &json!(2)));
    phone.later(ask.clone());
    assert_eq!(phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("/reactions")).count(), 1);
    phone.apply("MESSAGE_REACTION_ADD", json!({"user_id": "4", "channel_id": "20", "message_id": "5100", "emoji": {"id": null, "name": "🌹"}, "type": 0, "burst": false}));
    phone.later(ask);
    assert_eq!(phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("/reactions")).count(), 2);
}

#[test]
fn drafts_are_kept_for_the_account_until_it_logs_out() {
    let phone = Phone::new(7303, vec![]);
    phone.app.shared.lock().key = "7303".into();
    phone.ask(json!({"do": "keepDraft", "channel": "20", "text": "half a tho", "tokens": [["@Ann", "<@2>"]]}));
    let kept = phone.ask(json!({"do": "drafts"}));
    assert_eq!(kept["account"], "7303");
    assert_eq!(kept["drafts"]["20"]["text"], "half a tho");
    phone.app.shared.lock().key = "7304".into();
    assert_eq!(phone.ask(json!({"do": "drafts"}))["drafts"], json!({}));
    // Typed just before the switch: still the first one's. For one logged out: nobody's.
    phone.ask(json!({"do": "keepDraft", "account": "7304", "channel": "10", "text": "mine", "tokens": []}));
    phone.ask(json!({"do": "keepDraft", "account": "gone", "channel": "10", "text": "no", "tokens": []}));
    assert_eq!(phone.ask(json!({"do": "drafts"}))["drafts"]["10"]["text"], "mine");
    phone.app.shared.forget_drafts("7304");
    phone.app.shared.forget_drafts("7303");
    phone.app.shared.lock().key = "7303".into();
    assert_eq!(phone.ask(json!({"do": "drafts"}))["drafts"], json!({}));
}

#[test]
fn deleted_and_edited_messages_stay_until_forgotten() {
    let phone = Phone::new(7305, vec![]);
    logger::set_owner(ME, "7305");
    phone.apply("MESSAGE_CREATE", message("6000", "10", "before"));
    phone.apply("MESSAGE_CREATE", message("6001", "10", "oops"));
    let mut edit = message("6000", "10", "after");
    edit["edited_timestamp"] = json!("2026-05-06T08:00:00+00:00");
    phone.apply("MESSAGE_UPDATE", edit);
    phone.app.shared.attach_edits(Snowflake(10), Snowflake(6000));
    phone.apply("MESSAGE_DELETE", json!({"id": "6001", "channel_id": "10"}));
    phone.app.shared.keep_deleted(Snowflake(10), Snowflake(6001));

    let rows = phone.rows("10");
    assert_eq!(rows.len(), 2);
    let edited = rows.iter().find(|row| row["id"] == "6000").unwrap();
    assert_eq!(edited["versions"][0]["text"][0]["text"], "before");
    let deleted = rows.iter().find(|row| row["id"] == "6001").unwrap();
    assert_eq!(deleted["deleted"], true);

    phone.ask(json!({"do": "forgetLogged", "channel": "10", "message": "6000", "edits": true}));
    let rows = phone.rows("10");
    assert_eq!(rows.iter().find(|row| row["id"] == "6000").unwrap()["versions"], json!([]));
    assert!(logger::deleted(Snowflake(6001)).is_some());

    // Logged out: what it logged goes, and nothing more comes in.
    logger::disown(ME);
    logger::forget_owner("7305");
    assert!(logger::deleted(Snowflake(6001)).is_none());
    phone.apply("MESSAGE_CREATE", message("6002", "10", "too late"));
    phone.apply("MESSAGE_DELETE", json!({"id": "6002", "channel_id": "10"}));
    assert!(logger::deleted(Snowflake(6002)).is_none());
    logger::set_owner(ME, "main");
}

#[test]
fn a_websites_video_plays_in_its_own_player_or_from_its_file() {
    let phone = Phone::new(7306, vec![]);
    let show = |id: &str, text: &str, embed: Value| {
        let mut message = message(id, "10", text);
        message["embeds"] = json!([embed]);
        phone.apply("MESSAGE_CREATE", message);
        let rows = phone.rows("10");
        rows.iter().find(|row| row["id"] == id).unwrap()["cards"][0]["picture"].clone()
    };
    let still = json!({"url": "https://i.ytimg.com/vi/x/hq.jpg", "proxy_url": "https://images-ext-1.discordapp.net/external/a/hq.jpg", "width": 1280, "height": 720});
    let link = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    let picture = show("6100", "from here <https://youtu.be/aqz-KE-bpKQ?t=42>", json!({"type": "video", "title": "Bunny", "url": link,
        "video": {"url": "https://www.youtube.com/embed/aqz-KE-bpKQ", "width": 1280, "height": 720}, "thumbnail": still}));
    assert_eq!((&picture["video"], &picture["full"], &picture["play"]), (&json!(true), &json!(link), &Value::Null));
    assert_eq!(picture["web"]["origin"], "https://www.youtube.com");
    assert!(picture["web"]["player"].as_str().unwrap().ends_with("&start=42"), "{picture}");

    let page = phone.ask(json!({"do": "webPage", "video": picture["web"], "tell": "(text) => app.tell(text)"}));
    assert_eq!((&page["site"], &page["address"]), (&json!("YouTube"), &json!("https://discord.com/")));
    assert!(page["page"].as_str().unwrap().contains(picture["web"]["player"].as_str().unwrap()));
    let told = |text: &str| phone.ask(json!({"do": "webTold", "text": text}));
    assert_eq!((told("error:150"), told("state:1 0.0")), (json!("refused"), json!("state")));
    assert_eq!((told("title:Bunny"), told("what")), (json!({"title": "Bunny"}), Value::Null));

    // A post with a video file in it.
    let file = "https://images-ext-1.discordapp.net/external/b/https/video.example.org/a.mp4";
    let picture = show("6101", "", json!({"type": "video", "title": "A post", "url": "https://example.org/post/1",
        "video": {"url": "https://video.example.org/a.mp4", "proxy_url": file, "width": 1280, "height": 720}, "thumbnail": still}));
    assert_eq!((&picture["play"], &picture["web"]), (&json!(file), &Value::Null));
    // A player of a site nobody knows is not loaded: the page opens outside.
    let picture = show("6102", "", json!({"type": "video", "title": "Other", "url": "https://example.org/v",
        "video": {"url": "https://example.org/player", "width": 1280, "height": 720}, "thumbnail": still}));
    assert_eq!((&picture["video"], &picture["play"], &picture["web"]), (&json!(true), &Value::Null, &Value::Null));
}
