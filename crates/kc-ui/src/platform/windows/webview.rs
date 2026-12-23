//! A window of its own with WebView2, the web view that comes with
//! Windows, for one page that Kubecord writes itself.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, CreateCoreWebView2EnvironmentWithOptions,
    GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2,
    ICoreWebView2Controller, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions, ICoreWebView2Environment10, ICoreWebView2Settings2,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR,
    ContainsFullScreenElementChangedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    ExecuteScriptCompletedHandler, NewWindowRequestedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CW_USEDEFAULT, CreateMenu, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetClassNameW, GetClientRect, GetWindowLongPtrW, IDC_ARROW, LoadCursorW, MF_STRING, PostMessageW, RegisterClassW, SW_RESTORE,
    SW_SHOW, SetForegroundWindow, SetMenu, SetWindowLongPtrW, ShowWindow, WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND,
    WM_NCDESTROY, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW, GWL_STYLE, GetMenu, GetWindowPlacement, HMENU, HWND_TOP,
    SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPlacement, SetWindowPos, SetWindowTextW,
    WINDOWPLACEMENT,
};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

/// How a web window is set up.
pub(crate) struct Setup {
    pub title: String,
    pub size: (i32, i32),
    /// Requests that match are answered with the page instead of going out.
    pub answered: &'static str,
    /// The address the page is shown under.
    pub address: &'static str,
    /// Its folder in the cache; private windows keep nothing in it.
    pub folder: &'static str,
    pub private: bool,
    /// Whether the web inspector can be opened.
    pub inspector: bool,
    /// Stays in front of Kubecord's own window.
    pub on_top_of_app: bool,
    /// Sound and video start without a click in the page.
    pub autoplay: bool,
    /// Entries for its menu bar; none: no bar.
    pub menu: &'static [&'static str],
}

pub(crate) struct Events {
    /// What the page posts to `window.webkit.messageHandlers.kubecord`.
    pub message: Box<dyn Fn(&str)>,
    /// A menu entry was chosen, by its place.
    pub menu: Box<dyn Fn(usize)>,
    /// The window is gone. Called exactly once.
    pub closed: Box<dyn Fn()>,
    /// The page wants to open an address in another window; without this
    /// nothing happens then.
    pub link: Option<Box<dyn Fn(&str)>>,
    /// The web view could not start; `closed` follows.
    pub failed: Option<Box<dyn Fn()>>,
}

/// What an open window has.
struct Open {
    setup: Setup,
    events: Events,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    /// The page to answer with, and whether to show it once there is a view.
    page: RefCell<Rc<str>>,
    waiting: Cell<bool>,
    /// Run at the start of every document.
    scripts: RefCell<Vec<String>>,
    /// The view's names for them, to take them out again.
    added: RefCell<Vec<String>>,
    /// How the window was before it filled the screen.
    before: Cell<Option<Before>>,
}

#[derive(Clone, Copy)]
struct Before {
    style: isize,
    place: WINDOWPLACEMENT,
    menu: HMENU,
}

/// A web window, for as long as it is open; after that nothing it is told
/// does anything.
#[derive(Clone, Copy)]
pub(crate) struct WebWindow(HWND);

const CLASS: PCWSTR = w!("KubecordWeb");
/// The pages speak to WebKit; this passes it on to WebView2. Not to the
/// frames inside: those are other people's.
const BRIDGE: &str = "if (window === window.top) window.webkit = { messageHandlers: { kubecord: { postMessage: (message) => window.chrome.webview.postMessage(message) } } };";

impl WebWindow {
    /// Opens a window; [`Self::load`] gives it its page. Without WebView2
    /// it closes again, with the reason in the log.
    pub(crate) fn open(setup: Setup, events: Events) -> Result<Self> {
        // SAFETY: window calls on the thread that runs the message loop,
        // with strings that outlive them. The window owns its `Open` until
        // WM_NCDESTROY.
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
            let owner = Some(GetActiveWindow()).filter(|window| setup.on_top_of_app && !window.is_invalid());
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                &HSTRING::from(setup.title.as_str()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                setup.size.0,
                setup.size.1,
                owner,
                None,
                Some(instance),
                None,
            )?;
            if !setup.menu.is_empty() {
                let bar = CreateMenu()?;
                for (index, entry) in setup.menu.iter().enumerate() {
                    AppendMenuW(bar, MF_STRING, index + 1, &HSTRING::from(*entry))?;
                }
                SetMenu(window, Some(bar))?;
            }
            window
        };
        let folder = kc_core::paths::cache_dir()
            .map(|dir| dir.join(setup.folder).to_string_lossy().into_owned())
            .unwrap_or_default();
        let options = setup.autoplay.then(|| {
            let options = CoreWebView2EnvironmentOptions::default();
            // SAFETY: nothing else has the options yet.
            unsafe { options.set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required".to_owned()) };
            ICoreWebView2EnvironmentOptions::from(options)
        });
        let open = Box::new(Open {
            setup,
            events,
            controller: RefCell::new(None),
            page: RefCell::new(Rc::from("")),
            waiting: Cell::new(false),
            scripts: RefCell::new(vec![BRIDGE.to_owned()]),
            added: RefCell::new(Vec::new()),
            before: Cell::new(None),
        });
        // SAFETY: as above.
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(open) as isize);
            let _ = ShowWindow(window, SW_SHOW);
        }
        let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
            or_close(window, result.and_then(|()| fill(window, environment.ok_or_else(failed)?)));
            Ok(())
        }));
        // SAFETY: the handler keeps itself alive until it has run.
        or_close(window, unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder), options.as_ref(), &made)
        });
        Ok(Self(window))
    }

    fn state(&self) -> Option<&Open> {
        open_of(self.0)
    }

    /// Shows `page`, now or as soon as the view is there.
    pub(crate) fn load(&self, page: String) {
        let Some(open) = self.state() else { return };
        *open.page.borrow_mut() = page.into();
        match open.view() {
            Some(view) => open.navigate(&view),
            None => open.waiting.set(true),
        }
    }

    /// Runs `script` in the page; lost if there is no view yet.
    pub(crate) fn run(&self, script: &str) {
        if let Some(view) = self.state().and_then(Open::view) {
            // SAFETY: COM on the thread the view belongs to.
            let _ = unsafe {
                view.ExecuteScript(
                    &HSTRING::from(script),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )
            };
        }
    }

    /// Replaces what runs at the start of every document, frames included.
    pub(crate) fn set_scripts(&self, scripts: Vec<String>) {
        let Some(open) = self.state() else { return };
        *open.scripts.borrow_mut() = std::iter::once(BRIDGE.to_owned()).chain(scripts).collect();
        if let Some(view) = open.view() {
            open.add_scripts(self.0, &view);
        }
    }

    pub(crate) fn set_title(&self, title: &str) {
        if self.state().is_some() {
            // SAFETY: a window of ours.
            let _ = unsafe { SetWindowTextW(self.0, &HSTRING::from(title)) };
        }
    }

    pub(crate) fn inspect(&self) {
        if let Some(view) = self.state().and_then(Open::view) {
            // SAFETY: COM on the thread the view belongs to.
            let _ = unsafe { view.OpenDevToolsWindow() };
        }
    }

    pub(crate) fn present(&self) {
        let window = self.0;
        if open_of(window).is_some() {
            // SAFETY: a window of ours.
            unsafe {
                let _ = ShowWindow(window, SW_RESTORE);
                let _ = SetForegroundWindow(window);
            }
        }
    }

    pub(crate) fn close(&self) {
        close(self.0);
    }
}

/// Where Microsoft gives WebView2 away; most PCs have it already.
const DOWNLOAD: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// Whether this PC has WebView2.
pub(crate) fn installed() -> bool {
    let mut version = PWSTR::null();
    // SAFETY: `version` is written to; what it points to then is ours, and
    // freed by CoTaskMemPWSTR.
    let found = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
    let version = CoTaskMemPWSTR::from(version).to_string();
    found.is_ok() && !version.is_empty()
}

/// Whether this PC lacks WebView2; if so, says where to get it. `what`
/// needs it.
pub(crate) fn missing(app: &Rc<crate::shell::AppState>, what: &str) -> bool {
    use libadwaita as adw;
    use libadwaita::prelude::*;
    if installed() {
        return false;
    }
    tracing::warn!(what, "WebView2 is not on this computer");
    let dialog = adw::AlertDialog::new(
        Some("One Part Is Missing"),
        Some(&format!(
            "{what} need Microsoft's WebView2, which is not on this PC. It is free. Install it, then try again."
        )),
    );
    dialog.add_responses(&[("close", "Close"), ("get", "Download from Microsoft")]);
    dialog.set_response_appearance("get", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("get"));
    dialog.set_close_response("close");
    let window = app.window.clone();
    dialog.connect_response(Some("get"), move |_, _| {
        crate::widgets::open_uri(Some(window.upcast_ref()), DOWNLOAD);
    });
    dialog.present(Some(&app.window));
    true
}

fn failed() -> windows::core::Error {
    E_FAIL.into()
}

/// Closes `window` when setting it up failed.
fn or_close(window: HWND, result: Result<()>) {
    if let Err(error) = result {
        tracing::warn!(%error, "the web view could not start; is WebView2 installed?");
        if let Some(failed) = open_of(window).and_then(|open| open.events.failed.as_ref()) {
            failed();
        }
        close(window);
    }
}

/// Asks the window to close; safe from inside the view's callbacks.
fn close(window: HWND) {
    if open_of(window).is_some() {
        // SAFETY: posting to a window that is gone fails harmlessly.
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// The state of `window`, while it has one.
fn open_of<'a>(window: HWND) -> Option<&'a Open> {
    // SAFETY: our own class only, whose pointer is the one `open` stored,
    // cleared before it is freed, and used on the window's one thread.
    unsafe {
        let mut class = [0u16; 16];
        let length = GetClassNameW(window, &mut class);
        if class[..length.max(0) as usize] != *CLASS.as_wide() {
            return None;
        }
        (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Open).as_ref()
    }
}

/// Puts the web view into the window.
fn fill(window: HWND, environment: ICoreWebView2Environment) -> Result<()> {
    let Some(open) = open_of(window) else { return Ok(()) };
    // SAFETY: COM on the thread the view belongs to.
    unsafe {
        let environment10 = environment.cast::<ICoreWebView2Environment10>()?;
        let options = environment10.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(open.setup.private)?;
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            or_close(
                window,
                result.and_then(|()| ready(window, &environment, controller.ok_or_else(failed)?)),
            );
            Ok(())
        }));
        environment10.CreateCoreWebView2ControllerWithOptions(window, &options, &made)
    }
}

/// The view is there: sets it up and shows the page if there is one.
fn ready(window: HWND, environment: &ICoreWebView2Environment, controller: ICoreWebView2Controller) -> Result<()> {
    let Some(open) = open_of(window) else {
        // Closed before the view was ready.
        // SAFETY: a controller nothing else uses.
        return unsafe { controller.Close() };
    };
    // SAFETY: COM on the thread the view belongs to; what is written to
    // lives through each call.
    unsafe {
        let mut area = RECT::default();
        GetClientRect(window, &mut area)?;
        controller.SetBounds(area)?;
        let view = controller.CoreWebView2()?;
        let settings = view.Settings()?;
        settings.SetAreDevToolsEnabled(open.setup.inspector)?;
        settings.SetAreDefaultContextMenusEnabled(open.setup.inspector)?;
        settings.SetIsStatusBarEnabled(false)?;
        // The same browser Kubecord tells Discord it is.
        settings
            .cast::<ICoreWebView2Settings2>()?
            .SetUserAgent(&HSTRING::from(kc_core::super_properties::user_agent()))?;
        let mut token = 0;
        view.AddWebResourceRequestedFilter(
            &HSTRING::from(open.setup.answered),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
        let environment = environment.clone();
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, request| {
                let (Some(request), Some(open)) = (request, open_of(window)) else {
                    return Ok(());
                };
                let page = open.page.borrow().clone();
                let answer = environment.CreateWebResourceResponse(
                    SHCreateMemStream(Some(page.as_bytes())).as_ref(),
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
                let (Some(message), Some(open)) = (message, open_of(window)) else {
                    return Ok(());
                };
                let mut text = PWSTR::null();
                message.TryGetWebMessageAsString(&mut text)?;
                (open.events.message)(&CoTaskMemPWSTR::from(text).to_string());
                Ok(())
            })),
            &mut token,
        )?;
        // No windows of the page's own, as in the Linux version.
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, request| {
                let Some(request) = request else { return Ok(()) };
                request.SetHandled(true)?;
                if let Some(link) = open_of(window).and_then(|open| open.events.link.as_ref()) {
                    let mut address = PWSTR::null();
                    request.Uri(&mut address)?;
                    link(&CoTaskMemPWSTR::from(address).to_string());
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |view, _| {
                let mut full = Default::default();
                if let (Some(view), Some(open)) = (view, open_of(window)) {
                    view.ContainsFullScreenElement(&mut full)?;
                    open.fill_screen(window, full.as_bool());
                }
                Ok(())
            })),
            &mut token,
        )?;
        *open.controller.borrow_mut() = Some(controller);
        open.add_scripts(window, &view);
        if open.waiting.take() {
            open.navigate(&view);
        }
        Ok(())
    }
}

impl Open {
    fn view(&self) -> Option<ICoreWebView2> {
        // SAFETY: COM on the thread the view belongs to.
        self.controller.borrow().as_ref().and_then(|controller| unsafe { controller.CoreWebView2() }.ok())
    }

    fn navigate(&self, view: &ICoreWebView2) {
        // SAFETY: as above.
        if let Err(error) = unsafe { view.Navigate(&HSTRING::from(self.setup.address)) } {
            tracing::warn!(%error, "the web view could not show its page");
        }
    }

    /// The window without its frame over the whole screen it is on, or as it
    /// was before.
    fn fill_screen(&self, window: HWND, full: bool) {
        // SAFETY: this window's own frame, on its own thread; what is
        // written to lives through each call.
        unsafe {
            if let Some(before) = self.before.take() {
                if full {
                    self.before.set(Some(before));
                    return;
                }
                SetWindowLongPtrW(window, GWL_STYLE, before.style);
                let _ = SetMenu(window, Some(before.menu));
                let _ = SetWindowPlacement(window, &before.place);
                let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            } else if full {
                let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
                if GetWindowPlacement(window, &mut place).is_err() || !GetMonitorInfoW(monitor, &mut screen).as_bool() {
                    return;
                }
                let style = GetWindowLongPtrW(window, GWL_STYLE);
                self.before.set(Some(Before { style, place, menu: GetMenu(window) }));
                let _ = SetMenu(window, None);
                SetWindowLongPtrW(window, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
                let area = screen.rcMonitor;
                let (width, height) = (area.right - area.left, area.bottom - area.top);
                let _ = SetWindowPos(window, Some(HWND_TOP), area.left, area.top, width, height, SWP_FRAMECHANGED);
            }
        }
    }

    fn add_scripts(&self, window: HWND, view: &ICoreWebView2) {
        for name in self.added.take() {
            // SAFETY: as above.
            let _ = unsafe { view.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(name)) };
        }
        for script in self.scripts.borrow().iter() {
            let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, name| {
                if let Some(open) = open_of(window) {
                    open.added.borrow_mut().push(name);
                }
                Ok(())
            }));
            // SAFETY: as above.
            let _ = unsafe { view.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script.as_str()), &added) };
        }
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
        WM_COMMAND => {
            let entry = wparam.0 & 0xffff;
            if let (Some(open), Some(index)) = (open_of(window), entry.checked_sub(1)) {
                (open.events.menu)(index);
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
                (open.events.closed)();
            }
            LRESULT(0)
        }
        // SAFETY: passing on exactly what was received.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
