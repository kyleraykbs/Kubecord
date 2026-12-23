//! The captcha view. Without WebView2 the captcha counts as closed, and the
//! caller offers the browser.

use std::cell::Cell;
use std::rc::Rc;

use super::webview::{Events, Setup, WebWindow};

/// Development aid (`KUBECORD_DEMO=captcha`): a page that solves itself.
pub(super) fn demo() {
    let page = "<script>window.webkit.messageHandlers.kubecord.postMessage('token:made-up')</script>";
    show_captcha("Demo", page.to_owned(), |answer| println!("demo: captcha answered: {answer:?}"));
}

/// Shows `page`; `finish` gets the captcha's token, or `None` when the
/// window is closed or cannot be shown. Called once.
pub(crate) fn show_captcha(prompt: &str, page: String, finish: impl Fn(Option<String>) + 'static) {
    let finish = Rc::new(finish);
    let solved = Rc::new(Cell::new(None));
    let window: Rc<Cell<Option<WebWindow>>> = Rc::default();
    let setup = Setup {
        title: format!("Kubecord: {prompt}"),
        size: (520, 760),
        // Everything asked of discord.com: the view itself never talks to
        // Discord, but the captcha runs on no other site.
        answered: "https://discord.com/*",
        address: "https://discord.com/",
        folder: "webview",
        private: true,
        inspector: false,
        on_top_of_app: true,
        autoplay: false,
        menu: &[],
    };
    let (answer, shown) = (solved.clone(), window.clone());
    let closed = finish.clone();
    let events = Events {
        message: Box::new(move |text| {
            if let Some(token) = text.strip_prefix("token:") {
                answer.set(Some(token.to_owned()));
                if let Some(window) = shown.get() {
                    window.close();
                }
            } else if let Some(error) = text.strip_prefix("error:") {
                tracing::warn!(error, "the captcha reported a problem");
            }
        }),
        menu: Box::new(|_| {}),
        closed: Box::new(move || closed(solved.take())),
        link: None,
        failed: None,
    };
    match WebWindow::open(setup, events) {
        Ok(opened) => {
            window.set(Some(opened));
            opened.load(page);
        }
        Err(error) => {
            tracing::warn!(%error, "could not show the captcha");
            finish(None);
        }
    }
}
