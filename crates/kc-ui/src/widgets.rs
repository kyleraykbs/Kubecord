//! Small widget builders shared by the interface modules.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;

thread_local! {
    /// Icon names looked up so far, and whether the theme has them. Asking the
    /// theme has it look at its folders again, and read them all when
    /// something was installed meanwhile (a fifth of a second), which happened
    /// in the middle of drawing a message's buttons.
    static ICONS: std::cell::RefCell<std::collections::HashMap<String, bool>> = std::cell::RefCell::default();
}

/// Whether the active icon theme provides `name`, so controls can fall back to
/// a text label instead of rendering an empty button.
pub fn icon_available(name: &str) -> bool {
    if let Some(known) = ICONS.with_borrow(|icons| icons.get(name).copied()) {
        return known;
    }
    let Some(display) = gtk::gdk::Display::default() else {
        return false;
    };
    let theme = gtk::IconTheme::for_display(&display);
    thread_local! {
        static WATCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !WATCHED.replace(true) {
        theme.connect_changed(|_| ICONS.with_borrow_mut(std::collections::HashMap::clear));
    }
    let has = theme.has_icon(name);
    ICONS.with_borrow_mut(|icons| icons.insert(name.to_owned(), has));
    has
}

/// Shows `chosen` as the one selected row under `list` (the `kc-selected`
/// class moved to it), at once: a click's feedback, before the work it
/// starts.
pub(crate) fn mark_selected(list: &impl IsA<gtk::Widget>, chosen: &impl IsA<gtk::Widget>) {
    fn clear(widget: &gtk::Widget) {
        let mut child = widget.first_child();
        while let Some(next) = child {
            next.remove_css_class("kc-selected");
            clear(&next);
            child = next.next_sibling();
        }
    }
    clear(list.upcast_ref());
    chosen.add_css_class("kc-selected");
}

/// Waits for [`after_next_paint`].
pub(crate) async fn next_paint(widget: &impl IsA<gtk::Widget>) {
    let (painted, waits) = async_channel::bounded(1);
    after_next_paint(widget, move || {
        let _ = painted.try_send(());
    });
    let _ = waits.recv().await;
}

/// Runs `work` once `widget`'s window has drawn its next frame: what a click
/// just changed (a row shown selected) is on screen before slow work
/// (opening a long conversation) holds the window. An idle callback alone
/// may run before the frame. Without a frame clock (not shown), at once.
pub(crate) fn after_next_paint(widget: &impl IsA<gtk::Widget>, work: impl FnOnce() + 'static) {
    let Some(clock) = widget.frame_clock() else {
        work();
        return;
    };
    // Shared by the paint and the fallback: whichever comes first runs it.
    let work: std::rc::Rc<std::cell::RefCell<Option<Box<dyn FnOnce()>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Some(Box::new(work))));
    let handler: std::rc::Rc<std::cell::Cell<Option<glib::SignalHandlerId>>> = std::rc::Rc::default();
    let (own, painted) = (handler.clone(), work.clone());
    let id = clock.connect_after_paint(move |clock| {
        if let Some(id) = own.take() {
            clock.disconnect(id);
        }
        if let Some(work) = painted.borrow_mut().take() {
            // Out of the paint itself: the work may change widgets.
            glib::idle_add_local_once(work);
        }
    });
    handler.set(Some(id));
    widget.queue_draw();
    // A window the compositor is not showing gets no frames: the work runs
    // anyway, a moment later.
    let weak_clock = clock.downgrade();
    glib::timeout_add_local_once(PAINT_FALLBACK, move || {
        if let Some(work) = work.borrow_mut().take() {
            if let (Some(id), Some(clock)) = (handler.take(), weak_clock.upgrade()) {
                clock.disconnect(id);
            }
            work();
        }
    });
}

/// How long [`after_next_paint`] waits for a frame before running anyway.
const PAINT_FALLBACK: std::time::Duration = std::time::Duration::from_millis(150);

/// Rows a long list starts with, and how many follow each frame while the
/// reader is near the end of those ([`near_the_end`]): every row in a list
/// costs something at each redraw and restyle, seen or not, and thirty made
/// at once held the window for two frames.
pub(crate) fn list_step() -> usize {
    crate::frame_share::each_frame(5)
}

const ROOM: &str = "kc-room-left";

/// The most rows there is room for ahead: as far as the hardest flick goes.
/// Blank space only, the rows still come a chunk at a time. Not the whole of
/// a list of thousands: its scroll bar's handle dragged to the end would make
/// every row on the way.
const ROOM_ROWS: usize = 400;

/// Keeps room at the end of `list` for the next of the `missing` rows still to
/// be made, each as high as `row`. Without it the list ends where its rows do: a flick
/// ran into that end, and GTK drops the momentum when more rows then move it.
pub(crate) fn leave_room(list: &gtk::Box, row: Option<&gtk::Widget>, missing: usize) {
    let room = list.last_child().filter(|last| last.has_css_class(ROOM));
    let Some(row) = row.filter(|_| missing > 0) else {
        if let Some(room) = room {
            list.remove(&room);
        }
        return;
    };
    let room = room.unwrap_or_else(|| {
        let room = gtk::Box::new(gtk::Orientation::Vertical, 0);
        room.add_css_class(ROOM);
        room.set_can_target(false);
        list.append(&room);
        room.upcast()
    });
    let height = row.measure(gtk::Orientation::Vertical, -1).1 + list.spacing();
    // The room is a row of its own: one gap less.
    room.set_height_request(height * missing.min(ROOM_ROWS) as i32 - list.spacing());
}

/// How high the room is that [`leave_room`] keeps in `list`.
pub(crate) fn room_left(list: &gtk::Box) -> f64 {
    let room = list.last_child().filter(|last| last.has_css_class(ROOM));
    room.map_or(0.0, |room| room.height_request().into())
}

/// Calls `more` (between frames) whenever `scroll` is within a screenful and
/// a half of the end of its rows, `room` of its height being kept for others.
/// `more` adds rows if the list has any left.
pub(crate) fn near_the_end(scroll: &gtk::ScrolledWindow, room: impl Fn() -> f64 + Clone + 'static, more: impl Fn() + 'static) {
    let more = Rc::new(more);
    let queued = Rc::new(std::cell::Cell::new(false));
    let look = move |adjustment: &gtk::Adjustment| {
        let left = adjustment.upper() - room() - adjustment.value() - adjustment.page_size();
        if adjustment.page_size() <= 0.0 || left > adjustment.page_size() * 1.5 || queued.replace(true) {
            return;
        }
        let (more, queued) = (more.clone(), queued.clone());
        glib::idle_add_local_once(move || {
            queued.set(false);
            more();
        });
    };
    let adjustment = scroll.vadjustment();
    adjustment.connect_value_changed(look.clone());
    // Its height changed: rows were added, or the window grew.
    adjustment.connect_changed(look);
}

/// Waits until `scroll` is within a screenful and a half of the end of what is
/// in it (at once, when it is). What is not shown is that once it is.
pub(crate) async fn end_is_near(scroll: &gtk::ScrolledWindow) {
    let adjustment = scroll.vadjustment();
    let near = |adjustment: &gtk::Adjustment| {
        let page = adjustment.page_size();
        page > 0.0 && adjustment.upper() - adjustment.value() - page <= page * 1.5
    };
    if near(&adjustment) {
        return;
    }
    let (moved, waits) = async_channel::bounded(1);
    let look = move |adjustment: &gtk::Adjustment| {
        if near(adjustment) {
            let _ = moved.try_send(());
        }
    };
    let handlers = [adjustment.connect_value_changed(look.clone()), adjustment.connect_changed(look)];
    let _ = waits.recv().await;
    handlers.into_iter().for_each(|handler| adjustment.disconnect(handler));
}

/// Says that the list `list` is in has rows left after being filled: looks
/// again once they are laid out. A list shorter than its window (a tall
/// screen) changes nothing about its scrolling as it grows, so nothing else
/// would tell [`near_the_end`].
pub(crate) fn has_more_rows(list: &impl IsA<gtk::Widget>) {
    let Some(scroll) = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else {
        return;
    };
    let adjustment = scroll.vadjustment();
    after_next_paint(&scroll, move || adjustment.emit_by_name::<()>("changed", &[]));
}

/// Takes `controller` off `widget`, but not now: this may be that controller
/// being told something, and GTK goes on to the next in the widget's list from
/// it. Taken off at once, it read freed memory: a crash when the pointer went
/// from a menu's item with a menu of its own to the one below.
/// Until then it is told nothing more.
pub(crate) fn remove_controller_later(widget: &impl IsA<gtk::Widget>, controller: &impl IsA<gtk::EventController>) {
    let controller = controller.clone().upcast::<gtk::EventController>();
    controller.set_propagation_phase(gtk::PropagationPhase::None);
    let widget = widget.clone().upcast::<gtk::Widget>();
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        if controller.widget().as_ref() == Some(&widget) {
            widget.remove_controller(&controller);
        }
        glib::ControlFlow::Break
    });
}

/// Asks for a redraw coalesced with any already asked for: true only for
/// the first ask since the last [`run_queued`], so many asks in a row (a
/// presence for every friend at login) schedule one redraw.
pub(crate) fn ask_once(queued: &std::cell::Cell<bool>) -> bool {
    !queued.replace(true)
}

/// Whether the redraw asked for is still wanted when its turn comes (a
/// direct redraw meanwhile did it): clears the ask.
pub(crate) fn run_queued(queued: &std::cell::Cell<bool>) -> bool {
    queued.replace(false)
}

/// Icons of our own that icon themes lack, as symbolic SVGs (drawn in the
/// text colour like any other symbolic icon).
const OWN_ICONS: &[(&str, &str)] = &[
    (
        "kc-person-add-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><circle cx="6.5" cy="4.5" r="3"/><path d="M6.5 9C3.5 9 1 10.6 1 13v1.5h8.6A4.5 4.5 0 0 1 9 12.5c0-1.2.5-2.4 1.3-3.2-1.1-.2-2.4-.3-3.8-.3z"/><path d="M12.5 9.5h1.5v2h2V13h-2v2h-1.5v-2h-2v-1.5h2z"/></g></svg>"##,
    ),
    // Muted and deafened: icon themes may draw theirs faint (Papirus at 35%),
    // which on top of a dim row or a disabled button all but vanished.
    (
        "kc-mic-muted-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><path d="M5.5 4.1V3.5a2.5 2.5 0 0 1 5 0v4c0 .45-.12.87-.34 1.26z"/><path d="M5.5 6.9v.6a2.5 2.5 0 0 0 3.04 2.44z"/><path d="M3 7.5h1.4a3.6 3.6 0 0 0 5.9 2.8l1 1a5 5 0 0 1-2.55 1.1v2.1H11V16H5v-1.5h2.25v-2.1A5 5 0 0 1 3 7.5z"/><path d="M11.6 7.5H13a5 5 0 0 1-.7 2.5l-1.05-1.05c.22-.44.35-.93.35-1.45z"/><path d="M1.9 1L15 14.1l-1 1L.9 2z"/></g></svg>"##,
    ),
    (
        "kc-deafened-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><path d="M1 5.5h3L8 2v12l-4-3.5H1z"/><path d="M10.3 6.2l1.1-1.1L13 6.9l1.6-1.8 1.1 1.1L14.1 8l1.6 1.8-1.1 1.1L13 9.1l-1.6 1.8-1.1-1.1L11.9 8z"/></g></svg>"##,
    ),
    // A talk with another below it: threads.
    (
        "kc-threads-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><path d="M2.5 1h11A1.5 1.5 0 0 1 15 2.5V6h-1.500V2.500h-11v5H5V9H4v2.500L2 13.500V9A1.500 1.500 0 0 1 1 7.500v-5A1.500 1.500 0 0 1 2.500 1z"/><path d="M4 4h8v1.300H4z"/><path d="M7.500 7.500h6A1.500 1.500 0 0 1 15 9v3a1.500 1.500 0 0 1-1 1.400V15.500L11.900 13.500H7.500A1.500 1.500 0 0 1 6 12V9a1.500 1.500 0 0 1 1.500-1.500z"/></g></svg>"##,
    ),
    // For where the theme has none: as words these two crowd the header.
    (
        "kc-pin-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path fill="#2e3436" d="M10 1l5 5-1.200 1.200-.8-.2-2.700 2.700.2 2.800-1.200 1.200-3.100-3.100L2.500 14.300 1.700 15H1v-.7l.7-.8 3.700-3.700L2.300 6.700l1.200-1.200 2.800.2L9 3l-.2-.8z"/></svg>"##,
    ),
    (
        "kc-share-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><circle cx="3.500" cy="8" r="2.500"/><circle cx="12.500" cy="3.500" r="2.500"/><circle cx="12.500" cy="12.500" r="2.500"/><path d="M3.200 7.300l9-4.500.7 1.400-9 4.500z"/><path d="M3.900 7.300l9 4.500-.7 1.400-9-4.500z"/></g></svg>"##,
    ),
    // A paper plane: Adwaita's "send" is a page with an arrow up, which reads
    // as uploading a file.
    (
        "kc-send-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path fill="#2e3436" d="M1.500 1.500L15.500 8 1.500 14.500 3.300 9 10 8 3.300 7z"/></svg>"##,
    ),
    // Fast forward: the captions of GIFs read many at once.
    (
        "kc-fast-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><path d="M1.500 3L8.500 8 1.500 13z"/><path d="M8 3L15 8 8 13z"/></g></svg>"##,
    ),
    // Two ticks: the rail's Read All button (Settings → Features).
    (
        "kc-read-all-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><g fill="#2e3436"><path d="M.6 8.7l1.3-1.3 2.6 2.6 6-6 1.3 1.3-7.3 7.3z"/><path d="M7.3 11.1l1.3 1.3 7.2-7.2-1.3-1.3z"/></g></svg>"##,
    ),
];

/// The icon for a muted microphone.
pub(crate) fn mic_muted_icon() -> &'static str {
    first_icon(&["kc-mic-muted-symbolic", "microphone-sensitivity-muted-symbolic"])
}

/// The icon for someone deafened, or a sound muted.
pub(crate) fn deafened_icon() -> &'static str {
    first_icon(&["kc-deafened-symbolic", "audio-volume-muted-symbolic"])
}

/// Puts [`OWN_ICONS`] where the icon theme looks (a folder in the cache),
/// so they work by name like the theme's own.
pub fn install_own_icons() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let Ok(cache) = kc_core::paths::cache_dir() else {
        return;
    };
    let root = cache.join("icons");
    let folder = root.join("hicolor/scalable/actions");
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    for (name, svg) in OWN_ICONS.iter().chain(crate::bundled_icons::BUNDLED) {
        let path = folder.join(format!("{name}.svg"));
        if std::fs::read_to_string(&path).ok().as_deref() != Some(*svg) {
            let _ = std::fs::write(&path, svg);
        }
    }
    gtk::IconTheme::for_display(&display).add_search_path(&root);
}

/// Uses Adwaita's icons when the desktop's icon theme is not installed
/// here. In the Flatpak the desktop's theme (Papirus, say) is usually not in
/// the sandbox, and GTK then draws only the few icons in `hicolor`, leaving
/// most buttons blank. A theme that is installed is left alone. Checked now
/// and whenever the theme setting changes.
pub fn keep_icons_drawable() {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let check = |settings: &gtk::Settings| {
        let Some(display) = gtk::gdk::Display::default() else {
            return;
        };
        let name = settings.gtk_icon_theme_name().map(|name| name.to_string()).unwrap_or_default();
        if name.is_empty() || name == "Adwaita" {
            return;
        }
        let installed = gtk::IconTheme::for_display(&display)
            .search_path()
            .iter()
            .any(|dir| dir.join(&name).join("index.theme").exists());
        if !installed {
            tracing::info!(theme = %name, "icon theme not installed here; using Adwaita's icons");
            settings.set_gtk_icon_theme_name(Some("Adwaita"));
        }
    };
    check(&settings);
    settings.connect_gtk_icon_theme_name_notify(check);
}

/// The first icon of `candidates` the theme has, else the first candidate.
pub fn first_icon<'a>(candidates: &[&'a str]) -> &'a str {
    candidates
        .iter()
        .copied()
        .find(|name| icon_available(name))
        .unwrap_or(candidates[0])
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("flat");
    if icon_available(icon) {
        button.set_icon_name(icon);
    } else {
        button.set_label(tooltip);
    }
    button.set_tooltip_text(Some(tooltip));
    button
}

pub fn toggle_icon_button(icon: &str, tooltip: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    button.add_css_class("flat");
    if icon_available(icon) {
        button.set_icon_name(icon);
    } else {
        button.set_label(tooltip);
    }
    button.set_tooltip_text(Some(tooltip));
    button
}

/// A centred placeholder for an empty pane.
pub fn empty_state(icon: &str, title: &str, description: &str) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_icon_name(Some(icon));
    page.set_title(title);
    if !description.is_empty() {
        page.set_description(Some(description));
    }
    page.add_css_class("compact");
    page.set_vexpand(true);
    page
}

pub fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// Something to make for a place in the window, given that place.
type Later = (glib::WeakRef<gtk::Box>, Box<dyn FnOnce(&gtk::Box)>);

thread_local! {
    static LATER: std::cell::RefCell<std::collections::VecDeque<Later>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Whether parts of messages are still to be made ([`fill_later`]).
pub(crate) fn filling_later() -> bool {
    LATER.with_borrow(|later| !later.is_empty())
}

/// Leaves an empty place in `parent` that `fill` fills in one of the next
/// frames of `window`, one place a frame: a message with three large embeds
/// took longer than a frame has.
pub(crate) fn fill_later(window: &impl IsA<gtk::Widget>, parent: &gtk::Box, fill: impl FnOnce(&gtk::Box) + 'static) {
    let place = gtk::Box::new(gtk::Orientation::Vertical, 0);
    place.set_visible(false);
    parent.append(&place);
    let under_way = LATER.with_borrow_mut(|later| {
        later.push_back((place.downgrade(), Box::new(fill)));
        later.len() > 1
    });
    if under_way {
        return;
    }
    // The frame that shows the message itself has enough to do.
    let first = std::cell::Cell::new(true);
    window.add_tick_callback(move |_, _| {
        if first.replace(false) {
            return glib::ControlFlow::Continue;
        }
        // The one being made still counts, so that no second callback begins.
        while let Some((place, fill)) = LATER.with_borrow_mut(|later| {
            later.front_mut().map(|(place, fill)| (place.clone(), std::mem::replace(fill, Box::new(|_| ()))))
        }) {
            let place = place.upgrade();
            if let Some(place) = &place {
                let began = std::time::Instant::now();
                crate::stalls::step("message parts", || fill(place));
                crate::frame_share::spend(began.elapsed());
                place.set_visible(place.first_child().is_some());
            }
            LATER.with_borrow_mut(std::collections::VecDeque::pop_front);
            if place.is_some() {
                break;
            }
        }
        if filling_later() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
    });
}

/// Lets go of `widgets`, taken out of the window already, a few after each
/// frame: taking rows of a chat apart costs as much as building them.
pub(crate) fn drop_later(widgets: Vec<gtk::Widget>) {
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
    thread_local! {
        static GONE: std::cell::RefCell<Vec<gtk::Widget>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if widgets.is_empty() {
        return;
    }
    let under_way = GONE.with_borrow_mut(|gone| {
        let under_way = !gone.is_empty();
        gone.extend(widgets);
        under_way
    });
    if under_way {
        return;
    }
    glib::spawn_future_local(async {
        loop {
            crate::stalls::after_a_frame().await;
            let turn = crate::frame_share::turn(BUDGET);
            crate::stalls::step("rows let go", || {
                while !turn.is_over() {
                    // Not dropped inside: that runs handlers.
                    let Some(widget) = GONE.with_borrow_mut(Vec::pop) else { break };
                    drop(widget);
                }
            });
            if GONE.with_borrow(Vec::is_empty) {
                return;
            }
        }
    });
}

pub fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

/// Caps `child` at `width` pixels and keeps it at the start edge.
pub(crate) fn max_width(child: &impl IsA<gtk::Widget>, width: i32) -> crate::max_width::MaxWidth {
    crate::max_width::MaxWidth::new(child, width)
}

/// A left-aligned, ellipsised label.
pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    for class in classes {
        label.add_css_class(class);
    }
    label
}

/// A left-aligned label that wraps instead of being cut: for sentences.
/// ([`label`] ellipsises, and `set_wrap` on such a label still shows one
/// line.)
pub fn paragraph(text: &str, classes: &[&str]) -> gtk::Label {
    let paragraph = label(text, classes);
    paragraph.set_ellipsize(gtk::pango::EllipsizeMode::None);
    paragraph.set_wrap(true);
    paragraph.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    paragraph
}

/// `child`, with text that wraps in it, in the middle of the height it gets.
///
/// Not by `valign`: whatever is not to fill its room is measured once more.
pub(crate) fn in_the_middle(child: &impl IsA<gtk::Widget>) -> gtk::Box {
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let room = || {
        let room = gtk::Box::new(gtk::Orientation::Vertical, 0);
        room.set_vexpand(true);
        room
    };
    holder.append(&room());
    holder.append(child);
    holder.append(&room());
    holder.set_hexpand(true);
    // The rooms ask only within it.
    holder.set_vexpand(false);
    holder
}

/// Something loading: a turning arc in the accent color, `size` across, in
/// the middle of the room it is given. It fades in after a moment, so what
/// loads at once shows none.
pub(crate) fn loader(size: i32) -> libadwaita::Spinner {
    let loader = libadwaita::Spinner::new();
    loader.set_size_request(size, size);
    loader.set_halign(gtk::Align::Center);
    loader.set_valign(gtk::Align::Center);
    loader.add_css_class("kc-loader");
    loader
}

/// [`loader`] for a list or panel that has nothing to show yet.
pub(crate) fn list_loader() -> libadwaita::Spinner {
    let loader = loader(28);
    loader.set_margin_top(24);
    loader.set_margin_bottom(24);
    loader
}

/// A list whose rows are cards: each with a ground of its own and a little
/// room between them.
pub(crate) fn card_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list-separate");
    list.add_css_class("kc-cards");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

/// `name` alone in a card, in the middle of the height that a name over a
/// caption takes, so cards with and without a status are equally high.
pub(crate) fn name_alone(name: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let two = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for classes in [&["kc-channel-name"][..], &["caption"]] {
        let line = gtk::Label::new(Some(" "));
        line.set_css_classes(classes);
        line.set_accessible_role(gtk::AccessibleRole::Presentation);
        two.append(&line);
    }
    let text = gtk::Overlay::new();
    text.set_child(Some(&two));
    name.set_valign(gtk::Align::Center);
    text.add_overlay(name);
    text.set_measure_overlay(name, true);
    text.upcast()
}

/// A red count badge; hidden when the count is zero.
pub fn badge(count: u32) -> gtk::Label {
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let badge = gtk::Label::new(Some(&text));
    badge.add_css_class("kc-badge");
    badge.set_halign(gtk::Align::End);
    badge.set_valign(gtk::Align::End);
    badge.set_visible(count > 0);
    badge
}

/// The coloured presence dot shown on avatars.
pub fn status_dot(status: &str) -> gtk::Box {
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("kc-status-dot");
    // Online on a phone only: a green phone, as Discord draws it.
    if status == "online-mobile" {
        // A phone drawn as Discord does: a green rounded body with a dark
        // screen, its cutout ring following the rounded rectangle.
        dot.add_css_class("kc-status-mobile");
        let screen = gtk::Box::new(gtk::Orientation::Vertical, 0);
        screen.add_css_class("kc-phone-screen");
        screen.set_hexpand(true);
        screen.set_vexpand(true);
        dot.append(&screen);
        dot.set_halign(gtk::Align::End);
        dot.set_valign(gtk::Align::End);
        dot.set_tooltip_text(Some(status_label(status)));
        return dot;
    }
    dot.add_css_class(match status {
        "online" => "kc-status-online",
        "idle" => "kc-status-idle",
        "dnd" => "kc-status-dnd",
        _ => "kc-status-offline",
    });
    dot.set_halign(gtk::Align::End);
    dot.set_valign(gtk::Align::End);
    dot.set_tooltip_text(Some(status_label(status)));
    dot
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "online" => "Online",
        "online-mobile" => "Online on Mobile",
        "idle" => "Idle",
        "dnd" => "Do Not Disturb",
        "invisible" => "Invisible",
        _ => "Offline",
    }
}

/// Wraps an avatar with a presence dot in its corner.
pub fn avatar_with_status(avatar: &impl IsA<gtk::Widget>, status: &str) -> gtk::Overlay {
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(avatar));
    overlay.add_overlay(&status_dot(status));
    overlay.set_valign(gtk::Align::Center);
    overlay
}

/// Collapses whitespace and shortens text for one-line previews.
pub fn snippet(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let mut shortened: String = collapsed.chars().take(max_chars).collect();
        shortened.push('…');
        shortened
    } else {
        collapsed
    }
}

/// `#rrggbb` for a Discord RGB integer.
pub fn hex_color(color: u32) -> String {
    format!("#{:06x}", color & 0xff_ffff)
}

/// Opens a URL with the desktop's default handler. A demo opens none: tests
/// click about in it, and the browser is the developer's own.
pub fn open_uri(parent: Option<&gtk::Window>, uri: &str) {
    if std::env::var_os("KUBECORD_DEMO").is_some() || std::env::var_os("KUBECORD_TEST_SILENT").is_some() {
        eprintln!("a link was not opened in a demo");
        return;
    }
    gtk::UriLauncher::new(uri).launch(parent, gtk::gio::Cancellable::NONE, |_| {});
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_collapse_and_truncate() {
        assert_eq!(snippet("a\n  b   c", 20), "a b c");
        assert_eq!(snippet("abcdef", 3), "abc…");
    }

    #[test]
    fn colours_format_as_hex() {
        assert_eq!(hex_color(0xff8800), "#ff8800");
        assert_eq!(hex_color(255), "#0000ff");
    }
}

/// A status under a name: its emoji (a server emoji as a small image, a
/// Unicode one as text) then its text, ellipsised. `classes` style the text.
pub fn status_line_widget(
    images: &crate::images::ImageCache,
    line: &kc_state::StatusLine,
    classes: &[&str],
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    if let Some(emoji) = &line.emoji {
        row.append(&status_emoji_widget(images, emoji, 16));
    }
    if !line.text.is_empty() {
        let text = label(&line.text, classes);
        text.set_hexpand(true);
        row.append(&text);
    }
    let plain = line.plain();
    row.set_tooltip_text((!plain.is_empty()).then_some(plain.as_str()));
    row
}

/// A name over a status line that takes a second line only when the row
/// already has the height for it: the status wraps once (then ends in
/// "…") if the space the row gives it fits two lines, and stays on one line
/// otherwise. It never asks for more height than the name and one line,
/// so a row never grows for a long status.
pub fn name_and_status(
    images: &crate::images::ImageCache,
    name: &impl IsA<gtk::Widget>,
    line: &kc_state::StatusLine,
    classes: &[&str],
) -> gtk::Widget {
    let one = status_line_widget(images, line, classes);
    let two = status_line_widget(images, line, classes);
    // The wrapping copy: its text label (after any emoji) takes two lines.
    let mut child = two.first_child();
    while let Some(current) = child {
        if let Some(text) = current.downcast_ref::<gtk::Label>() {
            text.set_wrap(true);
            text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            text.set_lines(2);
            text.set_valign(gtk::Align::Start);
        }
        child = current.next_sibling();
    }
    // An emoji before the text sits by its first line.
    if let Some(emoji) = two.first_child().filter(|first| first.downcast_ref::<gtk::Label>().is_none()) {
        emoji.set_valign(gtk::Align::Start);
    }
    let block = crate::name_status::NameStatus::new(name, &one, &two);
    // Fill the row's height; the widget centres the text in it itself.
    block.set_valign(gtk::Align::Fill);
    block.upcast()
}

/// One status emoji at `size` pixels: an image for a server emoji, text for a
/// Unicode one.
pub fn status_emoji_widget(
    images: &crate::images::ImageCache,
    emoji: &kc_state::StatusEmoji,
    size: i32,
) -> gtk::Widget {
    match emoji {
        kc_state::StatusEmoji::Unicode(text) => {
            if let Some(image) = crate::discord_emoji::image(text, size) {
                return image.upcast();
            }
            let glyph = gtk::Label::new(Some(text));
            glyph.set_valign(gtk::Align::Center);
            glyph.upcast()
        }
        kc_state::StatusEmoji::Custom { id, name, animated } => {
            let image = gtk::Image::new();
            image.set_pixel_size(size);
            image.set_valign(gtk::Align::Center);
            image.set_tooltip_text(Some(&format!(":{name}:")));
            images.set_image(
                &image,
                &kc_http::cdn::emoji(*id, *animated, (size * 2) as u32),
            );
            image.upcast()
        }
    }
}

#[cfg(test)]
mod batching_tests {
    use super::*;
    use std::cell::Cell;

    /// The login freeze: a presence for each of 300 friends redrew the
    /// Friends page 300 times.
    #[test]
    fn a_storm_of_asks_is_one_redraw() {
        let queued = Cell::new(false);
        let scheduled = (0..300).filter(|_| ask_once(&queued)).count();
        assert_eq!(scheduled, 1);
        assert!(run_queued(&queued));
        // Asked again after it ran: another redraw.
        assert!(ask_once(&queued));
    }

    #[test]
    fn a_direct_redraw_makes_the_queued_one_needless() {
        let queued = Cell::new(false);
        assert!(ask_once(&queued));
        // Drawn directly meanwhile (`render_all` clears the ask).
        queued.set(false);
        assert!(!run_queued(&queued));
    }
}

#[cfg(test)]
mod click_feedback_tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// The bug: clicking a DM showed it selected only once the whole
    /// conversation had been built, seconds later in a long one.
    #[gtk::test]
    fn the_clicked_row_is_selected_at_once_and_alone() {
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let rows: Vec<gtk::Button> = (0..4).map(|_| gtk::Button::new()).collect();
        for row in &rows {
            // Rows sit inside an overlay each, as DM rows do.
            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(row));
            list.append(&overlay);
        }
        rows[1].add_css_class("kc-selected");
        mark_selected(&list, &rows[3]);
        let selected: Vec<bool> = rows.iter().map(|row| row.has_css_class("kc-selected")).collect();
        assert_eq!(selected, [false, false, false, true]);
    }

    #[gtk::test]
    fn work_waits_for_a_frame_to_be_drawn() {
        if !gtk::is_initialized() {
            return;
        }
        let window = gtk::Window::new();
        let button = gtk::Button::with_label("Ada");
        window.set_child(Some(&button));
        window.present();
        let settle = || crate::steady::run(300);
        settle();
        let clock = window.frame_clock().expect("a frame clock");
        let painted = Rc::new(Cell::new(0));
        let count = painted.clone();
        clock.connect_after_paint(move |_| count.set(count.get() + 1));
        let ran_after = Rc::new(Cell::new(None));
        let seen = (painted.clone(), ran_after.clone());
        button.add_css_class("kc-selected");
        after_next_paint(&button, move || seen.1.set(Some(seen.0.get())));
        assert_eq!(ran_after.get(), None, "ran before anything was drawn");
        settle();
        // After a painted frame when the window is shown; after the
        // fallback when the compositor gives it no frames (hidden): never
        // at once, never not at all.
        assert!(ran_after.get().is_some(), "never ran");
        window.destroy();
    }

    /// A window given no frames (hidden behind others, on another
    /// workspace) still gets its work done, after the fallback.
    #[gtk::test]
    fn work_runs_even_without_frames() {
        if !gtk::is_initialized() {
            return;
        }
        // Never shown: no frame clock, at once.
        let ran = Rc::new(Cell::new(false));
        let flag = ran.clone();
        after_next_paint(&gtk::Button::new(), move || flag.set(true));
        assert!(ran.get());
    }

    /// On a screen taller than a list's first rows there is nothing to
    /// scroll: it has to go on by itself until the window is full.
    #[gtk::test]
    fn a_tall_window_gets_all_its_rows() {
        if !gtk::is_initialized() || gtk::gdk::Display::default().is_none() {
            return;
        }
        fn fill(list: &gtk::Box, shown: &Cell<usize>, total: usize) {
            while list.observe_children().n_items() < shown.get().min(total) as u32 {
                let row = gtk::Label::new(Some("row"));
                row.set_size_request(-1, 20);
                list.append(&row);
            }
            if shown.get() < total {
                has_more_rows(list);
            }
        }
        // 10 rows of 20 px at a time: all 45, then no more than are near.
        for (total, least, most) in [(45, 45, 45), (2000, 80, 160)] {
            let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let scroll = gtk::ScrolledWindow::builder().child(&list).build();
            let window = gtk::Window::builder().default_width(200).default_height(1000).child(&scroll).build();
            let shown = Rc::new(Cell::new(10));
            let (rows, limit) = (list.clone(), shown.clone());
            near_the_end(&scroll, || 0.0, move || {
                if limit.get() < total {
                    limit.set(limit.get() + 10);
                    fill(&rows, &limit, total);
                }
            });
            fill(&list, &shown, total);
            window.present();
            crate::steady::run_until(|| list.observe_children().n_items() >= least);
            // And no more than that come.
            crate::steady::run(1000);
            let count = list.observe_children().n_items();
            assert!((least..=most).contains(&count), "{count} of {total} rows");
            window.destroy();
        }
    }
}

/// Finds wrapping texts that GTK lays out some twenty times for one layout.
///
/// Asked how narrow it can be at a given height, a wrapping label tries one
/// width after another (`get_width_for_height` in gtklabel.c). A horizontal
/// box asks that of all in it whose size is not fixed, except where there is
/// one such, it alone expands, and the others have one size
/// (`gtk_box_layout_allocate`). So does what fills its height but not its
/// width. The posts of a forum froze Windows for a second that way.
pub(crate) mod dear_text {
    use super::*;

    fn wraps(widget: &gtk::Widget) -> Option<String> {
        if !widget.is_visible() {
            return None;
        }
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            return label.wraps().then(|| label.text().chars().take(30).collect());
        }
        // Never asks by height.
        if widget.is::<crate::max_width::MaxWidth>() {
            return None;
        }
        std::iter::successors(widget.first_child(), |child| child.next_sibling()).find_map(|child| wraps(&child))
    }

    fn fixed(widget: &gtk::Widget) -> bool {
        widget.request_mode() == gtk::SizeRequestMode::ConstantSize
    }

    fn name(widget: &gtk::Widget) -> String {
        let classes: Vec<String> = widget.css_classes().iter().map(ToString::to_string).collect();
        format!("{}{}", widget.type_().name(), classes.iter().map(|class| format!(".{class}")).collect::<String>())
    }

    fn look(widget: &gtk::Widget, found: &mut Vec<String>) {
        if !widget.is_mapped() {
            return;
        }
        let children: Vec<gtk::Widget> =
            std::iter::successors(widget.first_child(), |child| child.next_sibling()).filter(|child| child.is_visible()).collect();
        let place = || {
            let above: Vec<String> = std::iter::successors(Some(widget.clone()), |widget| widget.parent()).take(5).map(|widget| name(&widget)).collect();
            above.join(" < ")
        };
        if widget.downcast_ref::<gtk::Box>().is_some_and(|holder| holder.orientation() == gtk::Orientation::Horizontal) {
            let loose: Vec<&gtk::Widget> = children.iter().filter(|child| !fixed(child)).collect();
            let expanding = children.iter().filter(|child| child.compute_expand(gtk::Orientation::Horizontal)).count();
            let one_size = children.iter().filter(|child| fixed(child)).all(|child| {
                let (least, wanted, ..) = child.measure(gtk::Orientation::Horizontal, -1);
                least == wanted
            });
            let fine = loose.len() == 1 && expanding == 1 && one_size && loose[0].compute_expand(gtk::Orientation::Horizontal);
            if !fine && let Some(text) = loose.iter().find_map(|child| wraps(child)) {
                found.push(format!("{} loose, {expanding} expanding, one size {one_size}: {} \"{text}\"", loose.len(), place()));
            }
        }
        if widget.halign() != gtk::Align::Fill
            && widget.valign() == gtk::Align::Fill
            && !fixed(widget)
            && let Some(text) = wraps(widget)
        {
            found.push(format!("fills its height only: {} \"{text}\"", place()));
        }
        children.iter().for_each(|child| look(child, found));
    }

    pub(crate) fn find(root: &impl IsA<gtk::Widget>) -> Vec<String> {
        let mut found = Vec::new();
        look(root.upcast_ref(), &mut found);
        found
    }

    /// With `KC_DEAR_TEXT`: says each once, whatever is shown.
    pub(crate) fn watch() {
        if std::env::var_os("KC_DEAR_TEXT").is_none() {
            return;
        }
        let known = std::cell::RefCell::new(std::collections::HashSet::new());
        glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
            for window in gtk::Window::list_toplevels() {
                for place in find(&window) {
                    let kind = place.split('"').next().unwrap_or_default().to_owned();
                    if known.borrow_mut().insert(kind) {
                        eprintln!("dear text: {place}");
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }
}

/// What is directly in `widget`.
pub(crate) fn children_of(widget: &impl IsA<gtk::Widget>) -> std::vec::IntoIter<gtk::Widget> {
    let all: Vec<_> = std::iter::successors(widget.first_child(), gtk::Widget::next_sibling).collect();
    all.into_iter()
}

/// The button that puts what a window of its own shows back where it was.
pub(crate) fn dock_button() -> gtk::Button {
    icon_button("view-restore-symbolic", "Dock")
}
