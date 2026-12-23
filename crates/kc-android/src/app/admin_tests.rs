//! Running a server, against a made-up Discord.

use serde_json::{Value, json};

use super::people_tests::Phone;

/// A phone whose account owns the server, with a role, a category and a
/// voice channel more in it.
fn owner(me: u64, answers: Vec<(&'static str, Value)>) -> Phone {
    let phone = Phone::new(me, answers);
    let store = phone.store();
    store.apply("GUILD_UPDATE", &json!({"id": "5", "name": "Garden", "owner_id": me.to_string(), "features": [],
        "roles": [{"id": "5", "name": "@everyone", "permissions": "3072", "position": 0},
            {"id": "50", "name": "Gardeners", "permissions": "0", "color": 0x2ecc71, "position": 1, "hoist": true},
            {"id": "51", "name": "Guests", "permissions": "0", "position": 2}]}));
    for channel in [
        json!({"id": "30", "guild_id": "5", "type": 4, "name": "Beds", "position": 1}),
        json!({"id": "31", "guild_id": "5", "type": 0, "name": "roses", "position": 1, "parent_id": "30"}),
        json!({"id": "32", "guild_id": "5", "type": 2, "name": "Shed", "position": 0, "parent_id": "30", "bitrate": 64000}),
    ] {
        store.apply("CHANNEL_CREATE", &channel);
    }
    phone
}

fn read(phone: &Phone, place: &Value) -> Value {
    phone.ask(json!({"do": "admin", "place": place}))
}

fn act(phone: &Phone, place: &Value, id: &str, value: Value) -> Value {
    phone.ask(json!({"do": "adminDo", "place": place, "id": id, "value": value}))
}

/// The row with this id or title, on any section or among what a row offers.
fn row(page: &Value, wanted: &str) -> Value {
    let rows = page["sections"].as_array().into_iter().flatten().flat_map(|section| section["rows"].as_array().into_iter().flatten());
    rows.flat_map(|row| std::iter::once(row).chain(row["acts"].as_array().into_iter().flatten()))
        .find(|row| row["id"] == wanted || row["title"] == wanted)
        .unwrap_or_else(|| panic!("{wanted} in {page:#}"))
        .clone()
}

fn body(asked: &str) -> Value {
    serde_json::from_str(asked.splitn(3, ' ').nth(2).unwrap_or("null")).unwrap()
}

#[test]
fn only_who_may_run_a_server_sees_its_settings() {
    let phone = Phone::new(1101, vec![]);
    let menu = phone.ask(json!({"do": "serverMenu", "server": "5"}));
    assert_eq!((&menu["settings"], &menu["channels"]), (&json!(false), &json!(false)));

    let phone = owner(1102, vec![]);
    let menu = phone.ask(json!({"do": "serverMenu", "server": "5"}));
    assert_eq!((&menu["settings"], &menu["channels"], &menu["owner"]), (&json!(true), &json!(true), &json!(true)));
    let place = json!({"at": "server", "server": "5"});
    phone.ask(json!({"do": "adminOpen", "place": place}));
    phone.asked("GET /guilds/5/new-member-welcome");
    let page = read(&phone, &place);
    assert_eq!(row(&page, "Roles")["open"], json!({"at": "roles", "server": "5"}));
}

#[test]
fn a_server_is_edited_a_setting_at_a_time() {
    let phone = owner(1103, vec![("PATCH /guilds/5", json!({"id": "5"}))]);
    let place = json!({"at": "overview", "server": "5"});
    let page = read(&phone, &place);
    // None first, then the server's voice channels.
    assert_eq!(row(&page, "afkChannel")["choices"], json!(["No Inactive Channel", "Shed"]));
    assert_eq!(act(&phone, &place, "afkChannel", json!(1)), true);
    assert_eq!(body(&phone.asked("PATCH /guilds/5")), json!({"afk_channel_id": "32"}));
    // Refused before anything is asked.
    assert_eq!(act(&phone, &place, "name", json!("a")), false);
    assert!(!phone.asked.lock().unwrap().iter().any(|asked| asked.starts_with("GET /guilds/5/profile")));
}

#[test]
fn a_members_role_is_sent_with_the_others_and_goes_back_when_refused() {
    let place = json!({"at": "memberRoles", "server": "5", "user": "2"});
    let phone = owner(1104, vec![]);
    phone.ask(json!({"do": "adminOpen", "place": place}));
    assert_eq!(row(&read(&phone, &place), "Gardeners")["value"], true);
    act(&phone, &place, "51", json!(true));
    assert_eq!(body(&phone.asked("PATCH /guilds/5/members/2"))["roles"], json!(["50", "51"]));
    assert_eq!(row(&read(&phone, &place), "Guests")["value"], true);

    let phone = owner(1110, vec![("PATCH /guilds/5/members/2", json!({"refused": 403, "message": "Missing Permissions", "code": 50013}))]);
    act(&phone, &place, "51", json!(true));
    let said = phone.told("notice")["text"].to_string();
    assert!(said.contains("Could not give the role"), "{said}");
    assert_eq!(row(&read(&phone, &place), "Guests")["value"], false);
    assert_eq!(row(&read(&phone, &place), "Gardeners")["value"], true);
}

#[test]
fn deleting_a_server_asks_for_the_two_factor_code_when_discord_wants_it() {
    let phone = owner(1111, vec![
        ("DELETE /guilds/5", json!({"refused": 401, "message": "Two factor is required for this operation", "code": 60003,
            "mfa": {"ticket": "abc", "methods": [{"type": "totp", "backup_codes_allowed": true}]}})),
        ("POST /mfa/finish", json!({"token": "made-up"})),
    ]);
    act(&phone, &json!({"at": "deleteServer", "server": "5"}), "submit", json!({"name": "Garden"}));
    let asked = phone.told("mfa");
    assert_eq!(asked["methods"][0]["id"], "totp", "{asked}");
    let tries = || phone.asked.lock().unwrap().iter().filter(|asked| asked.starts_with("DELETE /guilds/5")).count();
    assert_eq!(tries(), 1);
    phone.ask(json!({"do": "mfa", "method": "totp", "code": "123 456"}));
    let sent = body(&phone.asked("POST /mfa/finish"));
    assert_eq!((&sent["ticket"], &sent["data"]), (&json!("abc"), &json!("123456")));
    Phone::wait("the second try", || tries() == 2);
}

#[test]
fn kicking_and_banning_send_their_reason_and_deleting_wants_the_name() {
    let phone = owner(1105, vec![]);
    let kick = json!({"at": "kick", "server": "5", "user": "2"});
    assert_eq!(read(&phone, &kick)["submit"], json!({"yes": "Kick", "danger": true}));
    act(&phone, &kick, "submit", json!({"reason": "spam"}));
    phone.asked("DELETE /guilds/5/members/2");
    act(&phone, &json!({"at": "ban", "server": "5", "user": "2"}), "submit", json!({"history": 0, "reason": ""}));
    assert_eq!(body(&phone.asked("PUT /guilds/5/bans/2"))["delete_message_seconds"], 0);

    let delete = json!({"at": "deleteServer", "server": "5"});
    assert_eq!(row(&read(&phone, &delete), "name")["exactly"], "Garden");
    assert_eq!(act(&phone, &delete, "submit", json!({"name": "garden"})), false);
    assert!(!phone.asked.lock().unwrap().iter().any(|asked| asked.contains("/guilds/5/delete") || asked == "DELETE /guilds/5"));
}

#[test]
fn channels_are_made_edited_and_moved() {
    let phone = owner(1106, vec![("POST /guilds/5/channels", json!({"id": "40", "type": 0})), ("PATCH /channels/31", json!({"id": "31", "type": 0}))]);
    let new = json!({"at": "newChannel", "server": "5", "category": "30"});
    assert_eq!(row(&read(&phone, &new), "category")["value"], 1);
    act(&phone, &new, "submit", json!({"kind": 0, "category": 1, "name": "Big Trees"}));
    let made = body(&phone.asked("POST /guilds/5/channels"));
    assert_eq!((&made["name"], &made["parent_id"]), (&json!("big-trees"), &json!("30")));

    let place = json!({"at": "channel", "channel": "31"});
    act(&phone, &place, "slowmode", json!(1));
    assert_eq!(body(&phone.asked("PATCH /channels/31"))["rate_limit_per_user"], 5);
    assert!(row(&read(&phone, &place), "delete")["ask"].is_object(), "deleting asks first");

    phone.ask(json!({"do": "moveChannel", "server": "5", "dragged": "channel:31", "target": "channel:20", "fraction": 0.1}));
    let moved = phone.asked("PATCH /guilds/5/channels");
    assert!(moved.contains(r#""id":"31""#), "{moved}");
}

#[test]
fn an_overwrite_is_one_of_three() {
    let phone = owner(1107, vec![]);
    let place = json!({"at": "overwrite", "channel": "20", "target": "50"});
    // View Channel.
    act(&phone, &place, "bit:1024", json!(-1));
    let sent = body(&phone.asked("PUT /channels/20/permissions/50"));
    assert_eq!((&sent["allow"], &sent["deny"]), (&json!("0"), &json!("1024")));
    assert_eq!(row(&read(&phone, &place), "bit:1024")["value"], -1);
}

#[test]
fn hidden_channels_show_locked_only_when_wanted() {
    let phone = Phone::new(1108, vec![]);
    phone.store().apply("CHANNEL_CREATE", &json!({"id": "33", "guild_id": "5", "type": 0, "name": "secret", "position": 9,
        "permission_overwrites": [{"id": "5", "type": 0, "allow": "0", "deny": "1024"}]}));
    let shown = || phone.ask(json!({"do": "channels", "server": "5"})).to_string();
    assert!(!shown().contains("secret"));
    phone.ask(json!({"do": "showHidden", "on": true}));
    assert!(shown().contains(r#""hidden":true"#), "{}", shown());
    assert!(read(&phone, &json!({"at": "hidden", "channel": "33"})).is_object());
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(phone.asked.lock().unwrap().is_empty(), "nothing is asked about it");
}

#[test]
fn two_servers_make_a_folder() {
    let phone = owner(1109, vec![]);
    phone.store().apply("GUILD_CREATE", &json!({"id": "6", "name": "Pond", "owner_id": "2", "roles": [], "channels": []}));
    let made = phone.ask(json!({"do": "moveServer", "dragged": {"server": "6"}, "target": {"server": "5"}, "fraction": 0.5, "open": false}));
    let place = json!({"at": "folder", "folder": made});
    assert_eq!(row(&read(&phone, &place), "ungroup")["title"], "Ungroup Folder");
    act(&phone, &place, "name", json!("Outside"));
    assert_eq!(phone.ask(json!({"do": "servers"}))[0]["name"], "Outside");
    act(&phone, &place, "ungroup", Value::Null);
    assert!(read(&phone, &place).is_null());
    // Several changes, one request, once they pause.
    phone.asked("PATCH /users/@me/settings-proto/1");
    assert_eq!(phone.asked.lock().unwrap().iter().filter(|asked| asked.contains("settings-proto")).count(), 1);
}

/// The screens the Kotlin tests draw are what this side says. To write them
/// anew: `KUBECORD_WRITE_PAGES=1 cargo test -p kc-android the_kotlin_tests`.
#[test]
fn the_kotlin_tests_draw_what_is_sent() {
    let phone = owner(1, vec![
        ("GET /guilds/5/bans", json!([{"reason": "spam", "user": {"id": "9", "username": "zed", "global_name": "Zed"}}])),
        ("GET /guilds/5/invites", json!([{"code": "roses", "uses": 3, "max_uses": 10, "max_age": 0, "temporary": false,
            "inviter": {"id": "2", "username": "ann", "global_name": "Ann"}, "channel": {"id": "20", "type": 0, "name": "general"}}])),
        ("GET /guilds/5/audit-logs", json!({"users": [{"id": "2", "username": "ann", "global_name": "Ann"}],
            "audit_log_entries": [{"id": "1300000000000000000", "user_id": "2", "target_id": "20", "action_type": 11,
                "changes": [{"key": "name", "old_value": "chat", "new_value": "general"}]}]})),
    ]);
    phone.store().apply("GUILD_EMOJIS_UPDATE", &json!({"guild_id": "5", "emojis": [
        {"id": "70", "name": "bee", "animated": false, "available": true}, {"id": "71", "name": "wave", "animated": true, "available": true}]}));
    let places = [
        json!({"at": "server", "server": "5"}),
        json!({"at": "overview", "server": "5"}),
        json!({"at": "roles", "server": "5"}),
        json!({"at": "role", "server": "5", "role": "50"}),
        json!({"at": "members", "server": "5"}),
        json!({"at": "member", "server": "5", "user": "2"}),
        json!({"at": "ban", "server": "5", "user": "2"}),
        json!({"at": "emoji", "server": "5"}),
        json!({"at": "bans", "server": "5"}),
        json!({"at": "invites", "server": "5"}),
        json!({"at": "audit", "server": "5"}),
        json!({"at": "deleteServer", "server": "5"}),
        json!({"at": "allowed", "server": "5", "user": "2"}),
        json!({"at": "newChannel", "server": "5"}),
        json!({"at": "channel", "channel": "32"}),
        json!({"at": "overwrite", "channel": "20", "target": "50"}),
        json!({"at": "order", "server": "5"}),
    ];
    let mut pages = serde_json::Map::new();
    for place in &places {
        phone.ask(json!({"do": "adminOpen", "place": place}));
        Phone::wait("the page", || read(&phone, place)["loading"] == false);
        let mut page = read(&phone, place);
        page["drawn"] = json!(0);
        pages.insert(place["at"].as_str().unwrap().to_owned(), page);
    }
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../android/app/src/test/resources/admin.json");
    if std::env::var_os("KUBECORD_WRITE_PAGES").is_some() {
        let lines: Vec<String> = pages.iter().map(|(at, page)| format!("{}: {page}", json!(at))).collect();
        std::fs::write(file, format!("{{\n{}\n}}\n", lines.join(",\n"))).unwrap();
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(kept == Value::Object(pages), "the pages changed: write them anew");
}

#[test]
fn a_bots_app_is_added_where_the_account_may() {
    let phone = Phone::new(1112, vec![
        ("GET /users/9/profile", json!({"user": {"id": "9", "username": "zed", "bot": true}, "application": {"id": "90",
            "integration_types_config": {"0": {"oauth2_install_params": {"scopes": ["bot"], "permissions": "8"}}}}})),
        ("GET /oauth2/authorize", json!({"guilds": [{"id": "5", "name": "Garden", "permissions": "32"}, {"id": "6", "name": "Pond", "permissions": "0"}]})),
        ("POST /oauth2/authorize", json!({"location": "https://discord.com/oauth2/authorized"})),
    ]);
    phone.store().write(|state| state.users.get_mut(&kc_core::Snowflake::new(9)).unwrap().bot = Some(true));
    phone.ask(json!({"do": "openProfile", "user": "9", "server": null, "own": false}));
    Phone::wait("the app", || phone.ask(json!({"do": "profile"}))["app"] == true);
    phone.ask(json!({"do": "addApp"}));
    assert_eq!(phone.told("addApp")["servers"], json!([{"id": "5", "name": "Garden"}]));
    assert!(phone.asked("GET /oauth2/authorize").contains("client_id=90&scope=bot&integration_type=0"));
    phone.ask(json!({"do": "installApp", "server": "5"}));
    let sent = body(&phone.asked("POST /oauth2/authorize?client_id=90&scope=bot"));
    assert_eq!((&sent["guild_id"], &sent["permissions"]), (&json!("5"), &json!("8")));
    phone.asked("POST /applications/90/disclosures");
}
