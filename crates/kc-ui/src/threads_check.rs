//! `KUBECORD_DEMO=threads-check`: uses the forum and thread screens as a
//! person would, against a pretend Discord on this machine, and says
//! `threads: FAULT` for what does not happen.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::{Value, json};

use kc_core::Snowflake;
use kc_state::Store;

use crate::shell::AppState;

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// Starts the pretend Discord. Its address, and what it was asked:
/// `METHOD /path` with the body.
fn pretend_discord() -> std::io::Result<(String, Asked)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}/api/v9", listener.local_addr()?);
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Ok(mut out) = stream.try_clone() else { return };
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut length = 0;
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                            break;
                        }
                        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0; length];
                    if reader.read_exact(&mut body).is_err() {
                        return;
                    }
                    let mut parts = line.split_whitespace();
                    let what = format!("{} {}", parts.next().unwrap_or_default(), parts.next().unwrap_or_default().replacen("/api/v9", "", 1));
                    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let reply = answer(&what, &body).to_string();
                    if let Ok(mut seen) = seen.lock() {
                        seen.push((what, body));
                    }
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n", reply.len());
                    if out.write_all(head.as_bytes()).and_then(|()| out.write_all(reply.as_bytes())).is_err() {
                        return;
                    }
                }
            });
        }
    });
    Ok((address, asked))
}

fn old_post(id: &str, name: &str) -> Value {
    json!({"id": id, "type": 11, "guild_id": "500", "parent_id": "640", "name": name, "owner_id": "3", "message_count": 2,
        "thread_metadata": {"archived": true, "locked": false}})
}

fn answer(what: &str, body: &Value) -> Value {
    let page = |threads: Value, more: bool| json!({"threads": threads, "members": [], "has_more": more, "first_messages": []});
    if what.starts_with("GET /channels/640/threads/search?archived=true") {
        return if what.contains("offset=0") {
            page(json!([old_post("9001", "Closed long ago")]), true)
        } else {
            page(json!([old_post("9000", "Closed before that")]), false)
        };
    }
    if what.starts_with("GET /channels/640/threads/search?name=") {
        return page(json!([old_post("9000", "Closed before that")]), false);
    }
    if what.contains("/threads/search") {
        return page(json!([]), false);
    }
    if what.starts_with("POST /channels/640/threads") {
        return json!({"id": "9002", "type": 11, "guild_id": "500", "parent_id": "640", "name": body["name"], "owner_id": "1", "member": {},
            "applied_tags": body["applied_tags"], "thread_metadata": {"archived": false}});
    }
    if what.starts_with("POST") && what.ends_with("/threads") {
        let id = what.split('/').nth(4).unwrap_or("9003");
        return json!({"id": id, "type": 11, "guild_id": "500", "parent_id": "601", "name": body["name"], "owner_id": "1", "member": {},
            "thread_metadata": {"archived": false}});
    }
    if let Some(id) = what.strip_prefix("PATCH /channels/") {
        let mut thread = old_post(id, "A post of mine");
        thread["thread_metadata"]["archived"] = body["archived"].clone();
        return thread;
    }
    if what.starts_with("GET") && what.contains("/messages") {
        return json!([]);
    }
    json!({})
}

/// Every widget of a kind under `root`, in order.
fn all<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    let mut found = Vec::new();
    let mut child = root.as_ref().first_child();
    while let Some(widget) = child {
        found.extend(widget.downcast_ref::<T>().cloned());
        found.extend(all::<T>(&widget));
        child = widget.next_sibling();
    }
    found
}

fn says(root: &impl IsA<gtk::Widget>, text: &str) -> bool {
    all::<gtk::Label>(root).iter().any(|label| label.is_mapped() && label.text() == text)
}

fn click(root: &impl IsA<gtk::Widget>, text: &str) -> bool {
    let button = all::<gtk::Button>(root).into_iter().find(|button| button.is_mapped() && (button.label().as_deref() == Some(text) || says(button, text)));
    if let Some(button) = &button {
        button.emit_clicked();
    }
    button.is_some()
}

impl AppState {
    pub(crate) fn check_threads(self: &Rc<Self>, store: &Store, forum: Snowflake, general: Snowflake) {
        let Ok((address, asked)) = pretend_discord() else {
            eprintln!("threads: FAULT no pretend Discord");
            return;
        };
        self.with_session_mut(|session| session.http = kc_http::HttpClient::with_base(kc_core::Token::new("demo".to_owned()), address));
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            let faults = Cell::new(0);
            async fn expect(faults: &Cell<u32>, what: &str, holds: impl Fn() -> bool) {
                for _ in 0..50 {
                    if holds() {
                        eprintln!("threads: {what}");
                        return;
                    }
                    glib::timeout_future(Duration::from_millis(100)).await;
                }
                eprintln!("threads: FAULT not so: {what}");
                faults.set(faults.get() + 1);
            }
            let channel = |id: Snowflake| store.read(|state| state.channels.get(&id).cloned()).expect("a channel of the demo");
            let sent = |what: &str| asked.lock().ok().and_then(|asked| asked.iter().rev().find(|(asked, _)| asked.starts_with(what)).map(|(_, body)| body.clone()));
            let open = || app.with_session(|session| session.selected_channel).flatten();
            let page = || app.message_stack.child_by_name("posts").expect("the forum's page");

            app.open_channel(channel(forum));
            expect(&faults, "the closed posts come after the open ones, page by page", || {
                says(&page(), "Closed long ago") && says(&page(), "Closed before that") && says(&page(), "Older Posts")
            }).await;
            expect(&faults, "a page is asked for once", || {
                asked.lock().is_ok_and(|asked| asked.iter().filter(|(what, _)| what.contains("archived=true")).count() == 2)
            }).await;
            expect(&faults, "the forum is read", || !store.read(|state| state.unread(forum))).await;

            let search = all::<gtk::SearchEntry>(&page()).remove(0);
            search.set_text("before");
            expect(&faults, "a search shows what it found, and only that", || {
                sent("GET /channels/640/threads/search?name=before").is_some() && says(&page(), "Closed before that") && !says(&page(), "Sound crackles after suspend")
            }).await;
            search.set_text("");
            expect(&faults, "without it all are back", || says(&page(), "Sound crackles after suspend")).await;
            let solved = all::<gtk::ToggleButton>(&page()).into_iter().find(|tag| says(tag, "Solved")).expect("a tag");
            solved.set_active(true);
            expect(&faults, "a tag leaves its posts", || says(&page(), "Which font is that?") && !says(&page(), "Sound crackles after suspend")).await;
            solved.set_active(false);

            expect(&faults, "New Post opens its dialog", || app.window.visible_dialog().is_some() || (click(&page(), "New Post") && false)).await;
            let write = |title: &str, text: &str| {
                let Some(dialog) = app.window.visible_dialog() else { return };
                all::<gtk::Entry>(&dialog)[0].set_text(title);
                all::<gtk::TextView>(&dialog)[0].buffer().set_text(text);
            };
            write("A post of mine", "What it is about :smile:");
            let post_button = |dialog: &adw::Dialog| all::<gtk::Button>(dialog).into_iter().find(|button| button.label().as_deref() == Some("Post"));
            expect(&faults, "without its tag it cannot be posted", || {
                app.window.visible_dialog().as_ref().and_then(post_button).is_some_and(|button| !button.is_sensitive())
            }).await;
            if let Some(dialog) = app.window.visible_dialog() {
                dialog.close();
            }
            expect(&faults, "closed", || app.window.visible_dialog().is_none()).await;
            app.new_post_dialog(forum);
            expect(&faults, "what was typed is still there", || {
                app.window.visible_dialog().is_some_and(|dialog| all::<gtk::Entry>(&dialog)[0].text() == "A post of mine")
            }).await;
            if let Some(dialog) = app.window.visible_dialog() {
                all::<gtk::ToggleButton>(&dialog)[1].set_active(true);
            }
            expect(&faults, "with a tag it can be posted", || app.window.visible_dialog().is_some_and(|dialog| click(&dialog, "Post"))).await;
            let post = Snowflake::new(9002);
            expect(&faults, "the post is made as written, and opens", || {
                open() == Some(post)
                    && sent("POST /channels/640/threads?use_nested_fields=true")
                        .is_some_and(|body| body["name"] == "A post of mine" && body["applied_tags"] == json!(["2"]) && body["message"]["content"] == "What it is about \u{1F604}")
            }).await;
            expect(&faults, "its dialog is gone", || app.window.visible_dialog().is_none()).await;

            app.threads_button_clicked();
            glib::timeout_future(Duration::from_millis(300)).await;
            expect(&faults, "its menu has Close Post, which closes it", || {
                all::<gtk::Popover>(&app.threads_button).iter().any(|menu| click(menu, "Close Post")) || store.read(|state| state.channels.get(&post).is_some_and(kc_state::Channel::is_archived))
            }).await;
            expect(&faults, "the message box says that it is closed", || {
                sent("PATCH /channels/9002").is_some_and(|body| body == json!({"archived": true}))
                    && app.blocked_label.is_visible()
                    && app.blocked_label.text().contains("closed")
            }).await;

            app.open_channel(channel(general));
            let message = store.read(|state| state.messages[&general].messages()[0].id);
            app.new_thread_dialog(general, Some(crate::new_thread::ThreadDraft { name: "From a message".to_owned(), from: Some(message), ..Default::default() }));
            expect(&faults, "a thread can be started from a message without a word", || {
                app.window.visible_dialog().is_some_and(|dialog| click(&dialog, "Create Thread")) || open() == Some(message)
            }).await;
            expect(&faults, "it opens, and is listed", || open() == Some(message) && says(&app.channel_box, "From a message")).await;
            app.open_channel(channel(general));
            app.show_threads(general);
            expect(&faults, "the channel's threads are listed", || {
                app.window.visible_dialog().is_some_and(|dialog| says(&dialog, "From a message") && says(&dialog, "Surprise for Grace"))
            }).await;
            expect(&faults, "a click opens one", || {
                app.window.visible_dialog().is_some_and(|dialog| click(&dialog, "From a message") && false) || (open() == Some(message) && app.window.visible_dialog().is_none())
            }).await;
            if faults.get() > 0 {
                let asked = asked.lock().map(|asked| asked.iter().map(|(what, _)| what.clone()).collect::<Vec<_>>());
                eprintln!("threads: asked {asked:#?}");
            }
            eprintln!("threads: done, {} faults", faults.get());
            app.window.close();
            std::process::exit(i32::from(faults.get() > 0));
        });
    }
}
