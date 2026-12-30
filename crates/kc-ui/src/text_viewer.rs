//! Text files sent in a chat, read in the window: whole, coloured by their
//! language, or as formatted Markdown (`text_pieces.rs` makes both).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gtk::prelude::*;
use gtk::{gdk, glib, pango};
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_state::{Attachment, Store};

use crate::shell::AppState;
use crate::text_pieces::{self as pieces, Look, Piece};
use crate::widgets::{empty_state, first_icon, icon_button};

/// An open viewer.
struct Viewer {
    app: std::rc::Weak<AppState>,
    dialog: adw::Dialog,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    name: String,
    /// What the file says, once it is here.
    text: RefCell<Option<Arc<str>>>,
    /// The formatted page is filled when it is first looked at, as the plain.
    filled: [Cell<bool>; 2],
    dark: bool,
    link_color: gdk::RGBA,
    /// How far each list and quote is moved in: as wide as a bullet, so that
    /// a wrapped line goes on below the words of the first.
    step: Cell<i32>,
}

/// The address in the name of a link's tag (see [`Viewer::tag`]).
fn address(name: &str) -> Option<String> {
    Some(name.strip_prefix("link ")?.split_once(' ')?.1.to_owned())
}

const PAGES: [&str; 2] = ["source", "formatted"];

const EDGE: i32 = 18;

impl AppState {
    /// Markdown as the viewer shows it, for as long as `dialog` is open.
    pub(crate) fn formatted_text(self: &Rc<Self>, dialog: &adw::Dialog, text: &str) -> gtk::Stack {
        let viewer = Rc::new(Viewer {
            app: Rc::downgrade(self),
            dialog: dialog.clone(),
            title: adw::WindowTitle::new("", ""),
            stack: gtk::Stack::new(),
            name: String::new(),
            text: RefCell::new(Some(text.into())),
            filled: Default::default(),
            dark: adw::StyleManager::default().is_dark(),
            link_color: crate::chat_select::accent().with_alpha(1.0),
            step: Cell::new(26),
        });
        viewer.show(1);
        let stack = viewer.stack.clone();
        let kept = RefCell::new(Some(viewer));
        dialog.connect_closed(move |_| _ = kept.take());
        stack
    }

    /// Opens `file` to be read.
    pub(crate) fn open_text_file(self: &Rc<Self>, file: &Attachment) {
        let url = if file.url.is_empty() { file.proxy_url.clone() } else { file.url.clone() };
        let dialog = adw::Dialog::new();
        dialog.set_title(&file.filename);
        dialog.set_content_width(960);
        dialog.set_content_height(820);
        let title = adw::WindowTitle::new(&file.filename, &crate::markdown::format_size(file.size));
        let header = adw::HeaderBar::new();
        title.set_margin_top(4);
        title.set_margin_bottom(4);
        header.set_title_widget(Some(&title));
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let loading = crate::widgets::loader(40);
        loading.set_valign(gtk::Align::Center);
        stack.add_named(&loading, Some("loading"));

        let viewer = Rc::new(Viewer {
            app: Rc::downgrade(self),
            dialog: dialog.clone(),
            title,
            stack: stack.clone(),
            name: file.filename.clone(),
            text: RefCell::default(),
            filled: Default::default(),
            dark: adw::StyleManager::default().is_dark(),
            link_color: crate::chat_select::accent().with_alpha(1.0),
            step: Cell::new(26),
        });

        // As it is, or formatted; only where it may be Markdown.
        let switch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switch.add_css_class("linked");
        switch.set_sensitive(false);
        let formatted = pieces::is_markdown(&file.filename);
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (page, text, hint) in [(1, "Formatted", "Show it as Markdown"), (0, "Source", "Show it as it is written")] {
            let button = gtk::ToggleButton::with_label(text);
            button.set_tooltip_text(Some(hint));
            button.set_group(buttons.first());
            button.set_active((page == 1) == formatted);
            let viewer = Rc::downgrade(&viewer);
            button.connect_toggled(move |button| {
                if let Some(viewer) = viewer.upgrade().filter(|_| button.is_active()) {
                    viewer.show(page);
                }
            });
            switch.append(&button);
            buttons.push(button);
        }
        if pieces::may_be_markdown(&file.filename) {
            header.pack_start(&switch);
        }

        let copy = icon_button(first_icon(&["edit-copy-symbolic"]), "Copy the whole file");
        copy.set_sensitive(false);
        let of = Rc::downgrade(&viewer);
        copy.connect_clicked(move |button| {
            if let Some(viewer) = of.upgrade()
                && let Some(text) = viewer.text.borrow().as_deref()
            {
                button.clipboard().set_text(text);
                if let Some(app) = viewer.app.upgrade() {
                    app.set_status("Copied");
                }
            }
        });
        let download = icon_button(first_icon(&["folder-download-symbolic", "document-save-symbolic"]), "Download");
        let (app, name, from) = (Rc::downgrade(self), file.filename.clone(), url.clone());
        download.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.download_attachment(&from, &name);
            }
        });
        header.pack_end(&download);
        header.pack_end(&copy);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&stack));
        dialog.set_child(Some(&view));
        // The viewer lives as long as its dialog.
        let kept = RefCell::new(Some(viewer.clone()));
        dialog.connect_closed(move |_| _ = kept.take());
        dialog.present(Some(&self.window));

        let ending = file.filename.rsplit_once('.').map_or("txt", |(_, ending)| ending).to_owned();
        let of = Rc::downgrade(&viewer);
        self.images.file(&url, &ending, move |path| {
            let Some(viewer) = of.upgrade() else { return };
            let Some(path) = path else {
                viewer.say("Could Not Load the File", "It may be gone, or too large to show here.");
                return;
            };
            glib::spawn_future_local(async move {
                let name = viewer.name.clone();
                let read = gtk::gio::spawn_blocking(move || {
                    let text = pieces::decode(&std::fs::read(path).ok()?)?;
                    let language = pieces::language(&name, &text).map(|syntax| syntax.name.clone());
                    let lines = text.lines().count();
                    Some((Arc::<str>::from(text), language, lines))
                });
                let Ok(Some((text, language, lines))) = read.await else {
                    viewer.say("Not a Text File", "Download it to open it in another program.");
                    return;
                };
                if text.trim().is_empty() {
                    viewer.say("The File Is Empty", "");
                    return;
                }
                let mut about = vec![viewer.title.subtitle().to_string()];
                about.push(if lines == 1 { "1 line".to_owned() } else { format!("{lines} lines") });
                about.extend(language);
                viewer.title.set_subtitle(&about.join(" · "));
                viewer.text.replace(Some(text));
                copy.set_sensitive(true);
                switch.set_sensitive(true);
                viewer.show(usize::from(buttons[0].is_active()));
            });
        });
    }
}

impl Viewer {
    fn say(&self, title: &str, words: &str) {
        self.stack.add_named(&empty_state("text-x-generic-symbolic", title, words), Some("words"));
        self.stack.set_visible_child_name("words");
    }

    /// Shows the file as it is (0) or formatted (1).
    fn show(self: &Rc<Self>, page: usize) {
        let Some(text) = self.text.borrow().clone() else { return };
        if !self.filled[page].replace(true) {
            let view = self.page(page);
            let (name, dark) = (self.name.clone(), self.dark);
            // A few batches ahead at most; and none once the viewer is closed.
            let (sender, batches) = async_channel::bounded::<Vec<Piece>>(4);
            drop(gtk::gio::spawn_blocking(move || {
                let send = |batch| sender.send_blocking(batch).is_ok();
                if page == 1 { pieces::markdown(&text, dark, send) } else { pieces::source(&name, &text, dark, send) }
            }));
            let of = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                const BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
                let buffer = view.buffer();
                let mut tags: HashMap<Look, gtk::TextTag> = HashMap::new();
                while let Ok(batch) = batches.recv().await {
                    let mut batch = batch.into_iter().peekable();
                    while batch.peek().is_some() {
                        crate::stalls::after_a_frame().await;
                        let Some(viewer) = of.upgrade() else { return };
                        let turn = crate::frame_share::turn(BUDGET);
                        while !turn.is_over()
                            && let Some(piece) = batch.next()
                        {
                            let mut end = buffer.end_iter();
                            if piece.look == Look::default() {
                                buffer.insert(&mut end, &piece.text);
                                continue;
                            }
                            let tag = tags.entry(piece.look).or_insert_with_key(|look| {
                                let tag = viewer.tag(look);
                                buffer.tag_table().add(&tag);
                                tag
                            });
                            buffer.insert_with_tags(&mut end, &piece.text, &[&*tag]);
                        }
                    }
                }
                view.add_css_class("kc-text-whole");
            });
        }
        self.stack.set_visible_child_name(PAGES[page]);
    }

    fn page(self: &Rc<Self>, page: usize) -> gtk::TextView {
        let view = gtk::TextView::new();
        view.add_css_class("kc-text-file");
        view.add_css_class(if page == 0 { "kc-text-source" } else { "kc-text-formatted" });
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(12);
        view.set_bottom_margin(24);
        view.set_left_margin(EDGE);
        view.set_right_margin(EDGE);
        if page == 1 {
            view.set_pixels_above_lines(2);
            view.set_pixels_below_lines(2);
            view.set_pixels_inside_wrap(3);
            self.step.set(view.create_pango_layout(Some("•  ")).pixel_size().0.max(12));
            self.follow_links(&view);
        }
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        // Sideways only for a wide table.
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&view));
        self.stack.add_named(&scroll, Some(PAGES[page]));
        view
    }

    fn follow_links(self: &Rc<Self>, view: &gtk::TextView) {
        let at = |view: &gtk::TextView, x: f64, y: f64| {
            let (x, y) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let place = view.iter_at_location(x, y)?;
            place.tags().iter().find_map(|tag| address(tag.name()?.as_str()))
        };
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let (app, of) = (self.app.clone(), view.downgrade());
        click.connect_released(move |_, _, x, y| {
            if let (Some(app), Some(view)) = (app.upgrade(), of.upgrade())
                && !view.buffer().has_selection()
                && let Some(address) = at(&view, x, y)
            {
                app.activate_link(&address, view.upcast_ref());
            }
        });
        view.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let (of, was) = (view.downgrade(), Cell::new(false));
        motion.connect_motion(move |_, x, y| {
            let Some(view) = of.upgrade() else { return };
            let over = at(&view, x, y).is_some();
            if was.replace(over) != over {
                view.set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
            }
        });
        view.add_controller(motion);
    }

    fn tag(&self, look: &Look) -> gtk::TextTag {
        thread_local! {
            static TURN: Cell<u64> = const { Cell::new(0) };
        }
        // Names are not to be the same: two looks may share an address.
        let turn = TURN.replace(TURN.get() + 1);
        let tag = gtk::TextTag::new(look.link.as_ref().map(|link| format!("link {turn} {link}")).as_deref());
        if let Some((red, green, blue)) = look.color {
            tag.set_foreground_rgba(Some(&gdk::RGBA::new(f32::from(red) / 255.0, f32::from(green) / 255.0, f32::from(blue) / 255.0, 1.0)));
        }
        let ink = if self.dark { 1.0 } else { 0.0 };
        if look.dim {
            tag.set_foreground_rgba(Some(&gdk::RGBA::new(ink, ink, ink, 0.6)));
        }
        if look.link.is_some() {
            tag.set_foreground_rgba(Some(&self.link_color));
            tag.set_underline(pango::Underline::Single);
        }
        if look.bold || look.heading > 0 {
            tag.set_weight(700);
        }
        if look.italic {
            tag.set_style(pango::Style::Italic);
        }
        tag.set_strikethrough(look.strike);
        if look.mono {
            tag.set_family(Some("monospace"));
            if !look.block && !look.row {
                tag.set_background_rgba(Some(&gdk::RGBA::new(ink, ink, ink, 0.09)));
            }
        }
        match look.heading {
            0 => {}
            level => {
                tag.set_scale([1.8, 1.5, 1.25, 1.1, 1.0, 0.9][usize::from(level).min(6) - 1]);
                tag.set_pixels_above_lines(6);
            }
        }
        if look.block {
            let ground = if self.dark { 0.30 } else { 0.07 };
            tag.set_paragraph_background_rgba(Some(&gdk::RGBA::new(0.0, 0.0, 0.0, ground)));
            tag.set_pixels_above_lines(1);
            tag.set_pixels_below_lines(1);
            // Off the edge of its ground.
            tag.set_indent(10);
        }
        if look.row {
            tag.set_wrap_mode(gtk::WrapMode::None);
        }
        if look.gap {
            tag.set_scale(0.4);
        }
        let mut left = EDGE + self.step.get() * i32::from(look.depth);
        if look.bullet {
            left -= self.step.get();
            tag.set_indent(-self.step.get());
        }
        tag.set_left_margin(left);
        tag
    }
}

const README: &str = "# Kubecord\n\nA **fast** client, in *Rust*. See [the site](https://example.com/docs) or `kubecord --help`.\n\n## Build\n\n1. Install `nix`\n2. Run it:\n\n```rust\nfn main() {\n    let name = \"world\"; // who\n    println!(\"hello {name}\");\n}\n```\n\n- plain\n- with a long line that goes on and on until it has to be wrapped, to see that it goes on below its own words and not below the bullet\n  - nested\n- [x] done\n- [ ] not yet\n\n> Said by someone, once.\n\n| Key | What it does |\n|---|---|\n| Ctrl+K | Search |\n| Esc | Close |\n\n---\n\n### The end\n\nLast words, ~~not~~ ever.\n";

impl AppState {
    /// Demo `text-viewer`: files of each kind are sent, opened by their name
    /// and looked at. `KUBECORD_VIEW_HOLD=n` opens the `n`th and stays.
    pub(crate) fn text_viewer_check(self: &Rc<Self>, store: &Store, channel: u64) {
        use crate::steady::{until, wait};
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("kubecord-text-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let rust = include_str!("text_pieces.rs");
        let many = (0..120_000).map(|n| format!("[12:00:{:02}] line {n} of a long log\n", n % 60)).collect::<String>();
        let files: [(&str, Vec<u8>); 6] = [
            ("message.txt", format!("What I wrote was *too long* to send.\n\n{README}").into_bytes()),
            ("README.md", README.into()),
            ("text_pieces.rs", rust.into()),
            ("long.log", many.clone().into_bytes()),
            ("one-line.json", format!("[{}0]", "1234567890,".repeat(60_000)).into_bytes()),
            ("not-really.txt", vec![0, 1, 2, 0, 255]),
        ];
        let sent: Vec<serde_json::Value> = files
            .iter()
            .enumerate()
            .map(|(n, (name, bytes))| {
                let _ = std::fs::write(dir.join(name), bytes);
                json!({"id": (77_000 + n).to_string(), "filename": name, "size": bytes.len(), "url": format!("file://{}", dir.join(name).display()), "proxy_url": ""})
            })
            .collect();
        let now = (glib::real_time() as u64 / 1_000 - 1_420_070_400_000) << 22;
        store.apply(
            "MESSAGE_CREATE",
            &json!({"id": now.to_string(), "channel_id": channel.to_string(), "type": 0, "content": "", "attachments": sent, "embeds": [], "mentions": [],
                "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-29T12:00:00+00:00"}),
        );
        let shown = store.read(|state| state.channels.get(&kc_core::Snowflake::new(channel)).cloned());
        if let Some(shown) = shown {
            self.open_channel(shown);
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let under = |widget: &gtk::Widget| crate::rail::descendants(widget);
            let names = || -> Vec<gtk::Button> {
                under(app.messages_scroll.upcast_ref()).into_iter().filter(|widget| widget.has_css_class("kc-view-text")).filter_map(|widget| widget.downcast().ok()).collect()
            };
            let dialog = || app.window.visible_dialog();
            let view = |class: &str| {
                let dialog = dialog()?;
                under(dialog.upcast_ref()).into_iter().filter_map(|widget| widget.downcast::<gtk::TextView>().ok()).find(|view| view.has_css_class(class) && view.is_mapped())
            };
            let text = |view: &gtk::TextView| view.buffer().text(&view.buffer().start_iter(), &view.buffer().end_iter(), true).to_string();
            let whole = |class: &str| view(class).filter(|view| view.has_css_class("kc-text-whole")).map(|view| text(&view));
            let mut good = true;
            let mut check = |what: &str, ok: bool| {
                eprintln!("text-viewer: {}{what}", if ok { "" } else { "FAULT: " });
                good &= ok;
            };
            check("the files are there", until(|| names().len() == 6).await);
            let open = |n: usize| {
                if let Some(name) = names().get(n) {
                    name.emit_clicked();
                }
            };
            if let Some(n) = std::env::var("KUBECORD_VIEW_HOLD").ok().and_then(|n| n.parse().ok()) {
                open(n);
                return;
            }
            let close = async || {
                if let Some(open) = dialog() {
                    open.force_close();
                }
                until(|| dialog().is_none()).await
            };

            open(0);
            check("message.txt opens as it is written", until(|| whole("kc-text-source").is_some_and(|text| text.contains("*too long*"))).await);
            let switch = dialog().map(|dialog| under(dialog.upcast_ref())).unwrap_or_default();
            if let Some(formatted) = switch.iter().filter_map(|widget| widget.downcast_ref::<gtk::ToggleButton>()).find(|button| button.label().as_deref() == Some("Formatted")) {
                formatted.set_active(true);
            }
            check("and can be formatted", until(|| whole("kc-text-formatted").is_some_and(|text| text.contains("was too long to"))).await);
            check("closed", close().await);

            open(1);
            check("a README opens formatted", until(|| whole("kc-text-formatted").is_some_and(|text| text.contains("A fast client") && text.contains("Last words"))).await);
            let linked = Cell::new(false);
            if let Some(view) = view("kc-text-formatted") {
                view.buffer().tag_table().foreach(|tag| {
                    let to = tag.name().and_then(|name| address(&name));
                    linked.set(linked.get() || to.as_deref() == Some("https://example.com/docs"));
                });
            }
            check("its links are links", linked.get());
            close().await;

            open(2);
            check("code opens whole", until(|| whole("kc-text-source").is_some_and(|text| text == rust)).await);
            check("in colours", view("kc-text-source").is_some_and(|view| view.buffer().tag_table().size() > 4));
            close().await;

            open(3);
            check("a long log starts to show", until(|| view("kc-text-source").is_some_and(|view| view.buffer().line_count() > 100)).await);
            check("and is there whole", until(|| whole("kc-text-source").is_some_and(|text| text == many)).await);
            close().await;

            open(4);
            check("one endless line is broken", until(|| whole("kc-text-source").is_some_and(|text| text.lines().count() > 100)).await);
            // Closed in the middle: nothing goes on, nothing falls over.
            close().await;
            open(3);
            until(|| view("kc-text-source").is_some()).await;
            check("closed while it fills", close().await);
            wait(200).await;

            open(5);
            let says = || dialog().is_some_and(|dialog| under(dialog.upcast_ref()).iter().filter_map(|widget| widget.downcast_ref::<adw::StatusPage>()).any(|page| page.title() == "Not a Text File"));
            check("what is no text says so", until(says).await);
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("text-viewer: {}", if good { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(!good));
        });
    }
}
