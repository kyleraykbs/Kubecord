//! The scroll audit (`KUBECORD_DEMO=scroll-audit`): the real chat, scrolled
//! up by mouse wheel glides through many pages of older messages of every
//! kind (text, long text, code blocks, quotes, replies, reactions, embeds,
//! images, several images), the pages and the images arriving after
//! delays (`KUBECORD_AUDIT_PROFILE`: fast, slow or mixed). Every painted
//! frame is checked:
//!
//! - the message being followed is exactly where the glide puts it (its
//!   place on screen plus what the glide has left to go never changes
//!   between wheel steps, whatever loads above it);
//! - the glide moves every frame until it arrives, never backwards, never
//!   cut short;
//! - the message list never moves within the scrolled content (nothing
//!   above it, like a loading spinner, pushes it).
//!
//! With `KUBECORD_AUDIT_MIDDLE` set it scrolls by middle click
//! ([`crate::autoscroll`]) instead of the wheel, and the message being
//! followed must be exactly as far down as the view was scrolled up.
//!
//! With `KUBECORD_AUDIT_FLICK` set it scrolls by flicks of a touchpad, which
//! GTK carries on itself, and the message being followed must only ever move
//! down, no faster than the flick.
//!
//! With `KUBECORD_AUDIT_TIMES` set it checks nothing and times the frames
//! instead ([`times`]).
//!
//! It prints each fault and a summary, and exits 0 when the audit passed,
//! 1 when it did not (the `scroll_audit` test runs it).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use serde_json::{Value, json};

use crate::shell::AppState;

mod times;

/// The DM the audit scrolls.
const CHANNEL: u64 = 77_000;
/// Pages of older messages before the start of the conversation.
const PAGES: u32 = 6;
/// The longest the audit runs.
/// How long nothing may move before it counts as stuck. (Not how long all of
/// it may take: that is up to the computer.)
const LIMIT: Duration = Duration::from_secs(60);
/// How far the followed message may be from where it belongs (px).
/// GTK places the content at whole pixels: a place can read up to a pixel
/// from the exact one.
const TOLERANCE: f64 = 1.0;

/// How fast a flick is (px/s).
const FLICK: f64 = 6000.0;

thread_local! {
    /// A flick has begun that has not moved anything yet. GTK counts it from
    /// the frame before it, so its first step goes as far as two frames.
    static FLICKED: Cell<bool> = const { Cell::new(false) };
    /// How long the last frame took (s).
    static LAST_FRAME: Cell<f64> = const { Cell::new(0.0) };
}

fn flicks() -> bool {
    std::env::var_os("KUBECORD_AUDIT_FLICK").is_some_and(|on| !on.is_empty())
}

static PROFILE: AtomicU8 = AtomicU8::new(0);

/// Delays (ms) by profile: page arrival, then image arrival, chosen by a
/// number spread over the choices.
fn delays(choice: u64) -> (u64, u32) {
    let pick = |list: &[u64]| list[(choice as usize) % list.len()];
    match PROFILE.load(Ordering::Relaxed) {
        // Fast: everything nearly at once.
        0 => (pick(&[0, 5, 20, 40]), pick(&[0, 0, 5, 16]) as u32),
        // Slow: a slow network.
        1 => (pick(&[350, 600, 900, 1200]), pick(&[120, 300, 500, 800]) as u32),
        // Mixed: anything, often in the same page.
        _ => (pick(&[0, 30, 150, 400, 900, 60]), pick(&[0, 8, 40, 160, 450, 700, 16]) as u32),
    }
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Images arrive late by the profile (each URL its own delay).
fn image_delay(url: &str) -> u32 {
    delays(hash(url)).1
}

/// Writes `count` pictures of assorted sizes to `dir`, returning their paths
/// and sizes.
fn make_pictures(dir: &std::path::Path, count: usize) -> Vec<(String, u32, u32)> {
    let _ = std::fs::create_dir_all(dir);
    (0..count)
        .filter_map(|index| {
            let sizes = [(1600, 900), (600, 900), (800, 400), (400, 400), (1200, 1600), (320, 180)];
            let (width, height) = sizes[index % sizes.len()];
            // Small files: the size shown comes from the message's width and
            // height, as from Discord; the pixels only have to be a picture.
            // (Discord sends them about as large as they are shown.)
            let smaller = if times::wanted() { 3 } else { 8 };
            let (w, h) = (width / smaller, height / smaller);
            let mut pixels = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    pixels.extend([(x * 255 / w) as u8, (y * 255 / h) as u8, (index * 40 % 255) as u8, 255]);
                }
            }
            let bytes = glib::Bytes::from_owned(pixels);
            let texture = gtk::gdk::MemoryTexture::new(w as i32, h as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, (w * 4) as usize);
            let path = dir.join(format!("picture-{index}.png"));
            texture.save_to_png(&path).ok()?;
            Some((path.to_string_lossy().into_owned(), width, height))
        })
        .collect()
}

/// Makes `value` a post as in a busy announcements channel: several large
/// embeds, each with fields, an author, a footer and pictures.
fn announcement(value: &mut Value, n: u64, id: u64, pictures: &[(String, u32, u32)]) {
    let embeds: Vec<Value> = (0..3 + n % 6)
        .map(|k| {
            let (path, width, height) = &pictures[((n + k) as usize) % pictures.len()];
            let picture = |what: &str| json!({"url": format!("file://{path}?{what}-{id}-{k}"), "proxy_url": "", "width": width, "height": height});
            let fields: Vec<Value> = (0..9)
                .map(|field| json!({"name": format!("Change {field}"), "inline": field % 3 != 0,
                    "value": format!("**Fixed** a thing in [part {field}](https://example.com/{field}) \n- `one`\n- *two*")}))
                .collect();
            json!({
                "type": "rich", "title": format!("Release {n}.{k}"), "url": format!("https://example.com/{n}/{k}"), "color": 5_793_266,
                "description": "A long description with **bold**, *italic*, a [link](https://example.com) and `code`, over several lines.\n".repeat(5),
                "author": {"name": "Release bot", "icon_url": picture("author")["url"]},
                "footer": {"text": "Sent by the release bot", "icon_url": picture("footer")["url"]},
                "thumbnail": picture("thumbnail"), "image": picture("image"), "fields": fields
            })
        })
        .collect();
    value["content"] = json!(format!("@everyone release {n} 🎉"));
    value["attachments"] = json!([]);
    value["embeds"] = json!(embeds);
}

/// A message of one of many kinds (`n` picks it), with id `id`.
fn varied(n: u64, id: u64, pictures: &[(String, u32, u32)], previous: Option<&Value>) -> Value {
    let names = ["", "demo", "ada", "grace", "linus"];
    // Runs of messages by the same person, so grouping varies too.
    let author = 1 + (n / 3) % 4;
    let timestamp = {
        let millis = (id >> 22) + 1_420_070_400_000;
        glib::DateTime::from_unix_utc((millis / 1000) as i64)
            .ok()
            .and_then(|time| time.format_iso8601().ok())
            .map(|text| text.to_string())
            .unwrap_or_default()
    };
    let mut value = json!({
        "id": id.to_string(), "channel_id": CHANNEL.to_string(),
        "author": {"id": author.to_string(), "username": names[author as usize], "avatar": times::wanted().then_some("demo")},
        "content": "", "timestamp": timestamp, "type": 0,
        "attachments": [], "embeds": [], "mentions": []
    });
    let picture = |k: u64| {
        let (path, width, height) = &pictures[(k as usize) % pictures.len()];
        // Each message its own URL, so each image arrives on its own time.
        json!({"id": (id + k).to_string(), "filename": "picture.png", "size": 50_000,
               "url": format!("file://{path}?{id}-{k}"), "proxy_url": "",
               "content_type": "image/png", "width": width, "height": height})
    };
    match n % 11 {
        0 => value["content"] = json!(format!("short one {n}")),
        1 => {
            value["content"] = json!(format!(
                "A longer message {n} that wraps over several lines in a normal window, so rows differ in height, \
                 with some more words after it to make sure it takes three or four lines at most widths."
            ))
        }
        2 => value["content"] = json!(format!("look at this:\n```rust\nfn main() {{\n    let n = {n};\n    println!(\"{{n}}\");\n}}\n```\nnice")),
        3 => {
            value["content"] = json!("a picture");
            value["attachments"] = json!([picture(n)]);
        }
        4 => {
            let (path, width, height) = &pictures[(n as usize + 1) % pictures.len()];
            value["content"] = json!(format!("https://example.com/article/{n}"));
            value["embeds"] = json!([{
                "type": "article", "url": format!("https://example.com/article/{n}"),
                "title": format!("An article {n}"), "description": "Something to read about, with a picture.",
                "image": {"url": format!("file://{path}?embed-{id}"), "proxy_url": "", "width": width, "height": height}
            }]);
        }
        5 => {
            value["embeds"] = json!([{
                "type": "rich", "title": format!("Status {n}"), "description": "All systems normal.",
                "color": 5_793_266,
                "fields": [{"name": "Uptime", "value": "99.9%", "inline": true}, {"name": "Load", "value": "low", "inline": true}]
            }]);
        }
        6 => {
            value["content"] = json!(format!("replying {n}"));
            if let Some(previous) = previous {
                value["message_reference"] = json!({"message_id": previous["id"], "channel_id": CHANNEL.to_string()});
                value["referenced_message"] = previous.clone();
                value["type"] = json!(19);
            }
        }
        7 => {
            value["content"] = json!(format!("react to this {n}"));
            value["reactions"] = json!([
                {"emoji": {"name": "✨"}, "count": 2, "me": false},
                {"emoji": {"name": "👍"}, "count": 5, "me": true}
            ]);
        }
        8 => {
            value["content"] = json!("two of them");
            value["attachments"] = json!([picture(n), picture(n + 1)]);
        }
        9 => value["content"] = json!(format!("> quoted {n}\n**bold** and *italic* 🎉 <@2>")),
        _ => {
            value["content"] = json!(format!("a list {n}:\n- one\n- two\n- three"));
        }
    }
    value
}

fn parse(value: &Value) -> Option<kc_state::Message> {
    serde_json::from_value(value.clone()).ok()
}

/// What the audit saw.
#[derive(Default)]
struct Findings {
    frames: u64,
    gliding_frames: u64,
    loads: u32,
    faults: Vec<String>,
    /// The followed message and its place + what the glide has left.
    followed: Option<(glib::WeakRef<gtk::ListBoxRow>, f64, u64)>,
    /// Its place on screen last frame, and what was left to go.
    last: Option<(f64, f64)>,
    rows: usize,
    /// Each row's height as last painted (by the row's address).
    heights: std::collections::HashMap<kc_core::Snowflake, i32>,
    /// Rows out of view that changed height after they were first painted.
    resized_out_of_view: u32,
    /// When the last frame was painted.
    painted_at: Option<Instant>,
    /// The frame clock's time (µs) of the last frame.
    frame_time: Option<i64>,
    /// How long that frame took (s).
    frame_took: Option<f64>,
    /// The longest waits between two painted frames while gliding (ms),
    /// longest first, and how many rows were shown then.
    waits: Vec<(f64, usize)>,
}

impl AppState {
    /// Demo `row-cost`: what a message row costs, by kind: to build, and to
    /// style, lay out and paint for the first time. And what its parts do.
    pub(crate) fn demo_row_cost(self: &Rc<Self>, store: &kc_state::Store) {
        const ROWS: u64 = 40;
        const ROUNDS: usize = 7;
        store.apply("CHANNEL_CREATE", &json!({"id": CHANNEL.to_string(), "type": 1,
            "recipients": [{"id": "2", "username": "ada"}]}));
        let dir = std::env::temp_dir().join(format!("kubecord-audit-{}", std::process::id()));
        let pictures = make_pictures(&dir, 12);
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            wait(5000).await;
            let clock = app.window.frame_clock().expect("the window shows");
            // One frame's work, from its start to its end, without waiting
            // for the screen.
            let (began, frames) = (Rc::new(Cell::new(None::<Instant>)), Rc::new(RefCell::new(Vec::<Duration>::new())));
            let start = began.clone();
            clock.connect_before_paint(move |_| start.set(Some(Instant::now())));
            let (start, all) = (began, frames.clone());
            clock.connect_after_paint(move |_| all.borrow_mut().extend(start.take().map(|at| at.elapsed())));

            let kept = app.messages_scroll.child();
            let list_with = |rows: Vec<gtk::Widget>| {
                let list = crate::chat::new_message_list();
                for row in rows {
                    list.append(&row);
                }
                app.messages_scroll.set_child(Some(&list));
            };
            let ms = |time: Duration| time.as_secs_f64() * 1000.0;
            let middle = |mut times: Vec<f64>| {
                times.sort_by(f64::total_cmp);
                times[times.len() / 2]
            };
            let kinds: [(&str, u64, bool); 12] = [
                ("one line, under a name", 0, true), ("one line, no name over it", 0, false),
                ("three or four lines", 1, true), ("code block", 2, true), ("a picture", 3, true),
                ("link with a card and picture", 4, true), ("bot card with fields", 5, true), ("a reply", 6, true),
                ("two reactions", 7, true), ("two pictures", 8, true), ("quote, bold, emoji", 9, true), ("a list", 10, true),
            ];
            let mut id = 9_500_000u64;
            for (what, kind, headed) in kinds {
                let (mut built, mut shown) = (Vec::new(), Vec::new());
                for _ in 0..ROUNDS {
                    let messages: Vec<kc_state::Message> = (0..ROWS)
                        .filter_map(|n| {
                            id += 1;
                            let before = varied(0, (id + 1_000_000) << 22, &pictures, None);
                            parse(&varied(kind + 11 * n, id << 22, &pictures, Some(&before)))
                        })
                        .collect();
                    let started = Instant::now();
                    let rows: Vec<gtk::Widget> = store.read(|state| {
                        messages.iter().map(|message| app.message_row(message, headed, (false, false), state).0.upcast()).collect()
                    });
                    built.push(ms(started.elapsed()) / ROWS as f64);
                    frames.borrow_mut().clear();
                    list_with(rows);
                    wait(120).await;
                    shown.push(frames.borrow().iter().map(|time| ms(*time)).fold(0.0, f64::max) / ROWS as f64);
                }
                let (built, shown) = (middle(built), middle(shown));
                eprintln!("row-cost: {what}: {:.3} ms ({built:.3} to build, {shown:.3} to show first)", built + shown);
            }

            // Where the time of a text with an emoji goes.
            {
                let took = |what: &str, work: &mut dyn FnMut()| {
                    let started = Instant::now();
                    (0..40).for_each(|_| work());
                    eprintln!("row-cost: emoji: {what}: {:.3} ms", ms(started.elapsed()) / 40.0);
                };
                let views: RefCell<Vec<gtk::TextView>> = RefCell::default();
                took("a view", &mut || views.borrow_mut().push(crate::rich_text::RichText::new().upcast()));
                let nth = Cell::new(0);
                let next = || {
                    nth.set(nth.get() + 1);
                    views.borrow()[(nth.get() - 1) % 40].clone()
                };
                took("its settings", &mut || {
                    let view = next();
                    view.set_wrap_mode(gtk::WrapMode::WordChar);
                    view.set_editable(false);
                    view.add_css_class("kc-rich");
                });
                took("its buffer", &mut || { let _ = next().buffer(); });
                took("words", &mut || {
                    let buffer = next().buffer();
                    buffer.insert_markup(&mut buffer.end_iter(), "some <b>words</b> and more");
                });
                took("cut up", &mut || { let _ = crate::discord_emoji::split("some words and enough of them to wrap over a line 🎉"); });
                let images: RefCell<Vec<gtk::Image>> = RefCell::default();
                took("the emoji's picture", &mut || images.borrow_mut().extend(crate::discord_emoji::image("🎉", 22)));
                took("the picture's place", &mut || {
                    let view = next();
                    let buffer = view.buffer();
                    let anchor = buffer.create_child_anchor(&mut buffer.end_iter());
                    if let Some(image) = images.borrow_mut().pop() {
                        view.add_child_at_anchor(&image, &anchor);
                    }
                });
                took("a link's tag", &mut || {
                    let buffer = next().buffer();
                    let Some(tag) = buffer.create_tag(None, &[]) else { return };
                    tag.set_foreground_rgba(Some(&libadwaita::StyleManager::default().accent_color_rgba()));
                    buffer.apply_tag(&tag, &buffer.start_iter(), &buffer.end_iter());
                });
                eprintln!("row-cost: emoji: Discord's are {}", if crate::discord_emoji::active() { "on" } else { "off" });
                for text in ["words 🎉", "words", "with `code` 🎉", "with `code`", "a [link](https://example.com/1) 🎉", "a [link](https://example.com/1)", "**bold** 🎉",
                    "enough words to wrap over more than one line of the chat, as announcements do, so that it is a long text 🎉", "🔥 words 🎉"] {
                    took(text, &mut || {
                        store.read(|state| {
                            let _ = app.text_widget(text, None, state);
                        });
                    });
                }
            }
            // A bot's announcement, a piece at a time.
            let words = "with `code`, a [link](https://example.com/1) and enough words to wrap over more than one line of the chat, as announcements do.";
            let field = |n: u32| json!({"name": format!("Field {n}"), "value": "Some **value**", "inline": true});
            let card = |more: Value| {
                let mut card = json!({"type": "rich", "title": "Part", "description": "All systems normal."});
                for (name, value) in more.as_object().into_iter().flatten() {
                    card[name] = value.clone();
                }
                json!([card])
            };
            let (path, width, height) = &pictures[0];
            let pieces = [
                ("only a word", json!({"content": "word"})),
                ("the text", json!({"content": words})),
                ("the text and an emoji", json!({"content": format!("{words} 🎉")})),
                ("a card", json!({"content": "", "embeds": card(json!({}))})),
                ("a card with a colour", json!({"content": "", "embeds": card(json!({"color": 5_793_266}))})),
                ("a card with a link", json!({"content": "", "embeds": card(json!({"url": "https://example.com"}))})),
                ("a card with six fields", json!({"content": "", "embeds": card(json!({"fields": (0..6).map(field).collect::<Vec<_>>()}))})),
                ("a card with a picture", json!({"content": "", "embeds": card(json!({"image": {"url": format!("file://{path}?card"), "proxy_url": "", "width": width, "height": height}}))})),
                ("two reactions", json!({"content": "word", "reactions": [
                    {"emoji": {"id": null, "name": "🔥"}, "count": 12, "me": false}, {"emoji": {"id": null, "name": "👍"}, "count": 3, "me": true}]})),
            ];
            // Dev aid: builds one piece over and over, for a profiler.
            if let Ok(wanted) = std::env::var("KUBECORD_ROW_PIECE") {
                for (_, piece) in pieces.iter().filter(|(what, _)| *what == wanted) {
                    let mut message = varied(0, id << 22, &pictures, None);
                    for (name, value) in piece.as_object().into_iter().flatten() {
                        message[name] = value.clone();
                    }
                    let Some(message) = parse(&message) else { continue };
                    for _ in 0..100 {
                        let started = Instant::now();
                        let rows: Vec<_> = store.read(|state| (0..40).map(|_| app.message_row(&message, true, (false, false), state)).collect());
                        eprintln!("row-cost: {:.3}", ms(started.elapsed()) / 40.0);
                        drop(rows);
                    }
                }
                std::process::exit(0);
            }
            for (what, piece) in pieces {
                let (mut built, mut shown) = (Vec::new(), Vec::new());
                for _ in 0..ROUNDS {
                    let messages: Vec<kc_state::Message> = (0..ROWS)
                        .filter_map(|_| {
                            id += 1;
                            let mut message = varied(0, id << 22, &pictures, None);
                            for (name, value) in piece.as_object().into_iter().flatten() {
                                message[name] = value.clone();
                            }
                            parse(&message)
                        })
                        .collect();
                    let started = Instant::now();
                    let rows: Vec<gtk::Widget> = store.read(|state| {
                        messages.iter().map(|message| app.message_row(message, true, (false, false), state).0.upcast()).collect()
                    });
                    built.push(ms(started.elapsed()) / ROWS as f64);
                    frames.borrow_mut().clear();
                    list_with(rows);
                    wait(120).await;
                    shown.push(frames.borrow().iter().map(|time| ms(*time)).fold(0.0, f64::max) / ROWS as f64);
                }
                eprintln!("row-cost: piece: {what}: {:.3} to build, {:.3} to show", middle(built), middle(shown));
            }

            // Its parts, alone: each made and shown 200 times.
            let label = |selectable: bool| {
                let label = gtk::Label::new(None);
                label.add_css_class("kc-message-text");
                label.set_wrap(true);
                label.set_xalign(0.0);
                label.set_selectable(selectable);
                label.set_markup("short one 12");
                label.upcast::<gtk::Widget>()
            };
            let empty = || gtk::Box::new(gtk::Orientation::Vertical, 0).upcast::<gtk::Widget>();
            type Part<'a> = (&'a str, Box<dyn Fn() -> gtk::Widget + 'a>);
            let parts: Vec<Part> = vec![
                ("nothing (an empty box)", Box::new(empty)),
                ("text that can be selected", Box::new(|| label(true))),
                ("text that cannot", Box::new(|| label(false))),
                ("the round picture", Box::new(|| app.images.avatar(40, "ada", None).upcast())),
                ("a hover watcher", Box::new(|| {
                    let part = empty();
                    part.add_controller(gtk::EventControllerMotion::new());
                    part
                })),
                ("the person's menu", Box::new(|| {
                    let part = empty();
                    app.attach_user_menu(&part, Snowflake::new(2));
                    part
                })),
                ("the message's menu", Box::new(|| {
                    let part = empty();
                    app.attach_message_menu(part.downcast_ref().expect("a box"), Snowflake::new(1), Snowflake::new(2));
                    part
                })),
                ("the hidden time at the side", Box::new(|| {
                    let time = gtk::Label::new(Some("10:15 PM"));
                    time.set_tooltip_text(Some("Yesterday at 10:15 PM"));
                    time.add_css_class("kc-gutter-time");
                    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    slot.set_size_request(40, -1);
                    let gutter = gtk::Overlay::new();
                    gutter.set_child(Some(&slot));
                    gutter.add_overlay(&time);
                    gutter.upcast()
                })),
            ];
            // Long text, and the passes GTK makes over it.
            let long = |chars: i32| {
                let label = gtk::Label::new(None);
                label.add_css_class("kc-message-text");
                label.set_wrap(true);
                label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                label.set_xalign(0.0);
                label.set_selectable(true);
                label.set_width_chars(chars);
                label.set_text(&"A longer message that wraps over several lines in a normal window, so rows differ. ".repeat(3));
                label
            };
            let mut parts = parts;
            for chars in [-1, 1, 5, 10, 20] {
                let what: &str = Box::leak(format!("long text, least {chars} letters").into_boxed_str());
                parts.push((what, Box::new(move || long(chars).upcast())));
                let labels: Vec<gtk::Label> = (0..200).map(|_| long(chars)).collect();
                let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
                labels.iter().for_each(|label| holder.append(label));
                app.messages_scroll.set_child(Some(&holder));
                let pass = |orientation, size| {
                    let started = Instant::now();
                    let mut got = (0, 0);
                    for label in &labels {
                        let (least, natural, ..) = label.measure(orientation, size);
                        got = (least, natural);
                    }
                    (ms(started.elapsed()) / 200.0, got)
                };
                let (first, wide) = pass(gtk::Orientation::Horizontal, -1);
                let (second, high) = pass(gtk::Orientation::Vertical, 700);
                eprintln!("row-cost: passes, least {chars}: widths {first:.3} ms {wide:?}, height at 700 {second:.3} ms {high:?}");
            }
            for (what, make) in &parts {
                let mut whole = Vec::new();
                for _ in 0..ROUNDS {
                    let started = Instant::now();
                    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    for _ in 0..200 {
                        column.append(&make());
                    }
                    let built = ms(started.elapsed());
                    frames.borrow_mut().clear();
                    app.messages_scroll.set_child(Some(&column));
                    wait(120).await;
                    whole.push((built + frames.borrow().iter().map(|time| ms(*time)).fold(0.0, f64::max)) / 200.0);
                }
                eprintln!("row-cost: part: {what}: {:.3} ms", middle(whole));
            }
            app.messages_scroll.set_child(kept.as_ref());
            eprintln!("row-cost: PASS");
            std::process::exit(0);
        });
    }
}

/// Messages of every kind, each the first of its kind the window builds,
/// for timing what a first one costs (`KUBECORD_AUDIT_COLD`).
fn cold_samples(pictures: &[(String, u32, u32)]) -> Vec<(&'static str, Value)> {
    let base = |id: u64, content: &str| {
        let mut value = varied(0, id, pictures, None);
        value["content"] = json!(content);
        value
    };
    let mut samples = vec![
        ("plain text", base(9_000_001 << 22, "hello there")),
        ("unicode emoji", base(9_000_002 << 22, "nice 😀🎉👍🏽")),
        ("emoji only", base(9_000_003 << 22, "🔥")),
        ("custom emoji", base(9_000_004 << 22, "look <:blob:123456789012345678>")),
        ("link", base(9_000_005 << 22, "see https://example.com/page?x=1")),
        ("invite", base(9_000_006 << 22, "join discord.gg/abcdef")),
        ("spoiler", base(9_000_007 << 22, "||secret|| text")),
        ("rust code", base(9_000_008 << 22, "```rust\nfn main() {}\n```")),
        ("python code", base(9_000_009 << 22, "```py\nprint(1)\n```")),
        ("js code", base(9_000_010 << 22, "```js\nlet a = 1;\n```")),
        ("erlang code (cold)", base(9_000_015 << 22, "```erlang\n-module(m).\nf(X) -> X * 2.\n```")),
        ("inline code", base(9_000_011 << 22, "use `cargo` here")),
        ("heading", base(9_000_012 << 22, "# Big title\nand text")),
        ("timestamp", base(9_000_013 << 22, "at <t:1700000000:R>")),
        ("role mention", base(9_000_014 << 22, "hey <@&55> and <#77000>")),
    ];
    for (name, n) in [("attachment", 3u64), ("embed with image", 4), ("rich embed", 5), ("reactions", 7), ("two attachments", 8), ("quote", 9)] {
        samples.push((name, varied(n, (9_000_100 + n) << 22, pictures, None)));
    }
    let mut video = base(9_000_200 << 22, "");
    video["attachments"] = json!([{"id": "1", "filename": "clip.mp4", "size": 1000, "url": "file:///nonexistent/clip.mp4",
        "proxy_url": "", "content_type": "video/mp4", "width": 640, "height": 360}]);
    samples.push(("video", video));
    let mut gifv = base(9_000_201 << 22, "https://tenor.com/view/x-1");
    gifv["embeds"] = json!([{"type": "gifv", "url": "https://tenor.com/view/x-1",
        "thumbnail": {"url": "file:///nonexistent/x.png", "width": 200, "height": 200},
        "video": {"url": "file:///nonexistent/x.mp4", "width": 200, "height": 200}}]);
    samples.push(("gifv", gifv));
    let mut sticker = base(9_000_202 << 22, "");
    sticker["sticker_items"] = json!([{"id": "749054660769218631", "name": "Wave", "format_type": 1}]);
    samples.push(("sticker", sticker));
    let mut poll = base(9_000_203 << 22, "");
    poll["poll"] = json!({"question": {"text": "Lunch?"}, "answers": [
        {"answer_id": 1, "poll_media": {"text": "Pizza"}}, {"answer_id": 2, "poll_media": {"text": "Soup"}}],
        "expiry": "2030-01-01T00:00:00+00:00", "allow_multiselect": false, "layout_type": 1});
    samples.push(("poll", poll));
    samples
}

/// The rows of `widget` and below that are higher than what is in them
/// needs: `(what, px too high)`. Blank space under a part of a message.
fn too_high(widget: &gtk::Widget, found: &mut Vec<(String, i32)>) {
    if !widget.is_visible() || !widget.is_child_visible() || widget.height() <= 0 {
        return;
    }
    let stacked = widget
        .parent()
        .and_then(|parent| parent.dynamic_cast::<gtk::Orientable>().ok())
        .is_some_and(|parent| parent.orientation() == gtk::Orientation::Vertical);
    if (stacked || widget.is::<gtk::ListBoxRow>()) && !widget.vexpands() {
        // With what the style puts around it, as it is measured.
        #[allow(deprecated)]
        let (width, height) = (widget.allocated_width(), widget.allocated_height());
        let around = (widget.margin_start() + widget.margin_end(), widget.margin_top() + widget.margin_bottom());
        let (needed, ..) = widget.measure(gtk::Orientation::Vertical, width + around.0);
        let spare = height + around.1 - needed;
        if spare.abs() > 2 {
            found.push((format!("{} {:?}", widget.type_().name(), widget.css_classes()), spare));
        }
    }
    // A text view answers with the height it has worked out so far: its
    // last line says how high the text really is.
    if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        let end = view.iter_location(&view.buffer().end_iter());
        let spare = view.height() - (end.y() + end.height() + view.top_margin() + view.bottom_margin());
        if spare.abs() > 6 {
            found.push(("the text".to_owned(), spare));
        }
        return;
    }
    let mut next = widget.first_child();
    while let Some(child) = next {
        too_high(&child, found);
        next = child.next_sibling();
    }
}

impl AppState {
    /// `KUBECORD_DEMO=row-heights`: messages of every kind with reactions
    /// arrive, change, get previews and reactions and lose them, while
    /// pictures come late and the window changes width. After each of these
    /// has had a moment, no part of a message may be higher than what is in
    /// it. With `KUBECORD_AUDIT_BUSY` every frame takes that many ms.
    pub(crate) fn row_heights(self: &Rc<Self>, store: &kc_state::Store) {
        PROFILE.store(2, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kubecord-audit-{}", std::process::id()));
        let pictures = make_pictures(&dir, 12);
        crate::images::set_delivery_delay(Some(image_delay));
        store.apply(
            "CHANNEL_CREATE",
            &json!({"id": CHANNEL.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}),
        );
        self.with_session_mut(|session| session.fetched.insert(Snowflake::new(CHANNEL)));
        let now = ((std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64))
            - 1_420_070_400_000)
            << 22;
        let id_of = |index: u64| now - (index + 1) * (60_000u64 << 22);
        const BLOB: &str = "<:blob:123456789012345678>";
        let make = |n: u64, id: u64| {
            let mut value = varied(n, id, &pictures, None);
            let words = "some words that go on for a while and wrap over several lines ";
            match n % 7 {
                0 => value["content"] = json!(format!("{} {BLOB} {}", words.repeat(3), words.repeat(4))),
                1 => value["content"] = json!(format!("{BLOB} {}\nand a line\nand 🎉 another {}", words, words.repeat(3))),
                2 => value["content"] = json!(format!("{BLOB}{BLOB}")),
                3 => announcement(&mut value, 0, id, &pictures),
                _ => {}
            }
            value["reactions"] = json!([{"emoji": {"name": "✨"}, "count": 2, "me": false}, {"emoji": {"name": "👍"}, "count": 5, "me": true}]);
            value
        };
        let first: Vec<kc_state::Message> = (0..24).rev().filter_map(|n| parse(&make(n, id_of(n)))).collect();
        store.load_history(Snowflake::new(CHANNEL), first);
        if let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(CHANNEL)).cloned()) {
            self.open_channel(channel);
        }
        if let Some(busy) = std::env::var("KUBECORD_AUDIT_BUSY").ok().and_then(|ms| ms.parse().ok()) {
            self.window.add_tick_callback(move |window, _| {
                window.queue_draw();
                std::thread::sleep(Duration::from_millis(busy));
                glib::ControlFlow::Continue
            });
        }
        // KUBECORD_AUDIT_STARVED: nothing that waits for a free moment gets
        // one, as where frames follow each other without a pause.
        if std::env::var_os("KUBECORD_AUDIT_STARVED").is_some_and(|on| !on.is_empty()) {
            glib::idle_add_local_full(glib::Priority::from(gtk::gdk::PRIORITY_REDRAW as i32 + 1), || {
                std::thread::sleep(Duration::from_millis(1));
                glib::ControlFlow::Continue
            });
        }
        let live: Vec<(u64, Value)> = (30..37).map(|n| (n, make(n, now + ((n - 29) << 22)))).collect();
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let faults = Cell::new(0);
            let settle = |what: String| {
                let (app, faults) = (app.clone(), &faults);
                async move {
                    crate::steady::wait(900).await;
                    let blank = || {
                        let rows: Vec<(Snowflake, gtk::ListBoxRow)> = app.chat.borrow().rows.iter().map(|entry| (entry.id, entry.row.clone())).collect();
                        rows.into_iter().map(|(id, row)| {
                            let mut found = Vec::new();
                            too_high(row.upcast_ref(), &mut found);
                            (id, found)
                        }).filter(|(_, found)| !found.is_empty()).collect::<Vec<_>>()
                    };
                    // A busy computer is still at it. Only never is a fault.
                    crate::steady::until(|| blank().is_empty()).await;
                    for (id, found) in blank() {
                        for (part, spare) in found {
                            faults.set(faults.get() + 1);
                            eprintln!("row-heights: FAULT {what}: message {id}, {part}: {spare} px too high");
                        }
                    }
                }
            };
            settle("opened".to_owned()).await;
            for (n, value) in &live {
                let id = value["id"].clone();
                let channel = CHANNEL.to_string();
                let react = |name: &str, user: &str| json!({"channel_id": channel, "message_id": id, "user_id": user, "emoji": {"name": name}});
                let mut bare = value.clone();
                bare["embeds"] = json!([]);
                bare["reactions"] = json!([]);
                store.apply("MESSAGE_CREATE", &bare);
                store.apply("MESSAGE_REACTION_ADD", &react("🎉", "2"));
                settle(format!("{n} arrived, reacted to")).await;
                store.apply("MESSAGE_UPDATE", &json!({"id": id, "channel_id": channel, "embeds": value["embeds"]}));
                crate::steady::wait(60).await;
                store.apply("MESSAGE_REACTION_ADD", &react("👍", "3"));
                settle(format!("{n} got its previews")).await;
                store.apply("MESSAGE_UPDATE", &json!({"id": id, "channel_id": channel, "embeds": []}));
                store.apply("MESSAGE_REACTION_REMOVE", &react("🎉", "2"));
                settle(format!("{n} lost its previews and a reaction")).await;
            }
            for width in [700, 1100, 820, 1300] {
                app.window.set_default_size(width, 800);
                settle(format!("{width} px wide")).await;
            }
            // The chat alone changes width: another panel opens and closes, or
            // the window is maximized (its own size then stays as it was).
            for less in [420, 0, 250, 500, 0] {
                app.messages_scroll.set_margin_end(less);
                settle(format!("{less} px taken from the chat")).await;
            }
            for wide in [true, false] {
                if wide { app.window.maximize() } else { app.window.unmaximize() };
                settle(format!("maximized {wide}")).await;
            }
            eprintln!("row-heights: {}", if faults.get() == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults.get() != 0));
        });
    }
}

impl AppState {
    /// Times building a row of each kind of message, cold then warm, and
    /// prints them (`KUBECORD_AUDIT_COLD`): what a first one of a kind
    /// costs the frame that builds it.
    pub(crate) fn audit_cold(self: &Rc<Self>, store: &kc_state::Store, pictures: &[(String, u32, u32)]) {
        let samples = cold_samples(pictures);
        let messages: Vec<(&str, kc_state::Message)> =
            samples.iter().filter_map(|(name, value)| Some((*name, parse(value)?))).collect();
        eprintln!("cold: {} of {} samples parsed", messages.len(), samples.len());
        for round in ["cold", "warm"] {
            for (name, message) in &messages {
                let started = Instant::now();
                let entry = store.read(|state| self.build_entry(message, None, state));
                let built = started.elapsed().as_secs_f64() * 1000.0;
                // And what styling and laying it out costs.
                let list = crate::chat::new_message_list();
                list.append(&entry.row);
                let started = Instant::now();
                let _ = list.measure(gtk::Orientation::Vertical, 600);
                let measured = started.elapsed().as_secs_f64() * 1000.0;
                eprintln!("cold: {round} {name:>18}: build {built:6.2} ms, measure {measured:6.2} ms");
            }
        }
        std::process::exit(0);
    }

    /// `long-lists`: 200 DMs and 200 friends. Prints how many rows each list
    /// starts with, that scrolling brings in the rest in order, and that one
    /// friend's change touches only their row. FAULT where it does not.
    pub(crate) fn long_lists(self: &Rc<Self>, store: &kc_state::Store) {
        const MANY: u64 = 200;
        for index in 0..MANY {
            let user = json!({"id": (90_000 + index).to_string(), "username": format!("friend{index:03}")});
            store.apply(
                "CHANNEL_CREATE",
                &json!({"id": (CHANNEL + index).to_string(), "type": 1,
                    "last_message_id": (9_000_000_000 - index).to_string(), "recipients": [user]}),
            );
            store.apply("RELATIONSHIP_ADD", &json!({"id": (90_000 + index).to_string(), "type": 1, "user": user}));
        }
        self.with_session_mut(|session| session.friends_tab = crate::session::FriendsTab::All);
        self.open_home();
        self.render_friends();
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            let fault = |bad: bool| if bad { "FAULT " } else { "" };
            wait(2500).await;
            for name in ["DMs", "friends"] {
                let rows = |app: &Rc<Self>| match name {
                    "DMs" => app.dms_in_order().iter().map(|id| id.get()).collect::<Vec<_>>(),
                    _ => crate::friends::shown_friends(),
                };
                let list: &gtk::Widget = if name == "DMs" { app.channel_box.upcast_ref() } else { app.friends_box.upcast_ref() };
                let Some(scroll) = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else {
                    continue;
                };
                let start = rows(&app).len();
                eprintln!("demo: {}{name}: {start} rows at the start", fault(start as u64 >= MANY || start == 0));
                let adjustment = scroll.vadjustment();
                for _ in 0..30 {
                    adjustment.set_value(adjustment.upper());
                    wait(120).await;
                }
                let all = rows(&app);
                // The demo has a DM or two and friends of its own.
                let first = if name == "DMs" { CHANNEL } else { 90_000 };
                let ours: Vec<u64> = all.iter().copied().filter(|id| (first..first + MANY).contains(id)).collect();
                let mut sorted = ours.clone();
                sorted.sort_unstable();
                sorted.dedup();
                eprintln!(
                    "demo: {}{name}: {} rows after scrolling down, in order: {}",
                    fault((ours.len() as u64) < MANY || sorted != ours),
                    all.len(),
                    sorted == ours
                );
            }
            let list = crate::friends::shown_rows();
            let started = Instant::now();
            store.apply(
                "RELATIONSHIP_UPDATE",
                &json!({"id": "90100", "type": 1, "user": {"id": "90100", "username": "friend100", "global_name": "friend100 renamed"}}),
            );
            app.render_friends();
            let took = started.elapsed();
            let after = crate::friends::shown_rows();
            let changed = list.iter().zip(&after).filter(|(before, after)| before != after).count();
            eprintln!("demo: {}one friend renamed: {changed} of {} rows redrawn in {took:.1?}", fault(changed > 1), after.len());
            eprintln!("demo: lists done");
        });
    }

    /// `KUBECORD_DEMO=dm-open`: opens DMs one after another from a list of
    /// 200, each with 60 messages of every kind already loaded, and prints
    /// how long each click held the window and the longest gap between
    /// frames while its messages came in.
    pub(crate) fn dm_open_timings(self: &Rc<Self>, store: &kc_state::Store) {
        const DMS: u64 = 200;
        const OPENED: u64 = 12;
        let dir = std::env::temp_dir().join(format!("kubecord-audit-{}", std::process::id()));
        let pictures = make_pictures(&dir, 12);
        let now = ((std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64))
            - 1_420_070_400_000)
            << 22;
        for dm in 0..DMS {
            let channel = CHANNEL + dm;
            store.apply(
                "CHANNEL_CREATE",
                &json!({"id": channel.to_string(), "type": 1,
                    "last_message_id": (now - (dm << 32)).to_string(),
                    "recipients": [{"id": (90_000 + dm).to_string(), "username": format!("friend{dm}")}]}),
            );
            if dm >= OPENED {
                continue;
            }
            let mut previous: Option<Value> = None;
            let mut messages: Vec<kc_state::Message> = Vec::new();
            for index in (0..60).rev() {
                let id = now - (index + 1) * (60_000u64 << 22) - dm;
                let mut value = varied(index, id, &pictures, previous.as_ref());
                if std::env::var_os("KUBECORD_AUDIT_EMBEDS").is_some() {
                    announcement(&mut value, index, id, &pictures);
                }
                value["channel_id"] = json!(channel.to_string());
                messages.extend(parse(&value));
                previous = Some(value);
            }
            store.load_history(Snowflake::new(channel), messages);
            self.with_session_mut(|session| session.fetched.insert(Snowflake::new(channel)));
        }
        self.open_home();
        let last_frame = Rc::new(Cell::new(None::<Instant>));
        let longest = Rc::new(Cell::new(Duration::ZERO));
        let frames = Rc::new(Cell::new(0u32));
        {
            let (last_frame, longest, frames) = (last_frame.clone(), longest.clone(), frames.clone());
            self.messages_scroll.root().inspect(|root| {
                root.add_tick_callback(move |_, _| {
                    let at = Instant::now();
                    if let Some(before) = last_frame.replace(Some(at)) {
                        longest.set(longest.get().max(at - before));
                    }
                    frames.set(frames.get() + 1);
                    glib::ControlFlow::Continue
                });
            });
        }
        let app = self.clone();
        let store = store.clone();
        let next = Cell::new(0u64);
        let clicks = RefCell::new(Vec::new());
        glib::timeout_add_local(Duration::from_millis(1200), move || {
            let index = next.get();
            next.set(index + 1);
            // The first ticks let the window and the list settle.
            if index < 3 {
                return glib::ControlFlow::Continue;
            }
            if index > 3 {
                let click: Duration = clicks.borrow().last().copied().unwrap_or_default();
                let rows = app.messages_shown();
                let view = app.messages_scroll.vadjustment();
                let open = Snowflake::new(CHANNEL + (index - 4) % OPENED);
                if app.highlighted_dms() != [open] {
                    eprintln!("dm-open: FAULT the highlight is on {:?}, not {open}", app.highlighted_dms());
                }
                let wanted: Vec<Snowflake> = store.read(|state| state.dm_channels().iter().map(|dm| dm.id).collect());
                // Only the first are in the list until it is scrolled.
                let shown = app.dms_in_order();
                if shown.is_empty() || !wanted.starts_with(&shown) {
                    eprintln!("dm-open: FAULT the list is out of order");
                }
                let below = view.upper() - view.page_size() - view.value();
                eprintln!(
                    "dm-open: click {:6.1} ms, longest frame gap {:6.1} ms, {} frames, the last {:.0} ms ago, {rows} rows, {below:.0} px from the bottom",
                    click.as_secs_f64() * 1000.0,
                    longest.get().as_secs_f64() * 1000.0,
                    frames.take(),
                    last_frame.get().map_or(0.0, |at| at.elapsed().as_secs_f64() * 1000.0)
                );
            }
            // Twice round: the second time each is met again.
            if index - 3 >= OPENED * 2 {
                let _ = std::fs::remove_dir_all(&dir);
                std::process::exit(0);
            }
            let id = Snowflake::new(CHANNEL + (index - 3) % OPENED);
            // Every other one has something new, so its row changes too.
            if index % 2 == 0 {
                let newest = store.read(|state| state.messages.get(&id).and_then(|buffer| buffer.messages().last().map(|m| m.id.get())));
                if let Some(newest) = newest {
                    let mut value = varied(1, newest + (1 << 22), &[], None);
                    value["channel_id"] = json!(id.to_string());
                    store.apply("MESSAGE_CREATE", &value);
                }
            }
            if let Some(channel) = store.read(|state| state.channels.get(&id).cloned()) {
                longest.set(Duration::ZERO);
                last_frame.set(Some(Instant::now()));
                let started = Instant::now();
                app.open_channel(channel);
                clicks.borrow_mut().push(started.elapsed());
            }
            glib::ControlFlow::Continue
        });
    }

    /// Runs the audit (see the module).
    pub(crate) fn scroll_audit(self: &Rc<Self>, store: &kc_state::Store) {
        let profile = match std::env::var("KUBECORD_AUDIT_PROFILE").as_deref() {
            Ok("fast") => 0,
            Ok("slow") => 1,
            _ => 2,
        };
        PROFILE.store(profile, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kubecord-audit-{}", std::process::id()));
        let pictures = Rc::new(make_pictures(&dir, 12));
        crate::images::set_delivery_delay(Some(image_delay));
        if std::env::var_os("KUBECORD_AUDIT_LOGGER").is_some_and(|on| !on.is_empty()) {
            crate::logger::audit_timings();
            std::process::exit(0);
        }
        if std::env::var_os("KUBECORD_AUDIT_COLD").is_some_and(|cold| !cold.is_empty()) {
            let app = self.clone();
            let store = store.clone();
            glib::timeout_add_local_once(Duration::from_millis(1500), move || app.audit_cold(&store, &pictures));
            return;
        }

        if times::wanted() {
            for id in 1..=4 {
                let url = kc_http::cdn::user_avatar(Snowflake::new(id), Some("demo"), 80);
                let url = crate::sharp::sharp(&url, 40);
                if let Some(texture) = times::face(id) {
                    self.images.show_at_once(&url, &texture);
                }
            }
        }

        // The DM, its newest 60 messages, older pages on request.
        store.apply(
            "CHANNEL_CREATE",
            &json!({"id": CHANNEL.to_string(), "type": 1, "recipients": [{"id": "2", "username": "ada"}]}),
        );
        let now = ((std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64))
            - 1_420_070_400_000)
            << 22;
        let step = 60_000u64 << 22;
        let id_of = |index: u64| now - (index + 1) * step;
        // As history (no notifications), the newest page.
        let mut previous: Option<Value> = None;
        let mut newest: Vec<kc_state::Message> = Vec::new();
        for index in (0..60).rev() {
            let value = varied(index, id_of(index), &pictures, previous.as_ref());
            newest.extend(parse(&value));
            previous = Some(value);
        }
        store.load_history(Snowflake::new(CHANNEL), newest);
        // Fetched already: opening it asks Discord for nothing (the demo
        // reaches no server, and a failed fetch would leave it loading).
        self.with_session_mut(|session| {
            session.fetched.insert(Snowflake::new(CHANNEL));
        });
        let served = Rc::new(Cell::new(0u32));
        {
            let (pictures, served) = (pictures.clone(), served.clone());
            let pages = if times::wanted() { times::pages() } else { PAGES };
            let began = Instant::now();
            crate::chat::set_history_source(Some(Rc::new(move |_channel, before: Snowflake, limit: u32| {
                let page = served.get();
                served.set(page + 1);
                eprintln!("scroll-audit: page {} asked for at {:.1} s", page + 1, began.elapsed().as_secs_f32());
                let count = if page + 1 >= pages { limit / 3 } else { limit };
                let mut values: Vec<Value> = Vec::new();
                let mut previous: Option<Value> = None;
                for k in (0..u64::from(count)).rev() {
                    let id = before.get() - (k + 1) * step;
                    let n = 1000 + u64::from(page) * 100 + k;
                    let value = varied(n, id, &pictures, previous.as_ref());
                    previous = Some(value.clone());
                    values.push(value);
                }
                let messages: Vec<kc_state::Message> = values.iter().filter_map(parse).collect();
                (messages, delays(u64::from(page) * 7 + 3).0)
            })));
        }
        let channel = store.read(|state| state.channels.get(&Snowflake::new(CHANNEL)).cloned());
        if let Some(channel) = channel {
            self.open_channel(channel);
        }

        let findings = Rc::new(RefCell::new(Findings::default()));
        // KUBECORD_AUDIT_BUSY: something always moves and every frame takes
        // this many ms, as on a computer that paints slowly.
        if let Some(busy) = std::env::var("KUBECORD_AUDIT_BUSY").ok().and_then(|ms| ms.parse().ok()) {
            self.window.add_tick_callback(move |window, _| {
                window.queue_draw();
                std::thread::sleep(Duration::from_millis(busy));
                glib::ControlFlow::Continue
            });
        }
        // Measure after every painted frame.
        let watch = {
            let (app, findings) = (self.clone(), findings.clone());
            move || app.audit_frame(&findings)
        };
        let app = self.clone();
        glib::spawn_future_local(async move {
            crate::steady::wait(1500).await;
            // On a busy PC the messages may not be there to scroll yet.
            let at = app.messages_scroll.vadjustment();
            crate::steady::until(|| at.upper() > at.page_size() + 1.0).await;
            if times::wanted() {
                app.time_frames();
                return;
            }
            if let Some(clock) = app.window.frame_clock() {
                if std::env::var_os("KC_TIMING").is_some() {
                    let mono = Rc::new(Cell::new(0i64));
                    {
                        let mono = mono.clone();
                        clock.connect_update(move |_| mono.set(glib::monotonic_time()));
                    }
                    let marks: Rc<RefCell<Vec<(&'static str, Instant)>>> = Rc::default();
                    let mark = |name: &'static str| {
                        let marks = marks.clone();
                        move |_: &gtk::gdk::FrameClock| marks.borrow_mut().push((name, Instant::now()))
                    };
                    clock.connect_before_paint(mark("before"));
                    clock.connect_update(mark("update"));
                    clock.connect_layout(mark("layout"));
                    clock.connect_paint(mark("paint"));
                    let ended = marks.clone();
                    clock.connect_after_paint(move |_| {
                        let mut marks = ended.borrow_mut();
                        if let (Some(first), Some(last)) = (marks.first(), marks.last())
                            && last.1.duration_since(first.1).as_secs_f64() > 0.004
                        {
                            let mut line = String::new();
                            for pair in marks.windows(2) {
                                line += &format!(" {}->{} {:.1}", pair[0].0, pair[1].0, pair[1].1.duration_since(pair[0].1).as_secs_f64() * 1000.0);
                            }
                            eprintln!("timing: frame{line} (update at {:.6})", mono.get() as f64 / 1e6);
                        }
                        marks.clear();
                    });
                }
                clock.connect_after_paint(move |_| watch());
            }
            let middle = std::env::var_os("KUBECORD_AUDIT_MIDDLE").is_some();
            if let Some(times) = std::env::var("KUBECORD_AUDIT_MIDDLE_SPEED").ok().and_then(|times| times.parse().ok()) {
                crate::autoscroll::set_speed(times);
            }
            if middle && !crate::autoscroll::drive(&app.messages_scroll, -330.0) {
                findings.borrow_mut().faults.push("the middle click started nothing".to_owned());
            }
            // Spin the wheel up: steps 45 ms apart in bursts, pausing now
            // and then, as a person does.
            let tick = Rc::new(Cell::new(0u64));
            let app2 = app.clone();
            let moved = Cell::new((Instant::now(), 0.0, 0.0, 0));
            glib::timeout_add_local(Duration::from_millis(45), move || {
                let n = tick.get();
                tick.set(n + 1);
                let app = &app2;
                let done = app
                    .with_session(|session| {
                        session.history.get(&Snowflake::new(CHANNEL)).is_some_and(|history| history.reached_top && !history.loading)
                    })
                    .unwrap_or(false)
                    && app.messages_scroll.vadjustment().value() <= 0.5;
                let at = app.messages_scroll.vadjustment();
                let (last, ..) = moved.get();
                let now = (at.value(), at.upper(), app.messages_shown());
                if (moved.get().1, moved.get().2, moved.get().3) != now {
                    moved.set((Instant::now(), now.0, now.1, now.2));
                }
                // KUBECORD_AUDIT_LEFT: the window is left on the way.
                if n == 60 && std::env::var_os("KUBECORD_AUDIT_LEFT").is_some() {
                    crate::autoscroll::window_left();
                }
                // The window left is where this ends for a person too, who
                // then clicks again. Nothing else may end it.
                if middle && !done && crate::autoscroll::travelled(&app.messages_scroll).is_none() {
                    match crate::autoscroll::why_ended() {
                        Some(why) if why != crate::autoscroll::LEFT => findings.borrow_mut().faults.push(format!("the scrolling ended: {why}")),
                        why => {
                            eprintln!("scroll-audit: clicked again: {}", why.unwrap_or("it had not started"));
                            let mut seen = findings.borrow_mut();
                            (seen.last, seen.followed) = (None, None);
                            drop(seen);
                            crate::autoscroll::drive(&app.messages_scroll, -330.0);
                        }
                    }
                }
                if done || last.elapsed() > LIMIT {
                    let app = app.clone();
                    let findings = findings.clone();
                    // Let the last loads and images settle, then report.
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || app.audit_report(&findings, done));
                    return glib::ControlFlow::Break;
                }
                if flicks() {
                    // Before the one before has come to rest, and after.
                    if n % 40 == 0 || n % 40 == 12 {
                        // Real fingers are seen by the chat, too.
                        app.chat.borrow_mut().scrolled_up = Some(Instant::now());
                        FLICKED.set(true);
                        crate::fling_audit::flick(&app.messages_scroll, -FLICK);
                    }
                    return glib::ControlFlow::Continue;
                }
                // 14 steps on, 4 off.
                if !middle && n % 18 < 14 {
                    crate::smooth_scroll::glide_by(&app.messages_scroll, -1.5);
                }
                glib::ControlFlow::Continue
            });
        });
    }

    /// Checks one painted frame.
    fn audit_frame(&self, findings: &Rc<RefCell<Findings>>) {
        let mut seen = findings.borrow_mut();
        seen.frames += 1;
        // KC_AUDIT_STALL: hold the window once, to see the hitch record.
        if seen.frames == 600 && std::env::var_os("KC_AUDIT_STALL").is_some() {
            crate::stalls::mark("the audit holds the window on purpose", None);
            std::thread::sleep(Duration::from_millis(60));
        }
        let adjustment = self.messages_scroll.vadjustment();
        let value = adjustment.value();
        // By middle click there is always more to go: far above, less what
        // was scrolled so far. Another message is followed every so often.
        let glide = crate::smooth_scroll::glide_state(&self.messages_scroll).or_else(|| {
            let travelled = crate::autoscroll::travelled(&self.messages_scroll)?;
            Some((value - 1_000_000.0 - travelled, u64::from(seen.frames / 100)))
        });
        let left = glide.map_or(0.0, |(target, _)| target - value);
        let generation = glide.map_or(0, |(_, generation)| generation);
        if glide.is_some() {
            seen.gliding_frames += 1;
        }
        let rows = self.chat.borrow().rows.len();
        let now = Instant::now();
        // By the frame clock, which GTK moves a flick by: after a slow frame
        // the next goes further than the time between their paints says.
        let frame_time = self.messages_scroll.frame_clock().map_or(0, |clock| clock.frame_time());
        let since = seen.frame_time.replace(frame_time).map_or(0.0, |before| (frame_time - before) as f64 / 1e6);
        let before_that = seen.frame_took.replace(since).unwrap_or(0.0);
        LAST_FRAME.set(before_that);
        if let Some(before) = seen.painted_at.replace(now)
            && glide.is_some()
        {
            let wait = now.duration_since(before).as_secs_f64() * 1000.0;
            if wait > 10.0 && std::env::var_os("KC_TIMING").is_some() {
                eprintln!("timing: GAP {wait:.1} ms before frame {} ({rows} rows)", seen.frames);
            }
            seen.waits.push((wait, rows));
            seen.waits.sort_by(|a, b| b.0.total_cmp(&a.0));
            seen.waits.truncate(12);
        }
        if rows > seen.rows && seen.rows > 0 {
            seen.loads += 1;
        }
        seen.rows = rows;

        // The content is drawn where the scroll value says.
        if !crate::scroll_anchor::placed(&self.messages_scroll) {
            let fault = format!("frame {}: the list was painted placed for another scroll value (value {value:.0})", seen.frames);
            seen.faults.push(fault);
        }

        // A message in view keeps the height it was first painted with:
        // one changing pushes everything under it. (Out of view they may,
        // as the first message does when older ones go in above it; the
        // view is held through that.)
        {
            let page = adjustment.page_size();
            let chat = self.chat.borrow();
            let mut changed = Vec::new();
            for entry in &chat.rows {
                let height = entry.row.height();
                if height <= 0 || !entry.row.is_mapped() {
                    continue;
                }
                // By message, not by the row's address: a new row may get
                // that of one just freed.
                if let Some(before) = seen.heights.insert(entry.id, height)
                    && before != height
                    && let Some(bounds) = entry.row.compute_bounds(&self.messages_scroll)
                {
                    let top = f64::from(bounds.y());
                    let in_view = top < page && top + f64::from(before.max(height)) > 0.0;
                    changed.push((entry.id, before, height, top, in_view));
                }
            }
            drop(chat);
            for (id, before, height, top, in_view) in changed {
                if in_view {
                    let fault = format!(
                        "frame {}: message {id} in view (at {top:.0}) went from {before} to {height} px high",
                        seen.frames
                    );
                    seen.faults.push(fault);
                } else {
                    seen.resized_out_of_view += 1;
                }
            }
        }

        // The newest messages' list sits right under the pages of older
        // ones: nothing else (a spinner, say) comes between or pushes it.
        if let Some(list) = self.messages_list.compute_bounds(&self.messages_column)
            && let Some(history) = self.messages_history.compute_bounds(&self.messages_column)
            && adjustment.upper() > adjustment.page_size() + 1.0
        {
            let gap = f64::from(list.y()) - f64::from(history.y() + history.height());
            if gap.abs() > TOLERANCE {
                let fault = format!("frame {}: {gap:.1} px between the older pages and the newest list", seen.frames);
                seen.faults.push(fault);
            }
            // And the older pages right under the spacer that takes up the
            // room a short conversation leaves, or under what says that the
            // channel starts here.
            let start = Some(self.channel_start.root.clone().upcast::<gtk::Widget>()).filter(|start| start.is_visible());
            if let Some(spacer) = start.or_else(|| self.messages_column.first_child())
                && let Some(spacer) = spacer.compute_bounds(&self.messages_column)
            {
                let gap = f64::from(history.y()) - f64::from(spacer.y() + spacer.height());
                // The start's margin below it is not in its bounds.
                let gap = gap - if self.channel_start.root.is_visible() { f64::from(self.channel_start.root.margin_bottom()).max(8.0) } else { 0.0 };
                if gap.abs() > TOLERANCE {
                    let fault = format!("frame {}: {gap:.1} px above the older pages", seen.frames);
                    seen.faults.push(fault);
                }
            }
        }

        // The followed message: where it is on screen.
        // From where GTK really put it in the window, not from the scroll
        // value: the value can be right while the list is still placed for
        // the old one.
        let place = |row: &gtk::ListBoxRow| {
            row.compute_bounds(&self.messages_scroll).map(|bounds| f64::from(bounds.y()))
        };
        let current = seen
            .followed
            .as_ref()
            .and_then(|(row, _, _)| row.upgrade())
            .filter(|row| row.parent().is_some());
        if flicks()
            && let Some(row) = &current
            && let Some(screen) = place(row).filter(|top| *top < adjustment.page_size())
        {
            if std::env::var_os("KC_TIMING").is_some() {
                eprintln!(
                    "timing: frame {} at {screen:.1}, value {value:.1} of {:.1}, page {:.0}, rows {rows}, {:.0} ms, {:?}, at the bottom {}",
                    seen.frames,
                    adjustment.upper(),
                    adjustment.page_size(),
                    since * 1000.0,
                    self.chat.borrow().keeper.borrow().anchor().map(|anchor| anchor.offset),
                    self.chat.borrow().at_bottom,
                );
            }
            if let Some((last_screen, _)) = seen.last {
                let moved = screen - last_screen;
                let first = if FLICKED.get() && moved > TOLERANCE {
                    FLICKED.set(false);
                    LAST_FRAME.get()
                } else {
                    0.0
                };
                let most = FLICK * (since + first).min(1.0) * 1.5 + 40.0;
                if moved < -TOLERANCE || moved > most {
                    let fault = format!(
                        "frame {}: the followed message moved {moved:.1} px down in {:.0} ms (value {value:.0}, rows {rows}, loads {})",
                        seen.frames,
                        since * 1000.0,
                        seen.loads
                    );
                    seen.faults.push(fault);
                }
            }
            seen.last = Some((screen, 0.0));
            return;
        }
        let current = current.filter(|_| !flicks());
        let followed_generation = seen.followed.as_ref().map(|(_, _, generation)| *generation);
        match current {
            Some(row) if followed_generation == Some(generation) => {
                if let Some(screen) = place(&row) {
                    let expected = seen.followed.as_ref().map_or(0.0, |(_, end, _)| *end);
                    // Where it ends up when the glide arrives.
                    let end = screen - left;
                    if (end - expected).abs() > TOLERANCE {
                        let fault = format!(
                            "frame {}: the followed message is {:.1} px from where it belongs (value {value:.0}, upper {:.0}, rows {rows}, loads {})",
                            seen.frames,
                            end - expected,
                            adjustment.upper(),
                            seen.loads
                        );
                        seen.faults.push(fault);
                        // Follow on from here, so one fault is one report.
                        if let Some(followed) = seen.followed.as_mut() {
                            followed.1 = end;
                        }
                    }
                    // Smooth: moving toward its end every frame while the
                    // glide has a way to go, never back.
                    if let Some((last_screen, last_left)) = seen.last
                        && last_left.abs() > 2.0
                    {
                        let moved = screen - last_screen;
                        let toward = -last_left.signum();
                        if moved * toward < -TOLERANCE {
                            let fault = format!("frame {}: the glide went backwards {moved:.1} px", seen.frames);
                            seen.faults.push(fault);
                        } else if moved.abs() < 0.05 && (last_left - left).abs() >= 1.5 && glide.is_some() {
                            let fault = format!("frame {}: the glide stalled with {left:.0} px to go", seen.frames);
                            seen.faults.push(fault);
                        }
                    }
                    if glide.is_none()
                        && let Some((_, last_left)) = seen.last
                        && last_left.abs() > 3.0
                        // Not a middle click's, which has no end: why it
                        // ended is looked at where it is clicked again.
                        && std::env::var_os("KUBECORD_AUDIT_MIDDLE").is_none()
                    {
                        let fault = format!("frame {}: the glide stopped with {last_left:.0} px to go", seen.frames);
                        seen.faults.push(fault);
                    }
                    seen.last = Some((screen, left));
                    return;
                }
                seen.followed = None;
            }
            _ => {}
        }
        // Follow the message in the middle of the view from here.
        let middle = value + adjustment.page_size() / 2.0;
        let chat = self.chat.borrow();
        let row = chat.rows.iter().find_map(|entry| {
            let bounds = entry.row.compute_bounds(&self.messages_column)?;
            let top = f64::from(bounds.y());
            (top <= middle && top + f64::from(bounds.height()) > middle).then(|| entry.row.clone())
        });
        drop(chat);
        if let Some(row) = row
            && let Some(screen) = place(&row)
        {
            seen.followed = Some((row.downgrade(), screen - left, generation));
            seen.last = Some((screen, left));
        }
    }

    fn audit_report(&self, findings: &Rc<RefCell<Findings>>, reached_top: bool) {
        let seen = findings.borrow();
        let profile = ["fast", "slow", "mixed"][PROFILE.load(Ordering::Relaxed).min(2) as usize];
        for fault in seen.faults.iter().take(25) {
            eprintln!("scroll-audit: FAULT {fault}");
        }
        let mut problems = seen.faults.len();
        if !reached_top {
            eprintln!("scroll-audit: FAULT stuck before the start of the conversation: nothing moved for {}s", LIMIT.as_secs());
            problems += 1;
        }
        if seen.loads < PAGES / 2 {
            eprintln!("scroll-audit: FAULT only {} pages loaded", seen.loads);
            problems += 1;
        }
        eprintln!(
            "scroll-audit: profile {profile}: {} frames ({} gliding), {} loads, {} rows, {} resized out of view, {} faults",
            seen.frames, seen.gliding_frames, seen.loads, seen.rows, seen.resized_out_of_view, problems
        );
        let waits: Vec<String> = seen.waits.iter().map(|(wait, rows)| format!("{wait:.0} ms ({rows} rows)")).collect();
        eprintln!("scroll-audit: longest waits between frames: {}", waits.join(", "));
        eprintln!("scroll-audit: {}", if problems == 0 { "PASS" } else { "FAIL" });
        std::process::exit(if problems == 0 { 0 } else { 1 });
    }
}
