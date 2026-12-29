//! WebView2 without a window, and pictures of it: a web page as something
//! GTK can draw in the chat.
//!
//! The view draws into a visual of Windows' compositor (`ICoreWebView2-
//! CompositionController`) that is in no window at all, and Windows Graphics
//! Capture takes pictures of that visual (`CreateFromVisual`, Windows 10
//! 1809). All of it is on two threads of its own, so nothing it waits for
//! holds the window: one has the view and the message loop WebView2 and the
//! compositor want, the other copies the pictures (`web_picture`).
//!
//! What fails is told with the step it failed at ([`Failure`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS, COREWEBVIEW2_COLOR, COREWEBVIEW2_MOUSE_EVENT_KIND,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE, COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE, COREWEBVIEW2_PERMISSION_STATE_DENY,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, ICoreWebView2, ICoreWebView2CompositionController,
    ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Controller3, ICoreWebView2Environment,
    ICoreWebView2Environment10,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CreateCoreWebView2CompositionControllerCompletedHandler,
    CursorChangedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::{Compositor, ContainerVisual};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::{
    DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions, RO_INIT_SINGLETHREADED, RoInitialize,
    RoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, QS_ALLINPUT, RegisterClassW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WNDCLASSW,
};
use windows::core::{HRESULT, HSTRING, IInspectable, IUnknown, Interface, PCWSTR, Result, s, w};
use windows_core::BOOL;
use windows_numerics::Vector2;

use super::{drawing, webview};
use crate::web_picture::{self, Counts, Event, Feed, Size, Source};

/// Noted there while a page is being shown: a graphics driver that ends the
/// program over it does so twice at most.
const NOTE: &str = "chat-video.txt";

/// For Chromium: the view is in no window, so it must not take it for a
/// hidden one and slow it down; and a video is drawn with the rest of the
/// page rather than in a layer of the screen's own, which a picture of the
/// page may lack.
const ARGUMENTS: &str = "--disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows \
     --disable-renderer-backgrounding --disable-background-timer-throttling \
     --disable-direct-composition-video-overlays";

/// How long what is left of it may take to end.
const ENDS_WITHIN: Duration = Duration::from_secs(2);

/// What went wrong, for the log.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub step: &'static str,
    /// Windows' own number for it.
    pub code: i32,
    pub error: String,
}

/// Names the step in what went wrong.
trait At<T> {
    fn at(self, step: &'static str) -> std::result::Result<T, Failure>;
}

impl<T> At<T> for Result<T> {
    fn at(self, step: &'static str) -> std::result::Result<T, Failure> {
        self.map_err(|error| Failure { step, code: error.code().0, error: error.message() })
    }
}

/// What the page's threads tell. All but the pictures.
pub(crate) enum Said {
    /// The view is there and draws; pictures can be expected.
    Ready,
    /// The first picture is there.
    Shows,
    Message(String),
    Link(String),
    FullScreen(bool),
    /// The page wants this system cursor (`IDC_*`); 0 for one of its own.
    Cursor(u32),
    /// What runs the page has ended.
    Ended,
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mouse {
    Move,
    Down,
    Up,
    Leave,
}

enum Order {
    Load(String),
    Run(String),
    Size(Size),
    Mouse(Mouse, (i32, i32)),
    End,
}

/// What a page is shown with.
pub(crate) struct Page {
    /// Requests that match are answered with the page instead of going out.
    pub answered: &'static str,
    /// The address it is shown under.
    pub address: &'static str,
    /// Its folder in the cache; nothing is kept in it.
    pub folder: &'static str,
}

type Tell = Arc<dyn Fn(Said) + Send + Sync>;

/// What both threads and the handle have.
struct Shared {
    /// The window orders are announced to; 0 before it is there.
    window: AtomicIsize,
    /// Where starting is, for one that gets stuck.
    step: Mutex<&'static str>,
    /// Pictures that came.
    pictures: AtomicU32,
    began: Instant,
}

impl Shared {
    fn begin(&self, step: &'static str) {
        *self.step.lock().unwrap_or_else(PoisonError::into_inner) = step;
    }
}

/// A page shown in pictures, until [`Self::end`].
pub(crate) struct WebCapture {
    orders: Sender<Order>,
    events: Sender<Event>,
    shared: Arc<Shared>,
    ended: Cell<bool>,
}

/// Whether showing pages so did not end the program lately.
pub(crate) fn is_safe() -> bool {
    drawing::early_ends(NOTE) < drawing::TRIES
}

/// Showing pages so has gone well for long enough.
pub(crate) fn went_well() {
    drawing::clear(NOTE);
}

impl WebCapture {
    /// Starts it. Its pictures go to the feed `feed` makes of what to do
    /// once one was drawn.
    pub(crate) fn start(page: Page, feed: impl FnOnce(Box<dyn Fn() + Send + Sync>) -> Feed, tell: Tell) -> Self {
        let (orders, given) = channel();
        let (events, waiting) = channel();
        let drawn = events.clone();
        let feed = feed(Box::new(move || _ = drawn.send(Event::Drawn)));
        let shared = Arc::new(Shared {
            window: AtomicIsize::new(0),
            step: Mutex::new("starting its thread"),
            pictures: AtomicU32::new(0),
            began: Instant::now(),
        });
        let capture = Self { orders, events: events.clone(), shared: shared.clone(), ended: Cell::new(false) };
        let failed = tell.clone();
        let started = std::thread::Builder::new().name("web view".into()).spawn(move || {
            let events = Pictures { events, waiting, feed };
            if let Err(failure) = host(page, given, events, &shared, &tell) {
                tell(Said::Failed(failure));
            }
        });
        if let Err(error) = started {
            let code = error.raw_os_error().unwrap_or(0);
            failed(Said::Failed(Failure { step: "starting its thread", code, error: error.to_string() }));
        }
        capture
    }

    fn order(&self, order: Order) {
        if self.orders.send(order).is_err() {
            return;
        }
        // Before the window is there they wait for it.
        let window = self.shared.window.load(Ordering::SeqCst);
        if window != 0 {
            // SAFETY: posting to a window that is gone fails harmlessly.
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_APP, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(crate) fn load(&self, page: String) {
        self.order(Order::Load(page));
    }

    /// Runs `script` in the page.
    pub(crate) fn run(&self, script: &str) {
        self.order(Order::Run(script.to_owned()));
    }

    pub(crate) fn resize(&self, size: Size) {
        self.order(Order::Size(size));
    }

    /// `place` is in the page's pixels.
    pub(crate) fn mouse(&self, what: Mouse, place: (i32, i32)) {
        self.order(Order::Mouse(what, place));
    }

    /// How many pictures have come.
    pub(crate) fn pictures(&self) -> u32 {
        self.shared.pictures.load(Ordering::Relaxed)
    }

    /// What starting it is busy with.
    pub(crate) fn step(&self) -> &'static str {
        *self.shared.step.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends it; what is left ends by itself.
    pub(crate) fn end(&self) {
        if !self.ended.replace(true) {
            let _ = self.events.send(Event::End);
            self.order(Order::End);
            went_well();
        }
    }
}

impl Drop for WebCapture {
    fn drop(&mut self) {
        self.end();
    }
}

/// What the thread that copies pictures works with.
struct Pictures {
    events: Sender<Event>,
    waiting: Receiver<Event>,
    feed: Feed,
}

// ---- The thread with the view ----

/// What the view's thread has.
struct Host {
    page: Page,
    /// What is shown under the page's address.
    text: RefCell<Rc<str>>,
    orders: Receiver<Order>,
    size: Cell<Size>,
    /// The view's place in Windows' compositor, which is what is captured.
    root: ContainerVisual,
    view: RefCell<Option<View>>,
    /// Lets the pictures begin.
    start: RefCell<Option<Sender<()>>>,
    events: Sender<Event>,
    shared: Arc<Shared>,
    tell: Tell,
}

#[derive(Clone)]
struct View {
    composition: ICoreWebView2CompositionController,
    controller: ICoreWebView2Controller,
    page: ICoreWebView2,
}

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

fn host_here() -> Option<Rc<Host>> {
    HOST.with_borrow(Clone::clone)
}

/// Shows the page until told to end.
fn host(page: Page, orders: Receiver<Order>, pictures: Pictures, shared: &Arc<Shared>, tell: &Tell) -> std::result::Result<(), Failure> {
    drawing::note(NOTE, drawing::early_ends(NOTE) + 1);
    // SAFETY: this thread is ours; undone at its end.
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.at("starting COM")?;
    let result = with_queue(page, orders, pictures, shared, tell);
    HOST.take();
    // SAFETY: paired with the call above; nothing of COM's is left here.
    unsafe { RoUninitialize() };
    result
}

/// The compositor works only on a thread with a dispatcher queue.
fn with_queue(page: Page, orders: Receiver<Order>, pictures: Pictures, shared: &Arc<Shared>, tell: &Tell) -> std::result::Result<(), Failure> {
    shared.begin("making a dispatcher queue");
    let queue = dispatcher_queue().at("making a dispatcher queue")?;
    let result = show(page, orders, pictures, shared, tell);
    // It has to be told, and to have ended, before the thread may.
    if let Ok(ending) = queue.ShutdownQueueAsync() {
        let done = Rc::new(Cell::new(false));
        pump_until(ENDS_WITHIN, || {
            done.set(ending.Status().map_or(true, |status| status.0 != 0));
            done.get()
        });
    }
    result
}

fn dispatcher_queue() -> Result<DispatcherQueueController> {
    type Make = unsafe extern "system" fn(DispatcherQueueOptions, *mut *mut std::ffi::c_void) -> HRESULT;
    let options = DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    // SAFETY: the function has this signature. Not linked: Kubecord would
    // not start on a Windows without it.
    unsafe {
        let library = LoadLibraryExW(w!("coremessaging.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let make = GetProcAddress(library, s!("CreateDispatcherQueueController"))
            .ok_or_else(windows::core::Error::from_thread)?;
        let make: Make = std::mem::transmute(make);
        let mut made = std::ptr::null_mut();
        make(options, &mut made).ok()?;
        if made.is_null() {
            return Err(webview::failed());
        }
        Ok(DispatcherQueueController::from_raw(made))
    }
}

/// Runs the thread's messages until `done`, for `time` at most.
fn pump_until(time: Duration, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() && began.elapsed() < time {
        let mut message = MSG::default();
        // SAFETY: this thread's own messages.
        unsafe {
            MsgWaitForMultipleObjects(None, false, 20, QS_ALLINPUT);
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
}

fn show(page: Page, orders: Receiver<Order>, pictures: Pictures, shared: &Arc<Shared>, tell: &Tell) -> std::result::Result<(), Failure> {
    shared.begin("asking for Windows Graphics Capture");
    if !GraphicsCaptureSession::IsSupported().at("asking for Windows Graphics Capture")? {
        return Err(webview::failed()).at("Windows Graphics Capture, which this Windows says it lacks");
    }
    shared.begin("making the visuals");
    let compositor = Compositor::new().at("making the compositor")?;
    let size = Size { width: 640, height: 360, scale: 1.0 };
    let (root, inside) = visuals(&compositor, size).at("making the visuals")?;
    let item = GraphicsCaptureItem::CreateFromVisual(&root).at("making a capture of the visual")?;

    // The pictures' side first: where it cannot work, that is known at once.
    shared.begin("making the capture");
    let (start, started) = channel();
    let (events, copying) = (pictures.events.clone(), copy_on_a_thread(item, pictures, started, shared, tell)?);

    let window = window().at("making the window for orders");
    let window = match window {
        Ok(window) => window,
        Err(failure) => {
            drop(start);
            let _ = copying.join();
            return Err(failure);
        }
    };
    let host = Rc::new(Host {
        page,
        text: RefCell::new(Rc::from("")),
        orders,
        size: Cell::new(size),
        root,
        view: RefCell::new(None),
        start: RefCell::new(Some(start)),
        events: events.clone(),
        shared: shared.clone(),
        tell: tell.clone(),
    });
    HOST.set(Some(host.clone()));
    shared.window.store(window.0 as isize, Ordering::SeqCst);

    shared.begin("starting WebView2");
    let made = webview::make_environment(host.page.folder, &format!("{} {ARGUMENTS}", webview::AUTOPLAY), {
        let inside = inside.clone();
        move |environment| {
            or_fail(environment.at("starting WebView2").and_then(|environment| make_view(window, environment, inside)));
        }
    })
    .at("starting WebView2");
    if made.is_ok() {
        // What was ordered before there was a window.
        host.follow_orders();
        let mut message = MSG::default();
        // SAFETY: this thread's own messages, until PostQuitMessage.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    // From the pictures back to the view, whose visual they are of.
    shared.window.store(0, Ordering::SeqCst);
    let _ = events.send(Event::End);
    host.start.take();
    let _ = copying.join();
    HOST.take();
    if let Some(view) = host.view.take() {
        // SAFETY: the view of this thread, for the last time.
        unsafe {
            let _ = view.composition.SetRootVisualTarget(None::<&IUnknown>);
            let _ = view.controller.Close();
        }
    }
    let _ = compositor.Close();
    // SAFETY: a window of this thread.
    let _ = unsafe { DestroyWindow(window) };
    made
}

fn visuals(compositor: &Compositor, size: Size) -> Result<(ContainerVisual, ContainerVisual)> {
    let root = compositor.CreateContainerVisual()?;
    root.SetSize(Vector2 { X: size.width as f32, Y: size.height as f32 })?;
    let inside = compositor.CreateContainerVisual()?;
    inside.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
    root.Children()?.InsertAtTop(&inside)?;
    Ok((root, inside))
}

/// A window that is only there to be sent messages: the view wants a
/// parent, and orders come through it.
fn window() -> Result<HWND> {
    const CLASS: PCWSTR = w!("KubecordWebCapture");
    // SAFETY: window calls with strings that live for good.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        // Registering it again just fails, which is fine.
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(handle), hInstance: instance, lpszClassName: CLASS, ..Default::default() });
        let (none, nothing) = (WINDOW_EX_STYLE::default(), WINDOW_STYLE::default());
        CreateWindowExW(none, CLASS, w!(""), nothing, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance), None)
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_APP {
        if let Some(host) = host_here() {
            host.follow_orders();
        }
        return LRESULT(0);
    }
    // SAFETY: passing on exactly what was received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Tells what failed and ends the thread's loop.
fn or_fail(result: std::result::Result<(), Failure>) {
    if let Err(failure) = result {
        if let Some(host) = host_here() {
            (host.tell)(Said::Failed(failure));
        }
        // SAFETY: this thread's own loop.
        unsafe { PostQuitMessage(0) };
    }
}

fn make_view(window: HWND, environment: ICoreWebView2Environment, inside: ContainerVisual) -> std::result::Result<(), Failure> {
    const STEP: &str = "making a WebView2 without a window";
    // Told to end meanwhile.
    let Some(host) = host_here() else { return Ok(()) };
    host.shared.begin(STEP);
    let made = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new({
        let environment = environment.clone();
        move |result, controller| {
            let controller = result.and_then(|()| controller.ok_or_else(webview::failed)).at(STEP);
            or_fail(controller.and_then(|controller| ready(&environment, controller, &inside)));
            Ok(())
        }
    }));
    // SAFETY: COM on the thread the view belongs to; the handler keeps
    // itself alive.
    unsafe {
        let environment = environment.cast::<ICoreWebView2Environment10>().at("finding a WebView2 that is new enough")?;
        let options = environment.CreateCoreWebView2ControllerOptions().at(STEP)?;
        options.SetIsInPrivateModeEnabled(true).at(STEP)?;
        environment.CreateCoreWebView2CompositionControllerWithOptions(window, &options, &made).at(STEP)
    }
}

/// The view is there: sets it up, puts it into its visual and lets the
/// pictures begin.
fn ready(environment: &ICoreWebView2Environment, composition: ICoreWebView2CompositionController, inside: &ContainerVisual) -> std::result::Result<(), Failure> {
    const STEP: &str = "setting the view up";
    let controller = composition.cast::<ICoreWebView2Controller>().at(STEP)?;
    let Some(host) = host_here() else {
        // SAFETY: a view nothing else uses.
        return unsafe { controller.Close() }.at(STEP);
    };
    host.shared.begin(STEP);
    // SAFETY: COM on the thread the view belongs to.
    let page = unsafe { controller.CoreWebView2() }.at(STEP)?;
    // Kept at once: whatever fails now, it is closed at the end.
    let view = View { composition, controller, page };
    host.view.replace(Some(view.clone()));
    set_up(&host, environment, &view).at(STEP)?;
    // SAFETY: as above.
    unsafe {
        view.composition.SetRootVisualTarget(inside).at("putting the view into its visual")?;
        view.controller.SetIsVisible(true).at("showing the view")?;
    }
    host.resize(host.size.get());
    host.shared.begin("waiting for the first picture");
    if let Some(start) = host.start.take() {
        let _ = start.send(());
    }
    if !host.text.borrow().is_empty() {
        host.navigate();
    }
    (host.tell)(Said::Ready);
    Ok(())
}

fn set_up(host: &Rc<Host>, environment: &ICoreWebView2Environment, view: &View) -> Result<()> {
    let page = &view.page;
    webview::set_up(page, false)?;
    webview::answer(page, environment, host.page.answered, || host_here().map(|host| host.text.borrow().clone()))?;
    let tell = host.tell.clone();
    webview::listen(page, move |text| tell(Said::Message(text.to_owned())))?;
    let tell = host.tell.clone();
    webview::keep_links(page, move |link| tell(Said::Link(link.to_owned())))?;
    let tell = host.tell.clone();
    webview::watch_full_screen(page, move |full| tell(Said::FullScreen(full)))?;
    // SAFETY: COM on the thread the view belongs to; what is written to
    // lives through each call.
    unsafe {
        page.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, request| {
                request.map_or(Ok(()), |request| request.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY))
            })),
            &mut 0,
        )?;
        let tell = host.tell.clone();
        page.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, what| {
                let Some(what) = what else { return Ok(()) };
                let mut kind = Default::default();
                what.ProcessFailedKind(&mut kind)?;
                tracing::warn!(kind = kind.0, "a process of the web view ended or hangs");
                // The others it starts again by itself.
                if [
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
                ]
                .contains(&kind)
                {
                    tell(Said::Ended);
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let tell = host.tell.clone();
        view.composition.add_CursorChanged(
            &CursorChangedEventHandler::create(Box::new(move |view, _| {
                let mut cursor = 0;
                if let Some(view) = view {
                    view.SystemCursorId(&mut cursor)?;
                }
                tell(Said::Cursor(cursor));
                Ok(())
            })),
            &mut 0,
        )?;
        page.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(webview::BRIDGE),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(()))),
        )?;
        let black = COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 };
        view.controller.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(black)?;
        // Its size is in real pixels, whatever screen its window would be on.
        let controller = view.controller.cast::<ICoreWebView2Controller3>()?;
        controller.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
        controller.SetShouldDetectMonitorScaleChanges(false)
    }
}

impl Host {
    fn view(&self) -> Option<View> {
        self.view.borrow().clone()
    }

    fn follow_orders(&self) {
        // One at a time: following one may run another's handler.
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Load(page) => {
                    *self.text.borrow_mut() = page.into();
                    self.navigate();
                }
                Order::Run(script) => {
                    if let Some(view) = self.view() {
                        webview::run(&view.page, &script);
                    }
                }
                Order::Size(size) => {
                    self.size.set(size);
                    if self.view.borrow().is_some() {
                        self.resize(size);
                    }
                }
                Order::Mouse(what, place) => self.mouse(what, place),
                // SAFETY: this thread's own loop.
                Order::End => unsafe { PostQuitMessage(0) },
            }
        }
    }

    fn navigate(&self) {
        // Without a view it is shown once there is one.
        let Some(view) = self.view() else { return };
        // SAFETY: COM on the thread the view belongs to.
        or_fail(unsafe { view.page.Navigate(&HSTRING::from(self.page.address)) }.at("opening the page"));
    }

    fn resize(&self, size: Size) {
        let Some(view) = self.view() else { return };
        let sized = || -> Result<()> {
            let area = RECT { left: 0, top: 0, right: size.width as i32, bottom: size.height as i32 };
            self.root.SetSize(Vector2 { X: size.width as f32, Y: size.height as f32 })?;
            // SAFETY: as above.
            unsafe {
                view.controller.cast::<ICoreWebView2Controller3>()?.SetRasterizationScale(size.scale)?;
                view.controller.SetBounds(area)
            }
        };
        if let Err(error) = sized() {
            tracing::warn!(%error, ?size, "the web view did not take its size");
        }
        let _ = self.events.send(Event::Size(size.width, size.height));
    }

    fn mouse(&self, what: Mouse, (x, y): (i32, i32)) {
        let Some(view) = self.view() else { return };
        let (none, left) = (COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON);
        let send = |kind: COREWEBVIEW2_MOUSE_EVENT_KIND, keys: COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS, point| {
            // SAFETY: as above.
            let _ = unsafe { view.composition.SendMouseInput(kind, keys, 0, point) };
        };
        let point = POINT { x, y };
        match what {
            Mouse::Move => send(COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, none, point),
            Mouse::Down => send(COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN, left, point),
            Mouse::Up => send(COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, none, point),
            Mouse::Leave => send(COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE, none, POINT::default()),
        }
    }
}

// ---- The thread with the pictures ----

/// Starts the thread that copies pictures of `item`, once `start` says so.
/// Comes back when it is known whether it can.
fn copy_on_a_thread(
    item: GraphicsCaptureItem,
    pictures: Pictures,
    start: Receiver<()>,
    shared: &Arc<Shared>,
    tell: &Tell,
) -> std::result::Result<JoinHandle<()>, Failure> {
    let (made, whether) = channel();
    let (shared, tell) = (shared.clone(), tell.clone());
    let thread = std::thread::Builder::new()
        .name("web pictures".into())
        .spawn(move || {
            // SAFETY: this thread is ours; undone at its end.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            match Capture::new(&item, pictures.events.clone()) {
                Ok(mut capture) => {
                    let _ = made.send(Ok(()));
                    // Not told to start: it ends before it began.
                    if start.recv().is_ok()
                        && let Err(failure) = copy(&mut capture, &pictures, &shared, &tell)
                    {
                        tell(Said::Failed(failure));
                    }
                }
                Err(failure) => {
                    let _ = made.send(Err(failure));
                }
            }
            drop(item);
            if com.is_ok() {
                // SAFETY: paired with the call above; the capture is gone.
                unsafe { CoUninitialize() };
            }
        })
        .map_err(|error| Failure { step: "starting the pictures' thread", code: 0, error: error.to_string() })?;
    match whether.recv() {
        Ok(Ok(())) => Ok(thread),
        Ok(Err(failure)) => {
            let _ = thread.join();
            Err(failure)
        }
        Err(_) => Err(webview::failed()).at("making the capture"),
    }
}

fn copy(capture: &mut Capture, pictures: &Pictures, shared: &Shared, tell: &Tell) -> std::result::Result<(), Failure> {
    capture.start()?;
    let mut first: Option<Instant> = None;
    let mut told = false;
    let count = |counts: &Counts| {
        shared.pictures.store(counts.arrived, Ordering::Relaxed);
        let since = *first.get_or_insert_with(Instant::now);
        let ms = |time: Duration| (time.as_secs_f64() * 10_000.0).round() / 10.0;
        if counts.copied == 1 {
            tracing::info!(
                after_ms = shared.began.elapsed().as_millis() as u64,
                size = ?counts.size,
                copy_ms = ms(counts.copy),
                one_colour_only = counts.plain,
                "the first picture of the video in the chat"
            );
            tell(Said::Shows);
        } else if !told && since.elapsed() >= Duration::from_secs(10) {
            told = true;
            let time = since.elapsed().as_secs_f64();
            let rate = |count: u32| (f64::from(count) / time * 10.0).round() / 10.0;
            tracing::info!(
                fps = rate(counts.arrived),
                shown_fps = rate(counts.copied),
                size = ?counts.size,
                copy_ms = ms(counts.all_copies / counts.copied.max(1)),
                longest_copy_ms = ms(counts.longest_copy),
                one_colour_only = counts.plain,
                "pictures of the video in the chat, over the first seconds"
            );
        }
    };
    web_picture::copy(capture, &pictures.waiting, &pictures.feed, count)
}

/// Windows Graphics Capture of a visual.
struct Capture {
    card: Card,
    winrt_device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    arrived: i64,
    session: GraphicsCaptureSession,
}

/// The graphics card's side of it.
struct Card {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The newest picture, on the card, and its size. Windows' own ones go
    /// back at once: with all of them taken it makes no more.
    held: Option<(ID3D11Texture2D, u32, u32)>,
    /// The one the processor can read, with its size.
    readable: Option<(ID3D11Texture2D, u32, u32)>,
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 2;

impl Capture {
    fn new(item: &GraphicsCaptureItem, events: Sender<Event>) -> std::result::Result<Self, Failure> {
        let card = Card::new().at("making a Direct3D 11 device")?;
        let winrt_device = winrt_device(&card.device).at("handing the device to Windows Graphics Capture")?;
        let size = item.Size().at("asking the capture for its size")?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt_device, FORMAT, BUFFERS, size)
            .at("making room for the pictures")?;
        // Runs on a thread of Windows' own.
        let arrived = pool
            .FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                let _ = events.send(Event::Arrived);
                Ok(())
            }))
            .at("listening for pictures")?;
        let session = pool.CreateCaptureSession(item).at("making the capture session")?;
        // Neither belongs to a visual, and not every Windows can be asked.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        Ok(Self { card, winrt_device, pool, arrived, session })
    }

    fn start(&self) -> std::result::Result<(), Failure> {
        self.session.StartCapture().at("starting the capture")
    }

    fn take_newest(&mut self) -> Result<bool> {
        let mut newest = None;
        loop {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => newest = Some(frame),
                // None is left.
                Err(error) if error.code().is_ok() => break,
                Err(error) => return Err(error),
            }
        }
        let Some(frame) = newest else { return Ok(false) };
        let shown = frame.ContentSize()?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the frame's own texture, used while the frame is open.
        let picture = unsafe {
            let picture: ID3D11Texture2D = access.GetInterface()?;
            picture.GetDesc(&mut about);
            picture
        };
        let width = u32::try_from(shown.Width).unwrap_or(0).min(about.Width);
        let height = u32::try_from(shown.Height).unwrap_or(0).min(about.Height);
        if width == 0 || height == 0 {
            return Ok(false);
        }
        self.card.keep(&picture, width, height)?;
        let _ = frame.Close();
        Ok(true)
    }
}

impl Card {
    fn new() -> Result<Self> {
        let (device, context) = device(D3D_DRIVER_TYPE_HARDWARE).or_else(|error| {
            tracing::info!(%error, "no graphics card for the web view's pictures; the processor makes them");
            device(D3D_DRIVER_TYPE_WARP)
        })?;
        Ok(Self { device, context, held: None, readable: None })
    }

    fn texture(&self, width: u32, height: u32, readable: bool) -> Result<ID3D11Texture2D> {
        let about = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if readable { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
            CPUAccessFlags: if readable { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
            ..Default::default()
        };
        let mut made = None;
        // SAFETY: both live through the call.
        unsafe { self.device.CreateTexture2D(&about, None, Some(&mut made))? };
        made.ok_or_else(webview::failed)
    }

    /// Holds on to the upper left `width` by `height` of `picture`.
    fn keep(&mut self, picture: &ID3D11Texture2D, width: u32, height: u32) -> Result<()> {
        let held = match self.held.take().filter(|held| (held.1, held.2) == (width, height)) {
            Some((held, ..)) => held,
            None => self.texture(width, height, false)?,
        };
        let part = D3D11_BOX { left: 0, top: 0, front: 0, right: width, bottom: height, back: 1 };
        // SAFETY: both textures are of this device and hold the part.
        unsafe { self.context.CopySubresourceRegion(&held, 0, 0, 0, 0, picture, 0, Some(&part)) };
        self.held = Some((held, width, height));
        Ok(())
    }

    /// What is held, in memory.
    fn bring(&mut self) -> Result<(gtk::gdk::Texture, bool)> {
        let Some((held, width, height)) = self.held.clone() else { return Err(webview::failed()) };
        let readable = match self.readable.take().filter(|readable| (readable.1, readable.2) == (width, height)) {
            Some((readable, ..)) => readable,
            None => self.texture(width, height, true)?,
        };
        let mut pixels = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: textures of one size and kind; what is mapped is read only
        // before it is unmapped, and has `height` rows of `RowPitch` bytes.
        let picture = unsafe {
            self.context.CopyResource(&readable, &held);
            self.context.Map(&readable, 0, D3D11_MAP_READ, 0, Some(&mut pixels))?;
            let stride = pixels.RowPitch as usize;
            let length = stride * (height as usize - 1) + width as usize * 4;
            let picture = (!pixels.pData.is_null())
                .then(|| std::slice::from_raw_parts(pixels.pData.cast::<u8>(), length))
                .and_then(|bytes| web_picture::picture(bytes, stride, width, height));
            self.context.Unmap(&readable, 0);
            picture
        };
        self.readable = Some((readable, width, height));
        picture.ok_or_else(webview::failed)
    }
}

impl Source for Capture {
    type Error = Failure;

    fn newest(&mut self) -> std::result::Result<bool, Failure> {
        self.take_newest().at("taking a picture")
    }

    fn read(&mut self) -> std::result::Result<(gtk::gdk::Texture, bool), Failure> {
        self.card.bring().at("copying a picture into memory")
    }

    fn resize(&mut self, width: u32, height: u32) -> std::result::Result<(), Failure> {
        let size = SizeInt32 { Width: width as i32, Height: height as i32 };
        self.pool.Recreate(&self.winrt_device, FORMAT, BUFFERS, size).at("changing the pictures' size")
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn device(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: what is written to lives through the call. Windows' capture
    // uses the device too, from its own threads: hence the lock.
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = device.zip(context).ok_or_else(webview::failed)?;
        let _: BOOL = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        Ok((device, context))
    }
}

fn winrt_device(device: &ID3D11Device) -> Result<IDirect3DDevice> {
    let device: IDXGIDevice = device.cast()?;
    // SAFETY: only reads who made the device, for the log.
    if let Ok(about) = unsafe { device.GetAdapter().and_then(|card| card.GetDesc()) } {
        let end = about.Description.iter().position(|unit| *unit == 0).unwrap_or(about.Description.len());
        tracing::info!(card = %String::from_utf16_lossy(&about.Description[..end]), "takes the web view's pictures");
    }
    // SAFETY: a live device.
    unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device) }?.cast()
}

#[cfg(test)]
mod tests {
    use gtk::prelude::*;
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

    use super::*;

    /// The way a picture takes from the card into GTK's memory, rows padded
    /// and the size changed on the way.
    #[gtk::test]
    fn pictures_come_off_the_card_as_they_are() {
        let mut card = Card::new().expect("a Direct3D 11 device");
        for (width, height) in [(37u32, 11u32), (420, 236), (37, 11)] {
            // Larger than what is kept of it.
            let (whole, rows) = (width + 5, height + 3);
            let pixels: Vec<u8> = (0..whole * rows).flat_map(|at| [(at % whole) as u8, (at / whole) as u8, 7, 255]).collect();
            let about = D3D11_TEXTURE2D_DESC {
                Width: whole,
                Height: rows,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let filled = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: whole * 4, SysMemSlicePitch: 0 };
            let mut made = None;
            // SAFETY: all of it lives through the call.
            unsafe { card.device.CreateTexture2D(&about, Some(&filled), Some(&mut made)) }.unwrap();
            card.keep(&made.unwrap(), width, height).unwrap();
            let (picture, plain) = card.bring().unwrap();
            assert!(!plain);
            assert_eq!((picture.width() as u32, picture.height() as u32), (width, height));
            let mut read = gtk::gdk::TextureDownloader::new(&picture);
            read.set_format(gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied);
            let (bytes, stride) = read.download_bytes();
            for (x, y) in [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1), (width / 2, height / 2)] {
                let at = y as usize * stride + x as usize * 4;
                assert_eq!(bytes[at..at + 4], [x as u8, y as u8, 7, 255], "at {x}, {y}");
            }
        }
    }

    /// Starts and ends, or says why not; an end asked for at once counts.
    #[gtk::test]
    fn it_ends_whatever_it_got_to() {
        use std::sync::mpsc::RecvTimeoutError;
        for at_once in [false, true] {
            let widget = web_picture::WebPicture::new();
            let (said, heard) = channel();
            let page = Page { answered: "https://example.org/*", address: "https://example.org/", folder: "test-in-chat" };
            let capture = WebCapture::start(page, |drawn| widget.feed(drawn), Arc::new(move |what| _ = said.send(what)));
            capture.load("<p>Test</p>".to_owned());
            if !at_once {
                // Wine lacks the capture, a PC without WebView2 that.
                match heard.recv_timeout(Duration::from_secs(15)) {
                    Ok(Said::Failed(failure)) => println!("{failure:?}"),
                    Ok(_) => println!("it runs"),
                    Err(error) => panic!("{error}, busy with {}", capture.step()),
                }
            }
            capture.end();
            // Its threads let go of `said` when they are done.
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                match heard.recv_timeout(Duration::from_millis(200)) {
                    Err(RecvTimeoutError::Disconnected) => break,
                    _ => assert!(Instant::now() < until, "it does not end, busy with {}", capture.step()),
                }
            }
        }
        assert_eq!(drawing::early_ends(NOTE), 0);
    }
}
