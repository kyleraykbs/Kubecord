//! Threads and forum posts, as the web client asks for them (its code of
//! 2026-12-02: paths, the order of the fields, and the `location` each
//! action names).

use kc_core::Snowflake;
use kc_state::Channel;
use wreq::Method;
use serde_json::{Map, Value, json};

use crate::client::percent_encode;
use crate::{HttpClient, Result};


/// Closed threads per page.
pub const PAGE: usize = 25;
/// First messages asked for at once.
pub const PREVIEWS: usize = 10;

/// Where a thread was started, joined or left.
pub mod location {
    /// The message box's plus button.
    pub const PLUS_BUTTON: &str = "Plus Button";
    pub const MESSAGE: &str = "Message";
    pub const FORUM_TOOLBAR: &str = "Forum Toolbar";
    pub const OVERFLOW: &str = "Toolbar Overflow";
    pub const CONTEXT_MENU: &str = "Context Menu";
}

/// A thread to start in a text or announcement channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewThread {
    pub name: String,
    /// The message it is about.
    pub from: Option<Snowflake>,
    pub private: bool,
    /// The channel is an announcement channel, with a kind of its own.
    pub announcement: bool,
    /// Minutes without messages until it closes.
    pub auto_archive_duration: u32,
}

impl NewThread {
    fn path(&self, channel: Snowflake) -> String {
        match self.from {
            Some(message) => format!("/channels/{channel}/messages/{message}/threads"),
            None => format!("/channels/{channel}/threads"),
        }
    }

    fn body(&self) -> Value {
        let kind = match (self.private, self.announcement) {
            (true, _) => 12,
            (false, true) => 10,
            (false, false) => 11,
        };
        json!({
            "name": self.name,
            "type": kind,
            "auto_archive_duration": self.auto_archive_duration,
            "location": if self.from.is_some() { location::MESSAGE } else { location::PLUS_BUTTON },
        })
    }
}

/// A post to make in a forum or media channel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewPost {
    pub name: String,
    pub auto_archive_duration: u32,
    pub tags: Vec<Snowflake>,
    pub content: String,
    /// As a message's (see [`crate::Outgoing::attachments`]).
    pub attachments: Vec<Value>,
}

impl NewPost {
    fn body(&self) -> Value {
        let mut message = Map::new();
        message.insert("content".into(), json!(self.content));
        message.insert("sticker_ids".into(), json!([]));
        if !self.attachments.is_empty() {
            message.insert("attachments".into(), json!(self.attachments));
        }
        json!({
            "name": self.name,
            "auto_archive_duration": self.auto_archive_duration,
            "applied_tags": self.tags,
            "message": message,
        })
    }
}

/// A change to a thread; what is `None` stays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadEdit {
    pub archived: Option<bool>,
    pub locked: Option<bool>,
    pub flags: Option<u64>,
}

impl ThreadEdit {
    fn body(self) -> Value {
        let mut body = Map::new();
        // The web client's order: `flags` first when pinning, `locked`
        // first when it locks.
        if let Some(flags) = self.flags {
            body.insert("flags".into(), json!(flags));
        }
        if let (Some(locked), true) = (self.locked, self.archived.is_some()) {
            body.insert("locked".into(), json!(locked));
        }
        if let Some(archived) = self.archived {
            body.insert("archived".into(), json!(archived));
        }
        if let Some(locked) = self.locked {
            body.entry("locked").or_insert(json!(locked));
        }
        Value::Object(body)
    }
}

fn tags_query(tags: &[Snowflake], all: bool) -> String {
    let mut query = String::new();
    if !tags.is_empty() {
        let list = tags.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        query.push_str(&format!("&tag={}", percent_encode(&list)));
    }
    query.push_str(if all { "&tag_setting=match_all" } else { "&tag_setting=match_some" });
    query
}

fn archived_path(channel: Snowflake, tags: &[Snowflake], all: bool, offset: usize) -> String {
    format!(
        "/channels/{channel}/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit={PAGE}{}&offset={offset}",
        tags_query(tags, all)
    )
}

fn search_path(channel: Snowflake, name: &str, tags: &[Snowflake], all: bool) -> String {
    format!("/channels/{channel}/threads/search?name={}{}", percent_encode(name), tags_query(tags, all))
}

fn member_path(thread: Snowflake, location: &str) -> String {
    format!("/channels/{thread}/thread-members/@me?location={}", percent_encode(location))
}

impl HttpClient {
    pub async fn start_thread(&self, channel: Snowflake, thread: &NewThread) -> Result<Value> {
        self.request_json(Method::POST, &thread.path(channel), Some(&thread.body())).await
    }

    pub async fn make_post(&self, forum: Snowflake, post: &NewPost) -> Result<Value> {
        self.request_json(Method::POST, &format!("/channels/{forum}/threads?use_nested_fields=true"), Some(&post.body())).await
    }

    /// A page of a channel's closed threads, newest activity first (for
    /// [`kc_state::Store::threads_answer`]).
    pub async fn archived_threads(&self, channel: Snowflake, tags: &[Snowflake], all: bool, offset: usize) -> Result<Value> {
        self.get_raw(&archived_path(channel, tags, all, offset)).await
    }

    /// Threads by name, open and closed.
    pub async fn search_threads(&self, channel: Snowflake, name: &str, tags: &[Snowflake], all: bool) -> Result<Value> {
        self.get_raw(&search_path(channel, name, tags, all)).await
    }

    /// The first messages of up to [`PREVIEWS`] posts.
    pub async fn first_messages(&self, forum: Snowflake, posts: &[Snowflake]) -> Result<Value> {
        self.request_json(Method::POST, &format!("/channels/{forum}/post-data"), Some(&json!({ "thread_ids": posts }))).await
    }

    pub async fn edit_thread(&self, thread: Snowflake, edit: ThreadEdit) -> Result<Channel> {
        let value = self.request_json(Method::PATCH, &format!("/channels/{thread}"), Some(&edit.body())).await?;
        Self::parse(value, wreq::StatusCode::OK)
    }

    pub async fn join_thread(&self, thread: Snowflake, location: &str) -> Result<()> {
        self.request_json(Method::POST, &member_path(thread, location), None).await.map(|_| ())
    }

    pub async fn leave_thread(&self, thread: Snowflake, location: &str) -> Result<()> {
        self.request_json(Method::DELETE, &member_path(thread, location), None).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_started_as_the_web_client_does() {
        let mut thread = NewThread { name: "plans".into(), auto_archive_duration: 4320, ..NewThread::default() };
        assert_eq!(thread.path(Snowflake(5)), "/channels/5/threads");
        assert_eq!(thread.body().to_string(), r#"{"name":"plans","type":11,"auto_archive_duration":4320,"location":"Plus Button"}"#);
        thread.private = true;
        assert_eq!(thread.body()["type"], 12);
        let about = NewThread { from: Some(Snowflake(7)), announcement: true, private: false, ..thread };
        assert_eq!(about.path(Snowflake(5)), "/channels/5/messages/7/threads");
        assert_eq!((&about.body()["type"], &about.body()["location"]), (&json!(10), &json!("Message")));
    }

    #[test]
    fn posts_nest_their_message() {
        let post = NewPost { name: "help".into(), auto_archive_duration: 1440, tags: vec![Snowflake(70)], content: "it broke".into(), attachments: vec![] };
        assert_eq!(
            post.body().to_string(),
            r#"{"name":"help","auto_archive_duration":1440,"applied_tags":["70"],"message":{"content":"it broke","sticker_ids":[]}}"#
        );
    }

    #[test]
    fn lists_are_asked_for_in_its_order() {
        assert_eq!(
            archived_path(Snowflake(5), &[], false, 25),
            "/channels/5/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag_setting=match_some&offset=25"
        );
        assert_eq!(
            archived_path(Snowflake(5), &[Snowflake(1), Snowflake(2)], true, 0),
            "/channels/5/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag=1%2C2&tag_setting=match_all&offset=0"
        );
        assert_eq!(search_path(Snowflake(5), "it broke", &[], false), "/channels/5/threads/search?name=it%20broke&tag_setting=match_some");
        assert_eq!(member_path(Snowflake(5), location::FORUM_TOOLBAR), "/channels/5/thread-members/@me?location=Forum%20Toolbar");
    }

    #[test]
    fn edits_name_only_what_changes() {
        let body = |edit: ThreadEdit| edit.body().to_string();
        assert_eq!(body(ThreadEdit { archived: Some(true), ..Default::default() }), r#"{"archived":true}"#);
        assert_eq!(body(ThreadEdit { locked: Some(true), archived: Some(false), ..Default::default() }), r#"{"locked":true,"archived":false}"#);
        assert_eq!(body(ThreadEdit { flags: Some(2), archived: Some(false), ..Default::default() }), r#"{"flags":2,"archived":false}"#);
    }
}
