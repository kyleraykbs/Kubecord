//! Demo `heavy`: an account as big as they come, in a call with video
//! (`KUBECORD_VIDEO_DEMO=popout` beside it), that opens channels full of
//! embeds and pictures and DMs, and scrolls, while the member list changes.
//! Prints how long the turns of the main loop were in each part.

use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use serde_json::{Value, json};

use kc_core::Snowflake;

use crate::shell::AppState;

/// The first server of the big login, with its text channels.
const GUILD: u64 = 1_000_000;
const CHANNELS: std::ops::RangeInclusive<u64> = GUILD + 2..=GUILD + 7;
const DMS: std::ops::Range<u64> = 60_000_000..60_000_006;

fn picture(dir: &std::path::Path) -> String {
    let path = dir.join("picture.png");
    let (width, height) = (1600u32, 900u32);
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|at| [(at % width / 7) as u8, (at / width / 4) as u8, (at % 251) as u8, 255])
        .collect();
    let _ = gtk::gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(pixels),
        width as usize * 4,
    )
    .save_to_png(&path);
    path.to_string_lossy().into_owned()
}

fn message(channel: u64, n: u64, path: &str) -> Value {
    // An hour apart, so each has a header of its own.
    let id = ((channel % 1_000 * 1_000 + n) * 3_600_000) << 22;
    let author = 50_000_000 + n % 9;
    let mut message = json!({
        "id": id.to_string(), "channel_id": channel.to_string(),
        "content": format!("**Update {n}** with `code`, a [link](https://example.com/{n}) and enough words to wrap over more than one line of the chat, as announcements do. 🎉"),
        "timestamp": "2026-12-12T19:08:00+00:00",
        "author": {"id": author.to_string(), "username": format!("person{}", n % 9)},
        "reactions": [{"emoji": {"id": null, "name": "🔥"}, "count": 12, "me": false},
                      {"emoji": {"id": null, "name": "👍"}, "count": 3, "me": true}],
    });
    let url = |part: u64| format!("file://{path}?{id}-{part}");
    let image = |part| json!({"url": url(part), "proxy_url": "", "width": 1600, "height": 900});
    if n.is_multiple_of(3) {
        message["attachments"] = json!([{"id": (id + 1).to_string(), "filename": "picture.png", "size": 50_000,
            "url": url(0), "proxy_url": "", "content_type": "image/png", "width": 1600, "height": 900}]);
    } else {
        message["embeds"] = (1..=3)
            .map(|part| {
                json!({"type": "rich", "title": format!("Part {part} of {n}"), "url": "https://example.com", "color": 0x58_65f2,
                    "description": "A paragraph with **bold**, *italic* and `code`.\n- one\n- two\n- three\n> and a quote",
                    "author": {"name": "Announcer"}, "footer": {"text": "A footer"},
                    "fields": (0..6).map(|field| json!({"name": format!("Field {field}"), "value": "Some **value**", "inline": true})).collect::<Vec<_>>(),
                    "image": if part == 1 { image(part) } else { Value::Null }})
            })
            .collect();
    }
    message
}

/// The member list: 200 people, whose statuses change with `turn`.
fn member_list(turn: u64) -> Value {
    let item = |n: u64| {
        let id = (50_000_000 + n).to_string();
        let status = if (n + turn).is_multiple_of(40) { "idle" } else { "online" };
        json!({"member": {"user": {"id": id, "username": format!("person{n}")}, "roles": [],
                "presence": {"user": {"id": id}, "status": status, "activities": [
                    {"type": 0, "name": format!("Game {}", n % 7)}]}}})
    };
    let mut items = vec![json!({"group": {"id": "online", "count": 199}})];
    items.extend((0..199).map(item));
    json!({"guild_id": GUILD.to_string(), "id": "everyone", "member_count": 5000, "online_count": 199,
           "groups": [{"id": "online", "count": 199}],
           "ops": [{"op": "SYNC", "range": [0, 199], "items": items}]})
}

fn say(part: &str) {
    let mut turns = crate::stalls::collected();
    turns.sort_unstable_by(f32::total_cmp);
    let sum: f32 = turns.iter().sum();
    let worst: Vec<String> = turns.iter().rev().take(5).map(|ms| format!("{ms:.0}")).collect();
    let over = |limit: f32| turns.iter().filter(|&&ms| ms >= limit).count();
    eprintln!(
        "heavy: {part}: {} turns over 16 ms, {} over 50, {} over 100, {sum:.0} ms in all, the longest {}",
        turns.len(),
        over(50.0),
        over(100.0),
        worst.join(" ")
    );
}

impl AppState {
    /// Demo `windows` (beside `KUBECORD_VIDEO_DEMO=grid`): with videos
    /// playing, the stream's own window opens and closes 20 times, the main
    /// window is resized and maximized, and the program is closed.
    pub(crate) fn demo_windows(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            wait(5000).await;
            let account = app.model.borrow().active.unwrap_or(0);
            let key = (account, Snowflake::new(1), true);
            crate::stalls::collected();
            for round in 0..20u64 {
                app.pop_out_video(key, "a stream");
                // Closed at another moment of a frame each time.
                wait(if round % 5 == 4 { 1500 } else { 150 + round * 7 }).await;
                let popout = app.popouts.borrow().get(&key).map(|popout| popout.window.clone());
                let Some(popout) = popout else {
                    eprintln!("windows: FAULT no popout in round {round}");
                    continue;
                };
                popout.close();
                wait(60).await;
            }
            say("20 popouts");
            app.pop_out_video(key, "a stream");
            for round in 0..20 {
                app.window.set_default_size(900 + round * 23, 640 + round * 11);
                wait(90).await;
            }
            for _ in 0..4 {
                app.window.maximize();
                wait(450).await;
                app.window.unmaximize();
                wait(450).await;
            }
            say("resizing and maximizing");
            eprintln!("windows: done");
            wait(2500).await;
            app.window.close();
        });
    }

    pub(crate) fn demo_heavy(self: &Rc<Self>, account: crate::session::AccountId, store: &kc_state::Store) {
        crate::stalls::collected();
        self.show_members.set(true);
        self.demo_big_login(account, store.clone());
        if let Some(busy) = std::env::var("KUBECORD_AUDIT_BUSY").ok().and_then(|ms| ms.parse().ok()) {
            self.window.add_tick_callback(move |window, _| {
                window.queue_draw();
                crate::stalls::step("the demo", || std::thread::sleep(Duration::from_millis(busy)));
                glib::ControlFlow::Continue
            });
        }
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            wait(3500).await;
            say("start");
            let dir = std::env::temp_dir().join(format!("kubecord-heavy-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            let path = crate::stalls::step("the demo", || picture(&dir));
            for channel in CHANNELS.chain(DMS) {
                crate::stalls::step("the demo", || {
                    let messages = (0..50)
                        .filter_map(|n| serde_json::from_value(message(channel, n, &path)).ok())
                        .collect();
                    store.load_history(Snowflake::new(channel), messages);
                });
                app.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
            }
            // As the gateway does: off the main thread, several a second.
            let from = store.clone();
            std::thread::spawn(move || {
                for turn in 0.. {
                    from.apply("GUILD_MEMBER_LIST_UPDATE", &member_list(turn));
                    std::thread::sleep(Duration::from_millis(300));
                }
            });
            wait(4000).await;
            say("call with video");
            for (channels, part) in [(CHANNELS.collect::<Vec<_>>(), "channels"), (DMS.collect(), "DMs")] {
                for round in ["first", "again"] {
                    for id in &channels {
                        let channel = store.read(|state| state.channels.get(&Snowflake::new(*id)).cloned());
                        if let Some(channel) = channel {
                            app.open_channel(channel);
                        }
                        wait(900).await;
                    }
                    say(&format!("{part}, {round}"));
                }
            }
            if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(*CHANNELS.start())).cloned()) {
                app.open_channel(channel);
            }
            wait(900).await;
            crate::stalls::collected();
            for step in 0..60 {
                crate::smooth_scroll::glide_by(&app.messages_scroll, if step < 40 { -3.0 } else { 3.0 });
                wait(100).await;
            }
            say("scrolling");
            wait(3000).await;
            say("nothing but the call");
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("heavy: done");
        });
    }
}
