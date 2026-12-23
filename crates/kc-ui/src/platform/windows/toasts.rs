//! Notifications in Windows' own notification centre.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::prelude::*;
use gtk::glib;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotificationPriority};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::{HSTRING, PCWSTR, w};

/// What Windows knows Kubecord by.
const APP_ID: PCWSTR = w!("io.github.kyleraykbs.Kubecord");

thread_local! {
    /// The toasts that are up, to take them down again.
    static SHOWN: RefCell<HashMap<String, ToastNotification>> = RefCell::default();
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

/// Tells Windows the name toasts are shown under. Installed programs do it
/// with a Start menu entry; this also works for the unpacked zip.
pub(super) fn register() {
    let name: Vec<u16> = "Kubecord\0".encode_utf16().collect();
    // SAFETY: NUL-terminated constants, and `name` outlives the call.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(APP_ID);
        let result = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\AppUserModelId\\io.github.kyleraykbs.Kubecord"),
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            (name.len() * 2) as u32,
        );
        if result.is_err() {
            tracing::warn!(?result, "could not register for notifications");
        }
    }
}

/// `text` for the toast's XML. Control characters are not allowed in XML,
/// not even escaped, and would lose the whole notification.
fn escaped(text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|letter| !letter.is_control() || matches!(letter, '\n' | '\t'))
        .collect();
    glib::markup_escape_text(&clean).to_string()
}

fn xml(shown: &Notification) -> String {
    let icon = shown
        .icon
        .as_ref()
        .map(|path| {
            let path = path.to_string_lossy();
            format!(r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#, escaped(&path))
        })
        .unwrap_or_default();
    // Silent: Kubecord plays the sounds itself.
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{icon}</binding></visual><audio silent="true"/></toast>"#,
        escaped(shown.title),
        escaped(shown.body),
    )
}

pub(crate) fn notify(application: &gtk::Application, shown: Notification) {
    if let Err(error) = show(application, &shown) {
        tracing::warn!(%error, "could not show a notification");
    }
}

fn show(application: &gtk::Application, shown: &Notification) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml(shown)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    if shown.important {
        toast.SetPriority(ToastNotificationPriority::High)?;
    }
    // The click arrives on a thread of Windows'.
    let (action, target) = (shown.action.to_owned(), shown.target.to_owned());
    let application = glib::SendWeakRef::from(application.downgrade());
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        let (action, target, application) = (action.clone(), target.clone(), application.clone());
        glib::MainContext::default().invoke(move || {
            if let Some(application) = application.upgrade() {
                application.activate_action(&action, Some(&target.to_variant()));
            }
        });
        Ok(())
    }))?;
    // SAFETY: a NUL-terminated constant.
    let id = unsafe { APP_ID.to_hstring() };
    ToastNotificationManager::CreateToastNotifierWithId(&id)?.Show(&toast)?;
    SHOWN.with_borrow_mut(|all| all.insert(shown.id.to_owned(), toast));
    Ok(())
}

pub(crate) fn withdraw(_: &gtk::Application, id: &str) {
    let Some(toast) = SHOWN.with_borrow_mut(|all| all.remove(id)) else {
        return;
    };
    // SAFETY: a NUL-terminated constant.
    let app = unsafe { APP_ID.to_hstring() };
    if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&app) {
        let _ = notifier.Hide(&toast);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_break_the_toast() {
        let toast = xml(&Notification {
            id: "1",
            title: "A & <b>",
            body: "line\u{1}\"quoted\"\nnext",
            action: "open",
            target: "1",
            icon: Some("C:\\a & b.png".into()),
            important: false,
        });
        assert!(toast.contains("<text>A &amp; &lt;b&gt;</text>"), "{toast}");
        assert!(toast.contains("<text>line&quot;quoted&quot;\nnext</text>"), "{toast}");
        assert!(toast.contains(r#"src="C:\a &amp; b.png""#), "{toast}");
        // Wine has no such reader.
        if let Ok(document) = XmlDocument::new() {
            document.LoadXml(&HSTRING::from(toast)).unwrap();
        }
    }
}
