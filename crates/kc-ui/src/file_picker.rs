//! File choosers that still open on a desktop whose portal cannot show one.
//!
//! `gtk::FileDialog` asks xdg-desktop-portal for a chooser whenever the
//! portal runs. A portal set up to hand FileChooser to a backend that does
//! not provide it (the gnome backend outside a GNOME session, with no gtk
//! backend installed) fails the request at once: no window shows, and GTK
//! reports it as if the person had closed the chooser. So a request that
//! comes back "dismissed" while our window never lost focus to a chooser
//! is taken as the portal failing: it reopens as GTK's own in-process
//! chooser, and every later request goes straight to that one.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gio, glib};

thread_local! {
    /// The portal failed to show a chooser once; it is not asked again.
    static PORTAL_FAILED: Cell<bool> = const { Cell::new(false) };
}

/// A portal that fails does so within this long; no one closes a chooser
/// they never saw focus move to faster.
const FAILURE_WINDOW: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Open,
    OpenMultiple,
    Save,
}

/// [`gtk::FileDialog::open`], falling back to the in-process chooser.
pub(crate) fn open(
    dialog: &gtk::FileDialog,
    parent: Option<&impl IsA<gtk::Window>>,
    done: impl FnOnce(Result<gio::File, glib::Error>) + 'static,
) {
    choose(dialog, parent.map(|window| window.upcast_ref::<gtk::Window>().clone()), Mode::Open, move |result| {
        done(result.map(|mut files| files.swap_remove(0)))
    });
}

/// [`gtk::FileDialog::open_multiple`], falling back to the in-process chooser.
pub(crate) fn open_multiple(
    dialog: &gtk::FileDialog,
    parent: Option<&impl IsA<gtk::Window>>,
    done: impl FnOnce(Result<Vec<gio::File>, glib::Error>) + 'static,
) {
    choose(dialog, parent.map(|window| window.upcast_ref::<gtk::Window>().clone()), Mode::OpenMultiple, done);
}

/// [`gtk::FileDialog::save`], falling back to the in-process chooser.
pub(crate) fn save(
    dialog: &gtk::FileDialog,
    parent: Option<&impl IsA<gtk::Window>>,
    done: impl FnOnce(Result<gio::File, glib::Error>) + 'static,
) {
    choose(dialog, parent.map(|window| window.upcast_ref::<gtk::Window>().clone()), Mode::Save, move |result| {
        done(result.map(|mut files| files.swap_remove(0)))
    });
}

/// Calls `done` with at least one file, or an error.
fn choose(
    dialog: &gtk::FileDialog,
    parent: Option<gtk::Window>,
    mode: Mode,
    done: impl FnOnce(Result<Vec<gio::File>, glib::Error>) + 'static,
) {
    if PORTAL_FAILED.get() {
        in_process(dialog, parent.as_ref(), mode, done);
        return;
    }
    // Whether a chooser ever took focus from our window.
    let lost_focus = std::rc::Rc::new(Cell::new(false));
    let watch = parent.as_ref().map(|window| {
        let lost_focus = lost_focus.clone();
        window.connect_is_active_notify(move |window| {
            if !window.is_active() {
                lost_focus.set(true);
            }
        })
    });
    let started = Instant::now();
    let retry = dialog.clone();
    let owner = parent.clone();
    let finish = move |result: Result<Vec<gio::File>, glib::Error>| {
        if let (Some(window), Some(watch)) = (owner.as_ref(), watch) {
            window.disconnect(watch);
        }
        let failed = match &result {
            Ok(_) => false,
            Err(error) if error.matches(gtk::DialogError::Failed) => true,
            Err(error) => {
                error.matches(gtk::DialogError::Dismissed)
                    && !lost_focus.get()
                    && started.elapsed() < FAILURE_WINDOW
            }
        };
        if !failed {
            done(result);
            return;
        }
        tracing::warn!(
            "the desktop portal showed no file chooser ({}); using GTK's own from now on",
            result.err().map(|error| error.to_string()).unwrap_or_default(),
        );
        PORTAL_FAILED.set(true);
        in_process(&retry, owner.as_ref(), mode, done);
    };
    let cancel = gio::Cancellable::NONE;
    match mode {
        Mode::Open => dialog.open(parent.as_ref(), cancel, move |result| finish(result.map(|file| vec![file]))),
        Mode::Save => dialog.save(parent.as_ref(), cancel, move |result| finish(result.map(|file| vec![file]))),
        Mode::OpenMultiple => dialog.open_multiple(parent.as_ref(), cancel, move |result| {
            finish(result.map(|list| files_of(&list)).and_then(non_empty))
        }),
    }
}

fn files_of(list: &gio::ListModel) -> Vec<gio::File> {
    (0..list.n_items())
        .filter_map(|index| list.item(index).and_downcast::<gio::File>())
        .collect()
}

fn dismissed() -> glib::Error {
    glib::Error::new(gtk::DialogError::Dismissed, "Dismissed by user")
}

fn non_empty(files: Vec<gio::File>) -> Result<Vec<gio::File>, glib::Error> {
    if files.is_empty() { Err(dismissed()) } else { Ok(files) }
}

/// GTK's own chooser, set up as `dialog` asks (title, name, folder, filters).
#[allow(deprecated)] // FileChooserDialog is the chooser that needs no portal.
fn in_process(
    dialog: &gtk::FileDialog,
    parent: Option<&gtk::Window>,
    mode: Mode,
    done: impl FnOnce(Result<Vec<gio::File>, glib::Error>) + 'static,
) {
    let (action, accept, fallback_title) = match mode {
        Mode::Save => (gtk::FileChooserAction::Save, "_Save", "Save File"),
        Mode::Open => (gtk::FileChooserAction::Open, "_Open", "Open File"),
        Mode::OpenMultiple => (gtk::FileChooserAction::Open, "_Open", "Open Files"),
    };
    let title = dialog.title();
    let title = if title.is_empty() { fallback_title } else { title.as_str() };
    let chooser = gtk::FileChooserDialog::new(
        Some(title),
        parent,
        action,
        &[("_Cancel", gtk::ResponseType::Cancel), (accept, gtk::ResponseType::Accept)],
    );
    chooser.set_modal(true);
    chooser.set_default_response(gtk::ResponseType::Accept);
    chooser.set_select_multiple(mode == Mode::OpenMultiple);
    if let Some(filters) = dialog.filters() {
        for filter in (0..filters.n_items()).filter_map(|index| filters.item(index).and_downcast::<gtk::FileFilter>()) {
            chooser.add_filter(&filter);
        }
    }
    if let Some(folder) = dialog.initial_folder() {
        let _ = chooser.set_current_folder(Some(&folder));
    }
    if mode == Mode::Save
        && let Some(name) = dialog.initial_name()
    {
        chooser.set_current_name(&name);
    }
    let done = Cell::new(Some(done));
    chooser.connect_response(move |chooser, response| {
        let result = if response == gtk::ResponseType::Accept {
            non_empty(files_of(&chooser.files()))
        } else {
            Err(dismissed())
        };
        chooser.destroy();
        if let Some(done) = done.take() {
            done(result);
        }
    });
    chooser.present();
}
