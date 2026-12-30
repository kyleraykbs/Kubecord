//! Demo `heavy`: an account as big as they come, in a call with video
//! (`KUBECORD_VIDEO_DEMO=popout` beside it), that opens channels full of
//! embeds and pictures and DMs, and scrolls, while the member list changes.
//! Prints how long the turns of the main loop were in each part, and a FAULT
//! for a channel that was never painted or a window that came back from
//! being minimized without one. `scripts/windows-tests` runs it under Wine.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use serde_json::{Value, json};

use kc_core::Snowflake;

use crate::shell::AppState;

/// The first server of the big login, with its text channels.
const GUILD: u64 = 1_000_000;
thread_local! {
    /// The picture in the messages.
    static PICTURE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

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
    let mut turns: Vec<f32> = crate::stalls::collected().into_iter().map(|(ms, _)| ms).filter(|ms| *ms >= 16.0).collect();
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

/// Prints what held the window for longer than a frame of 120 Hz, and of 60,
/// since the last call, the longest three with what was done in them.
/// `scripts/speed-test` shows it.
fn frames_of(what: &str) {
    let mut turns = crate::stalls::collected();
    turns.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let longest: Vec<String> = turns.iter().take(3).map(|(ms, by)| format!("{ms:.0} ms ({by})")).collect();
    let over_60 = turns.iter().filter(|(ms, _)| *ms >= 16.0).count();
    eprintln!("frames: {what}: {over_60} over 16 ms, {} over 8 ms{}{}", turns.len(), if turns.is_empty() { "" } else { ": " }, longest.join("; "));
}

/// How long an opened channel is looked at; slower ones are told.
const OPENED_WITHIN: Duration = Duration::from_millis(900);

impl AppState {
    /// Demo `servers`: prints how long after a click on a server with 400
    /// channels its list is painted, and when every channel has its row.
    async fn time_servers(self: &Rc<Self>, store: &kc_state::Store) {
        const BIG: u64 = 77_000_000;
        let channels: Vec<Value> = (1..=400u64)
            .map(|n| {
                let part = BIG + 1 + (n - 1) / 20 * 20;
                if BIG + n == part {
                    json!({"id": part.to_string(), "type": 4, "name": format!("part {n}"), "position": n})
                } else {
                    json!({"id": (BIG + n).to_string(), "type": 0, "name": format!("channel-{n}"), "position": n,
                           "parent_id": part.to_string()})
                }
            })
            .collect();
        store.apply(
            "GUILD_CREATE",
            &json!({"id": BIG.to_string(), "name": "Big", "owner_id": "1", "channels": channels, "members": [],
                "roles": [{"id": BIG.to_string(), "name": "@everyone", "permissions": "2251799813685247", "position": 0}]}),
        );
        glib::timeout_future(Duration::from_millis(500)).await;
        let Some(clock) = self.window.frame_clock() else { return };
        for turn in 0..6 {
            self.open_home();
            glib::timeout_future(Duration::from_millis(500)).await;
            let frames: Rc<std::cell::RefCell<Vec<(Duration, u32)>>> = Rc::default();
            let (began, seen, list) = (std::time::Instant::now(), frames.clone(), self.channel_box.clone());
            let watch = clock.connect_after_paint(move |_| {
                seen.borrow_mut().push((began.elapsed(), list.observe_children().n_items()));
            });
            self.select_guild(Snowflake::new(BIG));
            let held = began.elapsed();
            glib::timeout_future(Duration::from_millis(900)).await;
            clock.disconnect(watch);
            let frames = frames.borrow();
            let all = frames.last().map_or(0, |(_, rows)| *rows);
            let most = frames.windows(2).map(|two| two[1].1.saturating_sub(two[0].1)).max().unwrap_or(0);
            let gap = frames
                .windows(2)
                .filter(|two| two[1].1 != two[0].1)
                .map(|two| (two[1].0 - two[0].0).as_secs_f32() * 1000.0)
                .fold(0.0f32, f32::max);
            eprintln!("servers: {turn}: at most {most} rows more in a frame, at most {gap:.1} ms between those frames");
            let ms = |at: Option<&(Duration, u32)>| at.map_or(0.0, |(at, _)| at.as_secs_f32() * 1000.0);
            eprintln!(
                "servers: {turn}: the click held {:.1} ms, painted after {:.1} ms with {} rows, all {all} after {:.1} ms",
                held.as_secs_f32() * 1000.0,
                ms(frames.first()),
                frames.first().map_or(0, |(_, rows)| *rows),
                ms(frames.iter().find(|(_, rows)| *rows == all)),
            );
        }
    }

    /// Demo `frames`: does what one does all day, a thing at a time, in an
    /// account as big as they come, and prints which frames came late.
    async fn time_everything(self: &Rc<Self>, store: &kc_state::Store) {
        let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
        crate::stalls::collected();
        wait(1000).await;
        frames_of("nothing");
        for round in ["first", "again"] {
            for id in CHANNELS.take(3) {
                self.open_and_see(store, id, "frames").await;
                frames_of(&format!("a channel, {round}"));
            }
            for id in DMS.take(2) {
                self.open_and_see(store, id, "frames").await;
                frames_of(&format!("a DM, {round}"));
            }
            self.open_home();
            wait(900).await;
            frames_of(&format!("home, {round}"));
            let guilds: Vec<Snowflake> =
                store.read(|state| state.ordered_guilds().into_iter().map(|guild| guild.id).take(4).collect());
            for guild in guilds {
                self.select_guild(guild);
                wait(900).await;
                frames_of(&format!("a server, {round}"));
            }
            self.show_inbox();
            wait(1500).await;
            frames_of(&format!("the inbox, {round}"));
            if let Some(inbox) = self.inbox_button.last_child().and_downcast::<gtk::Popover>() {
                inbox.popdown();
            }
            wait(500).await;
            frames_of(&format!("the inbox closed, {round}"));
            store.apply("GUILD_MEMBER_LIST_UPDATE", &member_list(0));
            wait(600).await;
            frames_of(&format!("the member list, {round}"));
            self.show_settings();
            wait(1200).await;
            frames_of(&format!("settings, {round}"));
            for window in gtk::Window::list_toplevels() {
                if let Ok(window) = window.downcast::<gtk::Window>()
                    && window != *self.window.upcast_ref::<gtk::Window>()
                    && window.is_visible()
                {
                    window.close();
                }
            }
            wait(600).await;
            frames_of(&format!("settings closed, {round}"));
            let picker = self.reaction_picker();
            if picker.parent().is_none() {
                picker.set_parent(&self.inbox_button);
            }
            picker.popup();
            wait(1200).await;
            frames_of(&format!("the emoji picker, {round}"));
            picker.popdown();
            wait(400).await;
            frames_of(&format!("the emoji picker closed, {round}"));
        }
        self.open_and_see(store, *CHANNELS.start(), "frames").await;
        crate::stalls::collected();
        for step in 0..40 {
            crate::smooth_scroll::glide_by(&self.messages_scroll, if step < 28 { -3.0 } else { 3.0 });
            wait(100).await;
        }
        frames_of("scrolling a channel");
    }

    /// Opens channel `id` as a click does and waits until a frame with its
    /// messages was painted, which is to say until the click did something.
    fn load_as_discord_would(&self, store: &kc_state::Store, channel: u64) {
        crate::stalls::step("the demo", || {
            let path = PICTURE.with_borrow(Clone::clone);
            let messages = (0..50).filter_map(|n| serde_json::from_value(message(channel, n, &path)).ok()).collect();
            store.load_history(Snowflake::new(channel), messages);
        });
        self.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
    }

    async fn open_and_see(self: &Rc<Self>, store: &kc_state::Store, id: u64, part: &str) {
        // Unloaded since (`Session::visit`): nobody answers here.
        if !self.with_session(|session| session.fetched.contains(&Snowflake::new(id))).unwrap_or(false) {
            self.load_as_discord_would(store, id);
        }
        let id = Snowflake::new(id);
        let Some(channel) = store.read(|state| state.channels.get(&id).cloned()) else {
            eprintln!("heavy: FAULT {part}: channel {id} is not there");
            return;
        };
        let painted = Rc::new(std::cell::Cell::new(None));
        let clock = self.window.frame_clock();
        let began = std::time::Instant::now();
        let watch = clock.as_ref().map(|clock| {
            let (app, painted) = (self.clone(), painted.clone());
            clock.connect_after_paint(move |_| {
                let chat = app.chat.borrow();
                if painted.get().is_none() && chat.channel == Some(id) && !chat.rows.is_empty() {
                    painted.set(Some(began.elapsed()));
                }
            })
        });
        self.open_channel(channel);
        glib::timeout_future(OPENED_WITHIN).await;
        // A slow computer is not a fault; a channel that never shows is.
        while painted.get().is_none() && began.elapsed() < Duration::from_secs(30) {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        match painted.get() {
            Some(took) if took > OPENED_WITHIN => eprintln!("heavy: {part}: channel {id} took {} ms", took.as_millis()),
            Some(_) => {}
            None => eprintln!("heavy: FAULT {part}: channel {id} was never painted"),
        }
        if let (Some(clock), Some(watch)) = (clock, watch) {
            clock.disconnect(watch);
        }
    }

    /// Until the made-up call shows its videos: the first start of all takes
    /// a while to be ready for them.
    async fn videos_to_play(&self) {
        for _ in 0..300 {
            if !self.videos.borrow().is_empty() {
                break;
            }
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        glib::timeout_future(Duration::from_millis(1000)).await;
    }

    /// Demo `windows` (beside `KUBECORD_VIDEO_DEMO=grid`): with videos
    /// playing, the stream's own window opens and closes 20 times, the main
    /// window is resized and maximized, and the program is closed.
    pub(crate) fn demo_windows(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            wait(4000).await;
            app.videos_to_play().await;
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
            app.time_a_resize().await;
            eprintln!("windows: done");
            wait(2500).await;
            app.window.close();
        });
    }

    /// The window a little wider and higher every time it was painted, as
    /// when its corner is dragged: what each of those frames takes.
    pub(crate) async fn time_a_resize(self: &Rc<Self>) {
        let Some(clock) = self.window.frame_clock() else { return };
        let phases: Rc<std::cell::RefCell<Vec<[f32; 2]>>> = Rc::default();
        let at: Rc<Cell<[Option<std::time::Instant>; 3]>> = Rc::default();
        let mark = |place: usize| {
            let at = at.clone();
            move |_: &gtk::gdk::FrameClock| {
                let mut all = at.get();
                all[place] = Some(std::time::Instant::now());
                at.set(all);
            }
        };
        let mut handlers = vec![clock.connect_before_paint(mark(0)), clock.connect_layout(mark(1)), clock.connect_paint(mark(2))];
        let (seen, times) = (phases.clone(), at.clone());
        handlers.push(clock.connect_after_paint(move |_| {
            if let [Some(began), Some(layout), Some(paint)] = times.take() {
                let ms = |from: std::time::Instant, to: std::time::Instant| to.saturating_duration_since(from).as_secs_f32() * 1000.0;
                seen.borrow_mut().push([ms(began, layout), ms(layout, paint)]);
            }
        }));
        for step in 0..160 {
            let step = if step < 80 { step } else { 160 - step };
            self.window.set_default_size(900 + step * 5, 640 + step * 3);
            glib::timeout_future(Duration::from_millis(12)).await;
        }
        for handler in handlers {
            clock.disconnect(handler);
        }
        let phases = phases.borrow();
        // Heard after GTK, so each is told of when it is done.
        for (place, name) in ["layout", "paint"].into_iter().enumerate() {
            let mut all: Vec<f32> = phases.iter().map(|phase| phase[place]).collect();
            all.sort_by(f32::total_cmp);
            if let (Some(middle), Some(worst)) = (all.get(all.len() / 2), all.last()) {
                eprintln!("resize: {name} {middle:.1} ms, at most {worst:.1}, in {} frames", all.len());
            }
        }
    }

    pub(crate) fn demo_heavy(self: &Rc<Self>, account: crate::session::AccountId, store: &kc_state::Store, only_resize: bool) {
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
            if std::env::var_os("KUBECORD_VIDEO_DEMO").is_some() {
                app.videos_to_play().await;
            }
            say("start");
            let dir = std::env::temp_dir().join(format!("kubecord-heavy-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            let path = crate::stalls::step("the demo", || picture(&dir));
            PICTURE.with_borrow_mut(|picture| picture.clone_from(&path));
            for channel in CHANNELS.chain(DMS) {
                app.load_as_discord_would(&store, channel);
            }
            if std::env::var("KUBECORD_DEMO").as_deref() == Ok("servers") {
                app.time_servers(&store).await;
                app.window.close();
                return;
            }
            if std::env::var("KUBECORD_DEMO").as_deref() == Ok("frames") {
                app.time_everything(&store).await;
                eprintln!("frames: done");
                // Closed, the window would go on in the background.
                std::process::exit(0);
            }
            // Demo `resize`: only that, over a busy channel and its members.
            if only_resize {
                store.apply("GUILD_MEMBER_LIST_UPDATE", &member_list(0));
                app.open_and_see(&store, *CHANNELS.start(), "resize").await;
                wait(1500).await;
                app.time_a_resize().await;
                app.show_members.set(false);
                app.render_members();
                wait(500).await;
                eprintln!("resize: without the member list");
                app.time_a_resize().await;
                eprintln!("resize: done");
                app.window.close();
                return;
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
                        app.open_and_see(&store, *id, part).await;
                    }
                    say(&format!("{part}, {round}"));
                }
            }
            // Clicks still work after the window was away.
            for id in CHANNELS.take(3) {
                app.window.minimize();
                wait(700).await;
                app.window.present();
                wait(300).await;
                app.open_and_see(&store, id, "after minimizing").await;
            }
            say("minimized and back");
            // The Friends page has none of the buttons of the DM left for it.
            app.open_and_see(&store, DMS.start, "before the Friends page").await;
            let shown = app.dm_call_button.is_visible() && app.dm_add_button.is_visible();
            app.open_home();
            wait(300).await;
            if !shown || app.dm_call_button.is_visible() || app.dm_add_button.is_visible() {
                eprintln!("heavy: FAULT a DM's buttons: shown in it {shown}, on the Friends page {}", app.dm_call_button.is_visible());
            }
            app.open_and_see(&store, *CHANNELS.start(), "before scrolling").await;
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
            app.window.close();
        });
    }
}
