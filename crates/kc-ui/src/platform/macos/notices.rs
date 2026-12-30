//! Notifications, by Apple's UserNotifications. GLib's own go through what
//! came before it, which Apple gave up on and which never asks whether they
//! are welcome.

use std::cell::Cell;
use std::rc::Rc;

use block2::RcBlock;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSString, NSURL, ns_string};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAttachment,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::shell::AppState;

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

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses.
    #[unsafe(super(NSObject))]
    #[name = "KubecordNotices"]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl UNUserNotificationCenterDelegate for Listener {
        /// Kubecord is in front: it decided to tell all the same.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            answer: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            answer.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        /// One was clicked, here or in the list of all.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            // SAFETY: a constant of the framework.
            let opened = unsafe { &*response.actionIdentifier() == UNNotificationDefaultActionIdentifier };
            let about = response.notification().request().content().userInfo();
            let said = |key: &NSString| {
                let key: &AnyObject = key;
                about.objectForKey(key).and_then(|value| value.downcast::<NSString>().ok()).map(|value| value.to_string())
            };
            if let (true, Some(action), Some(target)) = (opened, said(ns_string!("action")), said(ns_string!("target"))) {
                tracing::info!(action, "a notification was clicked");
                // This may be any thread.
                glib::MainContext::default().invoke(move || {
                    if let Some(application) = gio::Application::default() {
                        application.activate_action(&action, Some(&target.to_variant()));
                    }
                });
            }
            done.call(());
        }
    }
);

/// macOS' own list of notifications. `None` for a program that is not in an
/// app: asking then ends it.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

/// Hears of clicks, and asks once whether notifications are welcome.
pub(super) fn listen(app: &Rc<AppState>) {
    let Some(center) = center() else { return };
    // SAFETY: `init` of NSObject.
    let listener: Retained<Listener> = unsafe { msg_send![Listener::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
    // The list does not hold on to it.
    std::mem::forget(listener);
    // A demo asks for nothing.
    if std::env::var_os("KUBECORD_DEMO").is_some() {
        return;
    }
    let (tell, told) = tokio::sync::oneshot::channel();
    let tell = Cell::new(Some(tell));
    let answered = RcBlock::new(move |yes: Bool, error: *mut NSError| {
        // SAFETY: null, or an error that lives as long as this call.
        let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
        tracing::info!(allowed = yes.as_bool(), ?error, "notifications");
        if let Some(tell) = tell.take() {
            let _ = tell.send(yes.as_bool());
        }
    });
    let app = Rc::downgrade(app);
    glib::spawn_future_local(async move {
        if let Ok(allowed) = told.await {
            glib::timeout_future_seconds(4).await;
            if let Some(app) = app.upgrade() {
                say_if_off(&app, allowed);
            }
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Badge, &answered);
}

/// Says once that macOS lets no notification through: only its own settings
/// can change that.
fn say_if_off(app: &AppState, allowed: bool) {
    let Ok(folder) = kc_core::paths::data_dir() else { return };
    let said = folder.join("notifications-are-off");
    if allowed {
        let _ = std::fs::remove_file(said);
    } else if !said.exists() {
        let _ = std::fs::write(said, "");
        app.tell("macOS blocks Kubecord's notifications: allow them in System Settings, Notifications", 12);
    }
}

pub(crate) fn notify(_: &gtk::Application, shown: Notification) {
    let Some(center) = center() else { return };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(shown.title));
    content.setBody(&NSString::from_str(shown.body));
    let keys: [&NSString; 2] = [ns_string!("action"), ns_string!("target")];
    let values = [NSString::from_str(shown.action), NSString::from_str(shown.target)];
    let about = NSDictionary::from_retained_objects(&keys, &values);
    // SAFETY: strings by strings, which may be saved.
    unsafe { content.setUserInfo(about.cast_unchecked::<AnyObject, AnyObject>()) };
    if let Some(picture) = shown.icon.as_deref().and_then(attached) {
        content.setAttachments(&NSArray::from_retained_slice(&[picture]));
    }
    tracing::debug!(id = shown.id, important = shown.important, "a notification");
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(shown.id), &content, None);
    let sent = RcBlock::new(|error: *mut NSError| {
        // SAFETY: as above.
        if let Some(error) = unsafe { error.as_ref() } {
            tracing::warn!(error = %error.localizedDescription(), "macOS did not take a notification");
        }
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&sent));
}

/// The picture beside the words. macOS takes the file away for itself, so it
/// gets one of its own, and it goes by the name for what is in it.
fn attached(picture: &std::path::Path) -> Option<Retained<UNNotificationAttachment>> {
    let bytes = std::fs::read(picture).ok()?;
    let kind = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, ..] => "jpg",
        [b'G', b'I', b'F', ..] => "gif",
        _ => return None,
    };
    let name = picture.file_stem()?.to_str()?;
    let own = std::env::temp_dir().join(format!("kubecord-notice-{name}.{kind}"));
    std::fs::write(&own, bytes).ok()?;
    let address = NSURL::fileURLWithPath(&NSString::from_str(own.to_str()?));
    // SAFETY: no options.
    let made = unsafe { UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(ns_string!("picture"), &address, None) };
    if made.is_err() {
        let _ = std::fs::remove_file(&own);
    }
    made.ok()
}

pub(crate) fn withdraw(_: &gtk::Application, id: &str) {
    let Some(center) = center() else { return };
    let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
    center.removeDeliveredNotificationsWithIdentifiers(&ids);
    center.removePendingNotificationRequestsWithIdentifiers(&ids);
}
