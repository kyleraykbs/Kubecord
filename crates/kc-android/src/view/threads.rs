//! What the phone draws of threads, and of forums and media channels, whose
//! posts are threads.

use kc_app::rich;
use kc_app::session::Session;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, ChannelType, ForumTag, Message, PostFilter, PostOrder, State, permissions};
use serde::Serialize;

use super::parts::Emoji;
use super::{Names, Screen, Span, cover, is_shown, preview, spans, upload_limit};

/// A post's picture in a list, in dp each way.
const THUMBNAIL: i32 = 72;

/// How a thread is, and what the account may do with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadState {
    /// In a forum or media channel.
    pub post: bool,
    /// The channel or forum it is in.
    pub place: Option<String>,
    /// The account follows it.
    pub joined: bool,
    pub closed: bool,
    pub locked: bool,
    /// Kept at the top of its forum.
    pub pinned: bool,
    pub can_close: bool,
    pub can_open: bool,
    pub can_lock: bool,
    pub can_pin: bool,
}

/// None for a channel that is no thread.
pub fn thread(state: &State, channel: &Channel) -> Option<ThreadState> {
    if !channel.kind.is_thread() {
        return None;
    }
    let parent = channel.parent_id.and_then(|parent| state.channels.get(&parent));
    let post = parent.is_some_and(|parent| parent.kind.is_forum());
    let manages = state.can_manage_threads(channel.id);
    Some(ThreadState {
        post,
        place: parent.map(|parent| state.channel_title(parent)),
        joined: channel.member.is_some(),
        closed: channel.is_archived(),
        locked: channel.is_locked(),
        pinned: channel.flags & Channel::PINNED != 0,
        can_close: !channel.is_archived() && state.can_edit_thread(channel.id),
        can_open: state.can_reopen_thread(channel.id),
        can_lock: manages,
        can_pin: post && manages,
    })
}

/// Whether threads are started in a channel: it has a list of them.
pub fn has_threads(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildText | ChannelType::GuildAnnouncement)
}

/// The thread a message leads to: started from it (it has the message's
/// id), or told of by Discord's line about it.
pub(super) fn thread_of(state: &State, message: &Message) -> Option<String> {
    let id = match message.kind {
        Message::THREAD_CREATED => message.message_reference.as_ref()?.channel_id?,
        // The first message of a post has the post's id, and is in it.
        _ if message.id == message.channel_id => return None,
        _ => message.id,
    };
    state.channels.get(&id).filter(|channel| channel.kind.is_thread()).map(|channel| channel.id.to_string())
}

#[derive(Debug, Serialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub emoji: Option<Emoji>,
    /// Only for those who manage threads.
    pub moderated: bool,
}

impl Tag {
    fn of(tag: &ForumTag) -> Self {
        let text = tag.emoji_name.clone().unwrap_or_default();
        let url = tag.emoji_id.filter(|id| id.get() != 0).map(|id| cdn::emoji(id, false, 48));
        Self {
            id: tag.id.to_string(),
            name: tag.name.clone(),
            emoji: (url.is_some() || !text.is_empty()).then_some(Emoji { text, url }),
            moderated: tag.moderated,
        }
    }
}

/// A post of a forum or media channel, or a thread of another channel.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Post {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    pub color: Option<u32>,
    /// How its first message starts; none until it is known.
    pub text: Option<String>,
    /// A small picture of what the first message shows.
    pub picture: Option<String>,
    /// Its first message was not asked for yet.
    pub unknown: bool,
    /// The ids of its tags.
    pub tags: Vec<String>,
    pub messages: u32,
    /// When something was last said in it, and when it was made.
    pub millis: u64,
    pub created: u64,
    pub unread: bool,
    pub mentions: u32,
    pub pinned: bool,
    pub closed: bool,
    pub locked: bool,
}

/// A forum or media channel with its posts, or a text channel with its
/// threads.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forum {
    pub title: String,
    /// The channel's topic: a forum's guidelines.
    pub topic: Vec<Span>,
    /// Its posts are threads of their own; otherwise a channel with threads.
    pub posted: bool,
    pub tags: Vec<Tag>,
    /// `activity` or `creation`.
    pub order: &'static str,
    /// A post needs a tag.
    pub needs_tag: bool,
    /// The account may put the moderated tags on a post.
    pub manages: bool,
    /// The account may make a post, or start a thread.
    pub can_post: bool,
    /// The account may start a private thread.
    pub can_private: bool,
    pub can_attach: bool,
    /// The largest file a post can have, in bytes.
    pub upload_limit: u64,
    /// What a new post's text starts with.
    pub template: String,
    /// How many are open and fit the filter; `posts` may be fewer.
    pub open: usize,
    pub posts: Vec<Post>,
    /// The closed ones that were asked for.
    pub closed: Vec<Post>,
}

/// Which posts of a forum are drawn.
#[derive(Debug, Default)]
pub struct Wanted {
    /// None for the forum's own order.
    pub order: Option<PostOrder>,
    pub tags: Vec<Snowflake>,
    /// The first so many of the open ones.
    pub most: usize,
    /// The closed ones known from Discord's answers.
    pub closed: Vec<Snowflake>,
    /// What a search found, in place of all others.
    pub found: Option<Vec<Snowflake>>,
}

/// The forum's own way of listing, changed to what is wanted.
pub fn filter(forum: &Channel, order: Option<PostOrder>, tags: Vec<Snowflake>) -> PostFilter {
    let own = PostFilter::of(forum);
    PostFilter { order: order.unwrap_or(own.order), tags, ..own }
}

pub fn forum(session: &Session, id: Snowflake, wanted: Wanted, scale: f32) -> Option<Forum> {
    let screen = Screen::new(0, scale);
    session.store.read(|state| {
        let forum = state.channels.get(&id)?;
        let posted = forum.kind.is_forum();
        let filter = filter(forum, wanted.order, wanted.tags);
        let known = |ids: &[Snowflake]| -> Vec<&Channel> {
            ids.iter().filter_map(|id| state.channels.get(id)).filter(|post| post.parent_id == Some(id)).collect()
        };
        let (open, closed) = match &wanted.found {
            Some(found) => (known(found), Vec::new()),
            None => {
                let mut closed = known(&wanted.closed);
                closed.retain(|post| post.is_archived());
                // One closed just now goes where Discord will have it.
                closed.sort_by_key(|post| std::cmp::Reverse(active_at(post)));
                closed.dedup_by_key(|post| post.id);
                (state.open_threads(id, &filter), closed)
            }
        };
        let topic = forum.topic.as_deref().unwrap_or_default().trim();
        let names = Names { state, guild: forum.guild_id, mentions: &[] };
        let draw = |posts: &[&Channel]| posts.iter().map(|post| self::post(state, forum, post, screen)).collect();
        let shown = if wanted.found.is_some() { open.len() } else { open.len().min(wanted.most) };
        Some(Forum {
            title: state.channel_title(forum),
            topic: if topic.is_empty() { Vec::new() } else { spans(&rich::parse(topic), &names) },
            posted,
            tags: forum.available_tags.iter().map(Tag::of).collect(),
            order: match filter.order {
                PostOrder::Activity => "activity",
                PostOrder::Creation => "creation",
            },
            needs_tag: posted && forum.flags & Channel::REQUIRE_TAG != 0,
            manages: state.can_manage_threads(id),
            can_post: if posted { state.can_post(id) } else { state.can_start_thread(id) },
            can_private: state.can_start_private_thread(id),
            can_attach: state.can(id, permissions::ATTACH_FILES),
            upload_limit: upload_limit(session, state, forum),
            template: forum.template.clone().unwrap_or_default(),
            open: open.len(),
            posts: draw(&open[..shown]),
            closed: draw(&closed),
        })
    })
}

fn active_at(post: &Channel) -> Snowflake {
    post.last_message_id.map_or(post.id, |last| last.max(post.id))
}

fn post(state: &State, forum: &Channel, post: &Channel, screen: Screen) -> Post {
    let guild = forum.guild_id;
    let first = state.first_message(post.id);
    let message = first.flatten();
    let author = post.owner_id.and_then(|owner| state.users.get(&owner)).or_else(|| message.map(|message| &message.author));
    Post {
        id: post.id.to_string(),
        name: state.channel_title(post),
        author: author.map(|author| state.display_name(guild, author)),
        color: guild.zip(author).and_then(|(guild, author)| state.member_color(guild, author.id)),
        text: first.map(|message| match message {
            Some(message) => preview(message, &Names { state, guild, mentions: &message.mentions }),
            None => "The first message was deleted".to_owned(),
        }),
        picture: message.and_then(|message| picture(message, screen)),
        unknown: forum.kind.is_forum() && first.is_none(),
        tags: post.applied_tags.iter().map(ToString::to_string).collect(),
        messages: post.message_count.unwrap_or(0),
        millis: active_at(post).timestamp(),
        created: post.id.timestamp(),
        unread: state.unread(post.id),
        mentions: state.mention_count(post.id),
        pinned: post.flags & Channel::PINNED != 0,
        closed: post.is_archived(),
        locked: post.is_locked(),
    }
}

/// The first picture (or a video's still) of a message that is not hidden
/// as a spoiler, small.
fn picture(message: &Message, screen: Screen) -> Option<String> {
    let tile = kc_state::mosaic::Tile { x: 0, y: 0, width: THUMBNAIL, height: THUMBNAIL };
    if let Some(file) = message.attachments.iter().find(|file| is_shown(file) && !file.is_spoiler()) {
        let url = if file.proxy_url.is_empty() { &file.url } else { &file.proxy_url };
        let (width, height) = cover((file.width?, file.height?), tile, screen);
        return Some(if file.is_video() { cdn::video_poster(url, width, height) } else { cdn::resized(url, width, height) });
    }
    message.embeds.iter().find_map(|embed| {
        let media = embed.image.as_ref().or(embed.thumbnail.as_ref())?;
        let url = media.proxy_url.as_ref().or(media.url.as_ref())?;
        let (width, height) = cover((media.width?, media.height?), tile, screen);
        Some(cdn::resized(url, width, height))
    })
}
