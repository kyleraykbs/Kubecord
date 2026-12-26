//! Starting a thread in a text channel, and making a post in a forum.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::threads::{self, NAME_LIMIT};
use kc_core::Snowflake;
use kc_state::Channel;

use crate::session::AccountId;
use crate::shell::AppState;
use crate::widgets::{clear_box, icon_button, label, paragraph};

/// Discord takes this many files with a message, and tags on a post.
const MOST_FILES: usize = 10;
const MOST_TAGS: usize = 5;

/// What was typed for a thread that is not started yet.
#[derive(Clone, Default)]
pub(crate) struct ThreadDraft {
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) private: bool,
    /// The message it is about.
    pub(crate) from: Option<Snowflake>,
}

/// A post being written.
#[derive(Clone, Default)]
struct PostDraft {
    title: String,
    text: String,
    tags: Vec<Snowflake>,
    files: Vec<(String, Arc<Vec<u8>>)>,
}

thread_local! {
    /// Posts that were not made yet: their dialog was closed, or Discord
    /// turned them down. Kept until the app is closed.
    static POSTS: RefCell<HashMap<(AccountId, Snowflake), PostDraft>> = RefCell::default();
}

fn text_box(text: &str, height: i32) -> (gtk::TextView, gtk::ScrolledWindow) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_accepts_tab(false);
    view.set_top_margin(8);
    view.set_bottom_margin(8);
    view.set_left_margin(10);
    view.set_right_margin(10);
    view.buffer().set_text(text);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(height);
    scroll.set_child(Some(&view));
    scroll.add_css_class("kc-post-text");
    scroll.set_overflow(gtk::Overflow::Hidden);
    (view, scroll)
}

fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string()
}

fn caption(text: &str) -> gtk::Label {
    let caption = label(text, &["caption-heading"]);
    caption.set_margin_top(6);
    caption
}

impl AppState {
    /// Asks for a thread's name and first message, and starts it. `draft`:
    /// what is filled in already.
    pub(crate) fn new_thread_dialog(self: &Rc<Self>, channel: Snowflake, draft: Option<ThreadDraft>) {
        let rights = self.with_session(|session| {
            session.store.read(|state| (state.can_start_thread(channel), state.can_start_private_thread(channel)))
        });
        let Some((public, private)) = rights else {
            return;
        };
        let draft = draft.unwrap_or_default();
        let from = draft.from;
        let dialog = adw::AlertDialog::new(Some("Create Thread"), None);
        dialog.add_responses(&[("cancel", "Cancel"), ("create", "Create Thread")]);
        dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("create"));
        dialog.set_close_response("cancel");
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
        fields.append(&caption("Thread Name"));
        let name = gtk::Entry::new();
        name.set_max_length(NAME_LIMIT as i32);
        name.set_activates_default(true);
        name.set_text(&draft.name);
        fields.append(&name);
        // A thread about a message can be left without a word.
        fields.append(&caption(if from.is_some() { "First Message (optional)" } else { "First Message" }));
        let (text, text_scroll) = text_box(&draft.text, 80);
        fields.append(&text_scroll);
        let secret = gtk::CheckButton::with_label("Private: only people you invite, and moderators, see it");
        secret.set_active(!public || draft.private);
        secret.set_sensitive(public);
        if private && from.is_none() {
            secret.set_margin_top(6);
            fields.append(&secret);
        }
        dialog.set_extra_child(Some(&fields));

        let ready = {
            let (dialog, name, text) = (dialog.downgrade(), name.downgrade(), text.downgrade());
            move || {
                if let (Some(dialog), Some(name), Some(text)) = (dialog.upgrade(), name.upgrade(), text.upgrade()) {
                    let filled = !name.text().trim().is_empty() && (from.is_some() || !text_of(&text).trim().is_empty());
                    dialog.set_response_enabled("create", filled);
                }
            }
        };
        ready();
        let changed = ready.clone();
        name.connect_changed(move |_| changed());
        text.buffer().connect_changed(move |_| ready());

        let app = self.clone();
        let (name_entry, text_view) = (name.clone(), text.clone());
        dialog.connect_response(Some("create"), move |_, _| {
            let draft = ThreadDraft {
                name: name_entry.text().trim().to_owned(),
                text: text_of(&text_view),
                private: from.is_none() && private && secret.is_active(),
                from,
            };
            app.start_thread(channel, draft);
        });
        dialog.present(Some(&self.window));
        name.grab_focus();
    }

    fn start_thread(self: &Rc<Self>, channel: Snowflake, draft: ThreadDraft) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        let content = self.expanded_text(&draft.text);
        let sent = draft.clone();
        self.spawn(
            async move { threads::start(&http, &store, channel, sent.from, &sent.name, sent.private, &content).await },
            move |app, result| match result {
                Ok((id, failed)) => {
                    app.open_thread(id);
                    if let Some(error) = failed {
                        // The thread is there: its message waits in the box.
                        app.set_composer_text(&draft.text);
                        app.set_status(&format!("The first message was not sent: {}", threads::failure(&error, false)));
                    }
                }
                Err(error) => {
                    app.set_status(&threads::failure(&error, false));
                    app.new_thread_dialog(channel, Some(draft));
                }
            },
        );
    }

    /// Writes a post for a forum. What was typed before and not posted is
    /// there again.
    pub(crate) fn new_post_dialog(self: &Rc<Self>, forum: Snowflake) {
        let Some((account, _, store)) = self.active() else {
            return;
        };
        let known = store.read(|state| Some((state.channels.get(&forum)?.clone(), state.can_manage_threads(forum))));
        let Some((channel, moderator)) = known else {
            return;
        };
        let key = (account, forum);
        let draft = POSTS.with_borrow(|posts| posts.get(&key).cloned()).unwrap_or_else(|| PostDraft {
            text: channel.template.clone().unwrap_or_default(),
            ..PostDraft::default()
        });

        let dialog = adw::Dialog::new();
        dialog.set_title("New Post");
        dialog.set_content_width(560);
        dialog.set_content_height(560);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("New Post", &channel.display_name())));
        let send = gtk::Button::with_label("Post");
        send.add_css_class("suggested-action");
        header.pack_end(&send);

        let page = gtk::Box::new(gtk::Orientation::Vertical, 6);
        page.set_margin_top(6);
        page.set_margin_bottom(18);
        page.set_margin_start(18);
        page.set_margin_end(18);
        page.append(&caption("Title"));
        let title = gtk::Entry::new();
        title.set_max_length(NAME_LIMIT as i32);
        title.set_text(&draft.title);
        page.append(&title);
        page.append(&caption("Message"));
        let (text, text_scroll) = text_box(&draft.text, 160);
        text_scroll.set_vexpand(true);
        page.append(&text_scroll);

        let must_tag = channel.flags & Channel::REQUIRE_TAG != 0;
        let tags: Vec<_> = channel.available_tags.iter().filter(|tag| moderator || !tag.moderated).collect();
        let mut toggles: Vec<(Snowflake, gtk::ToggleButton)> = Vec::new();
        if !tags.is_empty() {
            page.append(&caption(if must_tag { "Tags (at least one)" } else { "Tags" }));
            let wrap = adw::WrapBox::new();
            wrap.set_child_spacing(6);
            wrap.set_line_spacing(6);
            for tag in tags {
                let toggle = self.tag_toggle(tag);
                toggle.set_active(draft.tags.contains(&tag.id));
                wrap.append(&toggle);
                toggles.push((tag.id, toggle));
            }
            page.append(&wrap);
        }

        let files_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        page.append(&files_box);
        let attach = gtk::Button::with_label("Attach Files…");
        attach.set_halign(gtk::Align::Start);
        attach.set_margin_top(6);
        page.append(&attach);
        let problem = paragraph("", &["error"]);
        problem.set_visible(false);
        page.append(&problem);

        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&page));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&scroll));
        dialog.set_child(Some(&view));

        let form = Rc::new(PostForm {
            key,
            must_tag: must_tag && !toggles.is_empty(),
            dialog: dialog.downgrade(),
            title: title.clone(),
            text: text.clone(),
            toggles,
            files: RefCell::new(draft.files),
            files_box,
            send: send.clone(),
            problem,
        });
        form.fill_files();
        form.check();

        let weak = Rc::downgrade(&form);
        let check = move || {
            if let Some(form) = weak.upgrade() {
                form.check();
            }
        };
        let changed = check.clone();
        title.connect_changed(move |_| changed());
        let changed = check.clone();
        text.buffer().connect_changed(move |_| changed());
        for (_, toggle) in &form.toggles {
            let changed = check.clone();
            toggle.connect_toggled(move |_| changed());
        }

        let (app, target) = (self.clone(), Rc::downgrade(&form));
        attach.connect_clicked(move |_| {
            let chooser = gtk::FileDialog::new();
            chooser.set_title("Attach Files");
            let (app, target) = (app.clone(), target.clone());
            crate::file_picker::open_multiple(&chooser, Some(&app.window.clone()), move |result| {
                if let (Ok(files), Some(form)) = (result, target.upgrade()) {
                    form.add_files(&app, files);
                }
            });
        });
        // Files dropped on the dialog, and pictures or files pasted.
        let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
        drop.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (app, target) = (self.clone(), Rc::downgrade(&form));
        drop.connect_drop(move |_, value, _, _| {
            let (Ok(list), Some(form)) = (value.get::<gtk::gdk::FileList>(), target.upgrade()) else {
                return false;
            };
            form.add_files(&app, list.files());
            true
        });
        view.add_controller(drop);
        let (app, target) = (self.clone(), Rc::downgrade(&form));
        text.connect_paste_clipboard(move |view| {
            let clipboard = view.clipboard();
            if !clipboard.formats().contains_type(gtk::gdk::Texture::static_type())
                || clipboard.formats().contains_type(glib::Type::STRING)
            {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let (app, target) = (app.clone(), target.clone());
            glib::spawn_future_local(async move {
                let Ok(Some(texture)) = clipboard.read_texture_future().await else {
                    return;
                };
                let png = gtk::gio::spawn_blocking(move || texture.save_to_png_bytes().to_vec()).await;
                if let (Ok(png), Some(form)) = (png, target.upgrade()) {
                    form.add_file(&app, "image.png".to_owned(), png);
                }
            });
        });

        let app = self.clone();
        let target = Rc::downgrade(&form);
        send.connect_clicked(move |_| {
            if let Some(form) = target.upgrade() {
                app.make_post(&form);
            }
        });
        // The dialog holds the form; closed without posting, what was typed
        // is kept for the next time.
        let held = RefCell::new(Some(form));
        dialog.connect_closed(move |_| {
            if let Some(form) = held.take() {
                form.keep();
            }
        });
        dialog.present(Some(&self.window));
        title.grab_focus();
    }

    fn make_post(self: &Rc<Self>, form: &Rc<PostForm>) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        if account != form.key.0 {
            return;
        }
        let draft = form.draft();
        // Kept until it is made: the dialog may be closed meanwhile.
        form.keep();
        form.busy(true);
        let content = self.expanded_text(&draft.text);
        let (key, dialog) = (form.key, glib::SendWeakRef::from(form.dialog.clone()));
        let (send, problem) = (glib::SendWeakRef::from(form.send.downgrade()), glib::SendWeakRef::from(form.problem.downgrade()));
        self.spawn(
            async move {
                let files = draft.files.into_iter().map(|(name, bytes)| (name, bytes.to_vec())).collect();
                threads::post(&http, &store, key.1, &draft.title, &content, draft.tags, files).await
            },
            move |app, result| match result {
                Ok(id) => {
                    if let Some(dialog) = dialog.upgrade() {
                        dialog.close();
                    }
                    POSTS.with_borrow_mut(|posts| posts.remove(&key));
                    app.open_thread(id);
                }
                Err(error) => {
                    let words = threads::failure(&error, true);
                    match (send.upgrade(), problem.upgrade()) {
                        (Some(send), Some(problem)) => {
                            send.set_label("Post");
                            send.set_sensitive(true);
                            problem.set_label(&words);
                            problem.set_visible(true);
                        }
                        _ => app.set_status(&format!("Your post was not made: {words}")),
                    }
                }
            },
        );
    }
}

/// The New Post dialog.
struct PostForm {
    key: (AccountId, Snowflake),
    must_tag: bool,
    dialog: glib::WeakRef<adw::Dialog>,
    title: gtk::Entry,
    text: gtk::TextView,
    toggles: Vec<(Snowflake, gtk::ToggleButton)>,
    files: RefCell<Vec<(String, Arc<Vec<u8>>)>>,
    files_box: gtk::Box,
    send: gtk::Button,
    problem: gtk::Label,
}

impl PostForm {
    fn draft(&self) -> PostDraft {
        PostDraft {
            title: self.title.text().to_string(),
            text: text_of(&self.text),
            tags: self.toggles.iter().filter(|(_, toggle)| toggle.is_active()).map(|(id, _)| *id).collect(),
            files: self.files.borrow().clone(),
        }
    }

    fn keep(&self) {
        POSTS.with_borrow_mut(|posts| posts.insert(self.key, self.draft()));
    }

    /// Whether it can be posted as it is; no more tags than Discord takes.
    fn check(&self) {
        let draft = self.draft();
        let full = draft.tags.len() >= MOST_TAGS;
        for (_, toggle) in &self.toggles {
            toggle.set_sensitive(!full || toggle.is_active());
        }
        self.problem.set_visible(false);
        self.send.set_sensitive(may_post(&draft, self.must_tag));
    }

    fn busy(&self, busy: bool) {
        self.send.set_sensitive(!busy);
        self.send.set_label(if busy { "Posting…" } else { "Post" });
        self.problem.set_visible(false);
    }

    fn say(&self, words: &str) {
        self.problem.set_label(words);
        self.problem.set_visible(true);
    }

    fn add_file(self: &Rc<Self>, app: &Rc<AppState>, name: String, bytes: Vec<u8>) {
        if self.files.borrow().len() >= MOST_FILES {
            self.say("A post can carry at most 10 files.");
            return;
        }
        if bytes.len() > app.upload_limit() {
            self.say(&format!("{name} is too large to upload here."));
            return;
        }
        self.files.borrow_mut().push((name, Arc::new(bytes)));
        self.fill_files();
        self.check();
    }

    fn add_files(self: &Rc<Self>, app: &Rc<AppState>, files: Vec<gtk::gio::File>) {
        for file in files {
            let name = file.basename().map_or_else(|| "file".to_owned(), |name| name.to_string_lossy().into_owned());
            let (app, target) = (app.clone(), Rc::downgrade(self));
            file.load_contents_async(gtk::gio::Cancellable::NONE, move |result| {
                let Some(form) = target.upgrade() else { return };
                match result {
                    Ok((bytes, _)) => form.add_file(&app, name, bytes.to_vec()),
                    Err(error) => form.say(&format!("Could not read {name}: {error}")),
                }
            });
        }
    }

    fn fill_files(self: &Rc<Self>) {
        clear_box(&self.files_box);
        for (index, (name, bytes)) in self.files.borrow().iter().enumerate() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
            let name = label(name, &[]);
            name.set_hexpand(true);
            row.append(&name);
            row.append(&label(&glib::format_size(bytes.len() as u64), &["caption", "dim-label"]));
            let remove = icon_button("window-close-symbolic", "Remove");
            let target = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(form) = target.upgrade() {
                    form.files.borrow_mut().remove(index);
                    form.fill_files();
                    form.check();
                }
            });
            row.append(&remove);
            self.files_box.append(&row);
        }
    }
}

/// A post needs a title, something in it, and a tag where the forum says so.
fn may_post(draft: &PostDraft, must_tag: bool) -> bool {
    !draft.title.trim().is_empty()
        && (!draft.text.trim().is_empty() || !draft.files.is_empty())
        && (!must_tag || !draft.tags.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_needs_a_title_a_message_and_the_tag_asked_for() {
        let mut draft = PostDraft { title: "Hello".to_owned(), ..PostDraft::default() };
        assert!(!may_post(&draft, false), "nothing in it");
        draft.text = " \n".to_owned();
        assert!(!may_post(&draft, false), "only spaces");
        draft.files.push(("a.png".to_owned(), Arc::default()));
        assert!(may_post(&draft, false), "a picture is enough");
        assert!(!may_post(&draft, true), "a tag is asked for");
        draft.tags.push(Snowflake::new(1));
        assert!(may_post(&draft, true));
        draft.title = "  ".to_owned();
        assert!(!may_post(&draft, true), "no title");
    }
}
