//! Sharing messages, against the pretend Discord. All made up.

use super::card_tests::message;
use super::people_tests::Phone;
use super::*;

fn pick(from: &str, to: &str, out: &[&str]) -> Value {
    json!({"range": [from, to], "excluded": out})
}

fn gather(phone: &Phone, selection: Value, leave_out: bool) -> Value {
    phone.later(json!({"do": "gatherShare", "channel": "10", "selection": selection,
        "leaveOutRedacted": leave_out, "date": "2026-05-06"}))
}

fn options(times: bool, leave_out: bool, markdown: bool) -> Value {
    json!({"picture": false, "times": times, "leaveOutRedacted": leave_out, "markdown": markdown, "highResolution": false})
}

/// The text with every time written as `<time>`.
fn text(phone: &Phone, options: Value) -> String {
    let pieces = phone.ask(json!({"do": "shareText", "options": options}));
    pieces.as_array().unwrap().iter().map(|piece| piece["text"].as_str().unwrap_or("<time>")).collect()
}

fn rows(phone: &Phone, from: usize) -> Vec<Value> {
    phone.ask(json!({"do": "shareRows", "from": from, "width": 324, "scale": 1.9})).as_array().unwrap().clone()
}

#[test]
fn taps_choose_and_an_end_moves() {
    let phone = Phone::new(7321, vec![]);
    let choose = |selection: Value, act: Value| phone.ask(json!({"do": "choose", "selection": selection, "act": act}));
    let first = choose(json!({}), json!({"tap": "30"}));
    assert_eq!((&first["anchor"], &first["range"]), (&json!("30"), &Value::Null));
    let both = choose(first, json!({"tap": "10"}));
    assert_eq!(both["range"], json!(["10", "30"]));
    let more = choose(choose(both, json!({"tap": "20"})), json!({"tap": "50"}));
    assert_eq!((&more["excluded"], &more["included"]), (&json!(["20"]), &json!(["50"])));
    let moved = choose(more, json!({"range": ["60", "10"]}));
    assert_eq!((&moved["range"], &moved["included"]), (&json!(["10", "60"]), &json!([])));
}

#[test]
fn nothing_of_a_redacted_message_is_handed_over() {
    let phone = Phone::new(7322, vec![]);
    let mut secret = message("5001", "10", "SECRET plan");
    secret["author"] = json!({"id": "9", "username": "hush", "global_name": "HUSH"});
    secret["attachments"] = json!([{"id": "1", "filename": "SECRET.png", "description": "SECRET alt", "size": 5,
        "url": "https://cdn.discordapp.com/SECRET.png", "proxy_url": "https://cdn.discordapp.com/SECRET.png",
        "content_type": "image/png", "width": 50, "height": 50}]);
    let mut answer = message("5002", "10", "agreed https://discord.com/channels/@me/10/5001");
    answer["type"] = json!(19);
    answer["message_reference"] = json!({"message_id": "5001", "channel_id": "10"});
    answer["referenced_message"] = secret.clone();
    for one in [message("5000", "10", "before"), secret, answer] {
        phone.apply("MESSAGE_CREATE", one);
    }
    assert_eq!(gather(&phone, pick("5000", "5002", &["5001"]), false), json!({"count": 3, "name": "Ann-2026-05-06"}));
    let shown = rows(&phone, 0);
    assert_eq!(shown[1], json!({"redacted": [84]}));
    assert_eq!(shown[2]["row"]["reply"]["text"], "↱ Redacted");
    assert_eq!(shown[2]["row"]["linked"], json!([]));
    let out = text(&phone, options(true, false, false));
    assert_eq!(out, "[<time>] Ann: before\n[redacted message]\n[<time>] Ann: agreed https://discord.com/channels/@me/10/5001\n");
    for shown in [json!(shown).to_string(), out] {
        assert!(!shown.contains("SECRET") && !shown.to_uppercase().contains("HUSH"), "{shown}");
    }

    gather(&phone, pick("5000", "5002", &["5001"]), true);
    let shown = rows(&phone, 0);
    assert_eq!(shown[1], json!({"skipped": "1 message skipped"}));
    assert_eq!((&shown[2]["row"]["reply"], shown.len()), (&Value::Null, 3));
    phone.ask(json!({"do": "shareDone"}));
    assert_eq!(phone.ask(json!({"do": "shareRows", "from": 0, "width": 324, "scale": 1.9})), Value::Null);
    // All of it was loaded: Discord was asked nothing.
    assert!(!phone.asked.lock().unwrap().iter().any(|asked| asked.contains("/messages")));
}

#[test]
fn messages_no_longer_loaded_are_asked_for_as_on_the_desktop() {
    let old: Vec<Value> = (4000..4025).map(|id| message(&id.to_string(), "10", &format!("number {id} at <t:1700000000:R>"))).collect();
    let phone = Phone::new(7323, vec![("GET /channels/10/messages", json!(old))]);
    phone.apply("MESSAGE_CREATE", message("5000", "10", "now"));
    assert_eq!(gather(&phone, pick("4001", "4023", &[]), false)["count"], 23);
    assert_eq!(*phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("/messages")).collect::<Vec<_>>(),
        ["GET /channels/10/messages?limit=100&after=4000"]);
    let (first, next, last) = (rows(&phone, 0), rows(&phone, 10), rows(&phone, 20));
    assert_eq!((first.len(), next.len(), last.len(), rows(&phone, 23).len()), (10, 10, 3, 0));
    assert_eq!((&first[0]["row"]["continued"], &next[0]["row"]["continued"]), (&json!(false), &json!(true)));
    // Nothing is looked up for a picture that was not before.
    assert_eq!(phone.later(json!({"do": "linked", "channel": "10", "message": "4000", "width": 9, "scale": 1.0, "known": true})), Value::Null);
    assert_eq!(phone.later(json!({"do": "invite", "code": "roses", "known": true})), json!(false));
    assert_eq!(phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("4000") || asked.contains("invites")).count(), 1);
    let out = text(&phone, options(false, false, true));
    assert!(out.starts_with("**Ann**\nnumber 4001 at <time>\nnumber 4002 at <time>\n"), "{out}");
}
