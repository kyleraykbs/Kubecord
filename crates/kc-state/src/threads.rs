//! Threads, and the forums and media channels whose posts are threads.

use std::cmp::Reverse;

use kc_core::Snowflake;
use serde_json::Value;

use crate::permissions;
use crate::{Channel, Message, State, Store, StoreEvent};

/// The order of a forum's posts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostOrder {
    #[default]
    Activity,
    Creation,
}

/// What a forum shows of its posts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostFilter {
    pub order: PostOrder,
    /// Only posts with these tags; empty shows all.
    pub tags: Vec<Snowflake>,
    /// All of the tags, not any of them.
    pub all_tags: bool,
}

impl PostFilter {
    /// What a forum opens with.
    pub fn of(forum: &Channel) -> Self {
        Self {
            order: if forum.default_sort_order == Some(1) { PostOrder::Creation } else { PostOrder::Activity },
            tags: Vec::new(),
            all_tags: forum.default_tag_setting.as_deref() == Some("match_all"),
        }
    }

    fn takes(&self, post: &Channel) -> bool {
        let has = |tag: &Snowflake| post.applied_tags.contains(tag);
        self.tags.is_empty() || if self.all_tags { self.tags.iter().all(has) } else { self.tags.iter().any(has) }
    }
}

/// One answer of Discord's listing threads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadPage {
    /// The threads it told of, in its order.
    pub threads: Vec<Snowflake>,
    /// There are older ones.
    pub more: bool,
}

fn id_of(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

impl State {
    /// When a thread last had a message (or was made), as a sort key.
    fn active_at(thread: &Channel) -> Snowflake {
        thread.last_message_id.unwrap_or(thread.id).max(thread.id)
    }

    /// The open threads of a channel the account may see, or a forum's open
    /// posts: pinned ones first, then in the filter's order.
    pub fn open_threads(&self, parent: Snowflake, filter: &PostFilter) -> Vec<&Channel> {
        let mut threads: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| channel.kind.is_thread() && channel.parent_id == Some(parent))
            .filter(|thread| !thread.is_archived() && filter.takes(thread))
            .collect();
        self.sort_threads(&mut threads, filter.order);
        threads
    }

    fn sort_threads(&self, threads: &mut [&Channel], order: PostOrder) {
        threads.sort_by_key(|thread| {
            let at = match order {
                PostOrder::Activity => Self::active_at(thread),
                PostOrder::Creation => thread.id,
            };
            (thread.flags & Channel::PINNED == 0, Reverse(at), Reverse(thread.id))
        });
    }

    /// A forum's newest post is what makes it unread, as in the web client;
    /// the account's own is read once it is `made`.
    pub(crate) fn note_post(&mut self, post: Snowflake, made: bool) {
        let Some((parent, owner)) = self.channels.get(&post).and_then(|post| Some((post.parent_id?, post.owner_id))) else {
            return;
        };
        let own = made && owner.is_some() && owner == self.my_id();
        let Some(forum) = self.channels.get_mut(&parent).filter(|forum| forum.kind.is_forum()) else {
            return;
        };
        forum.last_message_id = forum.last_message_id.max(Some(post));
        if own {
            let read = self.read_states.entry(parent).or_default();
            read.last_message_id = read.last_message_id.max(Some(post));
        }
    }

    /// The first message of a thread, whose id is the thread's own, where it
    /// is known. `Some(None)`: it was deleted.
    pub fn first_message(&self, thread: Snowflake) -> Option<Option<&Message>> {
        self.messages
            .get(&thread)
            .and_then(|buffer| buffer.get(thread))
            .map(Some)
            .or_else(|| self.first_messages.get(&thread).map(|message| message.as_deref()))
    }

    /// Which of these posts have a first message that was not asked for yet.
    pub fn without_first_message(&self, posts: &[Snowflake]) -> Vec<Snowflake> {
        posts.iter().copied().filter(|post| self.first_message(*post).is_none()).collect()
    }

    /// Whether the account may start a thread in a channel (`from` a message
    /// or on its own), as the web client decides it.
    pub fn can_start_thread(&self, channel: Snowflake) -> bool {
        use crate::ChannelType::{GuildAnnouncement, GuildText};
        let kind = self.channels.get(&channel).map(|channel| channel.kind);
        matches!(kind, Some(GuildText | GuildAnnouncement))
            && self.has_all(channel, permissions::VIEW_CHANNEL | permissions::CREATE_PUBLIC_THREADS)
    }

    pub fn can_start_private_thread(&self, channel: Snowflake) -> bool {
        self.channels.get(&channel).is_some_and(|channel| channel.kind == crate::ChannelType::GuildText)
            && self.has_all(channel, permissions::VIEW_CHANNEL | permissions::CREATE_PRIVATE_THREADS)
    }

    /// Posts need the right to send messages in the forum, not the one to
    /// make threads.
    pub fn can_post(&self, forum: Snowflake) -> bool {
        self.channels.get(&forum).is_some_and(|channel| channel.kind.is_forum())
            && self.has_all(forum, permissions::VIEW_CHANNEL | permissions::SEND_MESSAGES)
    }

    fn has_all(&self, channel: Snowflake, needed: u64) -> bool {
        self.permissions_in(channel) & needed == needed
    }

    pub fn can_manage_threads(&self, channel: Snowflake) -> bool {
        self.has_all(channel, permissions::MANAGE_THREADS)
    }

    /// Whether the account may close a thread or change its name: its own,
    /// or any with Manage Threads. A locked one only with Manage Threads.
    pub fn can_edit_thread(&self, thread: Snowflake) -> bool {
        let Some(channel) = self.channels.get(&thread).filter(|channel| channel.kind.is_thread()) else {
            return false;
        };
        self.can_manage_threads(thread) || (!channel.is_locked() && channel.owner_id.is_some() && channel.owner_id == self.my_id())
    }

    /// Whether the account may open a closed thread again: anyone who can
    /// write in it, unless it is locked.
    pub fn can_reopen_thread(&self, thread: Snowflake) -> bool {
        self.channels.get(&thread).is_some_and(|channel| {
            channel.kind.is_thread() && channel.is_archived() && (!channel.is_locked() && self.can_send(thread) || self.can_manage_threads(thread))
        })
    }

    /// Takes in a list of threads Discord answered with (`threads`,
    /// `members`: the account's own membership, `first_messages`).
    pub(crate) fn threads_answer(&mut self, guild_id: Snowflake, answer: &Value, events: &mut Vec<StoreEvent>) -> ThreadPage {
        let mut page = ThreadPage { threads: Vec::new(), more: answer["has_more"].as_bool() == Some(true) };
        for thread in answer["threads"].as_array().into_iter().flatten() {
            let Some(id) = id_of(&thread["id"]) else { continue };
            if let Some(owner) = thread.get("owner").filter(|owner| owner.is_object()) {
                self.upsert_member(guild_id, owner);
            }
            let mut thread = thread.clone();
            thread["guild_id"] = Value::from(guild_id.to_string());
            self.channel_upsert(&thread, events);
            if self.channels.contains_key(&id) {
                page.threads.push(id);
            }
        }
        self.own_memberships(&answer["members"]);
        for message in answer["first_messages"].as_array().into_iter().flatten() {
            if let Some(thread) = id_of(&message["channel_id"]) {
                self.first_message_told(thread, Some(message));
            }
        }
        page
    }

    /// The account's own membership of threads, told beside them.
    pub(crate) fn own_memberships(&mut self, members: &Value) {
        let me = self.my_id();
        for member in members.as_array().into_iter().flatten() {
            let ours = member["user_id"].as_str().is_none_or(|user| user.parse().ok() == me);
            if ours && let Some(thread) = id_of(&member["id"]).and_then(|id| self.channels.get_mut(&id)) {
                thread.member = Some(member.clone());
            }
        }
    }

    /// Who joined or left a thread (`THREAD_MEMBERS_UPDATE`).
    pub(crate) fn thread_members_update(&mut self, data: &Value, events: &mut Vec<StoreEvent>) {
        let me = self.my_id();
        let Some(thread) = id_of(&data["id"]).and_then(|id| self.channels.get_mut(&id)) else {
            return;
        };
        if let Some(count) = data["member_count"].as_u64() {
            thread.member_count = Some(count as u32);
        }
        if me.is_some() && data["removed_member_ids"].as_array().into_iter().flatten().any(|user| id_of(user) == me) {
            thread.member = None;
        }
        if let Some(member) =
            data["added_members"].as_array().into_iter().flatten().find(|member| me.is_some() && id_of(&member["user_id"]) == me)
        {
            thread.member = Some(member.clone());
        }
        events.push(StoreEvent::ChannelUpdated(thread.id));
    }

    /// The account's own membership changed (`THREAD_MEMBER_UPDATE`).
    pub(crate) fn thread_member_update(&mut self, data: &Value, events: &mut Vec<StoreEvent>) {
        if let Some(thread) = id_of(&data["id"]).and_then(|id| self.channels.get_mut(&id)) {
            thread.member = Some(data.clone());
            events.push(StoreEvent::ChannelUpdated(thread.id));
        }
    }

    pub(crate) fn first_message_told(&mut self, thread: Snowflake, message: Option<&Value>) {
        let message = message.filter(|message| message.is_object()).and_then(|message| Message::read(message).ok());
        if let Some(message) = &message {
            self.upsert_user(message.author.clone());
        }
        self.first_messages.insert(thread, message.map(Box::new));
    }

    /// Keeps a post's first message as it is now: it was edited or deleted.
    /// Its forum is told as changed, as when it was asked for.
    pub(crate) fn first_message_changed(&mut self, channel: Snowflake, id: Snowflake, data: Option<&Value>, events: &mut Vec<StoreEvent>) {
        if channel != id {
            return;
        }
        let Some(kept) = self.first_messages.get_mut(&channel) else { return };
        match data {
            None => *kept = None,
            Some(data) => {
                if let (Some(message), Some(content)) = (kept, data["content"].as_str()) {
                    content.clone_into(&mut message.content);
                }
            }
        }
        if let Some(forum) = self.channels.get(&channel).and_then(|post| post.parent_id) {
            events.push(StoreEvent::ChannelUpdated(forum));
        }
    }
}

impl Store {
    /// Takes in an answer listing threads of a server's channel.
    pub fn threads_answer(&self, guild_id: Snowflake, answer: &Value) -> ThreadPage {
        self.change(|state| {
            let mut events = Vec::new();
            let page = state.threads_answer(guild_id, answer, &mut events);
            // One for all: a page is up to 25 threads.
            (page, vec![StoreEvent::GuildChannelsLoaded(guild_id)])
        })
    }

    /// Takes in the first messages of a forum's posts, asked for by id: one
    /// that is not in the answer has none any more.
    pub fn first_messages_answer(&self, forum: Snowflake, asked: &[Snowflake], answer: &Value) {
        self.change(|state| {
            for post in asked {
                state.first_message_told(*post, answer["threads"][post.to_string()].get("first_message"));
            }
            ((), vec![StoreEvent::ChannelUpdated(forum)])
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> Store {
        let store = Store::new();
        store.apply("READY", &json!({"user": {"id": "1", "username": "me"}, "guilds": [{"id": "5", "name": "g", "owner_id": "9",
            "roles": [{"id": "5", "name": "@everyone", "permissions": "68719479808", "position": 0}],
            "channels": [
                {"id": "10", "type": 15, "name": "help", "default_sort_order": 1, "default_tag_setting": "match_all",
                 "available_tags": [{"id": "70", "name": "bug"}, {"id": "71", "name": "idea", "moderated": true}]},
                {"id": "11", "type": 0, "name": "general"}]}]}));
        store
    }

    fn post(id: u64, tags: &[&str], more: Value) -> Value {
        let mut post = json!({"id": id.to_string(), "type": 11, "guild_id": "5", "parent_id": "10", "name": format!("post {id}"),
            "owner_id": "1", "applied_tags": tags, "thread_metadata": {"archived": false, "locked": false}});
        post.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        post
    }

    fn ids(store: &Store, filter: &PostFilter) -> Vec<u64> {
        store.read(|state| state.open_threads(Snowflake(10), filter).iter().map(|post| post.id.get()).collect())
    }

    #[test]
    fn posts_come_pinned_first_then_as_asked() {
        let store = store();
        store.apply("THREAD_CREATE", &post(100, &["70"], json!({"last_message_id": "900"})));
        store.apply("THREAD_CREATE", &post(200, &["70", "71"], json!({"last_message_id": "300"})));
        store.apply("THREAD_CREATE", &post(50, &[], json!({"flags": 2})));
        store.apply("THREAD_CREATE", &post(400, &[], json!({"thread_metadata": {"archived": true}})));
        assert_eq!(ids(&store, &PostFilter::default()), [50, 100, 200]);
        let opens = store.read(|state| PostFilter::of(&state.channels[&Snowflake(10)]));
        assert_eq!((opens.order, opens.all_tags), (PostOrder::Creation, true));
        assert_eq!(ids(&store, &opens), [50, 200, 100]);
        let both = PostFilter { tags: vec![Snowflake(70), Snowflake(71)], ..opens };
        assert_eq!(ids(&store, &both), [200]);
        assert_eq!(ids(&store, &PostFilter { all_tags: false, ..both }), [200, 100]);
    }

    #[test]
    fn a_page_of_closed_posts_is_taken_in() {
        let store = store();
        let page = store.threads_answer(Snowflake(5), &json!({"has_more": true,
            "threads": [post(100, &[], json!({"guild_id": null, "thread_metadata": {"archived": true}, "message_count": 3}))],
            "members": [{"id": "100", "user_id": "1"}],
            "first_messages": [{"id": "100", "channel_id": "100", "content": "it broke", "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-01T00:00:00+00:00"}]}));
        assert_eq!(page, ThreadPage { threads: vec![Snowflake(100)], more: true });
        assert!(ids(&store, &PostFilter::default()).is_empty(), "closed ones are apart");
        store.read(|state| {
            let post = &state.channels[&Snowflake(100)];
            assert!(post.is_archived() && post.member.is_some() && post.guild_id == Some(Snowflake(5)));
            assert_eq!(state.first_message(Snowflake(100)).unwrap().unwrap().content, "it broke");
        });
        store.apply("MESSAGE_CREATE", &json!({"id": "500", "channel_id": "100", "content": "me too", "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-01T00:00:00+00:00"}));
        store.apply("MESSAGE_UPDATE", &json!({"id": "100", "channel_id": "100", "content": "it works"}));
        store.read(|state| {
            assert_eq!(state.channels[&Snowflake(100)].message_count, Some(4));
            assert_eq!(state.first_message(Snowflake(100)).unwrap().unwrap().content, "it works");
        });
        let mut events = store.subscribe();
        store.apply("MESSAGE_DELETE", &json!({"id": "100", "channel_id": "100"}));
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event, StoreEvent::ChannelUpdated(Snowflake(10)))));
        assert!(store.read(|state| matches!(state.first_message(Snowflake(100)), Some(None))));
    }

    #[test]
    fn a_first_message_not_answered_is_gone() {
        let store = store();
        let posts = [Snowflake(100), Snowflake(200)];
        assert_eq!(store.read(|state| state.without_first_message(&posts)), posts);
        store.first_messages_answer(Snowflake(10), &posts, &json!({"threads": {"200": {"first_message": {"id": "200", "channel_id": "200",
            "content": "hi", "author": {"id": "2", "username": "ada"}, "timestamp": "2026-12-01T00:00:00+00:00"}}}}));
        store.read(|state| {
            assert!(state.without_first_message(&posts).is_empty(), "not asked for again");
            assert!(matches!(state.first_message(Snowflake(100)), Some(None)));
        });
    }

    #[test]
    fn a_closed_thread_comes_with_its_message() {
        let store = store();
        let page = |archived: bool| vec![Message::read(&json!({"id": "300", "channel_id": "11", "content": "plans", "author": {"id": "2", "username": "ada"},
            "timestamp": "2026-12-01T00:00:00+00:00", "thread": {"id": "300", "type": 11, "parent_id": "11", "name": "plans",
                "thread_metadata": {"archived": archived}}})).unwrap()];
        store.load_history(Snowflake(11), page(true));
        store.read(|state| {
            let thread = &state.channels[&Snowflake(300)];
            assert!(thread.is_archived() && thread.guild_id == Some(Snowflake(5)));
            assert!(state.messages[&Snowflake(11)].get(Snowflake(300)).unwrap().thread.is_none(), "kept once");
        });
        // An older page does not undo what the gateway said since.
        store.load_history(Snowflake(11), page(false));
        assert!(store.read(|state| state.channels[&Snowflake(300)].is_archived()));
    }

    #[test]
    fn joining_leaving_and_closing_are_followed() {
        let store = store();
        store.apply("THREAD_CREATE", &post(100, &[], json!({})));
        let listed = |store: &Store| store.read(|state| state.channel_tree_with_hidden(Snowflake(5), false).iter().flat_map(|section| section.channels.iter().map(|channel| channel.id.get()).collect::<Vec<_>>()).any(|id| id == 100));
        assert!(!listed(&store), "not joined");
        store.apply("THREAD_MEMBERS_UPDATE", &json!({"id": "100", "guild_id": "5", "member_count": 2, "added_members": [{"id": "100", "user_id": "1"}]}));
        assert!(listed(&store));
        store.apply("THREAD_MEMBERS_UPDATE", &json!({"id": "100", "guild_id": "5", "member_count": 1, "removed_member_ids": ["1"]}));
        assert!(!listed(&store));
        store.apply("THREAD_MEMBER_UPDATE", &json!({"id": "100", "guild_id": "5", "user_id": "1"}));
        assert!(listed(&store));
        // Closed while away: the sync does not name it.
        store.apply("THREAD_LIST_SYNC", &json!({"guild_id": "5", "channel_ids": ["11"], "threads": []}));
        assert!(listed(&store), "another channel's");
        store.apply("THREAD_LIST_SYNC", &json!({"guild_id": "5", "threads": []}));
        assert!(!listed(&store));
    }

    #[test]
    fn who_may_do_what() {
        let store = store();
        store.apply("THREAD_CREATE", &post(100, &[], json!({})));
        store.apply("THREAD_CREATE", &post(200, &[], json!({"owner_id": "2"})));
        store.read(|state| {
            assert!(state.can_post(Snowflake(10)) && !state.can_post(Snowflake(11)));
            assert!(!state.can_start_thread(Snowflake(10)), "a forum has posts");
            assert!(!state.can_manage_threads(Snowflake(100)));
            assert!(state.can_edit_thread(Snowflake(100)) && !state.can_edit_thread(Snowflake(200)));
        });
        store.apply("THREAD_UPDATE", &post(100, &[], json!({"thread_metadata": {"archived": true, "locked": true}})));
        assert!(store.read(|state| !state.can_edit_thread(Snowflake(100)) && !state.can_reopen_thread(Snowflake(100))));
    }

    #[test]
    fn the_open_thread_is_listed_though_not_followed() {
        let mut state = State::default();
        let everything = u64::MAX.to_string();
        state.apply("READY", &json!({"user": {"id": "9", "username": "me"}, "guilds": [{"id": "1", "name": "g", "owner_id": "9",
            "roles": [{"id": "1", "name": "@everyone", "permissions": everything, "position": 0}],
            "channels": [{"id": "10", "type": 0, "name": "general"}, {"id": "20", "type": 0, "name": "other"}],
            "threads": [{"id": "11", "type": 11, "name": "a", "parent_id": "10", "member": {}},
                        {"id": "12", "type": 11, "name": "b", "parent_id": "10", "thread_metadata": {"archived": true}}]}]}));
        let listed = |open: &[Snowflake]| -> Vec<u64> {
            state.channel_list(Snowflake(1), open).iter().flat_map(|section| &section.channels).map(|channel| channel.id.0).collect()
        };
        assert_eq!(listed(&[]), [10, 11, 20]);
        assert_eq!(listed(&[Snowflake(12)]), [10, 12, 11, 20]);
        assert_eq!(listed(&[Snowflake(11)]), [10, 11, 20], "not twice");
    }

    #[test]
    fn a_new_post_makes_its_forum_unread() {
        let store = store();
        store.mark_read(Snowflake(10), Snowflake(50));
        store.apply("THREAD_CREATE", &json!({"id": "300", "guild_id": "5", "parent_id": "10", "type": 11, "name": "x", "owner_id": "9"}));
        assert!(store.read(|state| state.unread(Snowflake(10))));
        store.mark_read(Snowflake(10), Snowflake(300));
        store.apply("THREAD_CREATE", &json!({"id": "301", "guild_id": "5", "parent_id": "10", "type": 11, "name": "y", "owner_id": "1"}));
        assert!(!store.read(|state| state.unread(Snowflake(10))), "one's own");
        store.apply("THREAD_CREATE", &json!({"id": "302", "guild_id": "5", "parent_id": "11", "type": 11, "name": "z", "owner_id": "9"}));
        assert_eq!(store.read(|state| state.last_message_id(Snowflake(11))), None, "a text channel has messages for that");
    }
}
