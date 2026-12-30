//! People and servers against a pretend Discord on this machine: what is
//! asked for, and what is drawn from the answers. All made up.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use kc_core::account::Account;

use super::*;

pub(super) const ME: AccountId = 1;

pub(super) type Said = Arc<Mutex<Vec<Value>>>;

pub(super) struct Phone {
    pub(super) app: App,
    /// The events told.
    pub(super) said: Said,
    /// The requests made, as `METHOD path body`.
    pub(super) asked: Arc<Mutex<Vec<String>>>,
}

/// Answers every request from `answers` (the first whose start fits), else
/// with nothing.
fn pretend(answers: Vec<(&'static str, Value)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = asked.clone();
    let answers = Arc::new(answers);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (heard, answers) = (heard.clone(), answers.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let request = line.trim_end().trim_end_matches(" HTTP/1.1").to_owned();
                    let mut length = 0;
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        if header.trim().is_empty() {
                            break;
                        }
                        if let Some((name, value)) = header.split_once(':')
                            && name.eq_ignore_ascii_case("content-length")
                        {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    heard.lock().unwrap().push(format!("{request} {}", String::from_utf8_lossy(&body)).trim().to_owned());
                    let answer = answers.iter().find(|(start, _)| request.starts_with(start)).map(|(_, answer)| answer);
                    // `never`: the answer stays on its way.
                    while answer.is_some_and(|answer| answer["never"] == true) {
                        std::thread::park();
                    }
                    let reply = match answer {
                        Some(answer) => {
                            // `refused` is the status it is refused with.
                            let status = answer["refused"].as_u64().map_or("200 OK".to_owned(), |status| format!("{status} No"));
                            let answer = answer.to_string();
                            format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",
                                answer.len()
                            )
                        }
                        None => "HTTP/1.1 204 No Content\r\n\r\n".to_owned(),
                    };
                    if reader.get_mut().write_all(reply.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (base, asked)
}

impl Phone {
    /// Signed in as `me` (its own number, as some things are kept by it).
    pub(super) fn new(me: u64, answers: Vec<(&'static str, Value)>) -> Self {
        let dir = crate::app::test_folder();
        let _ = std::fs::create_dir_all(&dir);
        let said: Said = Arc::default();
        let heard = said.clone();
        let config = json!({"offline": true, "files": dir, "cache": dir}).to_string();
        let app = App::start(&config, move |event| heard.lock().unwrap().push(serde_json::from_str(event).unwrap()));
        let (base, asked) = pretend(answers);
        let mut session = Session::new(Account { user_id: None, token: Token::new("not-a-token"), label: None });
        session.http = kc_http::HttpClient::with_base(Token::new("not-a-token"), base);
        session.store.apply("READY", &json!({
            "v": 9, "session_id": "s", "user": {"id": me.to_string(), "username": "robin", "global_name": "Robin"},
            "users": [
                {"id": "2", "username": "ann", "global_name": "Ann"}, {"id": "3", "username": "sam"},
                {"id": "4", "username": "kim"}, {"id": "9", "username": "zed"}],
            "relationships": [{"id": "2", "type": 1, "since": "2025-01-02T03:04:05+00:00"}, {"id": "3", "type": 1}, {"id": "4", "type": 3}],
            "presences": [{"user": {"id": "2"}, "status": "online", "client_status": {"mobile": "online"},
                "activities": [{"type": 4, "name": "Custom Status", "state": "repotting", "emoji": {"name": "🌱"}},
                    {"type": 2, "name": "Spotify", "details": "A Song", "state": "A Band"}]}],
            "private_channels": [
                {"id": "10", "type": 1, "recipients": [{"id": "2", "username": "ann", "global_name": "Ann"}], "last_message_id": "100"},
                {"id": "11", "type": 3, "name": "Book Club", "owner_id": me.to_string(), "last_message_id": "200",
                    "recipients": [{"id": "2", "username": "ann", "global_name": "Ann"}, {"id": "3", "username": "sam"}]}],
            "guilds": [{"id": "5", "name": "Garden", "owner_id": "2",
                "roles": [{"id": "5", "name": "@everyone", "permissions": "3072", "position": 0},
                    {"id": "50", "name": "Gardeners", "permissions": "0", "color": 0x2ecc71, "position": 1, "hoist": true}],
                "channels": [{"id": "20", "type": 0, "name": "general", "position": 0, "last_message_id": "300"}]}],
            "merged_members": [[{"user_id": me.to_string(), "roles": [], "joined_at": "2025-03-01T00:00:00+00:00"},
                {"user_id": "2", "nick": "Annie", "roles": ["50"], "joined_at": "2025-03-01T00:00:00+00:00"}]],
            "read_state": {"entries": [{"id": "10", "last_message_id": "100"}, {"id": "11", "last_message_id": "200"}, {"id": "20", "last_message_id": "290"}]},
        }));
        {
            let mut inner = app.shared.lock();
            inner.account = Some(ME);
            inner.session = Some(session);
        }
        Self { app, said, asked }
    }

    pub(super) fn ask(&self, request: Value) -> Value {
        serde_json::from_str(&self.app.call(&request.to_string())).unwrap()
    }

    pub(super) fn wait(what: &str, mut until: impl FnMut() -> bool) {
        for _ in 0..500 {
            if until() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never happened: {what}");
    }

    /// Waits for a request that starts like this, and gives it whole.
    pub(super) fn asked(&self, start: &str) -> String {
        let find = || self.asked.lock().unwrap().iter().find(|asked| asked.starts_with(start)).cloned();
        Self::wait(&format!("{start} among {:?}, said {:?}", self.asked, self.said), || find().is_some());
        find().unwrap()
    }

    pub(super) fn told(&self, kind: &str) -> Value {
        let find = || self.said.lock().unwrap().iter().find(|said| said["type"] == kind).cloned();
        Self::wait(kind, || find().is_some());
        find().unwrap()
    }

    pub(super) fn store(&self) -> kc_state::Store {
        self.app.shared.lock().session.as_ref().unwrap().store.clone()
    }
}

#[test]
fn an_open_dm_says_how_the_other_person_is_and_when_that_changes() {
    let phone = Phone::new(1040, vec![]);
    let changed = |what: &str| {
        phone.said.lock().unwrap().iter().any(|said| said["type"] == "changed" && said["what"].as_array().unwrap().iter().any(|part| part == what))
    };
    // As the gateway hands it on: into the store, then to the app.
    let apply = |name: &str, data: Value| {
        phone.said.lock().unwrap().clear();
        let mut events = phone.store().subscribe();
        phone.store().apply(name, &data);
        while let Ok(event) = events.try_recv() {
            phone.event(UiEvent::StoreEvent { account: ME, event });
        }
        // Longer than changes gather.
        std::thread::sleep(GATHER * 4);
    };
    phone.ask(json!({"do": "openChannel", "channel": "10"}));
    let partner = || phone.ask(json!({"do": "partner", "channel": "10"}));
    assert_eq!(partner(), json!({"user": "2", "status": "online-mobile", "line": {"text": "repotting", "emoji": "🌱", "picture": null}, "lastSeen": null}));

    // Through a server both are in, not as a friend.
    apply("PRESENCE_UPDATE", json!({"guild_id": "5", "user": {"id": "2"}, "status": "idle", "activities": [], "client_status": {"desktop": "idle"}}));
    assert!(changed("partner") && changed("dms"));
    assert_eq!(partner(), json!({"user": "2", "status": "idle", "line": null, "lastSeen": null}));
    // Nothing new, or someone else: the bar is not drawn again.
    apply("PRESENCE_UPDATE", json!({"user": {"id": "2"}, "status": "idle", "activities": [], "client_status": {"desktop": "idle"}}));
    assert!(!changed("partner"));
    apply("PRESENCE_UPDATE", json!({"guild_id": "5", "user": {"id": "9"}, "status": "dnd", "activities": [], "client_status": {"desktop": "dnd"}}));
    assert!(!changed("partner") && !changed("dms"));

    // Gone, with their last activity still in what Discord sent.
    apply("PRESENCE_UPDATE", json!({"user": {"id": "2"}, "status": "offline", "activities": [{"type": 0, "name": "Celeste"}], "client_status": {}}));
    assert!(changed("partner"));
    assert_eq!(partner(), json!({"user": "2", "status": "offline", "line": null, "lastSeen": "Last seen just now"}));
    // The lists and the profile say it too, not what they did before.
    let friends = phone.ask(json!({"do": "friends"}));
    assert_eq!((&friends["friends"][0]["lastSeen"], &friends["friends"][0]["line"]), (&json!("Last seen just now"), &Value::Null));
    assert_eq!(friends["friends"][1]["lastSeen"], Value::Null, "never seen here");
    phone.ask(json!({"do": "openProfile", "user": "2", "server": null}));
    assert_eq!(phone.ask(json!({"do": "profile"}))["lastSeen"], "Last seen just now");

    // They left an hour ago, and then write all the same.
    let hour_ago = kc_state::time::unix_millis_now() - 3_600_000;
    phone.store().write(|state| state.last_seen = kc_state::LastSeen::new(HashMap::from([(Snowflake(2), hour_ago)])));
    assert_eq!(partner()["lastSeen"], "Last seen 1 hour ago");
    let now = Snowflake::from_unix_millis(kc_state::time::unix_millis_now(), 0);
    apply("MESSAGE_CREATE", json!({"id": now.to_string(), "channel_id": "10", "content": "psst", "author": {"id": "2", "username": "ann"}, "timestamp": "2026-12-01T00:00:00+00:00"}));
    assert!(changed("partner"));
    assert_eq!(partner()["lastSeen"], "Last seen just now");

    // A group has no one to show, nor has a server.
    for channel in ["11", "20"] {
        phone.ask(json!({"do": "openChannel", "channel": channel}));
        assert_eq!(phone.ask(json!({"do": "partner", "channel": channel})), Value::Null);
    }
}

#[test]
fn a_profile_shows_at_once_and_then_what_discord_adds() {
    let phone = Phone::new(1001, vec![
        ("GET /users/2/profile", json!({
            "user": {"id": "2", "username": "ann"},
            "user_profile": {"bio": "I grow **roses**", "pronouns": "she/her", "theme_colors": [1, 2]},
            "guild_member": {"nick": "Annie", "joined_at": "2025-03-01T00:00:00+00:00"},
            "guild_member_profile": {"bio": "", "pronouns": "they/them"},
            "mutual_friends": [{"id": "3", "username": "sam"}],
            "mutual_guilds": [{"id": "5", "nick": null}],
            "connected_accounts": [{"type": "github", "id": "7", "name": "annx", "verified": true}]})),
        ("GET /users/%40me/notes/2", json!({"note": "from the market"})),
        ("GET /users/@me/notes/2", json!({"note": "from the market"})),
    ]);
    phone.ask(json!({"do": "openProfile", "user": "2", "server": "5"}));
    let first = phone.ask(json!({"do": "profile"}));
    assert_eq!(first["server"]["name"], "Annie");
    assert_eq!((&first["global"]["name"], &first["relation"]), (&json!("Ann"), &json!("friend")));
    assert_eq!(first["line"], json!({"text": "repotting", "emoji": "🌱", "picture": null}));
    assert_eq!(first["roles"][0]["name"], "Gardeners");
    assert_eq!(first["activities"][1]["title"], "Listening to Spotify");
    assert_eq!(first["groups"][0]["name"], "Book Club");
    let whole = || phone.ask(json!({"do": "profile"}));
    Phone::wait("the profile", || whole()["loading"] == false && whole()["note"].is_string());
    let whole = whole();
    assert_eq!(whole["note"], "from the market");
    assert_eq!(whole["global"]["bio"][1]["text"], "roses");
    assert_eq!((&whole["server"]["pronouns"], &whole["global"]["pronouns"]), (&json!("they/them"), &json!("she/her")));
    assert_eq!((&whole["friends"][0]["name"], &whole["servers"][0]["name"]), (&json!("sam"), &json!("Garden")));
    assert_eq!(whole["connections"][0]["url"], "https://github.com/annx");
    // A popout in the server it was opened in, as the desktop asks.
    let asked = phone.asked("GET /users/2/profile");
    assert!(asked.contains("type=popout") && asked.contains("guild_id=5"), "{asked}");
}

#[test]
fn the_member_list_has_its_groups_or_who_is_known() {
    let phone = Phone::new(1002, vec![]);
    let group = phone.ask(json!({"do": "members", "channel": "11"}));
    assert_eq!((&group["group"], &group["owner"], &group["rows"][0]["header"]), (&json!(true), &json!(true), &json!("MEMBERS")));
    assert_eq!(group["rows"].as_array().unwrap().len(), 4);
    phone.store().apply("GUILD_MEMBER_LIST_UPDATE", &json!({
        "guild_id": "5", "id": "everyone", "member_count": 40, "online_count": 7,
        "groups": [{"id": "50", "count": 1}, {"id": "online", "count": 1}],
        "ops": [{"op": "SYNC", "range": [0, 99], "items": [
            {"group": {"id": "50", "count": 1}},
            {"member": {"user": {"id": "2", "username": "ann", "global_name": "Ann"}, "nick": "Annie", "roles": ["50"],
                "presence": {"user": {"id": "2"}, "status": "online", "client_status": {"mobile": "online"}, "activities": []}}},
            {"group": {"id": "online", "count": 1}},
            {"member": {"user": {"id": "9", "username": "zed", "bot": true}, "roles": [],
                "presence": {"user": {"id": "9"}, "status": "idle", "client_status": {"web": "idle"}, "activities": []}}}]}]}));
    let server = phone.ask(json!({"do": "members", "channel": "20"}));
    assert_eq!((&server["total"], &server["online"]), (&json!(40), &json!(7)));
    let rows = server["rows"].as_array().unwrap();
    assert_eq!(rows[0]["header"], "GARDENERS — 1");
    assert_eq!((&rows[1]["name"], &rows[1]["color"], &rows[1]["status"]), (&json!("Annie"), &json!(0x2ecc71), &json!("online-mobile")));
    assert_eq!((&rows[3]["bot"], &rows[3]["status"]), (&json!(true), &json!("idle")));
}

#[test]
fn a_new_dm_opens_when_it_is_made_and_an_old_one_at_once() {
    let phone = Phone::new(1003, vec![(
        "POST /users/@me/channels",
        json!({"id": "77", "type": 1, "recipients": [{"id": "9", "username": "zed"}]}),
    )]);
    assert_eq!(phone.ask(json!({"do": "message", "user": "2"})), json!({"channel": "10"}));
    assert_eq!(phone.ask(json!({"do": "message", "user": "9"})), Value::Null);
    assert_eq!(phone.told("openChannel")["channel"], "77");
    assert!(phone.store().read(|state| state.channels.contains_key(&Snowflake(77))));
}

#[test]
fn the_safety_limits_ask_before_the_third_request() {
    let phone = Phone::new(1004, vec![]);
    for name in ["one", "two"] {
        assert_eq!(phone.ask(json!({"do": "addFriend", "name": name})), Value::Null);
    }
    let third = phone.ask(json!({"do": "addFriend", "name": "three"}));
    assert_eq!(third["ask"]["title"], "Send Another Friend Request?");
    assert_eq!(phone.ask(json!({"do": "addFriend", "name": "three", "anyway": true})), Value::Null);
    Phone::wait("three requests", || phone.asked.lock().unwrap().iter().filter(|asked| asked.starts_with("POST")).count() == 3);
    // Accepting is not sending.
    assert_eq!(phone.ask(json!({"do": "befriend", "user": "4", "place": "friends"})), Value::Null);
    phone.asked("PUT /users/@me/relationships/4");
}

#[test]
fn friends_and_pins() {
    let phone = Phone::new(1005, vec![]);
    let friends = phone.ask(json!({"do": "friends"}));
    assert_eq!((&friends["friends"][0]["name"], &friends["friends"][0]["status"]), (&json!("Ann"), &json!("online-mobile")));
    assert_eq!(friends["incoming"][0]["username"], "kim");
    let names = || -> Vec<String> {
        let dms = phone.ask(json!({"do": "dms"}));
        dms.as_array().unwrap().iter().map(|dm| dm["name"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(names(), ["Book Club", "Ann"]);
    phone.ask(json!({"do": "pinDm", "channel": "10"}));
    assert_eq!(names(), ["Ann", "Book Club"]);
    phone.ask(json!({"do": "pinDm", "channel": "10"}));
    assert_eq!(names(), ["Book Club", "Ann"]);
    let pick = phone.ask(json!({"do": "pickFriends", "group": "11"}));
    assert_eq!((&pick["members"], pick["friends"].as_array().unwrap().len()), (&json!(3), 0));
}

#[test]
fn own_status_and_profile_send_only_what_changed() {
    let phone = Phone::new(1006, vec![]);
    phone.ask(json!({"do": "setStatus", "status": "dnd"}));
    phone.asked("PATCH /users/@me/settings-proto/1");
    phone.ask(json!({"do": "setCustomStatus", "text": "in the shed", "emoji": "bee:55"}));
    let session = phone.ask(json!({"do": "session"}));
    assert_eq!((&session["status"], &session["line"]["text"]), (&json!("dnd"), &json!("in the shed")));
    assert!(session["line"]["picture"].as_str().unwrap().contains("/emojis/55."));
    phone.ask(json!({"do": "saveProfile", "server": null, "name": null, "bio": null, "pronouns": "they/them", "avatar": null}));
    let asked = phone.asked("PATCH /users/%40me/profile");
    assert!(asked.ends_with(r#"{"pronouns":"they/them"}"#), "{asked}");
}

#[test]
fn a_server_is_muted_read_and_its_invite_made() {
    let phone = Phone::new(1007, vec![
        ("PATCH /users/@me/guilds/settings", json!([{"guild_id": "5", "muted": true, "mute_config": null, "channel_overrides": []}])),
        ("POST /channels/20/invites", json!({"code": "roses"})),
        ("GET /invites/roses", json!({"code": "roses", "guild": {"id": "6", "name": "Rose Club"}, "approximate_member_count": 12})),
    ]);
    let menu = phone.ask(json!({"do": "serverMenu", "server": "5"}));
    assert_eq!((&menu["muted"], &menu["owner"], &menu["unread"]), (&json!(false), &json!(false), &json!(true)));
    phone.ask(json!({"do": "muteFor", "server": "5", "channel": null, "seconds": -1}));
    let asked = phone.asked("PATCH /users/@me/guilds/settings");
    assert!(asked.contains(r#""selected_time_window":-1"#), "{asked}");
    Phone::wait("muted", || phone.ask(json!({"do": "serverMenu", "server": "5"}))["muted"] == true);

    assert_eq!(phone.ask(json!({"do": "serverMenu", "server": "5"}))["mutedUntil"], Value::Null);
    phone.asked.lock().unwrap().clear();
    // One channel for an hour; it ends by itself.
    phone.ask(json!({"do": "muteFor", "server": null, "channel": "20", "seconds": 3600}));
    let asked = phone.asked("PATCH /users/@me/guilds/settings");
    assert!(asked.contains(r#""channel_overrides":{"20":{"#) && asked.contains(r#""end_time":"2"#) && asked.contains(r#""selected_time_window":3600"#), "{asked}");
    let soon = kc_state::time::unix_millis_now() + 1500;
    phone.store().apply("USER_GUILD_SETTINGS_UPDATE", &json!({"guild_id": "5", "muted": true, "mute_config": null, "channel_overrides": [
        {"channel_id": "20", "muted": true, "mute_config": {"selected_time_window": 900, "end_time": format!("{}.{:03}Z", kc_state::time::millis_to_iso(soon), soon % 1000)}}]}));
    let menu = || phone.ask(json!({"do": "channelMenu", "channel": "20"}));
    assert_eq!((&menu()["muted"], &menu()["mutedUntil"]), (&json!(true), &json!(soon)));
    phone.said.lock().unwrap().clear();
    phone.ask(json!({"do": "servers"}));
    phone.told("changed");
    assert_eq!((&menu()["muted"], &menu()["mutedUntil"]), (&json!(false), &Value::Null));
    phone.asked.lock().unwrap().clear();
    phone.ask(json!({"do": "serverLevel", "server": "5", "level": 1}));
    assert!(phone.asked("PATCH /users/@me/guilds/settings").contains(r#"{"guilds":{"5":{"message_notifications":1}}}"#));

    // A server's mute leaves its channels in Unreads, as on the desktop.
    assert_eq!(phone.ask(json!({"do": "unreads"}))[0]["place"], "#general · Garden");
    phone.ask(json!({"do": "readServers", "servers": ["5"]}));
    assert_eq!(phone.ask(json!({"do": "unreads"})), json!([]));
    assert!(phone.asked("POST /read-states/ack-bulk").contains(r#""message_id":"300""#));

    phone.ask(json!({"do": "createInvite", "channel": "20", "age": 5, "uses": 0}));
    assert_eq!(phone.told("invite")["link"], "https://discord.gg/roses");
    phone.ask(json!({"do": "lookUpInvite", "text": "https://discord.gg/roses?x=1"}));
    let invited = phone.told("invited");
    assert_eq!((&invited["name"], &invited["members"], &invited["joined"]), (&json!("Rose Club"), &json!(12), &json!(false)));
}

#[test]
fn mentions_come_filtered() {
    let mention = |id: u64, guild: Option<&str>| json!({"id": id.to_string(), "channel_id": if guild.is_some() { "20" } else { "10" },
        "guild_id": guild, "author": {"id": "2", "username": "ann", "global_name": "Ann"}, "content": "hey <@1008>",
        "mentions": [{"id": "1008", "username": "robin", "global_name": "Robin"}]});
    let phone = Phone::new(1008, vec![("GET /users/@me/mentions", json!([mention(9, Some("5")), mention(8, None)]))]);
    phone.ask(json!({"do": "mentions"}));
    let now = || phone.ask(json!({"do": "mentions"}));
    Phone::wait("mentions", || now()["mentions"].as_array().unwrap().len() == 2);
    let list = now();
    assert_eq!((&list["mentions"][0]["place"], &list["mentions"][1]["place"]), (&json!("#general · Garden"), &json!("Ann")));
    assert_eq!(list["mentions"][0]["message"]["text"][1]["text"], "@Robin");
    assert_eq!((&list["more"], &list["loading"]), (&json!(false), &json!(false)));
    phone.ask(json!({"do": "removeMention", "message": "9"}));
    phone.asked("DELETE /users/@me/mentions/9");
    assert_eq!(now()["mentions"].as_array().unwrap().len(), 1);
}

#[test]
fn being_removed_is_told_unless_it_was_ones_own_doing() {
    use kc_app::account_watch::{AccountChange, Removal, RemovalKind};
    let phone = Phone::new(1009, vec![]);
    let removal = Removal { kind: RemovalKind::Friend, id: "2".into(), name: "Ann".into(), icon: None, at: 5, while_closed: false };
    phone.app.shared.event(UiEvent::AccountChange { account: ME, change: AccountChange::Removed(removal) });
    assert_eq!(phone.told("removal")["title"], "Ann removed you as a friend");
    assert_eq!(phone.ask(json!({"do": "removals"}))[0]["what"], "Removed you as a friend");
    phone.ask(json!({"do": "clearRemovals"}));
    assert_eq!(phone.ask(json!({"do": "removals"})), json!([]));
}

// -- several accounts --------------------------------------------------------

impl Phone {
    /// A second account beside the first: `Sky` (user 60, key "second"),
    /// with a DM with Ann.
    fn with_second(&self) -> AccountId {
        let id = 2;
        let session = Session::new(Account { user_id: None, token: Token::new("another-made-up"), label: None });
        session.store.apply("READY", &json!({
            "v": 9, "session_id": "t", "user": {"id": "60", "username": "sky", "global_name": "Sky"},
            "users": [{"id": "2", "username": "ann", "global_name": "Ann"}],
            "private_channels": [{"id": "90", "type": 1, "recipients": [{"id": "2", "username": "ann", "global_name": "Ann"}]}],
            "guilds": [],
        }));
        let mut inner = self.app.shared.lock();
        inner.key = "first".into();
        inner.park();
        inner.account = Some(id);
        inner.key = "second".into();
        inner.session = Some(session);
        inner.park();
        inner.unpark(ME);
        id
    }

    fn write_to_second(&self, id: AccountId, message: u64) {
        let store = self.app.shared.lock().parked[&id].session.store.clone();
        store.apply("MESSAGE_CREATE", &json!({
            "id": (message << 22).to_string(), "channel_id": "90", "type": 0, "content": "are you there?",
            "timestamp": "2026-12-22T10:00:00.000000+00:00",
            "author": {"id": "2", "username": "ann", "global_name": "Ann"},
        }));
        self.app.shared.event(UiEvent::StoreEvent {
            account: id,
            event: StoreEvent::MessageAdded { channel_id: Snowflake(90), message_id: Snowflake(message << 22) },
        });
    }
}

#[test]
fn an_account_aside_still_notifies_and_says_whose_it_is() {
    let phone = Phone::new(1010, vec![]);
    let second = phone.with_second();
    phone.write_to_second(second, 5_000);
    let told = phone.told("message");
    assert_eq!((&told["account"], &told["channel"], &told["title"]), (&json!("second"), &json!("90"), &json!("Ann")));
    let accounts = phone.ask(json!({"do": "accounts"}));
    assert_eq!((&accounts[0]["name"], &accounts[0]["front"]), (&json!("Robin"), &json!(true)));
    assert_eq!((&accounts[1]["name"], &accounts[1]["front"], &accounts[1]["mentions"]), (&json!("Sky"), &json!(false), &json!(1)));
    // Reading it from the notification reads it on that account, and leaves
    // the one in front alone.
    phone.ask(json!({"do": "markRead", "account": "second", "channel": "90"}));
    assert_eq!(phone.told("read")["account"], "second");
    assert_eq!(phone.ask(json!({"do": "accounts"}))[1]["mentions"], 0);
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Robin");
}

#[test]
fn switching_shows_the_other_account_and_keeps_the_first() {
    let phone = Phone::new(1011, vec![]);
    phone.with_second();
    phone.ask(json!({"do": "switchAccount", "account": "second"}));
    assert_eq!(phone.told("switched")["account"], "second");
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Sky");
    assert_eq!(phone.ask(json!({"do": "dms"}))[0]["id"], "90");
    phone.ask(json!({"do": "switchAccount", "account": "first"}));
    assert_eq!(phone.ask(json!({"do": "dms"})).as_array().unwrap().len(), 2);
}

#[test]
fn logging_out_of_one_leaves_the_other() {
    let phone = Phone::new(1012, vec![]);
    phone.with_second();
    phone.ask(json!({"do": "logOut", "account": "first"}));
    assert_eq!(phone.told("loggedOut")["account"], "first");
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Sky");
    phone.ask(json!({"do": "logOut"}));
    assert_eq!(phone.ask(json!({"do": "session"})), json!({"signedIn": false}));
}

#[test]
fn a_refused_token_stops_the_connection_only_when_it_is_the_last() {
    let phone = Phone::new(1013, vec![]);
    let second = phone.with_second();
    let refused = |account| UiEvent::GatewayClosed { account, code: Some(4004), reason: String::new(), fatal: true };
    phone.app.shared.event(refused(second));
    assert_eq!(phone.told("tokenRefused")["account"], "second");
    assert!(phone.said.lock().unwrap().iter().all(|said| said["type"] != "link"));
    phone.app.shared.event(refused(ME));
    assert_eq!(phone.told("link")["state"], "signedOut");
}

#[test]
fn a_call_on_the_other_account_rings_and_answering_goes_there() {
    let phone = Phone::new(1014, vec![]);
    let second = phone.with_second();
    phone.app.shared.event(UiEvent::CallRinging { account: second, channel_id: Snowflake(90), ringing: true, anyone: true });
    let ring = phone.told("ring");
    assert_eq!((&ring["account"], &ring["name"]), (&json!("second"), &json!("Ann")));
    phone.ask(json!({"do": "acceptCall", "channel": "90"}));
    assert_eq!(phone.told("openChannel")["channel"], "90");
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Sky");
    assert_eq!(phone.ask(json!({"do": "call"}))["state"], "connecting");
}

#[test]
fn signing_in_again_takes_the_old_logins_place() {
    let phone = Phone::new(1015, vec![]);
    phone.with_second();
    let sky: kc_state::User = serde_json::from_value(json!({"id": "60", "username": "sky", "global_name": "Sky"})).unwrap();
    phone.app.shared.signed_in(sky, Token::new("a-new-made-up-one"));
    assert_eq!(phone.told("signedIn")["account"], "second");
    let accounts = phone.ask(json!({"do": "accounts"}));
    assert_eq!(accounts.as_array().unwrap().len(), 2);
    assert_eq!((&accounts[1]["key"], &accounts[1]["front"]), (&json!("second"), &json!(true)));
}

#[test]
fn channels_not_picked_are_listed_only_when_open_or_asked_for() {
    let phone = Phone::new(1017, vec![]);
    let channel = |id: u64| json!({"id": id.to_string(), "type": 0, "name": format!("c{id}"), "position": id});
    phone.store().apply("READY", &json!({
        "v": 9, "session_id": "s", "user": {"id": "1017", "username": "me"},
        "guilds": [{"id": "50", "name": "g", "owner_id": "2", "roles": [{"id": "50", "name": "@everyone", "permissions": "68608"}],
            "features": ["COMMUNITY", "GUILD_ONBOARDING", "GUILD_SERVER_GUIDE"], "channels": [channel(60), channel(61)]}],
        "user_guild_settings": [{"guild_id": "50", "flags": 1 << 14, "channel_overrides": [{"channel_id": "60", "flags": 1 << 12}]}],
    }));
    let listed = || {
        let sections = phone.ask(json!({"do": "channels", "server": "50"}));
        let rows = sections.as_array().unwrap().iter().flat_map(|section| section["channels"].as_array().unwrap().clone());
        rows.map(|row| row["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(listed(), ["60"]);
    phone.ask(json!({"do": "openChannel", "channel": "61"}));
    assert_eq!(listed(), ["60", "61"], "the one open stays");
    phone.ask(json!({"do": "openChannel", "channel": "60"}));
    assert_eq!(listed(), ["60"]);
    phone.ask(json!({"do": "showHidden", "on": true}));
    assert_eq!(listed(), ["60", "61"]);
}

#[test]
fn messages_that_did_not_load_say_so_and_are_asked_for_again() {
    let phone = Phone::new(1016, vec![("GET /channels/10/messages", json!({"never": true}))]);
    let chat = || phone.ask(json!({"do": "chat", "channel": "10", "width": 300, "scale": 3.0}));
    let fail = |refused| phone.event(UiEvent::HistoryFailed { account: ME, channel: DM, refused });
    phone.ask(json!({"do": "openChannel", "channel": "10"}));
    assert_eq!((&chat()["loading"], &chat()["failed"]), (&json!(true), &json!(false)));
    fail(false);
    assert_eq!((&chat()["loading"], &chat()["failed"], &chat()["refused"]), (&json!(false), &json!(true), &json!(false)));
    // Opened again, it is on its way again.
    phone.ask(json!({"do": "openChannel", "channel": "10"}));
    assert_eq!((&chat()["loading"], &chat()["failed"]), (&json!(true), &json!(false)));
    fail(true);
    assert_eq!(chat()["refused"], true);
    // What is there after all is shown.
    let message = json!({"id": "70", "channel_id": "10", "type": 0, "content": "hi", "timestamp": "2026-12-22T10:00:00.000000+00:00",
        "author": {"id": "2", "username": "ann"}});
    phone.store().load_history(DM, vec![serde_json::from_value(message).unwrap()]);
    assert_eq!(chat()["failed"], false);
}

#[test]
fn what_is_sent_stays_with_the_account_it_was_written_on() {
    let taken = |channel: &str| {
        json!({"id": "9000", "channel_id": channel, "type": 0, "content": "", "timestamp": "2026-12-22T10:00:00.000000+00:00",
            "author": {"id": "2", "username": "ann"}})
    };
    let phone = Phone::new(1012, vec![("POST /channels/10/messages", taken("10"))]);
    let second = phone.with_second();
    let (base, theirs) = pretend(vec![("POST /channels/90/messages", taken("90"))]);
    let http = kc_http::HttpClient::with_base(Token::new("another-made-up"), base);
    phone.app.shared.lock().parked.get_mut(&second).unwrap().session.http = http;

    // Two parts, and the account is switched before they are out.
    let long = format!("{} {}", "a".repeat(1990), "b".repeat(1990));
    let asks = phone.ask(json!({"do": "send", "channel": "10", "text": long, "replyTo": null}));
    let long_one = &asks["tooLong"];
    assert_eq!((&long_one["length"], &long_one["limit"], &long_one["parts"]), (&json!(3981), &json!(2000), &json!(2)));
    assert_eq!((&long_one["mayAttach"], &long_one["slowmode"], &long_one["filesFull"]), (&json!(true), &json!(false), &json!(false)));
    assert_eq!(long_one["text"], long.as_str());
    assert_eq!(phone.ask(json!({"do": "send", "channel": "10", "text": long, "replyTo": null, "split": true})), true);
    phone.ask(json!({"do": "switchAccount", "account": "second"}));
    let sends = |asked: &Mutex<Vec<String>>, channel: &str| {
        let start = format!("POST /channels/{channel}/messages");
        asked.lock().unwrap().iter().filter(|asked| asked.starts_with(&start)).count()
    };
    Phone::wait("both parts from the first", || sends(&phone.asked, "10") == 2);

    // An answer in a notification goes out as the one it was for.
    phone.ask(json!({"do": "switchAccount", "account": "first"}));
    phone.ask(json!({"do": "reply", "account": "second", "channel": "90", "text": "I am"}));
    Phone::wait("the answer from the second", || sends(&theirs, "90") == 1);
    assert_eq!((sends(&theirs, "10"), sends(&phone.asked, "90")), (0, 0));
}

// -- a call, and another account shown ---------------------------------------

const DM: Snowflake = Snowflake(10);
const THEIRS: Snowflake = Snowflake(90);

impl Phone {
    pub(super) fn event(&self, event: UiEvent) {
        self.app.shared.event(event);
    }

    /// In a call with Ann on the first account, with the second one shown.
    fn in_call_elsewhere(me: u64) -> (Self, AccountId) {
        let phone = Self::new(me, vec![]);
        let second = phone.with_second();
        for user in [me, 2] {
            phone.store().apply("VOICE_STATE_UPDATE", &json!({
                "user_id": user.to_string(), "guild_id": null, "channel_id": "10", "session_id": "x",
            }));
        }
        phone.ask(json!({"do": "joinCall", "channel": "10"}));
        phone.connected(ME, DM);
        phone.ask(json!({"do": "switchAccount", "account": "second"}));
        assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Sky");
        assert_eq!(phone.sent(), [(ME, "join")]);
        (phone, second)
    }

    /// The session says it once when the connection starts, and once made.
    fn connected(&self, account: AccountId, channel_id: Snowflake) {
        self.event(UiEvent::VoiceJoined { account, channel_id });
        self.event(UiEvent::VoiceJoined { account, channel_id });
    }

    /// What was asked of which account's call since last asked.
    fn sent(&self) -> Vec<(AccountId, &'static str)> {
        std::mem::take(&mut self.app.shared.sent.lock().unwrap())
    }

    fn call(&self) -> Value {
        self.ask(json!({"do": "call"}))
    }

    fn count(&self, kind: &str) -> usize {
        self.said.lock().unwrap().iter().filter(|said| said["type"] == kind).count()
    }
}

#[test]
fn a_call_goes_on_as_its_account_while_another_is_shown() {
    let (phone, _) = Phone::in_call_elsewhere(1020);
    let call = phone.call();
    assert_eq!((&call["title"], &call["state"]), (&json!("Ann"), &json!("connected")));
    assert_eq!((&call["account"], &call["accountName"]), (&json!("first"), &json!("Robin")));
    assert_eq!(call["people"].as_array().unwrap().len(), 2);
    let me = call["people"].as_array().unwrap().iter().find(|person| person["me"] == true).unwrap();
    assert_eq!(me["name"], "Robin");
    // The account shown is in no call, and does not know that channel.
    assert_eq!(phone.ask(json!({"do": "callIn", "channel": "90"}))["state"], "none");
    assert_eq!(phone.ask(json!({"do": "callIn", "channel": "10"})), Value::Null);
    assert_eq!(phone.ask(json!({"do": "dmCalls"})), json!([]));

    let quality = json!({"height": 720, "fps": 30});
    let ask = |request: Value| {
        phone.ask(request);
        phone.sent()
    };
    assert_eq!(ask(json!({"do": "mute", "muted": true})), [(ME, "mute")]);
    assert_eq!(phone.call()["muted"], true);
    assert_eq!(ask(json!({"do": "deafen", "deafened": true})), [(ME, "deafen")]);
    let volumes = VOLUMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(ask(json!({"do": "userVolume", "user": "2", "volume": 0.5})), [(ME, "volume")]);
    assert_eq!(ask(json!({"do": "streamVolume", "user": "2", "volume": 0.25})), [(ME, "stream volume")]);
    drop(volumes);
    assert_eq!(ask(json!({"do": "watch", "user": "2"})), [(ME, "watch")]);
    phone.event(UiEvent::StreamWatch { account: ME, user_id: Some(Snowflake(2)) });
    assert_eq!(phone.call()["watching"], "2");
    assert_eq!(ask(json!({"do": "stopWatching"})), [(ME, "stop watching")]);
    // A build with the desktop's capture has no phone's camera or screen.
    let camera = phone.ask(json!({"do": "camera", "quality": quality})) == true;
    assert_eq!(camera, kc_app::media::phone_camera().is_some());
    assert_eq!(phone.sent(), if camera { vec![(ME, "camera")] } else { vec![] });
    phone.event(UiEvent::CameraStarted { account: ME });
    assert_eq!(phone.call()["camera"], true);
    assert_eq!(ask(json!({"do": "cameraOff"})), [(ME, "camera off")]);
    // Asked of the call's account, which may; there is no screen to take here.
    assert_eq!(phone.ask(json!({"do": "share", "quality": quality, "sound": true})), false);
    assert!(phone.told("callTrouble")["text"].as_str().unwrap().starts_with("Could not share the screen"));
    phone.event(UiEvent::StreamStarted { account: ME });
    assert_eq!(phone.call()["share"], "live");
    assert_eq!(ask(json!({"do": "tuneShare", "quality": quality, "sound": true})), [(ME, "tune"), (ME, "share sound")]);
    assert_eq!(ask(json!({"do": "stopShare"})), [(ME, "stop share")]);
    phone.event(UiEvent::VoiceSpeaking { account: ME, user_id: Snowflake(2), speaking: true });
    assert_eq!(phone.told("speaking")["user"], "2");

    // Back to its own account: nothing to add to its name.
    phone.ask(json!({"do": "switchAccount", "account": "first"}));
    let call = phone.call();
    assert_eq!((&call["state"], &call["muted"], &call["accountName"]), (&json!("connected"), &json!(true), &Value::Null));
    assert_eq!(phone.sent(), []);
}

#[test]
fn a_call_is_left_from_the_other_account_and_nothing_else_is() {
    let (phone, second) = Phone::in_call_elsewhere(1021);
    // Nothing the other account's connection says is about this call.
    phone.event(UiEvent::VoiceLeft { account: second, lost: true });
    phone.event(UiEvent::VoiceError { account: second, message: "lost".into() });
    phone.event(UiEvent::CameraStarted { account: second });
    let call = phone.call();
    assert_eq!((&call["state"], &call["camera"]), (&json!("connected"), &json!(false)));
    phone.ask(json!({"do": "leaveCall"}));
    assert_eq!(phone.call(), Value::Null);
    phone.ask(json!({"do": "mute", "muted": true}));
    assert_eq!(phone.sent(), [(ME, "leave")]);
    phone.ask(json!({"do": "switchAccount", "account": "first"}));
    assert_eq!(phone.call(), Value::Null);
}

#[test]
fn logging_out_ends_only_ones_own_call() {
    let (phone, second) = Phone::in_call_elsewhere(1022);
    phone.ask(json!({"do": "logOut"}));
    assert_eq!(phone.sent(), [(second, "stop")]);
    let call = phone.call();
    assert_eq!((&call["state"], &call["accountName"]), (&json!("connected"), &Value::Null), "its account is shown again");
    phone.ask(json!({"do": "logOut"}));
    assert_eq!((phone.sent(), phone.call()), (vec![(ME, "leave"), (ME, "stop")], Value::Null));

    let (phone, _) = Phone::in_call_elsewhere(1023);
    phone.ask(json!({"do": "logOut", "account": "first"}));
    assert_eq!((phone.sent(), phone.call()), (vec![(ME, "leave"), (ME, "stop")], Value::Null));
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Sky");
    phone.ask(json!({"do": "mute", "muted": true}));
    assert_eq!(phone.sent(), [], "nobody's call to mute");
}

#[test]
fn a_refused_token_ends_only_ones_own_call() {
    let (phone, second) = Phone::in_call_elsewhere(1024);
    let refused = |account| UiEvent::GatewayClosed { account, code: Some(4004), reason: String::new(), fatal: true };
    phone.event(refused(second));
    assert_eq!(phone.call()["state"], "connected");
    phone.event(refused(ME));
    phone.event(UiEvent::VoiceLeft { account: ME, lost: true });
    assert_eq!((phone.call(), phone.sent()), (Value::Null, vec![]));
}

#[test]
fn a_ring_on_the_account_shown_takes_the_place_of_the_call_only_when_answered() {
    let (phone, second) = Phone::in_call_elsewhere(1025);
    let ring = |ringing| UiEvent::CallRinging { account: second, channel_id: THEIRS, ringing, anyone: ringing };
    phone.event(ring(true));
    assert_eq!(phone.told("ring")["account"], "second");
    phone.ask(json!({"do": "declineCall", "channel": "90"}));
    assert_eq!((phone.call()["state"].clone(), phone.sent()), (json!("connected"), vec![]));
    // Its own account's word on that channel is about another ring.
    phone.event(ring(true));
    phone.event(UiEvent::CallRinging { account: ME, channel_id: THEIRS, ringing: false, anyone: false });
    assert_eq!(phone.count("ringStopped"), 1);
    phone.ask(json!({"do": "acceptCall", "channel": "90"}));
    assert_eq!(phone.sent(), [(ME, "leave"), (second, "join")]);
    // The old call's end is said late, and does not end the new one.
    phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
    phone.connected(second, THEIRS);
    let call = phone.call();
    assert_eq!((&call["account"], &call["state"], &call["accountName"]), (&json!("second"), &json!("connected"), &Value::Null));
}

#[test]
fn a_ring_on_the_account_aside_is_answered_there() {
    let (phone, second) = Phone::in_call_elsewhere(1026);
    phone.ask(json!({"do": "leaveCall"}));
    phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
    phone.ask(json!({"do": "joinCall", "channel": "90"}));
    phone.connected(second, THEIRS);
    assert_eq!(phone.sent(), [(ME, "leave"), (second, "join")]);
    phone.event(UiEvent::CallRinging { account: ME, channel_id: DM, ringing: true, anyone: true });
    assert_eq!(phone.told("ring")["account"], "first");
    phone.ask(json!({"do": "acceptCall", "channel": "10"}));
    assert_eq!(phone.sent(), [(second, "leave"), (ME, "join")]);
    assert_eq!(phone.ask(json!({"do": "session"}))["name"], "Robin");
    assert_eq!(phone.call()["account"], "first");
}

#[test]
fn joining_from_the_account_shown_leaves_the_call_on_the_other() {
    let (phone, second) = Phone::in_call_elsewhere(1027);
    // One it cannot join leaves the call alone.
    phone.ask(json!({"do": "joinCall", "channel": "20"}));
    assert_eq!((phone.call()["state"].clone(), phone.sent()), (json!("connected"), vec![]));
    phone.ask(json!({"do": "joinCall", "channel": "90"}));
    assert_eq!(phone.sent(), [(ME, "leave"), (second, "join")]);
    let call = phone.call();
    assert_eq!((&call["account"], &call["state"]), (&json!("second"), &json!("connecting")));
    // And while still connecting, the other account may be looked at.
    phone.ask(json!({"do": "switchAccount", "account": "first"}));
    phone.connected(second, THEIRS);
    let call = phone.call();
    assert_eq!((&call["state"], &call["accountName"]), (&json!("connected"), &json!("Sky")));
}

#[test]
fn a_call_taken_over_by_another_device_ends_here_and_says_so() {
    const WHY: &str = "You're in a call on another device now, so it ended here.";
    // Whether or not its account is the one shown.
    for (me, back) in [(1028, false), (1029, true)] {
        let (phone, _) = Phone::in_call_elsewhere(me);
        if back {
            phone.ask(json!({"do": "switchAccount", "account": "first"}));
        }
        phone.event(UiEvent::StreamStarted { account: ME });
        phone.event(UiEvent::StreamStopped { account: ME });
        phone.event(UiEvent::VoiceLeft { account: ME, lost: false });
        phone.event(UiEvent::VoiceError { account: ME, message: WHY.into() });
        assert_eq!(phone.told("callEnded")["text"], WHY);
        assert_eq!((phone.call(), phone.sent()), (Value::Null, vec![]), "Discord is told nothing");
    }
}

#[test]
fn a_ring_answered_on_another_device_stops_here() {
    let phone = Phone::new(1030, vec![]);
    let second = phone.with_second();
    let ring = |ringing| UiEvent::CallRinging { account: second, channel_id: THEIRS, ringing, anyone: ringing };
    phone.event(ring(true));
    phone.event(ring(false));
    assert_eq!(phone.told("ringStopped")["channel"], "90");
    // Or our being in it is heard of first.
    phone.event(ring(true));
    let store = phone.app.shared.lock().parked[&second].session.store.clone();
    let joins = |user: &str| {
        store.apply("VOICE_STATE_UPDATE", &json!({
            "user_id": user, "guild_id": null, "channel_id": "90", "session_id": "elsewhere",
        }));
        let event = StoreEvent::VoiceStateUpdated { guild_id: None, user_id: Snowflake(user.parse().unwrap()) };
        phone.event(UiEvent::StoreEvent { account: second, event });
    };
    joins("2");
    assert_eq!(phone.count("ringStopped"), 1, "that is who calls");
    joins("60");
    assert_eq!(phone.count("ringStopped"), 2);
    assert_eq!((phone.call(), phone.sent()), (Value::Null, vec![]));
}
