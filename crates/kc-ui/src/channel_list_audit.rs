//! Demo `channel-list`: a server of 200 channels with people in its calls, in
//! which one thing after another changes (someone joins, a message arrives, a
//! channel is opened, a category folds). After each, the list as it was
//! brought up to date must hold what one made from nothing holds, and only
//! the rows that changed may be new. Prints what each change cost, and what
//! making the whole list again does. Ends with PASS, or FAULT lines.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use serde_json::json;

use kc_core::Snowflake;

use crate::shell::AppState;

const GUILD: u64 = 70_000_000;
const CATEGORIES: u64 = 10;
const EACH: u64 = 20;
const PEOPLE: std::ops::Range<u64> = 71_000_000..71_000_012;

/// The category's id; its channels follow it. The last three are for calls.
fn category(index: u64) -> u64 {
    GUILD + 1_000 + index * 100
}

/// Everything the list shows, in order: names, classes, badges.
fn drawn(list: &impl IsA<gtk::Widget>) -> Vec<String> {
    fn add(widget: &gtk::Widget, depth: usize, all: &mut Vec<String>) {
        if !widget.is_visible() {
            return;
        }
        let mut classes: Vec<String> = widget.css_classes().iter().map(ToString::to_string).collect();
        // Those that come and go by themselves.
        classes.retain(|class| !class.starts_with("kc-arrive"));
        // GtkOverlay's own, given with the first layout: later on a busy
        // computer.
        classes.retain(|class| !["left", "right", "top", "bottom"].contains(&class.as_str()));
        classes.sort();
        // How long a call has lasted goes on by itself.
        let timer = widget.has_css_class("kc-call-time");
        let text = widget.downcast_ref::<gtk::Label>().filter(|_| !timer).map(|label| label.text().to_string());
        let icon = widget.downcast_ref::<gtk::Image>().and_then(|image| image.icon_name());
        all.push(format!("{depth} {} {classes:?} {text:?} {icon:?}", widget.type_()));
        let mut child = widget.first_child();
        while let Some(next) = child {
            add(&next, depth + 1, all);
            child = next.next_sibling();
        }
    }
    let mut all = Vec::new();
    add(list.upcast_ref(), 0, &mut all);
    all
}

fn rows(list: &gtk::Box) -> Vec<gtk::Widget> {
    std::iter::successors(list.first_child(), |row| row.next_sibling()).collect()
}

impl AppState {
    pub(crate) fn demo_channel_list(self: &Rc<Self>, store: &kc_state::Store) {
        let channel = |id: u64, kind: u8, name: String, parent: Option<u64>, position: u64| {
            json!({"id": id.to_string(), "type": kind, "name": name, "position": position,
                "parent_id": parent.map(|id| id.to_string()), "guild_id": GUILD.to_string(), "permission_overwrites": []})
        };
        let mut channels = Vec::new();
        for index in 0..CATEGORIES {
            let parent = category(index);
            channels.push(channel(parent, 4, format!("Category {index}"), None, index));
            for n in 1..=EACH {
                let kind = if n > EACH - 3 { 2 } else { 0 };
                channels.push(channel(parent + n, kind, format!("channel-{index}-{n}"), Some(parent), n));
            }
        }
        let user = |id: u64| json!({"id": id.to_string(), "username": format!("person{}", id - PEOPLE.start)});
        let call = |n: u64| (category(n % CATEGORIES) + EACH).to_string();
        store.apply(
            "GUILD_CREATE",
            &json!({"id": GUILD.to_string(), "name": "A large server", "owner_id": "1", "channels": channels,
                "roles": [{"id": GUILD.to_string(), "name": "@everyone", "permissions": "1024", "position": 0}],
                "members": PEOPLE.map(|id| json!({"user": user(id), "roles": []})).collect::<Vec<_>>(),
                "voice_states": PEOPLE.take(8).enumerate().map(|(n, id)| json!({"user_id": id.to_string(),
                    "channel_id": call(n as u64), "session_id": "s", "self_mute": n % 2 == 0})).collect::<Vec<_>>()}),
        );
        self.with_session_mut(|session| {
            session.dm_mode = false;
            session.selected_guild = Some(Snowflake::new(GUILD));
            session.selected_channel = Some(Snowflake::new(category(0) + 1));
        });
        self.render_all();

        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let mut faults = 0;
            glib::timeout_future(Duration::from_millis(2500)).await;
            let layout = Rc::new(Cell::new((None::<Instant>, Duration::ZERO)));
            if let Some(clock) = app.window.frame_clock() {
                let began = layout.clone();
                clock.connect_before_paint(move |_| began.set((Some(Instant::now()), began.get().1)));
                let ended = layout.clone();
                clock.connect_layout(move |_| {
                    if let (Some(began), longest) = ended.get() {
                        ended.set((None, longest.max(began.elapsed())));
                    }
                });
            }
            let voice = |id: u64, channel: Option<String>, muted: bool| {
                json!({"guild_id": GUILD.to_string(), "user_id": id.to_string(), "channel_id": channel,
                    "session_id": "s", "self_mute": muted, "member": {"user": user(id), "roles": []}})
            };
            let joins = voice(PEOPLE.start + 9, Some(call(5)), false);
            let mutes = voice(PEOPLE.start + 9, Some(call(5)), true);
            let moves = voice(PEOPLE.start + 9, Some(call(2)), true);
            let leaves = voice(PEOPLE.start + 9, None, true);
            let message = json!({"id": ((1_u64 << 40) << 22).to_string(), "channel_id": (category(3) + 4).to_string(),
                "guild_id": GUILD.to_string(), "content": "hello", "timestamp": "2026-12-12T19:08:00+00:00", "author": user(PEOPLE.start)});
            let renamed = channel(category(4) + 2, 0, "renamed".to_owned(), Some(category(4)), 2);
            let moved = channel(category(4) + 3, 0, "channel-4-3".to_owned(), Some(category(6)), 5);
            let select = |app: &Rc<Self>, id: u64| {
                app.with_session_mut(|session| session.selected_channel = Some(Snowflake::new(id)));
            };
            let fold = |app: &Rc<Self>, id: u64| {
                app.with_session_mut(|session| {
                    let id = Snowflake::new(id);
                    if !session.collapsed.remove(&id) {
                        session.collapsed.insert(id);
                    }
                });
            };
            // What changes, how it does, and the most rows that may be new.
            type Change<'a> = (&'a str, Box<dyn Fn(&Rc<AppState>) + 'a>, usize);
            let event = |name: &'static str, data: &serde_json::Value| -> Box<dyn Fn(&Rc<Self>)> {
                let (store, data) = (store.clone(), data.clone());
                Box::new(move |_| store.apply(name, &data))
            };
            let changes: Vec<Change> = vec![
                ("someone joins a call", event("VOICE_STATE_UPDATE", &joins), 2),
                ("they mute", event("VOICE_STATE_UPDATE", &mutes), 1),
                ("they go to another call", event("VOICE_STATE_UPDATE", &moves), 3),
                ("they leave", event("VOICE_STATE_UPDATE", &leaves), 1),
                ("a message arrives", event("MESSAGE_CREATE", &message), 1),
                ("a channel is opened", Box::new(|app| select(app, category(1) + 3)), 0),
                ("a category folds", Box::new(|app| fold(app, category(2))), 1),
                ("and unfolds", Box::new(|app| fold(app, category(2))), 1 + EACH as usize + 8),
                ("a channel is renamed", event("CHANNEL_UPDATE", &renamed), 1),
                ("a channel moves", event("CHANNEL_UPDATE", &moved), 1),
            ];
            let settled = || async {
                layout.set((None, Duration::ZERO));
                glib::timeout_future(Duration::from_millis(250)).await;
                layout.get().1
            };
            // Its rows come a few each frame, later on a busy computer.
            for _ in 0..80 {
                if !app.guild_rows_left.get() {
                    break;
                }
                settled().await;
            }
            settled().await;
            for (what, change, most) in &changes {
                let before = rows(&app.channel_box);
                change(&app);
                let began = Instant::now();
                app.render_channels();
                let took = began.elapsed();
                let laid_out = settled().await;
                let after = rows(&app.channel_box);
                let new = after.iter().filter(|row| !before.contains(row)).count();
                let shown = drawn(&app.channel_box);
                // The same list made from nothing.
                app.channels_fingerprint.set(None);
                let began = Instant::now();
                app.render_channels();
                let whole = began.elapsed();
                let mut whole_laid_out = settled().await;
                while app.guild_rows_left.get() && began.elapsed() < Duration::from_secs(20) {
                    whole_laid_out = whole_laid_out.max(settled().await);
                }
                let wanted = drawn(&app.channel_box);
                let ms = |took: Duration| took.as_secs_f64() * 1000.0;
                eprintln!(
                    "channel-list: {what}: {new} of {} rows new, {:.1} ms and {:.1} of layout; the whole list {:.1} and {:.1}",
                    after.len(),
                    ms(took),
                    ms(laid_out),
                    ms(whole),
                    ms(whole_laid_out),
                );
                if shown != wanted {
                    faults += 1;
                    let at = shown.iter().zip(&wanted).position(|(shown, wanted)| shown != wanted);
                    eprintln!(
                        "channel-list: FAULT {what}: it differs from a new list ({} parts, {} wanted), first {:?}",
                        shown.len(),
                        wanted.len(),
                        at.map(|at| (&shown[at], &wanted[at])),
                    );
                }
                if new > *most {
                    faults += 1;
                    eprintln!("channel-list: FAULT {what}: {new} rows were made anew, {most} needed it");
                }
            }
            // The keyboard's place in the list stays through such a change.
            if let Some(row) = rows(&app.channel_box).get(4) {
                row.child_focus(gtk::DirectionType::TabForward);
                store.apply("VOICE_STATE_UPDATE", &joins);
                app.render_channels();
                settled().await;
                let kept = gtk::prelude::GtkWindowExt::focus(&app.window).is_some_and(|focus| &focus == row || focus.is_ancestor(row));
                if !kept {
                    faults += 1;
                    eprintln!("channel-list: FAULT the focus left the list when someone joined a call");
                }
            }
            eprintln!("channel-list: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}
