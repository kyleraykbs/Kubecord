//! What every Kubecord shares, whatever draws it: the accounts' sessions
//! ([`session`]), the message log, the sign-in steps. No GTK here; the
//! desktop's interface is kc-ui, the phone's is in `android/`.

pub mod account_watch;
pub mod captcha;
pub mod dm_pins;
pub mod focus;
pub mod group_dm;
pub mod inbox;
pub mod invites;
pub mod links;
pub mod logger;
pub mod login;
pub mod media;
pub mod members;
pub mod own;
pub mod pages;
pub mod profile;
pub mod removals;
pub mod rich;
pub mod safety;
pub mod session;
pub mod volumes;
