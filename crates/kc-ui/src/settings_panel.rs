//! The settings panel: categories on the left, the chosen page on the right.
//! Changes apply as they are made, as in Discord; there is nothing to save.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_http::cdn;
use kc_media::audio::MicTest;
use kc_media::portal::{CameraAccess, ShareSources};

use crate::settings::{CapturePreferences, SHARE_SOURCES};
use crate::settings_search::SettingsSearch;
use crate::shell::AppState;
use crate::theme;
use crate::video_setup::{
    Apply, CameraPick, Preview, QualityFor, quality_controls, spawn_local, start_camera_preview,
    start_screen_preview, string_dropdown,
};

/// Longest device name shown in a dropdown before it is shortened.
const DEVICE_LABEL_CHARS: usize = 40;

thread_local! {
    /// Every open per-sound volume slider, by sound key, so the copies on the
    /// Sounds and Notifications pages stay in step.
    static SOUND_SCALES: RefCell<Vec<(&'static str, glib::WeakRef<gtk::Scale>)>> =
        const { RefCell::new(Vec::new()) };
}
/// Segments in the mic test's level meter.
const METER_BLOCKS: f64 = 40.0;

/// The pages, in order: name, title, icon. Each one is a tab in the list
/// on the left.
const PAGES: [(&str, &str, &str); 15] = [
    ("account", "My Account", "avatar-default-symbolic"),
    ("privacy", "Privacy", "security-high-symbolic"),
    ("voice", "Voice", "audio-input-microphone-symbolic"),
    ("video", "Video", "camera-web-symbolic"),
    (
        "notifications",
        "Notifications",
        "preferences-system-notifications-symbolic",
    ),
    ("sounds", "Sounds", "audio-volume-high-symbolic"),
    ("chat", "Chat", "chat-message-new-symbolic"),
    ("servers", "Server List", "view-grid-symbolic"),
    ("features", "Features", "application-x-addon-symbolic"),
    ("logger", "Message Logger", "document-open-recent-symbolic"),
    ("theming", "Theming", "applications-graphics-symbolic"),
    ("nitro", "Nitro", "starred-symbolic"),
    ("mods", "Activity Mods", "applications-games-symbolic"),
    ("updates", "Updates", "view-refresh-symbolic"),
    ("advanced", "Advanced", "utilities-terminal-symbolic"),
];

/// The heading above a page's row, where a group of pages starts.
fn page_heading(name: &str) -> Option<&'static str> {
    match name {
        "account" => Some("User Settings"),
        "voice" => Some("App Settings"),
        "updates" => Some("Other"),
        _ => None,
    }
}

/// Page names from before the pages were split up, so dev aids and old
/// callers still land on the right page.
fn page_alias(name: &str) -> &str {
    match name {
        "text" => "chat",
        "appearance" | "theme" | "themes" => "theming",
        "compat" | "compatibility" | "debug" => "advanced",
        other => other,
    }
}

/// The microphone test, while it runs.
pub(crate) type Testing = Rc<RefCell<Option<MicTest>>>;

/// What the panel keeps running while it is open.
struct Panel {
    mic_test: Testing,
    camera: Rc<Preview>,
    screen: Rc<Preview>,
    /// Camera access from the portal, once asked for.
    cameras: RefCell<Option<CameraAccess>>,
    cameras_requested: Cell<bool>,
    /// Set while a dropdown is refilled, so its handler stays quiet.
    refilling: Cell<bool>,
}

impl Panel {
    fn stop_all(&self) {
        self.mic_test.borrow_mut().take();
        self.camera.stop();
        self.screen.stop();
    }
}

impl AppState {
    /// Changes the preferences and applies them at once; the file is written
    /// shortly after, so dragging a slider does not write on every step.
    pub(crate) fn update_prefs(self: &Rc<Self>, change: impl FnOnce(&mut CapturePreferences)) {
        let before = serde_json::to_value(&*self.capture.borrow()).ok();
        change(&mut self.capture.borrow_mut());
        self.capture.borrow().apply_devices();
        self.apply_border_fix();
        if let (Some(before), Ok(after)) = (before, serde_json::to_value(&*self.capture.borrow())) {
            note_declared_changes(&before, &after);
        }
        thread_local! {
            static SAVE_PENDING: Cell<bool> = const { Cell::new(false) };
        }
        if SAVE_PENDING.replace(true) {
            return;
        }
        let app = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            SAVE_PENDING.set(false);
            if let Err(error) = app.capture.borrow().save() {
                app.set_status(&format!("Could not save settings: {error}"));
            }
        });
    }

    /// Asks the compositor for a border that does not show through the main
    /// window, where the settings and the desktop call for it.
    pub(crate) fn apply_border_fix(&self) {
        let prefs = self.capture.borrow();
        let on = prefs.border_fix.wanted(
            prefs.transparent_background,
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            ["NIRI_SOCKET", "TETHUM_SOCKET"].iter().any(|name| std::env::var_os(name).is_some()),
        );
        crate::platform::set_server_side(&self.window, on);
    }

    pub(crate) fn show_settings(self: &Rc<Self>) {
        self.show_settings_page("account");
    }

    /// Opens the panel on `page`, one of the names in [`PAGES`] (older
    /// names such as "text" or "debug" still work).
    pub(crate) fn show_settings_page(self: &Rc<Self>, page: &str) {
        let dialog = adw::Dialog::new();
        dialog.set_title("Settings");
        // Most of the window, whatever its size, and following it when it
        // is resized while Settings is open.
        let fit = |window: &adw::ApplicationWindow, dialog: &adw::Dialog| {
            let (width, height) = (window.width(), window.height());
            let (width, height) = crate::interface_size::inner_size(if width > 0 && height > 0 {
                (width, height)
            } else {
                window.default_size()
            });
            dialog.set_content_width(((f64::from(width) * 0.9) as i32).clamp(360, 1600));
            dialog.set_content_height(((f64::from(height) * 0.9) as i32).clamp(400, 1200));
        };
        fit(&self.window, &dialog);
        let following = dialog.downgrade();
        let follow = move |window: &adw::ApplicationWindow| {
            if let Some(dialog) = following.upgrade() {
                fit(window, &dialog);
            }
        };
        let follow = std::rc::Rc::new(follow);
        let on_width = follow.clone();
        let width_watch = self.window.connect_default_width_notify(move |window| on_width(window));
        let on_height = follow.clone();
        let height_watch = self.window.connect_default_height_notify(move |window| on_height(window));
        let on_max = follow;
        let max_watch = self.window.connect_maximized_notify(move |window| {
            // The new size is known once the window has been laid out.
            let window = window.clone();
            let on_max = on_max.clone();
            glib::idle_add_local_once(move || on_max(&window));
        });
        let window = self.window.clone();
        let watches = RefCell::new(Some([width_watch, height_watch, max_watch]));
        dialog.connect_closed(move |_| {
            for watch in watches.take().into_iter().flatten() {
                window.disconnect(watch);
            }
        });
        // Required with a breakpoint: the size it may shrink to.
        dialog.set_width_request(360);
        dialog.set_height_request(400);

        let (camera, camera_frame) = Preview::new("Test Camera", 180);
        let (screen, screen_frame) = Preview::new("Test Screenshare", 180);
        let panel = Rc::new(Panel {
            mic_test: Testing::default(),
            camera,
            screen,
            cameras: RefCell::new(None),
            cameras_requested: Cell::new(false),
            refilling: Cell::new(false),
        });

        let pages = gtk::Stack::new();
        crate::motion::fade_pages(&pages);
        // Sized by the page showing, not the largest: hidden pages are
        // never measured.
        pages.set_hhomogeneous(false);
        pages.set_vhomogeneous(false);
        let camera_dropdown = gtk::DropDown::from_strings(&["Ask Every Time"]);
        // Pages are built when first shown, not all when Settings opens:
        // each starts as an empty placeholder.
        // `true`: its sections go in one a frame, after the first two.
        let rest: Rc<RefCell<std::collections::VecDeque<(gtk::Box, gtk::Widget)>>> = Rc::default();
        let build: Rc<dyn Fn(&str, bool) -> gtk::Box> = {
            let rest = rest.clone();
            let app = self.clone();
            let dialog = dialog.clone();
            let panel = panel.clone();
            let camera_frame = camera_frame.clone();
            let screen_frame = screen_frame.clone();
            let camera_dropdown = camera_dropdown.clone();
            Rc::new(move |name: &str, gradual: bool| {
                let content = match name {
                    "account" => app.account_page(&dialog),
                    "privacy" => app.privacy_page(),
                    "voice" => app.voice_page(&panel),
                    "video" => app.video_page(&panel, &camera_frame, &screen_frame, &camera_dropdown),
                    "chat" => app.chat_page(),
                    "servers" => app.servers_page(),
                    "features" => app.features_page(),
                    "notifications" => app.notifications_page(),
                    "sounds" => app.sounds_page(),
                    "theming" => app.theming_page(),
                    "nitro" => app.nitro_page(),
                    "logger" => app.logger_page(),
                    "mods" => app.activity_mods_page(),
                    "updates" => app.updates_page(),
                    _ => app.advanced_page(),
                };
                condense(content.upcast_ref());
                // A page's own introduction (a paragraph straight on the
                // page): its first sentence, quieter, the rest in its tooltip.
                let mut child = content.first_child();
                while let Some(current) = child {
                    if let Some(text) = current.downcast_ref::<gtk::Label>()
                        && text.wraps()
                        && let Some(short) = first_sentence(&text.label())
                    {
                        text.set_tooltip_text(Some(&text.label()));
                        text.set_label(&short);
                        text.add_css_class("dim-label");
                    }
                    child = current.next_sibling();
                }
                // Settings declared in Nix on this page: a banner over it
                // saying what that means (pages without any have none).
                let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let here = declared_on(&content);
                if here > 0
                    && let Some((_, from, _)) = declared_summary()
                {
                    page.append(&page_banner(here, from));
                }
                refresh_declared_marks(&app.capture.borrow());
                if gradual {
                    let sections: Vec<gtk::Widget> =
                        std::iter::successors(content.first_child(), |section| section.next_sibling()).skip(2).collect();
                    let first = rest.borrow().is_empty();
                    for section in sections {
                        content.remove(&section);
                        rest.borrow_mut().push_back((content.clone(), section));
                    }
                    if first && !rest.borrow().is_empty() {
                        let rest = rest.clone();
                        page.add_tick_callback(move |_, _| {
                            let next = rest.borrow_mut().pop_front();
                            match next {
                                Some((content, section)) => content.append(&section),
                                None => return glib::ControlFlow::Break,
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                }
                let scroll = page_scroll(&content);
                scroll.set_vexpand(true);
                page.append(&scroll);
                page
            })
        };
        let built: Rc<RefCell<std::collections::HashSet<String>>> = Rc::default();
        for (name, _, _) in PAGES {
            // Seen until the page is there; it shows only after a moment.
            let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let loader = crate::widgets::loader(48);
            loader.set_vexpand(true);
            loader.set_valign(gtk::Align::Center);
            placeholder.append(&loader);
            pages.add_named(&placeholder, Some(name));
        }
        // Also for the search, which reads what is on them: building one must
        // send nothing and start nothing.
        let make_page: Rc<dyn Fn(&str, bool)> = {
            let (pages, built) = (pages.clone(), built.clone());
            Rc::new(move |name: &str, gradual: bool| {
                if !gradual {
                    // Whole, now: also one that is still filling.
                    let left = rest.take();
                    for (content, section) in left {
                        content.append(&section);
                    }
                }
                if !built.borrow_mut().insert(name.to_owned()) {
                    return;
                }
                if let Some(placeholder) = pages.child_by_name(name) {
                    pages.remove(&placeholder);
                }
                pages.add_named(&build(name, gradual), Some(name));
            })
        };
        let ensure_page: Rc<dyn Fn(&str)> = {
            let make_page = make_page.clone();
            Rc::new(move |name: &str| make_page(name, false))
        };

        let content_view = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        // All of them, small, by the close button.
        if let Some((count, from, keys)) = declared_summary() {
            let tag = gtk::Label::new(Some(&format!("{count} declarative")));
            tag.add_css_class("kc-nix-count");
            tag.set_valign(gtk::Align::Center);
            tag.set_tooltip_text(Some(&format!(
                "Set by {from}: {}. You can change them here; they go back when Kubecord restarts.",
                keys.join(", ")
            )));
            header.pack_end(&tag);
        }
        content_view.add_top_bar(&header);
        content_view.set_content(Some(&pages));
        let content_page = adw::NavigationPage::new(&content_view, "My Account");

        // Categories, under Discord's two headings.
        let categories = gtk::ListBox::new();
        categories.add_css_class("navigation-sidebar");
        for (name, title, icon) in PAGES {
            let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row_box.set_margin_top(6);
            row_box.set_margin_bottom(6);
            row_box.set_margin_start(4);
            row_box.append(&gtk::Image::from_icon_name(icon));
            let text = gtk::Label::new(Some(title));
            text.set_xalign(0.0);
            row_box.append(&text);
            if name == "updates" {
                row_box.append(&AppState::update_dot());
            }
            categories.append(&row_box);
        }
        categories.set_header_func(|row, _| {
            let Some(heading) = PAGES
                .get(row.index() as usize)
                .and_then(|(name, _, _)| page_heading(name))
            else {
                row.set_header(None::<&gtk::Widget>);
                return;
            };
            let header = gtk::Label::new(Some(heading));
            header.set_xalign(0.0);
            header.add_css_class("caption-heading");
            header.add_css_class("dim-label");
            header.set_margin_start(12);
            header.set_margin_top(if row.index() == 0 { 6 } else { 14 });
            header.set_margin_bottom(4);
            row.set_header(Some(&header));
        });

        let split = adw::NavigationSplitView::new();
        let search = {
            let (split, list) = (split.downgrade(), categories.downgrade());
            SettingsSearch::new(
                &categories,
                &pages,
                PAGES.iter().map(|(name, title, _)| (*name, *title)).collect(),
                ensure_page.clone(),
                move |page| {
                    let at = page.and_then(|page| PAGES.iter().position(|(name, _, _)| *name == page));
                    if let (Some(at), Some(list)) = (at, list.upgrade()) {
                        list.select_row(list.row_at_index(at as i32).as_ref());
                    }
                    if let Some(split) = split.upgrade() {
                        split.set_show_content(page.is_some());
                    }
                },
            )
        };
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_top_bar(&adw::HeaderBar::new());
        sidebar_view.add_top_bar(search.entry());
        sidebar_view.set_content(Some(search.lists()));
        let sidebar_page = adw::NavigationPage::new(&sidebar_view, "Settings");
        split.set_sidebar(Some(&sidebar_page));
        split.set_content(Some(&content_page));
        split.set_min_sidebar_width(200.0);
        split.set_max_sidebar_width(240.0);
        split.set_show_content(true);

        let app = self.clone();
        let opened = panel.clone();
        // Weakly: it holds the list this handler is on.
        let target_split = split.downgrade();
        let dropdown = camera_dropdown.clone();
        categories.connect_row_selected(move |_, row| {
            let Some(row) = row else {
                return;
            };
            let Some((name, title, _)) = PAGES.get(row.index() as usize) else {
                return;
            };
            // The click is seen first, whatever the page takes to make: it is
            // made in the frame after, if it is still the one wanted.
            pages.set_visible_child_name(name);
            if !built.borrow().contains(*name) {
                let (pages_then, make_page) = (pages.downgrade(), make_page.clone());
                crate::widgets::after_next_paint(&pages, move || {
                    let Some(pages) = pages_then.upgrade() else { return };
                    if pages.visible_child_name().as_deref() == Some(*name) {
                        crate::stalls::step("settings page", || make_page(name, true));
                        pages.set_visible_child_name(name);
                    }
                });
            }
            content_page.set_title(title);
            if let Some(split) = target_split.upgrade() {
                split.set_show_content(true);
            }
            if *name == "video" && !opened.cameras_requested.replace(true) {
                app.load_cameras(&opened, &dropdown);
            }
        });
        // In a narrow window, also for the page it is on already.
        let target_split = split.downgrade();
        categories.connect_row_activated(move |_, _| {
            if let Some(split) = target_split.upgrade() {
                split.set_show_content(true);
            }
        });
        let page = page_alias(page);
        let initial = PAGES
            .iter()
            .position(|(name, _, _)| *name == page)
            .unwrap_or(0);
        if let Some(row) = categories.row_at_index(initial as i32) {
            categories.select_row(Some(&row));
            // Start with focus on the categories: focus in the page would
            // scroll it away from the top.
            dialog.set_focus(Some(&row));
        }

        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            // Under this the pages (two columns on Voice) no longer fit
            // beside the categories in a large font.
            700.0,
            adw::LengthUnit::Sp,
        ));
        breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
        dialog.add_breakpoint(breakpoint);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));
        SETTINGS_TOASTS.with_borrow_mut(|slot| *slot = Some(toasts.downgrade()));
        dialog.set_child(Some(&toasts));
        refresh_declared_marks(&self.capture.borrow());

        // Ctrl+F searches from anywhere in here. Escape clears a search
        // before it closes the settings, once nothing inside wants it.
        let find = gtk::EventControllerKey::new();
        find.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(&search);
        find.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::{Key, ModifierType};
            let ctrl = modifiers.contains(ModifierType::CONTROL_MASK);
            match target.upgrade().filter(|_| ctrl && matches!(key, Key::f | Key::F)) {
                Some(search) => {
                    search.focus();
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        toasts.add_controller(find);
        let escape = gtk::EventControllerKey::new();
        let (target, shown) = (Rc::downgrade(&search), split.downgrade());
        escape.connect_key_pressed(move |_, key, _, _| {
            // In a narrow window the search is behind the page.
            let seen = shown.upgrade().is_some_and(|split| !split.is_collapsed() || !split.shows_content());
            if key == gtk::gdk::Key::Escape && seen && target.upgrade().is_some_and(|search| search.clear()) {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        toasts.add_controller(escape);
        // The dialog holds the search until it closes.
        let search = RefCell::new(Some(search));
        dialog.connect_closed(move |_| drop(search.take()));

        let running = panel.clone();
        dialog.connect_closed(move |_| running.stop_all());
        dialog.present(Some(&self.window));
    }

    // -- my account ----------------------------------------------------------

    // -- notifications -------------------------------------------------------

    /// A switch row bound to one boolean preference.
    pub(crate) fn pref_switch(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        get: fn(&CapturePreferences) -> bool,
        set: fn(&mut CapturePreferences, bool),
        key: &str,
    ) -> adw::SwitchRow {
        let row = adw::SwitchRow::new();
        mark_declared(&row, key);
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_subtitle_lines(0);
        row.set_active(get(&self.capture.borrow()));
        let app = self.clone();
        row.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| set(prefs, active));
        });
        row
    }

    /// A setting with a few named choices.
    fn pref_choice<T: Copy + PartialEq + 'static>(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        choices: &'static [(T, &'static str)],
        get: fn(&CapturePreferences) -> T,
        set: fn(&mut CapturePreferences, T),
        key: &str,
    ) -> adw::ComboRow {
        let row = adw::ComboRow::new();
        mark_declared(&row, key);
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_subtitle_lines(0);
        let names: Vec<&str> = choices.iter().map(|(_, name)| *name).collect();
        row.set_model(Some(&gtk::StringList::new(&names)));
        let current = get(&self.capture.borrow());
        let selected = choices.iter().position(|(choice, _)| *choice == current);
        row.set_selected(selected.unwrap_or(0) as u32);
        let app = self.clone();
        row.connect_selected_notify(move |row| {
            if let Some((choice, _)) = choices.get(row.selected() as usize) {
                app.update_prefs(|prefs| set(prefs, *choice));
            }
        });
        row
    }

    /// When the channel you have open stays quiet (no sound or notification).
    fn open_channel_quiet_row(self: &Rc<Self>) -> adw::ComboRow {
        use crate::settings::OPEN_CHANNEL_QUIET;
        let row = adw::ComboRow::new();
        row.set_title("Quiet the Open Channel");
        mark_declared(&row, "open_channel_quiet");
        row.set_subtitle(
            "No sound or notification for messages in the channel you have open. \"While Kubecord Is Focused\" is Discord's behaviour; \"Always\" also keeps it quiet with the window in the background.",
        );
        row.set_subtitle_lines(0);
        let names: Vec<&str> = OPEN_CHANNEL_QUIET.iter().map(|(_, name)| *name).collect();
        row.set_model(Some(&gtk::StringList::new(&names)));
        let current = self.capture.borrow().open_channel_quiet;
        row.set_selected(
            OPEN_CHANNEL_QUIET
                .iter()
                .position(|(choice, _)| *choice == current)
                .unwrap_or(0) as u32,
        );
        let app = self.clone();
        row.connect_selected_notify(move |row| {
            if let Some((choice, _)) = OPEN_CHANNEL_QUIET.get(row.selected() as usize) {
                let choice = *choice;
                app.update_prefs(|prefs| prefs.open_channel_quiet = choice);
            }
        });
        row
    }

    /// Desktop notifications: whether, what, and how they look.
    fn notifications_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Notifications"));
        let intro = gtk::Label::new(Some(
            "Each server's and channel's own notification settings apply too (right-click a channel, or the server menu). Nothing notifies while your status is Do Not Disturb, for your own messages, for people you blocked, or for the channel you are looking at.",
        ));
        intro.set_xalign(0.0);
        intro.set_wrap(true);
        intro.add_css_class("dim-label");
        page.append(&intro);

        let desktop = adw::PreferencesGroup::new();
        desktop.set_title("Desktop Notifications");
        desktop.add(&self.pref_switch(
            "Enable Desktop Notifications",
            "Show a notification for new messages that concern you. Clicking it opens the message.",
            |prefs| prefs.notify_desktop,
            |prefs, on| prefs.notify_desktop = on,
            "notify_desktop",
        ));
        desktop.add(&self.pref_switch(
            "Show Message Content",
            "Put the message text in the notification. Off, it only says who wrote and where.",
            |prefs| prefs.notify_preview,
            |prefs, on| prefs.notify_preview = on,
            "notify_preview",
        ));
        let test_row = adw::ActionRow::builder()
            .title("Test Notifications")
            .subtitle("Sends a notification to your desktop now.")
            .build();
        let test = gtk::Button::with_label("Test");
        test.set_valign(gtk::Align::Center);
        let app = self.clone();
        test.connect_clicked(move |_| app.test_notification());
        test_row.add_suffix(&test);
        desktop.add(&test_row);
        page.append(&desktop);

        // The message sounds' own volumes, mirrored from the Sounds page (the
        // same setting: moving either slider moves both).
        let sounds = adw::PreferencesGroup::new();
        sounds.set_title("Notification Sounds");
        sounds.set_description(Some(
            "The same sliders as on the Sounds page, which also has the overall volume and every other sound.",
        ));
        for event in [
            crate::sounds::SoundEvent::Message,
            crate::sounds::SoundEvent::Mention,
        ] {
            let row = adw::ActionRow::builder().title(event.title()).build();
            mark_declared_keys(&row, &[&format!("sound_volumes.{}", event.key()), "sounds_off"]);
            row.add_suffix(&self.sound_level_scale(event));
            row.add_suffix(&self.sound_preview_button(event));
            sounds.add(&row);
        }
        page.append(&sounds);

        let what = adw::PreferencesGroup::new();
        what.set_title("What Notifies");
        what.add(&self.pref_switch(
            "All Messages in Direct Messages",
            "Every message in a DM or group DM. Off, only messages that mention you there.",
            |prefs| prefs.notify_all_dms,
            |prefs, on| prefs.notify_all_dms = on,
            "notify_all_dms",
        ));
        what.add(&self.pref_switch(
            "Only Mentions in Servers",
            "Ignore servers and channels set to All Messages: only mentions and replies that ping you.",
            |prefs| prefs.notify_mentions_only,
            |prefs, on| prefs.notify_mentions_only = on,
            "notify_mentions_only",
        ));
        what.add(&self.pref_switch(
            "@everyone and @here",
            "Unless the server's own settings suppress them.",
            |prefs| prefs.notify_everyone,
            |prefs, on| prefs.notify_everyone = on,
            "notify_everyone",
        ));
        what.add(&self.pref_switch(
            "Role Mentions",
            "Mentions of a role you have, unless the server's own settings suppress them.",
            |prefs| prefs.notify_roles,
            |prefs, on| prefs.notify_roles = on,
            "notify_roles",
        ));
        what.add(&self.pref_switch(
            "Incoming Calls",
            "When someone calls you in a DM or group, while Kubecord's window is not in front.",
            |prefs| prefs.notify_calls,
            |prefs, on| prefs.notify_calls = on,
            "notify_calls",
        ));
        what.add(&self.open_channel_quiet_row());
        page.append(&what);

        let window = adw::PreferencesGroup::new();
        window.set_title("Window");
        window.add(&self.pref_switch(
            "Count New Notifications in the Window Title",
            "Shows \"(2) kubecord\" until you come back to the window; most taskbars show the title. GTK 4 cannot flash a window or set an urgency hint, so this stands in for it.",
            |prefs| prefs.notify_mark_window,
            |prefs, on| prefs.notify_mark_window = on,
            "notify_mark_window",
        ));
        page.append(&window);
        page
    }

    // -- sounds --------------------------------------------------------------

    /// A 0-100 % slider for one sound's own volume. Every slider for the same
    /// sound (the Sounds page row and its copy on the Notifications page)
    /// follows the others, so they never disagree.
    fn sound_level_scale(self: &Rc<Self>, event: crate::sounds::SoundEvent) -> gtk::Scale {
        let key = event.key();
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        scale.set_value(f64::from(self.capture.borrow().sound_level(key)) * 100.0);
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Right);
        scale.add_css_class("kc-setting-slider");
        scale.set_format_value_func(|_, value| format!("{value:.0}%"));
        scale.set_width_request(160);
        scale.set_valign(gtk::Align::Center);
        scale.set_tooltip_text(Some(&format!("{} volume", event.title())));
        SOUND_SCALES.with_borrow_mut(|scales| {
            scales.retain(|(_, weak)| weak.upgrade().is_some());
            scales.push((key, scale.downgrade()));
        });
        let app = self.clone();
        scale.connect_value_changed(move |scale| {
            let value = scale.value();
            let level = (value / 100.0) as f32;
            app.update_prefs(|prefs| {
                if level >= 1.0 {
                    prefs.sound_volumes.remove(key);
                } else {
                    prefs.sound_volumes.insert(key.to_owned(), level);
                }
            });
            // Move the other sliders for this sound (collected first: setting
            // one runs its own handler, which reads the list again).
            let others: Vec<gtk::Scale> = SOUND_SCALES.with_borrow(|scales| {
                scales
                    .iter()
                    .filter(|(other_key, _)| *other_key == key)
                    .filter_map(|(_, weak)| weak.upgrade())
                    .filter(|other| other != scale)
                    .collect()
            });
            for other in others {
                if (other.value() - value).abs() > f64::EPSILON {
                    other.set_value(value);
                }
            }
        });
        scale
    }

    /// A button that previews one sound (a looping ring plays for 4 s).
    fn sound_preview_button(self: &Rc<Self>, event: crate::sounds::SoundEvent) -> gtk::Button {
        let preview = gtk::Button::from_icon_name("media-playback-start-symbolic");
        preview.add_css_class("flat");
        preview.set_valign(gtk::Align::Center);
        preview.set_tooltip_text(Some("Play"));
        let app = self.clone();
        preview.connect_clicked(move |_| {
            if let Some(sound) = app.play_sound_anyway(event) {
                glib::timeout_add_seconds_local_once(4, move || sound.stop());
            }
        });
        preview
    }

    /// Which kind of sounds plays: the seasonal switch (returned as well)
    /// and the packs, each with a sample.
    fn sound_pack_group(self: &Rc<Self>) -> (adw::PreferencesGroup, adw::SwitchRow) {
        use kc_app::sound_packs::SoundPack;

        let group = adw::PreferencesGroup::new();
        group.set_title("Sound Pack");
        group.set_description(Some(
            "Which kind of sounds to use. Sounds a pack doesn't have play Discord's default.",
        ));
        let seasonal = self.pref_switch(
            "Seasonal Sounds",
            &crate::sounds::season_text(),
            |prefs| prefs.seasonal_sounds,
            |prefs, on| prefs.seasonal_sounds = on,
            "seasonal_sounds",
        );
        let app = self.clone();
        seasonal.connect_active_notify(move |_| app.sound_choice_changed());
        group.add(&seasonal);

        let chosen = self.capture.borrow().sound_pack;
        let mut first: Option<gtk::CheckButton> = None;
        for pack in SoundPack::ALL {
            let row = adw::ActionRow::builder().title(pack.title()).subtitle(pack.contents()).build();
            let check = gtk::CheckButton::new();
            check.set_valign(gtk::Align::Center);
            match &first {
                Some(first) => check.set_group(Some(first)),
                None => first = Some(check.clone()),
            }
            check.set_active(pack == chosen);
            if pack == chosen {
                mark_declared(&row, "sound_pack");
            }
            let app = self.clone();
            check.connect_toggled(move |check| {
                if check.is_active() {
                    app.update_prefs(|prefs| prefs.sound_pack = pack);
                    app.sound_choice_changed();
                }
            });
            row.add_prefix(&check);
            row.set_activatable_widget(Some(&check));

            let play = gtk::Button::from_icon_name("media-playback-start-symbolic");
            play.add_css_class("flat");
            play.set_valign(gtk::Align::Center);
            play.set_tooltip_text(Some("Play a sample"));
            let (app, shown) = (self.clone(), row.downgrade());
            play.connect_clicked(move |play| {
                // One at a time while it downloads.
                play.set_sensitive(false);
                let (play, shown) = (play.downgrade(), shown.clone());
                app.play_pack_sample(pack, move |played| {
                    if let (Some(play), Some(row)) = (play.upgrade(), shown.upgrade()) {
                        play.set_sensitive(true);
                        row.set_subtitle(if played { pack.contents() } else { "The sample could not be downloaded" });
                    }
                });
            });
            row.add_suffix(&play);
            group.add(&row);
        }
        (group, seasonal)
    }

    /// Interface sounds: on or off, how loud, where they come from, and
    /// each one with a preview.
    fn sounds_page(self: &Rc<Self>) -> gtk::Box {
        use crate::sounds::SoundEvent;

        let page = page_box();
        page.append(&section_title("Sounds"));

        let general = adw::PreferencesGroup::new();
        general.add(&self.pref_switch(
            "Play Sounds",
            "Notification, call and voice sounds. They play on the speaker chosen on the Voice page.",
            |prefs| prefs.sounds_enabled,
            |prefs, on| prefs.sounds_enabled = on,
            "sounds_enabled",
        ));
        let volume_row = adw::ActionRow::builder().title("Volume").build();
        mark_declared(&volume_row, "sound_volume");
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        volume.set_value(f64::from(self.capture.borrow().sound_volume) * 100.0);
        volume.set_draw_value(true);
        volume.set_value_pos(gtk::PositionType::Right);
        volume.add_css_class("kc-setting-slider");
        volume.set_format_value_func(|_, value| format!("{value:.0}%"));
        volume.set_hexpand(true);
        volume.set_width_request(220);
        volume.set_valign(gtk::Align::Center);
        let app = self.clone();
        volume.connect_value_changed(move |scale| {
            let volume = (scale.value() / 100.0) as f32;
            app.update_prefs(|prefs| prefs.sound_volume = volume);
        });
        volume_row.add_suffix(&volume);
        general.add(&volume_row);

        // Soundboard sounds others (and you) play, on Discord's volume
        // curve; each person's own soundboard volume is in their menu.
        let board_row = adw::ActionRow::builder()
            .title("Soundboard Volume")
            .subtitle("How loud soundboard sounds play here. Each person's right-click menu has their own Soundboard Volume as well.")
            .subtitle_lines(0)
            .build();
        mark_declared(&board_row, "soundboard_volume");
        let board = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        board.set_value(
            (crate::volumes::gain_to_slider(f64::from(self.capture.borrow().soundboard_volume)) * 100.0).round(),
        );
        board.set_draw_value(true);
        board.set_value_pos(gtk::PositionType::Right);
        board.add_css_class("kc-setting-slider");
        board.set_format_value_func(|_, value| format!("{value:.0}%"));
        board.set_hexpand(true);
        board.set_width_request(220);
        board.set_valign(gtk::Align::Center);
        let app = self.clone();
        board.connect_value_changed(move |scale| {
            let gain = crate::volumes::slider_to_gain(scale.value() / 100.0) as f32;
            app.update_prefs(|prefs| prefs.soundboard_volume = gain);
        });
        board_row.add_suffix(&board);
        general.add(&board_row);
        page.append(&general);
        let (packs, seasonal) = self.sound_pack_group();
        page.append(&packs);

        let source = adw::PreferencesGroup::new();
        source.set_title("Discord's Sounds");
        source.set_description(Some(
            "Kubecord does not ship Discord's sounds: it downloads them from discord.com's public web app into its cache (no account details are sent). Until then, or if they cannot be found, short built-in tones play.",
        ));
        let status = adw::ActionRow::builder()
            .title("Downloaded Sounds")
            .subtitle(self.sounds.download.borrow().describe())
            .subtitle_lines(0)
            .build();
        let refresh = gtk::Button::with_label("Refresh Sounds");
        refresh.set_valign(gtk::Align::Center);
        refresh.set_tooltip_text(Some(
            "Looks up Discord's sounds again and downloads any that changed",
        ));
        let app = self.clone();
        refresh.connect_clicked(move |_| app.fetch_sounds(true));
        status.add_suffix(&refresh);
        source.add(&status);
        let folder = crate::sounds::override_dir();
        let own = adw::ActionRow::builder()
            .title("Your Own Sounds")
            .subtitle(format!(
                "A file named after a sound replaces it: {}/mention.ogg, for example (mp3, ogg, wav, flac or opus).",
                folder
                    .as_ref()
                    .map_or_else(|| "?".to_owned(), |dir| dir.display().to_string())
            ))
            .subtitle_lines(0)
            .build();
        let open = gtk::Button::with_label("Open Folder");
        open.set_valign(gtk::Align::Center);
        let window = self.window.clone();
        open.connect_clicked(move |_| {
            if let Some(dir) = &folder {
                let _ = std::fs::create_dir_all(dir);
                gtk::FileLauncher::new(Some(&gtk::gio::File::for_path(dir))).launch(
                    Some(&window),
                    None::<&gtk::gio::Cancellable>,
                    |_| {},
                );
            }
        });
        own.add_suffix(&open);
        source.add(&own);
        page.append(&source);

        let events = adw::PreferencesGroup::new();
        events.set_title("Each Sound");
        let mut rows = Vec::new();
        for event in SoundEvent::ALL {
            let row = adw::ActionRow::builder().title(event.title()).build();
            mark_declared_keys(&row, &[&format!("sound_volumes.{}", event.key()), "sounds_off"]);
            row.add_suffix(&self.sound_level_scale(event));
            row.add_suffix(&self.sound_preview_button(event));
            let switch = gtk::Switch::new();
            switch.set_valign(gtk::Align::Center);
            switch.set_active(
                !self
                    .capture
                    .borrow()
                    .sounds_off
                    .iter()
                    .any(|key| key == event.key()),
            );
            let app = self.clone();
            switch.connect_active_notify(move |switch| {
                let on = switch.is_active();
                app.update_prefs(|prefs| {
                    prefs.sounds_off.retain(|key| key != event.key());
                    if !on {
                        prefs.sounds_off.push(event.key().to_owned());
                    }
                });
            });
            row.add_suffix(&switch);
            row.set_activatable_widget(Some(&switch));
            events.add(&row);
            rows.push((event, row.downgrade()));
        }
        page.append(&events);

        // Each row says where its sound comes from, and follows downloads.
        let show_sources = {
            let app = Rc::downgrade(self);
            let seasonal = seasonal.downgrade();
            move || {
                if let Some(seasonal) = seasonal.upgrade() {
                    seasonal.set_subtitle(&crate::sounds::season_text());
                }
                let Some(app) = app.upgrade() else {
                    return false;
                };
                let mut alive = false;
                for (event, row) in &rows {
                    if let (Some(row), Some(source)) = (row.upgrade(), app.sound_source(*event)) {
                        alive = true;
                        row.set_subtitle(&format!("{} · {}", source.describe(), event.key()));
                    }
                }
                alive
            }
        };
        show_sources();
        let status = status.downgrade();
        self.sounds
            .on_change
            .borrow_mut()
            .push(Box::new(move |download| {
                let Some(status) = status.upgrade() else {
                    return false;
                };
                status.set_subtitle(&download.describe());
                show_sources()
            }));
        page
    }

    // -- chat ----------------------------------------------------------------

    /// How the server list is ordered.
    fn servers_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Server List"));

        let order = adw::PreferencesGroup::new();
        order.set_title("Order");
        order.set_description(Some(
            "Drag servers in the list to move them. Drop one on another to make a folder; right-click a folder to name or color it.",
        ));
        let keep = adw::SwitchRow::new();
        keep.set_title("Keep Sorted by Use");
        mark_declared(&keep, "auto_sort_servers");
        keep.set_subtitle(
            "The servers you open most go to the top, from Discord's record of the servers you open on any device and what you open here. \
             Each server gets a pin while this is on: pinned servers stay first, in the order you drag them. \
             The list re-sorts when you leave the window, and the order is saved to Discord at most every 10 minutes.",
        );
        keep.set_subtitle_lines(0);
        keep.set_active(self.capture.borrow().auto_sort_servers);
        let app = self.clone();
        keep.connect_active_notify(move |row| {
            app.update_prefs(|prefs| prefs.auto_sort_servers = row.is_active());
            if row.is_active() {
                app.ensure_server_usage();
                app.sort_servers(true);
            } else {
                app.render_guilds();
            }
        });
        order.add(&keep);

        let now = adw::ActionRow::new();
        now.set_title("Sort Now");
        now.set_subtitle("Put the list in order of use once, pinned servers first while sorting is on.");
        now.set_subtitle_lines(0);
        let sort = gtk::Button::with_label("Sort");
        sort.set_valign(gtk::Align::Center);
        let app = self.clone();
        sort.connect_clicked(move |_| {
            app.ensure_server_usage();
            app.sort_servers(true);
        });
        now.add_suffix(&sort);
        now.set_activatable_widget(Some(&sort));
        order.add(&now);
        page.append(&order);
        page
    }

    /// How messages look and what others see of your typing.
    fn chat_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Chat"));

        let typing = adw::PreferencesGroup::new();
        typing.set_title("Typing");
        let show = adw::SwitchRow::new();
        show.set_title("Show When You're Typing");
        show.set_subtitle(
            "Let others see that you're typing. Turn it off to type unseen. The eye button in the message box switches this too.",
        );
        show.set_subtitle_lines(0);
        show.set_active(self.capture.borrow().send_typing);
        let app = self.clone();
        show.connect_active_notify(move |row| app.set_send_typing(row.is_active()));
        typing.add(&show);
        page.append(&typing);

        let status = adw::PreferencesGroup::new();
        status.set_title("Status");
        let idle = adw::SwitchRow::new();
        idle.set_title("Go Idle When Away");
        mark_declared(&idle, "auto_idle");
        idle.set_subtitle(
            "After some time away from Kubecord, show as Idle until you come back, as Discord's own apps do. Only when you're Online.",
        );
        idle.set_subtitle_lines(0);
        idle.set_active(self.capture.borrow().auto_idle);
        status.add(&idle);
        let minutes = adw::SpinRow::with_range(1.0, 720.0, 1.0);
        minutes.set_title("Minutes Away");
        minutes.set_subtitle("How long away before showing as Idle. Discord's apps use 10.");
        mark_declared(&minutes, "idle_minutes");
        minutes.set_value(f64::from(self.capture.borrow().idle_minutes));
        minutes.set_sensitive(idle.is_active());
        let app = self.clone();
        minutes.connect_value_notify(move |row| {
            app.update_prefs(|prefs| prefs.idle_minutes = row.value() as u32);
            app.restart_away();
        });
        status.add(&minutes);
        let app = self.clone();
        let spin = minutes.clone();
        idle.connect_active_notify(move |row| {
            app.update_prefs(|prefs| prefs.auto_idle = row.is_active());
            spin.set_sensitive(row.is_active());
            app.away_changed();
        });
        page.append(&status);

        let time = adw::PreferencesGroup::new();
        time.set_title("Time");
        let clock = adw::SwitchRow::new();
        clock.set_title("Use 24-Hour Time");
        mark_declared(&clock, "use_24_hour_time");
        clock.set_subtitle("Show times as 17:58 instead of 5:58 PM.");
        clock.set_active(self.capture.borrow().use_24_hour);
        let app = self.clone();
        clock.connect_active_notify(move |row| {
            app.update_prefs(|prefs| prefs.use_24_hour = row.is_active());
            app.redraw_times();
        });
        time.add(&clock);
        page.append(&time);

        let history = adw::PreferencesGroup::new();
        history.set_title("History");
        let unload = adw::SwitchRow::new();
        unload.set_title("Unload Distant Messages");
        mark_declared(&unload, "unload_distant_messages");
        unload.set_subtitle(
            "Free memory by dropping messages far from where you are reading; they reload when you scroll back. Turn off to keep every message you scroll into view.",
        );
        unload.set_subtitle_lines(0);
        unload.set_active(self.capture.borrow().unload_distant_messages);
        let app = self.clone();
        unload.connect_active_notify(move |row| {
            app.update_prefs(|prefs| prefs.unload_distant_messages = row.is_active());
        });
        history.add(&unload);
        page.append(&history);

        let gifs = adw::PreferencesGroup::new();
        gifs.set_title("GIFs");
        let unfocused = adw::SwitchRow::new();
        unfocused.set_title("Animate GIFs While Unfocused");
        mark_declared(&unfocused, "animate_gifs_unfocused");
        unfocused.set_subtitle(
            "Keep GIFs moving when Kubecord is not the focused window. Off by default; GIFs pause when unfocused to save work.",
        );
        unfocused.set_subtitle_lines(0);
        unfocused.set_active(self.capture.borrow().animate_gifs_unfocused);
        let app = self.clone();
        unfocused.connect_active_notify(move |row| {
            let on = row.is_active();
            // Apply live (update_prefs only re-applies device settings).
            crate::animation::set_animate_unfocused(on);
            app.update_prefs(|prefs| prefs.animate_gifs_unfocused = on);
        });
        gifs.add(&unfocused);
        page.append(&gifs);
        page.append(&self.gif_search_group());

        let emoji = adw::PreferencesGroup::new();
        emoji.set_title("Emoji");
        let frequent = adw::SpinRow::with_range(0.0, f64::from(crate::composer::FREQUENT_EMOJI_MAX), 1.0);
        frequent.set_title("Frequently Used Emoji");
        mark_declared(&frequent, "frequent_emoji_count");
        frequent.set_subtitle(
            "How many of your most used emoji the emoji picker shows at its top. 0 hides them. Searching and :name: suggestions put your most used first either way.",
        );
        frequent.set_subtitle_lines(0);
        frequent.set_digits(0);
        frequent.set_value(f64::from(
            self.capture.borrow().frequent_emoji_count.min(crate::composer::FREQUENT_EMOJI_MAX),
        ));
        let app = self.clone();
        frequent.connect_value_notify(move |row| {
            let value = row.value().round().clamp(0.0, f64::from(crate::composer::FREQUENT_EMOJI_MAX)) as u32;
            if app.capture.borrow().frequent_emoji_count != value {
                app.update_prefs(|prefs| prefs.frequent_emoji_count = value);
            }
        });
        emoji.add(&frequent);
        page.append(&emoji);

        page.append(&self.spelling_group());
        page
    }

    /// Reading the writing in favourite GIFs, so that a search finds them.
    fn gif_search_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::new();
        group.set_title("GIF Search");
        let read = adw::SwitchRow::new();
        read.set_title("Read Captions in Favorite GIFs");
        mark_declared(&read, "gif_captions_paused");
        read.set_subtitle(
            "So that searching your favorites finds what a GIF says. Each is read once, on this computer, while the GIF menu is open. Off is the same as Pause there.",
        );
        read.set_subtitle_lines(0);
        read.set_active(!self.capture.borrow().gif_captions_paused);
        let app = self.clone();
        read.connect_active_notify(move |row| app.pause_gif_captions(!row.is_active()));
        group.add(&read);

        let fast = adw::SwitchRow::new();
        fast.set_title("Read Captions Faster");
        mark_declared(&fast, "gif_captions_fast");
        fast.set_subtitle("Many at once, on all of your processor, until all are read. Your computer may slow down meanwhile.");
        fast.set_subtitle_lines(0);
        fast.set_active(self.capture.borrow().gif_captions_fast);
        let app = self.clone();
        fast.connect_active_notify(move |row| app.hurry_gif_captions(row.is_active()));
        group.add(&fast);

        let kept = adw::ActionRow::new();
        kept.set_title("Captions Read");
        kept.set_subtitle_lines(0);
        let clear = gtk::Button::with_label("Clear Captions");
        clear.set_valign(gtk::Align::Center);
        let show = {
            let (kept, clear) = (kept.downgrade(), clear.downgrade());
            move || {
                let Some((kept, clear)) = kept.upgrade().zip(clear.upgrade()) else { return };
                let read = crate::gif_search::captions_read();
                let gifs = if read == 1 { "GIF" } else { "GIFs" };
                kept.set_subtitle(&format!("{read} {gifs}. Once cleared, they are read again the next time the GIF menu is open. Words you gave a GIF yourself stay."));
                clear.set_sensitive(read > 0);
            }
        };
        let shown = show.clone();
        kept.connect_map(move |_| shown());
        let app = Rc::downgrade(self);
        clear.connect_clicked(move |_| {
            crate::gif_captions::clear();
            if let Some(app) = app.upgrade() {
                app.gif_captions_changed();
            }
            show();
        });
        kept.add_suffix(&clear);
        group.add(&kept);
        group
    }

    /// The spell-check toggle and the manager for words added to the dictionary.
    fn spelling_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::new();
        group.set_title("Spelling");

        let check = adw::SwitchRow::new();
        check.set_title("Check Spelling");
        mark_declared(&check, "spellcheck");
        check.set_subtitle("Underline misspelled words in the message box as you type.");
        check.set_subtitle_lines(0);
        check.set_active(self.capture.borrow().spellcheck);
        let app = self.clone();
        check.connect_active_notify(move |row| {
            let on = row.is_active();
            crate::spelling::set_enabled(on);
            app.update_prefs(|prefs| prefs.spellcheck = on);
            app.recheck_spelling();
        });
        group.add(&check);

        // The words the user has taught the checker, each removable.
        let added = adw::ExpanderRow::new();
        added.set_title("Added Words");
        let tracked: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));

        // `repopulate` rebuilds the list; it is shared so the per-row remove
        // buttons (built inside it) can trigger a rebuild after they delete.
        let repopulate: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let builder: Rc<dyn Fn()> = {
            let added = added.clone();
            let tracked = tracked.clone();
            let app = self.clone();
            let repopulate = repopulate.clone();
            Rc::new(move || {
                for row in tracked.borrow_mut().drain(..) {
                    added.remove(&row);
                }
                let words = crate::spelling::custom_words();
                added.set_subtitle(&match words.len() {
                    0 => "None yet".to_owned(),
                    1 => "1 word".to_owned(),
                    n => format!("{n} words"),
                });
                for word in words {
                    let row = adw::ActionRow::new();
                    row.set_title(&glib::markup_escape_text(&word));
                    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
                    remove.add_css_class("flat");
                    remove.set_valign(gtk::Align::Center);
                    remove.set_tooltip_text(Some("Remove"));
                    let app = app.clone();
                    let repopulate = repopulate.clone();
                    let word = word.clone();
                    remove.connect_clicked(move |_| {
                        crate::spelling::remove_word(&word);
                        app.recheck_spelling();
                        if let Some(run) = repopulate.borrow().as_ref() {
                            run();
                        }
                    });
                    row.add_suffix(&remove);
                    added.add_row(&row);
                    tracked.borrow_mut().push(row);
                }
            })
        };
        *repopulate.borrow_mut() = Some(builder.clone());
        builder();

        // An entry to add a new word.
        let add = adw::EntryRow::new();
        add.set_title("Add a Word");
        add.set_show_apply_button(true);
        let app = self.clone();
        let builder_apply = builder.clone();
        add.connect_apply(move |entry| {
            let text = entry.text();
            let word = text.trim();
            if !word.is_empty() {
                crate::spelling::add_word(word);
                entry.set_text("");
                app.recheck_spelling();
                builder_apply();
            }
        });
        group.add(&add);
        group.add(&added);
        group
    }

    /// How far the User Volume slider in a person's menu goes.
    fn volume_boost_row(self: &Rc<Self>) -> adw::ActionRow {
        let current = self.capture.borrow().volume_boost_cap;
        self.number_row(
            "Maximum User Volume",
            "volume_boost_cap",
            "How far the User Volume slider in a person's right-click menu goes: 3× is 300% on the slider. Discord's own ends at 2×. Very high settings can distort people who are already loud.",
            crate::settings::VOLUME_BOOST,
            Some(current),
            |prefs, times| prefs.volume_boost_cap = times.unwrap_or(crate::settings::USUAL_BOOST),
        )
        .0
    }

    // -- theming -------------------------------------------------------------

    /// Light/dark and the typeface.
    /// The message logger: how long to keep the text and media of each kind
    /// of message, what the log holds, and clearing it.
    fn logger_page(self: &Rc<Self>) -> gtk::Box {
        use crate::logger::{Collect, Keep, KeepPair, LoggerPrefs};
        let page = page_box();
        page.append(&section_title("Message Logger"));

        let keep = adw::PreferencesGroup::new();
        keep.set_title("What to Keep");
        keep.set_description(Some(
            "Deleted messages stay in the chat, marked in red, for as long as they are kept here. Only messages Discord sends to Kubecord anyway are logged: nothing is fetched to log them. Media is copied when a message arrives, since Discord removes it with the message.",
        ));
        let labels: Vec<&str> = Keep::ALL.iter().map(|keep| keep.label()).collect();
        type Field = fn(&mut LoggerPrefs) -> &mut KeepPair;
        type CleanUp = fn(&mut Collect) -> &mut bool;
        let rows: [(&str, &str, Field, CleanUp); 6] = [
            (
                "Channels You're Viewing",
                "Messages in the channel open in Kubecord.",
                |prefs| &mut prefs.viewed,
                |collect| &mut collect.viewed,
            ),
            (
                "Messages That Would Notify",
                "Messages that would send you a notification, even while on Do Not Disturb.",
                |prefs| &mut prefs.notifying,
                |collect| &mut collect.notifying,
            ),
            (
                "Everything Else",
                "Every other message Discord sends to Kubecord.",
                |prefs| &mut prefs.other,
                |collect| &mut collect.other,
            ),
            (
                "Pinned Servers",
                "Messages in servers and folders pinned to the top of the server list: kept at least this long, longer if their kind above keeps them longer.",
                |prefs| &mut prefs.pinned_servers,
                |collect| &mut collect.pinned,
            ),
            (
                "Pinned DMs",
                "Messages in pinned DMs: kept at least this long, longer if their kind above keeps them longer.",
                |prefs| &mut prefs.pinned_dms,
                |collect| &mut collect.pinned,
            ),
            (
                "People in Pinned DMs",
                "Their messages in servers: kept at least this long.",
                |prefs| &mut prefs.pinned_people,
                |collect| &mut collect.pinned,
            ),
        ];
        for (title, subtitle, field, clean_up) in rows {
            let row = adw::ActionRow::new();
            let (kind, collect) = match title {
                "Channels You're Viewing" => ("viewed", "viewed"),
                "Messages That Would Notify" => ("notifying", "notifying"),
                "Pinned Servers" => ("pinned_servers", "pinned"),
                "Pinned DMs" => ("pinned_dms", "pinned"),
                "People in Pinned DMs" => ("pinned_people", "pinned"),
                _ => ("other", "other"),
            };
            mark_declared_keys(&row, &[&format!("logger.{kind}"), &format!("logger.collect.{collect}")]);
            row.set_title(title);
            row.set_subtitle(subtitle);
            row.set_subtitle_lines(0);
            let current = *field(&mut self.capture.borrow_mut().logger);
            for (heading, text) in [("Text", true), ("Media", false)] {
                let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
                column.set_valign(gtk::Align::Center);
                let caption = crate::widgets::label(heading, &["caption", "dim-label"]);
                caption.set_xalign(0.0);
                column.append(&caption);
                let choice = gtk::DropDown::from_strings(&labels);
                // One width, so the columns line up from row to row.
                choice.set_size_request(132, -1);
                let chosen = if text { current.text } else { current.media };
                choice.set_selected(Keep::ALL.iter().position(|keep| *keep == chosen).unwrap_or(0) as u32);
                let app = self.clone();
                choice.connect_selected_notify(move |choice| {
                    let Some(keep) = Keep::ALL.get(choice.selected() as usize).copied() else {
                        return;
                    };
                    app.update_prefs(|prefs| {
                        let pair = field(&mut prefs.logger);
                        if text {
                            pair.text = keep;
                        } else {
                            pair.media = keep;
                        }
                    });
                });
                column.append(&choice);
                row.add_suffix(&column);
            }
            // Whether the size limits may remove this kind.
            let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
            column.set_valign(gtk::Align::Center);
            let caption = gtk::Label::new(Some("Clean Up"));
            caption.add_css_class("caption");
            caption.add_css_class("dim-label");
            column.append(&caption);
            let check = gtk::CheckButton::new();
            check.set_halign(gtk::Align::Center);
            check.set_tooltip_text(Some(if collect == "pinned" {
                "Let the size limits remove messages in pinned servers and DMs when the log is too big (only after everything else). One setting for both."
            } else {
                "Let the size limits remove these when the log is too big"
            }));
            check.set_active(*clean_up(&mut self.capture.borrow_mut().logger.collect));
            let app = self.clone();
            check.connect_toggled(move |check| {
                let on = check.is_active();
                app.update_prefs(|prefs| *clean_up(&mut prefs.logger.collect) = on);
            });
            column.append(&check);
            row.add_suffix(&column);
            keep.add(&row);
        }
        page.append(&keep);

        // People with their own times (set from the cog on their profile).
        let people = adw::PreferencesGroup::new();
        people.set_title("People");
        people.set_description(Some(
            "People whose messages have their own times, set with the cog on their profile. These win over the rules above.",
        ));
        let rules: Vec<(String, crate::logger::KeepPair)> =
            self.capture.borrow().logger_people.iter().map(|(id, rule)| (id.clone(), *rule)).collect();
        if rules.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No one yet");
            row.add_css_class("dim-label");
            people.add(&row);
        }
        for (id, rule) in rules {
            let Ok(user) = id.parse::<kc_core::Snowflake>() else { continue };
            let name = self
                .with_session(|session| {
                    session.store.read(|state| state.users.get(&user).map(|person| person.display_name().to_owned()))
                })
                .flatten()
                .unwrap_or_else(|| format!("User {id}"));
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&name));
            row.set_subtitle(&crate::person_settings::describe(rule));
            let edit = gtk::Button::from_icon_name("emblem-system-symbolic");
            edit.add_css_class("flat");
            edit.set_valign(gtk::Align::Center);
            edit.set_tooltip_text(Some("Change"));
            let app = self.clone();
            let shown = name.clone();
            edit.connect_clicked(move |_| app.show_person_settings(user, &shown));
            row.add_suffix(&edit);
            let remove = gtk::Button::from_icon_name("user-trash-symbolic");
            remove.add_css_class("flat");
            remove.set_valign(gtk::Align::Center);
            remove.set_tooltip_text(Some("Back to the usual rules"));
            let app = self.clone();
            let (group, gone) = (people.clone(), row.clone());
            remove.connect_clicked(move |_| {
                app.set_person_rule(user, None);
                group.remove(&gone);
            });
            row.add_suffix(&remove);
            people.add(&row);
        }
        page.append(&people);

        let limits = adw::PreferencesGroup::new();
        limits.set_title("Size Limits");
        limits.set_description(Some(
            "Past a limit, attachments go first, the largest first, until none are left to drop; only then text, oldest first: everything else before messages that would notify, those before channels you were viewing, and pinned servers and DMs last. Only kinds with Clean Up on are removed.",
        ));
        type Limit = fn(&mut LoggerPrefs) -> &mut u32;
        // (title, subtitle, setting, step in MB)
        let sizes: [(&str, &str, Limit, f64); 4] = [
            (
                "Media per Message",
                "Kept from one message; the largest attachments are left out first.",
                |prefs| &mut prefs.per_message_mb,
                1.0,
            ),
            (
                "Per Week",
                "The most the log may hold of what arrived in the last week.",
                |prefs| &mut prefs.week_cap_mb,
                256.0,
            ),
            (
                "Per Month",
                "The most the log may hold of what arrived in the last month.",
                |prefs| &mut prefs.month_cap_mb,
                256.0,
            ),
            (
                "Per Year",
                "The most the log may hold of what arrived in the last year.",
                |prefs| &mut prefs.year_cap_mb,
                1024.0,
            ),
        ];
        for (title, subtitle, limit, step) in sizes {
            let row = adw::ActionRow::new();
            mark_declared(
                &row,
                match title {
                    "Media per Message" => "logger.per_message_mb",
                    "Per Week" => "logger.week_cap_mb",
                    "Per Month" => "logger.month_cap_mb",
                    _ => "logger.year_cap_mb",
                },
            );
            row.set_title(title);
            row.set_subtitle(subtitle);
            row.set_subtitle_lines(0);
            let spin = gtk::SpinButton::with_range(0.0, 10_000_000.0, step);
            spin.set_digits(0);
            spin.set_valign(gtk::Align::Center);
            spin.set_width_chars(9);
            spin.set_numeric(false);
            // Shown as "No limit", "500 MB" or "2 GB"; typed the same way.
            spin.connect_output(|spin| {
                spin.set_text(&crate::logger::size_text(spin.value().round().max(0.0) as u32));
                glib::Propagation::Stop
            });
            spin.connect_input(|spin| crate::logger::parse_size(&spin.text()).map(|mb| Ok(f64::from(mb))));
            spin.set_value(f64::from(*limit(&mut self.capture.borrow_mut().logger)));
            let app = self.clone();
            spin.connect_value_changed(move |spin| {
                let value = spin.value().round().max(0.0) as u32;
                app.update_prefs(|prefs| *limit(&mut prefs.logger) = value);
            });
            row.add_suffix(&spin);
            row.set_activatable_widget(Some(&spin));
            limits.add(&row);
        }
        page.append(&limits);

        let log = adw::PreferencesGroup::new();
        log.set_title("Log");
        let held = adw::ActionRow::new();
        held.set_title("Logged");
        let show_stats = {
            let held = held.clone();
            move || {
                let (all, deleted, bytes) = crate::logger::stats();
                held.set_subtitle(&format!(
                    "{all} messages, {deleted} deleted, {} of media",
                    crate::markdown::format_size(bytes)
                ));
            }
        };
        show_stats();
        let clear = gtk::Button::with_label("Clear Log…");
        clear.add_css_class("destructive-action");
        clear.set_valign(gtk::Align::Center);
        let app = self.clone();
        clear.connect_clicked(move |button| {
            let dialog = adw::AlertDialog::new(
                Some("Clear the Message Log?"),
                Some("Every logged message and its media is removed, and deleted messages shown from the log disappear."),
            );
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("clear", "Clear Log");
            dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
            let show_stats = show_stats.clone();
            let app = app.clone();
            dialog.connect_response(Some("clear"), move |_, _| {
                crate::logger::clear();
                show_stats();
                app.redraw_times();
            });
            dialog.present(Some(button));
        });
        held.add_suffix(&clear);
        log.add(&held);
        page.append(&log);
        page
    }

    // -- activity mods ---------------------------------------------------------

    fn activity_mods_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Activity Mods"));
        let folder = crate::activity_mods::mods_dir();
        let folder_text = folder.as_ref().map_or_else(
            || "the mods folder".to_owned(),
            |dir| dir.display().to_string(),
        );

        let developer = adw::PreferencesGroup::new();
        developer.set_title("Developer");
        developer.add(&self.pref_switch(
            "Web Inspector",
            "Inspect an Activity's page, console and network from its window (the Inspector button, or right-click → Inspect Element). Applies to Activities opened after.",
            |prefs| prefs.activity_inspector,
            |prefs, on| prefs.activity_inspector = on,
            "activity_inspector",
        ));
        page.append(&developer);

        let mods = adw::PreferencesGroup::new();
        mods.set_title("Mods");
        mods.set_description(Some(&format!(
            "Scripts and styles from {folder_text}, run inside the Activities each mod names. A mod can do anything the Activity can, with your sign-in to it: switch on only mods you wrote or read. Applies to Activities opened after, or on Reload with Mods in an Activity's window."
        )));
        let open = gtk::Button::from_icon_name("folder-open-symbolic");
        open.add_css_class("flat");
        open.set_valign(gtk::Align::Center);
        open.set_tooltip_text(Some("Open the Mods Folder"));
        let app = self.clone();
        open.connect_clicked(move |button| {
            let Some(dir) = crate::activity_mods::mods_dir() else {
                return;
            };
            if let Err(error) = std::fs::create_dir_all(&dir) {
                app.set_status(&format!("Could not make the mods folder: {error}"));
                return;
            }
            let window = button.root().and_downcast::<gtk::Window>();
            crate::widgets::open_uri(
                window.as_ref(),
                &glib::filename_to_uri(&dir, None).unwrap_or_default(),
            );
        });
        mods.set_header_suffix(Some(&open));

        let (found, broken) = crate::activity_mods::discover();
        if found.is_empty() && broken.is_empty() {
            let none = adw::ActionRow::new();
            none.set_title("No Mods Yet");
            none.set_subtitle(
                "Put a folder (or a symlink to one) in the mods folder with a mod.json naming the mod, the Activities it runs in, and its scripts and styles.",
            );
            none.set_subtitle_lines(0);
            mods.add(&none);
        }
        mark_declared(&mods, "enabled_activity_mods");
        for found in found {
            let row = adw::SwitchRow::new();
            row.set_title(&found.name);
            let runs_in = if found.activities.iter().any(|activity| activity == "*") {
                "Every Activity".to_owned()
            } else {
                found
                    .activities
                    .iter()
                    .map(|id| {
                        id.parse()
                            .ok()
                            .and_then(crate::activities::known_app_name)
                            .unwrap_or_else(|| id.clone())
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut subtitle = format!("{runs_in} · {}", found.id);
            if !found.description.is_empty() {
                subtitle = format!("{}\n{subtitle}", found.description);
            }
            row.set_subtitle(&subtitle);
            row.set_subtitle_lines(0);
            row.set_active(
                self.capture
                    .borrow()
                    .enabled_activity_mods
                    .contains(&found.id),
            );
            let app = self.clone();
            let id = found.id.clone();
            row.connect_active_notify(move |row| {
                let on = row.is_active();
                app.update_prefs(|prefs| {
                    prefs.enabled_activity_mods.retain(|enabled| *enabled != id);
                    if on {
                        prefs.enabled_activity_mods.push(id.clone());
                        prefs.enabled_activity_mods.sort();
                    }
                });
            });
            mods.add(&row);
        }
        for problem in broken {
            let row = adw::ActionRow::new();
            row.set_title(&problem.id);
            row.set_subtitle(&format!("Not a usable mod: {}", problem.reason));
            row.set_subtitle_lines(0);
            row.add_css_class("error");
            mods.add(&row);
        }
        page.append(&mods);
        page
    }

    /// What other people's Nitro shows of them, each with its switch.
    fn nitro_page(self: &Rc<Self>) -> gtk::Box {
        type Get = fn(&CapturePreferences) -> bool;
        type Set = fn(&mut CapturePreferences, bool);
        let page = page_box();
        page.append(&section_title("Nitro"));
        let about = crate::widgets::label("How people with Nitro look in Kubecord. You do not need Nitro yourself to see any of it.", &["dim-label"]);
        about.set_ellipsize(gtk::pango::EllipsizeMode::None);
        about.set_wrap(true);
        page.append(&about);
        let groups: [(&str, &[(&str, &str, Get, Set, &str)]); 3] = [
            (
                "Profiles",
                &[
                    ("Profile Colors", "Profiles in the two colors their owner picked, the Message button too.", |prefs| prefs.profile_colors, |prefs, on| prefs.profile_colors = on, "profile_colors"),
                    ("Profile Effects", "What plays over a profile when it opens, and goes on while it is open.", |prefs| prefs.profile_effects, |prefs, on| prefs.profile_effects = on, "profile_effects"),
                    ("Profile Frames", "The frame around a profile, which can stick out of it.", |prefs| prefs.profile_frames, |prefs, on| prefs.profile_frames = on, "profile_frames"),
                    ("Profile Banners", "The picture across the top of a profile. Off, there is a plain color.", |prefs| prefs.profile_banners, |prefs, on| prefs.profile_banners = on, "profile_banners"),
                    ("Animated Banners", "Banners that move. Off, they show their first picture.", |prefs| prefs.moving_banners, |prefs, on| prefs.moving_banners = on, "moving_banners"),
                    ("Profile Background Image", "The faded picture behind the whole profile, made from their banner.", |prefs| prefs.profile_backdrop, |prefs, on| prefs.profile_backdrop = on, "profile_backdrop"),
                ],
            ),
            (
                "Avatars",
                &[
                    ("Animated Avatars", "Avatars that move do so while you point at someone and while they talk.", |prefs| prefs.moving_avatars, |prefs, on| prefs.moving_avatars = on, "moving_avatars"),
                    ("Avatar Decorations", "The frames and ornaments around avatars.", |prefs| prefs.avatar_decorations, |prefs, on| prefs.avatar_decorations = on, "avatar_decorations"),
                ],
            ),
            (
                "Names",
                &[
                    ("Name Fonts", "Names in the font their owner picked with Nitro. The fonts are fetched once from discord.com's public web app (no account details are sent).", |prefs| prefs.name_fonts, |prefs, on| prefs.name_fonts = on, "name_fonts"),
                    ("Name Colors and Effects", "Names that go through several colors. In a server they are the role's; the full effect plays in the profile.", |prefs| prefs.name_effects, |prefs, on| prefs.name_effects = on, "name_effects"),
                    ("Server Tags", "The tag of the server someone represents, after their name. Click one to see the server.", |prefs| prefs.server_tags, |prefs, on| prefs.server_tags = on, "server_tags"),
                    ("Role Icons", "The picture or emoji of someone's highest role that has one, after their name in chat.", |prefs| prefs.role_icons, |prefs, on| prefs.role_icons = on, "role_icons"),
                ],
            ),
        ];
        for (title, rows) in groups {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            for (title, subtitle, get, set, key) in rows {
                let row = self.pref_switch(title, subtitle, *get, *set, key);
                let app = self.clone();
                row.connect_active_notify(move |_| app.names_changed());
                group.add(&row);
            }
            page.append(&group);
        }
        page
    }

    fn theming_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Theming"));

        let motion = adw::PreferencesGroup::new();
        motion.set_title("Motion");
        motion.add(&self.pref_switch(
            "Animations",
            "Menus, pages and effects move as they open and change. Off keeps everything still (your system's reduce-motion setting is always followed).",
            |prefs| prefs.animations,
            |prefs, on| prefs.animations = on,
            "animations",
        ));
        motion.add(&self.pref_choice(
            "Speed",
            "Clicks never wait for it.",
            &crate::motion::MOTION_SPEEDS,
            |prefs| prefs.motion_speed,
            |prefs, speed| prefs.motion_speed = speed,
            "motion_speed",
        ));
        motion.add(&self.pref_choice(
            "Drag Wobble",
            "What you drag swings from the pointer.",
            &crate::motion::DRAG_WOBBLES,
            |prefs| prefs.drag_wobble,
            |prefs, wobble| prefs.drag_wobble = wobble,
            "drag_wobble",
        ));
        motion.add(&self.pref_switch(
            "Springy Buttons",
            "Buttons give when pressed and spring back.",
            |prefs| prefs.button_motion,
            |prefs, on| prefs.button_motion = on,
            "button_motion",
        ));
        motion.add(&self.pref_switch(
            "Arrivals",
            "People joining a voice channel slide in, reactions pop and new messages fade in.",
            |prefs| prefs.arrival_motion,
            |prefs, on| prefs.arrival_motion = on,
            "arrival_motion",
        ));
        motion.add(&self.pref_switch(
            "Smooth Scrolling",
            "A mouse wheel's steps glide instead of jumping. Touchpads already scroll smoothly. Needs Animations on.",
            |prefs| prefs.smooth_scrolling,
            |prefs, on| prefs.smooth_scrolling = on,
            "smooth_scrolling",
        ));
        let speed = self.capture.borrow().middle_click_speed;
        let speed = self.number_row(
            "Middle-Click Scroll Speed",
            "middle_click_speed",
            "The top speed when you middle-click and move far from the mark, 1× being a browser's. Close to the mark it stays slow. Default 2×.",
            crate::autoscroll::SPEED,
            Some(speed),
            |prefs, times| prefs.middle_click_speed = times.unwrap_or(crate::autoscroll::USUAL_SPEED),
        );
        motion.add(&speed.0);

        let colors = adw::PreferencesGroup::new();
        colors.set_title("Colors");
        let follow = adw::SwitchRow::new();
        follow.set_title("Follow System Color Scheme");
        mark_declared(&follow, "follow_system_scheme");
        follow.set_subtitle(
            "Use your system's libadwaita colors and its light or dark preference. Off, Kubecord uses Discord's own colors.",
        );
        follow.set_subtitle_lines(0);
        follow.set_active(self.capture.borrow().follow_system_scheme);
        let scheme = adw::ComboRow::new();
        scheme.set_title("Discord Theme");
        mark_declared_keys(
            &scheme,
            &[
                "dark_scheme",
                "discord_dark_theme",
                "classic_discord_colors",
            ],
        );
        scheme.set_subtitle(
            "Discord's own colors, used while not following the system's. Classic is how Discord looked before its 2025 redesign.",
        );
        scheme.set_subtitle_lines(0);
        let names: Vec<&str> = theme::DISCORD_THEMES
            .iter()
            .map(|(_, name)| *name)
            .collect();
        scheme.set_model(Some(&gtk::StringList::new(&names)));
        let current = theme::DiscordTheme::of(&self.capture.borrow());
        scheme.set_selected(
            theme::DISCORD_THEMES
                .iter()
                .position(|(choice, _)| *choice == current)
                .unwrap_or(0) as u32,
        );
        scheme.set_sensitive(!self.capture.borrow().follow_system_scheme);
        let app = self.clone();
        let picker = scheme.clone();
        follow.connect_active_notify(move |row| {
            let on = row.is_active();
            picker.set_sensitive(!on);
            app.update_prefs(|prefs| prefs.follow_system_scheme = on);
        });
        let app = self.clone();
        scheme.connect_selected_notify(move |row| {
            let Some((choice, _)) = theme::DISCORD_THEMES.get(row.selected() as usize) else {
                return;
            };
            app.update_prefs(|prefs| choice.store(prefs));
        });
        colors.add(&follow);
        colors.add(&scheme);
        page.append(&colors);
        let icons = adw::PreferencesGroup::new();
        icons.set_title("Icons");
        let square = adw::SwitchRow::new();
        square.set_title("Square Icons");
        mark_declared(&square, "square_icons");
        square.set_subtitle("People's and servers' pictures are squares with rounded corners instead of circles.");
        square.set_subtitle_lines(0);
        square.set_active(self.capture.borrow().square_icons);
        let app = self.clone();
        square.connect_active_notify(move |row| {
            let on = row.is_active();
            app.update_prefs(|prefs| prefs.square_icons = on);
            theme::apply_square_icons(on);
        });
        icons.add(&square);
        page.append(&icons);
        page.append(&motion);

        // The desktop behind the window, showing through its background.
        let window = adw::PreferencesGroup::new();
        window.set_title("Window");
        let see_through = adw::SwitchRow::new();
        see_through.set_title("Transparent Background");
        mark_declared(&see_through, "transparent_background");
        see_through.set_subtitle(crate::platform::TRANSPARENCY_TEXT);
        see_through.set_subtitle_lines(0);
        see_through.set_active(self.capture.borrow().transparent_background);
        let opacity = adw::SpinRow::with_range(1.0, 100.0, 1.0);
        opacity.set_title("Background Opacity");
        mark_declared(&opacity, "background_opacity");
        opacity.set_subtitle("Percent: 100 is solid, lower lets more of what is behind through.");
        opacity.set_subtitle_lines(0);
        opacity.set_digits(0);
        opacity.set_value(f64::from(self.capture.borrow().background_opacity.clamp(1, 100)));
        opacity.set_sensitive(self.capture.borrow().transparent_background);
        let app = self.clone();
        let amount = opacity.clone();
        see_through.connect_active_notify(move |row| {
            let on = row.is_active();
            amount.set_sensitive(on);
            app.update_prefs(|prefs| prefs.transparent_background = on);
        });
        let app = self.clone();
        opacity.connect_value_notify(move |row| {
            let value = row.value().round().clamp(1.0, 100.0) as u8;
            if app.capture.borrow().background_opacity != value {
                app.update_prefs(|prefs| prefs.background_opacity = value);
            }
        });
        let border = self.pref_choice(
            "Border Fix",
            "Some compositors, like niri and Tethum, paint their border behind the whole window. Automatic uses the fix only there.",
            &crate::settings::BORDER_FIX,
            |prefs| prefs.border_fix,
            |prefs, fix| prefs.border_fix = fix,
            "border_fix",
        );
        window.add(&see_through);
        window.add(&opacity);
        border.set_visible(crate::platform::HAS_BORDER_FIX);
        window.add(&border);
        page.append(&window);

        let text = adw::PreferencesGroup::new();
        text.set_title("Text and Size");
        let size = f64::from(self.capture.borrow().interface_size);
        let size = self.number_row(
            "Interface Size",
            "interface_size",
            "Text, icons and pictures alike. Automatic is the size your system asks for.",
            crate::interface_size::PERCENT,
            Some(size),
            |prefs, size| prefs.interface_size = size.unwrap_or(0.0).round() as u16,
        );
        text.add(&size.0);
        let font = adw::SwitchRow::new();
        font.set_title("Use Discord's Font");
        mark_declared(&font, "discord_font");
        font.set_subtitle(
            "gg sans, as in the official app. Kubecord does not ship it: turning this on downloads it once from discord.com's public web app into the cache (no account details are sent).",
        );
        font.set_subtitle_lines(0);
        font.set_active(self.capture.borrow().discord_font);
        let app = self.clone();
        font.connect_active_notify(move |row| {
            let on = row.is_active();
            app.update_prefs(|prefs| prefs.discord_font = on);
            app.apply_discord_font(on);
        });
        text.add(&font);
        let emoji = adw::SwitchRow::new();
        emoji.set_title("Use Discord's Emoji");
        mark_declared(&emoji, "discord_emoji");
        emoji.set_subtitle(
            "Draw emoji with Discord's own artwork, fetched from Discord as needed, instead of your system's emoji font.",
        );
        emoji.set_subtitle_lines(0);
        emoji.set_active(self.capture.borrow().discord_emoji);
        let app = self.clone();
        emoji.connect_active_notify(move |row| {
            let on = row.is_active();
            app.update_prefs(|prefs| prefs.discord_emoji = on);
            app.apply_discord_emoji(on);
        });
        text.add(&emoji);
        page.append(&text);
        page
    }

    // -- advanced ------------------------------------------------------------

    /// Discord's checks for the official app, and what kubecord logs.
    /// Account safety: the limits on actions Discord's spam filter
    /// watches. Switching them off asks, behind a warning that must be
    /// acknowledged.
    fn safety_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::new();
        group.set_title("Account Safety");
        group.set_description(Some(
            "Discord bans accounts its spam filter catches, and treats third-party apps like Kubecord with less leniency. These limits keep you to a safe pace.",
        ));
        let limits = adw::SwitchRow::new();
        limits.set_title("Safety Limits");
        mark_declared(&limits, "safety_limits");
        limits.set_subtitle(
            "Asks before, and then stops, opening many new DMs (3 in 10 minutes; at most 5 an hour, 10 a day), sending many friend requests (3 in 10 minutes; at most 5 an hour, 15 a day), starting groups (2 an hour), joining servers (2 in 10 minutes; at most 3 an hour, 10 a day, and asks right after logging in), and sending the same message to several channels.",
        );
        limits.set_subtitle_lines(0);
        let on = self.capture.borrow().safety_limits;
        limits.set_active(on);

        let off_warning = adw::ActionRow::builder()
            .title("Safety limits are off")
            .subtitle("Nothing stops actions that can get your account banned.")
            .build();
        off_warning.add_css_class("error");
        off_warning.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        off_warning.set_visible(!on);

        // Set while the switch is put back after a cancelled warning.
        let reverting = Rc::new(std::cell::Cell::new(false));
        let app = self.clone();
        let warning = off_warning.clone();
        limits.connect_active_notify(move |row| {
            if reverting.get() {
                return;
            }
            if row.is_active() {
                app.update_prefs(|prefs| prefs.safety_limits = true);
                warning.set_visible(false);
                return;
            }
            let dialog = adw::AlertDialog::new(
                Some("Turn Off Safety Limits?"),
                Some(
                    "Your account could be permanently banned.\n\nDiscord bans accounts that open many new DMs, send many friend requests or join many servers quickly, and it gives third-party apps like Kubecord less benefit of the doubt. The Cordless client's developer was banned this way. A banned account cannot be recovered, along with its servers, friends and messages.\n\nWith the limits off, nothing in Kubecord will stop you.",
                ),
            );
            let understood = gtk::CheckButton::with_label("I understand my account may be permanently banned");
            dialog.set_extra_child(Some(&understood));
            dialog.add_responses(&[("cancel", "Keep Limits On"), ("off", "Turn Off")]);
            dialog.set_response_appearance("off", adw::ResponseAppearance::Destructive);
            dialog.set_response_enabled("off", false);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            let weak = dialog.downgrade();
            understood.connect_toggled(move |check| {
                if let Some(dialog) = weak.upgrade() {
                    dialog.set_response_enabled("off", check.is_active());
                }
            });
            let answered = app.clone();
            let row = row.clone();
            let reverting = reverting.clone();
            let warning = warning.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "off" {
                    answered.update_prefs(|prefs| prefs.safety_limits = false);
                    warning.set_visible(true);
                } else {
                    reverting.set(true);
                    row.set_active(true);
                    reverting.set(false);
                }
            });
            dialog.present(Some(&app.window));
        });
        group.add(&limits);
        group.add(&off_warning);
        // Development aid: KUBECORD_SAFETY_OFF flips the switch, showing the
        // warning.
        if std::env::var_os("KUBECORD_SAFETY_OFF").is_some() {
            let limits = limits.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || limits.set_active(false));
        }
        group
    }

    fn advanced_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Advanced"));
        page.append(&self.safety_group());

        // Compatibility: how kubecord handles the checks Discord makes for
        // the official app.
        let group = adw::PreferencesGroup::new();
        group.set_title("Captchas");
        group.set_description(Some(
            "Discord sometimes asks for a captcha, for example before it sends a friend request.",
        ));
        let in_app = adw::SwitchRow::new();
        in_app.set_title("Solve Captchas in Kubecord");
        mark_declared(&in_app, "captcha_in_app");
        in_app.set_subtitle(if crate::captcha::AVAILABLE {
            "Show the captcha here and send the request again once it is solved. When this is off, or the captcha fails, you can finish in your browser instead."
        } else {
            "This build of Kubecord was made without the captcha view, so captchas are finished in your browser."
        });
        in_app.set_active(crate::captcha::AVAILABLE && self.capture.borrow().captcha_in_app);
        in_app.set_sensitive(crate::captcha::AVAILABLE);
        let app = self.clone();
        in_app.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.captcha_in_app = active);
        });
        group.add(&in_app);

        let test_row = adw::ActionRow::builder()
            .title("Test the Captcha View")
            .subtitle("Opens a test captcha that always passes. Nothing is sent to Discord.")
            .build();
        let test = gtk::Button::with_label("Test");
        test.set_valign(gtk::Align::Center);
        test.set_sensitive(crate::captcha::AVAILABLE);
        let app = self.clone();
        test.connect_clicked(move |_| app.test_captcha());
        test_row.add_suffix(&test);
        group.add(&test_row);
        page.append(&group);

        #[cfg(windows)]
        {
            let group = adw::PreferencesGroup::new();
            group.set_title("Drawing");
            let on_card = adw::SwitchRow::new();
            on_card.set_title("Draw on the Graphics Card");
            mark_declared(&on_card, "draw_on_card");
            on_card.set_subtitle(
                "Faster. Turn it off if the window has black edges or looks wrong. Changes when Kubecord next starts.",
            );
            on_card.set_active(self.capture.borrow().draw_on_card);
            let app = self.clone();
            on_card.connect_active_notify(move |row| {
                let active = row.is_active();
                app.update_prefs(|prefs| prefs.draw_on_card = active);
                crate::platform::try_card_again();
            });
            group.add(&on_card);
            page.append(&group);
        }

        // Debug: the log helps work out what went wrong in a call. It stays
        // on this computer.
        let group = adw::PreferencesGroup::new();
        group.set_title("Log File");
        let path = crate::logging::path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "unavailable".to_owned());
        group.set_description(Some(&format!(
            "{path}\nEach launch starts a new log and keeps the one before. It never holds tokens or message text.",
        )));

        let to_file = adw::SwitchRow::new();
        to_file.set_title("Write a Log File");
        mark_declared(&to_file, "log_to_file");
        to_file.set_subtitle(
            "Small: about 200 KB for an hour of calls with video. Off writes nothing.",
        );
        to_file.set_subtitle_lines(0);
        to_file.set_active(self.capture.borrow().log_to_file);
        let app = self.clone();
        to_file.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.log_to_file = active);
        });
        group.add(&to_file);

        let detailed = adw::SwitchRow::new();
        detailed.set_title("Detailed Media Logging");
        mark_declared(&detailed, "log_detailed");
        detailed.set_subtitle(&format!(
            "Also records every frame and packet event in calls. Large: tens of megabytes an hour. Only while chasing a problem. The newest {} MB are kept either way.",
            crate::logging::MAX_BYTES / (1024 * 1024)
        ));
        detailed.set_subtitle_lines(0);
        detailed.set_active(self.capture.borrow().log_detailed);
        let app = self.clone();
        detailed.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.log_detailed = active);
        });
        group.add(&detailed);

        let diagnostics = adw::SwitchRow::new();
        diagnostics.set_title("Performance Diagnostics");
        mark_declared(&diagnostics, "log_diagnostics");
        diagnostics.set_subtitle(
            "Logs when the interface stalls and how long the sidebar takes to redraw, to track down a hitch. Harmless and off by default.",
        );
        diagnostics.set_subtitle_lines(0);
        diagnostics.set_active(self.capture.borrow().log_diagnostics);
        let app = self.clone();
        diagnostics.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.log_diagnostics = active);
        });
        group.add(&diagnostics);

        let size = adw::ActionRow::builder().title("This Run's Log").build();
        let show_size = {
            let size = size.clone();
            move || {
                let bytes = crate::logging::written();
                size.set_subtitle(&if bytes < 1024 * 1024 {
                    format!("{} KB so far", bytes.div_ceil(1024))
                } else {
                    format!("{:.1} MB so far", bytes as f64 / (1024.0 * 1024.0))
                });
            }
        };
        show_size();
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.add_css_class("flat");
        refresh.set_valign(gtk::Align::Center);
        refresh.set_tooltip_text(Some("Refresh"));
        refresh.connect_clicked(move |_| show_size());
        size.add_suffix(&refresh);
        let open = gtk::Button::with_label("Open Folder");
        open.set_valign(gtk::Align::Center);
        let window = self.window.clone();
        open.connect_clicked(move |_| {
            if let Some(path) = crate::logging::path() {
                gtk::FileLauncher::new(Some(&gtk::gio::File::for_path(path)))
                    .open_containing_folder(Some(&window), None::<&gtk::gio::Cancellable>, |_| {});
            }
        });
        size.add_suffix(&open);
        #[cfg(windows)]
        {
            let copy = gtk::Button::with_label("Copy to Desktop");
            copy.set_valign(gtk::Align::Center);
            copy.set_tooltip_text(Some("Makes \"Kubecord log.txt\", to send to somebody who helps you"));
            let app = self.clone();
            copy.connect_clicked(move |_| match crate::logging::copy_to_desktop() {
                Ok(_) => app.tell("\"Kubecord log.txt\" is on your desktop.", 5),
                Err(error) => app.tell(&format!("Could not copy the log: {error}"), 5),
            });
            size.add_suffix(&copy);
        }
        let copy = gtk::Button::with_label("Copy Both as File");
        copy.set_valign(gtk::Align::Center);
        copy.set_tooltip_text(Some("Copies this run's log and the last one's as one file, to paste into a chat"));
        let app = self.clone();
        copy.connect_clicked(move |_| {
            let copied =
                crate::logging::copy_to_share().and_then(|path| crate::platform::copy_file(&app.window, &path));
            match copied {
                Ok(()) => app.tell("Log file copied. Paste it into a chat to send it.", 5),
                Err(error) => app.tell(&format!("Could not copy the log: {error}"), 5),
            }
        });
        size.add_suffix(&copy);
        group.add(&size);
        for (title, subtitle, run) in [
            ("Copy This Run's Log", "What was written since Kubecord started, as text", crate::logging::Run::This),
            ("Copy Last Run's Log", "The run before this one, as after a crash or a restart", crate::logging::Run::Last),
        ] {
            let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
            let copy = gtk::Button::with_label("Copy");
            copy.set_valign(gtk::Align::Center);
            let app = self.clone();
            copy.connect_clicked(move |_| app.copy_log(run));
            row.add_suffix(&copy);
            row.set_activatable_widget(Some(&copy));
            group.add(&row);
        }
        page.append(&group);
        page
    }

    /// Puts the log of `run` on the clipboard.
    fn copy_log(self: &Rc<Self>, run: crate::logging::Run) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let read = gtk::gio::spawn_blocking(move || crate::logging::text_of(run)).await;
            let whose = if run == crate::logging::Run::This { "This run's" } else { "The last run's" };
            match read {
                Ok(Ok((text, cut))) => {
                    app.window.clipboard().set_text(&text);
                    let part = if cut { " Only its newest 1 MB: \"Copy Both as File\" has all of it." } else { "" };
                    app.tell(&format!("{whose} log is copied.{part}"), 5);
                }
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => app.tell(&format!("{whose} log is empty or was not kept."), 5),
                Ok(Err(error)) => app.tell(&format!("Could not copy the log: {error}"), 5),
                Err(_) => app.tell("Could not copy the log.", 5),
            }
        });
    }

    fn account_page(self: &Rc<Self>, dialog: &adw::Dialog) -> gtk::Box {
        let page = page_box();
        let user = self
            .with_session(|session| {
                session
                    .store
                    .read(|state| state.me.clone())
                    .or_else(|| session.user.clone())
            })
            .flatten();
        let Some(user) = user else {
            page.append(&gtk::Label::new(Some("Not signed in")));
            return page;
        };

        let name = user.display_name().to_owned();
        let avatar = adw::Avatar::new(80, Some(&name), true);
        // Fetched once it is seen: the search builds this page unseen.
        let picture = cdn::user_avatar(user.id, user.avatar.as_deref(), 128);
        let app = Rc::downgrade(self);
        avatar.connect_map(move |avatar| {
            if let Some(app) = app.upgrade()
                && avatar.custom_image().is_none()
            {
                app.images.set_avatar(avatar, &picture);
            }
        });
        let display = gtk::Label::new(Some(&name));
        display.set_xalign(0.0);
        display.add_css_class("title-2");
        let handle = gtk::Label::new(Some(&format!("@{}", user.username)));
        handle.set_xalign(0.0);
        handle.add_css_class("dim-label");
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_valign(gtk::Align::Center);
        names.set_hexpand(true);
        names.append(&display);
        names.append(&handle);
        let edit = gtk::Button::with_label("Edit User Profile");
        edit.add_css_class("suggested-action");
        edit.set_valign(gtk::Align::Center);
        let app = self.clone();
        let parent = dialog.clone();
        edit.connect_clicked(move |_| {
            parent.close();
            app.edit_profile_dialog();
        });
        let banner = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        banner.add_css_class("card");
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        inner.set_margin_top(16);
        inner.set_margin_bottom(16);
        inner.set_margin_start(16);
        inner.set_margin_end(16);
        inner.set_hexpand(true);
        inner.append(&avatar);
        inner.append(&names);
        inner.append(&edit);
        banner.append(&inner);
        page.append(&section_title("Account Info"));
        page.append(&banner);

        let info = adw::PreferencesGroup::new();
        let row = adw::ActionRow::builder()
            .title("Display Name")
            .subtitle(name.as_str())
            .build();
        info.add(&row);
        let row = adw::ActionRow::builder()
            .title("Username")
            .subtitle(user.username.as_str())
            .build();
        info.add(&row);
        info.add(&revealable_row(
            "Email",
            user.email.as_deref(),
            mask_email,
            "You haven't added an email address.",
        ));
        info.add(&revealable_row(
            "Phone Number",
            user.phone.as_deref(),
            mask_phone,
            "You haven't added a phone number.",
        ));
        page.append(&info);

        let security = adw::PreferencesGroup::new();
        security.set_title("Password &amp; Security");
        let mfa = adw::ActionRow::builder()
            .title("Multi-Factor Authentication")
            .subtitle(match user.mfa_enabled {
                Some(true) => "Enabled",
                Some(false) => "Not enabled",
                None => "Unknown",
            })
            .build();
        security.add(&mfa);
        let devices = adw::ActionRow::builder()
            .title("Devices")
            .subtitle("Where your account is logged in. Log out devices you don't recognize.")
            .build();
        let show = gtk::Button::with_label("Show");
        show.set_valign(gtk::Align::Center);
        let app = self.clone();
        show.connect_clicked(move |_| app.show_devices());
        devices.add_suffix(&show);
        devices.set_activatable_widget(Some(&show));
        security.add(&devices);
        page.append(&security);

        let note = gtk::Label::new(Some(
            "Email, phone and password are changed in the official Discord app or website.",
        ));
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        page.append(&note);
        page
    }

    // -- voice & video -------------------------------------------------------

    fn voice_page(self: &Rc<Self>, panel: &Rc<Panel>) -> gtk::Box {
        let page = page_box();
        let current = self.capture.borrow().clone();

        // Voice: devices side by side, volumes under them, then the test.
        page.append(&section_title("Voice Settings"));
        let (inputs, outputs) = kc_media::devices::known();
        let (input_names, input_dd) = device_dropdown(
            inputs
                .iter()
                .map(|device| (device.name.clone(), device.label.clone())),
            &current.input_device,
        );
        let (output_names, output_dd) = device_dropdown(
            outputs
                .iter()
                .map(|device| (device.name.clone(), device.label.clone())),
            &current.output_device,
        );
        let input_volume = volume_scale(current.input_volume);
        let output_volume = volume_scale(current.output_volume);

        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(20);
        grid.set_row_spacing(6);
        grid.attach(&field_label("Microphone", &input_dd), 0, 0, 1, 1);
        grid.attach(&field_label("Speaker", &output_dd), 1, 0, 1, 1);
        grid.attach(&input_dd, 0, 1, 1, 1);
        grid.attach(&output_dd, 1, 1, 1, 1);
        let volume_heading = field_label("Microphone Volume", &input_volume);
        volume_heading.set_margin_top(12);
        grid.attach(&volume_heading, 0, 2, 1, 1);
        let volume_heading = field_label("Speaker Volume", &output_volume);
        volume_heading.set_margin_top(12);
        grid.attach(&volume_heading, 1, 2, 1, 1);
        grid.attach(&input_volume, 0, 3, 1, 1);
        grid.attach(&output_volume, 1, 3, 1, 1);
        page.append(&grid);

        let (test_row, mic_test) = self.mic_test_row(&panel.mic_test);
        page.append(&test_row);
        let voice_note = gtk::Label::new(Some(
            "Mic Test plays your microphone back to you as a call would send it. Microphone and volume changes apply right away, also in a call; a new speaker is used from the next call.",
        ));
        voice_note.set_xalign(0.0);
        voice_note.set_wrap(true);
        voice_note.add_css_class("dim-label");
        voice_note.add_css_class("caption");
        page.append(&voice_note);

        mark_declared(&input_dd, "input_device");
        mark_declared(&output_dd, "output_device");
        mark_declared(&input_volume, "input_volume");
        mark_declared(&output_volume, "output_volume");
        let app = self.clone();
        let state = panel.clone();
        let names = input_names.clone();
        let button = mic_test.clone();
        input_dd.connect_selected_notify(move |dropdown| {
            let name = names
                .get(dropdown.selected() as usize)
                .cloned()
                .unwrap_or_default();
            app.update_prefs(|prefs| prefs.input_device = name);
            restart_mic_test(&app, &state, &button);
        });
        let app = self.clone();
        let state = panel.clone();
        let names = output_names.clone();
        let button = mic_test.clone();
        output_dd.connect_selected_notify(move |dropdown| {
            let name = names
                .get(dropdown.selected() as usize)
                .cloned()
                .unwrap_or_default();
            app.update_prefs(|prefs| prefs.output_device = name);
            restart_mic_test(&app, &state, &button);
        });
        let app = self.clone();
        input_volume.connect_value_changed(move |scale| {
            let volume = (scale.value() / 100.0) as f32;
            app.update_prefs(|prefs| prefs.input_volume = volume);
        });
        let app = self.clone();
        output_volume.connect_value_changed(move |scale| {
            let volume = (scale.value() / 100.0) as f32;
            app.update_prefs(|prefs| prefs.output_volume = volume);
        });

        page.append(&self.sensitivity_group(panel, "Start Mic Test above, or join a call, to see your level."));
        page.append(&self.processing_group());
        page.append(&self.connection_section());

        let people = adw::PreferencesGroup::new();
        people.set_title("Other People");
        people.add(&self.volume_boost_row());
        page.append(&people);
        page
    }

    /// The button that plays the microphone back, with a meter beside it.
    pub(crate) fn mic_test_row(self: &Rc<Self>, testing: &Testing) -> (gtk::Box, gtk::Button) {
        let mic_test = gtk::Button::with_label("Mic Test");
        mic_test.add_css_class("suggested-action");
        mic_test.set_size_request(140, -1);
        let meter = gtk::LevelBar::new();
        meter.set_mode(gtk::LevelBarMode::Discrete);
        meter.set_min_value(0.0);
        meter.set_max_value(METER_BLOCKS);
        meter.set_hexpand(true);
        meter.set_valign(gtk::Align::Center);
        meter.add_css_class("kc-meter");
        // One colour for every block, like Discord's meter.
        for offset in [
            gtk::LEVEL_BAR_OFFSET_LOW,
            gtk::LEVEL_BAR_OFFSET_HIGH,
            gtk::LEVEL_BAR_OFFSET_FULL,
        ] {
            meter.remove_offset_value(Some(offset));
        }
        let test_row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        test_row.set_margin_top(14);
        test_row.append(&mic_test);
        test_row.append(&meter);
        let app = self.clone();
        let testing = testing.clone();
        mic_test.connect_clicked(move |button| {
            if testing.borrow_mut().take().is_some() {
                button.set_label("Mic Test");
                return;
            }
            start_mic_test(&app, &testing, button, &meter);
        });
        (test_row, mic_test)
    }

    /// Input sensitivity: automatic, or a threshold slider drawn over a
    /// live level meter, so you can see where your voice sits.
    ///
    /// The meter runs while `panel` is there; without a level, `hint` says
    /// how to get one.
    pub(crate) fn sensitivity_group<T: 'static>(self: &Rc<Self>, panel: &Rc<T>, hint: &str) -> adw::PreferencesGroup {
        let current = self.capture.borrow().clone();
        let group = adw::PreferencesGroup::new();
        group.set_title("Input Sensitivity");
        group.set_description(Some(
            "Only sound above the line is sent; your speaking ring lights with it. The bar shows your microphone while you talk in a call or during Mic Test: green is sent, amber is not.",
        ));

        let auto = adw::SwitchRow::new();
        mark_declared_keys(&auto, &["auto_input_sensitivity", "input_threshold_db"]);
        auto.set_title("Automatically Determine Input Sensitivity");
        auto.set_subtitle("Kubecord learns how loud your room is and sends what rises above it.");
        auto.set_subtitle_lines(0);
        auto.set_active(current.auto_input_sensitivity);
        group.add(&auto);

        let meter = gtk::DrawingArea::new();
        meter.set_content_height(SENSITIVITY_HEIGHT);
        meter.set_hexpand(true);
        meter.set_valign(gtk::Align::Center);
        let scale = gtk::Scale::with_range(
            gtk::Orientation::Horizontal,
            f64::from(crate::settings::THRESHOLD_MIN_DB),
            f64::from(crate::settings::THRESHOLD_MAX_DB),
            1.0,
        );
        scale.add_css_class("kc-sensitivity");
        scale.set_value(f64::from(current.input_threshold_db));
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Right);
        scale.add_css_class("kc-setting-slider");
        scale.set_format_value_func(|_, value| format!("{value:.0} dB"));
        scale.set_hexpand(true);
        scale.set_tooltip_text(Some("Sound quieter than this is not sent"));
        scale.set_sensitive(!current.auto_input_sensitivity);
        // The meter is drawn under the slider, lined up with its track.
        let stack = gtk::Overlay::new();
        stack.set_child(Some(&meter));
        stack.add_overlay(&scale);
        stack.set_measure_overlay(&scale, true);
        let hint = gtk::Label::new(Some(hint));
        hint.set_xalign(0.0);
        hint.set_wrap(true);
        hint.add_css_class("dim-label");
        hint.add_css_class("caption");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.set_margin_top(10);
        column.set_margin_bottom(10);
        column.set_margin_start(12);
        column.set_margin_end(12);
        column.append(&stack);
        column.append(&hint);
        let row = adw::PreferencesRow::new();
        row.set_activatable(false);
        // Not shown with a child of its own: for the settings search.
        row.set_title("Sensitivity Threshold");
        row.set_child(Some(&column));
        group.add(&row);

        let shown = Rc::new(Cell::new(MeterShown::default()));
        {
            let shown = shown.clone();
            let scale = scale.clone();
            let auto = auto.clone();
            meter.set_draw_func(move |area, cr, width, height| {
                draw_sensitivity(
                    area,
                    cr,
                    width,
                    height,
                    shown.get(),
                    &scale,
                    auto.is_active(),
                );
            });
        }
        let app = self.clone();
        let redraw = meter.clone();
        scale.connect_value_changed(move |scale| {
            let threshold = scale.value() as f32;
            app.update_prefs(|prefs| prefs.input_threshold_db = threshold);
            redraw.queue_draw();
        });
        let app = self.clone();
        let target = scale.clone();
        let redraw = meter.clone();
        auto.connect_active_notify(move |row| {
            let active = row.is_active();
            target.set_sensitive(!active);
            app.update_prefs(|prefs| prefs.auto_input_sensitivity = active);
            redraw.queue_draw();
        });

        // Follow the microphone while the panel is open.
        let alive = Rc::downgrade(panel);
        let meter = meter.downgrade();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let (Some(_panel), Some(meter)) = (alive.upgrade(), meter.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if !meter.is_mapped() {
                return glib::ControlFlow::Continue;
            }
            let level = demo_level().or_else(kc_media::processing::input_level);
            hint.set_visible(level.is_none());
            let mut now = shown.get();
            now.follow(level);
            shown.set(now);
            meter.queue_draw();
            glib::ControlFlow::Continue
        });
        group
    }

    /// Noise suppression, echo cancellation and automatic gain.
    /// How other people's sound is buffered before it plays: the trade
    /// between delay and sound that holds up when the network or this
    /// computer is uneven.
    /// Connection: how your microphone is sent (the first tab) and how
    /// other people's sound is held before it plays.
    fn connection_section(self: &Rc<Self>) -> gtk::Box {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let heading = gtk::Label::new(Some("Connection"));
        heading.add_css_class("heading");
        heading.set_xalign(0.0);
        section.append(&heading);
        let tabs = gtk::Stack::new();
        tabs.set_vhomogeneous(false);
        crate::motion::fade_pages(&tabs);
        tabs.add_titled(&self.sending_group(), Some("mic"), "Your Mic");
        tabs.add_titled(&self.playback_group(), Some("others"), "Hearing Others");
        tabs.set_visible_child_name("mic");
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&tabs));
        switcher.set_halign(gtk::Align::Start);
        section.append(&switcher);
        section.append(&tabs);
        section
    }

    /// How your microphone is sent, for a weak or overloaded connection.
    fn sending_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        use crate::settings::{SEND_BITRATE, SEND_LOSS};
        let current = self.capture.borrow().clone();
        let group = adw::PreferencesGroup::new();
        group.set_description(Some(
            "How your voice is sent. If others say you cut out or sound robotic, raise Loss Protection first; if your upload is slow or busy, lower the Bitrate. Changes apply at once, also in a call.",
        ));
        let (bitrate_row, bitrate) = self.number_row(
            "Bitrate",
            "send_bitrate_kbps",
            "How much data your voice uses. Lower sends less on a slow or busy connection, at some cost to clarity. Default: the voice channel's own, as Discord does.",
            SEND_BITRATE,
            Some(current.send_bitrate_kbps.into()),
            |prefs, kbps| prefs.send_bitrate_kbps = kbps.unwrap_or(0.0).round() as u32,
        );
        group.add(&bitrate_row);
        let (loss_row, loss) = self.number_row(
            "Loss Protection",
            "send_loss_percent",
            "Puts recovery data in each packet so listeners can rebuild ones your connection loses, planned for this much loss. More protects better and leaves a little less for the voice itself. Default 10%.",
            SEND_LOSS,
            Some(current.send_loss_percent.into()),
            |prefs, percent| prefs.send_loss_percent = percent.unwrap_or(0.0).round() as u32,
        );
        group.add(&loss_row);
        let reset = gtk::Button::with_label("Reset");
        reset.add_css_class("flat");
        reset.set_valign(gtk::Align::Center);
        reset.set_tooltip_text(Some("Puts these back to their defaults."));
        let defaults = kc_media::audio::Sending::DEFAULT;
        reset.connect_clicked(move |_| {
            bitrate.set(Some(defaults.bitrate_kbps.into()));
            loss.set(Some(defaults.loss_percent.into()));
        });
        group.set_header_suffix(Some(&reset));
        group
    }

    fn playback_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        use crate::settings::{LATE_SOUND_WAIT, PLAYBACK_BUFFER, PLAYBACK_MAX, PLAYBACK_SETTLE, milliseconds, seconds};
        let current = self.capture.borrow().clone();
        let group = adw::PreferencesGroup::new();
        group.set_description(Some(
            "How other people's sound is held before it plays. If people sound robotic or choppy while your computer is busy, raise Starting Buffer or Wait for Late Sound; lower them for less delay on a fast, quiet machine. Changes apply at once, also in a call.",
        ));

        let (buffer_row, buffer) = self.number_row(
            "Starting Buffer",
            "playback_buffer_ms",
            "Sound collected before someone's speech starts playing. More rides out longer hiccups, at the cost of that much delay. Default 60 ms.",
            PLAYBACK_BUFFER,
            Some(current.playback_buffer_ms.into()),
            |prefs, ms| prefs.playback_buffer_ms = ms.unwrap_or(0.0).round() as u32,
        );
        group.add(&buffer_row);

        let (wait_row, wait) = self.number_row(
            "Wait for Late Sound",
            "late_sound_wait_ms",
            "When sound arrives late, usually because your computer is busy, wait this long for it instead of skipping it. Each wait adds a little delay that settles again. Off makes up the missing sound and throws the late sound away, which sounds robotic under load. Default 40 ms.",
            LATE_SOUND_WAIT,
            Some(current.late_sound_wait_ms.into()),
            |prefs, ms| prefs.late_sound_wait_ms = ms.unwrap_or(0.0).round() as u32,
        );
        group.add(&wait_row);

        let (settle_row, settle) = self.number_row(
            "Settle Back After",
            "playback_settle_ms",
            "Once sound has arrived steadily this long, delay added by waiting is shed again, a packet at a time. Never keeps it until the person pauses. Default 2 s.",
            PLAYBACK_SETTLE,
            Some(seconds(current.playback_settle_ms)),
            |prefs, time| prefs.playback_settle_ms = milliseconds(time),
        );
        group.add(&settle_row);

        let (max_row, max) = self.number_row(
            "Maximum Delay",
            "playback_buffer_max_ms",
            "When more than this has piled up, playback skips ahead to the Starting Buffer to catch up. Default 300 ms.",
            PLAYBACK_MAX,
            Some(current.playback_buffer_max_ms.into()),
            |prefs, ms| prefs.playback_buffer_max_ms = ms.unwrap_or(0.0).round() as u32,
        );
        group.add(&max_row);

        let reset = gtk::Button::with_label("Reset");
        reset.add_css_class("flat");
        reset.set_valign(gtk::Align::Center);
        reset.set_tooltip_text(Some("Puts these four back to their defaults."));
        let defaults = kc_media::receive::Buffering::DEFAULT;
        reset.connect_clicked(move |_| {
            // Each row's own handler saves its value.
            buffer.set(Some(defaults.target_ms.into()));
            wait.set(Some(defaults.late_wait_ms.into()));
            settle.set(Some(seconds(defaults.settle_ms)));
            max.set(Some(defaults.max_ms.into()));
        });
        group.set_header_suffix(Some(&reset));
        group
    }

    /// A row with a number to type or step, saved by `save`.
    fn number_row(
        self: &Rc<Self>,
        title: &str,
        key: &str,
        subtitle: &str,
        kind: crate::number::Number,
        current: Option<f64>,
        save: impl Fn(&mut CapturePreferences, Option<f64>) + 'static,
    ) -> (adw::ActionRow, crate::number::NumberBox) {
        let number = crate::number::NumberBox::new(kind, current);
        let row = crate::video_setup::setting_row(title, number.widget());
        mark_declared(&row, key);
        row.set_subtitle(subtitle);
        row.set_subtitle_lines(0);
        row.set_activatable_widget(Some(number.widget()));
        let app = self.clone();
        number.on_change(move |value| app.update_prefs(|prefs| save(prefs, value)));
        (row, number)
    }

    /// What removes the noise, and how much of it.
    pub(crate) fn add_noise_rows(self: &Rc<Self>, group: &adw::PreferencesGroup) {
        use crate::settings::{NOISE_OFF, NOISE_SUPPRESSION};
        let (chosen, strength) = {
            let prefs = self.capture.borrow();
            (prefs.noise_suppression, prefs.strength())
        };
        let noise = gtk::DropDown::from_strings(&NOISE_SUPPRESSION);
        noise.set_selected(chosen);
        let (noise_row, explained) = explained_row("Noise Suppression", &noise);
        mark_declared(&noise, "noise_suppression");
        let about = |chosen: u32| match chosen {
            1 => "Light. Only takes out steady noise, such as a fan.",
            2 => "Also silences keyboards and clicks between your words. Music is cut.",
            3 => "Takes out almost any noise and keeps your voice.",
            4 => "DeepFilterNet first, then RNNoise on what is left. Does the most. Music is cut.",
            _ => "Your microphone is sent with everything it hears.",
        };
        explained.set_label(about(chosen));
        group.add(&noise_row);

        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        scale.set_value(strength.into());
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Right);
        scale.set_format_value_func(|_, value| format!("{value:.0}%"));
        scale.add_css_class("kc-setting-slider");
        scale.set_size_request(260, -1);
        let (row, explained_strength) = explained_row("Suppression Strength", &scale);
        mark_declared(&scale, "noise_strength");
        explained_strength.set_label("Lower leaves some of the noise, and more of your voice as it is.");
        row.set_visible(chosen != NOISE_OFF);
        group.add(&row);

        let app = self.clone();
        let slider = scale.clone();
        noise.connect_selected_notify(move |noise| {
            let chosen = noise.selected();
            app.update_prefs(|prefs| prefs.noise_suppression = chosen);
            explained.set_label(about(chosen));
            row.set_visible(chosen != NOISE_OFF);
            // Until one is set, each has its own.
            let strength = app.capture.borrow().strength();
            slider.set_value(strength.into());
        });
        let app = self.clone();
        scale.connect_value_changed(move |scale| {
            let strength = scale.value().round() as u32;
            if app.capture.borrow().strength() != strength {
                app.update_prefs(|prefs| prefs.noise_strength = Some(strength));
            }
        });
    }

    fn processing_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let current = self.capture.borrow().clone();
        let group = adw::PreferencesGroup::new();
        group.set_title("Voice Processing");
        group.set_description(Some(
            "Applied to your microphone before it is sent, and in Mic Test. Changes apply at once, also in a call.",
        ));

        group.add(&self.pref_switch(
            "Mono Audio",
            "Sends your voice as one channel, the same in both ears; turn it off to send stereo. Stereo is for a stereo microphone, an instrument or music. Stereo shares the same bitrate, so raise that too if it sounds thin.",
            |prefs| prefs.mono_microphone,
            |prefs, on| prefs.mono_microphone = on,
            "mono_microphone",
        ));

        self.add_noise_rows(&group);

        let echo = adw::SwitchRow::new();
        echo.set_title("Echo Cancellation");
        mark_declared(&echo, "echo_cancellation");
        echo.set_subtitle(
            "Keeps others from hearing themselves when you use speakers. Not needed with headphones. Works in calls (it listens to the call's sound).",
        );
        echo.set_subtitle_lines(0);
        echo.set_active(current.echo_cancellation);
        let app = self.clone();
        echo.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.echo_cancellation = active);
        });
        group.add(&echo);

        let gain = adw::SwitchRow::new();
        gain.set_title("Automatic Gain Control");
        mark_declared(&gain, "auto_gain_control");
        gain.set_subtitle(
            "Evens out your volume when you move closer to or away from the microphone.",
        );
        gain.set_subtitle_lines(0);
        gain.set_active(current.auto_gain_control);
        let app = self.clone();
        gain.connect_active_notify(move |row| {
            let active = row.is_active();
            app.update_prefs(|prefs| prefs.auto_gain_control = active);
        });
        group.add(&gain);
        group
    }

    fn video_page(
        self: &Rc<Self>,
        panel: &Rc<Panel>,
        camera_frame: &gtk::Overlay,
        screen_frame: &gtk::Overlay,
        camera_dropdown: &gtk::DropDown,
    ) -> gtk::Box {
        let page = page_box();
        let current = self.capture.borrow().clone();

        // The two test boxes, a source choice under each, then the stream
        // quality settings.
        page.append(&section_title("Video Settings"));
        let share_dd = gtk::DropDown::from_strings(&SHARE_SOURCES);
        share_dd.set_selected(current.share_source.min(2));
        let camera_column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        camera_column.append(camera_frame);
        camera_column.append(&field_label("Camera", camera_dropdown));
        camera_column.append(camera_dropdown);
        mark_declared(camera_dropdown, "camera");
        let screen_column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        screen_column.append(screen_frame);
        screen_column.append(&field_label("Screen Share", &share_dd));
        screen_column.append(&share_dd);
        mark_declared(&share_dd, "share_source");
        let previews = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        previews.set_homogeneous(true);
        previews.append(&camera_column);
        previews.append(&screen_column);
        page.append(&previews);

        let app = self.clone();
        let state = panel.clone();
        panel.camera.button.connect_clicked(move |_| {
            if state.camera.running() {
                state.camera.stop();
            } else {
                start_camera_test(&app, &state);
            }
        });
        let app = self.clone();
        let state = panel.clone();
        panel.screen.button.connect_clicked(move |_| {
            if state.screen.running() {
                state.screen.stop();
            } else {
                start_screen_test(&app, &state);
            }
        });
        let app = self.clone();
        let state = panel.clone();
        camera_dropdown.connect_selected_notify(move |dropdown| {
            if state.refilling.get() {
                return;
            }
            let name = match dropdown.selected() {
                0 => String::new(),
                _ => dropdown_text(dropdown),
            };
            app.update_prefs(|prefs| prefs.camera = name);
            if state.camera.running() {
                state.camera.stop();
                start_camera_test(&app, &state);
            }
        });
        let app = self.clone();
        share_dd.connect_selected_notify(move |dropdown| {
            let source = dropdown.selected();
            app.update_prefs(|prefs| prefs.share_source = source);
        });
        // Until the portal lists the cameras, show the saved choice.
        if !current.camera.is_empty() {
            panel.refilling.set(true);
            if let Some(model) = camera_dropdown.model().and_downcast::<gtk::StringList>() {
                model.append(&current.camera);
                camera_dropdown.set_selected(1);
            }
            panel.refilling.set(false);
        }

        let preview_group = adw::PreferencesGroup::new();
        let self_preview = adw::SwitchRow::new();
        self_preview.set_title("Preview My Camera and Stream");
        self_preview.set_subtitle(
            "Show your own video in calls. Turning it off saves work on a slow machine. You can also right-click your own tile in a call.",
        );
        self_preview.set_active(current.self_preview);
        let app = self.clone();
        self_preview.connect_active_notify(move |row| app.set_self_preview(row.is_active()));
        preview_group.add(&self_preview);
        page.append(&preview_group);
        page.append(&self.stream_preview_group());

        page.append(&self.stream_quality_section());
        page
    }

    /// Resolution, framerate and the rest of the capture settings, the
    /// Advanced expander, and the button that resets them.
    fn stream_quality_section(self: &Rc<Self>) -> gtk::Box {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
        section.set_margin_top(8);
        let current = self.capture.borrow().clone();
        let app = self.clone();
        let apply: Apply = Rc::new(move |change| app.update_prefs(|prefs| change(prefs)));
        let controls = quality_controls(&current, QualityFor::Settings, apply);

        let quality = adw::PreferencesGroup::new();
        quality.set_title("Stream Quality");
        quality.set_description(Some(
            "Used the next time you turn on your camera or go live.",
        ));
        let rows = controls.rows.iter().cloned();
        for row in rows.chain(controls.advanced.iter().map(|row| row.clone().upcast())) {
            if let Some(titled) = row.downcast_ref::<adw::PreferencesRow>() {
                mark_declared_keys(&row, video_setting_keys(&titled.title()));
            }
        }
        for row in &controls.rows {
            quality.add(row);
        }
        section.append(&quality);

        let advanced = adw::PreferencesGroup::new();
        let expander = adw::ExpanderRow::new();
        expander.set_title("Advanced");
        expander.set_subtitle("Recovery from lost packets");
        for row in &controls.advanced {
            expander.add_row(row);
        }
        advanced.add(&expander);
        section.append(&advanced);

        let reset = gtk::Button::with_label("Reset Video Settings");
        reset.add_css_class("destructive-action");
        reset.set_halign(gtk::Align::Start);
        reset.set_tooltip_text(Some(
            "Puts resolution, framerate, bitrate, delay, encoder and the advanced settings back to their defaults.",
        ));
        let app = self.clone();
        let show = controls.show;
        reset.connect_clicked(move |_| {
            app.update_prefs(CapturePreferences::reset_video);
            // Clone first: the widgets' handlers borrow the preferences.
            let prefs = app.capture.borrow().clone();
            show(&prefs);
            app.set_status("Video settings reset to defaults");
        });
        section.append(&reset);
        section
    }

    /// Asks the camera portal for the cameras and fills the dropdown.
    fn load_cameras(self: &Rc<Self>, panel: &Rc<Panel>, dropdown: &gtk::DropDown) {
        let panel = panel.clone();
        let dropdown = dropdown.clone();
        spawn_local(
            self,
            kc_media::portal::request_cameras(),
            move |app, result| {
                let access = match result {
                    Ok(Some(access)) => access,
                    Ok(None) => return,
                    Err(error) => {
                        tracing::debug!(%error, "camera list for settings");
                        return;
                    }
                };
                let saved = app.capture.borrow().camera.clone();
                let mut names = vec!["Ask Every Time".to_owned()];
                names.extend(access.cameras.iter().map(|camera| camera.name.clone()));
                if !saved.is_empty() && !names.contains(&saved) {
                    names.push(saved.clone());
                }
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                panel.refilling.set(true);
                dropdown.set_model(Some(&gtk::StringList::new(&refs)));
                let index = names
                    .iter()
                    .position(|name| !saved.is_empty() && *name == saved)
                    .unwrap_or(0);
                dropdown.set_selected(index as u32);
                panel.refilling.set(false);
                *panel.cameras.borrow_mut() = Some(access);
            },
        );
    }
}

fn start_mic_test(
    app: &Rc<AppState>,
    testing: &Testing,
    button: &gtk::Button,
    meter: &gtk::LevelBar,
) {
    match MicTest::start() {
        Ok(test) => {
            *testing.borrow_mut() = Some(test);
            button.set_label("Stop Testing");
        }
        Err(error) => {
            app.set_status(&format!("Mic test: {error}"));
            return;
        }
    }
    // Follow the level until the test stops or the panel goes away.
    let testing = Rc::downgrade(testing);
    let meter = meter.clone();
    let shown = Cell::new(0.0f64);
    glib::timeout_add_local(Duration::from_millis(40), move || {
        let Some(testing) = testing.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let peak = match testing.borrow().as_ref() {
            Some(test) => test.take_peak(),
            None => {
                meter.set_value(0.0);
                return glib::ControlFlow::Break;
            }
        };
        // -60 dBFS to 0 dBFS across the meter, falling back gently.
        let level = if peak > 0.0 {
            ((20.0 * f64::from(peak).log10() + 60.0) / 60.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let level = level.max(shown.get() * 0.85);
        shown.set(level);
        meter.set_value(level * METER_BLOCKS);
        glib::ControlFlow::Continue
    });
}

/// A device change applies to a running mic test straight away.
fn restart_mic_test(app: &Rc<AppState>, panel: &Rc<Panel>, button: &gtk::Button) {
    if panel.mic_test.borrow_mut().take().is_none() {
        return;
    }
    match MicTest::start() {
        Ok(test) => *panel.mic_test.borrow_mut() = Some(test),
        Err(error) => {
            button.set_label("Mic Test");
            app.set_status(&format!("Mic test: {error}"));
        }
    }
}

fn start_camera_test(app: &Rc<AppState>, panel: &Rc<Panel>) {
    let access = panel.cameras.borrow().clone();
    let wanted = app.capture.borrow().camera.clone();
    let settings = app.capture.borrow().video_settings();
    start_camera_preview(
        app,
        &panel.camera,
        access,
        CameraPick::Named(wanted),
        settings,
    );
}

fn start_screen_test(app: &Rc<AppState>, panel: &Rc<Panel>) {
    let settings = app.capture.borrow().video_settings();
    start_screen_preview(app, &panel.screen, ShareSources::current(), settings);
}

// -- input sensitivity -------------------------------------------------------

/// Height of the input sensitivity meter.
const SENSITIVITY_HEIGHT: i32 = 14;

/// What the sensitivity meter shows, smoothed for the eye.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MeterShown {
    /// The level drawn (dBFS), or `None` with nothing to show.
    level: Option<f32>,
    open: bool,
    /// Where automatic sensitivity currently draws its line.
    auto_threshold: Option<f32>,
}

impl MeterShown {
    /// Rises at once, falls back gently, so speech is easy to follow.
    fn follow(&mut self, sample: Option<kc_media::processing::InputLevel>) {
        let Some(sample) = sample else {
            *self = Self::default();
            return;
        };
        let fallen = self.level.map_or(sample.level_db, |level| level - 1.5);
        self.level = Some(sample.level_db.max(fallen));
        self.open = sample.open;
        self.auto_threshold = Some(sample.threshold_db);
    }
}

/// Where `db` falls across the meter, from 0 to 1.
fn meter_fraction(db: f32) -> f64 {
    let min = crate::settings::THRESHOLD_MIN_DB;
    let max = crate::settings::THRESHOLD_MAX_DB;
    f64::from(((db - min) / (max - min)).clamp(0.0, 1.0))
}

/// Draws the level under the slider's track: amber up to the threshold,
/// green past it, with a line at the threshold in use.
fn draw_sensitivity(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
    shown: MeterShown,
    scale: &gtk::Scale,
    automatic: bool,
) {
    // Line the meter up with the slider's trough.
    let mut trough = scale.first_child();
    while let Some(child) = &trough {
        if child.css_name() == "trough" {
            break;
        }
        trough = child.next_sibling();
    }
    let (left, track) = trough
        .and_then(|trough| {
            let bounds = trough.compute_bounds(area)?;
            Some((f64::from(bounds.x()), f64::from(bounds.width())))
        })
        .unwrap_or((0.0, f64::from(width)));
    let top = (f64::from(height) - f64::from(SENSITIVITY_HEIGHT)) / 2.0;
    let bar = f64::from(SENSITIVITY_HEIGHT);
    let foreground = area.color();
    rounded(cr, left, top, track, bar);
    cr.set_source_rgba(
        f64::from(foreground.red()),
        f64::from(foreground.green()),
        f64::from(foreground.blue()),
        0.12,
    );
    let _ = cr.fill();

    let threshold = if automatic {
        shown.auto_threshold
    } else {
        Some(scale.value() as f32)
    };
    if let Some(level) = shown.level {
        let reach = meter_fraction(level) * track;
        let cut = threshold.map_or(0.0, |threshold| meter_fraction(threshold) * track);
        let _ = cr.save();
        rounded(cr, left, top, track, bar);
        cr.clip();
        // Below the threshold: amber; above it: green (sent).
        cr.set_source_rgb(0.98, 0.65, 0.10);
        cr.rectangle(left, top, reach.min(cut), bar);
        let _ = cr.fill();
        if reach > cut {
            if shown.open {
                cr.set_source_rgb(0.23, 0.65, 0.36);
            } else {
                cr.set_source_rgb(0.55, 0.55, 0.55);
            }
            cr.rectangle(left + cut, top, reach - cut, bar);
            let _ = cr.fill();
        }
        let _ = cr.restore();
    }
    if automatic && let Some(threshold) = threshold {
        let x = left + meter_fraction(threshold) * track;
        cr.set_source_rgba(
            f64::from(foreground.red()),
            f64::from(foreground.green()),
            f64::from(foreground.blue()),
            0.8,
        );
        cr.rectangle(x - 1.0, top - 2.0, 2.0, bar + 4.0);
        let _ = cr.fill();
    }
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, width: f64, height: f64) {
    let radius = height / 2.0;
    cr.new_sub_path();
    cr.arc(
        x + width - radius,
        y + radius,
        radius,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        x + radius,
        y + radius,
        radius,
        std::f64::consts::FRAC_PI_2,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

/// Development aid: `KUBECORD_DEMO_LEVEL=<dB>` shows a made-up microphone
/// level on the sensitivity meter, for screenshots without a microphone.
fn demo_level() -> Option<kc_media::processing::InputLevel> {
    let level: f32 = std::env::var("KUBECORD_DEMO_LEVEL").ok()?.parse().ok()?;
    Some(kc_media::processing::InputLevel {
        level_db: level,
        open: level >= -50.0,
        threshold_db: -50.0,
    })
}

// -- widgets -----------------------------------------------------------------

/// The settings each of the shared video quality rows shows, by its title.
fn video_setting_keys(title: &str) -> &'static [&'static str] {
    match title {
        "Resolution" => &["width", "height"],
        "Framerate" => &["fps", "fps_auto"],
        "Framerate Range" => &["fps_auto_min", "fps_auto_max"],
        "Bitrate" => &["bitrate_kbps"],
        "Bitrate Range" => &["auto_bitrate_min", "auto_bitrate_max"],
        "When the Connection Struggles" => &["adapt_priority"],
        "Go Live Delay" => &["go_live_delay_ms"],
        "Use Software Encoder (x264)" => &["cpu_encoder"],
        "Camera Format" => &["camera_format"],
        "Drop Late Frames After" => &["drop_frames_after_ms"],
        "Send Packets Twice" => &["send_twice"],
        "Dropout Recovery Window" => &["retransmit_ms"],
        "Fastest Loss Recovery" => &["loss_keyframe_ms"],
        "Full Frame at Least" => &["full_frame_gap_secs"],
        _ => &[],
    }
}

thread_local! {
    /// The open settings window's toast overlay.
    static SETTINGS_TOASTS: RefCell<Option<glib::WeakRef<adw::ToastOverlay>>> = const { RefCell::new(None) };
    /// Rows of declared settings: the setting, and the badge to turn into
    /// "Temporary" once it is changed here.
    static DECLARED_MARKS: RefCell<Vec<(Vec<String>, glib::WeakRef<gtk::Label>)>> = const { RefCell::new(Vec::new()) };
    /// Declared settings already toasted about this run.
    static TOASTED: RefCell<std::collections::BTreeSet<String>> = const { RefCell::new(std::collections::BTreeSet::new()) };
}

/// Marks `row` as showing the setting `key` if Nix declares it: a "Nix"
/// badge, which reads "Temporary" while the value is changed here.
pub(crate) fn mark_declared(row: &impl IsA<gtk::Widget>, key: &str) {
    mark_declared_keys(row, &[key]);
}

/// A setting with its explanation under it over the whole width, for a widget
/// so wide that beside it little room would be left. Also the explanation.
fn explained_row(title: &str, widget: &impl IsA<gtk::Widget>) -> (adw::PreferencesRow, gtk::Label) {
    let name = gtk::Label::new(Some(title));
    name.set_xalign(0.0);
    name.set_hexpand(true);
    name.set_wrap(true);
    widget.set_valign(gtk::Align::Center);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(&name);
    line.append(widget);
    let about = gtk::Label::new(None);
    about.set_xalign(0.0);
    about.set_wrap(true);
    about.add_css_class("dim-label");
    about.add_css_class("caption");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.set_margin_top(10);
    column.set_margin_bottom(10);
    column.set_margin_start(12);
    column.set_margin_end(12);
    column.append(&line);
    column.append(&about);
    let row = adw::PreferencesRow::builder().title(title).activatable(false).child(&column).build();
    (row, about)
}

/// [`mark_declared`] for a row showing several settings (resolution is
/// `width` and `height`). Settings rows get the badge as a suffix, plain
/// boxes at their end, and anything else right after it in its box.
pub(crate) fn mark_declared_keys(row: &impl IsA<gtk::Widget>, keys: &[&str]) {
    let Some(source) = keys.iter().find_map(|key| crate::declared::source_of(key)) else {
        return;
    };
    let badge = gtk::Label::new(Some("Nix"));
    badge.add_css_class("kc-nix-badge");
    badge.set_valign(gtk::Align::Center);
    badge.set_tooltip_text(Some(&format!(
        "Set by {}. You can change it here, but it goes back when Kubecord restarts.",
        source.describe()
    )));
    let row = row.as_ref();
    if let Some(action) = row.downcast_ref::<adw::ActionRow>() {
        action.add_suffix(&badge);
    } else if let Some(row_box) = row.downcast_ref::<gtk::Box>() {
        row_box.append(&badge);
    } else if let Some(parent) = row.parent().and_downcast::<gtk::Box>() {
        parent.insert_child_after(&badge, Some(row));
    } else {
        return;
    }
    DECLARED_MARKS.with_borrow_mut(|marks| {
        marks.retain(|(_, badge)| badge.upgrade().is_some());
        marks.push((keys.iter().map(|key| (*key).to_owned()).collect(), badge.downgrade()));
    });
}

/// Turns each declared row's badge into "Temporary" while its value differs
/// from the declared one.
fn refresh_declared_marks(prefs: &CapturePreferences) {
    let Ok(current) = serde_json::to_value(prefs) else {
        return;
    };
    DECLARED_MARKS.with_borrow(|marks| {
        for (keys, badge) in marks {
            let Some(badge) = badge.upgrade() else { continue };
            let source = keys.iter().find_map(|key| crate::declared::source_of(key));
            let describe = source.map_or("your Nix configuration", |source| source.describe());
            if keys.iter().any(|key| crate::declared::changed(&current, key)) {
                badge.set_label("Temporary");
                badge.add_css_class("kc-temporary");
                badge.set_tooltip_text(Some(&format!(
                    "Changed here for now. It goes back to the value from {describe} when Kubecord restarts."
                )));
            } else {
                badge.set_label("Nix");
                badge.remove_css_class("kc-temporary");
                badge.set_tooltip_text(Some(&format!(
                    "Set by {describe}. You can change it here, but it goes back when Kubecord restarts."
                )));
            }
        }
    });
}

/// After a change: updates the declared rows' badges and, the first time a
/// declared setting is changed this run, says the change is temporary.
fn note_declared_changes(before: &serde_json::Value, after: &serde_json::Value) {
    if let Ok(prefs) = serde_json::from_value::<CapturePreferences>(after.clone()) {
        refresh_declared_marks(&prefs);
    }
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return;
    };
    for (key, value) in after {
        if before.get(key) == Some(value) {
            continue;
        }
        let Some(source) = crate::declared::source_of(key) else { continue };
        if !TOASTED.with_borrow_mut(|toasted| toasted.insert(key.clone())) {
            continue;
        }
        let toast = adw::Toast::new(&format!(
            "Set by {}: this change lasts until restart",
            source.describe()
        ));
        toast.set_timeout(6);
        if let Some(toasts) = SETTINGS_TOASTS.with_borrow(|slot| slot.as_ref().and_then(glib::WeakRef::upgrade)) {
            toasts.add_toast(toast);
        }
    }
}

/// The banner at the top of the settings window when Nix declares any
/// settings.
/// The settings Nix declares: how many, who sets them, and their names.
fn declared_summary() -> Option<(usize, &'static str, Vec<String>)> {
    let declared = crate::declared::all();
    if declared.is_empty() {
        return None;
    }
    let mut keys: Vec<String> = declared
        .iter()
        .map(|(path, _)| path.split('.').next().unwrap_or(path).to_owned())
        .collect();
    keys.dedup();
    let from = if declared.iter().all(|(_, source)| *source == crate::declared::Source::User) {
        "Home Manager"
    } else if declared.iter().all(|(_, source)| *source == crate::declared::Source::System) {
        "NixOS"
    } else {
        "NixOS and Home Manager"
    };
    Some((keys.len(), from, keys))
}

/// How many Nix-marked settings `page` shows.
fn declared_on(page: &impl IsA<gtk::Widget>) -> usize {
    DECLARED_MARKS.with_borrow(|marks| {
        marks
            .iter()
            .filter_map(|(_, badge)| badge.upgrade())
            .filter(|badge| badge.is_ancestor(page))
            .count()
    })
}

/// The banner over a page with `count` settings set by `from`. (A plain
/// label: an `adw::Banner` inside a page broke the width of every page in
/// the stack.)
fn page_banner(count: usize, from: &str) -> gtk::Widget {
    let label = gtk::Label::new(Some(&format!(
        "{count} {} on this page {} set by {from} (marked Nix). Changes to {} last until Kubecord restarts.",
        if count == 1 { "setting" } else { "settings" },
        if count == 1 { "is" } else { "are" },
        if count == 1 { "it" } else { "them" },
    )));
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_justify(gtk::Justification::Center);
    label.set_max_width_chars(60);
    label.add_css_class("kc-nix-banner");
    label.upcast()
}

pub(crate) fn page_box() -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    page.set_margin_top(24);
    page.set_margin_bottom(32);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page
}

fn page_scroll(page: &gtk::Box) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(900);
    // The same column on every page: below the maximum a clamp otherwise
    // eases each page to a width of its own.
    clamp.set_tightening_threshold(900);
    clamp.set_child(Some(page));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&clamp));
    dev_scroll(&scroll);
    crate::smooth_scroll::attach(&scroll);
    scroll
}

/// Development aid: `KUBECORD_SETTINGS_SCROLL=<pixels>` scrolls settings
/// pages and popups down once they are laid out, for screenshots of long
/// ones.
pub(crate) fn dev_scroll(scroll: &gtk::ScrolledWindow) {
    if let Some(offset) = std::env::var("KUBECORD_SETTINGS_SCROLL")
        .ok()
        .and_then(|offset| offset.parse::<f64>().ok())
    {
        let target = scroll.clone();
        // More than once: a busy computer has not laid it out by then.
        let tries = Cell::new(0);
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            target.vadjustment().set_value(offset);
            tries.set(tries.get() + 1);
            if tries.get() < 10 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
}

/// A page's title. Not shown: the header above the page already names it.
pub(crate) fn section_title(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("title-3");
    label.set_visible(false);
    label
}

/// The first sentence of `text` (two, when the first is very short), for a
/// short explanation; `None` when it is short already.
fn first_sentence(text: &str) -> Option<String> {
    const LONG: usize = 110;
    if text.chars().count() <= LONG {
        return None;
    }
    let mut end = 0;
    for (index, _) in text.match_indices(". ") {
        end = index + 1;
        if end >= 40 {
            break;
        }
    }
    (end > 0 && end < text.len() - 1).then(|| text[..end].to_owned())
}

/// Shortens long group descriptions and row subtitles in `widget` to their
/// first sentence, the whole text going to the tooltip: pages read as a
/// list of settings, not paragraphs, and nothing is lost.
fn condense(widget: &gtk::Widget) {
    if let Some(group) = widget.downcast_ref::<adw::PreferencesGroup>()
        && let Some(description) = group.description()
        && let Some(short) = first_sentence(&description)
    {
        group.set_description(Some(&short));
        group.set_tooltip_text(Some(&description));
    }
    if let Some(row) = widget.downcast_ref::<adw::ActionRow>()
        && let Some(subtitle) = row.subtitle()
        && let Some(short) = first_sentence(&subtitle)
    {
        row.set_subtitle(&short);
        if row.tooltip_text().is_none() {
            row.set_tooltip_text(Some(&subtitle));
        }
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        condense(&current);
        child = current.next_sibling();
    }
}

/// The name of `control`, over it. The settings search finds it by this.
fn field_label(text: &str, control: &impl IsA<gtk::Widget>) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_mnemonic_widget(Some(control));
    label.set_xalign(0.0);
    label.add_css_class("heading");
    label
}

/// "Default" and the devices, with the node names in the same order.
fn device_dropdown(
    devices: impl Iterator<Item = (String, String)>,
    selected: &str,
) -> (Rc<Vec<String>>, gtk::DropDown) {
    let mut names = vec![String::new()];
    let mut labels = vec!["Default".to_owned()];
    for (name, label) in devices {
        names.push(name);
        labels.push(shorten(&label, DEVICE_LABEL_CHARS));
    }
    let dropdown = string_dropdown(&labels);
    dropdown.set_hexpand(true);
    dropdown.set_selected(names.iter().position(|name| name == selected).unwrap_or(0) as u32);
    (Rc::new(names), dropdown)
}

fn volume_scale(volume: f32) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 200.0, 1.0);
    scale.set_value(f64::from(volume) * 100.0);
    scale.add_mark(100.0, gtk::PositionType::Bottom, None);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Right);
    scale.add_css_class("kc-setting-slider");
    scale.set_format_value_func(|_, value| format!("{value:.0}%"));
    scale.set_hexpand(true);
    scale
}

fn dropdown_text(dropdown: &gtk::DropDown) -> String {
    dropdown
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|item| item.string().to_string())
        .unwrap_or_default()
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max - 1).collect();
    short.push('…');
    short
}

/// A row whose value is masked until Reveal is pressed, as Discord shows
/// email addresses and phone numbers.
fn revealable_row(
    title: &str,
    value: Option<&str>,
    mask: fn(&str) -> String,
    missing: &str,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        row.set_subtitle(missing);
        return row;
    };
    let masked = mask(value);
    row.set_subtitle(&masked);
    let reveal = gtk::Button::with_label("Reveal");
    reveal.add_css_class("flat");
    reveal.set_valign(gtk::Align::Center);
    let shown = Cell::new(false);
    let value = value.to_owned();
    let target = row.clone();
    reveal.connect_clicked(move |button| {
        let reveal = !shown.get();
        shown.set(reveal);
        target.set_subtitle(if reveal {
            value.as_str()
        } else {
            masked.as_str()
        });
        button.set_label(if reveal { "Hide" } else { "Reveal" });
    });
    row.add_suffix(&reveal);
    row
}

fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => format!("{}@{domain}", "*".repeat(local.chars().count())),
        None => "*".repeat(email.chars().count()),
    }
}

fn mask_phone(phone: &str) -> String {
    let count = phone.chars().count();
    let keep = 4.min(count);
    let tail: String = phone.chars().skip(count - keep).collect();
    format!("{}{tail}", "*".repeat(count - keep))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_hide_all_but_the_domain_and_last_digits() {
        assert_eq!(mask_email("kyle@example.com"), "****@example.com");
        assert_eq!(mask_phone("+15551239091"), "********9091");
        assert_eq!(mask_phone("12"), "12");
    }

    #[test]
    fn old_page_names_still_open_a_page() {
        for name in ["features", "compat", "debug", "voice", "account", "video"] {
            let page = page_alias(name);
            assert!(PAGES.iter().any(|(known, _, _)| *known == page), "{name}");
        }
        // Every page group starts with a heading.
        assert_eq!(page_heading(PAGES[0].0), Some("User Settings"));
    }

    #[test]
    fn the_meter_rises_at_once_and_falls_gently() {
        let sample = |level_db| kc_media::processing::InputLevel {
            level_db,
            open: true,
            threshold_db: -50.0,
        };
        let mut shown = MeterShown::default();
        shown.follow(Some(sample(-20.0)));
        assert_eq!(shown.level, Some(-20.0));
        shown.follow(Some(sample(-80.0)));
        assert_eq!(shown.level, Some(-21.5));
        shown.follow(Some(sample(-10.0)));
        assert_eq!(shown.level, Some(-10.0));
        shown.follow(None);
        assert_eq!(shown, MeterShown::default());
        assert_eq!(meter_fraction(-100.0), 0.0);
        assert_eq!(meter_fraction(-50.0), 0.5);
        assert_eq!(meter_fraction(10.0), 1.0);
    }

    #[test]
    fn long_device_names_are_shortened() {
        assert_eq!(shorten("short", 10), "short");
        assert_eq!(shorten("abcdefghijkl", 6), "abcde…");
    }
}
