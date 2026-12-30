//! Threads and forums against a pretend Discord: what is asked for, and
//! what is drawn from the answers. All made up.

use super::people_tests::{ME, Phone};
use super::*;

/// A server with a forum of two open posts and what else `more` answers.
/// `permissions`: everyone's, besides reading and writing.
fn garden(me: u64, permissions: u64, answers: Vec<(&'static str, Value)>) -> Phone {
    let phone = Phone::new(me, answers);
    let store = phone.store();
    let everyone = (permissions | 1 << 10 | 1 << 11 | 1 << 38).to_string();
    store.apply("GUILD_ROLE_UPDATE", &json!({"guild_id": "5", "role": {"id": "5", "name": "@everyone", "permissions": everyone, "position": 0}}));
    store.apply("CHANNEL_CREATE", &json!({"id": "30", "guild_id": "5", "type": 15, "name": "help", "topic": "Ask **here** or in <#20>",
        "flags": 16, "template": "Which plant?", "available_tags": [{"id": "70", "name": "Trees", "emoji_name": "🌳"}, {"id": "71", "name": "Solved", "moderated": true}]}));
    store.apply("THREAD_CREATE", &post(400, me, json!({"last_message_id": "900000000000", "message_count": 7, "applied_tags": ["70"]})));
    store.apply("THREAD_CREATE", &post(500, 2, json!({"flags": 2, "name": "Read first"})));
    phone
}

fn post(id: u64, owner: u64, more: Value) -> Value {
    let mut post = json!({"id": id.to_string(), "guild_id": "5", "parent_id": "30", "type": 11, "name": format!("Post {id}"),
        "owner_id": owner.to_string(), "thread_metadata": {"archived": false, "locked": false}});
    post.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    post
}

fn ids(posts: &Value) -> Vec<&str> {
    posts.as_array().unwrap().iter().map(|post| post["id"].as_str().unwrap()).collect()
}

/// Asks what Discord has to answer, and waits for it.
fn find(phone: &Phone, ticket: u64, ask: Value) -> Value {
    phone.ask(json!({"do": "later", "ticket": ticket, "ask": ask}));
    let answer = || phone.said.lock().unwrap().iter().find(|said| said["type"] == "answer" && said["ticket"] == ticket).cloned();
    Phone::wait("an answer", || answer().is_some());
    answer().unwrap()
}

fn told_first(id: &str, text: &str, more: Value) -> Value {
    let mut message = json!({"id": id, "channel_id": id, "content": text, "author": {"id": "2", "username": "ann", "global_name": "Ann"},
        "timestamp": "2026-12-01T00:00:00+00:00"});
    message.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    message
}

#[test]
fn a_forum_shows_its_posts_and_asks_once_how_they_start() {
    let phone = garden(1100, 0, vec![("POST /channels/30/post-data", json!({"threads": {"400": {"first_message": told_first("400", "They turn **yellow**", json!({
        "attachments": [{"id": "1", "filename": "SPOILER_a.png", "size": 1, "url": "https://cdn.discordapp.com/a.png", "content_type": "image/png", "width": 800, "height": 600},
            {"id": "2", "filename": "b.png", "size": 1, "url": "https://cdn.discordapp.com/b.png", "proxy_url": "https://media.discordapp.net/b.png?x=1", "content_type": "image/png", "width": 800, "height": 600}]}))}}}))]);
    let forum = || phone.ask(json!({"do": "forum", "channel": "30", "scale": 2.0}));
    let first = forum();
    assert_eq!((&first["title"], &first["needsTag"], &first["order"], &first["open"]), (&json!("help"), &json!(true), &json!("activity"), &json!(2)));
    assert_eq!((&first["topic"][1]["text"], &first["topic"][3]["text"]), (&json!("here"), &json!("#general")));
    assert_eq!((&first["canPost"], &first["manages"], &first["template"]), (&json!(true), &json!(false), &json!("Which plant?")));
    assert_eq!(first["tags"][0], json!({"id": "70", "name": "Trees", "emoji": {"text": "🌳", "url": null}, "moderated": false}));
    assert_eq!(ids(&first["posts"]), ["500", "400"], "the pinned one first");
    assert!(first["posts"][0]["pinned"] == true && first["posts"][0]["author"] == "Annie" && first["posts"][0]["unknown"] == true);
    assert_eq!((&first["posts"][1]["messages"], &first["posts"][1]["tags"]), (&json!(7), &json!(["70"])));

    for _ in 0..2 {
        phone.ask(json!({"do": "postPreviews", "channel": "30", "posts": ["400", "500"]}));
    }
    Phone::wait("how they start", || forum()["posts"][1]["unknown"] == false);
    let known = forum();
    assert_eq!(known["posts"][1]["text"], "They turn yellow");
    // The one that is not hidden, for a square of 72 dp at two pixels each.
    assert_eq!(known["posts"][1]["picture"], "https://media.discordapp.net/b.png?x=1&width=192&height=144");
    assert_eq!(known["posts"][0]["text"], "The first message was deleted");
    std::thread::sleep(Duration::from_millis(50));
    let asked = phone.asked.lock().unwrap().clone();
    assert_eq!(asked, [r#"POST /channels/30/post-data {"thread_ids":["400","500"]}"#]);
}

#[test]
fn previews_that_did_not_come_are_asked_for_when_the_forum_opens_again() {
    let phone = garden(1101, 0, vec![("POST /channels/30/post-data", json!({"refused": 500}))]);
    let count = || phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("post-data")).count();
    phone.ask(json!({"do": "postPreviews", "channel": "30", "posts": ["400"]}));
    Phone::wait("the first time", || count() > 0 && phone.app.shared.lock().talk.previewed.is_empty());
    let before = count();
    phone.ask(json!({"do": "postPreviews", "channel": "30", "posts": ["400"]}));
    Phone::wait("the second time", || count() > before);
}

#[test]
fn a_forum_is_listed_as_wanted_with_its_closed_posts_below() {
    let phone = garden(1102, 0, vec![
        ("GET /channels/30/threads/search?archived=true", json!({"has_more": true, "members": [],
            "threads": [post(200, 2, json!({"thread_metadata": {"archived": true, "locked": true}, "last_message_id": "210"}))],
            "first_messages": [told_first("200", "an old one", json!({}))]})),
        ("GET /channels/30/threads/search?name=", json!({"has_more": false, "members": [], "threads": [post(200, 2, json!({"thread_metadata": {"archived": true}}))]})),
    ]);
    let forum = |more: Value| {
        let mut request = json!({"do": "forum", "channel": "30"});
        request.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        phone.ask(request)
    };
    assert_eq!(ids(&forum(json!({"tags": ["70"]}))["posts"]), ["400"]);
    let one = forum(json!({"most": 1, "order": "creation"}));
    assert_eq!((ids(&one["posts"]), &one["open"], &one["order"]), (vec!["500"], &json!(2), &json!("creation")));

    let page = find(&phone, 1, json!({"do": "closedThreads", "channel": "30", "tags": ["70"], "offset": 25}));
    assert_eq!(page["value"], json!({"threads": ["200"], "more": true}));
    phone.asked("GET /channels/30/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag=70&tag_setting=match_some&offset=25");
    // Those that were open are named too: one closed since joins them.
    let closed = || forum(json!({"closed": ["200", "400", "500"]}));
    let shown = closed();
    assert_eq!(ids(&shown["closed"]), ["200"]);
    assert!(shown["closed"][0]["locked"] == true && shown["closed"][0]["text"] == "an old one");
    phone.store().apply("THREAD_UPDATE", &post(400, 1102, json!({"thread_metadata": {"archived": true}})));
    assert_eq!(ids(&closed()["closed"]), ["400", "200"]);
    assert_eq!(ids(&closed()["posts"]), ["500"]);

    let found = find(&phone, 2, json!({"do": "findThreads", "channel": "30", "name": " leaves "}));
    phone.asked("GET /channels/30/threads/search?name=leaves&tag_setting=match_some");
    let found = forum(json!({"found": found["value"]["threads"]}));
    assert_eq!((ids(&found["posts"]), found["closed"].as_array().unwrap().len()), (vec!["200"], 0));
}

#[test]
fn a_post_is_made_with_its_tags_and_files_or_says_why_not() {
    let answer = post(600, 1103, json!({"message": told_first("600", "Look", json!({}))}));
    let phone = garden(1103, 1 << 15, vec![
        ("POST /channels/30/attachments", json!({"attachments": [{"id": 0, "upload_url": "http://127.0.0.1:1/x", "upload_filename": "up/leaf.png"}]})),
        ("POST /channels/30/threads", answer),
        ("POST /channels/20/threads", json!({"refused": 400, "code": 20016, "retry_after": 12.2, "message": "slow"})),
    ]);
    let made = find(&phone, 1, json!({"do": "makePost", "channel": "30", "name": " Yellow ", "text": "Look https://a.com/?utm_source=x", "tags": ["70"], "files": []}));
    assert_eq!(made["value"], json!({"thread": "600"}));
    assert_eq!(phone.asked("POST /channels/30/threads"), format!("POST /channels/30/threads?use_nested_fields=true {}",
        r#"{"name":"Yellow","auto_archive_duration":4320,"applied_tags":["70"],"message":{"content":"Look https://a.com/","sticker_ids":[]}}"#));
    // It is there to be opened, with its text.
    let forum = phone.ask(json!({"do": "forum", "channel": "30"}));
    assert_eq!(forum["posts"].as_array().unwrap().iter().find(|post| post["id"] == "600").unwrap()["text"], "Look");

    let gone = find(&phone, 2, json!({"do": "makePost", "channel": "30", "name": "x", "text": "", "files": [{"path": "/nowhere", "name": "leaf.png", "size": 1}]}));
    assert_eq!(gone["error"], "leaf.png could not be read");
    let long = find(&phone, 3, json!({"do": "makePost", "channel": "30", "name": "x", "text": "a".repeat(2001)}));
    assert_eq!(long["error"], "The text has 2001 characters and can have at most 2000.");
    let slow = find(&phone, 4, json!({"do": "startThread", "channel": "20", "from": null, "name": "x"}));
    assert_eq!(slow["error"], "Slowmode is on: wait 13 seconds before making another.");
}

#[test]
fn a_thread_is_started_from_a_message_and_then_opened_from_it() {
    let public = 1 << 35;
    let answer = |id: &str| json!({"id": id, "type": 11, "guild_id": "5", "parent_id": "20", "name": "Plans", "owner_id": "1104",
        "thread_metadata": {"archived": false}, "member": {"id": id, "user_id": "1104"}});
    let phone = garden(1104, public | 1 << 36, vec![
        ("POST /channels/20/messages/900/threads", answer("900")),
        ("POST /channels/20/threads", answer("950")),
        ("POST /channels/950/messages", json!({"refused": 403, "code": 50013, "message": "Missing Permissions"})),
    ]);
    phone.store().apply("MESSAGE_CREATE", &json!({"id": "900", "channel_id": "20", "content": "## Plans for <@2>\nmore", "timestamp": "2026-12-01T00:00:00+00:00",
        "author": {"id": "2", "username": "ann", "global_name": "Ann"}, "mentions": [{"id": "2", "username": "ann", "global_name": "Ann"}]}));
    let chat = |channel: &str| phone.ask(json!({"do": "chat", "channel": channel, "width": 300, "scale": 2.0}));
    assert!(chat("20")["threads"] == true && chat("20")["canThread"] == true && chat("20")["thread"].is_null());
    assert_eq!(chat("20")["messages"][0]["thread"], Value::Null);
    assert_eq!(phone.ask(json!({"do": "threadName", "channel": "20", "message": "900"})), "Plans for @Annie");

    let made = find(&phone, 1, json!({"do": "startThread", "channel": "20", "from": "900", "name": "Plans"}));
    assert_eq!(made["value"], json!({"thread": "900", "failed": null}));
    assert_eq!(phone.asked("POST /channels/20/messages/900/threads"),
        r#"POST /channels/20/messages/900/threads {"name":"Plans","type":11,"auto_archive_duration":4320,"location":"Message"}"#);
    assert_eq!(chat("20")["messages"][0]["thread"], "900");
    let thread = &chat("900")["thread"];
    assert_eq!((&thread["post"], &thread["place"], &thread["joined"], &thread["canClose"]), (&json!(false), &json!("general"), &json!(true), &json!(true)));

    // A private one, whose first message is refused: it is there all the same.
    let made = find(&phone, 2, json!({"do": "startThread", "channel": "20", "from": null, "name": "Secret", "private": true, "text": "hi"}));
    assert_eq!(made["value"]["thread"], "950");
    assert!(made["value"]["failed"].as_str().unwrap().starts_with("You don't have permission"), "{made}");
    assert!(phone.asked("POST /channels/20/threads").contains(r#""type":12"#));
    assert!(phone.asked("POST /channels/950/messages").contains(r#""content":"hi""#));
    let list = phone.ask(json!({"do": "forum", "channel": "20"}));
    assert_eq!((ids(&list["posts"]), &list["posted"], &list["canPrivate"]), (vec!["950", "900"], &json!(false), &json!(true)));
    assert_eq!(list["posts"][0]["unknown"], false, "only posts are asked about");
}

#[test]
fn a_thread_started_from_a_message_shows_that_message_first() {
    let phone = garden(1105, 0, vec![]);
    phone.store().apply("THREAD_CREATE", &json!({"id": "900", "type": 11, "guild_id": "5", "parent_id": "20", "name": "Plans"}));
    phone.store().apply("MESSAGE_CREATE", &json!({"id": "901", "channel_id": "900", "type": 21, "content": "", "timestamp": "2026-12-01T00:00:00+00:00",
        "author": {"id": "9", "username": "zed"}, "message_reference": {"channel_id": "20", "message_id": "900"},
        "referenced_message": {"id": "900", "channel_id": "20", "content": "Shall we plant?", "timestamp": "2026-12-01T00:00:00+00:00", "author": {"id": "1105", "username": "robin"}}}));
    let first = phone.ask(json!({"do": "chat", "channel": "900", "width": 300, "scale": 2.0}))["messages"][0].clone();
    assert_eq!((&first["id"], &first["text"][0]["text"], &first["system"]), (&json!("901"), &json!("Shall we plant?"), &Value::Null));
    assert!(first["raw"].is_null() && first["thread"].is_null(), "{first}");
}

#[test]
fn what_is_done_with_a_thread_is_asked_of_discord_and_shown() {
    let locked = json!({"archived": true, "locked": true});
    let phone = garden(1106, 1 << 34, vec![
        ("PATCH /channels/400", post(400, 1106, json!({"thread_metadata": locked}))),
        ("PATCH /channels/500", json!({"refused": 403, "code": 50013, "message": "Missing Permissions"})),
    ]);
    phone.ask(json!({"do": "setThread", "thread": "400", "act": "follow", "place": "list"}));
    phone.asked("POST /channels/400/thread-members/@me?location=Context%20Menu");
    phone.ask(json!({"do": "setThread", "thread": "400", "act": "unfollow", "place": "header"}));
    phone.asked("DELETE /channels/400/thread-members/@me?location=Toolbar%20Overflow");
    let menu = |id: &str| phone.ask(json!({"do": "channelMenu", "channel": id}))["thread"].clone();
    assert!(menu("400")["canClose"] == true && menu("400")["canPin"] == true && menu("400")["canOpen"] == false);
    phone.ask(json!({"do": "setThread", "thread": "400", "act": "close", "place": "list"}));
    assert_eq!(phone.asked("PATCH /channels/400"), r#"PATCH /channels/400 {"archived":true}"#);
    Phone::wait("it is closed", || menu("400")["closed"] == true);
    assert!(menu("400")["canClose"] == false && menu("400")["canOpen"] == true && menu("400")["locked"] == true);
    phone.ask(json!({"do": "setThread", "thread": "500", "act": "unpin", "place": "list"}));
    assert_eq!(phone.asked("PATCH /channels/500"), r#"PATCH /channels/500 {"flags":0}"#);
    let notice = phone.told("notice")["text"].as_str().unwrap().to_owned();
    assert!(notice.starts_with("Could not unpin the post: You don't have permission"), "{notice}");
}

#[test]
fn a_locked_thread_is_only_read_by_those_who_do_not_manage_it() {
    let phone = garden(1107, 0, vec![]);
    let chat = || phone.ask(json!({"do": "chat", "channel": "500", "width": 300, "scale": 2.0}));
    assert_eq!(chat()["canSend"], true);
    assert_eq!(chat()["thread"], json!({"post": true, "place": "help", "joined": false, "closed": false, "locked": false, "pinned": true,
        "canClose": false, "canOpen": false, "canLock": false, "canPin": false}));
    phone.store().apply("THREAD_UPDATE", &post(500, 2, json!({"thread_metadata": {"archived": true}})));
    assert!(chat()["canSend"] == true && chat()["thread"]["canOpen"] == true, "writing opens it again");
    phone.store().apply("THREAD_UPDATE", &post(500, 2, json!({"thread_metadata": {"archived": true, "locked": true}})));
    assert!(chat()["canSend"] == false && chat()["thread"]["canOpen"] == false);
}

#[test]
fn a_forum_is_read_when_it_opens_and_when_a_post_comes_while_it_shows() {
    let phone = garden(1109, 0, vec![]);
    let acks = || -> Vec<String> { phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("/ack")).cloned().collect() };
    let unread = || phone.store().read(|state| state.unread(Snowflake(30)));
    let comes = |id: u64| {
        let mut events = phone.store().subscribe();
        phone.store().apply("THREAD_CREATE", &post(id, 2, json!({"newly_created": true})));
        while let Ok(event) = events.try_recv() {
            phone.event(UiEvent::StoreEvent { account: ME, event });
        }
    };
    phone.store().mark_read(Snowflake(30), Snowflake(450));
    phone.ask(json!({"do": "focus", "focused": true}));
    phone.ask(json!({"do": "openChannel", "channel": "20"}));
    phone.ask(json!({"do": "reading", "reading": false, "shown": false}));
    assert!(unread(), "made by someone else, and not looked at");
    phone.ask(json!({"do": "openForum", "channel": "30"}));
    assert!(phone.asked("POST /channels/30/messages/500/ack").contains("token"));
    assert!(!unread());
    comes(600);
    phone.asked("POST /channels/30/messages/600/ack");
    assert!(!unread());

    // The chat is over it; then it is back.
    phone.ask(json!({"do": "openChannel", "channel": "500"}));
    comes(700);
    assert!(unread());
    phone.ask(json!({"do": "reading", "reading": false, "shown": false}));
    phone.asked("POST /channels/30/messages/700/ack");
    // Away from it, and with the phone put away.
    phone.ask(json!({"do": "closeForum"}));
    comes(800);
    phone.ask(json!({"do": "openForum", "channel": "30"}));
    phone.asked("POST /channels/30/messages/800/ack");
    phone.ask(json!({"do": "focus", "focused": false}));
    comes(900);
    assert!(unread());
    assert_eq!(acks().iter().filter(|ack| ack.contains("/channels/30/")).count(), 4, "{:?}", acks());
}

#[test]
fn the_chat_and_the_forum_hear_of_what_concerns_them() {
    let phone = garden(1108, 0, vec![]);
    let hears = |name: &str, data: Value| -> Vec<String> {
        phone.said.lock().unwrap().clear();
        let mut events = phone.store().subscribe();
        phone.store().apply(name, &data);
        while let Ok(event) = events.try_recv() {
            phone.event(UiEvent::StoreEvent { account: ME, event });
        }
        // Longer than changes gather.
        std::thread::sleep(GATHER * 4);
        let said = phone.said.lock().unwrap();
        said.iter().filter(|said| said["type"] == "changed").flat_map(|said| said["what"].as_array().unwrap().clone()).map(|what| what.as_str().unwrap().to_owned()).collect()
    };
    phone.ask(json!({"do": "openChannel", "channel": "500"}));
    std::thread::sleep(GATHER * 4);
    let closed = json!({"thread_metadata": {"archived": true}});
    assert!(hears("THREAD_UPDATE", post(500, 2, closed.clone())).contains(&"messages".to_owned()), "the open one was closed");
    assert!(!hears("THREAD_UPDATE", post(400, 2, closed)).contains(&"messages".to_owned()));
    phone.store().first_messages_answer(Snowflake(30), &[Snowflake(400)], &json!({"threads": {"400": {"first_message": told_first("400", "a", json!({}))}}}));
    let told = hears("MESSAGE_UPDATE", json!({"id": "400", "channel_id": "400", "content": "b"}));
    assert!(told.contains(&"channels".to_owned()) && !told.contains(&"messages".to_owned()), "a forum shows how its posts start");
    assert!(hears("MESSAGE_UPDATE", json!({"id": "401", "channel_id": "400", "content": "b"})).is_empty());
}
