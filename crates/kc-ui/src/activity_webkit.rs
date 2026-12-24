//! What shows an Activity on Linux: a libadwaita window with WebKitGTK.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use libadwaita as adw;
use libadwaita::prelude::*;
use webkit6::prelude::*;

use super::frame::Frame;
use crate::shell::AppState;

pub(super) struct Shown {
    window: adw::Window,
    view: webkit6::WebView,
    manager: webkit6::UserContentManager,
}

thread_local! {
    /// One browsing session for every Activity: their sign-ins and
    /// saved games outlive a window.
    static SESSION: webkit6::NetworkSession = network_session();
}

fn network_session() -> webkit6::NetworkSession {
    let session = kc_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join("activities"))
        .and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            let cache = glib::user_cache_dir().join("kubecord").join("activities");
            let session = webkit6::NetworkSession::new(dir.to_str(), cache.to_str());
            if let Some(cookies) = session.cookie_manager() {
                cookies.set_persistent_storage(
                    dir.join("cookies.sqlite").to_str()?,
                    webkit6::CookiePersistentStorage::Sqlite,
                );
            }
            Some(session)
        })
        .unwrap_or_else(webkit6::NetworkSession::new_ephemeral);
    // The Activity is a frame inside our page: its own cookies are
    // third-party ones.
    if let Some(cookies) = session.cookie_manager() {
        cookies.set_accept_policy(webkit6::CookieAcceptPolicy::Always);
    }
    session
}

impl Shown {
    /// A window for an Activity, not yet presented. `frame` is who hears
    /// what happens in it, once set.
    pub(super) fn open(
        app: &Rc<AppState>,
        name: &str,
        application_id: Snowflake,
        frame: Rc<RefCell<Weak<Frame>>>,
    ) -> Option<Self> {
        let manager = webkit6::UserContentManager::new();
        manager.register_script_message_handler("kubecord", None);
        let view = SESSION.with(|session| {
            webkit6::WebView::builder()
                .user_content_manager(&manager)
                .network_session(session)
                .build()
        });
        view.set_vexpand(true);
        view.set_hexpand(true);
        view.set_background_color(&gtk::gdk::RGBA::BLACK);
        let inspector = app.capture.borrow().activity_inspector;
        install_mods(
            &manager,
            &app.capture.borrow().enabled_activity_mods,
            application_id,
        );
        if let Some(settings) = WebViewExt::settings(&view) {
            settings.set_user_agent(Some(kc_core::super_properties::user_agent()));
            settings.set_enable_developer_extras(inspector);
            // Development aid: the Activity's console on stdout.
            settings.set_enable_write_console_messages_to_stdout(
                std::env::var_os("KUBECORD_ACTIVITY_CONSOLE").is_some(),
            );
            settings.set_hardware_acceleration_policy(webkit6::HardwareAccelerationPolicy::Always);
            settings.set_enable_webgl(true);
            settings.set_media_playback_requires_user_gesture(false);
            settings.set_enable_fullscreen(true);
        }

        let window = adw::Window::new();
        window.set_title(Some(name));
        window.set_default_size(1100, 720);
        if let Some(application) = app.window.application() {
            window.set_application(Some(&application));
        }
        let header = adw::HeaderBar::new();
        let reload = gtk::Button::from_icon_name("view-refresh-symbolic");
        reload.set_tooltip_text(Some("Reload with Mods"));
        header.pack_start(&reload);
        let inspect = gtk::Button::from_icon_name("system-search-symbolic");
        inspect.set_tooltip_text(Some("Web Inspector"));
        inspect.set_visible(inspector);
        header.pack_start(&inspect);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&view));
        window.set_content(Some(&toolbar));

        let weak = frame.clone();
        manager.connect_script_message_received(Some("kubecord"), move |_, value| {
            if let Some(frame) = weak.borrow().upgrade() {
                frame.received(&value.to_str());
            }
        });
        watch(&view);
        let weak = frame.clone();
        reload.connect_clicked(move |_| {
            if let Some(frame) = weak.borrow().upgrade() {
                frame.reload_with_mods();
            }
        });
        let shown = view.downgrade();
        inspect.connect_clicked(move |_| {
            if let Some(inspector) = shown.upgrade().and_then(|view| view.inspector()) {
                inspector.show();
            }
        });
        let weak = frame.clone();
        window.connect_close_request(move |_| {
            if let Some(frame) = weak.borrow().upgrade() {
                frame.closed();
            }
            glib::Propagation::Proceed
        });
        Some(Self {
            window,
            view,
            manager,
        })
    }

    pub(super) fn load(&self, page: &str) {
        self.view
            .load_html(page, Some("https://discord.com/activities"));
    }

    pub(super) fn run(&self, script: &str) {
        self.view
            .evaluate_javascript(script, None, None, gtk::gio::Cancellable::NONE, |_| {});
    }

    pub(super) fn close(&self) {
        self.window.close();
    }

    pub(super) fn present(&self) {
        self.window.present();
    }

    /// The window dialogs about the Activity belong to.
    pub(super) fn parent(&self, _: &Rc<AppState>) -> gtk::Window {
        self.window.clone().upcast()
    }

    pub(super) fn set_mods(&self, enabled: &[String], application_id: Snowflake) {
        install_mods(&self.manager, enabled, application_id);
    }
}

/// Puts what becomes of a view into the log.
fn watch(view: &webkit6::WebView) {
    let began = std::time::Instant::now();
    view.connect_load_changed(move |_, event| {
        tracing::info!(?event, after_ms = began.elapsed().as_millis() as u64, "an activity's page");
    });
    view.connect_load_failed(|_, event, _, error| {
        tracing::warn!(?event, %error, "an activity's page did not load");
        false
    });
    view.connect_web_process_terminated(|_, why| {
        tracing::warn!(?why, "an activity's web process ended");
    });
    view.connect_is_web_process_responsive_notify(|view| {
        tracing::info!(responsive = view.is_web_process_responsive(), "an activity's web process");
    });
    // Whether there is anything to see: a view without a picture draws
    // nothing at all, not even its black background.
    let view = view.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_secs(8), move || {
        let Some(view) = view.upgrade().filter(|view| view.is_mapped()) else { return };
        let mut drawn = false;
        for _ in 0..5 {
            let snapshot = gtk::Snapshot::new();
            let shown = gtk::WidgetPaintable::new(Some(&view));
            shown.snapshot(&snapshot, f64::from(view.width()), f64::from(view.height()));
            drawn |= snapshot.to_node().is_some();
        }
        let renderer = view.native().and_then(|native| native.renderer()).map(|renderer| renderer.type_().name());
        tracing::info!(drawn, ?renderer, width = view.width(), height = view.height(), scale = view.scale_factor(), "an activity after 8 s");
    });
}

/// Adds the switched-on mods that run in `application_id` to an
/// Activity's view: their scripts and styles, in the Activity's frame
/// only (never the parent page). Their files are read now.
fn install_mods(
    manager: &webkit6::UserContentManager,
    enabled: &[String],
    application_id: Snowflake,
) {
    use crate::activity_mods::{RunAt, World};
    manager.remove_all_scripts();
    manager.remove_all_style_sheets();
    let frame = format!("https://{application_id}.discordsays.com/*");
    let allow = [frame.as_str()];
    for found in crate::activity_mods::enabled_for(application_id, enabled) {
        let (scripts, styles) = match found.sources() {
            Ok(sources) => sources,
            Err(error) => {
                tracing::warn!(activity_mod = %found.id, %error, "activity mod not loaded");
                continue;
            }
        };
        let time = match found.run_at {
            RunAt::Start => webkit6::UserScriptInjectionTime::Start,
            RunAt::End => webkit6::UserScriptInjectionTime::End,
        };
        let frames = webkit6::UserContentInjectedFrames::AllFrames;
        for source in &scripts {
            let script = match found.world {
                World::Page => webkit6::UserScript::new(source, frames, time, &allow, &[]),
                World::Isolated => webkit6::UserScript::for_world(
                    source,
                    frames,
                    time,
                    &format!("kubecord-mod-{}", found.id),
                    &allow,
                    &[],
                ),
            };
            manager.add_script(&script);
        }
        for source in &styles {
            manager.add_style_sheet(&webkit6::UserStyleSheet::new(
                source,
                frames,
                webkit6::UserStyleLevel::User,
                &allow,
                &[],
            ));
        }
        tracing::info!(activity_mod = %found.id, app = %application_id, "activity mod loaded");
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// A view as an Activity's shows the page `KC_PAGE` (HTML loaded as
    /// Discord's), and `KC_PICTURE` is what the window looked like after
    /// `KC_SECONDS`.
    #[gtk::test]
    #[ignore = "needs a page"]
    fn a_page_is_drawn() {
        adw::init().unwrap();
        let page = std::fs::read_to_string(std::env::var("KC_PAGE").unwrap()).unwrap();
        let seconds = std::env::var("KC_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(15);
        let session = webkit6::NetworkSession::new_ephemeral();
        let view = webkit6::WebView::builder().network_session(&session).build();
        view.set_vexpand(true);
        view.set_background_color(&gtk::gdk::RGBA::BLACK);
        let settings = WebViewExt::settings(&view).unwrap();
        settings.set_user_agent(Some(kc_core::super_properties::user_agent()));
        settings.set_enable_write_console_messages_to_stdout(true);
        settings.set_hardware_acceleration_policy(webkit6::HardwareAccelerationPolicy::Always);
        settings.set_enable_webgl(true);
        view.connect_load_changed(|_, event| println!("load {event:?}"));
        view.connect_load_failed(|_, _, address, error| {
            println!("load failed {address}: {error}");
            false
        });
        view.connect_web_process_terminated(|_, why| println!("the web process ended: {why:?}"));
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&view));
        let window = adw::Window::builder().default_width(1100).default_height(720).content(&toolbar).build();
        window.present();
        view.load_html(&page, Some("https://discord.com/activities"));
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(seconds) {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        let shown = gtk::WidgetPaintable::new(Some(&window));
        // Nothing while a game is about to be drawn again.
        let node = (0..2000).find_map(|_| {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
            let snapshot = gtk::Snapshot::new();
            gtk::prelude::PaintableExt::snapshot(&shown, &snapshot, 1100.0, 720.0);
            snapshot.to_node()
        });
        let texture = window.renderer().unwrap().render_texture(node.unwrap(), None);
        texture.save_to_png(std::env::var("KC_PICTURE").unwrap()).unwrap();
        println!("WebKit {}.{}.{}, {}", webkit6::functions::major_version(), webkit6::functions::minor_version(), webkit6::functions::micro_version(), window.renderer().unwrap().type_());
    }
}
