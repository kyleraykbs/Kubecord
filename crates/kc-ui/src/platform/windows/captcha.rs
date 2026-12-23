//! The captcha view: a window of its own with WebView2, the web view that
//! comes with Windows. Without it installed the captcha counts as closed,
//! and the caller offers the browser.

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Controller,
    ICoreWebView2Environment, ICoreWebView2Environment10, ICoreWebView2Settings2,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW,
    IDC_ARROW, LoadCursorW, PostMessageW, RegisterClassW, SW_SHOW, SetWindowLongPtrW, ShowWindow, WINDOW_EX_STYLE,
    WM_CLOSE, WM_NCDESTROY, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

type Finish = Rc<dyn Fn(Option<String>)>;

/// What a captcha window has, for as long as it is open.
struct Open {
    /// Gives the answer; only the first counts.
    finish: Finish,
    controller: RefCell<Option<ICoreWebView2Controller>>,
}

const CLASS: PCWSTR = w!("KubecordCaptcha");
/// The site the page counts as: Discord's captcha runs on no other.
const SITE: PCWSTR = w!("https://discord.com/");
/// The page speaks to WebKit; this passes it on to WebView2.
const BRIDGE: PCWSTR = w!(
    "window.webkit = { messageHandlers: { kubecord: { postMessage: (message) => window.chrome.webview.postMessage(message) } } };"
);

/// Shows `page`; `finish` gets the captcha's token, or `None` when the
/// window is closed or cannot be shown.
pub(crate) fn show_captcha(prompt: &str, page: String, finish: impl Fn(Option<String>) + 'static) {
    let finish: Finish = Rc::new(finish);
    if let Err(error) = open(prompt, page, finish.clone()) {
        tracing::warn!(%error, "could not show the captcha");
        finish(None);
    }
}

fn open(prompt: &str, page: String, finish: Finish) -> Result<()> {
    // SAFETY: window calls on the thread that runs the message loop, with
    // strings that outlive them. The window owns `Open` until WM_NCDESTROY.
    let window = unsafe {
        let instance = GetModuleHandleW(None)?.into();
        // Registering it again just fails, which is fine.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(handle),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        });
        let owner = Some(GetActiveWindow()).filter(|window| !window.is_invalid());
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            &HSTRING::from(format!("Kubecord: {prompt}")),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            520,
            760,
            owner,
            None,
            Some(instance),
            None,
        )?;
        let open = Box::new(Open {
            finish: finish.clone(),
            controller: RefCell::new(None),
        });
        SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(open) as isize);
        let _ = ShowWindow(window, SW_SHOW);
        window
    };
    let folder = kc_core::paths::cache_dir()
        .map(|dir| dir.join("webview").to_string_lossy().into_owned())
        .unwrap_or_default();
    let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let ready = result.and_then(|()| {
            let environment = environment.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            fill(window, environment, page)
        });
        if let Err(error) = ready {
            tracing::warn!(%error, "the captcha view could not start");
            close(window);
        }
        Ok(())
    }));
    // SAFETY: the handler keeps itself alive until it has run.
    let started =
        unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder), None, &made) };
    if started.is_err() {
        close(window);
    }
    started
}

/// Asks the window to close, from inside a callback of the web view too.
fn close(window: HWND) {
    // SAFETY: posting to a window that is gone fails harmlessly.
    let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// The state of `window`, while it has one.
fn open_of<'a>(window: HWND) -> Option<&'a Open> {
    // SAFETY: only ever the pointer `open` stored, cleared before it is
    // freed; used on the one thread the window belongs to.
    unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Open).as_ref() }
}

/// Puts the web view into the window and the page into the web view.
fn fill(window: HWND, environment: ICoreWebView2Environment, page: String) -> Result<()> {
    // SAFETY: COM calls on the thread the web view belongs to.
    unsafe {
        // Private: nothing is kept once the window is gone.
        let private = environment.cast::<ICoreWebView2Environment10>()?;
        let options = private.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(true)?;
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let shown = result.and_then(|()| {
                let controller = controller.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
                show_page(window, &environment, controller, page)
            });
            if let Err(error) = shown {
                tracing::warn!(%error, "the captcha page could not be shown");
                close(window);
            }
            Ok(())
        }));
        private.CreateCoreWebView2ControllerWithOptions(window, &options, &made)
    }
}

fn show_page(
    window: HWND,
    environment: &ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
    page: String,
) -> Result<()> {
    // Closed before the web view was ready.
    let Some(open) = open_of(window) else {
        // SAFETY: a controller nothing else uses.
        return unsafe { controller.Close() };
    };
    // SAFETY: COM calls on the thread the web view belongs to; out
    // parameters live through each call.
    unsafe {
        let mut area = RECT::default();
        GetClientRect(window, &mut area)?;
        controller.SetBounds(area)?;
        let view = controller.CoreWebView2()?;
        let settings = view.Settings()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        // The same browser Kubecord tells Discord it is.
        settings
            .cast::<ICoreWebView2Settings2>()?
            .SetUserAgent(&HSTRING::from(kc_core::super_properties::user_agent()))?;
        view.AddScriptToExecuteOnDocumentCreated(
            BRIDGE,
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(()))),
        )?;
        let mut token = 0;
        // Everything asked of discord.com is answered here, so the view
        // itself never talks to Discord.
        view.AddWebResourceRequestedFilter(w!("https://discord.com/*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        let environment = environment.clone();
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, request| {
                let Some(request) = request else { return Ok(()) };
                let body = SHCreateMemStream(Some(page.as_bytes()));
                let answer = environment.CreateWebResourceResponse(
                    body.as_ref(),
                    200,
                    w!("OK"),
                    w!("Content-Type: text/html; charset=utf-8"),
                )?;
                request.SetResponse(&answer)
            })),
            &mut token,
        )?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, message| {
                let Some(message) = message else { return Ok(()) };
                let mut text = PWSTR::null();
                message.TryGetWebMessageAsString(&mut text)?;
                let text = CoTaskMemPWSTR::from(text).to_string();
                if let Some(token) = text.strip_prefix("token:") {
                    if let Some(open) = open_of(window) {
                        (open.finish)(Some(token.to_owned()));
                    }
                    close(window);
                } else if let Some(error) = text.strip_prefix("error:") {
                    tracing::warn!(error, "the captcha reported a problem");
                }
                Ok(())
            })),
            &mut token,
        )?;
        *open.controller.borrow_mut() = Some(controller);
        view.Navigate(SITE)
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_SIZE => {
            let controller = open_of(window).and_then(|open| open.controller.borrow().clone());
            if let Some(controller) = controller {
                let mut area = RECT::default();
                // SAFETY: this window's own size, and its own web view.
                unsafe {
                    if GetClientRect(window, &mut area).is_ok() {
                        let _ = controller.SetBounds(area);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: closing this very window.
            let _ = unsafe { DestroyWindow(window) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: the pointer stored by `open`, taken back exactly once.
            let open = unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) } as *mut Open;
            if !open.is_null() {
                // SAFETY: as above.
                let open = unsafe { Box::from_raw(open) };
                if let Some(controller) = open.controller.borrow_mut().take() {
                    // SAFETY: the web view of the window that is going.
                    let _ = unsafe { controller.Close() };
                }
                // Does nothing if the captcha was solved.
                (open.finish)(None);
            }
            LRESULT(0)
        }
        // SAFETY: passing on exactly what was received.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
