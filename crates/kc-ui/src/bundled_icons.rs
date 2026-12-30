//! Icons of our own for where the desktop's theme has none: without them a
//! button shows its name instead, which takes far more room. They go in
//! `hicolor`, which every theme falls back on last, so a theme's own win.

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../assets/icons/", $name, ".svg")))),*]
    };
}

/// Name and drawing.
pub(crate) const BUNDLED: &[(&str, &str)] = icons![
    "action-unavailable-symbolic",
    "alarm-symbolic",
    "application-x-addon-symbolic",
    "applications-games-symbolic",
    "applications-graphics-symbolic",
    "audio-input-microphone-symbolic",
    "audio-x-generic-symbolic",
    "avatar-default-symbolic",
    "call-start-symbolic",
    "call-stop-symbolic",
    "camera-disabled-symbolic",
    "camera-video-symbolic",
    "camera-web-symbolic",
    "channel-secure-symbolic",
    "chat-message-new-symbolic",
    "computer-symbolic",
    "contact-new-symbolic",
    "document-edit-symbolic",
    "document-properties-symbolic",
    "document-send-symbolic",
    "folder-open-symbolic",
    "go-home-symbolic",
    "go-jump-symbolic",
    "help-about-symbolic",
    "image-x-generic-symbolic",
    "input-gaming-symbolic",
    "list-drag-handle-symbolic",
    "mail-attachment-symbolic",
    "mail-message-new-symbolic",
    "mail-reply-sender-symbolic",
    "mail-send-symbolic",
    "mail-unread-symbolic",
    "microphone-sensitivity-high-symbolic",
    "microphone-sensitivity-muted-symbolic",
    "network-error-symbolic",
    "non-starred-symbolic",
    "phone-apple-iphone-symbolic",
    "phone-symbolic",
    "preferences-system-notifications-symbolic",
    "preferences-system-symbolic",
    "preferences-system-time-symbolic",
    "process-stop-symbolic",
    "security-high-symbolic",
    "send-to-symbolic",
    "sidebar-show-symbolic",
    "star-new-symbolic",
    "starred-symbolic",
    "system-lock-screen-symbolic",
    "system-log-out-symbolic",
    "system-users-symbolic",
    "user-available-symbolic",
    "utilities-terminal-symbolic",
    "video-display-symbolic",
    "view-list-bullet-symbolic",
    "view-more-horizontal-symbolic",
    "view-pin-symbolic",
    "view-restore-symbolic",
    "web-browser-symbolic",
    "window-new-symbolic",
    "zoom-fit-best-symbolic",
    "kc-returned-symbolic",
    "kc-streak-symbolic",
    "kc-trending-symbolic",
    "kc-trophy-symbolic",
];

#[cfg(test)]
mod tests {
    /// Every icon file is in the list, and is one.
    #[test]
    fn every_icon_file_is_listed() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons");
        let Ok(files) = std::fs::read_dir(folder) else { return };
        let files = files.flatten().filter(|file| file.path().extension().is_some_and(|kind| kind == "svg")).count();
        assert_eq!(files, super::BUNDLED.len());
        assert!(super::BUNDLED.iter().all(|(name, svg)| name.ends_with("-symbolic") && svg.contains("<svg")));
    }
}
