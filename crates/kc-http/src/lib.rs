//! Discord REST v9 client.

pub mod auth;
pub mod browser;
pub mod cdn;
pub mod chrome_order;
pub mod client;
pub mod commands;
pub mod cookies;
pub mod error;
mod favorites;
mod rate_limit;
pub mod threads;
pub mod updates;
pub mod search;

pub use client::{
    AuthClientInfo, AuthSession, AvatarEdit, Ban, CaptchaAnswer, ChannelEdit, FAVORITE_GIF_FORMAT_IMAGE,
    FAVORITE_GIF_FORMAT_VIDEO, Gif, GifCategory, ChannelMove, HttpClient, Invite, InviteChannel, MemberEdit,
    CommunityChange, NewPoll, Outgoing, RoleEdit, SearchPage, ServerProfileEdit, image_data_uri,
};
pub use commands::{
    Command, CommandApp, CommandChoice, CommandIndex, CommandOption, CommandScope,
    InteractionPlace,
};
pub use error::{ApiError, Error, Result};
pub use wreq::StatusCode;

pub const API_BASE: &str = "https://discord.com/api/v9";
