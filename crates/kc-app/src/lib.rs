//! What every Kubecord shares, whatever draws it: the accounts' sessions
//! ([`session`]), the message log, the sign-in steps. No GTK here; the
//! desktop's interface is kc-ui, the phone's is in `android/`.

pub mod account_watch;
pub mod captcha;
pub mod code;
pub mod components;
pub mod compose;
pub mod drafts;
pub mod emoji_text;
pub mod emoji_usage;
pub mod focus;
pub mod forms;
pub mod forward;
pub mod greeting;
pub mod link_tracking;
pub mod links;
pub mod logger;
pub mod login;
pub mod media;
pub mod message_links;
pub mod pages;
pub mod polls;
pub mod rich;
pub mod search;
pub mod session;
pub mod slash;
pub mod volumes;
