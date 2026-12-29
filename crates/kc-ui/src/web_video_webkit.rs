//! The web view of a website's video on Linux: WebKitGTK's widget.

use gtk::glib;
use gtk::prelude::*;
use webkit6::prelude::*;

use super::PAGE_ADDRESS;
use super::chat::Heard;

thread_local! {
    /// Shared by the videos of a run, and gone with it.
    static SESSION: webkit6::NetworkSession = webkit6::NetworkSession::new_ephemeral();
}

#[derive(Clone)]
pub(super) struct View {
    view: webkit6::WebView,
    manager: webkit6::UserContentManager,
}

#[derive(Clone)]
pub(super) struct WeakView(glib::WeakRef<webkit6::WebView>, glib::WeakRef<webkit6::UserContentManager>);

impl WeakView {
    pub(super) fn upgrade(&self) -> Option<View> {
        Some(View { view: self.0.upgrade()?, manager: self.1.upgrade()? })
    }
}

impl View {
    /// WebKit fills the screen with the window it is in, by itself.
    pub(super) const FILLS_SCREEN: bool = true;

    pub(super) fn new() -> Self {
        let (view, manager) = new_view();
        Self { view, manager }
    }

    pub(super) fn downgrade(&self) -> WeakView {
        WeakView(self.view.downgrade(), self.manager.downgrade())
    }

    pub(super) fn widget(&self) -> &gtk::Widget {
        self.view.upcast_ref()
    }

    pub(super) fn load(&self, page: String) {
        self.view.load_html(&page, Some(PAGE_ADDRESS));
    }

    /// Runs `script` in the page.
    pub(super) fn run(&self, script: &str) {
        self.view.evaluate_javascript(script, None, None, gtk::gio::Cancellable::NONE, |_| {});
    }

    /// Frees what runs the page, at once.
    pub(super) fn end(&self) {
        self.view.terminate_web_process();
    }

    /// WebKit notices by itself.
    pub(super) fn leave_full_screen(&self) {}

    pub(super) fn connect(&self, heard: impl Fn(Heard) + 'static) {
        let heard = std::rc::Rc::new(heard);
        let tell = heard.clone();
        self.manager.connect_script_message_received(Some("kubecord"), move |_, value| {
            tell(Heard::Message(value.to_str().to_string()));
        });
        let tell = heard.clone();
        self.view.connect_create(move |_, action| {
            if let Some(uri) = action.clone().request().and_then(|request| request.uri()) {
                tell(Heard::Link(uri.to_string()));
            }
            None
        });
        // A menu of the page's (Reload, Back) means nothing here.
        self.view.connect_context_menu(|_, _, _| true);
        self.view.connect_permission_request(|_, request| {
            request.deny();
            true
        });
        let tell = heard.clone();
        self.view.connect_web_process_terminated(move |_, _| tell(Heard::Ended));
        let tell = heard.clone();
        self.view.connect_enter_fullscreen(move |_| {
            tell(Heard::FullScreen(true));
            false
        });
        self.view.connect_leave_fullscreen(move |_| {
            heard(Heard::FullScreen(false));
            false
        });
    }
}

fn new_view() -> (webkit6::WebView, webkit6::UserContentManager) {
    let manager = webkit6::UserContentManager::new();
    manager.register_script_message_handler("kubecord", None);
    // The click was on our play button: the player starts by itself, with sound.
    let policies = webkit6::WebsitePolicies::builder().autoplay(webkit6::AutoplayPolicy::Allow).build();
    let view = SESSION.with(|session| {
        webkit6::WebView::builder().user_content_manager(&manager).network_session(session).website_policies(&policies).build()
    });
    view.set_background_color(&gtk::gdk::RGBA::BLACK);
    if let Some(settings) = WebViewExt::settings(&view) {
        settings.set_media_playback_requires_user_gesture(false);
        settings.set_enable_fullscreen(true);
        // Development aid: the player's console on stdout.
        settings.set_enable_write_console_messages_to_stdout(std::env::var_os("KUBECORD_VIDEO_CONSOLE").is_some());
    }
    // Development aid: what the player's picture is like, each second.
    if std::env::var_os("KUBECORD_VIDEO_STATS").is_some() {
        manager.add_script(&webkit6::UserScript::new(STATS, webkit6::UserContentInjectedFrames::AllFrames, webkit6::UserScriptInjectionTime::End, &[], &[]));
    }
    (view, manager)
}

/// Run in every frame of the page for `KUBECORD_VIDEO_STATS`.
const STATS: &str = r#"
if (window !== top) {
  const tell = (text) => window.webkit.messageHandlers.kubecord.postMessage("stats:" + text);
  addEventListener("error", (event) => tell("error " + event.message));
  let last = 0;
  setInterval(() => {
    const video = document.querySelector("video");
    if (!video) return tell("no video yet: " + document.title);
    const q = video.getVideoPlaybackQuality(), ranges = [];
    for (let i = 0; i < video.buffered.length; i++) ranges.push(video.buffered.start(i).toFixed(1) + "-" + video.buffered.end(i).toFixed(1));
    tell("at=" + video.currentTime.toFixed(1) + " picture=" + video.videoWidth + "x" + video.videoHeight +
      " shown=" + innerWidth + "x" + innerHeight + "@" + devicePixelRatio + " frames=" + (q.totalVideoFrames - last) +
      " dropped=" + q.droppedVideoFrames + " volume=" + video.volume + " muted=" + video.muted + " ready=" + video.readyState +
      " network=" + video.networkState + " paused=" + video.paused + " buffered=" + ranges.join(",") + " error=" + video.error?.message);
    last = q.totalVideoFrames;
  }, 1000);
}"#;
