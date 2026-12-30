//! macOS: GTK's own window frame, and GLib's notifications and single
//! instance.

use std::rc::Rc;

mod captcha;

pub(crate) use captcha::show_captcha;

use gtk::gio;
use gtk::prelude::*;
use libadwaita as adw;

use crate::shell::AppState;

/// Whether the border fix (see `decorations`) means anything here.
pub(crate) const HAS_BORDER_FIX: bool = false;

pub(crate) fn set_server_side(_: &impl IsA<gtk::Window>, _: bool) {}

pub(crate) fn watch(_: &impl IsA<gtk::Window>) {}


/// What the settings say about the see-through background.
pub(crate) const TRANSPARENCY_TEXT: &str = "Let the desktop behind the window show through its background.";

/// Blurring what is behind a window is the compositor's own choice here.
pub(crate) fn set_glass(_: bool) {}

/// How the portals are told which window a picker belongs to.
pub(crate) async fn picker_parent(_: &adw::ApplicationWindow) -> Option<kc_media::portal::PickerParent> {
    None
}

/// The desktop's own font is right.
pub(crate) fn set_font() {}

/// GLib makes sure there is only one Kubecord.
pub(crate) const UNIQUE: gio::ApplicationFlags = gio::ApplicationFlags::empty();

/// Nothing to do: see [`UNIQUE`].
pub(crate) fn another_is_running() -> bool {
    false
}

/// Runs `play`: sound and video are ready from the start.
pub(crate) fn when_media_ready(play: impl FnOnce() + 'static) {
    play();
}

/// GTK reads copied files here (as `GdkFileList`); on Windows it does not.
pub(crate) fn has_copied_files() -> bool {
    false
}

pub(crate) fn copied_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}

/// Puts the file itself on the clipboard.
pub(crate) fn copy_file(window: &impl IsA<gtk::Widget>, path: &std::path::Path) -> std::io::Result<()> {
    let files = gtk::gdk::FileList::from_array(&[gio::File::for_path(path)]);
    window
        .clipboard()
        .set_content(Some(&gtk::gdk::ContentProvider::for_value(&files.to_value())))
        .map_err(std::io::Error::other)
}

pub(crate) fn install(_: &Rc<AppState>) {
    stay_awake();
}

/// Before the first window. After a crash macOS asks whether to open the
/// windows again, and nothing works until that is answered; Kubecord finds its
/// own way back.
pub(crate) fn before_start() {
    use objc2_foundation::{NSUserDefaults, ns_string};
    NSUserDefaults::standardUserDefaults().setBool_forKey(true, ns_string!("ApplePersistenceIgnoreState"));
}

/// Keeps macOS from slowing Kubecord to one turn a second while its window is
/// not in front (App Nap): messages, calls and notifications go on then. The
/// computer may still go to sleep.
fn stay_awake() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Messages and calls arrive at any time"),
    );
    // It ends when this is dropped: never.
    std::mem::forget(activity);
}

/// A notification; clicking it runs the application action `action`.
pub(crate) struct Notification<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub action: &'a str,
    pub target: &'a str,
    pub icon: Option<std::path::PathBuf>,
    pub important: bool,
}

pub(crate) fn notify(application: &gtk::Application, shown: Notification) {
    let notification = gio::Notification::new(shown.title);
    notification.set_body(Some(shown.body));
    if let Some(path) = shown.icon {
        notification.set_icon(&gio::FileIcon::new(&gio::File::for_path(path)));
    }
    notification.set_priority(if shown.important {
        gio::NotificationPriority::High
    } else {
        gio::NotificationPriority::Normal
    });
    notification
        .set_default_action_and_target_value(&format!("app.{}", shown.action), Some(&shown.target.to_variant()));
    application.send_notification(Some(shown.id), &notification);
}

pub(crate) fn withdraw(application: &gtk::Application, id: &str) {
    application.withdraw_notification(id);
}
