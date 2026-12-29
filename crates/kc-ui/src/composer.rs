//! The message composer: sending, replies, edits, uploads, typing
//! notifications, the emoji and GIF pickers, and autocomplete.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::{Outgoing, cdn};
use kc_state::ChannelType;

use crate::app::TYPING_THROTTLE;
use crate::session::{Command, Upload};
use crate::emoji_list::{Emoji, EmojiList};
use crate::shell::AppState;
use crate::widgets::{clear_box, clear_list, label, paragraph};

/// Emoji size in the picker, when drawn in Discord's art.
const PICKER_EMOJI_SIZE: i32 = 28;
const MIB: usize = 1024 * 1024;
/// Rows offered by autocomplete.
const COMPLETIONS: usize = 8;
/// How many tiles to render per scroll page. Discord's GIF endpoints return a
/// single (cursor-less) batch, so "load more on scroll" renders that batch
/// incrementally rather than building every tile up front.
const GIF_PAGE: usize = 20;

/// Receives a server emoji chosen in the picker: `(id, name, animated)`.
pub(crate) type PickCustom = Rc<dyn Fn(Snowflake, &str, bool)>;

/// A guild name and its `(id, name, animated)` emoji, for the picker.
type EmojiGroup = (String, Vec<(Snowflake, String, bool)>);

/// Everything needed to send a message, kept so a failed one can be retried.
#[derive(Clone)]
pub(crate) struct OutgoingDraft {
    pub content: String,
    pub reply_to: Option<Snowflake>,
    pub mention_reply: bool,
    pub uploads: Vec<Upload>,
}

/// One autocomplete suggestion.
pub(crate) struct Completion {
    /// Shown in the list.
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) icon: Option<String>,
    /// A standard emoji shown instead of an icon.
    pub(crate) glyph: Option<String>,
    /// Text placed in the composer.
    pub(crate) display: String,
    /// What `display` becomes when the message is sent.
    pub(crate) raw: String,
    /// The buffer range `display` replaces; `None` for the `@`/`#`/`:`
    /// word at the cursor.
    pub(crate) span: Option<(i32, i32)>,
    /// Whether a space follows what is put in.
    pub(crate) trail: bool,
}

/// The most emoji the picker's Frequently Used section may show.
pub(crate) const FREQUENT_EMOJI_MAX: u32 = 80;

/// Emoji size in the composer, drawn in Discord's art.
const COMPOSER_EMOJI: i32 = 20;

/// Corrections offered for a misspelled word.
const SPELL_SUGGESTIONS: usize = 5;

/// Typing paused this long starts a new undo step.
const UNDO_PAUSE: Duration = Duration::from_secs(1);
/// Undo steps kept.
const UNDO_LIMIT: usize = 200;

/// The composer's text at one point (emoji as text), and where the cursor
/// was, in characters of that text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Insert,
    Delete,
}

/// The composer's own undo history. GTK's records text but not the emoji
/// images put in place of typed emoji, so undoing through it duplicates
/// them; this one works on the message text, which drawing emoji as images
/// never changes.
#[derive(Debug, Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    current: Snapshot,
    /// The single-character edits being grouped into one step, and when the
    /// last one happened.
    typing: Option<(Edit, Instant)>,
}

impl History {
    /// Takes in the text after an edit. Typing (or deleting) character by
    /// character is one step until a pause, a switch between typing and
    /// deleting, or the end of a word; anything else is a step of its own.
    fn record(&mut self, now: Snapshot, at: Instant) {
        if now.text == self.current.text {
            self.current.cursor = now.cursor;
            return;
        }
        let before = self.current.text.chars().count();
        let after = now.text.chars().count();
        let edit = if after > before {
            Edit::Insert
        } else {
            Edit::Delete
        };
        let single = before.abs_diff(after) == 1;
        let continues = single
            && self.typing.is_some_and(|(kind, last)| {
                kind == edit && at.saturating_duration_since(last) < UNDO_PAUSE
            });
        let word_end = edit == Edit::Insert
            && now
                .text
                .chars()
                .nth(now.cursor.saturating_sub(1))
                .is_some_and(char::is_whitespace);
        let previous = std::mem::replace(&mut self.current, now);
        if !continues {
            self.undo.push(previous);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = (single && !word_end).then_some((edit, at));
    }

    fn undo(&mut self) -> Option<Snapshot> {
        let previous = self.undo.pop()?;
        self.redo
            .push(std::mem::replace(&mut self.current, previous.clone()));
        self.typing = None;
        Some(previous)
    }

    fn redo(&mut self) -> Option<Snapshot> {
        let next = self.redo.pop()?;
        self.undo
            .push(std::mem::replace(&mut self.current, next.clone()));
        self.typing = None;
        Some(next)
    }
}

/// Text between two iterators, emoji images turned back into their emoji.
fn expanded_text(start: &gtk::TextIter, end: &gtk::TextIter) -> String {
    let slice = start.slice(end);
    if !slice.contains('\u{fffc}') {
        return slice.to_string();
    }
    let mut out = String::with_capacity(slice.len());
    let mut iter = *start;
    for c in slice.chars() {
        if c == '\u{fffc}' {
            if let Some(emoji) = iter
                .paintable()
                .and_downcast::<crate::discord_emoji::EmojiPaintable>()
            {
                out.push_str(&emoji.emoji());
            }
        } else {
            out.push(c);
        }
        iter.forward_char();
    }
    out
}

/// Puts the selection on the clipboard with its emoji images as text.
/// False (doing nothing) when it has none, so the view copies as usual.
fn copy_with_emoji(view: &gtk::TextView) -> bool {
    let Some((start, end)) = view.buffer().selection_bounds() else {
        return false;
    };
    if !start.slice(&end).contains('\u{fffc}') {
        return false;
    }
    view.clipboard().set_text(&expanded_text(&start, &end));
    true
}

thread_local! {
    /// The next send was confirmed despite repeating a message across
    /// channels.
    static REPEAT_CONFIRMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How the next send goes out if it is too long for one message, as
    /// chosen in [`AppState::ask_how_to_send`].
    static LONG_SEND: std::cell::Cell<Option<LongSend>> = const { std::cell::Cell::new(None) };
    /// Pasted pictures still being made into files, and whether Enter was
    /// pressed meanwhile: the message goes with them, not ahead of them.
    static PICTURES_COMING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SEND_WITH_THEM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How a text too long for one message is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LongSend {
    Messages,
    File,
}

/// Why a long text cannot go as a file or as several messages, if so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LongSendLimits {
    /// The second part would be refused.
    slowmode: bool,
    may_attach: bool,
    /// Ten files are attached already.
    files_full: bool,
}

impl LongSendLimits {
    fn allows(self, how: LongSend) -> bool {
        match how {
            LongSend::Messages => !self.slowmode,
            LongSend::File => self.may_attach && !self.files_full,
        }
    }

    /// Said in the question when only one way (or none) is left.
    fn reason(self) -> &'static str {
        match (self.slowmode, self.may_attach, self.files_full) {
            (true, true, false) => " Slowmode is on here, so it can't be split.",
            (true, false, _) => " Slowmode is on here, so it can't be split, and you can't attach files here.",
            (true, true, true) => " Slowmode is on here, so it can't be split, and there is no room for another file.",
            (false, false, _) => " You can't attach files here.",
            (false, true, true) => " There is no room for another file.",
            (false, true, false) => "",
        }
    }
}

/// The name Discord gives a long message sent as a file.
const LONG_MESSAGE_FILE: &str = "message.txt";

thread_local! {
    /// The composer's undo history.
    static HISTORY: std::cell::RefCell<History> = std::cell::RefCell::new(History::default());
    /// Set while the composer is changed in ways the history must not
    /// record (drawing emoji, undoing, text put there by the app).
    static COMPOSER_QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The misspelled word a correction menu is open for: its buffer range
    /// and text.
    static SPELL_TARGET: std::cell::RefCell<Option<(usize, usize, String)>> = const { std::cell::RefCell::new(None) };
    /// The suggestions showing only hint (option names after a command):
    /// Enter sends rather than taking one.
    static COMPLETION_HINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A `:` was just typed (it may close a `:shortcode:`).
    static COLON_TYPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A redraw of the composer's emoji is queued.
    static COMPOSER_EMOJI_QUEUED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `display -> raw` pairs for mentions and emoji inserted through
    /// autocomplete or the picker, applied when the message is sent.
    static TOKENS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static COMPLETIONS_SHOWN: std::cell::RefCell<Vec<Completion>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl AppState {
    pub(crate) fn connect_composer(self: &Rc<Self>) {
        // Copies of pictures from sends a previous run never finished.
        if let Some(directory) = pending_directory() {
            let _ = std::fs::remove_dir_all(directory);
        }
        // GTK's undo cannot follow emoji drawn as images; ours does.
        self.composer.buffer().set_enable_undo(false);
        // Right-clicking a misspelled word offers its corrections.
        self.connect_spelling_menu();
        // A typed `:` may close a `:shortcode:`.
        self.composer
            .buffer()
            .connect_insert_text(|_, _, text| {
                if text == ":" && !COMPOSER_QUIET.get() {
                    COLON_TYPED.set(true);
                }
            });
        let app = self.clone();
        self.composer.buffer().connect_changed(move |_| {
            app.on_composer_changed();
        });

        let keys = gtk::EventControllerKey::new();
        let app = self.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::Key;
            let completing = app.completion.is_visible();
            let control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
            let shift = modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK);
            match key {
                Key::z | Key::Z if control => {
                    app.undo_composer(shift);
                    glib::Propagation::Stop
                }
                Key::y | Key::Y if control => {
                    app.undo_composer(true);
                    glib::Propagation::Stop
                }
                Key::Return | Key::KP_Enter => {
                    if modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                        return glib::Propagation::Proceed;
                    }
                    if completing && !COMPLETION_HINT.get() {
                        app.accept_completion();
                    } else {
                        app.completion.popdown();
                        app.send_current();
                    }
                    glib::Propagation::Stop
                }
                Key::Tab if completing => {
                    app.accept_completion();
                    glib::Propagation::Stop
                }
                Key::Up | Key::Down if completing => {
                    app.move_completion(if key == Key::Up { -1 } else { 1 });
                    glib::Propagation::Stop
                }
                Key::Up if app.composer_text().is_empty() => {
                    app.edit_last_own();
                    glib::Propagation::Stop
                }
                Key::Escape => {
                    if completing {
                        app.completion.popdown();
                    } else {
                        app.cancel_context();
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.composer.add_controller(keys);

        // Copying or cutting text with emoji images copies the emoji (the
        // view's own copy would drop them).
        self.composer.connect_copy_clipboard(|view| {
            if copy_with_emoji(view) {
                view.stop_signal_emission_by_name("copy-clipboard");
            }
        });
        self.composer.connect_cut_clipboard(|view| {
            if copy_with_emoji(view) {
                view.buffer().delete_selection(true, view.is_editable());
                view.stop_signal_emission_by_name("cut-clipboard");
            }
        });

        paste_what_is_not_text(&self.composer);

        // Pasting files copied in a file manager attaches them (rather
        // than their paths), and pasting an image attaches it.
        let app = self.clone();
        self.composer.connect_paste_clipboard(move |view| {
            let copied = crate::platform::copied_files();
            if !copied.is_empty() {
                view.stop_signal_emission_by_name("paste-clipboard");
                app.attach_files(copied.iter().map(gtk::gio::File::for_path).collect());
                return;
            }
            let clipboard = view.clipboard();
            let formats = clipboard.formats();
            if formats.contains_type(gtk::gdk::FileList::static_type()) {
                view.stop_signal_emission_by_name("paste-clipboard");
                let app = app.clone();
                let view = view.clone();
                clipboard.read_value_async(
                    gtk::gdk::FileList::static_type(),
                    glib::Priority::DEFAULT,
                    gtk::gio::Cancellable::NONE,
                    move |result| {
                        let files = result
                            .ok()
                            .and_then(|value| value.get::<gtk::gdk::FileList>().ok())
                            .map(|list| list.files())
                            .unwrap_or_default();
                        // Links copied from a browser can arrive as a URI
                        // list too: those paste as text.
                        if !files.is_empty() && files.iter().all(|file| file.path().is_some()) {
                            app.attach_files(files);
                        } else {
                            paste_text(&view);
                        }
                    },
                );
                return;
            }
            if !formats.contains_type(gtk::gdk::Texture::static_type()) {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let app = app.clone();
            clipboard.read_texture_async(gtk::gio::Cancellable::NONE, move |result| {
                if let Ok(Some(texture)) = result {
                    app.add_picture(texture);
                }
            });
        });
        self.connect_file_drop();

        let app = self.clone();
        self.context_cancel
            .connect_clicked(move |_| app.cancel_context());
        self.context_ping.connect_toggled(|toggle| {
            toggle.set_label(if toggle.is_active() { "@ ON" } else { "@ OFF" });
        });

        // The "+" menu: files, a poll (and more to come).
        let app = self.clone();
        self.attach_button.connect_clicked(move |button| app.show_plus_menu(button));
        let app = self.clone();
        self.send_button.connect_clicked(move |_| {
            app.send_current();
            app.composer.grab_focus();
        });

        let app = self.clone();
        self.completion_list.connect_row_activated(move |_, _| {
            app.accept_completion();
        });

        self.build_emoji_picker();
        self.build_gif_picker();
    }

    /// The composer's text, emoji drawn as images turned back into text.
    pub(crate) fn composer_text(&self) -> String {
        let buffer = self.composer.buffer();
        expanded_text(&buffer.start_iter(), &buffer.end_iter())
    }

    /// The composer's text with one character per buffer position (an emoji
    /// drawn as an image is U+FFFC), so offsets in it are buffer offsets.
    fn composer_positions(&self) -> String {
        let buffer = self.composer.buffer();
        buffer
            .slice(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string()
    }

    fn composer_snapshot(&self) -> Snapshot {
        let buffer = self.composer.buffer();
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        Snapshot {
            text: self.composer_text(),
            cursor: expanded_text(&buffer.start_iter(), &cursor).chars().count(),
        }
    }

    /// The right-click menu for misspelled words: corrections (click one to
    /// use it) and Add to Dictionary. Elsewhere the usual menu shows.
    fn connect_spelling_menu(self: &Rc<Self>) {
        let actions = gtk::gio::SimpleActionGroup::new();
        let replace = gtk::gio::SimpleAction::new("replace", Some(glib::VariantTy::STRING));
        let app = self.clone();
        replace.connect_activate(move |_, value| {
            let Some(word) = value.and_then(|value| value.get::<String>()) else {
                return;
            };
            let Some((start, end, misspelled)) = SPELL_TARGET.take() else {
                return;
            };
            let buffer = app.composer.buffer();
            let mut from = buffer.iter_at_offset(start as i32);
            let mut to = buffer.iter_at_offset(end as i32);
            // Only if the word is still where it was.
            if from.slice(&to) != misspelled {
                return;
            }
            buffer.delete(&mut from, &mut to);
            buffer.insert(&mut from, &word);
            buffer.place_cursor(&from);
        });
        actions.add_action(&replace);
        let add = gtk::gio::SimpleAction::new("add", None);
        let app = self.clone();
        add.connect_activate(move |_, _| {
            if let Some((_, _, word)) = SPELL_TARGET.take() {
                crate::spelling::add_word(&word);
                app.recheck_spelling();
            }
        });
        actions.add_action(&add);
        self.composer.insert_action_group("spell", Some(&actions));

        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_SECONDARY);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = self.clone();
        click.connect_pressed(move |gesture, _, x, y| {
            if let Some(menu) = app.spelling_menu(x, y) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                menu.popup();
            }
        });
        self.composer.add_controller(click);
    }

    /// The corrections menu (not yet shown) for the misspelled word at
    /// `x, y`, if there is one there.
    pub(crate) fn spelling_menu(self: &Rc<Self>, x: f64, y: f64) -> Option<gtk::PopoverMenu> {
        if !crate::spelling::enabled() {
            return None;
        }
        let view = &self.composer;
        let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let iter = view.iter_at_location(bx, by)?;
        let offset = iter.offset().max(0) as usize;
        let text = self.composer_positions();
        let (start, end) = crate::spelling::misspelled_spans(&text)
            .into_iter()
            .find(|(start, end)| (*start..*end).contains(&offset))?;
        let word: String = text.chars().skip(start).take(end - start).collect();

        let corrections = gtk::gio::Menu::new();
        let found = crate::spelling::suggestions(&word, SPELL_SUGGESTIONS);
        if found.is_empty() {
            // No action: shown greyed out.
            corrections.append(Some("No Suggestions"), Some("spell.none"));
        }
        for suggestion in &found {
            let item = gtk::gio::MenuItem::new(Some(suggestion), None);
            item.set_action_and_target_value(Some("spell.replace"), Some(&suggestion.to_variant()));
            corrections.append_item(&item);
        }
        let menu = gtk::gio::Menu::new();
        menu.append_section(None, &corrections);
        let more = gtk::gio::Menu::new();
        more.append(Some("Add to Dictionary"), Some("spell.add"));
        menu.append_section(None, &more);
        SPELL_TARGET.set(Some((start, end, word)));

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(view);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|popover| {
            // After the chosen item's action has run.
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        Some(popover)
    }

    /// Turns a `:shortcode:` just closed at the cursor into its emoji (an
    /// undo step of its own, so Ctrl+Z gets the shortcode back).
    fn close_shortcode(self: &Rc<Self>) {
        let buffer = self.composer.buffer();
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let before = buffer.slice(&buffer.start_iter(), &cursor, true);
        let Some((emoji, length)) = closed_shortcode(&before) else {
            return;
        };
        let mut start = buffer.iter_at_offset(cursor.offset() - length as i32);
        let mut end = cursor;
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, emoji);
        self.completion.popdown();
    }

    /// Puts `text` in the composer as the app (a draft, a message to edit, a
    /// cleared box): a fresh start for undo.
    pub(crate) fn set_composer_text(&self, text: &str) {
        let buffer = self.composer.buffer();
        COMPOSER_QUIET.set(true);
        buffer.set_text(text);
        COMPOSER_QUIET.set(false);
        let now = self.composer_snapshot();
        HISTORY.with_borrow_mut(|history| {
            *history = History {
                current: now,
                ..History::default()
            }
        });
    }

    /// Undoes (or redoes) the last step of typing in the composer.
    pub(crate) fn undo_composer(self: &Rc<Self>, redo: bool) {
        let step = HISTORY.with_borrow_mut(|history| {
            if redo {
                history.redo()
            } else {
                history.undo()
            }
        });
        let Some(step) = step else {
            return;
        };
        let buffer = self.composer.buffer();
        COMPOSER_QUIET.set(true);
        buffer.set_text(&step.text);
        // Placed while the text is still plain, so the offset is right; the
        // emoji become images just after and the cursor moves with them.
        buffer.place_cursor(&buffer.iter_at_offset(step.cursor as i32));
        COMPOSER_QUIET.set(false);
        self.composer.scroll_mark_onscreen(&buffer.get_insert());
    }

    /// Redraws the composer's emoji (soon, once): typed emoji become Discord's
    /// art while it is on, and back into text when it is off.
    pub(crate) fn queue_composer_emoji(self: &Rc<Self>) {
        if COMPOSER_EMOJI_QUEUED.replace(true) {
            return;
        }
        let app = self.clone();
        glib::idle_add_local_once(move || {
            COMPOSER_EMOJI_QUEUED.set(false);
            app.redraw_composer_emoji();
        });
    }

    fn redraw_composer_emoji(self: &Rc<Self>) {
        // Same text either way: nothing for the undo history.
        let was_quiet = COMPOSER_QUIET.replace(true);
        self.swap_composer_emoji();
        COMPOSER_QUIET.set(was_quiet);
    }

    fn swap_composer_emoji(self: &Rc<Self>) {
        let buffer = self.composer.buffer();
        let text = self.composer_positions();
        if !crate::discord_emoji::active() {
            if !text.contains('\u{fffc}') {
                return;
            }
            let mut iter = buffer.start_iter();
            let mut drawn = Vec::new();
            for c in text.chars() {
                if c == '\u{fffc}'
                    && let Some(emoji) = iter
                        .paintable()
                        .and_downcast::<crate::discord_emoji::EmojiPaintable>()
                {
                    drawn.push((iter.offset(), emoji.emoji()));
                }
                iter.forward_char();
            }
            for (offset, emoji) in drawn.into_iter().rev() {
                let mut start = buffer.iter_at_offset(offset);
                let mut end = buffer.iter_at_offset(offset + 1);
                buffer.delete(&mut start, &mut end);
                buffer.insert(&mut start, &emoji);
            }
            return;
        }
        let mut offset = 0;
        let mut found = Vec::new();
        for segment in crate::discord_emoji::split(&text) {
            match segment {
                crate::discord_emoji::Segment::Text(text) => offset += text.chars().count(),
                crate::discord_emoji::Segment::Emoji(emoji) => {
                    let length = emoji.chars().count();
                    found.push((offset as i32, length as i32, emoji));
                    offset += length;
                }
            }
        }
        // From the end, so earlier offsets stay right.
        for (offset, length, emoji) in found.into_iter().rev() {
            let app = self.clone();
            let Some(picture) =
                crate::discord_emoji::paintable(&emoji, COMPOSER_EMOJI, move || {
                    app.queue_composer_emoji()
                })
            else {
                continue;
            };
            let mut start = buffer.iter_at_offset(offset);
            let mut end = buffer.iter_at_offset(offset + length);
            buffer.delete(&mut start, &mut end);
            buffer.insert_paintable(&mut start, &picture);
        }
    }

    pub(crate) fn insert_composer_text(&self, text: &str) {
        self.composer.buffer().insert_at_cursor(text);
        self.composer.grab_focus();
    }

    /// Re-underlines misspelled words in the composer. Clears the marks when
    /// spell checking is off. Called on every edit and when the setting or the
    /// dictionary changes.
    pub(crate) fn recheck_spelling(&self) {
        let buffer = self.composer.buffer();
        let tag = buffer
            .tag_table()
            .lookup("kc-misspelled")
            .or_else(|| {
                buffer.create_tag(
                    Some("kc-misspelled"),
                    &[("underline", &gtk::pango::Underline::Error)],
                )
            })
            .expect("the misspelled tag");
        buffer.remove_tag(&tag, &buffer.start_iter(), &buffer.end_iter());
        if !crate::spelling::enabled() {
            return;
        }
        let text = self.composer_positions();
        for (start, end) in crate::spelling::misspelled_spans(&text) {
            let (Ok(start), Ok(end)) = (i32::try_from(start), i32::try_from(end)) else {
                continue;
            };
            buffer.apply_tag(
                &tag,
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
        }
    }

    /// Updates the composer for the selected channel: placeholder text,
    /// whether sending is allowed, and the reply/edit bar.
    /// The message box's "+" menu.
    fn show_plus_menu(self: &Rc<Self>, button: &gtk::Button) {
        let popover = gtk::Popover::new();
        popover.set_parent(button);
        popover.set_position(gtk::PositionType::Top);
        popover.set_has_arrow(false);
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        items.add_css_class("kc-menu");
        items.set_width_request(200);
        let add = |icon: &str, text: &str, enabled: bool, action: Box<dyn Fn(&Rc<AppState>)>| {
            let item = crate::menu::menu_item(text, false);
            if let Some(label) = item.child() {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                row.append(&gtk::Image::from_icon_name(icon));
                item.set_child(Some(&row));
                row.append(&label);
            }
            item.set_sensitive(enabled);
            let app = self.clone();
            let menu = popover.clone();
            item.connect_clicked(move |_| {
                menu.popdown();
                action(&app);
            });
            items.append(&item);
        };
        add("document-open-symbolic", "Upload a File", true, Box::new(|app| app.choose_files()));
        add(
            crate::widgets::first_icon(&["view-list-bullet-symbolic", "view-list-symbolic"]),
            "Create Poll",
            self.can_make_polls(),
            Box::new(|app| app.show_create_poll()),
        );
        let may_start = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                Some(session.store.read(|state| state.can_start_thread(channel) || state.can_start_private_thread(channel)))
            })
            .flatten()
            .unwrap_or(false);
        // Not in a DM or a thread, where there are none to start.
        if may_start {
            add(
                crate::widgets::first_icon(&["kc-threads-symbolic", "chat-bubbles-text-symbolic"]),
                "Create Thread",
                true,
                Box::new(|app| {
                    if let Some(channel) = app.with_session(|session| session.selected_channel).flatten() {
                        app.new_thread_dialog(channel, None);
                    }
                }),
            );
        }
        add(
            crate::widgets::first_icon(&["sticker-symbolic", "face-smile-big-symbolic", "emoji-symbols-symbolic", "face-smile-symbolic"]),
            "Stickers",
            self.with_session(|session| {
                let channel = session.selected_channel?;
                Some(session.store.read(|state| state.can_send(channel)))
            })
            .flatten()
            .unwrap_or(false),
            Box::new(|app| {
                let anchor = app.attach_button.clone().upcast::<gtk::Widget>();
                let _ = app.show_sticker_picker(&anchor);
            }),
        );
        add(
            "audio-input-microphone-symbolic",
            "Record Voice Message",
            self.can_send_voice_messages(),
            Box::new(|app| app.record_voice_message()),
        );
        add(
            crate::widgets::first_icon(&[
                "applications-games-symbolic",
                "input-gaming-symbolic",
                "starred-symbolic",
            ]),
            "Start an Activity",
            self.channel_place().is_some(),
            Box::new(|app| {
                let anchor = app.attach_button.clone().upcast::<gtk::Widget>();
                app.show_activities_here(&anchor);
            }),
        );
        popover.set_child(Some(&items));
        popover.connect_closed(|popover| popover.unparent());
        popover.popup();
    }

    pub(crate) fn render_composer(self: &Rc<Self>) {
        // The right channel's draft in the box (when the channel changed).
        self.sync_draft();
        let info = self.with_session(|session| {
            let channel_id = session.selected_channel?;
            session.store.read(|state| {
                let channel = state.channels.get(&channel_id)?;
                // Nothing can be written in a forum itself, or a kind of
                // channel that is not known.
                if !channel.kind.holds_messages() {
                    return None;
                }
                // A voice channel's chat has a box only while it shows.
                if channel.kind.is_voice() && !channel.kind.is_text() && !self.side_chat.get() {
                    return None;
                }
                let title = state.channel_title(channel);
                let prefix = if channel.is_private() { "@" } else { "#" };
                let context = if let Some(id) = session.editing {
                    Some(("Editing message".to_owned(), false, id))
                } else {
                    session.reply_to.and_then(|id| {
                        let message = state.messages.get(&channel_id)?.get(id)?;
                        let name = state.display_name(channel.guild_id, &message.author);
                        Some((format!("Replying to {name}"), true, id))
                    })
                };
                let mut hint = format!("Message {prefix}{title}");
                if let Some(seconds) = state.slowmode(channel_id) {
                    hint = match session.slowmode_until.get(&channel_id) {
                        Some(until) if *until > Instant::now() => format!(
                            "Slowmode · you can send again in {}",
                            slowmode_text(until.saturating_duration_since(Instant::now()))
                        ),
                        _ => format!(
                            "{hint} · Slowmode {}",
                            slowmode_text(Duration::from_secs(seconds.into()))
                        ),
                    };
                }
                Some((hint, state.can_send(channel_id), context, Self::thread_notice(state, channel_id)))
            })
        });
        let Some((hint, can_send, context, notice)) = info.flatten() else {
            self.composer_area.set_visible(false);
            return;
        };
        self.composer_area.set_visible(true);
        if self.render_request_bar() {
            self.composer_box.set_visible(false);
            self.blocked_label.set_visible(false);
            self.context_bar.set_visible(false);
            return;
        }
        self.composer_box.set_visible(can_send);
        self.blocked_label
            .set_label(notice.unwrap_or("You do not have permission to send messages in this channel."));
        self.blocked_label.set_visible(!can_send || notice.is_some());
        self.composer_hint.set_label(&hint);
        self.composer_hint
            .set_visible(self.composer_text().is_empty());

        match context {
            Some((text, ping, _)) => {
                self.context_label.set_label(&text);
                self.context_ping.set_visible(ping);
                self.context_bar.set_visible(true);
            }
            None => self.context_bar.set_visible(false),
        }
        self.render_upload_tray();
        self.update_composer_corners();
    }

    /// Squares off the composer's top corners when a bar (reply/edit context or
    /// the upload tray) sits directly above it, so the two read as one rounded
    /// box instead of leaving rounded notches at the join.
    fn update_composer_corners(&self) {
        let attached = self.context_bar.is_visible() || self.upload_tray.is_visible();
        if attached {
            self.composer_box.add_css_class("kc-attached");
        } else {
            self.composer_box.remove_css_class("kc-attached");
        }
    }

    fn on_composer_changed(self: &Rc<Self>) {
        if !COMPOSER_QUIET.get() {
            let now = self.composer_snapshot();
            HISTORY.with_borrow_mut(|history| history.record(now, Instant::now()));
        }
        if COLON_TYPED.replace(false) {
            let app = self.clone();
            glib::idle_add_local_once(move || app.close_shortcode());
        }
        let text = self.composer_text();
        self.composer_hint.set_visible(text.is_empty());
        self.update_length_indicator(&text);
        self.note_draft_changed();
        if crate::drafts::loading() {
            // A draft put back, not typing: draw its emoji, nothing else.
            self.queue_composer_emoji();
            return;
        }
        self.queue_composer_emoji();
        self.update_completion();
        self.recheck_spelling();
        // Nothing typed, or a command being typed: the web client sends no
        // typing notice while the text starts with `/` (captures of
        // 2026-12-02).
        if text.trim().is_empty() || text.starts_with('/') {
            return;
        }

        // Typing unseen: no notice goes to Discord.
        if !self.capture.borrow().send_typing {
            return;
        }
        let target = self.with_session_mut(|session| {
            let channel = session.selected_channel?;
            if session.editing.is_some() {
                return None;
            }
            let now = Instant::now();
            let due = session
                .last_typing
                .is_none_or(|last| now.duration_since(last) >= TYPING_THROTTLE);
            if !due {
                return None;
            }
            session.last_typing = Some(now);
            Some(channel)
        });
        if let (Some(Some(channel)), Some((account, http, _))) = (target, self.active()) {
            let _ = self.cmd_tx.try_send(Command::SendTyping {
                account,
                http,
                channel,
            });
            // Discord now shows you typing; so does the typing line.
            if let Some(me) = self
                .with_session(|session| session.user.as_ref().map(|user| user.id))
                .flatten()
            {
                self.note_typing(channel, me);
            }
        }
    }

    // -- sending ---------------------------------------------------------

    /// Time left before slowmode lets the account post in `channel` again.
    pub(crate) fn slowmode_left(&self, channel: Snowflake) -> Option<Duration> {
        self.with_session(|session| session.slowmode_until.get(&channel).copied())
            .flatten()
            .map(|until| until.saturating_duration_since(Instant::now()))
            .filter(|left| !left.is_zero())
    }

    /// Starts `channel`'s slowmode cooldown: `wait` when Discord named one,
    /// else the channel's own slowmode if it applies to the account. The
    /// composer's hint counts it down, once a second.
    fn start_slowmode(self: &Rc<Self>, channel: Snowflake, wait: Option<Duration>) {
        let wait = wait.or_else(|| {
            self.with_session(|session| session.store.read(|state| state.slowmode(channel)))
                .flatten()
                .map(|seconds| Duration::from_secs(seconds.into()))
        });
        let Some(wait) = wait.filter(|wait| !wait.is_zero()) else {
            return;
        };
        self.with_session_mut(|session| {
            session
                .slowmode_until
                .insert(channel, Instant::now() + wait);
        });
        self.render_composer();
        let app = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let running = app.slowmode_left(channel).is_some();
            if !running {
                app.clear_slowmode(channel);
            }
            if app.with_session(|session| session.selected_channel) == Some(Some(channel)) {
                app.render_composer();
            }
            if running {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    fn clear_slowmode(&self, channel: Snowflake) {
        self.with_session_mut(|session| {
            session.slowmode_until.remove(&channel);
        });
    }

    /// The longest message this account can send.
    fn message_limit(&self) -> usize {
        // Nitro (type 2), not Classic or Basic, doubles it.
        let nitro = self
            .with_session(|session| session.user.as_ref().and_then(|user| user.premium_type))
            .flatten()
            == Some(2);
        if nitro { MESSAGE_LIMIT_NITRO } else { MESSAGE_LIMIT }
    }

    /// Shows how close the draft is to the message limit, or how far past
    /// it and into how many messages it will be split.
    fn update_length_indicator(self: &Rc<Self>, typed: &str) {
        let limit = self.message_limit();
        // Mentions and emoji only get longer when sent, so a draft well
        // under half the limit cannot be near it: skip the work.
        let count = if typed.chars().count() * 2 < limit {
            0
        } else {
            self.outgoing_content(typed).chars().count()
        };
        let label = &self.length_label;
        if count + LIMIT_WARNING < limit {
            label.set_visible(false);
            return;
        }
        label.set_visible(true);
        let editing = self.with_session(|session| session.editing.is_some()).unwrap_or(false);
        if count <= limit {
            label.set_text(&(limit - count).to_string());
            label.remove_css_class("kc-length-over");
            label.set_tooltip_text(Some(&format!("{} of {limit} characters left", limit - count)));
            return;
        }
        label.add_css_class("kc-length-over");
        if editing {
            label.set_text(&format!("−{}", count - limit));
            label.set_tooltip_text(Some(&format!(
                "{} characters over the {limit} limit. An edit cannot be split into several messages.",
                count - limit
            )));
            return;
        }
        let parts = split_message(&self.outgoing_content(typed), limit).len();
        label.set_text(&format!("{count}/{limit} ×{parts}"));
        label.set_tooltip_text(Some(&format!(
            "{count} characters is over the {limit} limit: sending asks whether it goes as {parts} messages or as a file."
        )));
    }

    /// The draft as it will be sent: display tokens (`@Name`, `:emoji:`)
    /// swapped for what Discord expects, and `:name:` shortcodes expanded.
    fn outgoing_content(self: &Rc<Self>, typed: &str) -> String {
        let mut content = typed.trim().to_owned();
        // Swap display tokens (`@Name`, `:emoji:`) for what Discord expects.
        TOKENS.with_borrow(|tokens| {
            for (display, raw) in tokens {
                content = content.replace(display, raw);
            }
        });
        self.expanded_text(&content)
    }

    /// `:name:` typed or pasted without the list, as emoji: standard ones,
    /// then this server's (or, with Nitro, any) of that name.
    pub(crate) fn expanded_text(self: &Rc<Self>, content: &str) -> String {
        let server_emoji = self
            .with_session(|session| {
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                let nitro = session.user.as_ref().is_some_and(|user| user.has_nitro());
                session.store.read(|state| {
                    state
                        .sendable_emojis(guild, nitro)
                        .into_iter()
                        .flat_map(|(_, emojis)| emojis)
                        .map(|emoji| (emoji.name.clone(), emoji.mention()))
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default();
        expand_shortcodes(content, &|name| {
            server_emoji
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, mention)| mention.clone())
        })
    }

    /// Asks how to send a text too long for one message; sends it again once
    /// answered. Cancel (also what Enter does, so holding it sends nothing)
    /// leaves the text in the message box.
    fn ask_how_to_send(self: &Rc<Self>, channel: Snowflake, length: usize, parts: usize, limits: LongSendLimits) {
        use libadwaita as adw;
        use adw::prelude::*;
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let limit = self.message_limit();
        let dialog = adw::AlertDialog::new(
            Some("This Message Is Too Long"),
            Some(&format!(
                "It has {length} characters and one message holds {limit}.{}",
                limits.reason()
            )),
        );
        dialog.add_responses(&[
            ("cancel", "Cancel"),
            ("messages", &format!("Send as {parts} Messages")),
            ("file", "Send as a File"),
        ]);
        dialog.set_response_enabled("messages", limits.allows(LongSend::Messages));
        dialog.set_response_enabled("file", limits.allows(LongSend::File));
        dialog.set_response_appearance("file", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            let how = match response {
                "messages" => LongSend::Messages,
                "file" => LongSend::File,
                _ => return,
            };
            // A notification may have opened another channel meanwhile.
            if app.is_open(account, channel) {
                LONG_SEND.set(Some(how));
                app.send_current();
            }
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn send_current(self: &Rc<Self>) {
        if PICTURES_COMING.get() > 0 {
            SEND_WITH_THEM.set(true);
            return;
        }
        let long_send = LONG_SEND.take();
        let typed = self.composer_text();
        let mut content = self.outgoing_content(&typed);

        let Some((channel, editing, reply_to, mut uploads)) = self
            .with_session(|session| {
                Some((
                    session.selected_channel?,
                    session.editing,
                    session.reply_to,
                    session.uploads.clone(),
                ))
            })
            .flatten()
        else {
            return;
        };
        let Some((_, http, _)) = self.active() else {
            return;
        };
        // What a file would hold: names rather than mention codes.
        let mut readable = typed.trim().to_owned();
        // A slash command runs instead of being sent (a built-in one turns
        // into the text to send).
        if editing.is_none() && uploads.is_empty() && content.starts_with('/') {
            match self.send_slash(&content) {
                crate::slash::Sent::Handled => {
                    if self.composer_text().is_empty() {
                        TOKENS.with_borrow_mut(Vec::clear);
                    }
                    return;
                }
                crate::slash::Sent::Text(text) => {
                    readable = text.clone();
                    content = text;
                }
                crate::slash::Sent::NotCommand => {}
            }
        }
        // Remove Link Tracking (Settings → Features), on sending and on
        // editing alike.
        if self.capture.borrow().strip_tracking {
            content = crate::link_tracking::strip_tracking(&content);
            readable = crate::link_tracking::strip_tracking(&readable);
        }
        if content.is_empty() && uploads.is_empty() {
            return;
        }
        // Too long for one message: an edit cannot be split; otherwise it
        // goes as several messages or as a file, as chosen below.
        let limit = self.message_limit();
        // No text (files only) is still one message, carrying the files.
        let mut parts = split_message(&content, limit);
        if parts.is_empty() {
            parts.push(String::new());
        }
        if parts.len() > 1 && editing.is_some() {
            self.set_status(&format!("Edits are limited to {limit} characters"));
            return;
        }
        // Slowmode: keep the text and say how long, rather than sending a
        // message Discord would refuse. (Edits are not slowed.)
        if editing.is_none()
            && let Some(left) = self.slowmode_left(channel)
        {
            self.set_status(&format!(
                "Slowmode is on: you can send again in {}",
                slowmode_text(left)
            ));
            return;
        }

        if parts.len() > 1 {
            let limits = self
                .with_session(|session| {
                    session.store.read(|state| LongSendLimits {
                        slowmode: state.slowmode(channel).is_some_and(|seconds| seconds > 0),
                        may_attach: state.channels.get(&channel).is_some_and(|open| open.is_private())
                            || state.permissions_in(channel) & kc_state::permissions::ATTACH_FILES != 0,
                        files_full: uploads.len() >= 10,
                    })
                })
                .unwrap_or(LongSendLimits { slowmode: false, may_attach: false, files_full: false });
            match long_send.filter(|how| limits.allows(*how)) {
                Some(LongSend::Messages) => {}
                Some(LongSend::File) => {
                    uploads.push(Upload {
                        name: LONG_MESSAGE_FILE.to_owned(),
                        bytes: Arc::new(readable.into_bytes()),
                    });
                    parts = vec![String::new()];
                }
                None => {
                    self.ask_how_to_send(channel, content.chars().count(), parts.len(), limits);
                    return;
                }
            }
        }

        // The same text into a third channel within minutes looks like
        // spam: ask first (sending again once confirmed).
        if editing.is_none() && !REPEAT_CONFIRMED.replace(false) && self.would_repeat(channel, &content) {
            self.ask_repeat(move |app| {
                REPEAT_CONFIRMED.set(true);
                LONG_SEND.set(long_send);
                app.send_current();
            });
            return;
        }
        if editing.is_none() {
            self.note_sent(channel, &content);
            crate::emoji_usage::record_message(&content);
        }

        let mention_reply = self.context_ping.is_active();
        self.set_composer_text("");
        TOKENS.with_borrow_mut(Vec::clear);
        if editing.is_some() {
            self.restore_draft_after_edit();
        } else {
            self.clear_draft();
        }
        self.with_session_mut(|session| {
            session.editing = None;
            session.reply_to = None;
            session.uploads.clear();
            session.last_typing = None;
        });
        self.render_composer();

        if let Some(message_id) = editing {
            // A reply that did not ping its author: the web client says so
            // again with the edit (captures of 2026-12-02).
            let reply_ping_off = self
                .with_session(|session| {
                    session.store.read(|state| {
                        let me = state.my_id();
                        let message = state.messages.get(&channel)?.get(message_id)?;
                        let replied = message.referenced_message.as_ref()?;
                        Some(
                            message.kind == kc_state::Message::REPLY
                                && Some(replied.author.id) != me
                                && !message.mentions.iter().any(|user| user.id == replied.author.id),
                        )
                    })
                })
                .flatten()
                .unwrap_or(false);
            self.spawn(
                async move { http.edit_message(channel, message_id, &content, reply_ping_off).await },
                move |app, result| {
                    if let Err(error) = result {
                        app.restore_draft(&typed);
                        app.set_status(&format!("Could not edit: {error}"));
                    }
                },
            );
            return;
        }

        // One message, or several in order: the reply goes with the first
        // part and the files with the last.
        let count = parts.len();
        let drafts: Vec<OutgoingDraft> = parts
            .into_iter()
            .enumerate()
            .map(|(index, part)| OutgoingDraft {
                content: part,
                reply_to: if index == 0 { reply_to } else { None },
                mention_reply: index == 0 && mention_reply,
                uploads: if index + 1 == count { uploads.clone() } else { Vec::new() },
            })
            .collect();
        self.send_parts(channel, drafts);
    }

    /// Sends `drafts` one after another, each once the one before has been
    /// accepted (so they arrive in order). If one fails, the parts not sent
    /// go back into the message box.
    fn send_parts(self: &Rc<Self>, channel: Snowflake, mut drafts: Vec<OutgoingDraft>) {
        if drafts.is_empty() {
            return;
        }
        let first = drafts.remove(0);
        if drafts.is_empty() {
            self.dispatch_send(channel, first, None);
            return;
        }
        let unsent = std::iter::once(first.content.as_str())
            .chain(drafts.iter().map(|draft| draft.content.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        let next: NextPart = Box::new(move |app| app.send_parts(channel, drafts));
        self.dispatch_send(channel, first, Some(Then { next, unsent }));
    }

    /// Sends a message, showing it at once as a greyed-out "sending" row that
    /// the gateway's confirmation (matched by nonce) replaces. A failed send
    /// stays as a row offering Retry or Delete; retry calls back here.
    pub(crate) fn dispatch_send(self: &Rc<Self>, channel: Snowflake, draft: OutgoingDraft, then: Option<Then>) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        // Text and attachments show optimistically (pictures from a local
        // copy), but not a send while the view is on older messages (it
        // jumps to the present below, where the real message lands).
        let nonce = ((!draft.content.is_empty() || !draft.uploads.is_empty()) && !self.detached(channel))
            .then(|| store.read(|state| state.me.clone()))
            .flatten()
            .map(|me| {
                // The nonce is the web client's: a snowflake for now with its
                // low 22 bits zero, moved on a millisecond when two would
                // clash (captures of 2026-12-02). The optimistic row takes
                // it as its id, so rows still sort in send order.
                let nonce = kc_http::HttpClient::new_nonce();
                let id = Snowflake(nonce.parse().unwrap_or_default());
                let mut message = kc_state::Message::pending(
                    id,
                    channel,
                    me,
                    draft.content.clone(),
                    nonce.clone(),
                );
                message.attachments = pending_attachments(&nonce, &draft.uploads);
                if let Some(target) = draft.reply_to {
                    message.kind = kc_state::Message::REPLY;
                    message.message_reference = Some(kc_state::MessageReference {
                        message_id: Some(target),
                        channel_id: Some(channel),
                        guild_id: None,
                    });
                    message.referenced_message = store
                        .read(|state| {
                            state
                                .messages
                                .get(&channel)
                                .and_then(|b| b.get(target).cloned())
                        })
                        .map(Box::new);
                }
                store.add_pending(channel, message);
                self.chat
                    .borrow_mut()
                    .pending_sends
                    .insert(nonce.clone(), draft.clone());
                nonce
            });
        self.follow_sent_message(channel);
        self.start_slowmode(channel, None);

        let OutgoingDraft {
            content,
            reply_to,
            mention_reply,
            uploads,
        } = draft;
        // A reply's reference names the server, as the web client's does.
        let guild_id = store.read(|state| state.channels.get(&channel).and_then(|known| known.guild_id));
        let send_nonce = nonce.clone();
        self.spawn(
            async move {
                let mut attachments = Vec::with_capacity(uploads.len());
                for (index, upload) in uploads.iter().enumerate() {
                    let mut handle = http
                        .upload_attachment(channel, &upload.name, upload.bytes.to_vec())
                        .await?;
                    // The send expects sequential ids and the cloud filename.
                    attachments.push(serde_json::json!({
                        "id": index.to_string(),
                        "filename": upload.name,
                        "uploaded_filename": handle["upload_filename"].take(),
                        "original_content_type": kc_http::client::content_type(&upload.name),
                    }));
                }
                http.send(
                    channel,
                    &Outgoing {
                        content,
                        reply_to,
                        mention_reply,
                        attachments,
                        nonce: send_nonce,
                        guild_id,
                        ..Outgoing::default()
                    },
                )
                .await
            },
            move |app, result| match result {
                Ok(message) => {
                    // Reconcile at once (the gateway echo, if it also comes,
                    // is idempotent); drop the retry draft.
                    if let Some(nonce) = &nonce {
                        remove_pending_files(nonce);
                    }
                    if let (Some(nonce), Some((_, _, store))) = (&nonce, app.active()) {
                        app.chat.borrow_mut().pending_sends.remove(nonce);
                        if let Ok(value) = serde_json::to_value(&message) {
                            store.apply("MESSAGE_CREATE", &value);
                        }
                    }
                    // The next part of a split message.
                    if let Some(then) = then {
                        (then.next)(app);
                    }
                }
                Err(error) => {
                    // Slowmode refused it: count down from Discord's own wait.
                    // Any other failure means nothing was posted, so no
                    // cooldown applies.
                    let status = match error.slowmode_wait() {
                        Some(wait) => {
                            let wait = Duration::from_secs_f64(wait.max(0.0));
                            app.start_slowmode(channel, Some(wait));
                            format!(
                                "Message not sent: slowmode is on, you can send again in {}",
                                slowmode_text(wait)
                            )
                        }
                        None => {
                            app.clear_slowmode(channel);
                            format!("Message not sent: {error}")
                        }
                    };
                    // The optimistic row stays, now marked failed with Retry /
                    // Delete; without one (an attachments-only or
                    // jumped-to-present send) it is only reported.
                    if let (Some(nonce), Some((_, _, store))) = (&nonce, app.active()) {
                        store.set_send_state(channel, nonce, kc_state::SendState::Failed);
                    }
                    // A split message stops here: what was not sent goes back
                    // into the message box, unless something new is there.
                    if let Some(then) = then
                        && app.composer_text().trim().is_empty()
                    {
                        app.restore_draft(&then.unsent);
                    }
                    app.set_status(&status);
                }
            },
        );
    }

    /// Re-sends a message whose send failed, dropping the failed row first.
    pub(crate) fn retry_send(self: &Rc<Self>, channel: Snowflake, nonce: &str) {
        if let Some(left) = self.slowmode_left(channel) {
            self.set_status(&format!(
                "Slowmode is on: you can retry in {}",
                slowmode_text(left)
            ));
            return;
        }
        let draft = self.chat.borrow_mut().pending_sends.remove(nonce);
        if let Some((_, _, store)) = self.active() {
            store.drop_pending(channel, nonce);
        }
        if let Some(draft) = draft {
            self.dispatch_send(channel, draft, None);
        }
    }

    /// Discards a failed message the user chose not to resend.
    pub(crate) fn discard_send(self: &Rc<Self>, channel: Snowflake, nonce: &str) {
        self.chat.borrow_mut().pending_sends.remove(nonce);
        remove_pending_files(nonce);
        if let Some((_, _, store)) = self.active() {
            store.drop_pending(channel, nonce);
        }
    }

    /// Puts a command that failed back, to fix and run again.
    pub(crate) fn restore_command(&self, text: &str) {
        self.restore_draft(text);
    }

    /// Puts unsent text back unless the user has already typed something new.
    fn restore_draft(&self, text: &str) {
        if self.composer_text().is_empty() {
            self.set_composer_text(text);
        }
    }

    pub(crate) fn start_reply(self: &Rc<Self>, message_id: Snowflake) {
        self.with_session_mut(|session| {
            session.reply_to = Some(message_id);
            session.editing = None;
        });
        self.context_ping.set_active(true);
        self.render_composer();
        self.composer.grab_focus();
    }

    pub(crate) fn start_edit(self: &Rc<Self>, message_id: Snowflake) {
        let content = self.with_session_mut(|session| {
            let channel = session.selected_channel?;
            let content = session.store.read(|state| {
                Some(
                    state
                        .messages
                        .get(&channel)?
                        .get(message_id)?
                        .content
                        .clone(),
                )
            })?;
            session.editing = Some(message_id);
            session.reply_to = None;
            Some(content)
        });
        if let Some(Some(content)) = content {
            self.set_draft_aside();
            self.set_composer_text(&content);
            self.render_composer();
            self.composer.grab_focus();
        }
    }

    fn edit_last_own(self: &Rc<Self>) {
        let last = self.with_session(|session| {
            let channel = session.selected_channel?;
            session.store.read(|state| {
                let me = state.my_id()?;
                state
                    .messages
                    .get(&channel)?
                    .messages()
                    .iter()
                    .rev()
                    .find(|message| message.author.id == me && !message.is_system())
                    .map(|message| message.id)
            })
        });
        if let Some(Some(id)) = last {
            self.start_edit(id);
        }
    }

    pub(crate) fn cancel_context(self: &Rc<Self>) {
        let was_editing = self
            .with_session_mut(|session| {
                let was_editing = session.editing.take().is_some();
                session.reply_to = None;
                was_editing
            })
            .unwrap_or(false);
        if was_editing {
            self.set_composer_text("");
            self.restore_draft_after_edit();
        }
        self.render_composer();
    }

    // -- uploads ---------------------------------------------------------

    /// The largest file this account may upload in the open channel: its
    /// Nitro's limit, or the server's boost limit when that is higher.
    pub(crate) fn upload_limit(&self) -> usize {
        let (premium, channel) = self
            .with_session(|session| {
                (
                    session.user.as_ref().and_then(|user| user.premium_type),
                    session.selected_channel,
                )
            })
            .unwrap_or((None, None));
        let own = match premium {
            Some(2) => 500 * MIB,
            Some(1 | 3) => 50 * MIB,
            _ => 10 * MIB,
        };
        let boosted = channel
            .and_then(|channel| {
                let (_, _, store) = self.active()?;
                store.read(|state| {
                    let guild = state.channels.get(&channel)?.guild_id?;
                    Some(state.guilds.get(&guild)?.boost_upload_limit() as usize)
                })
            })
            .unwrap_or(0);
        own.max(boosted)
    }

    /// Attaches a picture that is no file (a screenshot pasted): made into a
    /// PNG beside the main loop, a tenth of a second and more for a screen's
    /// worth. It goes to the channel it was pasted in.
    fn add_picture(self: &Rc<Self>, texture: gtk::gdk::Texture) {
        let app = self.clone();
        let place = |app: &Rc<Self>| (app.model.borrow().active, app.with_session(|session| session.selected_channel));
        let pasted_in = place(self);
        PICTURES_COMING.set(PICTURES_COMING.get() + 1);
        glib::spawn_future_local(async move {
            let png = gtk::gio::spawn_blocking(move || texture.save_to_png_bytes().to_vec()).await;
            PICTURES_COMING.set(PICTURES_COMING.get() - 1);
            let still_there = place(&app) == pasted_in;
            if let Ok(png) = png
                && still_there
            {
                app.add_upload("image.png".to_owned(), png);
            }
            if PICTURES_COMING.get() == 0 && SEND_WITH_THEM.take() && still_there {
                app.send_current();
            }
        });
    }

    pub(crate) fn add_upload(self: &Rc<Self>, name: String, bytes: Vec<u8>) {
        if bytes.len() > self.upload_limit() {
            self.prompt_too_large(name, bytes);
            return;
        }
        let added = self.with_session_mut(|session| {
            if session.uploads.len() >= 10 {
                return false;
            }
            session.uploads.push(Upload {
                name,
                bytes: Arc::new(bytes),
            });
            true
        });
        if added == Some(false) {
            self.set_status("A message can carry at most 10 files");
        }
        self.render_upload_tray();
    }

    fn choose_files(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Attach Files");
        let app = self.clone();
        crate::file_picker::open_multiple(&dialog, Some(&self.window),
            move |result| {
                if let Ok(files) = result {
                    app.attach_files(files);
                }
            },
        );
    }

    /// Reads `files` and attaches each (chosen, pasted or dropped). Files
    /// with no local path (a picture dragged out of a browser) are read
    /// through GIO.
    pub(crate) fn attach_files(self: &Rc<Self>, files: Vec<gtk::gio::File>) {
        for file in files {
            let name = file
                .basename()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty() && name != "/")
                .unwrap_or_else(|| "file".to_owned());
            let Some(path) = file.path() else {
                let app = self.clone();
                file.load_contents_async(gtk::gio::Cancellable::NONE, move |result| match result {
                    Ok((bytes, _)) => app.add_upload(name, bytes.to_vec()),
                    Err(error) => app.set_status(&format!("Could not read {name}: {error}")),
                });
                continue;
            };
            if path.is_dir() {
                self.set_status(&format!("{name} is a folder; only files can be attached"));
                continue;
            }
            self.spawn(
                async move {
                    tokio::fs::read(&path)
                        .await
                        .map_err(|error| error.to_string())
                },
                move |app, result| match result {
                    Ok(bytes) => app.add_upload(name, bytes),
                    Err(error) => app.set_status(&format!("Could not read {name}: {error}")),
                },
            );
        }
    }

    /// Files or a picture dragged over the chat attach to the message being
    /// written. The drop is taken before the text box sees it, which would
    /// otherwise insert the files' paths.
    fn connect_file_drop(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(glib::Type::INVALID, gtk::gdk::DragAction::COPY);
        target.set_types(&[gtk::gdk::FileList::static_type(), gtk::gdk::Texture::static_type()]);
        target.set_propagation_phase(gtk::PropagationPhase::Capture);
        let hint = self.chat_drop_hint.clone();
        target.connect_current_drop_notify(move |target| {
            hint.set_visible(target.current_drop().is_some());
        });
        let app = self.clone();
        target.connect_drop(move |_, value, _, _| {
            app.chat_drop_hint.set_visible(false);
            let accepting = app.composer.is_sensitive() && app.composer_box.is_visible();
            if !accepting {
                app.set_status("You cannot attach files here");
                return false;
            }
            if let Ok(list) = value.get::<gtk::gdk::FileList>() {
                app.attach_files(list.files());
                return true;
            }
            if let Ok(texture) = value.get::<gtk::gdk::Texture>() {
                app.add_picture(texture);
                return true;
            }
            false
        });
        self.chat_drop.add_controller(target);
    }

    fn render_upload_tray(self: &Rc<Self>) {
        clear_box(&self.upload_tray);
        let uploads = self
            .with_session(|session| session.uploads.clone())
            .unwrap_or_default();
        self.upload_tray.set_visible(!uploads.is_empty());
        self.update_composer_corners();
        // Previews of files no longer attached are dropped.
        let keys: Vec<usize> = uploads.iter().map(preview_key).collect();
        PREVIEWS.with_borrow_mut(|previews| previews.retain(|key, _| keys.contains(key)));
        // Side by side, scrolling sideways when there are more than fit.
        let cards = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        // Exactly as tall as a card (left to measure itself, the scroller
        // asked for twice that).
        scroll.set_min_content_height(UPLOAD_CARD_HEIGHT);
        scroll.set_propagate_natural_height(false);
        scroll.set_hexpand(true);
        scroll.set_vexpand(false);
        cards.set_valign(gtk::Align::Start);
        scroll.set_child(Some(&cards));
        self.upload_tray.append(&scroll);
        for (index, upload) in uploads.iter().enumerate() {
            cards.append(&self.upload_card(index, upload));
        }
    }

    /// One attached file, as it will be sent: a picture's preview (a GIF
    /// playing), or an icon for its kind, with its name and size.
    fn upload_card(self: &Rc<Self>, index: usize, upload: &Upload) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("card");
        card.add_css_class("kc-upload-card");
        card.set_size_request(UPLOAD_CARD_MIN, -1);
        card.set_valign(gtk::Align::Start);
        card.set_tooltip_text(Some(&upload.name));

        let frame = gtk::Overlay::new();
        let kind = upload_kind(&upload.name, &upload.bytes);
        if kind == UploadKind::Picture {
            // The whole picture, at its own shape: as tall as a preview and
            // as wide as that makes it (narrower for a very wide one). Its
            // natural size is the full image, so clamps hold it to that.
            let picture = gtk::Picture::new();
            picture.set_content_fit(gtk::ContentFit::Contain);
            picture.set_can_shrink(true);
            picture.set_overflow(gtk::Overflow::Hidden);
            picture.add_css_class("kc-upload-preview");
            let across = libadwaita::Clamp::new();
            across.set_orientation(gtk::Orientation::Horizontal);
            across.set_child(Some(&picture));
            let down = libadwaita::Clamp::new();
            down.set_orientation(gtk::Orientation::Vertical);
            down.set_child(Some(&across));
            down.set_halign(gtk::Align::Center);
            let size_to = {
                let down = down.clone();
                move |width: i32, height: i32| {
                    across.set_maximum_size(width);
                    across.set_tightening_threshold(width);
                    down.set_maximum_size(height);
                    down.set_tightening_threshold(height);
                    across.set_size_request(width, height);
                }
            };
            size_to(PREVIEW_HEIGHT, PREVIEW_HEIGHT);
            picture.connect_paintable_notify(move |picture| {
                if let Some(paintable) = picture.paintable() {
                    let (width, height) = preview_fit(paintable.intrinsic_width(), paintable.intrinsic_height());
                    size_to(width, height);
                }
            });
            self.fill_upload_preview(&picture, upload);
            frame.set_child(Some(&down));
        } else {
            let icon = gtk::Image::from_icon_name(match kind {
                UploadKind::Video => "video-x-generic",
                UploadKind::Audio => "audio-x-generic",
                _ => "text-x-generic",
            });
            icon.set_pixel_size(64);
            icon.set_size_request(UPLOAD_CARD_MIN - 16, PREVIEW_HEIGHT);
            icon.add_css_class("kc-upload-preview");
            frame.set_child(Some(&icon));
        }
        let remove = gtk::Button::from_icon_name("user-trash-symbolic");
        remove.set_tooltip_text(Some("Remove"));
        remove.add_css_class("osd");
        remove.add_css_class("circular");
        remove.set_halign(gtk::Align::End);
        remove.set_valign(gtk::Align::Start);
        remove.set_margin_top(4);
        remove.set_margin_end(4);
        let app = self.clone();
        remove.connect_clicked(move |_| {
            app.with_session_mut(|session| {
                if index < session.uploads.len() {
                    session.uploads.remove(index);
                }
            });
            app.render_upload_tray();
        });
        frame.add_overlay(&remove);
        card.append(&frame);

        let name = label(&upload.name, &["caption"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        name.set_max_width_chars(1);
        name.set_hexpand(true);
        card.append(&name);
        let size = label(
            &crate::markdown::format_size(upload.bytes.len() as u64),
            &["caption", "dim-label"],
        );
        card.append(&size);
        card
    }

    /// Shows `upload`'s picture in `picture`: a GIF animated, anything else
    /// scaled down, decoded away from the main thread (once per file).
    fn fill_upload_preview(self: &Rc<Self>, picture: &gtk::Picture, upload: &Upload) {
        if crate::animation::is_gif(&upload.bytes)
            && let Some(animation) = crate::animation::decode(&upload.bytes)
        {
            crate::animation::GifPlayer::attach(picture, &animation);
            return;
        }
        let key = preview_key(upload);
        if let Some(texture) = PREVIEWS.with_borrow(|previews| previews.get(&key).cloned()) {
            picture.set_paintable(Some(&texture));
            return;
        }
        let bytes = upload.bytes.clone();
        let target = picture.downgrade();
        let shown = glib::SendWeakRef::from(target);
        self.spawn(
            async move {
                tokio::task::spawn_blocking(move || upload_preview(&bytes))
                    .await
                    .ok()
                    .flatten()
            },
            move |_, texture| {
                let Some(texture) = texture else {
                    return;
                };
                PREVIEWS.with_borrow_mut(|previews| previews.insert(key, texture.clone()));
                if let Some(picture) = shown.upgrade() {
                    picture.set_paintable(Some(&texture));
                }
            },
        );
    }

    // -- emoji picker ----------------------------------------------------

    /// The composer's emoji picker, putting what is picked in the box.
    fn build_emoji_picker(self: &Rc<Self>) {
        let app = self.clone();
        let custom = self.clone();
        let popover = self.emoji_picker(
            Rc::new(move |text: &str| app.insert_composer_text(text)),
            Rc::new(move |id, name: &str, animated| custom.insert_custom_emoji(id, name, animated)),
        );
        self.emoji_button.set_popover(Some(&popover));
    }

    /// An emoji picker: Server Emoji and Standard tabs, with your most used
    /// first. In DMs there are no server emoji, so only Standard shows.
    /// `on_pick` gets a standard emoji, `on_custom` a server one.
    pub(crate) fn emoji_picker(self: &Rc<Self>, on_pick: Rc<dyn Fn(&str)>, on_custom: PickCustom) -> gtk::Popover {
        use libadwaita as adw;

        let popover = gtk::Popover::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(8);
        content.set_margin_end(8);

        let stack = adw::ViewStack::new();
        let tabs = adw::InlineViewSwitcher::new();
        tabs.set_stack(Some(&stack));
        tabs.set_homogeneous(true);
        tabs.add_css_class("flat");
        content.append(&tabs);

        // Server emoji: the account's usable custom emoji.
        let server = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search server emoji"));
        server.append(&search);
        let sections = self.emoji_list(on_pick.clone(), Some(on_custom.clone()));
        server.append(&sections.scroll);
        let none = paragraph("", &["dim-label", "caption"]);
        none.set_margin_top(12);
        none.set_vexpand(true);
        none.set_valign(gtk::Align::Start);
        none.set_visible(false);
        server.append(&none);
        let server_page = stack.add_titled(&server, Some("server"), "Server Emoji");

        // Standard emoji, built the first time the tab opens.
        let standard = gtk::Box::new(gtk::Orientation::Vertical, 6);
        stack.add_titled(&standard, Some("standard"), "Standard");
        // Built for which emoji style (rebuilt when Discord's emoji are
        // switched on or off).
        let built: Rc<std::cell::Cell<Option<u32>>> = Rc::default();
        let ensure_standard = {
            let app = self.clone();
            let standard = standard.clone();
            let stack = stack.clone();
            let on_pick = on_pick.clone();
            let on_custom = on_custom.clone();
            move || {
                let style = crate::discord_emoji::generation();
                if stack.visible_child_name().as_deref() == Some("standard")
                    && built.replace(Some(style)) != Some(style)
                {
                    // Filled on the next idle so the popover opens at once
                    // (the page has ~1,900 buttons).
                    let app = app.clone();
                    let standard = standard.clone();
                    let on_pick = on_pick.clone();
                    let on_custom = on_custom.clone();
                    glib::idle_add_local_once(move || {
                        crate::widgets::clear_box(&standard);
                        app.fill_standard_emoji(&standard, on_pick, Some(on_custom));
                    });
                }
            }
        };
        let open = ensure_standard.clone();
        stack.connect_visible_child_name_notify(move |_| open());

        content.append(&stack);
        popover.set_child(Some(&content));

        let app = self.clone();
        let target = sections.clone();
        let entry = search.clone();
        let nothing = none.clone();
        popover.connect_show(move |_| {
            let in_dm = app
                .with_session(|session| session.dm_mode || session.selected_guild.is_none())
                .unwrap_or(true);
            server_page.set_visible(!in_dm);
            tabs.set_visible(!in_dm);
            app.ask_top_emojis();
            // Opens on Standard; server emoji are a tab away.
            stack.set_visible_child_name("standard");
            if !in_dm {
                entry.set_text("");
                app.fill_emoji_sections(&target, &nothing, "");
            }
            ensure_standard();
        });
        let app = self.clone();
        let target = sections.clone();
        search.connect_search_changed(move |entry| {
            app.fill_emoji_sections(&target, &none, &entry.text().to_lowercase());
        });
        popover
    }

    /// The Unicode emoji by category, with a search over names and
    /// shortcodes.
    /// Fills `page` with the standard (Unicode) emoji picker -- search,
    /// category bar and grid; `on_pick` receives the emoji chosen.
    /// Your most used emoji head the page; `on_custom`, when given, lets
    /// server emoji you can send here appear among them.
    pub(crate) fn fill_standard_emoji(
        self: &Rc<Self>,
        page: &gtk::Box,
        on_pick: Rc<dyn Fn(&str)>,
        on_custom: Option<PickCustom>,
    ) {
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search emoji"));
        page.append(&search);
        // A row of category icons that jump to each section (like Discord).
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        nav.add_css_class("linked");
        nav.add_css_class("kc-emoji-nav");
        nav.set_halign(gtk::Align::Center);
        page.append(&nav);
        let customs = on_custom.is_some();
        let list = self.emoji_list(on_pick, on_custom);
        page.append(&list.scroll);
        let no_results = label("No emoji match.", &["dim-label", "caption"]);
        no_results.set_margin_top(12);
        no_results.set_visible(false);
        page.append(&no_results);

        // Buttons that jump to each section: the most used, then each group.
        let mut faces = vec![("🕒", "Frequently Used")];
        faces.extend(emojis::Group::iter().map(|group| (group_icon(group), group_title(group))));
        let mut jumps = Vec::new();
        for (index, (face, title)) in faces.into_iter().enumerate() {
            let jump = match crate::discord_emoji::image(face, 20) {
                Some(image) => {
                    let jump = gtk::Button::new();
                    jump.set_child(Some(&image));
                    jump
                }
                None => gtk::Button::with_label(face),
            };
            jump.add_css_class("flat");
            jump.add_css_class("kc-emoji-nav-button");
            jump.set_tooltip_text(Some(title));
            let list = Rc::downgrade(&list);
            jump.connect_clicked(move |_| {
                if let Some(list) = list.upgrade() {
                    list.jump_to(index);
                }
            });
            nav.append(&jump);
            jumps.push(jump);
        }

        let show_all: Rc<dyn Fn()> = {
            let (app, list, jump) = (Rc::downgrade(self), list.clone(), jumps[0].clone());
            Rc::new(move || {
                let Some(app) = app.upgrade() else { return };
                let frequent = app.frequent_emoji(customs);
                jump.set_visible(!frequent.is_empty());
                let mut sections = vec![("FREQUENTLY USED".to_owned(), frequent)];
                sections.extend(emojis::Group::iter().map(|group| {
                    let emoji = pickable(group).map(Emoji::Standard).collect();
                    (group_title(group).to_uppercase(), emoji)
                }));
                list.show(sections);
            })
        };
        show_all();
        {
            // What is used most may have changed since it was last open.
            let (show_all, search) = (show_all.clone(), search.clone());
            list.scroll.connect_map(move |_| {
                if search.text().is_empty() {
                    show_all();
                }
            });
        }

        search.connect_search_changed(move |entry| {
            let text = entry.text().trim().to_lowercase();
            let searching = !text.is_empty();
            nav.set_sensitive(!searching);
            if !searching {
                no_results.set_visible(false);
                list.scroll.set_visible(true);
                show_all();
                return;
            }
            // Most used first; among the rest, names and shortcodes that
            // start with the search before those that only contain it.
            let mut hits: Vec<_> = emojis::Group::iter()
                .flat_map(pickable)
                .filter_map(|emoji| {
                    let mut key = emoji.name().to_lowercase();
                    for code in emoji.shortcodes() {
                        key.push(' ');
                        key.push_str(code);
                    }
                    if !key.contains(text.as_str()) {
                        return None;
                    }
                    let starts = key.split([' ', '_']).any(|word| word.starts_with(text.as_str()));
                    let rank = crate::emoji_usage::rank(&crate::emoji_usage::standard_key(emoji.as_str()));
                    Some((rank, !starts, emoji))
                })
                .collect();
            hits.sort_by_key(|(rank, later, _)| (*rank, *later));
            no_results.set_visible(hits.is_empty());
            list.scroll.set_visible(!hits.is_empty());
            let hits = hits.into_iter().map(|(_, _, emoji)| Emoji::Standard(emoji)).collect();
            list.show(vec![("SEARCH RESULTS".to_owned(), hits)]);
        });
    }

    /// The account's most used emoji, server emoji it can send here among
    /// them with `customs`; as many as Settings says.
    fn frequent_emoji(self: &Rc<Self>, customs: bool) -> Vec<Emoji> {
        let wanted = self.capture.borrow().frequent_emoji_count.min(FREQUENT_EMOJI_MAX) as usize;
        if wanted == 0 {
            return Vec::new();
        }
        let sendable = if customs { self.sendable_emoji_map() } else { Default::default() };
        crate::emoji_usage::most_used()
            .into_iter()
            .filter_map(|used| match used {
                crate::emoji_usage::Used::Standard(text) => emojis::get(&text).map(Emoji::Standard),
                crate::emoji_usage::Used::Custom(id) => {
                    let (name, animated) = sendable.get(&id)?;
                    Some(Emoji::Custom { id, name: name.clone(), animated: *animated })
                }
            })
            .take(wanted)
            .collect()
    }

    /// A list of emoji to pick from.
    fn emoji_list(self: &Rc<Self>, on_pick: Rc<dyn Fn(&str)>, on_custom: Option<PickCustom>) -> Rc<EmojiList> {
        let app = self.clone();
        EmojiList::new(move |emoji| match emoji {
            Emoji::Standard(emoji) => standard_emoji_button(emoji, &on_pick),
            Emoji::Custom { id, name, animated } => {
                let (pick, id, given, animated) = (on_custom.clone(), *id, name.clone(), *animated);
                app.custom_emoji_button(id, name, move || {
                    if let Some(pick) = &pick {
                        pick(id, &given, animated);
                    }
                })
            }
        })
    }

    /// The server emoji usable here, by ID: `(name, animated)`.
    fn sendable_emoji_map(self: &Rc<Self>) -> std::collections::HashMap<Snowflake, (String, bool)> {
        self.with_session(|session| {
            let guild = session.selected_guild.filter(|_| !session.dm_mode);
            let nitro = session.user.as_ref().is_some_and(|user| user.has_nitro());
            session.store.read(|state| {
                state
                    .sendable_emojis(guild, nitro)
                    .into_iter()
                    .flat_map(|(_, emojis)| emojis)
                    .map(|emoji| (emoji.id, (emoji.name.clone(), emoji.animated)))
                    .collect()
            })
        })
        .unwrap_or_default()
    }

    /// A picker button showing server emoji `id`.
    fn custom_emoji_button(self: &Rc<Self>, id: Snowflake, name: &str, on_click: impl Fn() + 'static) -> gtk::Button {
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("kc-picker-emoji");
        let image = gtk::Image::new();
        image.set_pixel_size(28);
        self.images.set_image(&image, &cdn::emoji(id, false, 64));
        button.set_child(Some(&image));
        button.set_tooltip_text(Some(&format!(":{name}:")));
        button.connect_clicked(move |_| on_click());
        button
    }

    /// Puts server emoji `id` in the composer, as `:name:` until sent.
    fn insert_custom_emoji(self: &Rc<Self>, id: Snowflake, name: &str, animated: bool) {
        let display = format!(":{name}:");
        let raw = if animated {
            format!("<a:{name}:{id}>")
        } else {
            format!("<:{name}:{id}>")
        };
        remember_token(display.clone(), raw);
        self.insert_composer_text(&format!("{display} "));
    }

    /// Shows the server emoji usable here whose names hold `query`; `none`
    /// says so when there are none.
    fn fill_emoji_sections(self: &Rc<Self>, sections: &EmojiList, none: &gtk::Label, query: &str) {
        let groups: Vec<EmojiGroup> = self
            .with_session(|session| {
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                let nitro = session.user.as_ref().is_some_and(|user| user.has_nitro());
                session.store.read(|state| {
                    state
                        .sendable_emojis(guild, nitro)
                        .into_iter()
                        .map(|(guild, emojis)| {
                            (
                                guild.name.clone(),
                                emojis
                                    .into_iter()
                                    .filter(|emoji| {
                                        query.is_empty()
                                            || emoji.name.to_lowercase().contains(query)
                                    })
                                    .map(|emoji| (emoji.id, emoji.name.clone(), emoji.animated))
                                    .collect::<Vec<_>>(),
                            )
                        })
                        .filter(|(_, emojis)| !emojis.is_empty())
                        .collect()
                })
            })
            .unwrap_or_default();

        none.set_visible(groups.is_empty());
        none.set_text(if query.is_empty() {
            "This server has no custom emoji you can use here."
        } else {
            "No server emoji match."
        });
        sections.scroll.set_visible(!groups.is_empty());
        let sorted = groups.into_iter().map(|(guild, mut emoji)| {
            // Searching puts your most used first.
            if !query.is_empty() {
                emoji.sort_by_key(|(id, _, _)| crate::emoji_usage::rank(&crate::emoji_usage::custom_key(*id)));
            }
            let emoji = emoji.into_iter().map(|(id, name, animated)| Emoji::Custom { id, name, animated }).collect();
            (guild.to_uppercase(), emoji)
        });
        sections.show(sorted.collect());
    }

    // -- GIF picker ------------------------------------------------------

    fn build_gif_picker(self: &Rc<Self>) {
        let popover = gtk::Popover::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(8);
        content.set_margin_end(8);

        // Two tabs: your favourites (the default) and a Tenor search.
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("linked");
        tabs.set_halign(gtk::Align::Center);
        let favorited = gtk::ToggleButton::with_label("Favorited");
        let searched = gtk::ToggleButton::with_label("Search");
        searched.set_group(Some(&favorited));
        favorited.set_active(true);
        tabs.append(&favorited);
        tabs.append(&searched);
        content.append(&tabs);

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search your favorites"));
        content.append(&search);

        // How far reading the captions has come.
        let reading = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let turning = libadwaita::Spinner::new();
        turning.set_size_request(16, 16);
        line.append(&turning);
        let progress_text = label("", &["caption", "dim-label"]);
        progress_text.set_xalign(0.0);
        progress_text.set_hexpand(true);
        line.append(&progress_text);
        let pause = crate::widgets::icon_button("media-playback-pause-symbolic", "Pause");
        pause.add_css_class("kc-gif-pause");
        pause.set_valign(gtk::Align::Center);
        crate::gif_captions::set_paused(self.capture.borrow().gif_captions_paused);
        let app = Rc::downgrade(self);
        pause.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.pause_gif_captions(!crate::gif_captions::paused());
            }
        });
        let fast = crate::widgets::toggle_icon_button(crate::widgets::first_icon(&["kc-fast-symbolic", "media-seek-forward-symbolic"]), "Faster");
        fast.add_css_class("kc-gif-pause");
        fast.set_valign(gtk::Align::Center);
        crate::gif_captions::set_fast(self.capture.borrow().gif_captions_fast);
        fast.set_active(crate::gif_captions::fast());
        fast.set_tooltip_text(Some(fast_text(fast.is_active())));
        let app = Rc::downgrade(self);
        fast.connect_toggled(move |button| {
            if let Some(app) = app.upgrade() {
                app.hurry_gif_captions(button.is_active());
            }
        });
        line.append(&fast);
        line.append(&pause);
        reading.append(&line);
        let progress = gtk::ProgressBar::new();
        reading.append(&progress);
        reading.set_visible(false);
        reading.set_tooltip_text(Some("So that you can search for what a GIF says. Each is read once."));
        // Over the grid's foot: nothing moves as it comes and goes.
        reading.add_css_class("kc-gif-reading");
        reading.set_valign(gtk::Align::End);
        GIF_READING.set(Some(GifReading { row: reading.clone(), turning, text: progress_text, pause, fast, progress }));
        let app = Rc::downgrade(self);
        crate::gif_captions::watch(move |gif| {
            if let Some(app) = app.upgrade() {
                app.gif_caption_came(gif);
            }
        });

        let flow = GifGrid::new();
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(360);
        scroll.set_min_content_width(380);
        scroll.set_child(Some(&flow.root));

        // A spinner centred over the grid while a fetch is in flight, so the
        // panel is never just blank while loading.
        let spinner = crate::widgets::loader(36);
        spinner.set_visible(false);
        let overlay = gtk::Overlay::new();
        // As wide with nothing in it: the picker shrank to its search field.
        overlay.set_width_request(2 * GIF_TILE_WIDTH + 46);
        overlay.set_child(Some(&scroll));
        overlay.add_overlay(&spinner);
        let none = gtk::Label::new(None);
        none.add_css_class("dim-label");
        none.set_justify(gtk::Justification::Center);
        none.set_can_target(false);
        none.set_visible(false);
        overlay.add_overlay(&none);
        GIF_NONE.set(Some(none));
        overlay.add_overlay(&reading);
        content.append(&overlay);
        popover.set_child(Some(&content));
        GIF_SPINNER.with_borrow_mut(|slot| *slot = Some(spinner));

        // Reaching the bottom renders the next page of the buffered results.
        let app = self.clone();
        scroll.connect_edge_reached(move |_, pos| {
            if pos == gtk::PositionType::Bottom {
                app.append_gif_page();
            }
        });

        // Switching tab re-runs the current search against that tab's source
        // and updates the placeholder.
        let app = self.clone();
        let entry = search.clone();
        favorited.connect_toggled(move |tab| {
            if !tab.is_active() {
                return;
            }
            GIF_TAB.with(|t| t.set(true));
            entry.set_placeholder_text(Some("Search your favorites"));
            app.load_gifs(entry.text().trim().to_owned());
        });
        let app = self.clone();
        let entry = search.clone();
        searched.connect_toggled(move |tab| {
            if !tab.is_active() {
                return;
            }
            GIF_TAB.with(|t| t.set(false));
            entry.set_placeholder_text(Some("Search Tenor"));
            app.load_gifs(entry.text().trim().to_owned());
        });

        let app = self.clone();
        let fav_tab = favorited.clone();
        let entry = search.clone();
        popover.connect_show(move |_| {
            entry.set_text("");
            fav_tab.set_active(true); // open on the Favorited tab
            GIF_TAB.with(|t| t.set(true));
            // Those known at once, and what changed since when it comes.
            if let Some((account, ..)) = app.active() {
                crate::gif_favorites::belongs_to(account);
            }
            let known = crate::gif_favorites::is_loaded();
            app.load_gifs(String::new());
            if known {
                app.renew_gif_favorites();
            }
            app.ask_gif_categories();
        });
        let app = self.clone();
        search.connect_search_changed(move |entry| {
            app.load_gifs(entry.text().trim().to_owned());
        });
        self.gif_button.set_popover(Some(&popover));
        GIF_SECTIONS.with_borrow_mut(|slot| *slot = Some(flow));
    }

    /// Asks for the GIF categories once a session, as the web client does
    /// when its picker opens (captures of 2026-12-02). Kubecord's picker
    /// does not show them; the answer is dropped.
    fn ask_gif_categories(self: &Rc<Self>) {
        if GIF_CATEGORIES_ASKED.with(|asked| asked.replace(true)) {
            return;
        }
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.spawn(async move { http.gif_categories().await.map(|_| ()) }, |_, _| {});
    }

    /// Asks for a server's most used emoji once a session, as the web
    /// client does when its emoji or reaction picker opens in a server
    /// (captures of 2026-12-02). The answer is not used.
    pub(crate) fn ask_top_emojis(self: &Rc<Self>) {
        let Some(guild) = self
            .with_session(|session| session.selected_guild.filter(|_| !session.dm_mode))
            .flatten()
        else {
            return;
        };
        if !TOP_EMOJIS_ASKED.with_borrow_mut(|asked| asked.insert(guild)) {
            return;
        }
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.spawn(async move { http.top_emojis(guild).await.map(|_| ()) }, |_, _| {});
    }

    fn load_gifs(self: &Rc<Self>, query: String) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let asked = query.clone();
        GIF_QUERY.with_borrow_mut(|current| *current = query.clone());
        show_no_gif(false);
        self.show_gif_reading();
        let favorited = GIF_TAB.with(|t| t.get());
        // Only spin when a real network fetch runs -- filtering already-cached
        // favourites as you type is instant and should not flash a spinner.
        if !favorited || !crate::gif_favorites::is_loaded() {
            Self::set_gif_loading(true);
        }
        if favorited {
            // The favourites are fetched once per picker opening and cached, so
            // typing filters them without re-fetching. They have no title: see
            // `gif_search` for what they are found by.
            // The cache lives on the GTK thread; the fetch runs on a worker
            // thread, so only fetch when not yet loaded and populate the cache
            // in `done` (on the GTK thread). `None` means "already loaded,
            // nothing fetched".
            let already = crate::gif_favorites::is_loaded();
            self.spawn(
                async move {
                    if already {
                        None
                    } else {
                        Some(http.favorite_gifs().await.unwrap_or_default())
                    }
                },
                move |app, fetched| {
                    if let Some(favorites) = fetched {
                        crate::gif_favorites::set_all(favorites);
                    }
                    if GIF_QUERY.with_borrow(|current| *current != asked) {
                        return;
                    }
                    let matches =
                        crate::gif_favorites::with(|cache| crate::gif_search::search(&asked, cache.unwrap_or_default()));
                    let none = matches.is_empty() && !asked.is_empty();
                    app.show_gifs(matches);
                    app.read_more_gifs();
                    show_no_gif(none);
                },
            );
        } else if query.is_empty() {
            self.spawn(
                async move { http.gif_trending().await },
                move |app, result| {
                    if GIF_QUERY.with_borrow(|current| *current != asked) {
                        return;
                    }
                    match result {
                        Ok(gifs) => app.show_gifs(gifs),
                        Err(error) => {
                            Self::set_gif_loading(false);
                            app.set_status(&format!("Could not load GIFs: {error}"));
                        }
                    }
                },
            );
        } else {
            self.spawn(
                async move { http.gif_search(&query).await },
                move |app, result| {
                    // A slower, older search must not overwrite a newer one.
                    if GIF_QUERY.with_borrow(|current| *current != asked) {
                        return;
                    }
                    match result {
                        Ok(gifs) => app.show_gifs(gifs),
                        Err(error) => {
                            Self::set_gif_loading(false);
                            app.set_status(&format!("Could not load GIFs: {error}"));
                        }
                    }
                },
            );
        }
    }

    /// Shows or hides the GIF picker's loading spinner.
    fn set_gif_loading(loading: bool) {
        GIF_SPINNER.with_borrow(|slot| {
            if let Some(spinner) = slot {
                spinner.set_visible(loading);
            }
        });
    }

    /// Shows a fresh set of results: buffers them and renders the first page.
    /// Subsequent pages render on scroll via `append_gif_page`.
    fn show_gifs(self: &Rc<Self>, gifs: Vec<kc_http::Gif>) {
        Self::set_gif_loading(false);
        let Some(flow) = GIF_SECTIONS.with_borrow(Clone::clone) else {
            return;
        };
        flow.clear();
        GIF_BUFFER.with_borrow_mut(|buffer| *buffer = gifs);
        GIF_RENDERED.with(|rendered| rendered.set(0));
        self.append_gif_page();
    }

    /// Renders the next page of the buffered results into the flow. A no-op once
    /// everything has been rendered. Called on first show and whenever the user
    /// scrolls to the bottom.
    fn append_gif_page(self: &Rc<Self>) {
        let Some(flow) = GIF_SECTIONS.with_borrow(Clone::clone) else {
            return;
        };
        let start = GIF_RENDERED.with(std::cell::Cell::get);
        let total = GIF_BUFFER.with_borrow(Vec::len);
        if start >= total {
            return;
        }
        let end = (start + GIF_PAGE).min(total);
        let page = GIF_BUFFER.with_borrow(|buffer| buffer[start..end].to_vec());
        for gif in &page {
            // Every tile animates; only those in view run (a GIF scrolled out
            // of the picker's view pauses, and starts again scrolled back).
            flow.add(&self.gif_tile(gif, true), gif_tile_height(gif.width, gif.height));
        }
        GIF_RENDERED.with(|rendered| rendered.set(end));
    }

    /// Builds one picker tile. Trending/search give `src` as an animated `.gif`
    /// (the picker asks for `media_format=tinygif`); favourites saved on the
    /// official client give `src` as a video (`.mp4`/`.webm`) even for the
    /// "image" format, and carry no separate preview. So a `.gif` animates via
    /// the pixbuf player and anything else plays as a looping video (like a chat
    /// gifv). `animate` gates animation; past it a tile shows a still *if* it
    /// has an image one (video favourites have none, so they always play).
    fn gif_tile(self: &Rc<Self>, gif: &kc_http::Gif, animate: bool) -> gtk::Widget {
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.add_css_class("kc-media");
        picture.set_overflow(gtk::Overflow::Hidden);

        let media = if gif.src.is_empty() {
            &gif.gif_src
        } else {
            &gif.src
        };
        let preview = if gif.preview.is_empty() {
            &gif.src
        } else {
            &gif.preview
        };
        // A still only helps if it is actually an image; a video URL (as
        // favourites carry) cannot be shown as a still, so such tiles must play.
        let has_still = !preview.is_empty() && !is_video_url(preview);
        if !media.is_empty() && (animate || !has_still) {
            if media.ends_with(".gif") {
                self.images.set_animated_picture(&picture, media);
            } else {
                self.play_gif(&picture, media);
            }
        } else if has_still {
            self.images.set_picture(&picture, preview);
        }

        // The tile's size comes from a box of the size wanted, the picture
        // laid over it: alone, a picture asks for the height of its image's
        // own shape, whatever it was asked to be.
        let sizer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sizer.set_size_request(GIF_TILE_WIDTH, gif_tile_height(gif.width, gif.height));
        let shape = gtk::Overlay::new();
        shape.set_child(Some(&sizer));
        shape.add_overlay(&picture);
        self.images.loader_over(&shape, &picture, &[media, preview], 24);
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.set_child(Some(&shape));
        let app = self.clone();
        let url = gif.url.clone();
        let id = gif.id.clone();
        let picked = gif.clone();
        button.connect_clicked(move |_| {
            if crate::gif_favorites::is_favorited(&picked.url, &picked.src) {
                crate::gif_search::sent(&picked);
                crate::gif_search::found_by(&picked, &GIF_QUERY.with_borrow(Clone::clone));
            }
            // A trending or searched GIF (not a favourite) is reported as
            // picked, with what was searched, just before it is sent, as the
            // web client does (captures of 2026-12-02).
            if !GIF_TAB.with(std::cell::Cell::get)
                && !id.is_empty()
                && let Some((_, http, _)) = app.active()
            {
                let (id, query) = (id.clone(), GIF_QUERY.with_borrow(Clone::clone));
                app.spawn(async move { http.select_gif(&id, &query).await }, |_, _| {});
            }
            app.gif_button.popdown();
            app.send_text(url.clone());
        });

        // A star in the top-right corner, over the tile, toggles the favourite.
        // It sits in an overlay above the send button so it takes the click
        // itself (and does not also send the gif).
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&button));
        overlay.add_overlay(&self.gif_star(gif));
        // The writing in a favourite is read from the file it plays from.
        if crate::gif_favorites::is_favorited(&gif.url, &gif.src) {
            self.read_gif(gif);
        }
        let words = gtk::GestureClick::new();
        words.set_button(gtk::gdk::BUTTON_SECONDARY);
        let named = gif.clone();
        words.connect_pressed(move |gesture, _, x, y| {
            if let Some(tile) = gesture.widget()
                && crate::gif_favorites::is_favorited(&named.url, &named.src)
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                ask_gif_words(&tile, x, y, &named);
            }
        });
        overlay.add_controller(words);
        overlay.upcast()
    }

    /// Has the caption of `gif` read, from the file it plays from.
    fn read_gif(self: &Rc<Self>, gif: &kc_http::Gif) {
        let media = if gif.src.is_empty() { &gif.gif_src } else { &gif.src };
        if media.is_empty() || crate::gif_captions::paused() || !crate::gif_captions::unread(gif) || !crate::gif_captions::take(gif) {
            return;
        }
        let read = gif.clone();
        let kind = if media.ends_with(".gif") { "gif" } else { "mp4" };
        self.images.file(media, kind, move |path| match path {
            Some(path) => crate::gif_captions::read_later(&read, &path),
            None => crate::gif_captions::give_up(&read),
        });
    }

    /// Stops reading captions, or goes on: from the picker or Settings.
    pub(crate) fn pause_gif_captions(self: &Rc<Self>, paused: bool) {
        crate::gif_captions::set_paused(paused);
        self.update_prefs(|prefs| prefs.gif_captions_paused = paused);
        self.gif_captions_changed();
    }

    /// Reads many captions at once, or one: from the picker or Settings.
    pub(crate) fn hurry_gif_captions(self: &Rc<Self>, fast: bool) {
        if crate::gif_captions::fast() == fast {
            return;
        }
        crate::gif_captions::set_fast(fast);
        self.update_prefs(|prefs| prefs.gif_captions_fast = fast);
        let button = GIF_READING.with_borrow(|reading| reading.as_ref().map(|reading| reading.fast.clone()));
        if let Some(button) = button {
            button.set_active(fast);
            button.set_tooltip_text(Some(fast_text(fast)));
        }
        if fast {
            self.set_status("GIF captions are read in fast mode. There may be slowdowns until they are done.");
        }
        self.gif_captions_changed();
    }

    /// Whether captions are read, or which were, is not as it was.
    pub(crate) fn gif_captions_changed(self: &Rc<Self>) {
        self.read_more_gifs();
        GIF_NONE.with_borrow(|none| {
            if let Some(none) = none {
                none.set_text(no_gif_text());
            }
        });
    }

    /// Whether the picker shows the favourites.
    fn gif_favorites_open(&self) -> bool {
        GIF_TAB.with(std::cell::Cell::get) && self.gif_button.popover().is_some_and(|picker| picker.is_visible())
    }

    /// While the favourites are open, has the next one read that was not (or
    /// the next few, in a hurry): those further down too, each loaded when
    /// another is done.
    fn read_more_gifs(self: &Rc<Self>) {
        self.show_gif_reading();
        if !self.gif_favorites_open() || crate::gif_captions::wanted() == 0 {
            return;
        }
        let next: Vec<_> = crate::gif_favorites::with(|cache| {
            let unread = cache.unwrap_or_default().iter().filter(|gif| crate::gif_captions::unread(gif) && !crate::gif_captions::taken(gif));
            unread.take(crate::gif_captions::wanted()).cloned().collect()
        });
        for gif in &next {
            self.read_gif(gif);
        }
    }

    /// Shows how many favourites were read, while some are not: paused too,
    /// so that it can go on.
    fn show_gif_reading(&self) {
        let (total, left) = crate::gif_favorites::with(|cache| {
            let gifs = cache.unwrap_or_default();
            (gifs.len(), gifs.iter().filter(|gif| crate::gif_captions::unread(gif)).count())
        });
        GIF_READING.with_borrow(|reading| {
            if let Some(GifReading { row, turning, text, pause, progress, .. }) = reading {
                let paused = crate::gif_captions::paused();
                row.set_visible(left > 0 && GIF_TAB.with(std::cell::Cell::get));
                turning.set_visible(!paused);
                let doing = if paused { "Paused" } else { "Captions" };
                text.set_text(&format!("{doing}: {} of {total}", total - left));
                let (icon, does) =
                    if paused { ("media-playback-start-symbolic", "Resume") } else { ("media-playback-pause-symbolic", "Pause") };
                pause.set_icon_name(icon);
                pause.set_tooltip_text(Some(does));
                progress.set_fraction((total - left) as f64 / total.max(1) as f64);
            }
        });
    }

    /// The caption of `gif` was read: it joins what is shown when it answers
    /// the search, below the others so that nothing moves.
    fn gif_caption_came(self: &Rc<Self>, gif: &kc_http::Gif) {
        let query = GIF_QUERY.with_borrow(Clone::clone);
        if self.gif_favorites_open() && !query.is_empty() {
            let answers = !crate::gif_search::search(&query, std::slice::from_ref(gif)).is_empty()
                && crate::gif_favorites::with(|cache| crate::gif_search::search(&query, cache.unwrap_or_default()))
                    .iter()
                    .any(|found| found.url == gif.url);
            let new = answers && GIF_BUFFER.with_borrow(|shown| shown.iter().all(|shown| shown.url != gif.url));
            if new {
                show_no_gif(false);
                let all_shown = GIF_BUFFER.with_borrow_mut(|shown| {
                    shown.push(gif.clone());
                    GIF_RENDERED.with(std::cell::Cell::get) + 1 == shown.len()
                });
                // Further down than was scrolled to, it waits with the rest.
                if all_shown {
                    self.append_gif_page();
                }
            }
        }
        self.read_more_gifs();
        // The last one read, and still nothing: said as it is now.
        GIF_NONE.with_borrow(|none| {
            if let Some(none) = none.as_ref().filter(|none| none.is_visible()) {
                none.set_text(no_gif_text());
            }
        });
    }

    /// Asks for the favourites again, and shows them anew when they changed.
    fn renew_gif_favorites(self: &Rc<Self>) {
        let Some((account, http, _)) = self.active() else {
            return;
        };
        self.spawn(
            async move { http.favorite_gifs().await.unwrap_or_default() },
            move |app, favorites| {
                if app.active().is_some_and(|(now, ..)| now == account)
                    && crate::gif_favorites::renew(favorites)
                    && app.gif_favorites_open()
                {
                    app.load_gifs(GIF_QUERY.with_borrow(Clone::clone));
                }
            },
        );
    }

    /// Fetches the favourite GIFs into the shared cache if not already loaded,
    /// then re-renders the open channel so the star on any chat GIF reflects
    /// the real favourited state. A no-op if the cache is already populated.
    pub(crate) fn prefetch_gif_favorites(self: &Rc<Self>) {
        if crate::gif_favorites::is_loaded() {
            return;
        }
        let Some((account, http, _)) = self.active() else {
            return;
        };
        crate::gif_favorites::belongs_to(account);
        crate::video_setup::spawn_local(
            self,
            async move { http.favorite_gifs().await.unwrap_or_default() },
            |app, favorites| {
                crate::gif_favorites::set_all(favorites);
                // Redraw so existing GIF messages pick up their star state.
                app.render_messages();
            },
        );
    }

    /// A star button (top-right overlay) that favourites or unfavourites the
    /// given GIF. It shows filled when the GIF is in the favourites cache,
    /// outline otherwise, and reveals on hover (styled by `kc-gif-star`).
    pub(crate) fn gif_star(self: &Rc<Self>, gif: &kc_http::Gif) -> gtk::Button {
        let favorited = crate::gif_favorites::is_favorited(&gif.url, &gif.src);
        let star = gtk::Button::new();
        star.add_css_class("flat");
        star.add_css_class("circular");
        star.add_css_class("osd");
        star.add_css_class("kc-gif-star");
        star.set_halign(gtk::Align::End);
        star.set_valign(gtk::Align::Start);
        star.set_margin_top(6);
        star.set_margin_end(6);
        crate::gif_favorites::set_star_icon(&star, favorited);

        let app = self.clone();
        let gif = gif.clone();
        star.connect_clicked(move |star| {
            app.toggle_gif_favorite(star, &gif);
        });
        star
    }

    /// Favourites or unfavourites `gif`, flipping the star icon optimistically,
    /// updating the shared cache, and syncing with Discord. On failure the icon
    /// is reverted and the status line explains.
    fn toggle_gif_favorite(self: &Rc<Self>, star: &gtk::Button, gif: &kc_http::Gif) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let now_favorite = !crate::gif_favorites::is_favorited(&gif.url, &gif.src);
        // Optimistic: flip the icon and the cache immediately.
        crate::gif_favorites::set_star_icon(star, now_favorite);
        if now_favorite {
            crate::gif_favorites::insert(gif.clone());
            // Starred out of a search: that is what you call it. (One in the
            // chat was not searched for.)
            if !gif.id.is_empty() && !GIF_TAB.with(std::cell::Cell::get) {
                crate::gif_search::found_by(gif, &GIF_QUERY.with_borrow(Clone::clone));
            }
        } else {
            crate::gif_favorites::remove(&gif.url, &gif.src);
        }

        let url = gif.url.clone();
        let src = if gif.src.is_empty() {
            gif.url.clone()
        } else {
            gif.src.clone()
        };
        let format = if gif.video {
            kc_http::FAVORITE_GIF_FORMAT_VIDEO
        } else {
            kc_http::FAVORITE_GIF_FORMAT_IMAGE
        };
        let (width, height) = (gif.width, gif.height);
        let gif = gif.clone();
        let star = star.downgrade();
        crate::video_setup::spawn_local(
            self,
            async move {
                http.set_favorite_gif(&url, &src, format, width, height, now_favorite)
                    .await
            },
            move |app, result| {
                if let Err(error) = result {
                    // Revert the optimistic change.
                    if now_favorite {
                        crate::gif_favorites::remove(&gif.url, &gif.src);
                    } else {
                        crate::gif_favorites::insert(gif.clone());
                    }
                    if let Some(star) = star.upgrade() {
                        crate::gif_favorites::set_star_icon(&star, !now_favorite);
                    }
                    let verb = if now_favorite {
                        "favorite"
                    } else {
                        "unfavorite"
                    };
                    app.set_status(&format!("Could not {verb} the GIF: {error}"));
                }
            },
        );
    }

    /// The demo of finding favourites: waits for the captions of the files in
    /// `KUBECORD_GIF_DIR` to be read, then looks for each of the searches in
    /// `KUBECORD_GIF_FIND` (separated by commas) and says what answers.
    pub(crate) fn demo_gif_words(self: &Rc<Self>) {
        let folder = std::env::var("KUBECORD_GIF_DIR").unwrap_or_default();
        let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path()).collect();
        files.sort();
        let gifs: Vec<kc_http::Gif> = files
            .iter()
            .filter_map(|path| {
                let url = glib::filename_to_uri(path, None).ok()?.to_string();
                Some(kc_http::Gif {
                    id: String::new(),
                    url: url.clone(),
                    src: url.clone(),
                    gif_src: url.clone(),
                    preview: url,
                    width: 498,
                    height: 280,
                    video: path.extension().is_some_and(|kind| kind == "mp4"),
                })
            })
            .collect();
        // KUBECORD_GIF_CLICK: a real mouse opens it, and it takes clicks.
        if std::env::var_os("KUBECORD_GIF_CLICK").is_none() {
            if let Some(popover) = self.gif_button.popover() {
                popover.set_autohide(false);
            }
            self.gif_button.popup();
        }
        // After the fetch the picker makes, which finds nothing here.
        let (app, favorites) = (self.clone(), gifs.clone());
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            crate::gif_favorites::set_all(favorites);
            app.load_gifs(String::new());
        });
        // KUBECORD_GIF_PAUSE: whether it stops, stays so after a restart (run
        // it twice with the same folders), and goes on.
        if std::env::var_os("KUBECORD_GIF_PAUSE").is_some() {
            glib::spawn_future_local(async move {
                let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
                let press = || GIF_READING.with_borrow(|reading| reading.as_ref().map(|reading| reading.pause.clone())).unwrap().emit_clicked();
                let read = || gifs.iter().filter(|gif| !crate::gif_captions::unread(gif)).count();
                let shows = || {
                    GIF_READING.with_borrow(|reading| {
                        let reading = reading.as_ref().unwrap();
                        format!("{:?}, shown {}", reading.text.text(), reading.row.is_mapped())
                    })
                };
                wait(5000).await;
                eprintln!("gif-pause: starts paused {}, {}", crate::gif_captions::paused(), shows());
                if !crate::gif_captions::paused() {
                    press();
                    // The one being read ends.
                    wait(2500).await;
                }
                let before = read();
                wait(3000).await;
                eprintln!("gif-pause: paused: {before} then {} of {}, {}", read(), gifs.len(), shows());
                if std::env::var("KUBECORD_GIF_PAUSE").as_deref() == Ok("resume") {
                    press();
                    wait(5000).await;
                    eprintln!("gif-pause: resumed: {}, {}", read(), shows());
                }
                wait(1000).await;
                eprintln!("gif-pause: end");
            });
            return;
        }
        // KUBECORD_GIF_FAST: hurried, by the button.
        if std::env::var_os("KUBECORD_GIF_FAST").is_some() {
            glib::timeout_add_local_once(Duration::from_millis(1600), || {
                let button = GIF_READING.with_borrow(|reading| reading.as_ref().map(|reading| reading.fast.clone()));
                if let Some(button) = button {
                    eprintln!("gif-words: fast at first: {}", button.is_active());
                    button.emit_clicked();
                    eprintln!("gif-words: fast: {}", crate::gif_captions::fast());
                }
            });
        }
        let started = std::time::Instant::now();
        // How long the window was held up, while reading and after: the same
        // GIFs play in both.
        let (last, held) = (std::cell::Cell::new(std::time::Instant::now()), std::cell::RefCell::new([Vec::new(), Vec::new()]));
        let (favorites, after) = (gifs.clone(), std::cell::Cell::new(None::<std::time::Instant>));
        glib::timeout_add_local_full(Duration::from_millis(2), glib::Priority::HIGH, move || {
            let now = std::time::Instant::now();
            let gap = now.duration_since(last.replace(now)).as_secs_f64() * 1000.0;
            if started.elapsed() < Duration::from_secs(3) {
                return glib::ControlFlow::Continue;
            }
            let reading = favorites.iter().any(crate::gif_captions::unread);
            if !reading && after.get().is_none() {
                after.set(Some(now));
            }
            held.borrow_mut()[usize::from(!reading)].push(gap);
            if gap > 10.0 {
                eprintln!("gif-words: held {gap:.1} ms at {:.2} s", started.elapsed().as_secs_f64());
            }
            if after.get().is_none_or(|since| since.elapsed() < Duration::from_secs(8)) {
                return glib::ControlFlow::Continue;
            }
            for (gaps, what) in held.borrow().iter().zip(["while reading", "after"]) {
                let over = |most: f64| gaps.iter().filter(|gap| **gap > most).count();
                let time: f64 = gaps.iter().sum::<f64>() / 1000.0;
                eprintln!(
                    "gif-words: held up {what} ({time:.1} s): {:.1} times a second over 8 ms, {:.1} over 16 ms, longest {:.1} ms",
                    over(8.0) as f64 / time,
                    over(16.0) as f64 / time,
                    gaps.iter().copied().fold(0.0, f64::max)
                );
            }
            glib::ControlFlow::Break
        });
        glib::timeout_add_local(Duration::from_millis(200), move || {
            let known: Vec<_> = gifs.iter().map(crate::gif_search::known).collect();
            if known.iter().any(|known| known.caption.is_none()) && started.elapsed() < Duration::from_secs(60) {
                return glib::ControlFlow::Continue;
            }
            eprintln!("gif-words: read in {:.1} s", started.elapsed().as_secs_f64());
            for (gif, known) in gifs.iter().zip(&known) {
                eprintln!("gif-words: {} says {:?}", gif.url.rsplit('/').next().unwrap_or_default(), known.caption);
            }
            for count in [200, 1000, 5000] {
                let queries = ["cat", "production friday", "finaly simpley working", "zzzzzzzz"];
                eprintln!("gif-words: {count} favourites: {:.2?} ms", crate::gif_search::time_search(count, &queries));
            }
            for query in std::env::var("KUBECORD_GIF_FIND").unwrap_or_default().split(',') {
                let found = crate::gif_search::search(query, &gifs);
                let found: Vec<_> = found.iter().map(|gif| gif.url.rsplit('/').next().unwrap_or_default()).collect();
                eprintln!("gif-words: {query:?} finds {found:?}");
            }
            glib::ControlFlow::Break
        });
    }

    /// Development aid: opens the GIF picker and fills it with made-up
    /// Favorites and Trending results (the demo REST points nowhere, so real
    /// favourites/trending cannot load). Returns the picker popover so the
    /// demo can save it.
    pub(crate) fn demo_gif_picker(self: &Rc<Self>) -> Option<gtk::Popover> {
        let url =
            "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif";
        let make = |count: usize| -> Vec<kc_http::Gif> {
            (0..count)
                .map(|index| kc_http::Gif {
                    id: index.to_string(),
                    url: url.to_owned(),
                    src: url.to_owned(),
                    gif_src: url.to_owned(),
                    preview: url.to_owned(),
                    // Square, 16:9, 4:3, 9:16 and a wide strip.
                    width: [400, 640, 480, 360, 500][index % 5],
                    height: [400, 360, 360, 640, 200][index % 5],
                    video: false,
                })
                .collect()
        };
        let popover = self.gif_button.popover();
        // A demo cannot take the input grab an auto-hiding popover needs.
        if let Some(popover) = &popover {
            popover.set_autohide(false);
        }
        self.gif_button.popup();
        // `popup` runs the show handler, which clears the cache and kicks off a
        // (dead) favourites fetch. Seed the cache so that pending fetch shows
        // these made-up favourites instead of nothing, on the Favorited tab.
        GIF_QUERY.with_borrow_mut(|current| current.clear());
        GIF_TAB.with(|t| t.set(true));
        crate::gif_favorites::set_all(make(6));
        // KUBECORD_GIF_MANY: many results (`gif`, or a video URL to play
        // them as videos), and the grid scrolled down, to see the ones
        // scrolled to start.
        if let Ok(many) = std::env::var("KUBECORD_GIF_MANY") {
            let results: Vec<kc_http::Gif> = make(30)
                .into_iter()
                .map(|gif| {
                    if many == "gif" {
                        gif
                    } else {
                        kc_http::Gif {
                            src: many.clone(),
                            video: true,
                            ..gif
                        }
                    }
                })
                .collect();
            crate::gif_favorites::set_all(results.clone());
            self.show_gifs(results);
            if let Some(popover) = popover.clone() {
                glib::timeout_add_local_once(Duration::from_millis(3000), move || {
                    let mut stack = vec![popover.upcast::<gtk::Widget>()];
                    while let Some(widget) = stack.pop() {
                        if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>() {
                            let adjustment = scroll.vadjustment();
                            if adjustment.upper() <= adjustment.page_size() {
                                continue;
                            }
                            let half = (adjustment.upper() - adjustment.page_size()) / 2.0;
                            adjustment.set_value(half);
                            eprintln!(
                                "demo: picker scrolled to {} of {}",
                                adjustment.value(),
                                adjustment.upper()
                            );
                        }
                        let mut child = widget.first_child();
                        while let Some(next) = child {
                            child = next.next_sibling();
                            stack.push(next);
                        }
                    }
                });
            }
            return popover;
        }
        self.show_gifs(make(10));
        // The favourites fetch the opening started fails here (no network)
        // and empties the grid: fill it again once that has happened.
        let app = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(1000), move || {
            crate::gif_favorites::set_all(make(10));
            app.show_gifs(make(10));
            glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                if let Some(grid) = GIF_SECTIONS.with_borrow(Clone::clone) {
                    for (index, column) in grid.columns.iter().enumerate() {
                        let mut tiles = Vec::new();
                        let mut child = column.first_child();
                        while let Some(tile) = child {
                            tiles.push(tile.height());
                            child = tile.next_sibling();
                        }
                        eprintln!("demo: gif column {index} tile heights {tiles:?}");
                    }
                    if let (Ok(path), Some(popover)) = (std::env::var("KUBECORD_SCREENSHOT"), grid.root.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>()) {
                        let saved = crate::app::save_window_png(&popover, std::path::Path::new(&format!("{path}.gifs.png")));
                        eprintln!("demo: gif picker saved: {saved:?}");
                    }
                }
            });
        });
        popover
    }

    /// Sends a message that did not come from the composer (a picked GIF).
    fn send_text(self: &Rc<Self>, content: String) {
        let Some(channel) = self
            .with_session(|session| session.selected_channel)
            .flatten()
        else {
            return;
        };
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.follow_sent_message(channel);
        self.spawn(
            async move { http.send_message(channel, &content, None).await },
            |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Message not sent: {error}"));
                }
            },
        );
    }

    // -- autocomplete ----------------------------------------------------

    /// The `@`, `#` or `:` token that ends at the cursor, with its start
    /// offset in characters.
    fn completion_token(&self) -> Option<(char, String, i32)> {
        let buffer = self.composer.buffer();
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        // One character per position (emoji images are U+FFFC), so the
        // offset below is a buffer offset.
        let before = buffer
            .slice(&buffer.start_iter(), &cursor, true)
            .to_string();
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| !ch.is_whitespace())
            .last()
            .map(|(index, _)| index)?;
        let token = &before[start..];
        let trigger = token.chars().next()?;
        if !matches!(trigger, '@' | '#' | ':') {
            return None;
        }
        let query = &token[trigger.len_utf8()..];
        // `:` needs two characters so smileys do not open the list.
        if trigger == ':' && query.chars().count() < 2 {
            return None;
        }
        if query.contains(['@', '#', ':']) {
            return None;
        }
        let offset = before[..start].chars().count() as i32;
        Some((trigger, query.to_lowercase(), offset))
    }

    /// Shows suggestions again for what is typed now.
    pub(crate) fn refresh_completion(self: &Rc<Self>) {
        self.update_completion();
    }

    fn update_completion(self: &Rc<Self>) {
        // A command line has suggestions of its own.
        let buffer = self.composer.buffer();
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let before = buffer.slice(&buffer.start_iter(), &cursor, true).to_string();
        if let Some((matches, hint)) = self.slash_completions(&before) {
            self.show_completions(matches, hint);
            return;
        }
        let Some((trigger, query, _)) = self.completion_token() else {
            self.completion.popdown();
            return;
        };
        let matches: Vec<Completion> = self
            .with_session(|session| {
                let channel_id = session.selected_channel?;
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                let nitro = session.user.as_ref().is_some_and(|user| user.has_nitro());
                Some(session.store.read(|state| {
                    match trigger {
                        '@' => {
                            let mut users: Vec<&kc_state::User> = match guild {
                                Some(guild) => state
                                    .guild_members
                                    .get(&guild)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|id| state.users.get(id))
                                    .collect(),
                                None => state
                                    .channels
                                    .get(&channel_id)
                                    .and_then(|channel| channel.recipients.as_ref())
                                    .into_iter()
                                    .flatten()
                                    .collect(),
                            };
                            users.sort_by_key(|user| user.username.clone());
                            users
                                .into_iter()
                                .filter_map(|user| {
                                    let name = state.display_name(guild, user);
                                    let hit = name.to_lowercase().contains(&query)
                                        || user.username.to_lowercase().contains(&query);
                                    hit.then(|| Completion {
                                        display: format!("@{name}"),
                                        raw: format!("<@{}>", user.id),
                                        span: None,
                                        trail: true,
                                        detail: user.username.clone(),
                                        glyph: None,
                                        icon: Some(cdn::user_avatar(
                                            user.id,
                                            user.avatar.as_deref(),
                                            48,
                                        )),
                                        title: name,
                                    })
                                })
                                .take(COMPLETIONS)
                                .collect()
                        }
                        '#' => guild
                            .map(|guild| state.channel_tree(guild))
                            .unwrap_or_default()
                            .into_iter()
                            .flat_map(|section| section.channels)
                            .filter(|channel| {
                                matches!(
                                    channel.kind,
                                    ChannelType::GuildText
                                        | ChannelType::GuildAnnouncement
                                        | ChannelType::GuildForum
                                ) || channel.kind.is_thread()
                            })
                            .filter(|channel| {
                                channel.display_name().to_lowercase().contains(&query)
                            })
                            .take(COMPLETIONS)
                            .map(|channel| Completion {
                                title: format!("#{}", channel.display_name()),
                                detail: String::new(),
                                icon: None,
                                glyph: None,
                                display: format!("#{}", channel.display_name()),
                                raw: format!("<#{}>", channel.id),
                                span: None,
                                trail: true,
                            })
                            .collect(),
                        // Your most used first; otherwise server emoji, then
                        // standard ones by shortcode (those that start with
                        // the query before the rest).
                        _ => {
                            let mut found: Vec<(String, Completion)> = state
                                .sendable_emojis(guild, nitro)
                                .into_iter()
                                .flat_map(|(_, emojis)| emojis)
                                .filter(|emoji| emoji.name.to_lowercase().contains(&query))
                                .map(|emoji| (crate::emoji_usage::custom_key(emoji.id), Completion {
                                    title: format!(":{}:", emoji.name),
                                    detail: String::new(),
                                    icon: Some(cdn::emoji(emoji.id, false, 48)),
                                    glyph: None,
                                    display: format!(":{}:", emoji.name),
                                    raw: emoji.mention(),
                                    span: None,
                                    trail: true,
                                }))
                                .collect();
                            found.extend(
                                standard_emoji_matches(&query, usize::MAX)
                                    .into_iter()
                                    .map(|found| (crate::emoji_usage::standard_key(&found.raw), found)),
                            );
                            // Stable: unused ones keep the order above.
                            found.sort_by_cached_key(|(key, _)| crate::emoji_usage::rank(key));
                            found.into_iter().take(COMPLETIONS).map(|(_, found)| found).collect()
                        }
                    }
                }))
            })
            .flatten()
            .unwrap_or_default();

        // Ask the gateway for members we have not seen; the list refreshes
        // when the chunk arrives and the user keeps typing.
        if trigger == '@'
            && query.chars().count() >= 2
            && matches.len() < COMPLETIONS
            && let Some(guild) = self
                .with_session(|session| session.selected_guild.filter(|_| !session.dm_mode))
                .flatten()
            && let Some((account, _, _)) = self.active()
        {
            search_members_soon(account, guild, &query, 10);
        }

        self.show_completions(matches, false);
    }

    /// Shows `matches` in the list above the composer (or hides it when
    /// there are none). A `hint` list leaves Enter to send.
    fn show_completions(&self, matches: Vec<Completion>, hint: bool) {
        COMPLETION_HINT.set(hint);
        if matches.is_empty() {
            self.completion.popdown();
            return;
        }
        clear_list(&self.completion_list);
        for completion in &matches {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_margin_top(2);
            row.set_margin_bottom(2);
            if let Some(glyph) = &completion.glyph {
                match crate::discord_emoji::image(glyph, 24) {
                    Some(image) => row.append(&image),
                    None => row.append(&label(glyph, &["kc-completion-glyph"])),
                }
            } else if let Some(icon) = &completion.icon {
                row.append(&self.images.avatar(24, &completion.title, Some(icon)));
            }
            row.append(&label(&completion.title, &[]));
            if !completion.detail.is_empty() {
                row.append(&label(&completion.detail, &["dim-label", "caption"]));
            }
            self.completion_list.append(&row);
        }
        if let Some(first) = self.completion_list.row_at_index(0) {
            self.completion_list.select_row(Some(&first));
        }
        COMPLETIONS_SHOWN.with_borrow_mut(|shown| *shown = matches);
        self.completion.popup();
    }

    fn move_completion(&self, step: i32) {
        let count = COMPLETIONS_SHOWN.with_borrow(Vec::len) as i32;
        if count == 0 {
            return;
        }
        let current = self
            .completion_list
            .selected_row()
            .map_or(0, |row| row.index());
        let next = (current + step).rem_euclid(count);
        if let Some(row) = self.completion_list.row_at_index(next) {
            self.completion_list.select_row(Some(&row));
        }
    }

    fn accept_completion(self: &Rc<Self>) {
        let index = self
            .completion_list
            .selected_row()
            .map_or(0, |row| row.index()) as usize;
        let chosen = COMPLETIONS_SHOWN
            .with_borrow(|shown| shown.get(index).map(|c| (c.display.clone(), c.raw.clone())));
        let span = COMPLETIONS_SHOWN
            .with_borrow(|shown| shown.get(index).map(|c| (c.span, c.trail)));
        let buffer = self.composer.buffer();
        // "Choose a File…" for a command's file option.
        if let (Some((_, raw)), Some((Some(span), _))) = (chosen.as_ref(), span)
            && let Some(option) = raw.strip_prefix(crate::slash::PICK_FILE)
        {
            self.completion.popdown();
            self.pick_command_file(option.to_owned(), span);
            return;
        }
        if let (Some((display, raw)), Some((Some((from, to)), trail))) = (chosen.clone(), span) {
            let mut start = buffer.iter_at_offset(from);
            let mut end = buffer.iter_at_offset(to);
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &display);
            if trail {
                buffer.insert(&mut start, " ");
            }
            buffer.place_cursor(&start);
            if display != raw {
                remember_token(display, raw);
            }
            // What comes next (a subcommand, the options) may have
            // suggestions of its own.
            self.completion.popdown();
            return;
        }
        let (Some((display, raw)), Some((_, _, offset))) = (chosen, self.completion_token()) else {
            self.completion.popdown();
            return;
        };
        let mut start = buffer.iter_at_offset(offset);
        let mut end = buffer.iter_at_mark(&buffer.get_insert());
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, &format!("{display} "));
        if display != raw {
            remember_token(display, raw);
        }
        self.completion.popdown();
    }
}

thread_local! {
    static GIF_SECTIONS: std::cell::RefCell<Option<GifGrid>> = const { std::cell::RefCell::new(None) };
    static GIF_QUERY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// Which tab is showing: true = Favorited, false = Search.
    static GIF_TAB: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Whether the GIF categories were asked for this session (the web
    /// client asks once, when its picker first opens).
    static GIF_CATEGORIES_ASKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Servers whose top emoji were asked for this session.
    static TOP_EMOJIS_ASKED: std::cell::RefCell<std::collections::HashSet<Snowflake>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// The full current result set; rendered into the flow a page at a time as
    /// the user scrolls to the bottom.
    static GIF_BUFFER: std::cell::RefCell<Vec<kc_http::Gif>> = const { std::cell::RefCell::new(Vec::new()) };
    /// How many tiles of `GIF_BUFFER` have been rendered so far.
    static GIF_RENDERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The picker's loading spinner, shown while a fetch is in flight.
    /// Shown when no favourite answers what was typed.
    /// How far reading the captions has come: the row, its text and bar.
    static GIF_READING: std::cell::RefCell<Option<GifReading>> = const { std::cell::RefCell::new(None) };
    static GIF_NONE: std::cell::RefCell<Option<gtk::Label>> = const { std::cell::RefCell::new(None) };
    static GIF_SPINNER: std::cell::RefCell<Option<libadwaita::Spinner>> = const { std::cell::RefCell::new(None) };
}

/// Whether `url` points at a video the pixbuf still-loader cannot render (so a
/// tile must play it rather than fall back to a static preview).
pub(crate) fn is_video_url(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    path.ends_with(".mp4")
        || path.ends_with(".webm")
        || path.ends_with(".mov")
        || path.ends_with(".gifv")
}

/// A fresh GIF-tile flow (two columns), configured as the picker wants it.
/// How wide a GIF is in the picker (its column).
const GIF_TILE_WIDTH: i32 = 180;

/// How tall a `width` by `height` GIF is in the picker: its shape at the
/// column's width (16:9 short, 9:16 tall), within reason. 110 when its size
/// is not known.
fn gif_tile_height(width: u32, height: u32) -> i32 {
    if width == 0 || height == 0 {
        return 110;
    }
    let tall = f64::from(GIF_TILE_WIDTH) * f64::from(height) / f64::from(width);
    (tall.round() as i32).clamp(48, 3 * GIF_TILE_WIDTH)
}

/// The picker's GIFs in two columns of one width, each GIF as tall as its
/// shape and going under the column that is shorter so far (no gaps under
/// short ones, as rows of a grid would leave).
#[derive(Clone)]
struct GifGrid {
    root: gtk::Box,
    columns: [gtk::Box; 2],
    heights: std::rc::Rc<[std::cell::Cell<i32>; 2]>,
}

/// Which of two columns `heights` high the next tile goes in: the shorter,
/// the first when even.
fn shorter_column(heights: [i32; 2]) -> usize {
    usize::from(heights[1] < heights[0])
}

impl GifGrid {
    const SPACING: i32 = 6;

    fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, Self::SPACING);
        root.set_homogeneous(true);
        root.set_valign(gtk::Align::Start);
        let column = || {
            let column = gtk::Box::new(gtk::Orientation::Vertical, Self::SPACING);
            column.set_valign(gtk::Align::Start);
            root.append(&column);
            column
        };
        let columns = [column(), column()];
        Self { root, columns, heights: std::rc::Rc::default() }
    }

    fn clear(&self) {
        for (column, height) in self.columns.iter().zip(self.heights.iter()) {
            while let Some(child) = column.first_child() {
                column.remove(&child);
            }
            height.set(0);
        }
    }

    /// Adds `tile`, `height` tall, under the shorter column.
    fn add(&self, tile: &gtk::Widget, height: i32) {
        let index = shorter_column([self.heights[0].get(), self.heights[1].get()]);
        self.columns[index].append(tile);
        let column = &self.heights[index];
        column.set(column.get() + height + Self::SPACING);
    }
}

/// How far reading the captions of the favourites has come.
struct GifReading {
    row: gtk::Box,
    turning: libadwaita::Spinner,
    text: gtk::Label,
    pause: gtk::Button,
    fast: gtk::ToggleButton,
    progress: gtk::ProgressBar,
}

/// What the button that hurries the reading says, as it is now.
fn fast_text(fast: bool) -> &'static str {
    if fast {
        "Reading fast, on all of your processor. Click to read one at a time."
    } else {
        "Read faster: many at once, on all of your processor"
    }
}

/// Says that no favourite answers the search, or stops saying it.
fn show_no_gif(show: bool) {
    GIF_NONE.with_borrow(|none| {
        if let Some(none) = none {
            none.set_text(no_gif_text());
            none.set_visible(show);
        }
    });
}

fn no_gif_text() -> &'static str {
    let reading = crate::gif_favorites::with(|cache| cache.unwrap_or_default().iter().any(crate::gif_captions::unread));
    if reading && crate::gif_captions::paused() {
        "Nothing among those read so far.\nReading captions is paused."
    } else if reading {
        "Nothing yet. Captions are still being read:\nwhat matches shows up here."
    } else {
        "No favorite matches.\nRight-click one to give it words of your own."
    }
}

/// Asks for words of your own for a favourite, at `(x, y)` of its tile.
fn ask_gif_words(tile: &gtk::Widget, x: f64, y: f64, gif: &kc_http::Gif) {
    // On what stays when the tiles are shown anew, inside the picker: it
    // stays open beneath.
    let Some(picker) = tile.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() else {
        return;
    };
    let Some((content, at)) = picker.child().and_then(|content| {
        let at = tile.compute_point(&content, &gtk::graphene::Point::new(x as f32, y as f32))?;
        Some((content, at))
    }) else {
        return;
    };
    let popover = gtk::Popover::new();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (margin, set) in [(8, gtk::Widget::set_margin_top as fn(&gtk::Widget, i32)), (8, gtk::Widget::set_margin_bottom), (8, gtk::Widget::set_margin_start), (8, gtk::Widget::set_margin_end)] {
        set(column.upcast_ref(), margin);
    }
    let title = label("What would you call it?", &["heading"]);
    title.set_xalign(0.0);
    column.append(&title);
    let entry = gtk::Entry::new();
    entry.set_width_chars(26);
    entry.set_placeholder_text(Some("Words to find it by"));
    entry.set_text(&crate::gif_search::known(gif).words);
    entry.set_icon_from_icon_name(gtk::EntryIconPosition::Secondary, Some("object-select-symbolic"));
    entry.set_icon_tooltip_text(gtk::EntryIconPosition::Secondary, Some("Save"));
    column.append(&entry);
    popover.set_child(Some(&column));
    popover.set_parent(&content);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    let down = popover.downgrade();
    entry.connect_activate(move |_| {
        if let Some(popover) = down.upgrade() {
            popover.popdown();
        }
    });
    let down = popover.downgrade();
    entry.connect_icon_press(move |_, _| {
        if let Some(popover) = down.upgrade() {
            popover.popdown();
        }
    });
    // Kept however it closes: a click beside it is no reason to lose them.
    let gif = gif.clone();
    popover.connect_closed(move |popover| {
        crate::gif_search::set_words(&gif, &entry.text());
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// A slowmode duration as Discord words it: "45s", "2m 5s", "1h 30m".
fn slowmode_text(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 if seconds % 60 == 0 => format!("{}m", seconds / 60),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ if seconds % 3600 / 60 == 0 => format!("{}h", seconds / 3600),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// An empty grid of picker emoji, eight to a row.
/// The emoji of `group` a picker offers. Discord's go up to Unicode 15.1;
/// newer ones may be missing from the system emoji font and draw as boxes.
fn pickable(group: emojis::Group) -> impl Iterator<Item = &'static emojis::Emoji> {
    group.emojis().filter(|emoji| {
        emoji.skin_tone().is_none_or(|tone| tone == emojis::SkinTone::Default)
            && emoji.unicode_version() <= emojis::UnicodeVersion::new(15, 1)
    })
}

fn standard_emoji_button(emoji: &'static emojis::Emoji, on_pick: &Rc<dyn Fn(&str)>) -> gtk::Button {
    let button = match crate::discord_emoji::image(emoji.as_str(), PICKER_EMOJI_SIZE) {
        Some(image) => {
            let button = gtk::Button::new();
            button.set_child(Some(&image));
            button
        }
        None => gtk::Button::with_label(emoji.as_str()),
    };
    button.add_css_class("flat");
    button.add_css_class("kc-picker-emoji");
    button.add_css_class("kc-standard-emoji");
    let code = emoji.shortcode().unwrap_or(emoji.name());
    button.set_tooltip_text(Some(&format!(":{code}:")));
    let text = emoji.as_str();
    let pick = on_pick.clone();
    button.connect_clicked(move |_| pick(text));
    button
}

/// Standard emoji whose shortcode holds `query`, those starting with it
/// first, at most `limit`.
fn standard_emoji_matches(query: &str, limit: usize) -> Vec<Completion> {
    let mut hits: Vec<(bool, &str, &'static emojis::Emoji)> = emojis::iter()
        .filter(|emoji| emoji.skin_tone().is_none_or(|tone| tone == emojis::SkinTone::Default))
        .filter_map(|emoji| {
            let code = emoji.shortcodes().find(|code| code.contains(query))?;
            Some((!code.starts_with(query), code, emoji))
        })
        .collect();
    hits.sort_by_key(|(later, code, _)| (*later, code.len()));
    hits.into_iter()
        .take(limit)
        .map(|(_, code, emoji)| Completion {
            title: format!(":{code}:"),
            detail: String::new(),
            icon: None,
            glyph: Some(emoji.as_str().to_owned()),
            display: emoji.as_str().to_owned(),
            raw: emoji.as_str().to_owned(),
            span: None,
            trail: true,
        })
        .collect()
}

/// `:name:` shortcodes in `text` made emoji: standard ones become the
/// emoji, `custom(name)` gives others (server emoji) their `<:name:id>`.
/// Code (`inline` and fenced) is left alone, as Discord does.
fn expand_shortcodes(text: &str, custom: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        // Code spans pass through untouched.
        if let Some(after) = rest.strip_prefix("```") {
            let end = after.find("```").map_or(rest.len(), |end| end + 6);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`') {
            let end = after.find('`').map_or(rest.len(), |end| end + 2);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix(':') {
            let name_len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+')))
                .unwrap_or(after.len());
            let name = &after[..name_len];
            if !name.is_empty() && after[name_len..].starts_with(':') {
                let found = emojis::get_by_shortcode(name)
                    .map(|emoji| emoji.as_str().to_owned())
                    .or_else(|| custom(name));
                if let Some(found) = found {
                    out.push_str(&found);
                    rest = &after[name_len + 1..];
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The standard emoji for a `:name:` that has just been closed at the end
/// of `before` (the text before the cursor), with its length in characters.
/// Not inside inline code.
fn closed_shortcode(before: &str) -> Option<(&'static str, usize)> {
    let body = before.strip_suffix(':')?;
    let start = body.rfind(':')?;
    let name = &body[start + 1..];
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        || before[..start].matches('`').count() % 2 == 1
    {
        return None;
    }
    let emoji = emojis::get_by_shortcode(name)?;
    Some((emoji.as_str(), name.chars().count() + 2))
}

/// What the autocomplete list shows (for the demo's checks).
pub(crate) fn completion_titles() -> Vec<String> {
    COMPLETIONS_SHOWN.with_borrow(|shown| shown.iter().map(|c| c.title.clone()).collect())
}

fn remember_token(display: String, raw: String) {
    TOKENS.with_borrow_mut(|tokens| {
        if !tokens.iter().any(|(known, _)| *known == display) {
            // Longer tokens first, so `@Ann` cannot clobber `@Anna`.
            tokens.push((display, raw));
            tokens.sort_by_key(|(display, _)| std::cmp::Reverse(display.len()));
        }
    });
}

impl AppState {
    /// Sets whether others see you typing, from the bar or from Settings.
    pub(crate) fn set_send_typing(self: &Rc<Self>, send: bool) {
        self.update_prefs(|prefs| prefs.send_typing = send);
        self.render_typing_toggle();
    }

    /// Shows the typing setting on the message bar's button.
    pub(crate) fn render_typing_toggle(&self) {
        let send = self.capture.borrow().send_typing;
        let (icon, tooltip) = if send {
            (
                "view-reveal-symbolic",
                "Others can see when you're typing. Click to type unseen.",
            )
        } else {
            (
                "view-conceal-symbolic",
                "You're typing unseen. Click to let others see when you're typing.",
            )
        };
        self.typing_toggle.set_icon_name(icon);
        self.typing_toggle.set_tooltip_text(Some(tooltip));
        if send {
            self.typing_toggle.remove_css_class("kc-typing-hidden");
        } else {
            self.typing_toggle.add_css_class("kc-typing-hidden");
        }
    }
}

/// The scrolled area under a picker's search entry.
/// A representative emoji for each category, shown in the jump-to-section bar.
fn group_icon(group: emojis::Group) -> &'static str {
    match group {
        emojis::Group::SmileysAndEmotion => "😀",
        emojis::Group::PeopleAndBody => "🧑",
        emojis::Group::AnimalsAndNature => "🐻",
        emojis::Group::FoodAndDrink => "🍔",
        emojis::Group::TravelAndPlaces => "✈\u{fe0f}",
        emojis::Group::Activities => "⚽",
        emojis::Group::Objects => "💡",
        emojis::Group::Symbols => "❤\u{fe0f}",
        emojis::Group::Flags => "🏁",
    }
}

/// A Unicode emoji category's name, as Discord shows it.
fn group_title(group: emojis::Group) -> &'static str {
    match group {
        emojis::Group::SmileysAndEmotion => "Smileys & Emotion",
        emojis::Group::PeopleAndBody => "People & Body",
        emojis::Group::AnimalsAndNature => "Animals & Nature",
        emojis::Group::FoodAndDrink => "Food & Drink",
        emojis::Group::TravelAndPlaces => "Travel & Places",
        emojis::Group::Activities => "Activities",
        emojis::Group::Objects => "Objects",
        emojis::Group::Symbols => "Symbols",
        emojis::Group::Flags => "Flags",
    }
}

#[cfg(test)]
mod slowmode_tests {
    use super::*;

    #[test]
    fn slowmode_durations_read_like_discord() {
        assert_eq!(slowmode_text(Duration::from_millis(4_200)), "5s");
        assert_eq!(slowmode_text(Duration::from_secs(59)), "59s");
        assert_eq!(slowmode_text(Duration::from_secs(120)), "2m");
        assert_eq!(slowmode_text(Duration::from_secs(125)), "2m 5s");
        assert_eq!(slowmode_text(Duration::from_secs(3600)), "1h");
        assert_eq!(slowmode_text(Duration::from_secs(5400)), "1h 30m");
    }
}

/// The narrowest an attached file's card gets (room for its name).
const UPLOAD_CARD_MIN: i32 = 136;
/// How tall an attached picture's preview is.
const PREVIEW_HEIGHT: i32 = 160;
/// The widest an attached picture's preview gets (a wider picture is shown
/// whole, shorter).
const PREVIEW_MAX_WIDTH: i32 = 360;
/// The narrowest it gets (a taller picture is shown whole, narrower).
const PREVIEW_MIN_WIDTH: i32 = 40;
/// Its height: the preview, its name and size, and its padding (as
/// measured).
const UPLOAD_CARD_HEIGHT: i32 = 217;
/// The longest side of an attached picture's preview, in pixels.
const PREVIEW_SIZE: i32 = 320;

thread_local! {
    /// Attached pictures' previews, by file (the address of its bytes).
    static PREVIEWS: RefCell<HashMap<usize, gtk::gdk::Texture>> = RefCell::new(HashMap::new());
}

/// The size a picture of `width` x `height` is previewed at: whole, at its
/// own shape, [`PREVIEW_HEIGHT`] tall unless that would make it wider than
/// [`PREVIEW_MAX_WIDTH`].
fn preview_fit(width: i32, height: i32) -> (i32, i32) {
    if width <= 0 || height <= 0 {
        return (PREVIEW_HEIGHT, PREVIEW_HEIGHT);
    }
    let (width, height) = (f64::from(width), f64::from(height));
    let preview = f64::from(PREVIEW_HEIGHT);
    let across = width * preview / height;
    if across > f64::from(PREVIEW_MAX_WIDTH) {
        let max = f64::from(PREVIEW_MAX_WIDTH);
        return (PREVIEW_MAX_WIDTH, (height * max / width).round().max(1.0) as i32);
    }
    (across.round().max(f64::from(PREVIEW_MIN_WIDTH)) as i32, PREVIEW_HEIGHT)
}

fn preview_key(upload: &Upload) -> usize {
    Arc::as_ptr(&upload.bytes) as usize
}

/// Where pictures being sent are copied so the "Sending…" row can show
/// them.
fn pending_directory() -> Option<std::path::PathBuf> {
    Some(kc_core::paths::cache_dir().ok()?.join("sending"))
}

/// The attachments a message being sent shows. Pictures are written to
/// `pending_directory` (named after the send's nonce) and shown from there;
/// other files show as their name and size.
fn pending_attachments(nonce: &str, uploads: &[Upload]) -> Vec<kc_state::Attachment> {
    let directory = pending_directory().filter(|dir| std::fs::create_dir_all(dir).is_ok());
    uploads
        .iter()
        .enumerate()
        .filter_map(|(index, upload)| {
            let content_type = kc_http::client::content_type(&upload.name);
            let mut size = None;
            let mut url = String::new();
            if let Some(directory) = &directory
                && upload_kind(&upload.name, &upload.bytes) == UploadKind::Picture
                && let Some(dimensions) = picture_size(&upload.bytes)
            {
                let extension = upload.name.rsplit_once('.').map_or("png", |(_, ext)| ext);
                let path = directory.join(format!("{nonce}-{index}.{extension}"));
                if std::fs::write(&path, upload.bytes.as_slice()).is_ok() {
                    url = format!("file://{}", path.display());
                    size = Some(dimensions);
                }
            }
            let content_type = if size.is_some() && content_type.is_empty() { "image/png" } else { content_type };
            serde_json::from_value(serde_json::json!({
                "id": index.to_string(),
                "filename": upload.name,
                "size": upload.bytes.len(),
                "url": url,
                "content_type": (!content_type.is_empty()).then_some(content_type),
                "width": size.map(|(width, _)| width),
                "height": size.map(|(_, height)| height),
            }))
            .ok()
        })
        .collect()
}

/// Removes the copies written for the send with this nonce.
fn remove_pending_files(nonce: &str) {
    let Some(entries) = pending_directory().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return;
    };
    let prefix = format!("{nonce}-");
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A picture's width and height, read from its header alone.
fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok().map(|decoder| decoder.dimensions());
    }
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    let found = Rc::new(std::cell::Cell::new(None));
    let seen = found.clone();
    loader.connect_size_prepared(move |_, width, height| {
        seen.set(Some((width.max(1) as u32, height.max(1) as u32)));
    });
    // The header comes first; feed it a piece at a time until the size is
    // known, without decoding the whole picture.
    for chunk in bytes.chunks(64 * 1024) {
        if loader.write(chunk).is_err() || found.get().is_some() {
            break;
        }
    }
    let _ = loader.close();
    found.get()
}

/// Whether an attached file is a picture (by its name, or its first bytes).
pub(crate) fn is_picture(name: &str, bytes: &[u8]) -> bool {
    upload_kind(name, bytes) == UploadKind::Picture
}

/// Whether the clipboard holds something the message box attaches.
fn pastes_as_upload(formats: &gtk::gdk::ContentFormats) -> bool {
    formats.contains_type(gtk::gdk::FileList::static_type())
        || formats.contains_type(gtk::gdk::Texture::static_type())
        || crate::platform::has_copied_files()
}

/// Makes Paste in `view`'s right-click menu work for pictures and files.
/// GTK turns the action off whenever it opens the menu (by mouse or
/// keyboard) with no text on the clipboard; Ctrl+V does not go by it. The
/// menu is made the first time it opens and shown after that check, so
/// once it shows is when to turn it back on.
fn paste_what_is_not_text(view: &gtk::TextView) {
    let children = view.observe_children();
    let weak = view.downgrade();
    let known: RefCell<Vec<glib::WeakRef<gtk::PopoverMenu>>> = RefCell::default();
    let watch = move |children: &gtk::gio::ListModel| {
        let mut known = known.borrow_mut();
        known.retain(|menu| menu.upgrade().is_some());
        for menu in children.iter::<glib::Object>().flatten().filter_map(|child| child.downcast::<gtk::PopoverMenu>().ok()) {
            if known.iter().any(|one| one.upgrade().as_ref() == Some(&menu)) {
                continue;
            }
            known.push(menu.downgrade());
            let weak = weak.clone();
            menu.connect_map(move |_| {
                if let Some(view) = weak.upgrade()
                    && view.is_editable()
                    && pastes_as_upload(&view.clipboard().formats())
                {
                    view.action_set_enabled("clipboard.paste", true);
                }
            });
        }
    };
    children.connect_items_changed(move |children, _, _, _| watch(children));
    // The list of children only tells while someone holds it.
    let children = RefCell::new(Some(children));
    view.connect_destroy(move |_| {
        children.take();
    });
}

/// Pastes the clipboard's text into `view` at the cursor, over any
/// selection, as GTK's own paste would.
fn paste_text(view: &gtk::TextView) {
    let view = view.clone();
    view.clipboard().read_text_async(gtk::gio::Cancellable::NONE, move |result| {
        let Ok(Some(text)) = result else {
            return;
        };
        let buffer = view.buffer();
        buffer.begin_user_action();
        buffer.delete_selection(true, view.is_editable());
        buffer.insert_at_cursor(&text);
        buffer.end_user_action();
        view.scroll_mark_onscreen(&buffer.get_insert());
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UploadKind {
    Picture,
    Video,
    Audio,
    Other,
}

/// What an attached file is, by its name (or its first bytes).
fn upload_kind(name: &str, bytes: &[u8]) -> UploadKind {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif" | "tif" | "tiff" => UploadKind::Picture,
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" => UploadKind::Video,
        "mp3" | "ogg" | "opus" | "wav" | "flac" | "m4a" | "aac" => UploadKind::Audio,
        _ if bytes.starts_with(&[0x89, b'P', b'N', b'G']) || bytes.starts_with(&[0xff, 0xd8, 0xff]) => {
            UploadKind::Picture
        }
        _ => UploadKind::Other,
    }
}

/// A picture's preview, at most [`PREVIEW_SIZE`] on its longer side (a
/// full-size photo would hold its whole size in memory just to be shown
/// small). Blocking: run away from the main thread.
fn upload_preview(bytes: &[u8]) -> Option<gtk::gdk::Texture> {
    use gtk::gdk_pixbuf::Pixbuf;
    let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from(bytes));
    let Ok(pixbuf) = Pixbuf::from_stream_at_scale(
        &stream,
        PREVIEW_SIZE,
        PREVIEW_SIZE,
        true,
        gtk::gio::Cancellable::NONE,
    ) else {
        // WebP and others GdkPixbuf cannot read.
        return crate::images::decode_blocking(bytes.to_vec());
    };
    let format = if pixbuf.has_alpha() {
        gtk::gdk::MemoryFormat::R8g8b8a8
    } else {
        gtk::gdk::MemoryFormat::R8g8b8
    };
    Some(
        gtk::gdk::MemoryTexture::new(
            pixbuf.width(),
            pixbuf.height(),
            format,
            &pixbuf.read_pixel_bytes(),
            pixbuf.rowstride() as usize,
        )
        .upcast(),
    )
}

/// Sends the next part of a split message.
type NextPart = Box<dyn FnOnce(&Rc<AppState>) + Send>;

/// What follows a part of a split message: sending the next part once it is
/// accepted, and, if it fails, the text of every part not sent.
pub(crate) struct Then {
    next: NextPart,
    unsent: String,
}

/// The mentions and emoji in the draft, with what they stand for.
pub(crate) fn composer_tokens() -> Vec<(String, String)> {
    TOKENS.with_borrow(Clone::clone)
}

/// Puts back a draft's mentions and emoji.
pub(crate) fn set_composer_tokens(tokens: Vec<(String, String)>) {
    TOKENS.with_borrow_mut(|current| *current = tokens);
}

/// The longest message Discord takes: 2000 characters, 4000 with Nitro.
const MESSAGE_LIMIT: usize = 2000;
const MESSAGE_LIMIT_NITRO: usize = 4000;
/// How close to the limit the counter starts showing what is left.
const LIMIT_WARNING: usize = 200;

/// `text` cut into messages of at most `limit` characters each, at the
/// best place available: a blank line, else a line break, else a space
/// (none of them in the first half of a part), else exactly at the limit;
/// never inside a `<...>` mention or custom emoji. A code block cut in two
/// is closed at the end of one part and reopened (with its language) at the
/// start of the next, so both still show as code.
pub(crate) fn split_message(text: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest: String = text.to_owned();
    // The fence a part has to reopen: "```" plus its language.
    let mut reopen: Option<String> = None;
    while !rest.is_empty() {
        let mut part = String::new();
        if let Some(fence) = &reopen {
            part.push_str(fence);
            part.push('\n');
        }
        // Room left in this part, keeping four characters to close a code
        // block that is still open where it is cut.
        let room = limit.saturating_sub(part.chars().count()).saturating_sub(4).max(1);
        if part.chars().count() + rest.chars().count() <= limit {
            part.push_str(&rest);
            parts.push(part);
            break;
        }
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        let hard = chars.get(room).map_or(rest.len(), |(byte, _)| *byte);
        let window = &rest[..hard];
        let half = window.len() / 2;
        let cut = [window.rfind("\n\n"), window.rfind('\n'), window.rfind(char::is_whitespace)]
            .into_iter()
            .flatten()
            .find(|at| *at >= half && *at > 0)
            .unwrap_or(hard);
        // Not inside <@123>, <#123>, <:name:123> and the like.
        let cut = match (window[..cut].rfind('<'), window[..cut].rfind('>')) {
            (Some(open), close) if close.is_none_or(|close| close < open) && open > 0 => open,
            _ => cut,
        };
        let (head, tail) = rest.split_at(cut);
        part.push_str(head.trim_end());
        // Is a code block open at the end of this part? (A reopened one
        // starts the part, so its fence line counts like any other.)
        let mut fence: Option<String> = None;
        for line in part.lines() {
            if let Some(after) = line.trim_start().strip_prefix("```") {
                fence = match fence {
                    Some(_) => None,
                    None => Some(format!("```{}", after.split_whitespace().next().unwrap_or(""))),
                };
            }
        }
        if fence.is_some() {
            part.push_str("\n```");
        }
        parts.push(part);
        reopen = fence;
        rest = tail.trim_start_matches([' ', '\t']).trim_start_matches('\n').to_owned();
        if reopen.is_none() {
            rest = rest.trim_start().to_owned();
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_is_offered_only_the_ways_it_can_go() {
        let free = LongSendLimits { slowmode: false, may_attach: true, files_full: false };
        assert!(free.allows(LongSend::Messages) && free.allows(LongSend::File));
        assert!(free.reason().is_empty());
        let slow = LongSendLimits { slowmode: true, ..free };
        assert!(!slow.allows(LongSend::Messages) && slow.allows(LongSend::File));
        for no_file in [
            LongSendLimits { may_attach: false, ..free },
            LongSendLimits { files_full: true, ..free },
        ] {
            assert!(no_file.allows(LongSend::Messages) && !no_file.allows(LongSend::File));
            assert!(!no_file.reason().is_empty());
        }
    }

    #[test]
    fn gifs_keep_their_shape_at_the_column_width() {
        assert_eq!(gif_tile_height(640, 360), 101); // 16:9, short
        assert_eq!(gif_tile_height(480, 360), 135); // 4:3, taller
        assert_eq!(gif_tile_height(400, 400), 180); // square
        assert_eq!(gif_tile_height(360, 640), 320); // 9:16, tall
        // Unknown size, and the extremes kept within reason.
        assert_eq!(gif_tile_height(0, 0), 110);
        assert_eq!(gif_tile_height(5000, 10), 48);
        assert_eq!(gif_tile_height(10, 5000), 540);
    }

    #[test]
    fn each_gif_goes_under_the_shorter_column() {
        assert_eq!(shorter_column([0, 0]), 0);
        assert_eq!(shorter_column([180, 0]), 1);
        assert_eq!(shorter_column([180, 320]), 0);
        assert_eq!(shorter_column([200, 200]), 0);
    }

    #[test]
    fn no_text_is_no_parts() {
        // send_current turns this into one empty part for the files.
        assert!(split_message("", 2000).is_empty());
    }

    #[test]
    fn short_messages_stay_whole() {
        assert_eq!(split_message("hello", 2000), ["hello"]);
        assert_eq!(split_message(&"a".repeat(2000), 2000).len(), 1);
    }

    #[test]
    fn long_messages_split_at_paragraphs_then_lines_then_spaces() {
        let text = format!("{}\n\n{}", "a".repeat(1500), "b".repeat(1500));
        assert_eq!(split_message(&text, 2000), ["a".repeat(1500), "b".repeat(1500)]);
        let words = "word ".repeat(1000);
        let parts = split_message(words.trim(), 2000);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
        assert!(parts.iter().all(|part| !part.starts_with(' ') && !part.ends_with(' ')));
        assert_eq!(parts.join(" "), words.trim());
    }

    #[test]
    fn text_without_spaces_is_cut_at_the_limit() {
        let parts = split_message(&"x".repeat(4500), 2000);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
        assert_eq!(parts.concat(), "x".repeat(4500));
    }

    #[test]
    fn mentions_and_custom_emoji_are_never_cut() {
        let text = format!("{}<:blob:123456789012345678> tail", "y".repeat(1990));
        let parts = split_message(&text, 2000);
        assert!(parts[1].starts_with("<:blob:123456789012345678>"), "{parts:?}");
    }

    #[test]
    fn a_code_block_cut_in_two_is_closed_and_reopened() {
        let code: String = (0..300).map(|n| format!("let line_{n} = {n};\n")).collect();
        let text = format!("look:\n```rust\n{code}```\ndone");
        let parts = split_message(&text, 2000);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000), "{:?}", parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>());
        assert!(parts[0].ends_with("\n```"));
        assert!(parts[1].starts_with("```rust\n"));
        for part in &parts {
            assert_eq!(part.matches("```").count() % 2, 0, "unbalanced: {part}");
        }
    }

    #[test]
    fn unicode_counts_characters_not_bytes() {
        let parts = split_message(&"é".repeat(3000), 2000);
        assert_eq!(parts.iter().map(|part| part.chars().count()).collect::<Vec<_>>().iter().sum::<usize>(), 3000);
        assert!(parts.iter().all(|part| part.chars().count() <= 2000));
    }

    #[test]
    fn previews_keep_the_whole_picture_at_its_shape() {
        assert_eq!(preview_fit(1200, 400), (PREVIEW_MAX_WIDTH, 120));
        assert_eq!(preview_fit(300, 900), (53, PREVIEW_HEIGHT));
        assert_eq!(preview_fit(400, 400), (PREVIEW_HEIGHT, PREVIEW_HEIGHT));
        assert_eq!(preview_fit(10, 4000), (PREVIEW_MIN_WIDTH, PREVIEW_HEIGHT));
        assert_eq!(preview_fit(0, 0), (PREVIEW_HEIGHT, PREVIEW_HEIGHT));
    }

    fn snap(text: &str) -> Snapshot {
        Snapshot {
            text: text.to_owned(),
            cursor: text.chars().count(),
        }
    }

    #[test]
    fn shortcodes_become_emoji_outside_code() {
        let custom = |name: &str| (name == "kubecord").then(|| "<:kubecord:42>".to_owned());
        assert_eq!(
            expand_shortcodes("hi :smile: and :kubecord: :nope: 12:30:45", &custom),
            "hi 😄 and <:kubecord:42> :nope: 12:30:45"
        );
        assert_eq!(expand_shortcodes("`:smile:` ```\n:smile:\n```", &custom), "`:smile:` ```\n:smile:\n```");
        assert_eq!(expand_shortcodes(":+1: :thumbsup:", &custom), "👍 👍");
    }

    #[test]
    fn a_closing_colon_finishes_a_shortcode() {
        assert_eq!(closed_shortcode("well :smile:"), Some(("😄", 7)));
        assert_eq!(closed_shortcode("well :nope:"), None);
        assert_eq!(closed_shortcode("`code :smile:"), None);
        assert_eq!(closed_shortcode("time 12:"), None);
    }

    #[test]
    fn standard_emoji_complete_by_shortcode() {
        let found = standard_emoji_matches("smile", 5);
        assert_eq!(found.first().map(|c| c.title.as_str()), Some(":smile:"));
        assert!(found.iter().all(|c| c.glyph.is_some() && c.display == c.raw));
    }

    #[test]
    fn typing_undoes_a_word_at_a_time() {
        let start = Instant::now();
        let mut history = History::default();
        let mut text = String::new();
        for (index, c) in "hi there".chars().enumerate() {
            text.push(c);
            history.record(snap(&text), start + Duration::from_millis(100 * index as u64));
        }
        assert_eq!(history.undo().map(|step| step.text), Some("hi ".to_owned()));
        assert_eq!(history.undo().map(|step| step.text), Some(String::new()));
        assert_eq!(history.undo(), None);
        assert_eq!(history.redo().map(|step| step.text), Some("hi ".to_owned()));
        assert_eq!(history.redo().map(|step| step.text), Some("hi there".to_owned()));
        assert_eq!(history.redo(), None);
    }

    #[test]
    fn emoji_drawn_as_images_are_not_undo_steps() {
        let start = Instant::now();
        let mut history = History::default();
        history.record(snap("go 🚀"), start);
        // The same text (its emoji now an image) is no new step.
        history.record(snap("go 🚀"), start + Duration::from_millis(10));
        assert_eq!(history.undo().map(|step| step.text), Some(String::new()));
        assert_eq!(history.undo(), None);
    }

    #[test]
    fn a_pause_or_deleting_starts_a_new_step() {
        let start = Instant::now();
        let mut history = History::default();
        history.record(snap("a"), start);
        history.record(snap("ab"), start + Duration::from_secs(3));
        history.record(snap("a"), start + Duration::from_millis(3100));
        assert_eq!(history.undo().map(|step| step.text), Some("ab".to_owned()));
        assert_eq!(history.undo().map(|step| step.text), Some("a".to_owned()));
        assert_eq!(history.undo().map(|step| step.text), Some(String::new()));
    }

    #[test]
    fn a_new_edit_drops_the_redo_steps() {
        let start = Instant::now();
        let mut history = History::default();
        history.record(snap("one"), start);
        history.undo();
        history.record(snap("two"), start + Duration::from_secs(2));
        assert_eq!(history.redo(), None);
    }
}

/// How long typing must pause before a member search goes to Discord.
const MEMBER_SEARCH_PAUSE: Duration = Duration::from_millis(400);
/// A search already sent is not sent again for this long.
const MEMBER_SEARCH_REMEMBER: Duration = Duration::from_secs(10 * 60);

thread_local! {
    /// Member searches sent lately: (server, query) and when.
    static MEMBER_SEARCHES: RefCell<HashMap<(Snowflake, String), Instant>> = RefCell::default();
    /// The search waiting for typing to pause.
    static MEMBER_SEARCH_TIMER: RefCell<Option<gtk::glib::SourceId>> = const { RefCell::new(None) };
}

/// Whether `query` in `guild` is worth asking Discord about: not asked in
/// the last few minutes. Notes it as asked when it is.
fn member_search_due(
    searches: &mut HashMap<(Snowflake, String), Instant>,
    guild: Snowflake,
    query: &str,
    now: Instant,
) -> bool {
    searches.retain(|_, sent| now.duration_since(*sent) < MEMBER_SEARCH_REMEMBER);
    let key = (guild, query.to_lowercase());
    if searches.contains_key(&key) {
        return false;
    }
    searches.insert(key, now);
    true
}

/// Asks Discord for the members of `guild` matching `query` (gateway op 8)
/// once typing pauses, and not for a query already asked lately. Discord
/// limits these searches, and the web client does not send one per key
/// either.
pub(crate) fn search_members_soon(account: crate::session::AccountId, guild: Snowflake, query: &str, limit: u8) {
    let query = query.to_owned();
    MEMBER_SEARCH_TIMER.with_borrow_mut(|timer| {
        if let Some(waiting) = timer.take() {
            waiting.remove();
        }
        *timer = Some(gtk::glib::timeout_add_local_once(MEMBER_SEARCH_PAUSE, move || {
            MEMBER_SEARCH_TIMER.with_borrow_mut(|timer| timer.take());
            let due = MEMBER_SEARCHES
                .with_borrow_mut(|searches| member_search_due(searches, guild, &query, Instant::now()));
            if due && let Some(gateway) = crate::session::gateway(account) {
                gateway.search_members(guild, &query, limit);
            }
        }));
    });
}

#[cfg(test)]
mod member_search_tests {
    use super::*;

    #[test]
    fn a_search_is_sent_once_until_it_is_old() {
        let mut searches = HashMap::new();
        let start = Instant::now();
        let guild = Snowflake(1);
        assert!(member_search_due(&mut searches, guild, "jo", start));
        assert!(!member_search_due(&mut searches, guild, "JO", start + Duration::from_secs(5)));
        assert!(member_search_due(&mut searches, guild, "joh", start));
        assert!(member_search_due(&mut searches, Snowflake(2), "jo", start));
        assert!(member_search_due(&mut searches, guild, "jo", start + MEMBER_SEARCH_REMEMBER));
    }

    /// The message box's own menu, opened as the keyboard does, with only a
    /// picture on the clipboard: Paste can be clicked, and pastes.
    #[gtk::test]
    fn the_menu_pastes_a_picture() {
        if !gtk::is_initialized() {
            return;
        }
        fn paste_item(widget: &gtk::Widget) -> Option<gtk::Widget> {
            if widget.type_().name() == "GtkModelButton" && widget.property::<Option<String>>("text").is_some_and(|text| text.contains("Paste")) {
                return Some(widget.clone());
            }
            let mut child = widget.first_child();
            while let Some(one) = child {
                if let Some(found) = paste_item(&one) {
                    return Some(found);
                }
                child = one.next_sibling();
            }
            None
        }
        let run = || crate::steady::run(250);
        let view = gtk::TextView::new();
        paste_what_is_not_text(&view);
        let pasted = Rc::new(std::cell::Cell::new(0));
        let count = pasted.clone();
        view.connect_paste_clipboard(move |view| {
            view.stop_signal_emission_by_name("paste-clipboard");
            count.set(count.get() + 1);
        });
        let window = gtk::Window::new();
        window.set_default_size(300, 300);
        window.set_child(Some(&view));
        window.present();
        run();
        let bytes = glib::Bytes::from_static(&[200; 4 * 4 * 4]);
        let picture = gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 16);
        view.clipboard().set_texture(&picture);
        // Twice: the menu is made once and kept.
        for time in 1..=2 {
            view.activate_action("menu.popup", None).expect("the text view has a menu");
            run();
            let item = paste_item(view.upcast_ref()).expect("a Paste item");
            assert!(item.is_sensitive(), "Paste is greyed out");
            item.emit_by_name::<()>("clicked", &[]);
            run();
            assert_eq!(pasted.get(), time);
        }
        // A file copied in a file manager, likewise.
        view.clipboard().set(&gtk::gdk::FileList::from_array(&[gtk::gio::File::for_path("/tmp/a-file")]));
        view.activate_action("menu.popup", None).expect("the text view has a menu");
        run();
        let item = paste_item(view.upcast_ref()).expect("a Paste item");
        assert!(item.is_sensitive(), "Paste is greyed out for a file");
        item.emit_by_name::<()>("clicked", &[]);
        run();
        assert_eq!(pasted.get(), 3);
        // Nothing to paste: greyed out, as GTK has it.
        view.clipboard().set_content(None::<&gtk::gdk::ContentProvider>).expect("cleared");
        view.activate_action("menu.popup", None).expect("the text view has a menu");
        run();
        assert!(!paste_item(view.upcast_ref()).expect("a Paste item").is_sensitive());
        window.close();
    }
}
