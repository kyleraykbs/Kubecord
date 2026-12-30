//! Discord model types and the event reducer.
//!
//! The gateway emits raw dispatch payloads; this crate turns them into the
//! subset of Discord's object graph the client actually renders.

pub mod board;
pub mod calls;
pub mod channel;
pub mod guild;
pub mod last_seen;
pub mod member_list;
pub mod message;
pub mod moderation;
pub mod mosaic;
pub mod notify;
pub mod permissions;
pub mod privacy;
mod queries;
pub mod recent;
mod serde_util;
pub mod settings;
pub mod settings_proto;
pub mod state;
pub mod threads;
pub mod time;
pub mod user;

pub use calls::{Call, RingAction, StartCall};
pub use channel::{Channel, ChannelType, ForumTag, Overwrite};
pub use last_seen::{LastSeen, last_seen_words};
pub use threads::{PostFilter, PostOrder, ThreadPage};
pub use guild::{
    Emoji, Guild, Member, SoundboardSound, StageInstance, Sticker, StickerPack, Presence, Relationship, Role, StatusEmoji, StatusLine, VoiceState,
};
pub use member_list::{MemberList, MemberListItem};
pub use message::{
    Attachment, Embed, EmbedField, EmbedMedia, ActivityInstanceRef, Message, MessageApplication, MessageEdit, MessageReference, Poll, PollAnswer, PollCount, PollMedia, PollResults, Reaction, ReactionEmoji,
    SendState, StickerItem,
};
pub use queries::{ChannelSection, VoiceActivity};
pub use settings::{CustomStatus, GuildEntry, GuildFolder, GuildSettings, ReadState};
pub use state::{AboutLimit, CallStart, MessageBuffer, State, Store, StoreEvent, set_unload_distant};
pub use user::{Decoration, NameColors, NameStyle, PrimaryGuild, ServerTag, User};
