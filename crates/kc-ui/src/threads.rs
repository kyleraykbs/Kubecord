//! Threads and forum posts: a forum's page of posts, the list of a channel's
//! threads, and what can be done with one. Starting them is in `new_thread`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::threads;
use kc_core::Snowflake;
use kc_http::threads::location;
use kc_http::{HttpClient, cdn};
use kc_state::{Channel, ForumTag, Message, PostFilter, PostOrder, State, StatusEmoji, Store, permissions};

use crate::menu::menu_item;
use crate::rich;
use crate::session::AccountId;
use crate::shell::AppState;
use crate::widgets::{clear_box, first_icon, icon_button, label, paragraph, snippet};

/// Posts are drawn this many at a time, as many as one request for their
/// first messages takes.
const STEP: usize = 10;
/// How long a frame may spend making rows (at 60 Hz).
const ROWS_BUDGET: Duration = Duration::from_millis(4);

/// How long the search waits for the next letter, as the web client's does.
const SEARCH_DELAY: u32 = 350;

/// Changes to the list are drawn this long after the first of them: in a
/// busy server they come in bursts, and a list must not jump with each.
const REDRAW_DELAY: Duration = Duration::from_millis(400);

thread_local! {
    /// The page of the forum opened last. It stays as it was left, for
    /// coming back from a post.
    static PAGE: RefCell<Option<Rc<ThreadList>>> = const { RefCell::new(None) };
    /// The open dialog with a channel's threads.
    static DIALOG: RefCell<Weak<ThreadList>> = const { RefCell::new(Weak::new()) };
    static REDRAW_QUEUED: Cell<bool> = const { Cell::new(false) };
    static NEXT_EPOCH: Cell<u64> = const { Cell::new(1) };
}

/// What one row shows; it is made anew only when this changed.
#[derive(Clone, PartialEq)]
struct Card {
    id: Snowflake,
    title: String,
    /// Name and avatar of who started it.
    author: Option<(String, String)>,
    text: String,
    picture: Option<String>,
    tags: Vec<ForumTag>,
    replies: u32,
    when: String,
    unread: bool,
    mentions: u32,
    pinned: bool,
    closed: bool,
    locked: bool,
    private: bool,
}

pub(crate) struct ThreadList {
    account: AccountId,
    parent: Snowflake,
    forum: bool,
    root: gtk::Box,
    scroll: gtk::ScrolledWindow,
    cards: gtk::Box,
    closed_heading: gtk::Label,
    /// Below the rows: loading, an error with Retry, or that there are none.
    foot: gtk::Box,
    tags: adw::WrapBox,
    new_button: gtk::Button,
    guidelines: gtk::Expander,
    guidelines_shown: RefCell<String>,
    filter: RefCell<PostFilter>,
    query: RefCell<String>,
    /// What the search found, while there is one.
    found: RefCell<Option<Vec<Snowflake>>>,
    /// Those shown as open: one closed meanwhile moves down, not away.
    seen_open: RefCell<HashSet<Snowflake>>,
    closed: RefCell<Vec<Snowflake>>,
    /// Discord has more closed ones.
    more: Cell<bool>,
    loading: Cell<bool>,
    failed: RefCell<Option<String>>,
    limit: Cell<usize>,
    total: Cell<usize>,
    /// Changes with every new question, so that late answers are dropped.
    epoch: Cell<u64>,
    /// Posts whose first message was asked for.
    asked: RefCell<HashSet<Snowflake>>,
    built: RefCell<HashMap<Snowflake, (Card, gtk::Widget)>>,
    /// Rows are still to be made, in the next frames.
    unfinished: Cell<bool>,
    /// In place of the rows until they fill the view.
    loader: gtk::Widget,
    /// The tags drawn as filters.
    tags_shown: RefCell<Vec<ForumTag>>,
    dialog: glib::WeakRef<adw::Dialog>,
}

impl ThreadList {
    fn new_epoch(&self) -> u64 {
        let epoch = NEXT_EPOCH.get();
        NEXT_EPOCH.set(epoch + 1);
        self.epoch.set(epoch);
        epoch
    }

    /// Starts over with other questions: nothing asked before counts.
    fn start_over(&self) {
        self.new_epoch();
        self.closed.borrow_mut().clear();
        self.seen_open.borrow_mut().clear();
        self.more.set(true);
        self.loading.set(false);
        *self.failed.borrow_mut() = None;
        self.limit.set(STEP);
        self.scroll.vadjustment().set_value(0.0);
    }
}

/// The lists that exist, shown or not.
fn lists() -> Vec<Rc<ThreadList>> {
    let page = PAGE.with_borrow(Clone::clone);
    page.into_iter().chain(DIALOG.with_borrow(Weak::upgrade)).collect()
}

fn list_of(epoch: u64) -> Option<Rc<ThreadList>> {
    lists().into_iter().find(|list| list.epoch.get() == epoch)
}

/// The start of a message as plain text, for one or two lines.
fn message_start(state: &State, guild: Option<Snowflake>, message: &Message) -> String {
    let resolver = crate::content::StateResolver { state, guild };
    let text = snippet(&rich::to_plain(&rich::parse(&message.content), &resolver, false), 240);
    if !text.is_empty() {
        return text;
    }
    match message.attachments.len() {
        0 => String::new(),
        1 => message.attachments[0].filename.clone(),
        count => format!("{count} files"),
    }
}

fn card(state: &State, thread: &Channel, forum: bool, now: i64) -> Card {
    let first = if forum { state.first_message(thread.id) } else { None };
    let message = first.flatten();
    let author = message
        .map(|message| &message.author)
        .or_else(|| thread.owner_id.and_then(|owner| state.users.get(&owner)))
        .map(|user| {
            let avatar = cdn::user_avatar(user.id, user.avatar.as_deref(), 32);
            (state.display_name(thread.guild_id, user), avatar)
        });
    let last = thread.last_message_id.unwrap_or(thread.id).max(thread.id);
    let last = i64::try_from(last.timestamp() / 1000).unwrap_or(now);
    let parent = thread.parent_id.and_then(|parent| state.channels.get(&parent));
    Card {
        id: thread.id,
        title: thread.display_name(),
        author,
        text: match first {
            Some(None) => "The first message was deleted.".to_owned(),
            _ => message.map(|message| message_start(state, thread.guild_id, message)).unwrap_or_default(),
        },
        picture: message
            .and_then(|message| message.attachments.iter().find(|file| file.is_image()))
            .map(|file| cdn::resized(&file.proxy_url, 160, 160)),
        tags: parent
            .map(|parent| parent.available_tags.iter().filter(|tag| thread.applied_tags.contains(&tag.id)).cloned().collect())
            .unwrap_or_default(),
        replies: thread.message_count.unwrap_or(0),
        when: crate::content::relative_time(last.min(now)),
        unread: state.unread(thread.id),
        mentions: state.mention_count(thread.id),
        pinned: thread.flags & Channel::PINNED != 0,
        closed: thread.is_archived(),
        locked: thread.is_locked(),
        private: thread.kind == kc_state::ChannelType::PrivateThread,
    }
}

/// The emoji of a tag as an emoji to draw.
fn tag_emoji(tag: &ForumTag) -> Option<StatusEmoji> {
    match (tag.emoji_id, &tag.emoji_name) {
        (Some(id), name) => Some(StatusEmoji::Custom { id, name: name.clone().unwrap_or_default(), animated: false }),
        (None, Some(name)) if !name.is_empty() => Some(StatusEmoji::Unicode(name.clone())),
        _ => None,
    }
}

fn small_icon(name: &str, tooltip: &str) -> gtk::Image {
    let icon = gtk::Image::from_icon_name(name);
    icon.set_pixel_size(14);
    icon.set_tooltip_text(Some(tooltip));
    icon.add_css_class("dim-label");
    icon
}

/// "1 message", "12 messages".
fn messages(count: u32) -> String {
    format!("{count} message{}", if count == 1 { "" } else { "s" })
}

impl AppState {
    /// The page of a forum, in place of messages.
    pub(crate) fn show_posts(self: &Rc<Self>, forum: Snowflake) {
        let Some((account, ..)) = self.active() else {
            return;
        };
        let kept = PAGE.with_borrow(|page| page.clone().filter(|page| page.account == account && page.parent == forum));
        let list = kept.unwrap_or_else(|| {
            let list = self.thread_list(account, forum, None);
            if let Some(old) = self.message_stack.child_by_name("posts") {
                self.message_stack.remove(&old);
                crate::widgets::drop_later(vec![old]);
            }
            self.message_stack.add_named(&list.root, Some("posts"));
            // Its rows go a few a frame, like those of a channel.
            if let Some(old) = PAGE.replace(Some(list.clone())) {
                let rows = old.built.take().into_values().map(|(_, row)| row);
                crate::widgets::drop_later(rows.collect());
            }
            list
        });
        // Shown first: rows are only made for a page that is.
        self.message_stack.set_visible_child_name("posts");
        crate::stalls::step("posts", || self.fill_threads(&list));
    }

    /// The threads of a text channel, in a dialog.
    pub(crate) fn show_threads(self: &Rc<Self>, channel: Snowflake) {
        let Some((account, _, store)) = self.active() else {
            return;
        };
        let name = store.read(|state| state.channels.get(&channel).map(Channel::display_name)).unwrap_or_default();
        let dialog = adw::Dialog::new();
        dialog.set_title("Threads");
        dialog.set_content_width(560);
        dialog.set_content_height(620);
        let list = self.thread_list(account, channel, Some(&dialog));
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Threads", &format!("#{name}"))));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&list.root));
        dialog.set_child(Some(&view));
        DIALOG.set(Rc::downgrade(&list));
        self.fill_threads(&list);
        // The dialog holds its list, and lets go of it when it closes.
        let held = RefCell::new(Some(list));
        dialog.connect_closed(move |_| {
            held.take();
        });
        dialog.present(Some(&self.window));
    }

    /// Something about threads changed: the lists on screen are drawn again,
    /// once for a burst of changes.
    pub(crate) fn queue_threads(self: &Rc<Self>) {
        if lists().is_empty() || REDRAW_QUEUED.replace(true) {
            return;
        }
        let app = self.clone();
        glib::timeout_add_local_once(REDRAW_DELAY, move || {
            REDRAW_QUEUED.set(false);
            for list in lists() {
                if list.root.is_mapped() {
                    app.fill_threads(&list);
                }
            }
        });
    }

    fn thread_list(self: &Rc<Self>, account: AccountId, parent: Snowflake, dialog: Option<&adw::Dialog>) -> Rc<ThreadList> {
        let channel = self
            .with_session(|session| session.store.read(|state| state.channels.get(&parent).cloned()))
            .flatten();
        let forum = channel.as_ref().is_some_and(|channel| channel.kind.is_forum());
        let what = if forum { "Posts" } else { "Threads" };

        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(&format!("Search {what}")));
        search.set_search_delay(SEARCH_DELAY);
        search.set_hexpand(true);
        bar.append(&search);
        let order = gtk::DropDown::from_strings(&["Recently Active", "Date Posted"]);
        order.set_tooltip_text(Some("Order"));
        let new_button = gtk::Button::with_label(if forum { "New Post" } else { "New Thread" });
        new_button.add_css_class("suggested-action");
        let filter = channel.as_ref().map(PostFilter::of).unwrap_or_default();
        order.set_selected(u32::from(filter.order == PostOrder::Creation));
        if forum {
            bar.append(&order);
        }
        bar.append(&new_button);

        let tags = adw::WrapBox::new();
        tags.set_child_spacing(6);
        tags.set_line_spacing(6);
        tags.set_visible(false);

        let guidelines = gtk::Expander::new(Some("Post Guidelines"));
        guidelines.set_visible(false);

        let cards = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
        for (margin, set) in [(16, true), (12, false)] {
            if set {
                column.set_margin_start(margin);
                column.set_margin_end(margin);
            } else {
                column.set_margin_top(margin);
                column.set_margin_bottom(margin);
            }
        }
        column.append(&bar);
        column.append(&tags);
        column.append(&guidelines);
        column.append(&cards);
        column.append(&foot);
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(900);
        clamp.set_child(Some(&column));
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&clamp));
        let loader = crate::widgets::loader(48);
        loader.set_can_target(false);
        loader.set_halign(gtk::Align::Center);
        loader.set_valign(gtk::Align::Center);
        loader.set_visible(false);
        let over = gtk::Overlay::new();
        over.set_child(Some(&scroll));
        over.add_overlay(&loader);
        root.append(&over);

        let closed_heading = label(if forum { "Older Posts" } else { "Closed Threads" }, &["kc-category"]);
        closed_heading.set_margin_top(10);

        let list = Rc::new(ThreadList {
            account,
            parent,
            forum,
            root,
            scroll,
            cards,
            closed_heading,
            foot,
            tags,
            new_button,
            guidelines,
            guidelines_shown: RefCell::default(),
            filter: RefCell::new(filter),
            query: RefCell::default(),
            found: RefCell::default(),
            seen_open: RefCell::default(),
            closed: RefCell::default(),
            more: Cell::new(true),
            loading: Cell::new(false),
            failed: RefCell::default(),
            limit: Cell::new(STEP),
            total: Cell::new(0),
            epoch: Cell::new(0),
            asked: RefCell::default(),
            built: RefCell::default(),
            unfinished: Cell::new(false),
            loader: loader.upcast(),
            tags_shown: RefCell::default(),
            dialog: dialog.map(|dialog| dialog.downgrade()).unwrap_or_default(),
        });
        list.new_epoch();

        // Weakly: these are widgets of the list itself.
        let with = |work: fn(&Rc<AppState>, &Rc<ThreadList>)| {
            let (app, list) = (Rc::downgrade(self), Rc::downgrade(&list));
            move || {
                if let (Some(app), Some(list)) = (app.upgrade(), list.upgrade()) {
                    work(&app, &list);
                }
            }
        };
        crate::widgets::near_the_end(&list.scroll, || 0.0, with(|app, list| app.more_threads(list)));
        let make = with(|app, list| {
            if list.forum {
                app.new_post_dialog(list.parent);
            } else {
                app.new_thread_dialog(list.parent, None);
            }
        });
        list.new_button.connect_clicked(move |_| make());
        let (app, target) = (Rc::downgrade(self), Rc::downgrade(&list));
        search.connect_search_changed(move |entry| {
            let (Some(app), Some(list)) = (app.upgrade(), target.upgrade()) else {
                return;
            };
            let text = entry.text().trim().to_owned();
            if *list.query.borrow() != text {
                *list.query.borrow_mut() = text;
                app.ask_threads_again(&list);
            }
        });
        let (app, target) = (Rc::downgrade(self), Rc::downgrade(&list));
        order.connect_selected_notify(move |order| {
            let (Some(app), Some(list)) = (app.upgrade(), target.upgrade()) else {
                return;
            };
            list.filter.borrow_mut().order = if order.selected() == 1 { PostOrder::Creation } else { PostOrder::Activity };
            app.ask_threads_again(&list);
        });
        list
    }

    /// The search, tags or order changed.
    fn ask_threads_again(self: &Rc<Self>, list: &Rc<ThreadList>) {
        list.start_over();
        let query = list.query.borrow().clone();
        if query.is_empty() {
            *list.found.borrow_mut() = None;
            self.fill_threads(list);
            return;
        }
        let Some((_, http, store)) = self.active() else {
            return;
        };
        *list.found.borrow_mut() = Some(Vec::new());
        list.loading.set(true);
        self.fill_threads(list);
        let (parent, epoch, filter) = (list.parent, list.epoch.get(), list.filter.borrow().clone());
        self.spawn(
            async move { threads::search(&http, &store, parent, &query, &filter).await },
            move |app, result| {
                let Some(list) = list_of(epoch) else { return };
                list.loading.set(false);
                match result {
                    Ok(page) => *list.found.borrow_mut() = Some(page.threads),
                    Err(error) => *list.failed.borrow_mut() = Some(threads::failure(&error, list.forum)),
                }
                app.fill_threads(&list);
            },
        );
    }

    /// The end of the rows is near: more of them, or a page of closed ones.
    fn more_threads(self: &Rc<Self>, list: &Rc<ThreadList>) {
        if !list.root.is_mapped() || list.unfinished.get() {
            return;
        }
        if list.total.get() > list.limit.get() {
            list.limit.set(list.limit.get() + STEP);
            self.fill_threads(list);
            return;
        }
        if list.found.borrow().is_some() || !list.more.get() || list.loading.get() || list.failed.borrow().is_some() {
            return;
        }
        let Some((account, http, store)) = self.active() else {
            return;
        };
        if account != list.account {
            return;
        }
        // Discord refuses the old ones to who may not read what was written.
        if !store.read(|state| state.can(list.parent, permissions::READ_MESSAGE_HISTORY)) {
            list.more.set(false);
            self.fill_threads(list);
            return;
        }
        list.loading.set(true);
        self.fill_foot(list);
        let (parent, epoch, filter) = (list.parent, list.epoch.get(), list.filter.borrow().clone());
        let offset = list.closed.borrow().len();
        self.spawn(
            async move { threads::closed(&http, &store, parent, &filter, offset).await },
            move |app, result| {
                let Some(list) = list_of(epoch) else { return };
                list.loading.set(false);
                match result {
                    Ok(page) => {
                        list.more.set(page.more && !page.threads.is_empty());
                        list.closed.borrow_mut().extend(page.threads);
                    }
                    Err(error) => *list.failed.borrow_mut() = Some(threads::failure(&error, list.forum)),
                }
                app.fill_threads(&list);
            },
        );
    }

    /// Draws a list as things are now, keeping the rows that did not change.
    fn fill_threads(self: &Rc<Self>, list: &Rc<ThreadList>) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        if account != list.account {
            return;
        }
        let now = i64::try_from(kc_state::time::unix_millis_now() / 1000).unwrap_or_default();
        let filter = list.filter.borrow().clone();
        let (cards, total, may_start, forum) = store.read(|state| {
            let thread = |id: &Snowflake| state.channels.get(id);
            let mut all: Vec<&Channel> = Vec::new();
            if let Some(found) = &*list.found.borrow() {
                all.extend(found.iter().filter_map(thread));
            } else {
                all.extend(state.open_threads(list.parent, &filter));
                let mut seen = list.seen_open.borrow_mut();
                seen.extend(all.iter().map(|thread| thread.id));
                let old = list.closed.borrow();
                // Closed while it showed, and not among those Discord told.
                let mut just_closed: Vec<&Channel> =
                    seen.iter().filter(|id| !old.contains(id)).filter_map(thread).filter(|thread| thread.is_archived()).collect();
                just_closed.sort_by_key(|thread| std::cmp::Reverse(thread.id));
                all.extend(just_closed);
                all.extend(old.iter().filter_map(thread).filter(|thread| thread.is_archived()));
            }
            let cards: Vec<Card> =
                all.iter().take(list.limit.get()).map(|thread| card(state, thread, list.forum, now)).collect();
            let may_start = if list.forum { state.can_post(list.parent) } else { state.can_start_thread(list.parent) || state.can_start_private_thread(list.parent) };
            (cards, all.len(), may_start, state.channels.get(&list.parent).cloned())
        });
        list.total.set(total);
        list.new_button.set_visible(may_start);
        if let Some(forum) = forum.filter(|_| list.forum) {
            self.fill_tags(list, &forum);
            fill_guidelines(list, &forum);
        }

        let mut built = list.built.borrow_mut();
        let mut wanted: Vec<gtk::Widget> = Vec::with_capacity(cards.len() + 1);
        let mut kept = HashMap::with_capacity(cards.len());
        let searching = list.found.borrow().is_some();
        let mut headed = searching;
        // A few a frame, those at the top first: every row and tag of a forum
        // in one frame held the window at each change between forums.
        let turn = crate::frame_share::turn(ROWS_BUDGET);
        let (mut made, mut left) = (0, false);
        for card in &cards {
            let known = built.remove(&card.id);
            if known.as_ref().is_none_or(|(old, _)| old != card) {
                if made > 0 && turn.is_over() {
                    left = true;
                    // One that is there stays as it is until its turn comes.
                    if known.is_none() {
                        continue;
                    }
                } else {
                    made += 1;
                }
            }
            if card.closed && !headed {
                headed = true;
                wanted.push(list.closed_heading.clone().upcast());
            }
            let (shown, widget) = match known {
                Some((old, widget)) if old == *card || (left && made > 0) => (old, widget),
                _ => (card.clone(), self.thread_card(card, list.forum)),
            };
            wanted.push(widget.clone());
            kept.insert(card.id, (shown, widget));
        }
        *built = kept;
        drop(built);
        drop(turn);
        put_in_order(&list.cards, &wanted);
        self.fill_foot(list);
        list.unfinished.set(left);
        // Out of sight until they fill the view, or are all there.
        let page = list.scroll.vadjustment().page_size();
        let height = f64::from(list.cards.measure(gtk::Orientation::Vertical, -1).1);
        let hidden = left && (list.loader.is_visible() || made == wanted.len()) && height < page.max(600.0);
        list.loader.set_visible(hidden);
        list.cards.set_opacity(if hidden { 0.0 } else { 1.0 });
        if left {
            let (app, target) = (Rc::downgrade(self), Rc::downgrade(list));
            crate::widgets::after_next_paint(&list.root, move || {
                if let (Some(app), Some(list)) = (app.upgrade(), target.upgrade())
                    && list.unfinished.get()
                    && list.root.is_mapped()
                {
                    crate::stalls::step("posts", || app.fill_threads(&list));
                }
            });
        }

        if list.forum {
            let ids: Vec<Snowflake> = {
                let mut asked = list.asked.borrow_mut();
                let missing = store.read(|state| state.without_first_message(&cards.iter().map(|card| card.id).collect::<Vec<_>>()));
                missing.into_iter().filter(|id| asked.insert(*id)).collect()
            };
            if !ids.is_empty() {
                let forum = list.parent;
                self.spawn(async move { threads::previews(&http, &store, forum, &ids).await }, |app, result| match result {
                    Ok(()) => app.queue_threads(),
                    Err(error) => tracing::debug!(%error, "the first messages of posts did not come"),
                });
            }
        }
        if !left && (total > list.limit.get() || (list.more.get() && !searching)) {
            crate::widgets::has_more_rows(&list.cards);
        }
    }

    fn fill_foot(self: &Rc<Self>, list: &Rc<ThreadList>) {
        clear_box(&list.foot);
        if list.loading.get() {
            let loader = crate::widgets::loader(28);
            loader.set_margin_top(12);
            list.foot.append(&loader);
        } else if let Some(error) = &*list.failed.borrow() {
            let text = paragraph(error, &["dim-label"]);
            text.set_xalign(0.5);
            list.foot.append(&text);
            let retry = gtk::Button::with_label("Retry");
            retry.set_halign(gtk::Align::Center);
            let (app, target) = (Rc::downgrade(self), Rc::downgrade(list));
            retry.connect_clicked(move |_| {
                let (Some(app), Some(list)) = (app.upgrade(), target.upgrade()) else {
                    return;
                };
                *list.failed.borrow_mut() = None;
                if list.query.borrow().is_empty() {
                    app.more_threads(&list);
                } else {
                    app.ask_threads_again(&list);
                }
            });
            list.foot.append(&retry);
        } else if list.total.get() == 0 {
            let searching = list.found.borrow().is_some() || !list.filter.borrow().tags.is_empty();
            // The closed ones may still come.
            if !searching && list.more.get() {
                return;
            }
            let what = if list.forum { "Posts" } else { "Threads" };
            let (title, text) = match (searching, list.new_button.is_visible()) {
                (true, _) => (format!("No {what} Found"), "Try another search or other tags."),
                (false, true) => (format!("No {what} Yet"), "Start the first one."),
                (false, false) => (format!("No {what} Yet"), ""),
            };
            let icon = first_icon(&["kc-threads-symbolic", "chat-bubbles-empty-symbolic"]);
            list.foot.append(&crate::widgets::empty_state(icon, &title, text));
        }
    }

    /// The forum's tags, to show only posts that have them.
    fn fill_tags(self: &Rc<Self>, list: &Rc<ThreadList>, forum: &Channel) {
        if *list.tags_shown.borrow() == forum.available_tags {
            return;
        }
        *list.tags_shown.borrow_mut() = forum.available_tags.clone();
        while let Some(child) = list.tags.first_child() {
            list.tags.remove(&child);
        }
        // A tag that is gone filters no more.
        list.filter.borrow_mut().tags.retain(|chosen| forum.available_tags.iter().any(|tag| tag.id == *chosen));
        for tag in &forum.available_tags {
            let toggle = self.tag_toggle(tag);
            toggle.set_active(list.filter.borrow().tags.contains(&tag.id));
            let (app, target, id) = (Rc::downgrade(self), Rc::downgrade(list), tag.id);
            toggle.connect_toggled(move |toggle| {
                let (Some(app), Some(list)) = (app.upgrade(), target.upgrade()) else {
                    return;
                };
                {
                    let mut filter = list.filter.borrow_mut();
                    filter.tags.retain(|chosen| *chosen != id);
                    if toggle.is_active() {
                        filter.tags.push(id);
                    }
                }
                app.ask_threads_again(&list);
            });
            list.tags.append(&toggle);
        }
        if forum.available_tags.len() > 1 {
            let all = gtk::CheckButton::with_label("Match all");
            all.set_tooltip_text(Some("Only posts with every chosen tag, not with any of them"));
            all.set_active(list.filter.borrow().all_tags);
            let (app, target) = (Rc::downgrade(self), Rc::downgrade(list));
            all.connect_toggled(move |all| {
                let (Some(app), Some(list)) = (app.upgrade(), target.upgrade()) else {
                    return;
                };
                list.filter.borrow_mut().all_tags = all.is_active();
                if list.filter.borrow().tags.len() > 1 {
                    app.ask_threads_again(&list);
                }
            });
            list.tags.append(&all);
        }
        list.tags.set_visible(!forum.available_tags.is_empty());
    }

    /// A tag as a button that stays pressed.
    pub(crate) fn tag_toggle(&self, tag: &ForumTag) -> gtk::ToggleButton {
        let toggle = gtk::ToggleButton::new();
        toggle.add_css_class("kc-post-tag");
        toggle.set_child(Some(&self.tag_content(tag)));
        toggle
    }

    fn tag_content(&self, tag: &ForumTag) -> gtk::Box {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        if let Some(emoji) = tag_emoji(tag) {
            content.append(&crate::widgets::status_emoji_widget(&self.images, &emoji, 14));
        }
        content.append(&gtk::Label::new(Some(&tag.name)));
        content
    }

    fn thread_card(self: &Rc<Self>, card: &Card, forum: bool) -> gtk::Widget {
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("kc-post");
        if card.unread {
            button.add_css_class("kc-unread");
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.set_hexpand(true);

        if !card.tags.is_empty() {
            let tags = adw::WrapBox::new();
            tags.set_child_spacing(4);
            tags.set_line_spacing(4);
            for tag in &card.tags {
                let shown = self.tag_content(tag);
                shown.add_css_class("kc-post-tag-label");
                tags.append(&shown);
            }
            column.append(&tags);
        }
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for (is, icon, tooltip) in [
            (card.pinned, "view-pin-symbolic", "Pinned"),
            (card.private, "avatar-default-symbolic", "Private: only for those invited"),
            (card.locked, crate::hidden_channels::lock_icon(), "Locked: only moderators write here"),
        ] {
            if is {
                head.append(&small_icon(icon, tooltip));
            }
        }
        let title = paragraph(&card.title, &["heading"]);
        title.set_lines(2);
        title.set_hexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&title);
        column.append(&head);
        if !card.text.is_empty() {
            let text = paragraph(&card.text, &["dim-label"]);
            text.set_lines(2);
            text.set_ellipsize(gtk::pango::EllipsizeMode::End);
            column.append(&text);
        }
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if let Some((name, avatar)) = &card.author {
            foot.append(&self.images.avatar(18, name, Some(avatar)));
            foot.append(&label(name, &["caption"]));
            foot.append(&label("·", &["caption", "dim-label"]));
        }
        let mut facts = vec![messages(card.replies), card.when.clone()];
        if card.closed {
            facts.push("closed".to_owned());
        }
        let facts = label(&facts.join(" · "), &["caption", "dim-label"]);
        foot.append(&facts);
        if card.mentions > 0 {
            foot.append(&crate::widgets::badge(card.mentions));
        }
        column.append(&foot);
        row.append(&crate::widgets::in_the_middle(&column));
        if let Some(url) = card.picture.as_ref().filter(|_| forum) {
            let picture = gtk::Picture::new();
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_can_shrink(true);
            self.images.set_picture(&picture, url);
            // Over an empty box of the size wanted: a picture on its own
            // takes what room it can get.
            let place = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            place.set_size_request(76, 76);
            let frame = gtk::Overlay::new();
            frame.set_child(Some(&place));
            frame.add_overlay(&picture);
            self.images.loader_over(&frame, &picture, &[url], 20);
            frame.set_overflow(gtk::Overflow::Hidden);
            frame.add_css_class("kc-post-picture");
            frame.set_halign(gtk::Align::End);
            frame.set_valign(gtk::Align::Center);
            // Of one size whatever comes: a picture that says it could be
            // another has the text beside it measured over and over
            // (`dear_text`).
            let frame = crate::fitted::Fitted::still(&frame, (76, 76));
            frame.set_valign(gtk::Align::Center);
            row.append(&frame);
        }
        button.set_child(Some(&row));

        let id = card.id;
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.open_thread(id);
            }
        });
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = Rc::downgrade(self);
        menu.connect_pressed(move |gesture, _, x, y| {
            let (Some(app), Some(anchor)) = (app.upgrade(), gesture.widget()) else {
                return;
            };
            let popover = gtk::Popover::new();
            app.anchor_popover(&popover, &anchor, x, y);
            app.fill_thread_menu(&popover, id);
            popover.popup();
        });
        button.add_controller(menu);
        button.upcast()
    }

    /// Opens a thread or post, and closes the list it was picked in.
    pub(crate) fn open_thread(self: &Rc<Self>, id: Snowflake) {
        let known = self
            .with_session(|session| session.store.read(|state| state.channels.get(&id).cloned()))
            .flatten();
        let Some(channel) = known else {
            self.set_status("That thread is not there any more.");
            return;
        };
        if let Some(dialog) = DIALOG.with_borrow(Weak::upgrade).and_then(|list| list.dialog.upgrade()) {
            dialog.close();
        }
        self.open_channel(channel);
    }

    fn fill_thread_menu(self: &Rc<Self>, popover: &gtk::Popover, id: Snowflake) {
        let channel = self
            .with_session(|session| session.store.read(|state| state.channels.get(&id).cloned()))
            .flatten();
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        items.add_css_class("kc-menu");
        items.set_width_request(200);
        if let Some(channel) = channel {
            self.add_thread_items(&items, popover, &channel);
            self.add_channel_items(&items, popover, &channel);
        }
        popover.set_child(Some(&items));
    }

    /// The header's button in a text channel lists its threads; in a thread
    /// it has what can be done with it.
    pub(crate) fn threads_button_clicked(self: &Rc<Self>) {
        let open = self
            .with_session(|session| {
                let id = session.selected_channel?;
                session.store.read(|state| Some((id, state.channels.get(&id)?.kind)))
            })
            .flatten();
        match open {
            Some((id, kind)) if kind.is_thread() => {
                let popover = gtk::Popover::new();
                popover.set_parent(&self.threads_button);
                popover.connect_closed(|popover| popover.unparent());
                self.fill_thread_menu(&popover, id);
                popover.popup();
            }
            Some((id, _)) => self.show_threads(id),
            None => {}
        }
    }

    /// What can be done with a thread or post, by what the account may.
    pub(crate) fn add_thread_items(self: &Rc<Self>, menu: &gtk::Box, popover: &gtk::Popover, channel: &Channel) {
        if !channel.kind.is_thread() {
            return;
        }
        let id = channel.id;
        let Some((forum, edit, reopen, manage)) = self.with_session(|session| {
            session.store.read(|state| {
                let parent = channel.parent_id.and_then(|parent| state.channels.get(&parent));
                (
                    parent.is_some_and(|parent| parent.kind.is_forum()),
                    state.can_edit_thread(id),
                    state.can_reopen_thread(id),
                    state.can_manage_threads(id),
                )
            })
        }) else {
            return;
        };
        let what = if forum { "Post" } else { "Thread" };
        let add = |text: String, change: ThreadChange| {
            let item = menu_item(&text, false);
            let (app, popover) = (self.clone(), popover.clone());
            item.connect_clicked(move |_| {
                popover.popdown();
                app.change_thread(id, change, forum);
            });
            menu.append(&item);
        };
        let followed = channel.member.is_some();
        add(format!("{} {what}", if followed { "Unfollow" } else { "Follow" }), ThreadChange::Joined(!followed));
        let closed = channel.is_archived();
        if closed && reopen {
            add(format!("Reopen {what}"), ThreadChange::Closed(false));
        } else if !closed && edit {
            add(format!("Close {what}"), ThreadChange::Closed(true));
        }
        if manage {
            let locked = channel.is_locked();
            add(format!("{} {what}", if locked { "Unlock" } else { "Lock" }), ThreadChange::Locked(!locked));
            if forum {
                let pinned = channel.flags & Channel::PINNED != 0;
                add(format!("{} {what}", if pinned { "Unpin" } else { "Pin" }), ThreadChange::Pinned(!pinned));
            }
        }
    }

    fn change_thread(self: &Rc<Self>, thread: Snowflake, change: ThreadChange, forum: bool) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        self.spawn(async move { change.make(&http, &store, thread).await }, move |app, result| {
            match result {
                Ok(()) => app.queue_threads(),
                Err(error) => app.set_status(&threads::failure(&error, forum)),
            }
        });
    }

    /// Below a message that has a thread: its name, opening it.
    pub(crate) fn thread_chip(self: &Rc<Self>, message: &Message, state: &State) -> Option<gtk::Button> {
        // A thread started from a message has the message's id. The notice
        // of one started on its own names it.
        let id = match message.kind {
            Message::THREAD_CREATED => message.message_reference.as_ref()?.channel_id?,
            _ => message.id,
        };
        let thread = state.channels.get(&id).filter(|thread| thread.kind.is_thread() && thread.id != message.channel_id)?;
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("kc-thread-chip");
        button.set_halign(gtk::Align::Start);
        button.set_focus_on_click(false);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let icon = gtk::Image::from_icon_name(first_icon(&["kc-threads-symbolic", "mail-reply-sender-symbolic"]));
        icon.set_pixel_size(14);
        row.append(&icon);
        row.append(&label(&thread.display_name(), &["heading"]));
        row.append(&label(&messages(thread.message_count.unwrap_or(0)), &["caption", "dim-label"]));
        button.set_child(Some(&row));
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.open_thread(id);
            }
        });
        Some(button)
    }

    /// A thread changed: the message it was started from shows its name.
    pub(crate) fn thread_changed(self: &Rc<Self>, id: Snowflake) {
        let parent = self
            .with_session(|session| {
                session.store.read(|state| {
                    let thread = state.channels.get(&id)?;
                    thread.parent_id.filter(|_| thread.kind.is_thread())
                })
            })
            .flatten();
        let Some(parent) = parent else {
            // A forum's own change: its tags, or first messages that came.
            self.queue_threads();
            return;
        };
        self.message_updated(parent, id);
        self.queue_threads();
        // A post made while the forum is looked at is seen.
        let shown = self.message_stack.visible_child_name().is_some_and(|page| page == "posts");
        if shown && self.window.is_active() && self.chat.borrow().channel == Some(parent) {
            self.ack_channel(parent);
        }
    }

    /// Why nothing, or only a reopening message, can be written in a thread.
    pub(crate) fn thread_notice(state: &State, id: Snowflake) -> Option<&'static str> {
        let thread = state.channels.get(&id).filter(|channel| channel.kind.is_thread())?;
        let post = thread.parent_id.and_then(|parent| state.channels.get(&parent)).is_some_and(|parent| parent.kind.is_forum());
        match (thread.is_locked(), thread.is_archived(), state.can_send(id), post) {
            (true, _, false, true) => Some("This post is locked: only moderators can write in it."),
            (true, _, false, false) => Some("This thread is locked: only moderators can write in it."),
            (_, true, true, true) => Some("This post is closed. Writing in it opens it again."),
            (_, true, true, false) => Some("This thread is closed. Writing in it opens it again."),
            _ => None,
        }
    }
}

fn fill_guidelines(list: &ThreadList, forum: &Channel) {
    let topic = forum.topic.as_deref().unwrap_or_default().trim();
    list.guidelines.set_visible(!topic.is_empty());
    if topic.is_empty() || *list.guidelines_shown.borrow() == topic {
        return;
    }
    topic.clone_into(&mut list.guidelines_shown.borrow_mut());
    let text = paragraph(topic, &[]);
    text.set_selectable(true);
    text.set_margin_top(6);
    list.guidelines.set_child(Some(&text));
}

/// Makes `wanted` the children of `container`, in this order, touching only
/// what is not in its place.
fn put_in_order(container: &gtk::Box, wanted: &[gtk::Widget]) {
    let mut child = container.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if !wanted.contains(&widget) {
            container.remove(&widget);
        }
    }
    let mut previous: Option<&gtk::Widget> = None;
    for widget in wanted {
        if widget.parent().is_none() {
            container.insert_child_after(widget, previous);
        } else if widget.prev_sibling().as_ref() != previous {
            container.reorder_child_after(widget, previous);
        }
        previous = Some(widget);
    }
}

#[derive(Clone, Copy)]
enum ThreadChange {
    Joined(bool),
    Closed(bool),
    Locked(bool),
    Pinned(bool),
}

impl ThreadChange {
    async fn make(self, http: &HttpClient, store: &Store, thread: Snowflake) -> kc_http::Result<()> {
        match self {
            Self::Joined(joined) => threads::set_joined(http, thread, joined, location::OVERFLOW).await,
            Self::Closed(closed) => threads::set_closed(http, store, thread, closed).await,
            Self::Locked(locked) => threads::set_locked(http, store, thread, locked).await,
            Self::Pinned(pinned) => threads::set_pinned(http, store, thread, pinned).await,
        }
    }
}

/// The header's button for threads.
pub(crate) fn threads_button() -> gtk::Button {
    let button = icon_button(first_icon(&["kc-threads-symbolic", "chat-bubbles-text-symbolic"]), "Threads");
    button.set_visible(false);
    button
}

/// Development aids.
impl AppState {
    /// `KUBECORD_DEMO=threads-forum`: a forum with posts of every kind, whose
    /// closed ones cannot be had offline. `threads-post`: a closed post.
    /// `threads-locked`: a locked one. `threads-new-post`, `threads-list`,
    /// `threads-new`: the dialogs. `threads-chip`: a message with a thread.
    /// Demo `forums`: two forums of 60 posts with tags, pictures and long
    /// texts, opened in turn and scrolled. Says what the longest frame of each
    /// took. Ends with PASS once every row that should be there is.
    pub(crate) fn demo_forums(self: &Rc<Self>, store: &Store, guild: u64) {
        use serde_json::json;
        const FORUMS: [u64; 2] = [641, 642];
        let now = kc_state::time::unix_millis_now();
        let tags: Vec<_> = (1..=14)
            .map(|n| json!({"id": n.to_string(), "name": format!("Tag number {n}"), "emoji_name": (["\u{2705}", "\u{1F427}", "\u{2753}"][n % 3])}))
            .collect();
        // As a real one: most start with a long text and a picture.
        let plain = std::env::var_os("KUBECORD_FORUM_PLAIN").is_some();
        let long = if plain { 4 } else { 24 };
        let file = std::env::temp_dir().join("kc-forum-picture.png");
        let _ = gtk::gdk::MemoryTexture::new(1200, 800, gtk::gdk::MemoryFormat::R8g8b8, &glib::Bytes::from_owned(vec![90_u8; 1200 * 800 * 3]), 3600).save_to_png(&file);
        let at = format!("file://{}", file.display().to_string().replace('\\', "/"));
        let pictures = |post: u64| if plain || post % 4 == 3 { json!([]) } else {
            json!([{"id": "1", "filename": "shot.png", "content_type": "image/png", "width": 1200, "height": 800,
                "url": format!("{at}?{post}"), "proxy_url": format!("{at}?{post}")}])
        };
        for (which, forum) in FORUMS.into_iter().enumerate() {
            store.apply("CHANNEL_CREATE", &json!({"id": forum.to_string(), "guild_id": guild.to_string(), "type": 15, "name": format!("forum-{which}"),
                "position": 5 + which, "topic": "Say what you tried.", "available_tags": tags,
                "permission_overwrites": [{"id": guild.to_string(), "type": 0, "allow": "68608", "deny": "0"}]}));
            let mut answer = json!({"threads": {}});
            let mut asked = Vec::new();
            for post in 0..60_u64 {
                let id = ((now - (post + 1) * 3_600_000 - 1_420_070_400_000) << 22) + which as u64;
                asked.push(Snowflake::new(id));
                store.apply("THREAD_CREATE", &json!({"id": id.to_string(), "guild_id": guild.to_string(), "parent_id": forum.to_string(), "type": 11,
                    "name": format!("\u{1F9F1} Post {post}: how do I make the second portal open when the cube falls?"), "owner_id": "3", "message_count": post,
                    "applied_tags": [(1 + post % 14).to_string(), (1 + (post + 5) % 14).to_string(), (1 + (post + 9) % 14).to_string()],
                    "last_message_id": id.to_string(), "thread_metadata": {"archived": false, "auto_archive_duration": 4320}}));
                answer["threads"][id.to_string()] = json!({"first_message": {"id": id.to_string(), "channel_id": id.to_string(), "type": 0,
                    "timestamp": kc_state::time::millis_to_iso(now - post * 60_000), "attachments": pictures(post),
                    "content": "I have a button and a cube dropper, and the door should open once both are there. \u{1F600} ".repeat(long),
                    "author": {"id": "2", "username": "ada"}}});
            }
            store.first_messages_answer(Snowflake::new(forum), &asked, &answer);
        }
        let (app, store) = (self.clone(), store.clone());
        glib::spawn_future_local(async move {
            use std::time::Instant;
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            wait(2000).await;
            // How long layout, and all of a frame, took at most.
            let seen = Rc::new(Cell::new((Instant::now(), Duration::ZERO, Duration::ZERO)));
            let Some(clock) = app.window.frame_clock() else { return };
            let s = seen.clone();
            clock.connect_before_paint(move |_| s.set((Instant::now(), s.get().1, s.get().2)));
            let s = seen.clone();
            clock.connect_layout(move |_| s.set((s.get().0, s.get().1.max(s.get().0.elapsed()), s.get().2)));
            let s = seen.clone();
            clock.connect_after_paint(move |_| s.set((s.get().0, s.get().1, s.get().2.max(s.get().0.elapsed()))));
            let ms = |took: Duration| took.as_secs_f64() * 1000.0;
            let mut faults = 0;
            for round in 0..3 {
                for forum in FORUMS {
                    let Some(channel) = store.read(|state| state.channels.get(&Snowflake::new(forum)).cloned()) else { return };
                    seen.set((Instant::now(), Duration::ZERO, Duration::ZERO));
                    let began = Instant::now();
                    app.open_channel(channel);
                    let click = began.elapsed();
                    // It is shown in a frame after the click.
                    let page = || PAGE.with_borrow(Clone::clone).filter(|page| page.parent == Snowflake::new(forum));
                    crate::steady::until(|| page().is_some()).await;
                    let Some(list) = page() else { return eprintln!("forums: FAULT: no page") };
                    crate::steady::until(|| !list.loader.is_visible() && list.cards.first_child().is_some()).await;
                    let full = began.elapsed();
                    wait(400).await;
                    eprintln!("forums: round {round}, {forum}: the click {:.1} ms, a view of posts after {:.0}; longest layout {:.1}, frame {:.1}",
                        ms(click), ms(full), ms(seen.get().1), ms(seen.get().2));
                    if round == 0 {
                        for _ in 0..8 {
                            seen.set((Instant::now(), Duration::ZERO, Duration::ZERO));
                            let adjustment = list.scroll.vadjustment();
                            adjustment.set_value(adjustment.upper());
                            wait(250).await;
                            eprintln!("forums:   scrolled with {} posts: longest layout {:.1}, frame {:.1}", list.built.borrow().len(), ms(seen.get().1), ms(seen.get().2));
                        }
                        // A few come with each frame, and a busy computer draws
                        // few: on to the end, however long that takes.
                        let adjustment = list.scroll.vadjustment();
                        crate::steady::until(|| {
                            adjustment.set_value(adjustment.upper());
                            list.built.borrow().len() == 60
                        })
                        .await;
                        for dear in crate::widgets::dear_text::find(&list.root) {
                            faults += 1;
                            eprintln!("forums: FAULT: a text is laid out many times over: {dear}");
                        }
                        let built = list.built.borrow().len();
                        if built != 60 {
                            faults += 1;
                            eprintln!("forums: FAULT: {built} posts of 60");
                        }
                    }
                }
            }
            eprintln!("forums: {faults} faults: {}", if faults == 0 { "PASS" } else { "FAULT" });
            app.window.close();
        });
    }

    /// `threads-seen`, `threads-friends`: when people were last seen.
    /// `threads-check`: see [`AppState::check_threads`].
    pub(crate) fn demo_threads(self: &Rc<Self>, store: &Store, mode: &str, (guild, general, dm): (u64, u64, u64)) {
        use serde_json::json;
        const FORUM: u64 = 640;
        let now = kc_state::time::unix_millis_now();
        let id_at = |minutes: u64| (now - minutes * 60_000 - 1_420_070_400_000) << 22;
        let everyone = permissions::VIEW_CHANNEL
            | permissions::SEND_MESSAGES
            | permissions::SEND_MESSAGES_IN_THREADS
            | permissions::READ_MESSAGE_HISTORY
            | permissions::CREATE_PUBLIC_THREADS
            | permissions::CREATE_PRIVATE_THREADS
            | if mode == "threads-locked" { 0 } else { permissions::MANAGE_THREADS };
        let allow = json!([{"id": guild.to_string(), "type": 0, "allow": everyone.to_string(), "deny": "0"}]);
        store.apply("CHANNEL_UPDATE", &json!({"id": general.to_string(), "guild_id": guild.to_string(), "type": 0, "name": "general",
            "position": 0, "parent_id": "600", "permission_overwrites": allow}));
        store.apply("CHANNEL_CREATE", &json!({"id": FORUM.to_string(), "guild_id": guild.to_string(), "type": 15, "name": "help", "position": 1,
            "parent_id": "600", "flags": 16, "topic": "Say what you tried, and what happened instead.\nOne question a post.",
            "permission_overwrites": allow, "available_tags": [
                {"id": "1", "name": "Solved", "moderated": true, "emoji_name": "\u{2705}"},
                {"id": "2", "name": "Linux", "emoji_name": "\u{1F427}"},
                {"id": "3", "name": "Windows"}, {"id": "4", "name": "Question", "emoji_name": "\u{2753}"}]}));
        let picture = std::env::var("KUBECORD_DEMO_PICTURE").unwrap_or_default();
        let posts = [
            ("Read this before posting", 9000, 3, vec!["4"], 2, false, false, "Welcome! Search first: somebody may have asked it already."),
            ("Sound crackles after suspend", 95, 12, vec!["2", "4"], 0, false, false,
             "Since yesterday every call crackles once the laptop has been asleep. Restarting PipeWire helps until the next time it sleeps, and I have not found anything about it in the log."),
            ("A very long title that says all there is to say about a problem with pictures in portrait format on a second monitor", 300, 1, vec!["3"], 0, false, false, "See the picture."),
            ("Which font is that?", 2000, 47, vec!["1", "4"], 0, false, true, "The one in the **settings**, I mean. <@2> knows?"),
            ("Old question", 40_000, 5, vec!["1"], 0, true, false, "This one was answered long ago."),
        ];
        let mut answer = json!({"threads": {}});
        let mut asked = Vec::new();
        for (index, (name, minutes, count, tags, flags, closed, locked, text)) in posts.iter().enumerate() {
            let id = id_at(*minutes) + index as u64;
            asked.push(Snowflake::new(id));
            store.apply("THREAD_CREATE", &json!({"id": id.to_string(), "guild_id": guild.to_string(), "parent_id": FORUM.to_string(), "type": 11,
                "name": name, "owner_id": "3", "message_count": count, "applied_tags": tags, "flags": flags,
                "last_message_id": id_at(minutes / 3).to_string(),
                "thread_metadata": {"archived": *closed || (index == 1 && mode == "threads-post"), "locked": locked, "auto_archive_duration": 4320}}));
            let attachments = if index == 2 && !picture.is_empty() {
                json!([{"id": "1", "filename": "shot.png", "content_type": "image/png", "width": 400, "height": 600,
                        "url": format!("file://{picture}"), "proxy_url": format!("file://{picture}")}])
            } else {
                json!([])
            };
            let writer = ["ada", "grace", "linus"][index % 3];
            answer["threads"][id.to_string()] = json!({"first_message": {"id": id.to_string(), "channel_id": id.to_string(), "type": 0,
                "timestamp": kc_state::time::millis_to_iso(now - minutes * 60_000), "content": text, "attachments": attachments,
                "author": {"id": (2 + index as u64 % 3).to_string(), "username": writer}}});
        }
        store.first_messages_answer(Snowflake::new(FORUM), &asked, &answer);
        // A message in the text channel, with a thread started from it.
        let message = id_at(4);
        store.apply("MESSAGE_CREATE", &json!({"id": message.to_string(), "channel_id": general.to_string(), "guild_id": guild.to_string(), "type": 0,
            "timestamp": kc_state::time::millis_to_iso(now - 240_000), "content": "Who comes to the match on Saturday?", "flags": 32,
            "author": {"id": "2", "username": "ada", "global_name": "Ada"}}));
        for (id, kind, name, count) in [(message, 11, "Match on Saturday", 8), (id_at(20), 12, "Surprise for Grace", 1)] {
            store.apply("THREAD_CREATE", &json!({"id": id.to_string(), "guild_id": guild.to_string(), "parent_id": general.to_string(), "type": kind,
                "name": name, "owner_id": "2", "message_count": count, "thread_metadata": {"archived": false}, "member": {}}));
        }
        for (user, minutes) in [("2", 12), ("20", 60 * 26)] {
            store.apply("PRESENCE_UPDATE", &json!({"user": {"id": user}, "status": "online"}));
            store.apply("PRESENCE_UPDATE", &json!({"user": {"id": user}, "status": "offline", "processed_at_timestamp": now - minutes * 60_000}));
        }

        if mode == "threads-check" {
            return self.check_threads(store, Snowflake::new(FORUM), Snowflake::new(general));
        }
        let channel = |id: u64| store.read(|state| state.channels.get(&Snowflake::new(id)).cloned());
        let open = match mode {
            "threads-post" => asked[1].get(),
            "threads-locked" => asked[3].get(),
            "threads-list" | "threads-new" | "threads-chip" => general,
            "threads-seen" => dm,
            "threads-friends" => {
                self.with_session_mut(|session| session.friends_tab = crate::session::FriendsTab::All);
                return self.open_home();
            }
            _ => FORUM,
        };
        if let Some(channel) = channel(open) {
            self.open_channel(channel);
        }
        let (app, mode) = (self.clone(), mode.to_owned());
        glib::timeout_add_local_once(Duration::from_millis(900), move || match mode.as_str() {
            "threads-new-post" => app.new_post_dialog(Snowflake::new(FORUM)),
            "threads-list" => app.show_threads(Snowflake::new(general)),
            "threads-new" => app.new_thread_dialog(Snowflake::new(general), None),
            _ => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_what_a_post_is() {
        let mut state = State::default();
        for (event, data) in [
            ("GUILD_CREATE", serde_json::json!({"id": "1", "name": "g", "channels": [{"id": "10", "type": 15, "name": "help",
                "available_tags": [{"id": "5", "name": "Linux"}, {"id": "6", "name": "Mac"}]}]})),
            ("THREAD_CREATE", serde_json::json!({"id": "11", "guild_id": "1", "parent_id": "10", "type": 11, "name": "Sound", "flags": 2,
                "message_count": 4, "applied_tags": ["6"], "thread_metadata": {"archived": true, "locked": true}})),
        ] {
            state.apply(event, &data);
        }
        let row = card(&state, &state.channels[&Snowflake::new(11)], true, 2_000_000_000);
        assert_eq!((row.title.as_str(), row.replies), ("Sound", 4));
        assert_eq!(row.tags.iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(), ["Mac"]);
        assert!(row.pinned && row.closed && row.locked && !row.private);
        assert_eq!(row.text, "", "nothing is said before its first message is known");
        assert_eq!((messages(1), messages(0)), ("1 message".to_owned(), "0 messages".to_owned()));
    }

    #[gtk::test]
    fn rows_are_put_in_order_without_making_them_again() {
        // The Nix build has no display.
        if !gtk::is_initialized() {
            return;
        }
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let rows: Vec<gtk::Widget> = (0..4).map(|_| gtk::Label::new(None).upcast()).collect();
        let shown = || {
            let mut all = Vec::new();
            let mut child = container.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                all.push(rows.iter().position(|row| *row == widget).unwrap());
            }
            all
        };
        for order in [vec![0, 1, 2], vec![2, 0, 1], vec![3, 1], vec![], vec![1, 3, 0, 2]] {
            put_in_order(&container, &order.iter().map(|index| rows[*index].clone()).collect::<Vec<_>>());
            assert_eq!(shown(), order);
        }
    }
}
