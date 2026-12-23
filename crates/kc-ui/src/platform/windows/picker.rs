//! Choosing a screen or window to share, with a small live picture of each.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use kc_media::portal::{Surface, Thumbnail};
use libadwaita as adw;
use libadwaita::prelude::*;
use tokio::sync::oneshot;

use crate::shell::AppState;

type Ask = (Vec<Surface>, oneshot::Sender<Option<Surface>>);

const PICTURE: (i32, i32) = (240, 135);
/// How long after one round of pictures the next is taken.
const REFRESH: Duration = Duration::from_secs(2);

/// Shows the picker whenever a capture asks what to share.
pub(super) fn install(app: &Rc<AppState>) {
    let (ask, asked) = async_channel::unbounded::<Ask>();
    let demo = ask.clone();
    kc_media::portal::set_picker(Box::new(move |surfaces, answer| {
        let _ = ask.try_send((surfaces, answer));
    }));
    let window = app.window.downgrade();
    glib::spawn_future_local(async move {
        while let Ok((surfaces, answer)) = asked.recv().await {
            let Some(window) = window.upgrade() else { break };
            show(&window, surfaces, answer);
        }
    });
    // Made-up windows, to look at the picker.
    if std::env::var("KUBECORD_DEMO").is_ok_and(|demo| demo == "share-picker") {
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            let mut surfaces = kc_media::portal::screens();
            surfaces.extend(["Notes", "A window with quite a long title that does not fit", "Browser"].map(|name| {
                Surface {
                    window: true,
                    handle: 0,
                    name: name.to_owned(),
                }
            }));
            let _ = demo.try_send((surfaces, oneshot::channel().0));
        });
    }
}

fn show(window: &adw::ApplicationWindow, surfaces: Vec<Surface>, answer: oneshot::Sender<Option<Surface>>) {
    let dialog = adw::Dialog::new();
    dialog.set_title("Share Your Screen");
    dialog.set_content_width(900);
    dialog.set_content_height(600);
    // Dropped unanswered (Escape, or closed), it counts as cancelled.
    let answer = Rc::new(RefCell::new(Some(answer)));

    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.set_margin_start(18);
    page.set_margin_end(18);
    page.set_margin_bottom(18);
    let mut pictures = Vec::new();
    for (title, windows) in [("Screens", false), ("Windows", true)] {
        let shown: Vec<&Surface> = surfaces.iter().filter(|surface| surface.window == windows).collect();
        if shown.is_empty() {
            continue;
        }
        let heading = gtk::Label::new(Some(title));
        heading.add_css_class("heading");
        heading.set_halign(gtk::Align::Start);
        heading.set_margin_top(6);
        page.append(&heading);
        let grid = gtk::FlowBox::new();
        grid.set_selection_mode(gtk::SelectionMode::None);
        grid.set_homogeneous(true);
        grid.set_min_children_per_line(2);
        grid.set_max_children_per_line(3);
        grid.set_row_spacing(6);
        grid.set_column_spacing(6);
        for surface in shown {
            let (card, picture) = card(surface);
            pictures.push((surface.clone(), picture));
            let answer = answer.clone();
            let surface = surface.clone();
            let dialog = dialog.downgrade();
            card.connect_clicked(move |_| {
                if let Some(answer) = answer.borrow_mut().take() {
                    let _ = answer.send(Some(surface.clone()));
                }
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
            });
            grid.append(&card);
        }
        page.append(&grid);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_child(Some(&page));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));

    let open = Rc::new(Cell::new(true));
    let closed = open.clone();
    let unanswered = answer.clone();
    dialog.connect_closed(move |_| {
        closed.set(false);
        unanswered.borrow_mut().take();
    });
    dialog.present(Some(window));
    keep_current(pictures, open);
}

/// A surface to click: its picture over its name.
fn card(surface: &Surface) -> (gtk::Button, gtk::Picture) {
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_size_request(PICTURE.0, PICTURE.1);
    // Shown until there is a picture, and for good if there never is one.
    let icon = gtk::Image::from_icon_name(if surface.window {
        "window-new-symbolic"
    } else {
        "video-display-symbolic"
    });
    icon.set_pixel_size(48);
    icon.add_css_class("dim-label");
    let under = gtk::Overlay::new();
    under.set_child(Some(&icon));
    under.add_overlay(&picture);
    under.set_size_request(PICTURE.0, PICTURE.1);

    let name = gtk::Label::new(Some(&surface.name));
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.set_max_width_chars(1);
    name.set_hexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.set_margin_top(6);
    column.set_margin_bottom(6);
    column.append(&under);
    column.append(&name);
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.set_tooltip_text(Some(&surface.name));
    button.set_child(Some(&column));
    (button, picture)
}

/// Takes the pictures, over and over while the picker is open, on a thread
/// of their own: a program that hangs holds up only them.
fn keep_current(pictures: Vec<(Surface, gtk::Picture)>, open: Rc<Cell<bool>>) {
    let (taken, take) = async_channel::bounded::<(usize, Option<Thumbnail>)>(1);
    let surfaces: Vec<Surface> = pictures.iter().map(|(surface, _)| surface.clone()).collect();
    std::thread::spawn(move || {
        loop {
            for (index, surface) in surfaces.iter().enumerate() {
                // Fails once the picker has closed.
                if taken.send_blocking((index, kc_media::portal::thumbnail(surface, PICTURE))).is_err() {
                    return;
                }
            }
            std::thread::sleep(REFRESH);
        }
    });
    glib::spawn_future_local(async move {
        while let Ok((index, thumbnail)) = take.recv().await {
            if !open.get() {
                break;
            }
            // One that fails now keeps the picture it had.
            let Some(thumbnail) = thumbnail else { continue };
            let texture = gtk::gdk::MemoryTexture::new(
                thumbnail.width,
                thumbnail.height,
                gtk::gdk::MemoryFormat::B8g8r8x8,
                &glib::Bytes::from_owned(thumbnail.pixels),
                thumbnail.width as usize * 4,
            );
            pictures[index].1.set_paintable(Some(&texture));
        }
    });
}
