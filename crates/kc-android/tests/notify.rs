//! What becomes a notification on the phone, from a store filled as Discord
//! would, without a network or a phone.

use kc_core::Snowflake;
use kc_state::Store;
use kubecord::notify::{Seen, message, missed};
use serde_json::{Value, json};

const DM: &str = "10";
const TOWN: &str = "20";

fn id(at: u64) -> String {
    (at << 22).to_string()
}

fn store() -> Store {
    let store = Store::new();
    store.apply(
        "READY",
        &json!({
            "user": {"id": "1", "username": "me"},
            "guilds": [{"id": "5", "properties": {"id": "5", "name": "Garden Club", "default_message_notifications": 1},
                "channels": [{"id": TOWN, "type": 0, "name": "general"}], "roles": [], "members": []}],
            "private_channels": [{"id": DM, "type": 1, "recipients": [{"id": "2", "username": "ann", "global_name": "Ann"}]}],
        }),
    );
    store
}

fn say(store: &Store, at: u64, channel: &str, extra: Value) -> (Snowflake, Snowflake) {
    let mut message = json!({
        "id": id(at), "channel_id": channel, "type": 0, "content": "hi **there**",
        "timestamp": "2026-12-22T10:00:00.000000+00:00",
        "author": {"id": "2", "username": "ann", "global_name": "Ann"},
    });
    if channel == TOWN {
        message["guild_id"] = json!("5");
    }
    message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    store.apply("MESSAGE_CREATE", &message);
    (channel.parse().unwrap(), id(at).parse().unwrap())
}

fn told(store: &Store, (channel, id): (Snowflake, Snowflake), viewing: bool) -> Value {
    serde_json::to_value(store.read(|state| message(state, channel, id, viewing))).unwrap()
}

#[test]
fn a_dm_is_told_unless_it_is_on_this_phones_screen() {
    let store = store();
    let sent = say(&store, 1_000, DM, json!({}));
    let notice = told(&store, sent, false);
    assert_eq!(notice["type"], "message");
    assert_eq!(notice["kind"], "dm");
    assert_eq!((&notice["title"], &notice["group"]), (&json!("Ann"), &json!(false)));
    assert_eq!(notice["sender"]["name"], "Ann");
    assert_eq!(notice["text"], "hi there");
    assert_eq!(told(&store, sent, true), Value::Null);
}

/// The desktop being active must not matter: another session, whatever its
/// state, changes nothing.
#[test]
fn another_device_in_use_holds_nothing_back() {
    let store = store();
    store.apply(
        "SESSIONS_REPLACE",
        &json!([{"session_id": "desk", "status": "online", "active": true,
            "client_info": {"client": "desktop", "os": "linux", "version": 0}, "activities": []}]),
    );
    let sent = say(&store, 1_000, DM, json!({}));
    assert_eq!(told(&store, sent, false)["type"], "message");
}

#[test]
fn servers_follow_their_settings() {
    let store = store();
    // This server says: only mentions.
    let plain = say(&store, 1_000, TOWN, json!({}));
    assert_eq!(told(&store, plain, false), Value::Null);
    let mention = say(&store, 2_000, TOWN, json!({"content": "<@1> look", "mentions": [{"id": "1", "username": "me"}]}));
    let notice = told(&store, mention, false);
    assert_eq!((&notice["kind"], &notice["title"]), (&json!("mention"), &json!("#general, Garden Club")));
    assert_eq!(notice["text"], "@me look");
}

#[test]
fn your_own_messages_and_requests_stay_quiet() {
    let store = store();
    let own = say(&store, 1_000, DM, json!({"author": {"id": "1", "username": "me"}}));
    assert_eq!(told(&store, own, false), Value::Null);
    store.apply(
        "CHANNEL_CREATE",
        &json!({"id": "11", "type": 1, "is_message_request": true, "recipients": [{"id": "3", "username": "who"}]}),
    );
    let request = say(&store, 2_000, "11", json!({"author": {"id": "3", "username": "who"}}));
    assert_eq!(told(&store, request, false), Value::Null);
}

#[test]
fn only_what_came_in_while_away_is_told_as_missed() {
    let store = store();
    say(&store, 1_000, DM, json!({}));
    say(&store, 2_000, DM, json!({}));
    let seen = |at: u64| id(at).parse::<Snowflake>().unwrap();
    let notices = store.read(|state| serde_json::to_value(missed(state, seen(1_500))).unwrap());
    assert_eq!(notices[0]["type"], "missed");
    assert_eq!(notices[0]["text"], "2 new messages");
    assert!(store.read(|state| missed(state, seen(2_000))).is_empty());
    // Read on another device meanwhile.
    store.apply("MESSAGE_ACK", &json!({"channel_id": DM, "message_id": id(2_000)}));
    assert!(store.read(|state| missed(state, seen(1_500))).is_empty());
}

#[test]
fn the_newest_message_seen_survives_a_restart_but_not_a_log_out() {
    let folder = std::env::temp_dir().join(format!("kc-android-seen-{}", std::process::id()));
    let file = folder.join("newest-message");
    let mut seen = Seen::load(file.clone());
    assert_eq!(seen.newest(), None);
    seen.note(Snowflake(5), true);
    seen.note(Snowflake(3), true);
    let mut again = Seen::load(file.clone());
    assert_eq!(again.newest(), Some(Snowflake(5)));
    again.forget();
    assert_eq!(Seen::load(file).newest(), None);
    let _ = std::fs::remove_dir_all(folder);
}
