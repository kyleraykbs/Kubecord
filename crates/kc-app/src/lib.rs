//! What every Kubecord shares, whatever draws it: the accounts' sessions
//! ([`session`]), the message log, the sign-in steps. No GTK here; the
//! desktop's interface is kc-ui, the phone's is in `android/`.

pub mod account_watch;
pub mod captcha;
pub mod focus;
pub mod last_seen;
pub mod links;
pub mod logger;
pub mod login;
pub mod media;
pub mod pages;
pub mod rich;
pub mod session;
pub mod sound_packs;
pub mod threads;
pub mod volumes;
