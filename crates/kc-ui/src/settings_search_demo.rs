//! Demos of the settings search: `find-setting` types `KUBECORD_FIND` ("mic")
//! with Settings on the page `KUBECORD_FIND_FROM`,
//! `find-setting-pick` also takes the first result (saved while it is
//! highlighted, as `<screenshot>.found.png`), `find-setting-time` times
//! opening Settings and the first search, and `find-setting-check` looks for
//! every row of every page: FAULT for each that is not found, then PASS or
//! FAIL.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::settings_search::SYNONYMS;
use crate::shell::AppState;
use crate::steady::{until, wait};

fn under(widget: &gtk::Widget, all: &mut Vec<gtk::Widget>) {
    all.push(widget.clone());
    let mut child = widget.first_child();
    while let Some(current) = child {
        under(&current, all);
        child = current.next_sibling();
    }
}

fn all_under(widget: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
    let mut all = Vec::new();
    under(widget.upcast_ref(), &mut all);
    all
}

/// The open settings window, by its widgets.
struct Open {
    dialog: adw::Dialog,
    entry: gtk::SearchEntry,
    /// The lists beside the pages.
    lists: gtk::Stack,
    pages: gtk::Stack,
}

impl Open {
    fn find(app: &AppState) -> Self {
        let dialog = app.window.visible_dialog().expect("Settings is open");
        let all = all_under(&dialog);
        let stack = |child: &str| {
            let mut stacks = all.iter().filter_map(|widget| widget.downcast_ref::<gtk::Stack>());
            stacks.find(|stack| stack.child_by_name(child).is_some()).expect("its stacks").clone()
        };
        let entry = all.iter().find_map(|widget| widget.downcast_ref::<gtk::SearchEntry>()).expect("the box").clone();
        Self { dialog: dialog.clone(), entry, lists: stack("results"), pages: stack("account") }
    }

    fn results(&self) -> gtk::ListBox {
        let all = all_under(&self.lists.child_by_name("results").expect("the results"));
        all.iter().find_map(|widget| widget.downcast_ref::<gtk::ListBox>()).expect("their list").clone()
    }

    /// Types `query` and gives what is listed: title and place.
    async fn search(&self, query: &str) -> Vec<(String, String)> {
        self.entry.set_text(query);
        while self.lists.visible_child_name().is_some_and(|name| name == "pages") {
            wait(1).await;
        }
        if self.lists.visible_child_name().is_some_and(|name| name == "none") {
            return Vec::new();
        }
        let list = self.results();
        (0..)
            .map_while(|at| list.row_at_index(at))
            .map(|row| {
                let texts: Vec<String> =
                    all_under(&row).iter().filter_map(|part| part.downcast_ref::<gtk::Label>()).map(|label| label.text().into()).collect();
                (texts[0].clone(), texts[1].clone())
            })
            .collect()
    }

    fn pick(&self, at: i32) {
        if let Some(row) = self.results().row_at_index(at) {
            self.results().emit_by_name::<()>("row-activated", &[&row]);
        }
    }
}

impl AppState {
    pub(crate) fn demo_find_setting(self: &Rc<Self>, mode: &str) {
        let (app, mode) = (self.clone(), mode.to_owned());
        glib::spawn_future_local(async move {
            wait(2500).await;
            match mode.as_str() {
                "find-setting-time" => app.find_setting_time().await,
                "find-setting-check" => app.find_setting_check().await,
                _ => {
                    let from = std::env::var("KUBECORD_FIND_FROM").unwrap_or_else(|_| "account".to_owned());
                    app.show_settings_page(&from);
                    wait(1000).await;
                    let open = Open::find(&app);
                    // As a person does: with the keyboard in the box.
                    let split = open.lists.ancestor(adw::NavigationSplitView::static_type());
                    if let Some(split) = split.and_downcast::<adw::NavigationSplitView>() {
                        split.set_show_content(false);
                    }
                    open.entry.grab_focus();
                    eprintln!("find-setting: typing");
                    let query = std::env::var("KUBECORD_FIND").unwrap_or_else(|_| "mic".to_owned());
                    let found = open.search(&query).await;
                    open.entry.set_position(-1);
                    eprintln!("find-setting: typed");
                    eprintln!("find-setting: {found:#?}");
                    if mode == "find-setting-pick" {
                        wait(800).await;
                        open.pick(0);
                        wait(900).await;
                        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                            let path = format!("{path}.found.png");
                            if let Err(error) = crate::app::save_window_png(&app.window, std::path::Path::new(&path)) {
                                eprintln!("find-setting: could not save: {error}");
                            }
                        }
                    }
                }
            }
        });
    }

    async fn find_setting_time(self: &Rc<Self>) {
        for _ in 0..12 {
            let started = Instant::now();
            self.show_settings();
            let made = started.elapsed();
            // Until its first frame is done.
            let (sender, painted) = async_channel::bounded(1);
            let clock = self.window.frame_clock().expect("the window shows");
            let handler = clock.connect_after_paint(move |_| {
                let _ = sender.try_send(());
            });
            let _ = painted.recv().await;
            clock.disconnect(handler);
            let ms = |time: Duration| time.as_secs_f64() * 1e3;
            let shown = started.elapsed();
            wait(400).await;
            let open = Open::find(self);
            let mut searches = Vec::new();
            for query in ["m", "mi", "mic", "e"] {
                let started = Instant::now();
                let found = open.search(query).await.len();
                searches.push(format!("{query:?} {:.1} ms ({found})", ms(started.elapsed())));
            }
            eprintln!("find-setting-time: made {:.1} ms, on screen {:.1} ms; {}", ms(made), ms(shown), searches.join(", "));
            open.dialog.force_close();
            wait(400).await;
        }
        std::process::exit(0);
    }

    async fn find_setting_check(self: &Rc<Self>) {
        let mut faults = 0;
        let mut check = |good: bool, what: String| {
            if !good {
                faults += 1;
                eprintln!("find-setting-check: FAULT {what}");
            }
        };
        self.show_settings();
        wait(1000).await;
        let open = Open::find(self);
        let built = |open: &Open| {
            let pages = open.pages.pages();
            (0..pages.n_items())
                .filter_map(|at| pages.item(at).and_downcast::<gtk::StackPage>())
                // One not made yet holds a spinner alone.
                .filter(|page| page.child().first_child().is_some_and(|first| !first.is::<adw::Spinner>()))
                .count()
        };
        check(built(&open) == 1, format!("{} pages are built with nothing searched for", built(&open)));

        let begun = Instant::now();
        open.search("volume").await;
        eprintln!("find-setting-check: the first search took {:?}", begun.elapsed());

        // Every row that has a title, read without the search's own reading.
        let pages = open.pages.pages();
        let mut rows = 0;
        // One to pick from each page, and each kind of place it can be in.
        let mut picks: Vec<(String, String)> = Vec::new();
        for page in (0..pages.n_items()).filter_map(|at| pages.item(at).and_downcast::<gtk::StackPage>()) {
            let (name, page) = (page.name().unwrap_or_default(), page.child());
            let mut here = 0;
            for row in all_under(&page).iter().filter_map(|widget| widget.downcast_ref::<adw::PreferencesRow>()) {
                let hidden = std::iter::successors(Some(row.clone().upcast::<gtk::Widget>()), gtk::Widget::parent)
                    .take_while(|widget| *widget != page)
                    .any(|widget| !widget.get_visible());
                // An expander's own header has its title too.
                if row.has_css_class("header") {
                    continue;
                }
                let title = match gtk::pango::parse_markup(&row.title(), '\0') {
                    Ok((_, text, _)) => text.to_string(),
                    Err(_) => row.title().to_string(),
                };
                if title.is_empty() {
                    check(false, format!("a row on {name} has no title (set one, it is not shown with a child of its own)"));
                    continue;
                }
                let found = open.search(&title).await;
                let listed = found.iter().find(|(found, _)| *found == title);
                if hidden {
                    continue;
                }
                here += 1;
                check(listed.is_some(), format!("{title:?} on {name} is not found"));
                if let Some((_, place)) = listed
                    && !picks.iter().any(|(_, picked)| picked == place)
                {
                    picks.push((title, place.clone()));
                }
            }
            check(here > 0, format!("{name} has no rows"));
            rows += here;
        }
        eprintln!("find-setting-check: {rows} rows");

        for (phrase, meanings) in SYNONYMS {
            check(!open.search(phrase).await.is_empty(), format!("{phrase:?} ({meanings:?}) finds nothing"));
        }
        for title in ["Microphone", "Speaker Volume", "Camera", "Screen Share", "Mic Test", "Reset Video Settings", "Edit User Profile"] {
            check(open.search(title).await.iter().any(|(found, _)| found == title), format!("{title:?} is not found"));
        }
        check(open.search("qwertyuiop").await.is_empty(), "nonsense finds something".to_owned());

        // Picked, a setting is on screen and highlighted.
        for (title, place) in picks {
            let found = open.search(&title).await;
            let Some(at) = found.iter().position(|(found, there)| *found == title && *there == place) else {
                check(false, format!("{title:?} in {place} is not found again"));
                continue;
            };
            open.pick(at as i32);
            // However long a busy computer takes; only never is a fault.
            let mut lit = None;
            let mut seen = None;
            for _ in 0..2400 {
                wait(25).await;
                let page = open.pages.visible_child().expect("a page");
                lit = lit.or_else(|| all_under(&page).into_iter().find(|widget| widget.has_css_class("kc-flash")));
                let scroll = lit.as_ref().and_then(|lit| lit.ancestor(gtk::ScrolledWindow::static_type()));
                seen = lit.as_ref().zip(scroll.as_ref()).and_then(|(lit, scroll)| {
                    let bounds = lit.compute_bounds(scroll)?;
                    Some(lit.is_mapped() && bounds.y() >= -1.0 && bounds.y() + bounds.height().min(60.0) <= scroll.height() as f32)
                });
                if seen == Some(true) {
                    break;
                }
            }
            check(seen == Some(true), format!("{title:?} in {place} is not shown when picked"));
            // Faded before the next one.
            if let Some(lit) = lit {
                lit.remove_css_class("kc-flash");
            }
        }

        // The keys, as their handlers get them.
        let press = |widget: &gtk::Widget, key: gtk::gdk::Key, held: gtk::gdk::ModifierType| {
            let controllers = widget.observe_controllers();
            for keys in (0..controllers.n_items()).filter_map(|at| controllers.item(at).and_downcast::<gtk::EventControllerKey>()) {
                if keys.emit_by_name::<bool>("key-pressed", &[&key.to_value(), &0u32, &held]) {
                    return true;
                }
            }
            false
        };
        let around = open.lists.ancestor(adw::ToastOverlay::static_type()).expect("the toasts are around it all");
        let none = gtk::gdk::ModifierType::empty();
        check(press(&around, gtk::gdk::Key::f, gtk::gdk::ModifierType::CONTROL_MASK), "Ctrl+F does nothing".to_owned());
        check(open.entry.focus_child().is_some(), "Ctrl+F does not go to the box".to_owned());
        open.search("volume").await;
        press(open.entry.upcast_ref(), gtk::gdk::Key::Down, none);
        press(open.entry.upcast_ref(), gtk::gdk::Key::Down, none);
        press(open.entry.upcast_ref(), gtk::gdk::Key::Up, none);
        check(open.results().selected_row().map(|row| row.index()) == Some(1), "the arrows do not walk the results".to_owned());
        check(open.entry.focus_child().is_some(), "the arrows leave the box".to_owned());
        open.entry.emit_activate();
        until(|| open.entry.focus_child().is_none()).await;
        check(open.entry.focus_child().is_none(), "Enter does not go to the setting".to_owned());
        press(&around, gtk::gdk::Key::Escape, none);
        check(open.entry.text().is_empty(), "Escape on a page does not clear the box".to_owned());

        // Escape clears, then closes.
        open.search("mic").await;
        open.entry.emit_stop_search();
        check(open.entry.text().is_empty(), "Escape does not clear the box".to_owned());
        check(open.lists.visible_child_name().as_deref() == Some("pages"), "the page list is not back".to_owned());
        check(self.window.visible_dialog().is_some(), "the first Escape closes Settings".to_owned());
        open.entry.emit_stop_search();
        until(|| self.window.visible_dialog().is_none()).await;
        check(self.window.visible_dialog().is_none(), "the second Escape does not close Settings".to_owned());

        eprintln!("find-setting-check: {}", if faults == 0 { "PASS" } else { "FAIL" });
        std::process::exit(i32::from(faults > 0));
    }
}
