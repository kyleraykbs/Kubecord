//! What every Kubecord shares, whatever draws it: the accounts' sessions
//! ([`session`]), the message log, the sign-in steps. No GTK here; the
//! desktop's interface is kc-ui, the phone's is in `android/`.

pub mod account_watch;
pub mod add_app;
pub mod captcha;
pub mod channel_settings;
pub mod code;
pub mod components;
pub mod compose;
pub mod dm_pins;
pub mod drafts;
pub mod emoji_text;
pub mod emoji_usage;
pub mod focus;
pub mod forms;
pub mod forward;
pub mod greeting;
pub mod group_dm;
pub mod inbox;
pub mod invites;
pub mod link_tracking;
pub mod links;
pub mod logger;
pub mod login;
pub mod media;
pub mod members;
pub mod message_links;
pub mod moderation;
pub mod own;
pub mod pages;
pub mod permissions;
pub mod polls;
pub mod profile;
pub mod removals;
pub mod rich;
pub mod safety;
pub mod search;
pub mod server_order;
pub mod server_settings;
pub mod session;
pub mod share;
pub mod slash;
pub mod call_sounds;
pub mod sound_packs;
pub mod volumes;
pub mod web_video;
