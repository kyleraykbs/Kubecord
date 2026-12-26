//! Starting, listing and closing threads and forum posts: Discord is asked,
//! and the store told what it answered.

use kc_core::Snowflake;
use kc_http::threads::{NewPost, NewThread, PREVIEWS, ThreadEdit};
use kc_http::{HttpClient, Outgoing};
use kc_state::{Channel, PostFilter, Store, ThreadPage};
use serde_json::Value;

/// The longest name Discord takes.
pub const NAME_LIMIT: usize = 100;

/// The name a thread about a message starts with: its first line up to 40
/// characters, cut between words, as the web client suggests.
pub fn suggested_name(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim_start_matches([' ', '#', '-']);
    if line.chars().count() <= 40 {
        return line.trim_end().to_owned();
    }
    let cut: String = line.chars().take(41).collect();
    let end = cut.rfind(char::is_whitespace).filter(|end| *end > 0);
    match end {
        Some(end) => cut[..end].trim_end().to_owned(),
        None => format!("{}...", line.chars().take(40).collect::<String>()),
    }
}

/// What went wrong, as shown.
pub fn failure(error: &kc_http::Error, post: bool) -> String {
    let what = if post { "posts" } else { "threads" };
    match error {
        kc_http::Error::Api { code: Some(160_006), .. } => {
            format!("There are too many open {what} here. Close some first.")
        }
        kc_http::Error::Api { code: Some(160_007), .. } => "There are too many open announcement threads here.".to_owned(),
        kc_http::Error::Api { code: Some(160_004), .. } => "This message already has a thread.".to_owned(),
        kc_http::Error::Api { code: Some(20_016), retry_after: Some(wait), .. } => {
            format!("Slowmode is on: wait {} seconds before making another.", wait.ceil())
        }
        kc_http::Error::Api { code: Some(200_000 | 200_001), .. } => "The server's AutoMod blocked this.".to_owned(),
        kc_http::Error::Request(_) => "Discord could not be reached. Check your connection.".to_owned(),
        error => error.describe(),
    }
}

fn parent_of(store: &Store, channel: Snowflake) -> Option<(Snowflake, Channel)> {
    store.read(|state| {
        let channel = state.channels.get(&channel)?;
        Some((channel.guild_id?, channel.clone()))
    })
}

fn made(store: &Store, guild: Snowflake, mut answer: Value) -> Option<Snowflake> {
    let id = answer["id"].as_str()?.parse().ok()?;
    if answer["guild_id"].is_null() {
        answer["guild_id"] = Value::from(guild.to_string());
    }
    store.apply("THREAD_CREATE", &answer);
    Some(id)
}

fn unknown() -> kc_http::Error {
    kc_http::Error::Api {
        status: kc_http::StatusCode::NOT_FOUND,
        code: None,
        message: "the channel is not there any more".to_owned(),
        retry_after: None,
    }
}

/// Starts a thread and writes its first message, if any. The thread is made
/// even when its message cannot be sent: that error comes beside it.
pub async fn start(
    http: &HttpClient,
    store: &Store,
    channel: Snowflake,
    from: Option<Snowflake>,
    name: &str,
    private: bool,
    message: &str,
) -> kc_http::Result<(Snowflake, Option<kc_http::Error>)> {
    let (guild, parent) = parent_of(store, channel).ok_or_else(unknown)?;
    let thread = NewThread {
        name: name.trim().to_owned(),
        from,
        private,
        announcement: parent.kind == kc_state::ChannelType::GuildAnnouncement,
        auto_archive_duration: parent.new_thread_duration(),
    };
    let id = made(store, guild, http.start_thread(channel, &thread).await?).ok_or_else(unknown)?;
    let mut failed = None;
    if !message.trim().is_empty() {
        let first = Outgoing { content: message.trim().to_owned(), location: "thread_creation", guild_id: Some(guild), ..Outgoing::default() };
        failed = http.send(id, &first).await.err();
    }
    Ok((id, failed))
}

/// Makes a post. `files`: name and contents.
pub async fn post(
    http: &HttpClient,
    store: &Store,
    forum: Snowflake,
    name: &str,
    content: &str,
    tags: Vec<Snowflake>,
    files: Vec<(String, Vec<u8>)>,
) -> kc_http::Result<Snowflake> {
    let (guild, parent) = parent_of(store, forum).ok_or_else(unknown)?;
    let mut attachments = Vec::with_capacity(files.len());
    for (index, (file, bytes)) in files.into_iter().enumerate() {
        let mut handle = http.upload_attachment(forum, &file, bytes).await?;
        attachments.push(serde_json::json!({
            "id": index.to_string(),
            "filename": file,
            "uploaded_filename": handle["upload_filename"].take(),
        }));
    }
    let post = NewPost {
        name: name.trim().to_owned(),
        auto_archive_duration: parent.new_thread_duration(),
        tags,
        content: content.trim().to_owned(),
        attachments,
    };
    made(store, guild, http.make_post(forum, &post).await?).ok_or_else(unknown)
}

/// A page of closed threads or posts, from the `offset`th on.
pub async fn closed(http: &HttpClient, store: &Store, channel: Snowflake, filter: &PostFilter, offset: usize) -> kc_http::Result<ThreadPage> {
    let (guild, _) = parent_of(store, channel).ok_or_else(unknown)?;
    let answer = http.archived_threads(channel, &filter.tags, filter.all_tags, offset).await?;
    Ok(store.threads_answer(guild, &answer))
}

/// Threads or posts by name, open and closed.
pub async fn search(http: &HttpClient, store: &Store, channel: Snowflake, name: &str, filter: &PostFilter) -> kc_http::Result<ThreadPage> {
    let (guild, _) = parent_of(store, channel).ok_or_else(unknown)?;
    let answer = http.search_threads(channel, name, &filter.tags, filter.all_tags).await?;
    Ok(store.threads_answer(guild, &answer))
}

/// Asks for the first messages of posts that are not known yet.
pub async fn previews(http: &HttpClient, store: &Store, forum: Snowflake, posts: &[Snowflake]) -> kc_http::Result<()> {
    for some in store.read(|state| state.without_first_message(posts)).chunks(PREVIEWS) {
        let answer = http.first_messages(forum, some).await?;
        store.first_messages_answer(forum, some, &answer);
    }
    Ok(())
}

async fn edit(http: &HttpClient, store: &Store, thread: Snowflake, edit: ThreadEdit) -> kc_http::Result<()> {
    let answer = http.edit_thread(thread, edit).await?;
    if let Ok(channel) = serde_json::to_value(answer) {
        store.apply("THREAD_UPDATE", &channel);
    }
    Ok(())
}

pub async fn set_closed(http: &HttpClient, store: &Store, thread: Snowflake, closed: bool) -> kc_http::Result<()> {
    edit(http, store, thread, ThreadEdit { archived: Some(closed), ..ThreadEdit::default() }).await
}

/// Locks or unlocks a thread. A closed one is opened for it and closed
/// again, as the web client does: Discord does not change closed ones.
pub async fn set_locked(http: &HttpClient, store: &Store, thread: Snowflake, locked: bool) -> kc_http::Result<()> {
    let was_closed = store.read(|state| state.channels.get(&thread).is_some_and(Channel::is_archived));
    if was_closed {
        let open = ThreadEdit { archived: Some(false), locked: (!locked).then_some(false), flags: None };
        edit(http, store, thread, open).await?;
    }
    edit(http, store, thread, ThreadEdit { locked: Some(locked), archived: Some(was_closed), flags: None }).await
}

/// Keeps a post at the top of its forum, or no longer.
pub async fn set_pinned(http: &HttpClient, store: &Store, post: Snowflake, pinned: bool) -> kc_http::Result<()> {
    let (flags, closed) = store
        .read(|state| state.channels.get(&post).map(|channel| (channel.flags, channel.is_archived())))
        .ok_or_else(unknown)?;
    let flags = if pinned { flags | Channel::PINNED } else { flags & !Channel::PINNED };
    edit(http, store, post, ThreadEdit { flags: Some(flags), archived: (pinned && closed).then_some(false), locked: None }).await
}

/// Follows a thread (it shows in the channel list, and notifies), or stops.
pub async fn set_joined(http: &HttpClient, thread: Snowflake, joined: bool, location: &str) -> kc_http::Result<()> {
    if joined { http.join_thread(thread, location).await } else { http.leave_thread(thread, location).await }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_first_line() {
        assert_eq!(suggested_name("## Plans for friday\nmore"), "Plans for friday");
        assert_eq!(suggested_name("one two three four five six seven eight nine ten"), "one two three four five six seven eight");
        assert_eq!(suggested_name(&"a".repeat(50)), format!("{}...", "a".repeat(40)));
        assert_eq!(suggested_name("ééé"), "ééé");
        assert_eq!(suggested_name(""), "");
    }
}
