//! GTK4/libadwaita interface for kubecord.

mod account_notice;
mod account_watch;
mod add_app;
mod activities;
mod activity_mods;
mod animation;
mod autoscroll;
mod bundled_icons;
mod call_bar;
mod call_page;
mod call_timer;
pub mod app;
mod app_forms;
mod captcha;
mod channel_drag;
mod channel_settings;
mod channel_start;
mod microphone_setup;
mod number;
mod name_extras;
mod channel_list_audit;
mod chat;
mod chat_select;
mod code;
mod idle;
mod file_picker;
mod find;
mod find_demo;
mod text_pieces;
mod text_viewer;
mod forward;
mod inbox;
mod incoming_call;
mod message_requests;
mod mfa;
mod polls;
mod safety;
mod soundboard;
mod soundboard_effect;
mod stage;
mod stickers;
mod steady;
mod mosaic;
mod wobble;
mod motion;
mod moving;
mod nitro;
mod nitro_colors;
mod nitro_demo;
mod fancy_name;
mod rail_card;
mod rail_drag;
mod stream_preview;
mod window_size;
mod voice_message;
mod volumes;
mod search;
mod components;
mod composer;
mod upload_compress;
mod connection_icons;
mod devices;
mod dialog_drag;
mod new_messages;
mod mutes;
mod new_server;
mod new_thread;
mod content;
mod declared;
#[cfg(target_os = "linux")]
mod decorations;
mod demo;
mod discord_emoji;
mod drafts;
mod features_page;
mod fitted;
mod emoji_list;
mod emoji_usage;
mod fling_audit;
mod frame_share;
mod friends;
mod gif_favorites;
mod flyout;
mod gif_captions;
mod gif_search;
mod group_dm;
mod image_viewer;
mod interactions;
mod interface_size;
mod images;
mod last_seen;
mod leaks;
mod narrow;
mod link_tracking;
mod live;
#[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
mod library_messages;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod stuck;
pub mod logging;
mod logger;
mod long_list;
mod login;
mod markdown;
mod max_width;
mod media_menu;
mod media_overlay;
mod media_proxy;
mod video_cache;
mod media_stream;
#[cfg(any(windows, feature = "activities"))]
mod mini_player;
mod member_counts;
mod member_sections;
mod members;
mod heavy;
mod memory;
mod permissions_view;
mod rich_text;
mod ring_picker;
mod person_settings;
mod hidden_channels;
mod history_stack;
mod dm_pins;
mod menu;
mod message_links;
mod moderation;
mod name_status;
mod notifications;
mod removals;
mod ping;
mod platform;
mod play_glyph;
mod rail_pill;
mod player;
mod profile;
mod privacy;
mod rail;
mod saving;
mod shader_warmup;
mod scroll_anchor;
mod scroll_watch;
mod scroll_audit;
mod server;
mod server_create;
mod server_sort;
mod server_settings;
mod session;
mod settings;
mod paint_watch;
mod share_menu;
mod settings_panel;
mod settings_search;
mod settings_search_demo;
mod share;
mod sharp;
mod shell;
mod sidebar;
mod slash;
mod smooth_scroll;
mod sounds;
mod spelling;
mod stalls;
mod style;
mod text_edges;
mod theme;
mod threads;
mod threads_check;
mod tile_grid;
mod title_row;
mod video_info;
mod video_controls;
mod video_player;
mod video_setup;
mod view_raw;
mod voice;
mod who_reacted;
#[cfg(any(windows, feature = "activities"))]
mod site_stream;
#[cfg(any(windows, test))]
mod web_picture;
mod web_video;
mod widgets;
mod updates;
mod windows;

pub use app::{build_app, run};
pub(crate) use kc_app::rich;

/// Settles which media plugins are used and does a helper's work if this
/// process is one (see `kc_media::startup`). First thing in `main`.
#[cfg(windows)]
pub fn media_helper() -> bool {
    kc_media::startup::prepare();
    kc_media::startup::helper()
}

/// Tries a graphics card's decoder if this process was started for that.
#[cfg(target_os = "linux")]
pub fn decoder_trial() -> bool {
    kc_media::decoders::helper()
}
