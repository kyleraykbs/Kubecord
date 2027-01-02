//! The libadwaita application shell: login page, guild rail, channel sidebar,
//! message list and composer.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::{Account, AccountStore, Snowflake};
use kc_media::portal::{CameraAccess, CameraChoice};
use kc_state::{Channel, StoreEvent};

use crate::session::{
    self, AccountId, CameraPurpose, Command, ConnState, Session, UiEvent, VoiceUiState,
};
use crate::settings::{SIDEBAR_MAX, SIDEBAR_MIN};
use crate::shell::AppState;
use crate::widgets::{clear_box, label, status_dot};

pub(crate) const TYPING_TIMEOUT_SECS: u32 = 10;
pub(crate) const TYPING_THROTTLE: Duration = Duration::from_secs(8);

/// Builds the libadwaita application. Call [`run`] from the process entry point.
pub fn build_app() -> adw::Application {
    // A screenshot or demo run must not hand over to (and quit in favour
    // of) an instance that is already open.
    let flags = if std::env::var_os("KUBECORD_SCREENSHOT").is_some()
        || std::env::var_os("KUBECORD_DEMO").is_some()
        || std::env::var_os("KUBECORD_VIDEO_DEMO").is_some()
        || std::env::var_os("KUBECORD_ACTIVITY").is_some()
        || std::env::var_os("KUBECORD_ACTIVITY_JOIN").is_some()
    {
        gtk::gio::ApplicationFlags::NON_UNIQUE
    } else {
        crate::platform::UNIQUE
    };
    adw::Application::builder()
        .application_id("io.github.kyleraykbs.Kubecord")
        .flags(flags)
        .build()
}

/// Runs the GTK main loop with a background Tokio runtime.
pub fn run() -> glib::ExitCode {
    // A demo or screenshot runs beside an open Kubecord.
    let beside = ["KUBECORD_SCREENSHOT", "KUBECORD_DEMO", "KUBECORD_VIDEO_DEMO", "KUBECORD_ACTIVITY", "KUBECORD_ACTIVITY_JOIN"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    if !beside && crate::platform::another_is_running() {
        return glib::ExitCode::SUCCESS;
    }
    #[cfg(target_os = "macos")]
    crate::platform::before_start();
    #[cfg(windows)]
    {
        crate::platform::choose_renderer();
        kc_media::startup::start();
    }
    #[cfg(target_os = "linux")]
    match kc_media::video::preload_pipewire() {
        Ok(()) => tracing::info!("gstreamer screen capture plugin preloaded"),
        Err(error) => tracing::warn!(%error, "could not preload the screen capture plugin"),
    }
    #[cfg(target_os = "linux")]
    kc_media::decoders::try_later();
    #[cfg(not(target_os = "macos"))]
    crate::stalls::watch();
    let app = build_app();

    let runtime = std::sync::Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    // Send the web client's current build number: the last one read now,
    // the live one as soon as discord.com answers (before accounts connect,
    // usually).
    kc_core::super_properties::load_cached_build_number();
    // Fixes the launch time now, not at the first gateway connection.
    let _ = kc_core::super_properties::launched_ms();
    runtime.spawn(kc_http::client::refresh_build_number());
    runtime.spawn(kc_http::client::refresh_chrome_version());
    let (ui_tx, ui_rx) = async_channel::unbounded::<UiEvent>();
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<Command>();
    session::spawn_dispatcher(&runtime, cmd_rx, ui_tx.clone());
    let runtime_for_ui = runtime.clone();
    let ui_tx_for_ui = ui_tx.clone();

    let state_slot: Rc<RefCell<Option<Rc<AppState>>>> = Rc::new(RefCell::new(None));
    let ui_rx_slot = Rc::new(RefCell::new(Some(ui_rx)));
    let cmd_tx_for_activate = cmd_tx;

    app.connect_activate(move |app| {
        if let Some(state) = state_slot.borrow().as_ref() {
            state.window.present();
            return;
        }

        #[cfg(target_os = "macos")]
        crate::stalls::watch();
        // The sound devices, listed ahead of the first Settings.
        kc_media::devices::refresh_known();
        // Decompress the spell-check dictionary off the main thread so the first
        // keystroke does not stall.
        std::thread::spawn(crate::spelling::warm);
        // And the code block languages, ahead of the first code block.
        std::thread::spawn(crate::code::warm);
        // And what plays GIFs, ahead of the first one.
        #[cfg(not(windows))]
        std::thread::spawn(crate::player::warm);
        // Before the first window.
        crate::platform::set_font();
        crate::interface_size::install();
        crate::text_edges::install();
        // Before any button picks its icon.
        crate::widgets::keep_icons_drawable();
        crate::widgets::install_own_icons();

        let accounts = match AccountStore::load() {
            Ok(accounts) => accounts,
            Err(error) => {
                tracing::error!(%error, "could not load accounts");
                AccountStore::default()
            }
        };
        // As it was last closed (the first time: 1280×800, fitted to the
        // screen). Development aid: `KUBECORD_WINDOW_WIDTH` and
        // `KUBECORD_WINDOW_HEIGHT` size the window for a screenshot.
        let ((width, height), maximized) = crate::window_size::initial();
        let sized_by_env = std::env::var_os("KUBECORD_WINDOW_WIDTH").is_some()
            || std::env::var_os("KUBECORD_WINDOW_HEIGHT").is_some();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Kubecord")
            .default_width(
                std::env::var("KUBECORD_WINDOW_WIDTH")
                    .ok()
                    .and_then(|width| width.parse().ok())
                    .unwrap_or(width),
            )
            .default_height(
                std::env::var("KUBECORD_WINDOW_HEIGHT")
                    .ok()
                    .and_then(|height| height.parse().ok())
                    .unwrap_or(height),
            )
            .maximized(maximized && !sized_by_env)
            .build();
        let state = AppState::new(
            window,
            accounts,
            cmd_tx_for_activate.clone(),
            runtime_for_ui.clone(),
            ui_tx_for_ui.clone(),
        );
        crate::stalls::watch_windows(&state.window);
        crate::menu::note_right_clicks(&state.window);
        state.connect_signals();
        state.keep_incoming_calls();
        state.install_server_sort();
        // GTK is up now: the Animations setting can take effect.
        crate::motion::apply(&state.capture.borrow());
        crate::theme::apply_square_icons(state.capture.borrow().square_icons);
        if let Some(map) = state.window.pango_context().font_map() {
            let weak = Rc::downgrade(&state);
            crate::theme::watch_fonts(&map, move || {
                if let Some(app) = weak.upgrade() {
                    app.names_changed();
                }
            });
        }
        state.use_name_fonts();
        crate::interface_size::apply(state.capture.borrow().interface_size);
        crate::smooth_scroll::set(state.capture.borrow().smooth_scrolling);
        crate::autoscroll::set_speed(state.capture.borrow().middle_click_speed);
        let keeps = Rc::downgrade(&state);
        crate::video_controls::remember_volume(state.capture.borrow().video_volume, move |volume| {
            if let Some(app) = keeps.upgrade() {
                app.update_prefs(|prefs| prefs.video_volume = volume);
            }
        });
        state.install_notification_actions(app);
        crate::platform::install(&state);
        state.watch_memory();
        crate::dialog_drag::install();
        crate::leaks::install();

        let receiver = ui_rx_slot
            .borrow_mut()
            .take()
            .expect("activation happens once");
        let ui_state = state.clone();
        glib::MainContext::default().spawn_local(async move {
            // Many come at once at the start, or with a busy server: after a
            // few milliseconds of them a frame gets its turn.
            const AT_ONCE: Duration = Duration::from_millis(8);
            let mut began = std::time::Instant::now();
            loop {
                let event = if let Ok(event) = receiver.try_recv() {
                    if began.elapsed() >= crate::frame_share::scaled(AT_ONCE) {
                        crate::stalls::after_a_frame().await;
                        began = std::time::Instant::now();
                    }
                    event
                } else {
                    let Ok(event) = receiver.recv().await else { break };
                    began = std::time::Instant::now();
                    event
                };
                let label = event_label(&event);
                crate::stalls::step(label, || ui_state.handle_event(event));
            }
        });

        // An offline demo (`KUBECORD_DEMO`/`KUBECORD_VIDEO_DEMO`) brings its
        // own fake session; don't also start real accounts from disk, or a
        // leftover sandbox token would reach Discord and raise a real
        // "signed you out" dialog over the demo.
        let demo = std::env::var_os("KUBECORD_DEMO").is_some()
            || std::env::var_os("KUBECORD_VIDEO_DEMO").is_some();
        if !demo {
            state.start_existing();
            state.watch_for_updates();
        }
        state.keep_sounds_ready();
        state.window.present();

        let identifier_state = state.clone();
        glib::MainContext::default().spawn_local(async move {
            let identifier = crate::platform::picker_parent(&identifier_state.window).await;
            tracing::info!(
                available = identifier.is_some(),
                "portal parent window identifier"
            );
            *identifier_state.window_identifier.borrow_mut() = identifier.map(Arc::new);
        });

        // Development aids: `KUBECORD_OPEN=<channel id>` opens a channel
        // once the account is ready, and `KUBECORD_SCREENSHOT=<path>` saves
        // the window as a PNG a few seconds later and quits.
        if let Some(channel_id) = std::env::var("KUBECORD_OPEN")
            .ok()
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(3500), move || {
                let channel = app_state
                    .with_session(|session| {
                        session
                            .store
                            .read(|state| state.channels.get(&channel_id).cloned())
                    })
                    .flatten();
                if let Some(channel) = channel {
                    app_state.open_channel(channel);
                }
            });
        }
        // `KUBECORD_ACTIVITY_DM=<user id>`: opens the DM with that user (for
        // `KUBECORD_ACTIVITY` to launch in).
        if let Some(user_id) = std::env::var("KUBECORD_ACTIVITY_DM")
            .ok()
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                app_state.open_dm_with(user_id);
            });
        }
        // `KUBECORD_ACTIVITY=<app id>`: launches that Activity in the
        // channel `KUBECORD_OPEN` opened (or the call), once it is open.
        if let Some(application_id) = std::env::var("KUBECORD_ACTIVITY")
            .ok()
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(8000), move || {
                app_state.launch_activity_here(application_id);
            });
        }
        // `KUBECORD_ACTIVITY_JOIN=<app id>`: joins a running instance of
        // that Activity this account can see (the one with the most people).
        if let Some(application_id) = std::env::var("KUBECORD_ACTIVITY_JOIN")
            .ok()
            .and_then(|id| id.parse::<Snowflake>().ok())
        {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(8000), move || {
                app_state.join_running_activity(application_id);
            });
        }
        // Keeps the information panels on videos current.
        let info_state = state.clone();
        glib::timeout_add_seconds_local(1, move || {
            info_state.refresh_video_info();
            glib::ControlFlow::Continue
        });
        if let Ok(mode) = std::env::var("KUBECORD_VIDEO_DEMO") {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                crate::platform::when_media_ready(move || {
                    crate::stalls::step("the video demo", || app_state.show_video_demo(&mode));
                });
            });
        }
        if let Ok(mode) = std::env::var("KUBECORD_DEMO") {
            crate::widgets::dear_text::watch();
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                app_state.show_demo(&mode);
            });
        }
        if let Ok(popup) = std::env::var("KUBECORD_POPUP") {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                // The share popup needs no account until Go Live is pressed,
                // so it can be looked at without signing in.
                if popup == "share" && app_state.active().is_none() {
                    app_state.show_share_popup(0);
                    // The share popup is an in-window dialog, so a screenshot
                    // of the main window catches it. Give it a moment to lay
                    // out, then save if asked.
                    if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                        let app_state = app_state.clone();
                        glib::timeout_add_local_once(Duration::from_millis(800), move || {
                            if let Err(error) =
                                save_window_png(&app_state.window, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the share popup: {error}");
                            }
                        });
                    }
                    return;
                }
                let Some((account, _, store)) = app_state.active() else {
                    return;
                };
                match popup.as_str() {
                    "camera" => app_state.request_cameras(account, CameraPurpose::Camera),
                    "share" => app_state.show_share_popup(account),
                    "captcha" => app_state.test_captcha(),
                    // A DM call shown from a local CALL_CREATE (nothing is
                    // sent); `call-dm-end` then ends it with CALL_DELETE.
                    "call-dm" | "call-dm-end" => {
                        let found = store.read(|state| {
                            state
                                .relationships
                                .values()
                                .find(|relationship| {
                                    relationship.kind == kc_state::Relationship::FRIEND
                                })
                                .and_then(|relationship| {
                                    Some((relationship.id, state.dm_with(relationship.id)?.clone()))
                                })
                        });
                        if let Some((friend, channel)) = found {
                            let channel_id = channel.id;
                            app_state.open_channel(channel);
                            store.apply(
                                "CALL_CREATE",
                                &serde_json::json!({
                                    "channel_id": channel_id.to_string(),
                                    "voice_states": [{
                                        "channel_id": channel_id.to_string(),
                                        "user_id": friend.to_string(),
                                    }],
                                }),
                            );
                            app_state.refresh_voice_view();
                            if popup == "call-dm-end" {
                                let ended = app_state.clone();
                                glib::timeout_add_local_once(
                                    Duration::from_millis(800),
                                    move || {
                                        store.apply(
                                        "CALL_DELETE",
                                        &serde_json::json!({"channel_id": channel_id.to_string()}),
                                    );
                                        ended.refresh_voice_view();
                                    },
                                );
                            }
                        }
                    }
                    // The incoming call card for the first friend's DM;
                    // local only.
                    "ringing" => {
                        let channel = store.read(|state| {
                            state
                                .relationships
                                .values()
                                .find(|relationship| {
                                    relationship.kind == kc_state::Relationship::FRIEND
                                })
                                .and_then(|relationship| state.dm_with(relationship.id))
                                .map(|channel| channel.id)
                        });
                        if let Some(channel) = channel {
                            let account = app_state.model.borrow().active;
                            if let Some(account) = account {
                                app_state.show_incoming_call(account, channel);
                            }
                        }
                    }
                    // The signal bars and ping graph with made-up samples.
                    "ping" => {
                        let now = glib::DateTime::now_local()
                            .map(|now| now.to_unix())
                            .unwrap_or(0);
                        {
                            let mut history = app_state.ping_history.borrow_mut();
                            for index in 0..48i64 {
                                let millis = match index {
                                    20 => Some(96),
                                    33 => None,
                                    _ => Some(22 + (index * 7 % 9) as u32),
                                };
                                history.push_back((now - (47 - index) * 5, millis));
                            }
                        }
                        app_state.note_ping(Some(24));
                        app_state.voice_panel.set_visible(true);
                        let panel = app_state.clone();
                        glib::timeout_add_local_once(Duration::from_millis(600), move || {
                            if let Some(popover) = panel.ping.button.popover() {
                                popover.set_autohide(false);
                                panel.ping.button.popup();
                                if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                                    glib::timeout_add_local_once(
                                        Duration::from_millis(1200),
                                        move || {
                                            let _ = save_window_png(
                                                &popover,
                                                std::path::Path::new(&format!(
                                                    "{path}.popover.png"
                                                )),
                                            );
                                        },
                                    );
                                }
                            }
                        });
                    }
                    "notice" => {
                        app_state.notify("You're typing unseen", None, 30);
                        app_state.notify(
                            "Incoming call from Latte",
                            Some(("Join", Box::new(|| {}))),
                            30,
                        );
                    }
                    // The emoji picker in the first server, or in a DM; the
                    // popover is its own surface, saved beside the window
                    // screenshot as `<path>.popover.png`.
                    "emoji" | "emoji-dm" => {
                        if popup == "emoji" {
                            if let Some(guild) =
                                store.read(|state| state.guilds.keys().next().copied())
                            {
                                app_state.select_guild(guild);
                            }
                        } else if let Some(channel) = store.read(|state| {
                            state
                                .relationships
                                .values()
                                .find(|relationship| {
                                    relationship.kind == kc_state::Relationship::FRIEND
                                })
                                .and_then(|relationship| state.dm_with(relationship.id).cloned())
                        }) {
                            app_state.open_channel(channel);
                        }
                        let picker = app_state.clone();
                        glib::timeout_add_local_once(Duration::from_millis(600), move || {
                            // Without a real click there is no input grab to
                            // take, so the screenshot's popover must not hide.
                            if let Some(popover) = picker.emoji_button.popover() {
                                popover.set_autohide(false);
                            }
                            picker.emoji_button.popup();
                            if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                                let popover = picker.emoji_button.popover();
                                glib::timeout_add_local_once(
                                    Duration::from_millis(1500),
                                    move || {
                                        if let Some(popover) = popover {
                                            let _ = save_window_png(
                                                &popover,
                                                std::path::Path::new(&format!(
                                                    "{path}.popover.png"
                                                )),
                                            )
                                            .map_err(|error| {
                                                eprintln!("popover screenshot: {error}")
                                            });
                                        }
                                    },
                                );
                            }
                        });
                    }
                    // Opens the first server and types into the composer.
                    "compose" | "compose-empty" => {
                        let guild = store.read(|state| state.guilds.keys().next().copied());
                        if let Some(guild) = guild {
                            app_state.select_guild(guild);
                        }
                        // Text for the layout check only: no typing notice
                        // goes to Discord.
                        app_state.with_session_mut(|session| {
                            session.last_typing = Some(std::time::Instant::now());
                        });
                        app_state.composer.buffer().set_text(if popup == "compose" {
                            "dfsdfsdfsdf"
                        } else {
                            ""
                        });
                    }
                    "profile-guild" => {
                        let guild = store.read(|state| state.guilds.keys().next().copied());
                        if let Some(guild) = guild {
                            app_state.select_guild(guild);
                        }
                        if let Some(me) = store.read(|state| state.my_id()) {
                            let anchor = app_state.window.clone().upcast::<gtk::Widget>();
                            app_state.show_profile(me, &anchor);
                        }
                    }
                    "profile-friend" => {
                        let (guild, friend) = store.read(|state| {
                            (
                                state.guilds.keys().next().copied(),
                                state
                                    .relationships
                                    .values()
                                    .find(|relationship| {
                                        relationship.kind == kc_state::Relationship::FRIEND
                                    })
                                    .map(|relationship| relationship.id),
                            )
                        });
                        if let Some(guild) = guild {
                            app_state.select_guild(guild);
                        }
                        if let Some(friend) = friend {
                            let anchor = app_state.window.clone().upcast::<gtk::Widget>();
                            app_state.show_profile(friend, &anchor);
                        }
                    }
                    // The Edit Profile dialog, on its User or Server tab.
                    // Select the first server first so the server tab has a
                    // guild to edit.
                    "edit-profile" | "edit-profile-server" => {
                        if let Some(guild) = store.read(|state| state.guilds.keys().next().copied())
                        {
                            app_state.select_guild(guild);
                        }
                        app_state.edit_profile_dialog();
                        if popup == "edit-profile-server"
                            && let Some(stack) = app_state
                                .window
                                .visible_dialog()
                                .and_then(|dialog| dialog.child())
                                .and_then(|outer| outer.first_child())
                                .and_then(|switcher| switcher.next_sibling())
                                .and_downcast::<adw::ViewStack>()
                        {
                            stack.set_visible_child_name("server");
                        }
                    }
                    _ => {
                        if let Some(me) = store.read(|state| state.my_id()) {
                            let anchor = app_state.window.clone().upcast::<gtk::Widget>();
                            app_state.show_profile(me, &anchor);
                        }
                    }
                }
            });
        }
        if let Ok(page) = std::env::var("KUBECORD_SETTINGS") {
            let app_state = state.clone();
            glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                app_state.show_settings_page(&page);
                // `KUBECORD_SETTINGS_SCROLL=bottom`: the page's end, for a
                // screenshot of what is below the fold.
                if std::env::var("KUBECORD_SETTINGS_SCROLL").as_deref() == Ok("bottom") {
                    let window = app_state.window.clone();
                    glib::timeout_add_local_once(Duration::from_millis(800), move || {
                        let mut stack: Vec<gtk::Widget> = vec![window.upcast()];
                        while let Some(widget) = stack.pop() {
                            if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>()
                                && scroll.is_mapped()
                                && scroll.ancestor(adw::Dialog::static_type()).is_some()
                            {
                                let adjustment = scroll.vadjustment();
                                adjustment.set_value(adjustment.upper());
                            }
                            let mut child = widget.first_child();
                            while let Some(next) = child {
                                child = next.next_sibling();
                                stack.push(next);
                            }
                        }
                    });
                }
            });
        }
        if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
            let window = state.window.clone();
            let app = app.clone();
            // `KUBECORD_SCREENSHOT_DELAY` (seconds) waits longer, for pages
            // that load from the network.
            let delay = std::env::var("KUBECORD_SCREENSHOT_DELAY")
                .ok()
                .and_then(|secs| secs.parse::<u64>().ok())
                .unwrap_or(7);
            glib::timeout_add_local_once(Duration::from_secs(delay), move || {
                // A window that is just being laid out has nothing to show
                // for a moment.
                let mut tries = 0;
                glib::timeout_add_local(Duration::from_millis(150), move || {
                    tries += 1;
                    match save_window_png(&window, std::path::Path::new(&path)) {
                        Err(_) if tries < 10 => return glib::ControlFlow::Continue,
                        Err(error) => eprintln!("could not save screenshot: {error}"),
                        Ok(()) => {}
                    }
                    app.quit();
                    glib::ControlFlow::Break
                });
            });
        }

        *state_slot.borrow_mut() = Some(state);
    });

    // Windows adds an argument when it starts Kubecord for a click on an old
    // notification; GTK would stop at it.
    #[cfg(windows)]
    let code = app.run_with_args::<&str>(&[]);
    #[cfg(not(windows))]
    let code = app.run();
    if let Ok(runtime) = std::sync::Arc::try_unwrap(runtime) {
        runtime.shutdown_timeout(Duration::from_millis(250));
    }
    code
}

/// Renders a widget to a PNG without relying on a compositor. Used by
/// `KUBECORD_SCREENSHOT` for visual checks of the GTK layout.
pub(crate) fn save_window_png(
    window: &(impl IsA<gtk::Native> + IsA<gtk::Widget>),
    path: &std::path::Path,
) -> Result<(), String> {
    let width = window.upcast_ref::<gtk::Widget>().width() as f64;
    let height = window.upcast_ref::<gtk::Widget>().height() as f64;
    if width <= 0.0 || height <= 0.0 {
        return Err("window has no size".into());
    }
    let paintable = gtk::WidgetPaintable::new(Some(window.upcast_ref::<gtk::Widget>()));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, width, height);
    let node = snapshot.to_node().ok_or("empty render node")?;
    let renderer = window.renderer().ok_or("no renderer")?;
    let texture = renderer.render_texture(&node, None);
    texture.save_to_png(path).map_err(|error| error.to_string())
}

impl AppState {
    pub(crate) fn connect_signals(self: &Rc<Self>) {
        self.connect_login();
        // The banner's button is only offered for a signed-out account.
        let app = self.clone();
        self.banner.connect_button_clicked(move |_| {
            let active = app.model.borrow().active;
            if let Some(account) = active {
                app.show_signed_out(account);
            }
        });

        self.connect_chat();
        self.connect_composer();
        // Discord's font, if chosen (from the cache, or downloaded once), and
        // Discord's emoji (on by default).
        if self.capture.borrow().discord_font {
            self.apply_discord_font(true);
        }
        let emoji = self.capture.borrow().discord_emoji;
        self.apply_discord_emoji(emoji);
        // The compositor's border, where it would show through the window.
        crate::platform::watch(&self.window);
        self.apply_border_fix();
        // The message log drops what has expired, now and every hour.
        std::thread::spawn(crate::logger::prune);
        glib::timeout_add_seconds_local(60 * 60, || {
            std::thread::spawn(crate::logger::prune);
            glib::ControlFlow::Continue
        });

        // Search runs on the server when the entry is submitted; clearing
        // the box closes the results.
        let app = self.clone();
        self.search_entry.connect_activate(move |_| app.search_from_entry());
        let app = self.clone();
        self.search_button.connect_clicked(move |_| {
            if app.search_entry.is_visible() {
                app.search_from_entry();
            } else {
                app.focus_search();
            }
        });
        // Clicking into the box opens the results side straight away.
        let focus = gtk::EventControllerFocus::new();
        let app = self.clone();
        focus.connect_enter(move |_| app.open_search_from_focus());
        self.search_entry.add_controller(focus);
        self.connect_search_completion();
        self.connect_member_scroll();
        self.connect_new_messages();
        let app = self.clone();
        self.search_entry.connect_stop_search(move |entry| {
            entry.set_text("");
            if app.search_open() {
                app.close_search();
            }
        });

        let app = self.clone();
        self.pins_button.connect_clicked(move |_| app.show_pins());
        let app = self.clone();
        self.threads_button.connect_clicked(move |_| app.threads_button_clicked());
        self.keep_last_seen_fresh();
        let app = self.clone();
        self.inbox_button.connect_clicked(move |_| app.show_inbox());
        let app = self.clone();
        self.voice_soundboard.connect_clicked(move |button| {
            let _ = app.show_soundboard(button.upcast_ref());
        });
        let app = self.clone();
        self.voice_activities
            .connect_clicked(move |button| app.show_activities(button.upcast_ref()));
        let app = self.clone();
        self.share_button.connect_clicked(move |_| app.toggle_share_mode());

        let app = self.clone();
        self.dm_call_button
            .connect_clicked(move |_| app.toggle_dm_call());
        // In a DM: a new group with them already picked. In a group DM:
        // add people to it.
        let app = self.clone();
        self.dm_add_button.connect_clicked(move |_| {
            let Some(channel) = app
                .with_session(|session| {
                    let id = session.selected_channel?;
                    session.store.read(|state| state.channels.get(&id).cloned())
                })
                .flatten()
            else {
                return;
            };
            match channel.kind {
                kc_state::ChannelType::GroupDm => app.group_dm_dialog(Some(channel.id)),
                _ => app.group_dm_dialog_with(None, channel.dm_recipient().map(|user| user.id)),
            }
        });

        // A voice channel's chat beside its call: opening the channel again
        // fetches its history and marks it read.
        let app = self.clone();
        self.side_chat_toggle.connect_toggled(move |button| {
            if app.side_chat.replace(button.is_active()) == button.is_active() {
                return;
            }
            button.set_tooltip_text(Some(if button.is_active() { "Hide Chat" } else { "Show Chat" }));
            let channel = app
                .with_session(|session| {
                    let id = session.selected_channel?;
                    session.store.read(|state| state.channels.get(&id).cloned())
                })
                .flatten();
            if let Some(channel) = channel {
                app.chat.borrow_mut().channel = None;
                app.open_channel(channel);
            }
        });

        let app = self.clone();
        self.members_toggle.connect_toggled(move |button| {
            if app.members_guard.get() {
                return;
            }
            app.show_members.set(button.is_active());
            app.subscribe_member_list();
            app.render_members();
        });

        // Reading resumes when the window regains focus at the bottom of a
        // channel.
        let app = self.clone();
        self.window.connect_is_active_notify(move |window| {
            // GIFs (looping videos and animated gifs) play only while the
            // window is focused, unless the setting keeps them running.
            app.queue_players_update();
            crate::animation::set_window_focused(crate::animation::app_focused());
            app.away_changed();
            if window.is_active() && app.chat.borrow().at_bottom {
                let channel = app.chat.borrow().channel;
                if let Some(channel) = channel {
                    app.ack_channel(channel);
                }
            }
        });

        self.connect_panes();

        // Ctrl+K focuses search; Alt+Up/Down walk the channel list; F9 goes
        // between the lists and the chat where only one of them fits.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = self.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::{Key, ModifierType};
            if modifiers.contains(ModifierType::CONTROL_MASK) && key == Key::k {
                app.focus_search();
                return glib::Propagation::Stop;
            }
            if key == Key::F9 && app.switch_panes() {
                return glib::Propagation::Stop;
            }
            if modifiers.contains(ModifierType::ALT_MASK) && matches!(key, Key::Up | Key::Down) {
                app.step_channel(if key == Key::Up { -1 } else { 1 });
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(keys);

        let app = self.clone();
        self.voice_leave.connect_clicked(move |_| app.leave_voice());
        let app = self.clone();
        self.voice_mute
            .connect_toggled(move |_| app.on_mute_toggled());
        let app = self.clone();
        self.voice_deafen
            .connect_toggled(move |_| app.on_deafen_toggled());
        let app = self.clone();
        self.voice_camera
            .connect_toggled(move |_| app.on_camera_toggled());
        let app = self.clone();
        self.voice_screen
            .connect_toggled(move |_| app.on_screen_toggled());
        let app = self.clone();
        self.capture_button
            .connect_clicked(move |_| app.show_settings());

        self.connect_ping();
        self.connect_call_bar();
        self.render_typing_toggle();
        let app = self.clone();
        self.typing_toggle.connect_clicked(move |_| {
            let send = !app.capture.borrow().send_typing;
            app.set_send_typing(send);
            app.set_status(if send {
                "Others can see when you're typing"
            } else {
                "You're typing unseen"
            });
        });

        // Closing the window leaves any call first: hidden at once, it
        // waits for the calls to end (at most two seconds), then gives the
        // gateway a moment to send the leave before the app exits.
        // Otherwise Discord keeps showing you in the channel until the
        // dropped connection times out.
        let app = self.clone();
        let leaving = Rc::new(std::cell::Cell::new(false));
        let remember_size = std::env::var_os("KUBECORD_WINDOW_WIDTH").is_none()
            && std::env::var_os("KUBECORD_WINDOW_HEIGHT").is_none()
            && std::env::var_os("KUBECORD_SCREENSHOT").is_none()
            && std::env::var_os("KUBECORD_DEMO").is_none()
            && std::env::var_os("KUBECORD_VIDEO_DEMO").is_none();
        self.window.connect_close_request(move |window| {
            // What was being typed, written before anything else.
            crate::drafts::save_now();
            if remember_size && !leaving.get() {
                crate::window_size::remember(window);
            }
            app.close_popouts();
            crate::web_video::stop();
            app.close_aux_windows();
            if leaving.get() {
                return glib::Propagation::Proceed;
            }
            let in_call: Vec<AccountId> = app
                .model
                .borrow()
                .sessions
                .iter()
                .filter(|(_, session)| session.voice.is_some())
                .map(|(account, _)| *account)
                .collect();
            if in_call.is_empty() {
                return glib::Propagation::Proceed;
            }
            for account in in_call {
                let _ = app.cmd_tx.try_send(Command::LeaveVoice { account });
            }
            leaving.set(true);
            window.set_visible(false);
            let started = std::time::Instant::now();
            let state = app.clone();
            let window = window.clone();
            glib::timeout_add_local(Duration::from_millis(50), move || {
                let still = state
                    .model
                    .borrow()
                    .sessions
                    .values()
                    .any(|session| session.voice.is_some());
                if still && started.elapsed() < Duration::from_secs(2) {
                    return glib::ControlFlow::Continue;
                }
                let window = window.clone();
                glib::timeout_add_local_once(Duration::from_millis(300), move || window.close());
                glib::ControlFlow::Break
            });
            glib::Propagation::Stop
        });

        // Clicking outside a dialog closes it, as in Discord. The click is
        // only watched, never claimed: a dialog on screen already keeps
        // clicks from what is behind it, and claiming here once left every
        // button in the window dead when a dialog was wrongly thought open.
        let outside = gtk::GestureClick::new();
        outside.set_button(gtk::gdk::BUTTON_PRIMARY);
        outside.set_propagation_phase(gtk::PropagationPhase::Capture);
        let window = self.window.clone();
        outside.connect_pressed(move |gesture, _, x, y| {
            // Beside a picture opened from the dialog: that closes the picture.
            if crate::media_overlay::is_open() {
                return;
            }
            let Some(dialog) = window.visible_dialog() else {
                return;
            };
            // A click in a popover (a menu opened from the dialog) reaches
            // the window too, on the popover's own surface.
            let on_window = gesture
                .current_event()
                .and_then(|event| event.surface())
                .is_none_or(|surface| Some(surface) == window.surface());
            if !on_window {
                return;
            }
            let Some(card) = dialog.child() else {
                return;
            };
            if !dialog.is_mapped() || !card.is_mapped() {
                return;
            }
            let Some(bounds) = card.compute_bounds(&window) else {
                return;
            };
            if bounds.width() < 1.0 || bounds.height() < 1.0 {
                return;
            }
            let point = gtk::graphene::Point::new(x as f32, y as f32);
            if !bounds.contains_point(&point) {
                tracing::info!(title = %dialog.title(), "closing a dialog on a click outside it");
                dialog.close();
            }
        });
        self.window.add_controller(outside);

        self.keep_call_share();

        // The sidebar width is kept between launches.
        let app = self.clone();
        self.sidebar_paned.connect_position_notify(move |paned| {
            let width = paned.position();
            if width > SIDEBAR_MAX {
                paned.set_position(SIDEBAR_MAX);
                return;
            }
            // Pushed in by a window without room for it: not a choice.
            if paned.max_position() < app.capture.borrow().sidebar_width {
                return;
            }
            if width >= SIDEBAR_MIN && width != app.capture.borrow().sidebar_width {
                app.update_prefs(|prefs| prefs.sidebar_width = width);
            }
        });
        // ...and as wide as chosen again once there is room.
        let app = Rc::downgrade(self);
        self.sidebar_paned.connect_max_position_notify(move |paned| {
            let app = app.clone();
            // In this very layout, or the list shows narrow for a frame...
            if let Some(app) = app.upgrade() {
                let chosen = app.capture.borrow().sidebar_width;
                if paned.position() < chosen {
                    tracing::info!(window = app.window.width(), list = paned.position(), chosen, most = paned.max_position(), "the list was narrower than chosen");
                    if paned.max_position() >= chosen {
                        paned.set_position(chosen);
                    }
                }
            }
            // ...and once more after it, should the layout have undone it.
            // Out of the layout this comes from.
            glib::idle_add_local_once(move || {
                let Some(app) = app.upgrade() else { return };
                let chosen = app.capture.borrow().sidebar_width;
                if app.sidebar_paned.position() < chosen && app.sidebar_paned.max_position() >= chosen {
                    app.sidebar_paned.set_position(chosen);
                }
            });
        });
    }

    /// Opens the previous or next channel in the sidebar.
    pub(crate) fn step_channel(self: &Rc<Self>, step: i32) {
        let ids = self.visible_channel_ids();
        if ids.is_empty() {
            return;
        }
        let current = self
            .with_session(|session| session.selected_channel)
            .flatten()
            .and_then(|selected| ids.iter().position(|id| *id == selected));
        let next = match current {
            Some(index) => (index as i32 + step).rem_euclid(ids.len() as i32) as usize,
            None => 0,
        };
        let channel = self
            .with_session(|session| {
                session
                    .store
                    .read(|state| state.channels.get(&ids[next]).cloned())
            })
            .flatten();
        if let Some(channel) = channel {
            self.open_channel(channel);
        }
    }

    // -- account lifecycle -----------------------------------------------

    pub(crate) fn start_existing(self: &Rc<Self>) {
        let accounts = self.model.borrow().accounts.accounts().to_vec();
        if accounts.is_empty() {
            self.show_login();
            return;
        }

        // The default account, if set and still logged in; else the first.
        // It connects first, alone: the others wait until it is ready (or
        // ten seconds), so they do not compete with it for the network and
        // for the work of loading what Discord sends.
        let shown = startup_account(&accounts, self.capture.borrow().default_account).clone();
        self.start_account(shown.clone());
        let first = session::account_id(&shown.token);
        let rest: Vec<Account> = accounts
            .iter()
            .filter(|account| account.token != shown.token)
            .cloned()
            .collect();
        if !rest.is_empty() {
            WAITING_ACCOUNTS.with_borrow_mut(|waiting| *waiting = rest);
            let app = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_secs(10), move || {
                if let Some(app) = app.upgrade() {
                    app.start_waiting_accounts();
                }
            });
        }
        self.model.borrow_mut().active = Some(first);
        self.stack.set_visible_child_name("chat");
        self.render_all();
    }

    /// Starts the accounts held back at launch while the focused one
    /// connected (once; later calls do nothing).
    pub(crate) fn start_waiting_accounts(self: &Rc<Self>) {
        let waiting = WAITING_ACCOUNTS.with_borrow_mut(std::mem::take);
        if waiting.is_empty() {
            return;
        }
        for account in waiting {
            self.start_account(account);
        }
        self.render_account_controls();
    }

    /// Creates the per-account session and asks Tokio to start its gateway.
    pub(crate) fn start_account(&self, account: Account) -> AccountId {
        let id = session::account_id(&account.token);
        let mut start = None;
        {
            let mut model = self.model.borrow_mut();
            if let Some(existing) = model.sessions.get_mut(&id) {
                existing.account = account;
            } else {
                let session = Session::new(account.clone());
                let store = session.store.clone();
                model.sessions.insert(id, session);
                start = Some((account.token.clone(), store));
            }
        }
        if let Some((token, store)) = start {
            let _ = self.cmd_tx.try_send(Command::StartAccount {
                account: id,
                token,
                store,
            });
        }
        id
    }

    pub(crate) fn switch_account(self: &Rc<Self>, id: AccountId) {
        // One still held back at launch: everyone may connect now.
        if !self.model.borrow().sessions.contains_key(&id) {
            self.start_waiting_accounts();
        }
        if !self.model.borrow().sessions.contains_key(&id) {
            return;
        }
        self.model.borrow_mut().active = Some(id);
        self.chat.borrow_mut().channel = None;
        self.render_all();
        self.move_incoming_calls();
    }

    /// Confirms logging an account out (it drops the saved token) before
    /// doing it, in an in-window dialog.
    pub(crate) fn confirm_log_out(self: &Rc<Self>, id: AccountId, name: &str) {
        let dialog = adw::AlertDialog::new(
            Some(&format!("Log out of {name}?")),
            Some(
                "This removes the saved login from this device. You will need to sign in again to use it.",
            ),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("log-out", "Log Out")]);
        dialog.set_response_appearance("log-out", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response == "log-out" {
                app.log_out_account(id);
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Logs an account out: stops its running session (gateway + any voice),
    /// removes it from the on-disk store, and if it was active switches to
    /// another signed-in account or shows the login page.
    pub(crate) fn log_out_account(self: &Rc<Self>, id: AccountId) {
        crate::web_video::stop();
        // Find the account's token (to remove it from the store and stop its
        // loop) and whether it is the active one. The token is only used to
        // identify the account; it is never printed.
        let (token, was_active, next_active) = {
            let mut model = self.model.borrow_mut();
            let token = model
                .accounts
                .accounts()
                .iter()
                .find(|account| session::account_id(&account.token) == id)
                .map(|account| account.token.clone())
                .or_else(|| {
                    model
                        .sessions
                        .get(&id)
                        .map(|session| session.account.token.clone())
                });
            let was_active = model.active == Some(id);
            // Stop and drop the session.
            model.sessions.remove(&id);
            // Remove from the store by token (works even before READY).
            if let Some(token) = &token {
                model.accounts.remove_by_token(token);
            }
            // If it was active, fall back to any remaining session.
            let next_active = if was_active {
                let next = model.sessions.keys().next().copied();
                model.active = next;
                next
            } else {
                None
            };
            (token, was_active, next_active)
        };

        self.forget_incoming_calls(id);
        self.move_incoming_calls();

        // Tear down the account's gateway and voice loop.
        if token.is_some() {
            let _ = self.cmd_tx.try_send(Command::StopAccount { account: id });
        }

        // Persist the smaller store.
        if let Some(error) = {
            let model = self.model.borrow();
            model.accounts.save().err()
        } {
            self.set_status(&format!("could not save accounts: {error}"));
        }

        if was_active {
            match next_active {
                Some(_) => {
                    self.chat.borrow_mut().channel = None;
                    self.render_all();
                }
                None => {
                    // No accounts left running: go back to the login page.
                    self.show_login();
                }
            }
        } else {
            // Only the account list changed; refresh the menu.
            self.render_account_controls();
        }
        self.set_status("Logged out");
    }

    pub(crate) fn account_name(&self, account: &Account) -> String {
        let id = session::account_id(&account.token);
        let from_session = {
            let model = self.model.borrow();
            model
                .sessions
                .get(&id)
                .and_then(|session| session.user.as_ref())
                .map(|user| user.display_name().to_owned())
        };
        from_session
            .or_else(|| {
                account
                    .label
                    .clone()
                    .filter(|label| !label.trim().is_empty())
            })
            // Until Discord tells us the name (saved as the label from then
            // on), show neutral text, never the token.
            .unwrap_or_else(|| "Signing in…".to_owned())
    }

    pub(crate) fn persist_account(&self, account: Account) -> Option<String> {
        let mut model = self.model.borrow_mut();
        model.accounts.upsert(account);
        model
            .accounts
            .save()
            .err()
            .map(|error| format!("could not save accounts: {error}"))
    }

    // -- navigation ------------------------------------------------------

    // -- voice -----------------------------------------------------------

    pub(crate) fn on_mute_toggled(self: &Rc<Self>) {
        let desired = self.voice_mute.is_active();
        let account = self.update_voice_flag(|voice| {
            if voice.muted == desired {
                None
            } else {
                voice.muted = desired;
                Some(desired)
            }
        });
        if let Some(account) = account {
            self.play_sound(if desired {
                crate::sounds::SoundEvent::Mute
            } else {
                crate::sounds::SoundEvent::Unmute
            });
            let _ = self.cmd_tx.try_send(Command::SetMute {
                account,
                muted: desired,
            });
            // Your own entry shows the change at once.
            self.queue_sidebar();
            self.refresh_voice_view();
        }
    }

    pub(crate) fn on_deafen_toggled(self: &Rc<Self>) {
        let desired = self.voice_deafen.is_active();
        let account = self.update_voice_flag(|voice| {
            if voice.deafened == desired {
                None
            } else {
                voice.deafened = desired;
                Some(desired)
            }
        });
        if let Some(account) = account {
            self.play_sound(if desired {
                crate::sounds::SoundEvent::Deafen
            } else {
                crate::sounds::SoundEvent::Undeafen
            });
            let _ = self.cmd_tx.try_send(Command::SetDeafen {
                account,
                deafened: desired,
            });
            // Your own entry shows the change at once.
            self.queue_sidebar();
            self.refresh_voice_view();
        }
    }

    pub(crate) fn on_camera_toggled(self: &Rc<Self>) {
        let desired = self.voice_camera.is_active();
        let camera_on = {
            let model = self.model.borrow();
            model
                .active
                .and_then(|account| model.sessions.get(&account))
                .and_then(|session| session.voice.as_ref())
                .is_some_and(|voice| voice.camera)
        };
        // A programmatic set_active follows this same signal. Only act when
        // the widget and the model disagree; in particular, a click while the
        // camera is running must stop it instead of reopening the picker.
        if camera_on == desired {
            return;
        }
        if desired {
            let account = self.update_voice_flag(|voice| {
                if voice.camera {
                    None
                } else {
                    voice.camera = true;
                    Some(())
                }
            });
            if let Some(account) = account {
                self.request_cameras(account, CameraPurpose::Camera);
            }
        } else {
            let account = self.update_voice_flag(|voice| {
                if voice.camera {
                    voice.camera = false;
                    Some(())
                } else {
                    None
                }
            });
            if let Some(account) = account {
                let _ = self.cmd_tx.try_send(Command::SetCamera {
                    account,
                    camera: false,
                });
            }
        }
    }

    pub(crate) fn on_screen_toggled(self: &Rc<Self>) {
        let desired = self.voice_screen.is_active();
        if !desired {
            let account = self.update_voice_flag(|voice| {
                if voice.streaming {
                    voice.streaming = false;
                    Some(())
                } else {
                    None
                }
            });
            if let Some(account) = account {
                let _ = self.cmd_tx.try_send(Command::StopStream { account });
            }
            return;
        }

        let account = self.update_voice_flag(|voice| {
            if voice.streaming {
                None
            } else {
                voice.streaming = true;
                Some(())
            }
        });
        if let Some(account) = account {
            self.show_share_popup(account);
        }
    }

    /// Asks the account's Tokio side to open the camera portal and enumerate
    /// devices. The response comes back as `UiEvent::CameraChoices`.
    pub(crate) fn request_cameras(self: &Rc<Self>, account: AccountId, purpose: CameraPurpose) {
        self.set_status("Requesting camera access…");
        let runtime = self.runtime.clone();
        let ui = self.ui_tx.clone();
        runtime.spawn(async move {
            match kc_media::portal::request_cameras().await {
                Ok(Some(access)) => {
                    let cameras = access.cameras.clone();
                    let _ = ui
                        .send(UiEvent::CameraChoices {
                            account,
                            purpose,
                            access,
                            cameras,
                        })
                        .await;
                }
                Ok(None) => {
                    let _ = ui
                        .send(UiEvent::CameraUnavailable {
                            account,
                            purpose,
                            message: "no camera available".to_owned(),
                        })
                        .await;
                }
                Err(error) => {
                    let _ = ui
                        .send(UiEvent::CameraUnavailable {
                            account,
                            purpose,
                            message: format!("camera portal: {error}"),
                        })
                        .await;
                }
            }
        });
    }

    /// Camera access arrived: ask in the camera popout before anything is
    /// sent.
    pub(crate) fn show_camera_dialog(
        self: &Rc<Self>,
        account: AccountId,
        purpose: CameraPurpose,
        access: CameraAccess,
        cameras: Vec<CameraChoice>,
    ) {
        if cameras.is_empty() {
            self.reset_camera_ui(purpose);
            self.set_status("No camera available");
            return;
        }
        self.show_camera_popup(account, access);
    }

    pub(crate) fn reset_camera_ui(self: &Rc<Self>, _purpose: CameraPurpose) {
        let changed = self.update_voice_flag(|voice| {
            if voice.camera {
                voice.camera = false;
                Some(())
            } else {
                None
            }
        });
        if changed.is_some() {
            self.render_voice_panel();
        }
    }

    pub(crate) fn reset_stream_ui(self: &Rc<Self>) {
        let changed = self.update_voice_flag(|voice| {
            if voice.streaming {
                voice.streaming = false;
                Some(())
            } else {
                None
            }
        });
        if changed.is_some() {
            self.render_voice_panel();
        }
    }

    /// Applies a toggle change to the active session's voice state. Returns the
    /// account id only when the state actually changed, so programmatic
    /// `set_active` calls during rendering never echo commands back to Tokio.
    pub(crate) fn update_voice_flag<T: Copy>(
        &self,
        change: impl FnOnce(&mut VoiceUiState) -> Option<T>,
    ) -> Option<AccountId> {
        let mut model = self.model.borrow_mut();
        let active = model.active?;
        let session = model.sessions.get_mut(&active)?;
        let voice = session.voice.as_mut()?;
        change(voice)?;
        Some(active)
    }

    /// Shows how long the active account has been in its call, ticking
    /// once a second while the voice card is up.
    pub(crate) fn update_call_timer(self: &Rc<Self>) {
        let since = self
            .with_session(|session| session.voice.as_ref().map(|voice| voice.since))
            .flatten();
        let Some(since) = since else {
            self.voice_elapsed.set_label("");
            return;
        };
        self.voice_elapsed.set_label(&crate::call_timer::duration(since.elapsed().as_secs()));
        if self.call_timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_seconds_local(1, move || {
                let Some(app) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let in_call = app
                    .with_session(|session| session.voice.is_some())
                    .unwrap_or(false);
                if !in_call {
                    app.voice_elapsed.set_label("");
                    app.call_timer.take();
                    return glib::ControlFlow::Break;
                }
                app.update_call_timer();
                glib::ControlFlow::Continue
            });
            *self.call_timer.borrow_mut() = Some(id);
        }
    }

    /// Renders the sidebar voice card, shown whenever the account holds a
    /// voice session, whichever channel is being browsed.
    pub(crate) fn render_voice_panel(self: &Rc<Self>) {
        let snapshot = {
            let model = self.model.borrow();
            let Some(active) = model.active else {
                self.voice_panel.set_visible(false);
                return;
            };
            let Some(session) = model.sessions.get(&active) else {
                self.voice_panel.set_visible(false);
                return;
            };
            let voice = session.voice.clone();
            let voice_channel = voice.as_ref().map(|voice| {
                let name = session.store.read(|state| {
                    state
                        .channels
                        .get(&voice.channel_id)
                        .map(Channel::display_name)
                });
                let guild_name = voice.guild_id.and_then(|guild_id| {
                    session
                        .guilds
                        .iter()
                        .find(|guild| guild.id == guild_id)
                        .map(|guild| guild.name.clone())
                });
                (name, guild_name)
            });
            (voice, voice_channel)
        };

        let (voice, voice_channel) = snapshot;
        let joined = voice.is_some();
        self.update_call_timer();

        self.voice_panel.set_visible(joined);
        self.voice_mute.set_sensitive(joined);
        self.voice_deafen.set_sensitive(joined);

        let (name, guild_name) = voice_channel.unwrap_or((None, None));
        self.voice_channel_label
            .set_label(&name.unwrap_or_else(|| "Voice channel".to_owned()));
        match guild_name.filter(|name| !name.is_empty()) {
            Some(guild) => self
                .voice_channel_label
                .set_tooltip_text(Some(&format!("Voice channel in {guild}"))),
            None => self.voice_channel_label.set_tooltip_text(None),
        }

        let (muted, deafened, camera, streaming) = voice
            .as_ref()
            .map(|voice| (voice.muted, voice.deafened, voice.camera, voice.streaming))
            .unwrap_or((false, false, false, false));

        self.voice_mute.set_active(muted);
        self.voice_deafen.set_active(deafened);
        self.voice_camera.set_active(camera);
        self.voice_screen.set_active(streaming);

        self.voice_camera.set_tooltip_text(Some(if camera {
            "Turn Off Camera"
        } else {
            "Turn On Camera"
        }));
        self.voice_screen.set_tooltip_text(Some(if streaming {
            "Stop Sharing (right-click for options)"
        } else {
            "Share Your Screen (right-click for options)"
        }));

        let mut state = Vec::new();
        if camera {
            state.push("Camera on".to_owned());
        }
        if streaming {
            state.push(self.sharing_text());
        }
        if state.is_empty() {
            self.voice_status_label.set_visible(false);
        } else {
            self.voice_status_label.set_label(&state.join(" · "));
            self.voice_status_label.set_visible(true);
        }
    }

    /// A participant (or the local user) started or stopped speaking. The
    /// voice layer reports both edges, so the ring follows them exactly.
    pub(crate) fn record_speaking(
        self: &Rc<Self>,
        account: AccountId,
        user_id: Snowflake,
        speaking: bool,
    ) {
        if self.model.borrow().active != Some(account) {
            return;
        }
        let changed = if speaking {
            self.speaking.borrow_mut().insert(user_id)
        } else {
            self.speaking.borrow_mut().remove(&user_id)
        };
        if changed {
            self.show_speaking(user_id, speaking);
        }
    }

    /// Nobody is speaking any more (the call ended).
    pub(crate) fn clear_speaking(&self) {
        let speakers: Vec<Snowflake> = self.speaking.borrow_mut().drain().collect();
        for user_id in speakers {
            self.show_speaking(user_id, false);
        }
    }

    // -- rendering -------------------------------------------------------

    /// A full redraw on the next turn of the main loop, once however many
    /// ask before then: READY asks twice (the store's event and the
    /// session's), and each full redraw of a busy account is not cheap.
    pub(crate) fn queue_render_all(self: &Rc<Self>) {
        if !crate::widgets::ask_once(&self.render_all_queued) {
            return;
        }
        let app = self.clone();
        glib::idle_add_local_once(move || {
            if crate::widgets::run_queued(&app.render_all_queued) {
                app.render_all();
            }
        });
    }

    /// Renders what opening a channel changes: what was clicked for at once,
    /// the rest after the frame that shows it.
    pub(crate) fn render_opened(self: &Rc<Self>) {
        let step = |name: &'static str, part: &dyn Fn()| crate::stalls::step(name, part);
        let server = self.with_session(|session| (session.dm_mode, session.selected_guild));
        let another_server = self.server_shown.replace(server) != server;
        step("channels", &|| self.render_channels());
        step("channel-header", &|| self.render_channel_header());
        // Another server, or the DMs: that one is open is seen first, its
        // messages a frame later.
        if another_server {
            step("guilds", &|| self.render_guilds());
            self.clear_messages();
        } else {
            step("messages", &|| self.render_messages());
            step("composer", &|| self.render_composer());
        }
        step("typing", &|| self.render_typing());
        if self.render_rest_queued.replace(true) {
            return;
        }
        let app = Rc::downgrade(self);
        let rest = move || {
            let Some(app) = app.upgrade() else { return };
            app.render_rest_queued.set(false);
            // Does nothing where they are shown already.
            step("messages", &|| app.render_messages());
            step("composer", &|| app.render_composer());
            step("account-controls", &|| app.render_account_controls());
            step("user-bar", &|| app.render_user_bar());
            step("connection", &|| app.update_connection());
            app.review_call_question();
            // Each after a frame of its own: all three are lists.
            let app = Rc::downgrade(&app);
            glib::spawn_future_local(async move {
                let parts: [(&'static str, fn(&Rc<AppState>)); 3] = [
                    ("guilds", |app| app.render_guilds()),
                    ("members", |app| app.render_members()),
                    ("voice-panel", |app| app.render_voice_panel()),
                ];
                for (name, part) in parts {
                    crate::stalls::after_a_frame().await;
                    let Some(app) = app.upgrade() else { return };
                    crate::stalls::step(name, || part(&app));
                }
            });
        };
        if another_server {
            crate::widgets::after_next_paint(&self.window, rest);
        } else {
            glib::spawn_future_local(async move {
                crate::stalls::after_a_frame().await;
                rest();
            });
        }
    }

    pub(crate) fn render_all(self: &Rc<Self>) {
        // A redraw now makes a queued one needless.
        self.render_all_queued.set(false);
        let step = |name: &'static str, part: &dyn Fn()| crate::stalls::step(name, part);
        step("account-controls", &|| self.render_account_controls());
        step("user-bar", &|| self.render_user_bar());
        step("guilds", &|| self.render_guilds());
        step("channels", &|| self.render_channels());
        step("channel-header", &|| self.render_channel_header());
        step("messages", &|| self.render_messages());
        step("composer", &|| self.render_composer());
        step("members", &|| self.render_members());
        step("voice-panel", &|| self.render_voice_panel());
        step("typing", &|| self.render_typing());
        step("connection", &|| self.update_connection());
        self.review_call_question();
    }

    /// Records an account's connection coming back, and shows it if active.
    fn set_connection(self: &Rc<Self>, account: AccountId, state: ConnState) {
        let active = {
            let mut model = self.model.borrow_mut();
            if let Some(session) = model.sessions.get_mut(&account) {
                session.connection = state;
            }
            model.active == Some(account)
        };
        if active {
            self.update_connection();
            // The bar said Offline while the connection was down.
            self.render_user_bar();
        }
        // Each account's state shows in the account menu.
        self.render_account_controls();
    }

    /// Shows a banner while the gateway is not connected.
    pub(crate) fn update_connection(&self) {
        let state = self.with_session(|session| session.connection.clone());
        let name = self
            .with_session(|session| self.account_name(&session.account))
            .unwrap_or_default();
        let logging_in = format!("Logging in as {name}…");
        let (text, button) = match state {
            Some(ConnState::Connecting) => ("Connecting to Discord…", None),
            // Connected, not yet sent the account: servers, friends and DMs
            // are still on their way.
            Some(ConnState::Connected) => (logging_in.as_str(), None),
            Some(ConnState::Disconnected) => ("Disconnected. Reconnecting…", None),
            Some(ConnState::SignedOut) => ("Discord signed this account out.", Some("What Now?")),
            Some(ConnState::Stopped) => (
                "Discord closed the connection. Restart Kubecord to reconnect.",
                None,
            ),
            _ => ("", None),
        };
        self.banner.set_button_label(button);
        self.banner.set_title(text);
        self.banner.set_revealed(!text.is_empty());
    }

    /// Fills the status and account menu behind the user bar.
    pub(crate) fn render_account_controls(self: &Rc<Self>) {
        let (active, accounts) = {
            let model = self.model.borrow();
            (model.active, model.accounts.accounts().to_vec())
        };
        // Made anew only when it says something else: under the pointer it
        // would flicker.
        let shown = {
            let model = self.model.borrow();
            let default = self.capture.borrow().default_account;
            let accounts: Vec<_> = accounts
                .iter()
                .map(|account| {
                    let id = session::account_id(&account.token);
                    let state = model.sessions.get(&id).map(|session| format!("{:?}", session.connection));
                    (id, state, account.user_id == default)
                })
                .collect();
            format!("{active:?} {accounts:?}")
        };
        let names: Vec<_> = accounts.iter().map(|account| self.account_name(account)).collect();
        let shown = format!("{shown} {names:?}");
        if self.account_menu_shown.replace(shown.clone()) == shown {
            return;
        }
        clear_box(&self.account_popover_box);

        // Your profile card (it has the Edit Profile button, where the custom
        // status is set).
        let profile = gtk::Button::new();
        profile.add_css_class("flat");
        let profile_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        profile_row.append(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        profile_row.append(&label("Profile", &[]));
        profile.set_child(Some(&profile_row));
        let app = self.clone();
        let popover = self.account_popover.clone();
        profile.connect_clicked(move |button| {
            popover.popdown();
            let me = app
                .with_session(|session| session.store.read(|state| state.my_id()))
                .flatten();
            if let Some(me) = me {
                app.show_own_profile(me, button.upcast_ref());
            }
        });
        self.account_popover_box.append(&profile);
        self.account_popover_box
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let heading = label("STATUS", &["kc-category"]);
        heading.set_margin_start(6);
        heading.set_margin_top(4);
        self.account_popover_box.append(&heading);
        for (status, text) in [
            ("online", "Online"),
            ("idle", "Idle"),
            ("dnd", "Do Not Disturb"),
            ("invisible", "Invisible"),
        ] {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let dot = status_dot(if status == "invisible" {
                "offline"
            } else {
                status
            });
            dot.set_valign(gtk::Align::Center);
            dot.set_halign(gtk::Align::Center);
            // As wide as the icons above and below, so the words line up.
            let slot = gtk::CenterBox::new();
            slot.set_size_request(16, -1);
            slot.set_center_widget(Some(&dot));
            row.append(&slot);
            row.append(&label(text, &[]));
            button.set_child(Some(&row));
            let app = self.clone();
            let popover = self.account_popover.clone();
            button.connect_clicked(move |_| {
                popover.popdown();
                app.set_own_status(status);
            });
            self.account_popover_box.append(&button);
        }

        self.account_popover_box
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let heading = label("ACCOUNTS", &["kc-category"]);
        heading.set_margin_start(6);
        heading.set_margin_top(4);
        self.account_popover_box.append(&heading);

        for account in &accounts {
            let id = session::account_id(&account.token);
            let account_name = self.account_name(account);
            // The row: a wide switch button and a trailing Log Out button.
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_hexpand(true);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = label(&account_name, &[]);
            name.set_hexpand(true);
            row.append(&name);
            // Still logging in, or waiting its turn at launch: a spinner.
            let state = self
                .model
                .borrow()
                .sessions
                .get(&id)
                .map(|session| session.connection.clone());
            let busy = match &state {
                None => Some("Waiting to connect"),
                Some(ConnState::Connecting) => Some("Connecting…"),
                Some(ConnState::Connected) => Some("Logging in…"),
                Some(ConnState::Disconnected) => Some("Reconnecting…"),
                _ => None,
            };
            if let Some(what) = busy {
                let spinner = crate::widgets::loader(14);
                spinner.set_tooltip_text(Some(what));
                spinner.add_css_class("kc-account-spinner");
                row.append(&spinner);
            }
            if active == Some(id) {
                row.append(&gtk::Image::from_icon_name("object-select-symbolic"));
            }
            button.set_child(Some(&row));
            let app = self.clone();
            let popover = self.account_popover.clone();
            button.connect_clicked(move |_| {
                popover.popdown();
                app.switch_account(id);
            });
            line.append(&button);

            // A star: filled on the account shown at start; clicking sets
            // it (or, on the default, clears it).
            if let Some(user) = account.user_id {
                let is_default = self.capture.borrow().default_account == Some(user);
                let star = gtk::Button::from_icon_name(if is_default {
                    "starred-symbolic"
                } else {
                    "non-starred-symbolic"
                });
                star.add_css_class("flat");
                star.set_valign(gtk::Align::Center);
                star.set_tooltip_text(Some(if is_default {
                    "Default account (shown at start). Click to unset."
                } else {
                    "Set as default account (shown at start)"
                }));
                let app = self.clone();
                star.connect_clicked(move |_| {
                    app.update_prefs(|prefs| {
                        prefs.default_account = if is_default { None } else { Some(user) };
                    });
                    app.render_account_controls();
                });
                line.append(&star);
            }

            let log_out = gtk::Button::from_icon_name("system-log-out-symbolic");
            log_out.add_css_class("flat");
            log_out.set_tooltip_text(Some("Log Out"));
            log_out.set_valign(gtk::Align::Center);
            let app = self.clone();
            let popover = self.account_popover.clone();
            let name = account_name.clone();
            log_out.connect_clicked(move |_| {
                popover.popdown();
                app.confirm_log_out(id, &name);
            });
            line.append(&log_out);
            self.account_popover_box.append(&line);
        }

        let add = crate::menu::menu_item("Add Account…", false);
        let app = self.clone();
        let popover = self.account_popover.clone();
        add.connect_clicked(move |_| {
            popover.popdown();
            app.show_login();
        });
        self.account_popover_box.append(&add);
    }

    // -- composer --------------------------------------------------------

    // -- events ----------------------------------------------------------

    pub(crate) fn handle_event(self: &Rc<Self>, event: UiEvent) {
        match event {
            UiEvent::Run(work) => work(self as &dyn std::any::Any),
            UiEvent::LoginSuccess { user, token, label } => {
                let account = Account {
                    user_id: Some(user.id),
                    token: token.clone(),
                    label,
                };
                // Signing in again after Discord ended a session: the old
                // session, under its dead token, goes.
                {
                    let fresh = session::account_id(&token);
                    self.model.borrow_mut().sessions.retain(|id, session| {
                        *id == fresh || session.account.user_id != Some(user.id)
                    });
                }
                let save_error = self.persist_account(account.clone());
                let id = self.start_account(account);
                self.login.reset();
                self.stack.set_visible_child_name("chat");
                self.switch_account(id);
                if let Some(error) = save_error {
                    self.set_status(&error);
                }
            }
            UiEvent::LoginFailed { message } => self.login_failed(&message),
            UiEvent::Connected { account } => self.set_connection(account, ConnState::Connected),
            // A resumed session gets no READY: Discord replays what was
            // missed into the state already held, so it is ready again as it
            // stands. Left at Connected, the user bar would lose its status
            // dot for good after the first dropped connection.
            UiEvent::Resumed { account } => self.set_connection(account, ConnState::Ready),
            UiEvent::Ready { account, user } => {
                // The focused account is in: the others may connect now.
                if self.model.borrow().active == Some(account) {
                    self.start_waiting_accounts();
                }
                let mut save_error = None;
                {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account) {
                        session.connection = ConnState::Ready;
                        if let Some(user) = &user {
                            session.user = Some(user.clone());
                            session.account.user_id = Some(user.id);
                            // Name an account that was added without a label
                            // (e.g. a pasted token) by its user, once, so the
                            // list never has to fall back to filler text.
                            if session
                                .account
                                .label
                                .as_ref()
                                .is_none_or(|label| label.trim().is_empty())
                            {
                                session.account.label = Some(user.display_name().to_owned());
                            }
                            let account = session.account.clone();
                            model.accounts.upsert(account);
                            if let Err(error) = model.accounts.save() {
                                save_error = Some(format!("could not save accounts: {error}"));
                            }
                        }
                    }
                }
                self.resubscribe_after_ready(account);
                // This account's pinned servers and DMs, for the logger.
                self.sync_logger_pins();
                if self.model.borrow().active == Some(account) {
                    // The user bar leaves its spinner now; the rest follows
                    // with the store's own Ready, drawn once for both.
                    self.render_user_bar();
                    self.update_connection();
                    self.queue_render_all();
                    // Warm the favourite-GIF cache so the star on chat GIFs
                    // shows the right state; the picker refreshes it on open.
                    self.prefetch_gif_favorites();
                }
                if let Some(error) = save_error {
                    self.set_status(&error);
                }
            }
            UiEvent::StoreEvent { account, event } => {
                self.handle_store_event(account, event);
            }
            UiEvent::GatewayClosed {
                account,
                code,
                reason,
                fatal,
            } => {
                // 4004: Discord no longer takes the token.
                let signed_out = fatal && code == Some(4004);
                let active = {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account) {
                        session.connection = if signed_out {
                            ConnState::SignedOut
                        } else if fatal {
                            ConnState::Stopped
                        } else {
                            ConnState::Disconnected
                        };
                    }
                    model.active == Some(account)
                };
                if active {
                    self.update_connection();
                    self.render_user_bar();
                    if signed_out {
                        self.set_status("Discord signed this account out");
                        self.show_signed_out(account);
                    } else if fatal {
                        self.set_status(&format!("Discord closed the connection: {reason}"));
                    }
                }
            }
            UiEvent::VideoUpload {
                account,
                stream,
                upload,
            } => {
                self.video_info
                    .borrow_mut()
                    .uploads
                    .insert((account, stream), upload);
            }
            UiEvent::AccountChange { account, change } => self.account_change(account, change),
            UiEvent::RequiredAction { account, action } => {
                if self.model.borrow().active == Some(account) {
                    match action {
                        Some(action) => {
                            tracing::warn!(action, "discord requires an action on the account");
                            self.show_required_action(&action);
                        }
                        None => self.set_status("Discord has verified this account"),
                    }
                }
            }
            UiEvent::VoiceJoined {
                account,
                channel_id,
            } => {
                // The same call reports itself joined more than once (on
                // connecting, when ready, after a reconnect).
                let fresh = self
                    .model
                    .borrow()
                    .sessions
                    .get(&account)
                    .and_then(|session| session.voice.as_ref())
                    .is_none_or(|voice| voice.channel_id != channel_id);
                {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account) {
                        let guild_id = session.store.read(|state| {
                            state
                                .channels
                                .get(&channel_id)
                                .and_then(|channel| channel.guild_id)
                        });
                        // The microphone follows the channel's bitrate unless
                        // one is chosen (DM calls: Discord's 64 kbps).
                        let bitrate = session.store.read(|state| {
                            state.channels.get(&channel_id).and_then(|channel| channel.bitrate)
                        });
                        kc_media::audio::set_channel_bitrate(bitrate.unwrap_or(64_000));
                        let (muted, deafened, camera, streaming) = session
                            .voice
                            .as_ref()
                            .map(|voice| {
                                (voice.muted, voice.deafened, voice.camera, voice.streaming)
                            })
                            .unwrap_or((false, false, false, false));
                        let same = session.voice.as_ref().filter(|voice| voice.channel_id == channel_id);
                        let watching = same.and_then(|voice| voice.watching);
                        let since = same.map_or_else(std::time::Instant::now, |voice| voice.since);
                        session.voice = Some(VoiceUiState {
                            guild_id,
                            channel_id,
                            muted,
                            deafened,
                            camera,
                            streaming,
                            watching,
                            since,
                        });
                    }
                }
                let guild_id = self.model.borrow().sessions.get(&account).and_then(|session| session.voice.as_ref()?.guild_id);
                self.sounds_call_joined(account, guild_id, channel_id, fresh);
                if self.model.borrow().active == Some(account) {
                    self.render_voice_panel();
                    self.queue_sidebar();
                    self.refresh_voice_view();
                }
            }
            UiEvent::VoiceLeft { account, lost } => {
                self.sounds_call_left(account, lost);
                {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account) {
                        session.voice = None;
                    }
                }
                if self.model.borrow().active == Some(account) {
                    self.clear_ping();
                    self.clear_speaking();
                    self.focused_video.set(None);
                    self.render_voice_panel();
                    self.queue_sidebar();
                    // Leaving a DM call returns to its chat; a guild voice
                    // channel redraws its (now emptier) tiles.
                    self.render_messages();
                    self.refresh_voice_view();
                }
            }
            UiEvent::VoiceSpeaking {
                account,
                user_id,
                speaking,
            } => {
                self.record_speaking(account, user_id, speaking);
            }
            UiEvent::VoiceError { account, message } => {
                if self.model.borrow().active == Some(account) {
                    self.set_status(&message);
                }
            }
            UiEvent::VoicePing { account, millis } => {
                if self.model.borrow().active == Some(account) {
                    self.note_ping(millis);
                }
            }
            UiEvent::Interaction {
                account,
                name,
                data,
            } => self.on_interaction_event(account, &name, &data),
            UiEvent::CallRinging {
                account,
                channel_id,
                ringing,
                anyone,
            } => {
                // Our call stopped ringing the others (answered, declined,
                // or given up): stop the sound and drop the "Ringing …"
                // banner.
                if !anyone && self.calling_channel() == Some(channel_id) {
                    self.call_stopped_ringing();
                }
                // The banner names who is rung.
                if self.is_open(account, channel_id) {
                    self.refresh_voice_view();
                }
                if ringing {
                    self.call_notification(account, channel_id);
                    self.show_incoming_call(account, channel_id);
                } else {
                    self.dismiss_incoming_call(account, channel_id);
                }
            }
            UiEvent::VideoStarted {
                account,
                user_id,
                stream,
                feed,
            } => {
                // The first start after an update takes seconds to be ready
                // for video; one that is over by then has let go of its feed.
                let (app, waiting) = (self.clone(), std::sync::Arc::downgrade(&feed));
                crate::platform::when_media_ready(move || {
                    let Some(feed) = waiting.upgrade() else { return };
                    if let Some(video) = crate::live::LiveVideo::start(feed) {
                        app.videos
                            .borrow_mut()
                            .insert((account, user_id, stream), video);
                    }
                    app.update_popout((account, user_id, stream));
                    if app.model.borrow().active == Some(account) {
                        app.refresh_voice_view();
                    }
                });
            }
            UiEvent::VideoStopped {
                account,
                user_id,
                stream,
                feed,
            } => {
                // A newer video for the same person may already have
                // replaced this one; only remove the one that ended.
                let key = (account, user_id, stream);
                let ended = self
                    .videos
                    .borrow()
                    .get(&key)
                    .is_some_and(|video| std::sync::Arc::ptr_eq(&video.feed, &feed));
                if ended {
                    let video = self.videos.borrow_mut().remove(&key);
                    if let Some(video) = &video {
                        let (received, decoded) = video.progress();
                        tracing::info!(%user_id, stream, received, decoded, "video stopped");
                    }
                    if self.focused_video.get() == Some((user_id, stream)) {
                        self.focused_video.set(None);
                    }
                    // Its own window, if it had one, goes with it.
                    let popout = self.popouts.borrow_mut().remove(&key);
                    if let Some(popout) = popout {
                        popout.close();
                    }
                    if self.model.borrow().active == Some(account) {
                        self.refresh_voice_view();
                    }
                }
            }
            UiEvent::StreamWatch { account, user_id } => {
                {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account)
                        && let Some(voice) = &mut session.voice
                    {
                        voice.watching = user_id;
                    }
                }
                // Watching opens the stream enlarged; stopping clears it.
                match user_id {
                    Some(owner) => self.focused_video.set(Some((owner, true))),
                    None => {
                        if matches!(self.focused_video.get(), Some((_, true))) {
                            self.focused_video.set(None);
                        }
                    }
                }
                if self.model.borrow().active == Some(account) {
                    self.refresh_voice_view();
                }
            }
            UiEvent::StreamSwitched { account } => {
                if let Some(live) = self.live_stream.borrow_mut().as_mut().filter(|live| live.account == account) {
                    live.camera = false;
                }
                self.set_status("Now sharing your new choice");
            }
            UiEvent::StreamStarted { account } => {
                let started = {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account)
                        && let Some(voice) = &mut session.voice
                    {
                        !std::mem::replace(&mut voice.streaming, true)
                    } else {
                        false
                    }
                };
                if started {
                    self.play_sound(crate::sounds::SoundEvent::StreamStart);
                }
                if self.model.borrow().active == Some(account) {
                    self.set_status("Sharing screen");
                    self.render_voice_panel();
                }
            }
            UiEvent::StreamPreview { account, key, jpeg } => {
                self.own_stream_preview(account, key, jpeg);
            }
            UiEvent::StreamStopped { account } => {
                self.own_stream_ended(account);
                self.live_stream.borrow_mut().take_if(|live| live.account == account);
                let stopped = {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account)
                        && let Some(voice) = &mut session.voice
                    {
                        std::mem::replace(&mut voice.streaming, false)
                    } else {
                        false
                    }
                };
                if stopped {
                    self.play_sound(crate::sounds::SoundEvent::StreamStop);
                }
                if self.model.borrow().active == Some(account) {
                    self.set_status("");
                    self.render_voice_panel();
                }
            }
            UiEvent::StreamError { account, message } => {
                {
                    let mut model = self.model.borrow_mut();
                    if let Some(session) = model.sessions.get_mut(&account)
                        && let Some(voice) = &mut session.voice
                    {
                        voice.streaming = false;
                    }
                }
                if self.model.borrow().active == Some(account) {
                    self.set_status(&message);
                    self.render_voice_panel();
                }
            }
            UiEvent::CameraChoices {
                account,
                purpose,
                access,
                cameras,
            } => {
                self.show_camera_dialog(account, purpose, access, cameras);
            }
            UiEvent::CameraUnavailable {
                account,
                purpose,
                message,
            } => {
                self.reset_camera_ui(purpose);
                if self.model.borrow().active == Some(account) {
                    self.set_status(&message);
                }
            }
            UiEvent::CameraStarted { account } => {
                let changed = self.model.borrow().active == Some(account)
                    && self
                        .update_voice_flag(|voice| (!voice.camera).then(|| voice.camera = true))
                        .is_some();
                if changed {
                    self.render_voice_panel();
                }
            }
            UiEvent::CameraStopped { account } | UiEvent::CameraFailed { account } => {
                let changed = self.model.borrow().active == Some(account)
                    && self
                        .update_voice_flag(|voice| voice.camera.then(|| voice.camera = false))
                        .is_some();
                if changed {
                    self.render_voice_panel();
                }
            }
            UiEvent::HistoryFailed { account, channel, refused } => self.history_failed(account, channel, refused),
            UiEvent::Error { account, message } => {
                let active = self.model.borrow().active;
                if account.is_none() || account == active {
                    self.set_status(&message);
                }
            }
        }
    }

    pub(crate) fn handle_store_event(self: &Rc<Self>, account: AccountId, event: StoreEvent) {
        // A deleted message the logger kept stays, marked deleted.
        let event = match event {
            StoreEvent::MessageDeleted {
                channel_id,
                message_id,
            } if self.keep_deleted(account, channel_id, message_id) => StoreEvent::MessageUpdated {
                channel_id,
                message_id,
            },
            StoreEvent::HistoryLoaded(channel_id) => {
                // Off the main thread: what the log adds comes a moment
                // after the rows (the log can be busy, and is big).
                self.merge_logged_later(account, channel_id);
                StoreEvent::HistoryLoaded(channel_id)
            }
            // An edit replaced the message: its earlier versions go back on.
            StoreEvent::MessageUpdated {
                channel_id,
                message_id,
            } => {
                self.attach_edits(account, channel_id, message_id);
                StoreEvent::MessageUpdated {
                    channel_id,
                    message_id,
                }
            }
            other => other,
        };
        // Any signed-in account can notify, not only the one shown.
        if let StoreEvent::MessageAdded {
            channel_id,
            message_id,
        } = &event
        {
            self.message_notification(account, *channel_id, *message_id);
            self.count_behind_call(account, *channel_id, *message_id);
        }
        // Every account's command lists, so switching to one is not stale.
        if let StoreEvent::CommandsChanged(guild) = &event {
            self.forget_commands(account, *guild);
        }
        // A call goes on, and is heard, while another account shows.
        match &event {
            StoreEvent::VoiceStateUpdated { .. } | StoreEvent::VoiceStatesReplaced => self.sounds_voice_changed(account),
            StoreEvent::StreamUpdated(key) => self.sounds_stream_changed(account, key),
            _ => {}
        }
        if self.model.borrow().active != Some(account) {
            return;
        }
        let selected_channel = self
            .with_session(|session| session.selected_channel)
            .flatten();
        let selected_guild = self
            .with_session(|session| session.selected_guild)
            .flatten();
        match event {
            StoreEvent::Ready => {
                if let Some(me) = self
                    .active()
                    .and_then(|(_, _, store)| store.read(|state| state.me.as_ref().map(|me| me.id)))
                {
                    crate::safety::logged_in(me);
                }
                self.sync_session_guilds();
                // Land on the home view until the user picks a server.
                let first_run = self
                    .with_session_mut(|session| {
                        let fresh = session.selected_guild.is_none() && !session.dm_mode;
                        if fresh {
                            session.dm_mode = true;
                        }
                        fresh
                    })
                    .unwrap_or(false);
                let _ = first_run;
                self.queue_render_all();
            }
            StoreEvent::GuildAdded(_)
            | StoreEvent::GuildUpdated(_)
            | StoreEvent::GuildRemoved(_) => {
                self.sync_session_guilds();
                self.queue_sidebar();
                self.render_channel_header();
            }
            StoreEvent::CallStartUpdated(channel_id) => {
                self.queue_sidebar();
                let shown = self.with_session(|session| session.selected_channel).flatten() == Some(channel_id);
                if shown {
                    self.refresh_voice_view();
                }
            }
            StoreEvent::ChannelAdded(channel_id) | StoreEvent::ChannelUpdated(channel_id) => {
                self.queue_sidebar();
                self.render_channel_header();
                self.thread_changed(channel_id);
                if selected_channel == Some(channel_id) {
                    self.render_composer();
                }
                // A group DM's members are its recipients: someone added
                // or removed shows (or goes) in the member list at once.
                if group_members_changed(channel_id, selected_channel, selected_guild) {
                    self.render_members();
                }
            }
            StoreEvent::ChannelRemoved(channel_id) => {
                if selected_channel == Some(channel_id) {
                    self.with_session_mut(|session| session.selected_channel = None);
                    self.render_all();
                } else {
                    self.queue_sidebar();
                }
            }
            StoreEvent::RelationshipsUpdated => {
                self.queue_sidebar();
                if selected_channel.is_none() {
                    self.queue_friends();
                }
            }
            StoreEvent::MessageAdded {
                channel_id,
                message_id,
            } => {
                let author = self
                    .with_session(|session| {
                        session.store.read(|state| {
                            Some(state.messages.get(&channel_id)?.get(message_id)?.author.id)
                        })
                    })
                    .flatten();
                if let Some(author) = author {
                    self.clear_typing_for(channel_id, author);
                }
                self.message_added(channel_id, message_id);
                // The count of messages, where its thread is named.
                self.thread_changed(channel_id);
            }
            StoreEvent::MessageUpdated {
                channel_id,
                message_id,
            } => self.message_updated(channel_id, message_id),
            StoreEvent::ReactionsUpdated {
                channel_id,
                message_id,
            } => self.reactions_updated(channel_id, message_id),
            StoreEvent::MessageDeleted {
                channel_id,
                message_id,
            } => self.message_deleted(channel_id, message_id),
            StoreEvent::HistoryLoaded(channel_id) => {
                let timing = std::time::Instant::now();
                self.history_loaded(channel_id);
                if std::env::var_os("KC_TIMING").is_some() {
                    eprintln!("timing: history_loaded {:.1} ms", timing.elapsed().as_secs_f64() * 1000.0);
                }
                if selected_channel == Some(channel_id) && !self.call_over_chat(channel_id) {
                    self.ack_channel(channel_id);
                }
            }
            StoreEvent::GuildChannelsLoaded(guild) => {
                if let Some(session) = self.model.borrow_mut().sessions.get_mut(&account) {
                    session.loading_guild_channels.remove(&guild);
                    session.loaded_guild_channels.insert(guild);
                }
                if selected_guild == Some(guild) {
                    self.queue_sidebar();
                    self.queue_threads();
                }
            }
            StoreEvent::GuildMembersUpdated(_) => {}
            StoreEvent::MemberListUpdated(guild) => {
                self.online_count_came(guild);
                if selected_guild == Some(guild) {
                    self.queue_members();
                }
            }
            StoreEvent::Typing {
                channel_id,
                user_id,
            } => self.note_typing(channel_id, user_id),
            StoreEvent::PresenceUpdated { .. } => {
                if selected_guild.is_none() {
                    self.queue_sidebar();
                    self.render_dm_status();
                    if selected_channel.is_none() {
                        self.queue_friends();
                    }
                }
            }
            StoreEvent::SoundboardPlayed { channel_id, user_id, sound_id, volume, emoji } => {
                self.soundboard_played(channel_id, user_id, sound_id, volume, emoji);
            }
            StoreEvent::VoiceStateUpdated { .. } | StoreEvent::VoiceStatesReplaced => {
                self.sync_stage_suppression();
                self.queue_sidebar();
                self.render_voice_panel();
                self.voice_states_changed();
                self.review_call_question();
            }
            StoreEvent::ReadStateUpdated(_) => self.queue_sidebar(),
            StoreEvent::SettingsUpdated => {
                self.show_privacy_changes();
                self.queue_sidebar();
                self.render_user_bar();
            }
            StoreEvent::StreamUpdated(key) => {
                self.stream_viewers_changed(&key);
            }
            StoreEvent::VoiceServerUpdated { .. }
            | StoreEvent::BansUpdated(_)
            | StoreEvent::CommandsChanged(_) => {}
        }
    }

    /// Keeps the session's guild snapshot (used by the voice panel) current.
    pub(crate) fn sync_session_guilds(&self) {
        let mut model = self.model.borrow_mut();
        let Some(active) = model.active else { return };
        if let Some(session) = model.sessions.get_mut(&active) {
            session.guilds = session
                .store
                .read(|state| state.ordered_guilds().into_iter().cloned().collect());
        }
    }
}

/// A short, data-free name for a UI event, for the main-thread timing log.
fn event_label(event: &UiEvent) -> &'static str {
    match event {
        UiEvent::Run(_) => "run",
        UiEvent::LoginSuccess { .. } => "login-success",
        UiEvent::LoginFailed { .. } => "login-failed",
        UiEvent::Connected { .. } => "connected",
        UiEvent::Ready { .. } => "ready",
        UiEvent::Resumed { .. } => "resumed",
        UiEvent::StoreEvent { event, .. } => store_event_label(event),
        UiEvent::GatewayClosed { .. } => "gateway-closed",
        UiEvent::VideoUpload { .. } => "video-upload",
        UiEvent::RequiredAction { .. } => "required-action",
        UiEvent::VoiceJoined { .. } => "voice-joined",
        UiEvent::VoiceLeft { .. } => "voice-left",
        UiEvent::VoiceSpeaking { .. } => "voice-speaking",
        UiEvent::VoiceError { .. } => "voice-error",
        UiEvent::VoicePing { .. } => "voice-ping",
        UiEvent::CallRinging { .. } => "call-ringing",
        UiEvent::AccountChange { .. } => "account-change",
        UiEvent::Interaction { .. } => "interaction",
        UiEvent::StreamSwitched { .. } => "stream-switched",
        UiEvent::StreamStarted { .. } => "stream-started",
        UiEvent::StreamStopped { .. } => "stream-stopped",
        UiEvent::StreamPreview { .. } => "stream-preview",
        UiEvent::StreamError { .. } => "stream-error",
        UiEvent::VideoStarted { .. } => "video-started",
        UiEvent::VideoStopped { .. } => "video-stopped",
        UiEvent::StreamWatch { .. } => "stream-watch",
        UiEvent::CameraChoices { .. } => "camera-choices",
        UiEvent::CameraUnavailable { .. } => "camera-unavailable",
        UiEvent::CameraFailed { .. } => "camera-failed",
        UiEvent::CameraStarted { .. } => "camera-started",
        UiEvent::CameraStopped { .. } => "camera-stopped",
        UiEvent::HistoryFailed { .. } => "history-failed",
        UiEvent::Error { .. } => "error",
    }
}

/// A short, data-free name for a store event (the common hitch suspects).
fn store_event_label(event: &StoreEvent) -> &'static str {
    match event {
        StoreEvent::Ready => "store:ready",
        StoreEvent::GuildAdded(_) => "store:guild-added",
        StoreEvent::GuildUpdated(_) => "store:guild-updated",
        StoreEvent::GuildRemoved(_) => "store:guild-removed",
        StoreEvent::ChannelAdded(_) => "store:channel-added",
        StoreEvent::ChannelUpdated(_) => "store:channel-updated",
        StoreEvent::CallStartUpdated(_) => "store:call-start-updated",
        StoreEvent::ChannelRemoved(_) => "store:channel-removed",
        StoreEvent::MessageAdded { .. } => "store:message-added",
        StoreEvent::MessageUpdated { .. } => "store:message-updated",
        StoreEvent::ReactionsUpdated { .. } => "store:reactions-updated",
        StoreEvent::MessageDeleted { .. } => "store:message-deleted",
        StoreEvent::Typing { .. } => "store:typing",
        StoreEvent::PresenceUpdated { .. } => "store:presence",
        StoreEvent::SoundboardPlayed { .. } => "store:soundboard",
        StoreEvent::VoiceStateUpdated { .. } | StoreEvent::VoiceStatesReplaced => "store:voice-state",
        StoreEvent::VoiceServerUpdated { .. } => "store:voice-server",
        StoreEvent::StreamUpdated(_) => "store:stream",
        StoreEvent::RelationshipsUpdated => "store:relationships",
        StoreEvent::GuildChannelsLoaded(_) => "store:guild-channels",
        StoreEvent::GuildMembersUpdated(_) => "store:guild-members",
        StoreEvent::HistoryLoaded(_) => "store:history",
        StoreEvent::ReadStateUpdated(_) => "store:read-state",
        StoreEvent::SettingsUpdated => "store:settings",
        StoreEvent::MemberListUpdated(_) => "store:member-list",
        StoreEvent::BansUpdated(_) => "store:bans",
        StoreEvent::CommandsChanged(_) => "store:commands",
    }
}

thread_local! {
    /// Accounts not yet started at launch, waiting for the focused one.
    static WAITING_ACCOUNTS: std::cell::RefCell<Vec<Account>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The account shown at start: the default one if it is still logged in,
/// else the first. `accounts` must not be empty.
fn startup_account(accounts: &[Account], default: Option<Snowflake>) -> &Account {
    default
        .and_then(|user| accounts.iter().find(|account| account.user_id == Some(user)))
        .unwrap_or(&accounts[0])
}

#[cfg(test)]
mod default_account_tests {
    use super::*;

    fn account(user: Option<u64>, token: &str) -> Account {
        Account {
            user_id: user.map(Snowflake::new),
            token: kc_core::Token::new(token.to_owned()),
            label: None,
        }
    }

    #[test]
    fn the_default_account_is_shown_first_when_still_logged_in() {
        let accounts = [account(Some(1), "a"), account(Some(2), "b"), account(None, "c")];
        assert_eq!(startup_account(&accounts, Some(Snowflake::new(2))).user_id, Some(Snowflake::new(2)));
        assert_eq!(startup_account(&accounts, Some(Snowflake::new(9))).user_id, Some(Snowflake::new(1)));
        assert_eq!(startup_account(&accounts, None).user_id, Some(Snowflake::new(1)));
    }
}

/// Whether a change to `changed` alters the member list shown: a DM or
/// group DM's members are its recipients, so its own change does (a
/// server's member list is its own, updated by member events).
pub(crate) fn group_members_changed(
    changed: Snowflake,
    selected_channel: Option<Snowflake>,
    selected_guild: Option<Snowflake>,
) -> bool {
    selected_guild.is_none() && selected_channel == Some(changed)
}

#[cfg(test)]
mod group_member_tests {
    use super::*;

    /// The bug: removing someone from the group shown left them listed.
    #[test]
    fn the_group_shown_changing_redraws_its_members() {
        let (group, other, server) = (Snowflake::new(30), Snowflake::new(31), Snowflake::new(5));
        assert!(group_members_changed(group, Some(group), None));
        // Another group, or a channel of the server shown: not this list.
        assert!(!group_members_changed(other, Some(group), None));
        assert!(!group_members_changed(group, Some(group), Some(server)));
        assert!(!group_members_changed(group, None, None));
    }
}
