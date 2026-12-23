//! Slash commands in the composer: the apps' commands (and Discord's own
//! built-ins like `/shrug`), suggested as they are typed, then run.
//! Reading a command line is [`kc_app::slash`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use kc_app::slash::{self, BUILTINS, Line, build_options, find_command, number_attachments, split_line};
use kc_http::commands::context;
use kc_http::{Command, CommandIndex, CommandOption, CommandScope};
use serde_json::{Value, json};

use kc_app::compose::Completion;
use crate::interactions::{Choices, Outcome, Waiting};
use crate::session::AccountId;
use crate::shell::AppState;

/// A command list is looked up again after this long.
const INDEX_MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// Typing pauses this long before the app is asked for suggestions.
const AUTOCOMPLETE_PAUSE: Duration = Duration::from_millis(250);
struct Cached {
    index: Rc<CommandIndex>,
    fetched: Instant,
}

thread_local! {
    /// Command lists by account and place (each merged with the user's own
    /// installed apps).
    static INDEXES: RefCell<HashMap<(AccountId, CommandScope), Cached>> = RefCell::new(HashMap::new());
    /// Lookups under way.
    static FETCHING: RefCell<Vec<(AccountId, CommandScope)>> = const { RefCell::new(Vec::new()) };
    /// The app's last suggestions: for which (command, option, typed text),
    /// and the (name, value) pairs.
    static SUGGESTED: RefCell<Option<(String, Choices)>> = const { RefCell::new(None) };
    /// The typed text a suggestion request is waiting to send for.
    static ASKING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Suggestions picked: (option, shown name) -> the value to send.
    static CHOSEN: RefCell<Vec<(String, String, Value)>> = const { RefCell::new(Vec::new()) };
    /// Files picked for file options: (name, contents); an option's value
    /// is the file's place in this list.
    static FILES: RefCell<Vec<(String, glib::Bytes)>> = const { RefCell::new(Vec::new()) };
}

/// What sending a line starting with `/` did.
pub(crate) enum Sent {
    /// Not a known command: send it as text.
    NotCommand,
    /// A built-in turned it into this text, to send.
    Text(String),
    /// Run (or refused, with the reason shown): nothing more to send.
    Handled,
}

fn chosen_value(option: &str, shown: &str) -> Option<Value> {
    CHOSEN.with_borrow(|chosen| {
        chosen
            .iter()
            .find(|(name, display, _)| name == option && display == shown)
            .map(|(.., value)| value.clone())
    })
}

impl AppState {
    /// Puts `index` in place as the commands here (for the demo, which has
    /// no network).
    pub(crate) fn seed_commands(&self, index: CommandIndex) {
        if let Some(key) = self.command_scope() {
            INDEXES.with_borrow_mut(|indexes| {
                indexes.insert(
                    key,
                    Cached {
                        index: Rc::new(index),
                        fetched: Instant::now(),
                    },
                );
            });
        }
    }

    fn command_scope(&self) -> Option<(AccountId, CommandScope)> {
        let (account, ..) = self.active()?;
        let scope = self
            .with_session(|session| {
                match session.selected_guild.filter(|_| !session.dm_mode) {
                    Some(guild) => Some(CommandScope::Guild(guild)),
                    None => session.selected_channel.map(CommandScope::Channel),
                }
            })
            .flatten()?;
        Some((account, scope))
    }

    /// Marks the commands here as old, so they are looked up again; the
    /// old list is still used until the new one comes.
    fn forget_commands_here(self: &Rc<Self>) {
        let Some(key) = self.command_scope() else {
            return;
        };
        INDEXES.with_borrow_mut(|indexes| {
            if let Some(cached) = indexes.get_mut(&key)
                && let Some(old) = Instant::now().checked_sub(INDEX_MAX_AGE * 2)
            {
                cached.fetched = old;
            }
        });
        self.commands_here();
    }

    /// Marks an account's command lists for a server as old (`None`: all of
    /// them, since the account's own apps are in every list), after Discord
    /// said its apps changed; a bot added to a server offers its commands at
    /// the next `/`, not after a restart. The old list is used until the new
    /// one comes.
    pub(crate) fn forget_commands(self: &Rc<Self>, account: AccountId, guild: Option<kc_core::Snowflake>) {
        let Some(old) = Instant::now().checked_sub(INDEX_MAX_AGE * 2) else {
            return;
        };
        INDEXES.with_borrow_mut(|indexes| {
            for ((owner, scope), cached) in indexes.iter_mut() {
                let affected = match guild {
                    Some(guild) => *scope == CommandScope::Guild(guild),
                    None => true,
                };
                if *owner == account && affected {
                    cached.fetched = old;
                }
            }
        });
        // Someone typing a command now sees the new ones as they come.
        if self.composer_text().starts_with('/') {
            self.commands_here();
        }
    }

    /// The commands usable here, if known; looks them up (again) when not,
    /// or when old, and refreshes the suggestions once they come.
    pub(crate) fn commands_here(self: &Rc<Self>) -> Option<Rc<CommandIndex>> {
        let (account, scope) = self.command_scope()?;
        let key = (account, scope);
        let (known, stale) = INDEXES.with_borrow(|indexes| match indexes.get(&key) {
            Some(cached) => (Some(cached.index.clone()), cached.fetched.elapsed() > INDEX_MAX_AGE),
            None => (None, true),
        });
        let fetching = FETCHING.with_borrow(|fetching| fetching.contains(&key));
        if stale
            && !fetching
            && let Some((_, http, _)) = self.active()
        {
            FETCHING.with_borrow_mut(|fetching| fetching.push(key));
            crate::video_setup::spawn_local(
                self,
                async move {
                    // As the web client asks (captures of 2026-12-02): in a
                    // server its index and the user's own apps together; in
                    // a DM or group DM only the user's own apps. A failed
                    // answer means no commands here, remembered like any
                    // other, not asked again every few seconds.
                    let (place, mine) = match scope {
                        CommandScope::Guild(_) => {
                            let (place, mine) = tokio::join!(
                                http.command_index(scope),
                                http.command_index(CommandScope::User)
                            );
                            (Some(place), mine)
                        }
                        _ => (None, http.command_index(CommandScope::User).await),
                    };
                    let mut index = match place {
                        Some(Ok(index)) => index,
                        Some(Err(error)) => {
                            tracing::debug!(%error, "no commands here");
                            CommandIndex::default()
                        }
                        None => CommandIndex::default(),
                    };
                    // The user's own installed apps, where they allow it.
                    if let Ok(mut mine) = mine {
                        let here: &[u8] = match scope {
                            CommandScope::Guild(_) => &[context::GUILD],
                            _ => &[context::BOT_DM, context::PRIVATE_CHANNEL],
                        };
                        mine.commands
                            .retain(|command| command.user_installed_usable_in(here));
                        index.merge(mine);
                    }
                    Ok::<_, kc_http::Error>(index)
                },
                move |app, result| {
                    FETCHING.with_borrow_mut(|fetching| fetching.retain(|known| *known != key));
                    match result {
                        Ok(index) => {
                            INDEXES.with_borrow_mut(|indexes| {
                                indexes.insert(
                                    key,
                                    Cached {
                                        index: Rc::new(index),
                                        fetched: Instant::now(),
                                    },
                                );
                            });
                            if app.composer_text().starts_with('/') {
                                app.refresh_completion();
                            }
                        }
                        Err(error) => tracing::warn!(%error, "could not get the commands here"),
                    }
                },
            );
        }
        known
    }

    /// Suggestions for a command line being typed (`before` is the text up
    /// to the cursor, one character per buffer position), or `None` when it
    /// is not one. The flag says the list only hints (Enter still sends).
    pub(crate) fn slash_completions(self: &Rc<Self>, before: &str) -> Option<(Vec<Completion>, bool)> {
        if !before.starts_with('/') {
            return None;
        }
        let index = self.commands_here();
        slash::completions(before, index.as_deref(), |line, option, typed, span| {
            if option.choices.is_empty() && option.autocomplete {
                return self.app_suggestions(line, option, typed, Some(span));
            }
            self.with_session(|session| {
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                session.store.read(|state| {
                    slash::known_values(state, guild, session.selected_channel, option, typed, span)
                })
            })
            .unwrap_or_default()
        })
    }

    /// The app's own suggestions for the option being typed: the last ones
    /// if they are for this text, else asked for after a short pause.
    fn app_suggestions(
        self: &Rc<Self>,
        line: &Line,
        option: &CommandOption,
        typed: &str,
        span: Option<(i32, i32)>,
    ) -> Vec<Completion> {
        let key = format!("{}\u{0}{}\u{0}{}", line.command.id, option.name, typed);
        let known = SUGGESTED.with_borrow(|suggested| {
            suggested
                .as_ref()
                .filter(|(for_key, _)| *for_key == key)
                .map(|(_, choices)| choices.clone())
        });
        if let Some(choices) = known {
            let option_name = option.name.clone();
            return choices
                .into_iter()
                .take(slash::SHOWN)
                .map(|(name, value)| {
                    CHOSEN.with_borrow_mut(|chosen| {
                        chosen.retain(|(known, shown, _)| !(known == &option_name && shown == &name));
                        chosen.push((option_name.clone(), name.clone(), value));
                    });
                    Completion {
                        title: name.clone(),
                        detail: String::new(),
                        icon: None,
                        glyph: None,
                        display: name.clone(),
                        raw: name,
                        span,
                        trail: true,
                    }
                })
                .collect();
        }
        let Ok(options) = build_options(line, &chosen_value, Some((&option.name, typed))) else {
            return Vec::new();
        };
        let Some((http, place)) = self.interaction_place(line.command.application_id) else {
            return Vec::new();
        };
        let body_command = line.command.clone();
        ASKING.with_borrow_mut(|asking| *asking = Some(key.clone()));
        let app = self.clone();
        glib::timeout_add_local_once(AUTOCOMPLETE_PAUSE, move || {
            // Typing went on: a newer request replaces this one.
            if ASKING.with_borrow(|asking| asking.as_deref() != Some(key.as_str())) {
                return;
            }
            let nonce = kc_http::HttpClient::new_nonce();
            let body = place.command(&body_command, options, true, &nonce);
            let answered = app.clone();
            app.send_interaction(
                http,
                body,
                nonce,
                Waiting::Suggestions(Box::new(move |choices| {
                    SUGGESTED.with_borrow_mut(|suggested| *suggested = Some((key, choices)));
                    answered.refresh_completion();
                })),
            );
        });
        Vec::new()
    }

    /// Opens a file chooser for the file option `option`; the file's name
    /// goes in at `span` (buffer offsets) once one is chosen.
    pub(crate) fn pick_command_file(self: &Rc<Self>, option: String, span: (i32, i32)) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title(&format!("Choose a File for {option}"));
        let app = self.clone();
        crate::file_picker::open(&dialog, Some(&self.window), move |result| {
            let Ok(file) = result else {
                return;
            };
            let name = file
                .basename()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_owned());
            let app = app.clone();
            glib::spawn_future_local(async move {
                let bytes = match file.load_bytes_future().await {
                    Ok((bytes, _)) => bytes,
                    Err(error) => {
                        app.set_status(&format!("Could not read {name}: {error}"));
                        return;
                    }
                };
                let index = FILES.with_borrow_mut(|files| {
                    files.push((name.clone(), bytes));
                    files.len() - 1
                });
                CHOSEN.with_borrow_mut(|chosen| {
                    chosen.retain(|(known, shown, _)| !(known == &option && shown == &name));
                    chosen.push((option.clone(), name.clone(), json!(index.to_string())));
                });
                let buffer = app.composer.buffer();
                let mut start = buffer.iter_at_offset(span.0);
                let mut end = buffer.iter_at_offset(span.1);
                buffer.delete(&mut start, &mut end);
                buffer.insert(&mut start, &format!("{name} "));
                buffer.place_cursor(&start);
                app.composer.grab_focus();
            });
        });
    }

    /// The user (`Command::USER`) or message (`Command::MESSAGE`) commands
    /// usable here, with their app's name, by name.
    pub(crate) fn context_commands(self: &Rc<Self>, kind: u8) -> Vec<(Command, String)> {
        let Some(index) = self.commands_here() else {
            return Vec::new();
        };
        let mut found: Vec<(Command, String)> = index
            .commands
            .iter()
            .filter(|command| command.kind == kind)
            .map(|command| {
                let app = index
                    .app(command.application_id)
                    .map(|app| app.name.clone())
                    .unwrap_or_default();
                (command.clone(), app)
            })
            .collect();
        found.sort_by_key(|a| a.0.name.to_lowercase());
        found
    }

    /// Runs a user or message command on `target_id`.
    pub(crate) fn run_context_command(self: &Rc<Self>, command: &Command, target_id: kc_core::Snowflake) {
        let Some((http, place)) = self.interaction_place(command.application_id) else {
            self.set_status("Not connected yet: try again in a moment");
            return;
        };
        let nonce = kc_http::HttpClient::new_nonce();
        let body = place.context_command(command, target_id, &nonce);
        self.send_interaction(http, body, nonce, Waiting::Outcome(Box::new(|_| {})));
    }

    /// Runs the command line `text` (mentions already in their raw form).
    pub(crate) fn send_slash(self: &Rc<Self>, text: &str) -> Sent {
        let body = text.trim_start_matches('/');
        let name_len = body.find(char::is_whitespace).unwrap_or(body.len());
        let (name, rest) = body.split_at(name_len);
        if let Some(builtin) = BUILTINS.iter().find(|builtin| builtin.name == name) {
            let rest = rest.trim();
            if builtin.needs_text && rest.is_empty() {
                self.set_status(&format!("/{} needs some text", builtin.name));
                return Sent::Handled;
            }
            return Sent::Text((builtin.apply)(rest));
        }
        let Some(index) = self.commands_here() else {
            return Sent::NotCommand;
        };
        let Some((command, name_chars)) = find_command(text, &index.commands) else {
            return Sent::NotCommand;
        };
        let line = split_line(text, command, name_chars);
        let mut options = match build_options(&line, &chosen_value, None) {
            Ok(options) => options,
            Err(error) => {
                self.set_status(&format!("/{}: {error}", command.name));
                return Sent::Handled;
            }
        };
        let Some((http, place)) = self.interaction_place(command.application_id) else {
            self.set_status("Not connected yet: try again in a moment");
            return Sent::Handled;
        };
        // Files given for file options: uploaded first, then named in the
        // interaction by their place in the list.
        let files: Vec<(String, glib::Bytes)> = number_attachments(&mut options)
            .into_iter()
            .filter_map(|file| FILES.with_borrow(|files| files.get(file).cloned()))
            .collect();
        let nonce = kc_http::HttpClient::new_nonce();
        let mut request = place.command(command, options, false, &nonce);
        let typed = text.to_owned();
        let app = self.clone();
        let waiting = Waiting::Outcome(Box::new(move |outcome| {
            // Put a refused command back, to fix and try again.
            if let Outcome::Failed(_) = outcome {
                app.restore_command(&typed);
                // The list may be out of date (an app left, or changed
                // its commands): look it up again before the next try.
                app.forget_commands_here();
            }
        }));
        if files.is_empty() {
            self.send_interaction(http, request, nonce, waiting);
        } else {
            self.set_status("Uploading…");
            let channel = place.channel_id;
            let uploader = http.clone();
            crate::video_setup::spawn_local(
                self,
                async move {
                    let mut uploaded = Vec::new();
                    for (index, (name, bytes)) in files.into_iter().enumerate() {
                        let upload = uploader.upload_attachment(channel, &name, bytes.to_vec()).await?;
                        uploaded.push(kc_http::commands::attachment_entry(
                            index,
                            &name,
                            &upload["upload_filename"],
                            kc_http::client::content_type(&name),
                        ));
                    }
                    Ok::<_, kc_http::Error>(uploaded)
                },
                move |app, result| match result {
                    Ok(uploaded) => {
                        app.set_status("");
                        request["data"]["attachments"] = json!(uploaded);
                        app.send_interaction(http, request, nonce, waiting);
                    }
                    Err(error) => {
                        app.set_status(&format!("Could not upload the file: {error}"));
                        if let Waiting::Outcome(done) = waiting {
                            done(Outcome::Failed(error.to_string()));
                        }
                    }
                },
            );
        }
        CHOSEN.with_borrow_mut(Vec::clear);
        self.set_composer_text("");
        Sent::Handled
    }
}
