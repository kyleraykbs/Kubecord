//! What shows an Activity on a Mac: a window with macOS's own web view.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSButton, NSEvent, NSEventModifierFlags, NSImage, NSLayoutAttribute,
    NSTitlebarAccessoryViewController, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{NSError, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::frame::Frame;
use crate::shell::AppState;

pub(super) struct Shown {
    window: Retained<ActivityWindow>,
    view: Retained<WKWebView>,
    page: Retained<WKUserContentController>,
    /// The window and the view know it only weakly.
    delegate: Retained<Delegate>,
}

struct Ivars {
    /// Who hears what happens in the window, once set.
    frame: Rc<RefCell<Weak<Frame>>>,
}

define_class!(
    // SAFETY: NSWindow may be subclassed, and there is no Drop.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    struct ActivityWindow;

    impl ActivityWindow {
        /// The usual keys: Kubecord has no menu bar entries for them to come
        /// from.
        #[unsafe(method(performKeyEquivalent:))]
        fn key(&self, event: &NSEvent) -> bool {
            self.pressed(event)
        }
    }
);

impl ActivityWindow {
    fn pressed(&self, event: &NSEvent) -> bool {
        let held = event.modifierFlags()
            & (NSEventModifierFlags::Command
                | NSEventModifierFlags::Shift
                | NSEventModifierFlags::Option
                | NSEventModifierFlags::Control);
        let key = event.charactersIgnoringModifiers().map(|key| key.to_string().to_lowercase());
        let action = match (key.as_deref(), held) {
            (Some("w"), NSEventModifierFlags::Command) => {
                self.performClose(None);
                return true;
            }
            (Some(key), NSEventModifierFlags::Command) => edit(key),
            (Some("z"), held) if held == NSEventModifierFlags::Command | NSEventModifierFlags::Shift => Some(sel!(redo:)),
            _ => None,
        };
        // SAFETY: the actions take their sender, as sendAction passes it.
        if let Some(action) = action
            && unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(action, None, Some(self)) }
        {
            return true;
        }
        // SAFETY: NSWindow's own.
        unsafe { msg_send![super(self), performKeyEquivalent: event] }
    }
}

fn edit(key: &str) -> Option<Sel> {
    Some(match key {
        "c" => sel!(copy:),
        "v" => sel!(paste:),
        "x" => sel!(cut:),
        "a" => sel!(selectAll:),
        "z" => sel!(undo:),
        _ => return None,
    })
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and there is no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: nothing is asked of who implements it.
    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        #[unsafe(method(reload:))]
        fn reload(&self, _: Option<&AnyObject>) {
            if let Some(frame) = self.frame() {
                frame.reload_with_mods();
            }
        }
    }

    // SAFETY: the methods have the signatures the protocols name.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            if let Some(frame) = self.frame() {
                frame.closed();
            }
        }
    }

    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn loaded(&self, _: &WKWebView, _: Option<&AnyObject>) {
            tracing::info!("an activity's page is loaded");
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn ended(&self, _: &WKWebView) {
            tracing::warn!("an activity's web process ended");
        }
    }

    unsafe impl WKScriptMessageHandler for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: on the main thread, as this class is.
            let (body, from_page) = unsafe { (message.body(), message.frameInfo().isMainFrame()) };
            // The page around the Activity is the only one to be believed.
            let Some(text) = body.downcast_ref::<NSString>().filter(|_| from_page) else { return };
            if let Some(frame) = self.frame() {
                frame.received(&text.to_string());
            }
        }
    }
);

impl Delegate {
    fn new(main: MainThreadMarker, frame: Rc<RefCell<Weak<Frame>>>) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars { frame });
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }

    fn frame(&self) -> Option<Rc<Frame>> {
        self.ivars().frame.borrow().upgrade()
    }
}

/// An Activity is a page of another site within ours, and Safari's guard
/// against tracking keeps such a page from its own cookies and saved games:
/// it would never stay signed in. There is no public switch for an app.
fn let_it_keep_things(setup: &WKWebViewConfiguration, store: &WKWebsiteDataStore) {
    // SAFETY: only called where they exist; both take one plain value.
    unsafe {
        let guard = sel!(_setResourceLoadStatisticsEnabled:);
        if store.respondsToSelector(guard) {
            let () = msg_send![store, _setResourceLoadStatisticsEnabled: false];
        }
        let preferences = setup.preferences();
        let blocking = sel!(_setStorageBlockingPolicy:);
        if preferences.respondsToSelector(blocking) {
            // _WKStorageBlockingPolicyAllowAll
            let () = msg_send![&*preferences, _setStorageBlockingPolicy: 0isize];
        }
    }
}

impl Shown {
    /// A window for an Activity, not yet presented.
    pub(super) fn open(
        app: &Rc<AppState>,
        name: &str,
        application_id: Snowflake,
        frame: Rc<RefCell<Weak<Frame>>>,
    ) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let delegate = Delegate::new(main, frame);
        let size = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1100.0, 720.0));
        // SAFETY: made and used on the main thread, with values of the kinds
        // the methods take. The window is kept here and does not free itself.
        let shown = unsafe {
            let setup = WKWebViewConfiguration::new(main);
            // Their sign-ins and saved games outlive a window.
            let store = WKWebsiteDataStore::defaultDataStore(main);
            setup.setWebsiteDataStore(&store);
            let_it_keep_things(&setup, &store);
            setup.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
            setup.preferences().setElementFullscreenEnabled(true);
            let page = setup.userContentController();
            page.addScriptMessageHandler_name(ProtocolObject::from_ref(&*delegate), ns_string!("kubecord"));
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(main), size, &setup);
            // The same browser Kubecord tells Discord it is.
            view.setCustomUserAgent(Some(&NSString::from_str(kc_core::super_properties::user_agent())));
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            if app.capture.borrow().activity_inspector && view.respondsToSelector(sel!(setInspectable:)) {
                view.setInspectable(true);
            }
            let window: Retained<ActivityWindow> = msg_send![
                ActivityWindow::alloc(main),
                initWithContentRect: size,
                styleMask: NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ];
            window.setReleasedWhenClosed(false);
            window.setTitle(&NSString::from_str(name));
            window.setContentView(Some(&view));
            window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            let reload = NSButton::buttonWithTitle_target_action(
                ns_string!("Reload with Mods"),
                Some(&delegate),
                Some(sel!(reload:)),
                main,
            );
            let beside = NSTitlebarAccessoryViewController::new(main);
            beside.setView(&reload);
            beside.setLayoutAttribute(NSLayoutAttribute::Trailing);
            window.addTitlebarAccessoryViewController(&beside);
            window.makeFirstResponder(Some(&view));
            window.center();
            Self { window, view, page, delegate }
        };
        shown.set_mods(&app.capture.borrow().enabled_activity_mods, application_id);
        Some(shown)
    }

    pub(super) fn load(&self, page: &str) {
        // SAFETY: on the main thread, as `Shown` is.
        unsafe {
            self.view.loadHTMLString_baseURL(
                &NSString::from_str(page),
                NSURL::URLWithString(ns_string!("https://discord.com/activities")).as_deref(),
            );
        }
    }

    pub(super) fn run(&self, script: &str) {
        // SAFETY: as above.
        unsafe { self.view.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
    }

    pub(super) fn close(&self) {
        self.window.close();
    }

    pub(super) fn present(&self) {
        self.window.makeKeyAndOrderFront(None);
        NSApplication::sharedApplication(self.window.mtm()).activate();
    }

    /// Saves what the web view shows (a TIFF, whatever `path` is called) as
    /// soon as it has made a picture of it.
    pub(super) fn picture(&self, path: &std::path::Path) -> Result<(), String> {
        let path = NSString::from_str(path.to_str().ok_or("not a path macOS can take")?);
        let save = block2::RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            // SAFETY: WebKit hands over one of the two, valid for the call.
            let (image, error) = unsafe { (image.as_ref(), error.as_ref()) };
            match image.and_then(NSImage::TIFFRepresentation) {
                Some(data) => drop(data.writeToFile_atomically(&path, true)),
                None => tracing::warn!(?error, "no picture of the activity"),
            }
        });
        // SAFETY: on the main thread, as `Shown` is.
        unsafe { self.view.takeSnapshotWithConfiguration_completionHandler(None, &save) };
        Ok(())
    }

    /// The window dialogs about the Activity belong to: this one can hold
    /// none.
    pub(super) fn parent(&self, app: &Rc<AppState>) -> gtk::Window {
        app.window.present();
        app.window.clone().upcast()
    }

    pub(super) fn set_mods(&self, enabled: &[String], application_id: Snowflake) {
        // SAFETY: on the main thread, as `Shown` is.
        unsafe {
            self.page.removeAllUserScripts();
            for script in crate::activity_mods::as_scripts(enabled, application_id) {
                self.page.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(self.window.mtm()),
                    &NSString::from_str(&script),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                ));
            }
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        // SAFETY: on the main thread; the handler was added by this name.
        unsafe {
            self.page.removeScriptMessageHandlerForName(ns_string!("kubecord"));
            self.view.setNavigationDelegate(None);
            // Its sound ends with the page.
            self.view.loadHTMLString_baseURL(ns_string!(""), None);
        }
        self.window.setDelegate(None);
        // This may be within the window's own closing.
        let kept = (self.window.clone(), self.view.clone(), self.delegate.clone());
        glib::idle_add_local_once(move || drop(kept));
    }
}
