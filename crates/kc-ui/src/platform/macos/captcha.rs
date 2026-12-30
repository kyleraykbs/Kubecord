//! The captcha view: a window of its own with macOS's web view in it.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use objc2_web_kit::{
    WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView, WKWebViewConfiguration,
    WKWebsiteDataStore,
};

type Finish = Box<dyn FnOnce(Option<String>)>;

struct Shown {
    window: Retained<NSWindow>,
    page: Retained<WKUserContentController>,
    /// The window knows its delegate only weakly.
    _delegate: Retained<Delegate>,
}

thread_local! {
    /// The captcha on screen; one at a time.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

struct Ivars {
    finish: RefCell<Option<Finish>>,
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and there is no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: nothing is asked of who implements it.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the signatures the protocols name.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            self.answer(None);
        }
    }

    unsafe impl WKScriptMessageHandler for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: on the main thread, as this class is.
            let body = unsafe { message.body() };
            let Some(text) = body.downcast_ref::<NSString>().map(ToString::to_string) else { return };
            if let Some(token) = text.strip_prefix("token:") {
                self.answer(Some(token.to_owned()));
            } else if let Some(error) = text.strip_prefix("error:") {
                tracing::warn!(error, "the captcha reported a problem");
            }
        }
    }
);

impl Delegate {
    fn new(main: MainThreadMarker, finish: Finish) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars { finish: RefCell::new(Some(finish)) });
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }

    /// Hands the answer on, once, and closes the window. Not from inside
    /// WebKit's or the window's own call: what follows may open another.
    fn answer(&self, answer: Option<String>) {
        let Some(finish) = self.ivars().finish.borrow_mut().take() else { return };
        gtk::glib::idle_add_local_once(move || {
            if let Some(shown) = SHOWN.take() {
                // SAFETY: on the main thread; the handler was added by this name.
                unsafe { shown.page.removeScriptMessageHandlerForName(ns_string!("kubecord")) };
                shown.window.setDelegate(None);
                shown.window.close();
            }
            finish(answer);
        });
    }
}

/// Shows `page`; `finish` gets the captcha's token, or `None` when the window
/// is closed. Called once.
pub(crate) fn show_captcha(prompt: &str, page: &str, finish: impl FnOnce(Option<String>) + 'static) {
    let Some(main) = MainThreadMarker::new().filter(|_| SHOWN.with_borrow(Option::is_none)) else {
        return finish(None);
    };
    let delegate = Delegate::new(main, Box::new(finish));
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(520.0, 740.0));
    // SAFETY: made and used on the main thread, with values of the kinds the
    // methods take. The window is kept in SHOWN and does not free itself.
    let shown = unsafe {
        let setup = WKWebViewConfiguration::new(main);
        // Keeps nothing once the window is gone.
        setup.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
        let content = setup.userContentController();
        content.addScriptMessageHandler_name(ProtocolObject::from_ref(&*delegate), ns_string!("kubecord"));
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(main), frame, &setup);
        // The same browser Kubecord tells Discord it is.
        view.setCustomUserAgent(Some(&NSString::from_str(kc_core::super_properties::user_agent())));
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(main),
            frame,
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window.setTitle(&NSString::from_str(&format!("Kubecord: {prompt}")));
        window.setContentView(Some(&view));
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.center();
        // The page counts as discord.com, the only site the captcha runs on;
        // nothing is asked of Discord for it.
        view.loadHTMLString_baseURL(
            &NSString::from_str(page),
            NSURL::URLWithString(ns_string!("https://discord.com/")).as_deref(),
        );
        Shown { window, page: content, _delegate: delegate }
    };
    shown.window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(main).activate();
    SHOWN.set(Some(shown));
}
