//! Choosing a screen or window to share.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use kc_media::portal::Surface;
use libadwaita as adw;
use libadwaita::prelude::*;
use tokio::sync::oneshot;

use crate::shell::AppState;

type Ask = (Vec<Surface>, oneshot::Sender<Option<Surface>>);

/// Shows the picker whenever a capture asks what to share.
pub(super) fn install(app: &Rc<AppState>) {
    let (ask, asked) = async_channel::unbounded::<Ask>();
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
}

fn show(window: &adw::ApplicationWindow, surfaces: Vec<Surface>, answer: oneshot::Sender<Option<Surface>>) {
    let dialog = adw::Dialog::new();
    dialog.set_title("Share Your Screen");
    dialog.set_content_width(460);
    dialog.set_content_height(520);
    // Dropped unanswered (Escape, or closed), it counts as cancelled.
    let answer = Rc::new(RefCell::new(Some(answer)));

    let page = adw::PreferencesPage::new();
    for (title, windows) in [("Screens", false), ("Windows", true)] {
        let group = adw::PreferencesGroup::new();
        group.set_title(title);
        let mut any = false;
        for surface in surfaces.iter().filter(|surface| surface.window == windows) {
            any = true;
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&surface.name);
            row.set_title_lines(1);
            row.set_activatable(true);
            let icon = if windows { "window-new-symbolic" } else { "video-display-symbolic" };
            row.add_prefix(&gtk::Image::from_icon_name(icon));
            let answer = answer.clone();
            let surface = surface.clone();
            let dialog = dialog.downgrade();
            row.connect_activated(move |_| {
                if let Some(answer) = answer.borrow_mut().take() {
                    let _ = answer.send(Some(surface.clone()));
                }
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
            });
            group.add(&row);
        }
        if any {
            page.add(&group);
        }
    }
    dialog.connect_closed(move |_| {
        answer.borrow_mut().take();
    });

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    dialog.present(Some(window));
}
