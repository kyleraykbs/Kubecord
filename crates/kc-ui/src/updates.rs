//! Telling of newer versions, and updating to them (`kc_http::updates`).
//!
//! Asked shortly after the start and every few hours from then on, unless
//! switched off. On Windows the new installer is fetched and started, which
//! waits for Kubecord to end and opens it again; an AppImage puts the new file
//! in its own place. Where something else sees to updates (NixOS, the AUR) it
//! is off unless wanted, and only shows where to go. See [`Kind`].

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use kc_http::updates::{self, Update};
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::shell::AppState;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How this Kubecord got here, which says how it is updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Windows, by the installer.
    Setup,
    /// Windows, unpacked from the zip by hand.
    Unpacked,
    /// An app in a folder.
    Mac,
    /// One that cannot be replaced where it is: started from the download, or
    /// no app at all.
    LooseMac,
    AppImage,
    Flatpak,
    /// The .deb: from no repository, so nothing else tells of a new one.
    Deb,
    /// NixOS, the AUR, built by hand: updated by whoever does that.
    Packaged,
}

/// What [`Kind`] tells the kinds on Linux apart by.
fn kind_on_linux(program: &Path, exists: impl Fn(&str) -> bool, appimage: bool) -> Kind {
    if exists("/.flatpak-info") {
        Kind::Flatpak
    } else if program.starts_with("/nix/store") {
        Kind::Packaged
    } else if appimage {
        Kind::AppImage
    } else if program.starts_with("/usr") && exists("/var/lib/dpkg/info/kubecord.list") {
        Kind::Deb
    } else {
        Kind::Packaged
    }
}

fn kind() -> Kind {
    if let Some(kind) = TESTED.get() {
        return kind;
    }
    let program = std::env::current_exe().unwrap_or_default();
    if cfg!(windows) {
        let folder = program.parent().and_then(Path::parent);
        return if folder.is_some_and(|folder| folder.join("uninstall.exe").exists()) { Kind::Setup } else { Kind::Unpacked };
    }
    if cfg!(target_os = "macos") {
        let app = app_of(&program);
        return if app.is_some_and(|app| !app.starts_with("/private/var/folders")) { Kind::Mac } else { Kind::LooseMac };
    }
    kind_on_linux(&program, |file| Path::new(file).exists(), std::env::var_os("APPIMAGE").is_some())
}

/// The `.app` the program is in.
fn app_of(program: &Path) -> Option<&Path> {
    let app = program.parent()?.parent()?.parent()?;
    app.extension().is_some_and(|ending| ending == "app").then_some(app)
}

impl Kind {
    /// The file of a release that says it is out for this one.
    fn file(self) -> &'static str {
        match self {
            Self::Setup | Self::Unpacked => "Kubecord-Setup.exe",
            Self::Mac | Self::LooseMac => "Kubecord-macOS.zip",
            Self::Flatpak => "Kubecord.flatpak",
            Self::AppImage | Self::Deb | Self::Packaged => "Kubecord-x86_64.AppImage",
        }
    }

    /// Whether Kubecord can put the new version in its own place.
    fn installs(self) -> bool {
        matches!(self, Self::Setup | Self::AppImage | Self::Mac)
    }

    /// What the dialog says of the way there, and its button.
    fn way(self) -> (&'static str, &'static str) {
        match self {
            Self::Setup | Self::AppImage | Self::Mac => ("Kubecord closes, updates and opens again.", "Update"),
            Self::Flatpak => ("Update it in your software app, or copy the command for a terminal.", "Copy Update Command"),
            Self::Packaged => ("Update it the way you installed it.", "Open Download Page"),
            Self::LooseMac => ("Download it and put it in Applications.", "Open Download Page"),
            Self::Unpacked | Self::Deb => ("Download it and install it over this one.", "Open Download Page"),
        }
    }
}

const FLATPAK: &str = "flatpak update io.github.kyleraykbs.Kubecord";

/// Whether it looks for updates unless told otherwise.
pub(crate) fn usually() -> bool {
    kind() != Kind::Packaged
}

/// The start has enough to do of its own.
const AFTER_START: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_secs(3 * 60 * 60);

thread_local! {
    /// The version last told of: said once a run, not every few hours.
    static TOLD: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The newest version found, if it is newer than this one.
    static FOUND: RefCell<Option<Update>> = const { RefCell::new(None) };
    /// How many looks are under way, and how the last one went.
    static LOOKING: Cell<u32> = const { Cell::new(0) };
    static SAID: Cell<&'static str> = const { Cell::new("") };
    /// The version that is here for the next start.
    static FETCHED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// What shows the four above (see [`on_news`]).
    static SHOWN: RefCell<Vec<Box<dyn Fn() -> bool>>> = const { RefCell::new(Vec::new()) };
    /// The dialog is up.
    static OPEN: Cell<bool> = const { Cell::new(false) };
    /// For the demo: as if this Kubecord were one of these.
    static TESTED: Cell<Option<Kind>> = const { Cell::new(None) };
}

fn folder() -> PathBuf {
    glib::user_cache_dir().join("kubecord").join("update")
}

/// Puts `new` where the program `own` is, whole or not at all.
fn replace(new: &Path, own: &Path) -> std::io::Result<()> {
    let own = own.canonicalize()?;
    let mut beside = own.clone().into_os_string();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let done = std::fs::copy(new, &beside)
        .and_then(|_| std::fs::set_permissions(&beside, std::fs::metadata(&own)?.permissions()))
        .and_then(|()| std::fs::rename(&beside, &own));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// What `codesign -d -r-` says a later version of an app has to be signed
/// with. None for an app signed with no certificate: that one names only
/// itself.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn requirement(told: &str) -> Option<&str> {
    let ours = told.lines().find_map(|line| line.trim_start_matches("# ").strip_prefix("designated => "))?.trim();
    ours.contains("certificate").then_some(ours)
}

/// Puts the app in the archive `new` where the app `own` is. The old one goes
/// only once the new one is there.
fn replace_app(new: &Path, own: &Path) -> std::io::Result<()> {
    // Beside it, so that it only has to be renamed.
    let beside = own.with_extension("update");
    let _ = std::fs::remove_dir_all(&beside);
    let done = || {
        std::fs::create_dir(&beside)?;
        // Apple's own unpacker keeps links, rights and the signature.
        let unpack = if cfg!(target_os = "macos") {
            std::process::Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(new).arg(&beside).output()?
        } else {
            std::process::Command::new("unzip").arg("-q").arg(new).arg("-d").arg(&beside).output()?
        };
        let unpacked = beside.join("Kubecord.app");
        if !unpack.status.success() || !unpacked.join("Contents/MacOS/kubecord").is_file() {
            return Err(std::io::Error::other("the archive could not be unpacked"));
        }
        if cfg!(target_os = "macos") {
            // By whoever signed the one that runs, not just by somebody.
            let ours = std::process::Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(own).output()?;
            let ours = String::from_utf8_lossy(&ours.stdout);
            let ours = requirement(&ours)
                .ok_or_else(|| std::io::Error::other("this Kubecord is not signed, so an update cannot be checked"))?;
            let whole = std::process::Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(format!("-R={ours}"))
                .arg(&unpacked)
                .output()?;
            if !whole.status.success() {
                return Err(std::io::Error::other("it is not signed by who made this Kubecord"));
            }
        }
        let old = beside.join("old.app");
        std::fs::rename(own, &old)?;
        std::fs::rename(&unpacked, own).inspect_err(|_| _ = std::fs::rename(&old, own))
    };
    let done = done();
    let _ = std::fs::remove_dir_all(&beside);
    done
}

/// Starts the new version's installer, or puts the new AppImage or app in this
/// one's place. What it starts waits for this Kubecord to end.
fn put_on(kind: Kind, file: &Path) -> Result<(), String> {
    tracing::info!(file = %file.display(), "updating");
    if !matches!(kind, Kind::AppImage | Kind::Mac) {
        let started = std::process::Command::new(file).arg("/UPDATE").spawn();
        return started.map(drop).map_err(|error| format!("the installer did not start ({error})"));
    }
    let own = match kind {
        Kind::Mac => std::env::current_exe().ok().as_deref().and_then(app_of).map(Path::to_owned),
        _ => std::env::var_os("APPIMAGE").map(PathBuf::from),
    };
    let own = own.ok_or("it is not where it was started from")?;
    let done = if kind == Kind::Mac { replace_app(file, &own) } else { replace(file, &own) };
    done.map_err(|error| format!("{} could not be replaced ({error})", own.display()))?;
    // Its new process may only start once this one is gone, or it would bring
    // this one's window up and end.
    let start = if kind == Kind::Mac { "exec /usr/bin/open \"$0\"" } else { "exec \"$0\"" };
    let wait = format!("while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; {start}");
    let next = std::process::Command::new("sh").args(["-c", &wait]).arg(&own).arg(std::process::id().to_string()).spawn();
    next.map(drop).map_err(|error| error.to_string())
}

/// Where a version waits for the next start.
fn next() -> PathBuf {
    glib::user_cache_dir().join("kubecord").join("next-version")
}

/// Which version waits there and its file's checksum. Without this it is not
/// put on.
const ABOUT: &str = "about.json";

/// The version a start last tried to put on. Not tried by itself again: if it
/// did not work, every start would be spent on it.
fn tried(folder: &Path) -> PathBuf {
    folder.with_extension("tried")
}

fn forget_next() {
    FETCHED.set(None);
    drop(gtk::gio::spawn_blocking(|| std::fs::remove_dir_all(next())));
    tell_news();
}

/// The file `name` of a newer version than `current` waiting in `folder`, once.
fn take_next(folder: &Path, name: &str, current: &str) -> Option<PathBuf> {
    let about = folder.join(ABOUT);
    let told: serde_json::Value = serde_json::from_slice(&std::fs::read(&about).ok()?).unwrap_or_default();
    // Whatever comes of it, the start after this one is an ordinary one.
    std::fs::remove_file(&about).ok()?;
    let (version, sha256) = (told["version"].as_str()?, told["sha256"].as_str()?);
    let file = folder.join(name);
    if !updates::is_newer(version, current) || !updates::is_whole(&file, sha256) {
        return None;
    }
    std::fs::write(tried(folder), version).ok()?;
    Some(file)
}

/// Puts on the version fetched by itself before, if there is one: then this
/// start is over, and the new version starts.
pub(crate) fn put_on_at_start() -> bool {
    let kind = kind();
    if !kind.installs() {
        return false;
    }
    let Some(file) = take_next(&next(), kind.file(), VERSION) else { return false };
    match put_on(kind, &file) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "could not put the update on");
            false
        }
    }
}

impl AppState {
    /// Asks now and then for as long as Kubecord runs.
    pub(crate) fn watch_for_updates(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            glib::timeout_future(AFTER_START).await;
            // The installer of the last update.
            drop(gtk::gio::spawn_blocking(|| [folder(), next()].map(std::fs::remove_dir_all)));
            loop {
                let Some(app) = app.upgrade() else { return };
                if app.capture.borrow().check_updates {
                    app.look_for_update(|app, found| match found {
                        Ok(Some(update))
                            if app.updates_itself()
                                && std::fs::read_to_string(tried(&next())).ok().as_ref() != Some(&update.version) =>
                        {
                            app.fetch_for_next_start(update)
                        }
                        Ok(Some(update)) if TOLD.with_borrow(|told| told.as_ref() != Some(&update.version)) => app.tell_of_update_soon(update),
                        Ok(_) => {}
                        Err(error) => tracing::info!(%error, "could not ask for updates"),
                    });
                }
                drop(app);
                glib::timeout_future(EVERY).await;
            }
        });
    }

    /// Asks once; what is found goes to `done`.
    pub(crate) fn look_for_update(self: &Rc<Self>, done: impl FnOnce(&Rc<AppState>, Result<Option<Update>, String>) + Send + 'static) {
        let file = kind().file();
        LOOKING.set(LOOKING.get() + 1);
        tell_news();
        let look = async move { updates::check(VERSION, file).await.map_err(|error| error.to_string()) };
        self.spawn(look, move |app, found| {
            LOOKING.set(LOOKING.get().saturating_sub(1));
            SAID.set(match &found {
                Ok(Some(_)) => "A newer version is available",
                Ok(None) => "You have the newest version",
                Err(_) => "Could not reach GitHub",
            });
            // Out of reach, what was found before is still there.
            if let Ok(found) = &found {
                FOUND.set(found.clone());
            }
            tell_news();
            done(app, found);
        });
    }

    /// Shows it once it is in nobody's way: the window is in front, and no
    /// other dialog is open.
    fn tell_of_update_soon(self: &Rc<Self>, update: Update) {
        TOLD.set(Some(update.version.clone()));
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                let Some(app) = app.upgrade() else { return };
                if !app.capture.borrow().check_updates || OPEN.get() {
                    return;
                }
                // On the demo's hidden display no window is in front.
                let in_front = app.window.is_active() || TESTED.get().is_some();
                if in_front && app.window.visible_dialog().is_none() {
                    app.show_update(update);
                    return;
                }
                drop(app);
                glib::timeout_future(Duration::from_secs(2)).await;
            }
        });
    }

    /// The version there is, what is new in it, and a button to get it.
    pub(crate) fn show_update(self: &Rc<Self>, update: Update) {
        if OPEN.replace(true) {
            return;
        }
        TOLD.set(Some(update.version.clone()));
        let dialog = adw::Dialog::new();
        dialog.set_title("Update Available");
        dialog.set_content_width(560);
        dialog.set_content_height(600);
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("Update Available", &format!("Kubecord {} · you have {VERSION}", update.version));
        title.set_margin_top(4);
        title.set_margin_bottom(4);
        header.set_title_widget(Some(&title));

        let notes = if update.notes.is_empty() { "No patch notes were written for this version." } else { &update.notes };
        let notes = self.formatted_text(&dialog, notes);
        notes.set_vexpand(true);

        let bar = gtk::ProgressBar::new();
        bar.set_visible(false);
        let words = gtk::Label::new(None);
        words.set_wrap(true);
        words.set_xalign(0.0);
        words.add_css_class("dim-label");
        let kind = kind();
        let (way, does) = kind.way();
        words.set_label(&if kind.installs() {
            let call = self.with_session(|session| session.voice.is_some()).unwrap_or(false);
            let call = if call { " This ends your call." } else { "" };
            format!("{}. {way}{call}", crate::markdown::format_size(update.size))
        } else {
            way.to_owned()
        });
        let later = gtk::Button::with_label("Later");
        let go = gtk::Button::with_label(does);
        go.add_css_class("suggested-action");
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        buttons.append(&later);
        buttons.append(&go);
        let foot = gtk::Box::new(gtk::Orientation::Vertical, 10);
        for set in [gtk::Widget::set_margin_top, gtk::Widget::set_margin_bottom, gtk::Widget::set_margin_start, gtk::Widget::set_margin_end] {
            set(foot.upcast_ref(), 14);
        }
        foot.append(&words);
        foot.append(&bar);
        foot.append(&buttons);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&notes));
        view.add_bottom_bar(&foot);
        dialog.set_child(Some(&view));
        // It comes up by itself, maybe while someone types: Space and Enter
        // are to do nothing until a button is chosen.
        dialog.set_focus(Some(&notes));

        // Closing it (or Later, or Escape) also ends a download.
        let fetching: Rc<RefCell<Option<tokio::task::AbortHandle>>> = Rc::default();
        let of = fetching.clone();
        dialog.connect_closed(move |_| {
            OPEN.set(false);
            if let Some(fetching) = of.take() {
                fetching.abort();
            }
        });
        let of = dialog.downgrade();
        later.connect_clicked(move |_| {
            if let Some(dialog) = of.upgrade() {
                dialog.close();
            }
        });
        let (app, of) = (Rc::downgrade(self), dialog.downgrade());
        go.connect_clicked(move |go| {
            let (Some(app), Some(dialog)) = (app.upgrade(), of.upgrade()) else { return };
            if !kind.installs() {
                if kind == Kind::Flatpak {
                    go.clipboard().set_text(FLATPAK);
                    app.tell("Copied. Paste it into a terminal.", 5);
                } else {
                    app.activate_link(updates::PAGE, go.upcast_ref());
                }
                dialog.close();
                return;
            }
            go.set_sensitive(false);
            later.set_label("Cancel");
            bar.set_fraction(0.0);
            bar.set_visible(true);
            words.set_label("Downloading…");
            // How far it is, the newest only; then how it went.
            let (sender, parts) = async_channel::unbounded::<Result<u64, Result<PathBuf, String>>>();
            let (update, size) = (update.clone(), update.size.max(1));
            let task = app.runtime.spawn(async move {
                let file = folder().join(kind.file());
                let done = async {
                    std::fs::create_dir_all(folder()).map_err(|error| error.to_string())?;
                    let percent = AtomicU64::new(0);
                    updates::download(&update, &file, |here| {
                        let now = here * 100 / size;
                        if percent.swap(now, Ordering::Relaxed) != now {
                            let _ = sender.try_send(Ok(here));
                        }
                    })
                    .await
                    .map_err(|error| error.to_string())
                };
                let done = done.await.map(|()| file.clone());
                let _ = sender.try_send(Err(done));
            });
            fetching.replace(Some(task.abort_handle()));
            let (bar, words, go, later) = (bar.clone(), words.clone(), go.clone(), later.clone());
            glib::spawn_future_local(async move {
                while let Ok(part) = parts.recv().await {
                    let failed = match part {
                        Ok(here) => {
                            bar.set_fraction(here as f64 / size as f64);
                            let format = crate::markdown::format_size;
                            words.set_label(&format!("Downloading… {} of {}", format(here), format(size)));
                            continue;
                        }
                        Err(Ok(file)) => {
                            words.set_label("Installing. Kubecord opens again by itself.");
                            match app.install_update(kind, &file).await {
                                Ok(()) => return,
                                Err(error) => error,
                            }
                        }
                        Err(Err(error)) => error,
                    };
                    tracing::warn!(error = %failed, "could not update");
                    bar.set_visible(false);
                    words.set_label(&format!("Could not update: {failed}."));
                    later.set_label("Later");
                    go.set_label("Try Again");
                    go.set_sensitive(true);
                }
            });
        });
        dialog.present(Some(&self.window));
    }

    /// Puts the new version on, and ends this one, which it waits for.
    async fn install_update(&self, kind: Kind, file: &Path) -> Result<(), String> {
        let file = file.to_owned();
        gtk::gio::spawn_blocking(move || put_on(kind, &file)).await.map_err(|_| "it stopped")??;
        crate::drafts::save_now();
        crate::window_size::remember(&self.window);
        if let Some(application) = self.window.application() {
            application.quit();
        }
        Ok(())
    }

    /// Fetches it now, for the next start.
    fn fetch_for_next_start(self: &Rc<Self>, update: Update) {
        let kind = kind();
        let version = update.version.clone();
        if FETCHED.with_borrow(|fetched| fetched.as_ref() == Some(&version)) {
            return;
        }
        let fetch = async move {
            let folder = next();
            // One fetched before is older.
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
            updates::download(&update, &folder.join(kind.file()), |_| {}).await.map_err(|error| error.to_string())?;
            let about = serde_json::json!({"version": update.version, "sha256": update.sha256()});
            std::fs::write(folder.join(ABOUT), about.to_string()).map_err(|error| error.to_string())
        };
        self.spawn(fetch, move |app, done| match done {
            // Switched off meanwhile.
            Ok(()) if !app.updates_itself() => forget_next(),
            Ok(()) => {
                app.tell(&format!("Kubecord {version} is downloaded. It goes on the next time Kubecord starts."), 6);
                TOLD.set(Some(version.clone()));
                FETCHED.set(Some(version));
                tell_news();
            }
            // Again in a few hours.
            Err(error) => tracing::warn!(%error, "could not fetch the update"),
        });
    }

    /// Whether new versions are fetched and put on without being asked for.
    fn updates_itself(&self) -> bool {
        let prefs = self.capture.borrow();
        prefs.check_updates && prefs.auto_update && kind().installs()
    }

    /// What is new in the version that runs.
    fn show_release_notes(self: &Rc<Self>) {
        let dialog = adw::Dialog::new();
        dialog.set_title("Release Notes");
        dialog.set_content_width(560);
        dialog.set_content_height(600);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Release Notes", &format!("Kubecord {VERSION}"))));
        let notes = self.formatted_text(&dialog, updates::NOTES);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&notes));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
    }

    /// Settings → Updates: the version there is, with a blue button to it, and
    /// a look for one whenever wanted.
    pub(crate) fn updates_page(self: &Rc<Self>) -> gtk::Box {
        let page = crate::settings_panel::page_box();
        page.append(&crate::settings_panel::section_title("Updates"));
        let group = adw::PreferencesGroup::new();

        // Named also while there is none, for the search in Settings.
        let there = adw::ActionRow::builder().title("Install an Update").build();
        let get = gtk::Button::new();
        get.set_valign(gtk::Align::Center);
        get.add_css_class("suggested-action");
        there.add_suffix(&get);
        group.add(&there);
        let app = Rc::downgrade(self);
        get.connect_clicked(move |_| {
            if let (Some(app), Some(update)) = (app.upgrade(), FOUND.with_borrow(Clone::clone)) {
                app.show_update(update);
            }
        });

        let row = adw::ActionRow::builder().title(format!("Kubecord {VERSION}")).build();
        let check = gtk::Button::with_label("Check for Updates");
        check.set_valign(gtk::Align::Center);
        row.add_suffix(&check);
        group.add(&row);
        let app = Rc::downgrade(self);
        check.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.look_for_update(|app, found| match found {
                    Ok(Some(update)) => app.show_update(update),
                    Ok(None) => {}
                    Err(error) => tracing::info!(%error, "could not ask for updates"),
                });
            }
        });
        let (there, of, get, check) = (there.downgrade(), row.downgrade(), get.downgrade(), check.downgrade());
        on_news(move || {
            let (Some(there), Some(row), Some(get), Some(check)) = (there.upgrade(), of.upgrade(), get.upgrade(), check.upgrade()) else {
                return false;
            };
            let looking = LOOKING.get() > 0;
            check.set_sensitive(!looking);
            row.set_subtitle(if looking { "Looking…" } else { SAID.get() });
            FOUND.with_borrow(|found| {
                there.set_visible(found.is_some());
                let Some(update) = found else { return };
                let installs = kind().installs();
                there.set_title(&format!("Kubecord {} is {}", update.version, if installs { "Ready to Install" } else { "Available" }));
                let fetched = FETCHED.with_borrow(|fetched| fetched.as_ref() == Some(&update.version));
                there.set_subtitle(&if fetched {
                    "Downloaded. It goes on the next time Kubecord starts, or now.".to_owned()
                } else if installs {
                    format!("{}. Shows what is new first.", crate::markdown::format_size(update.size))
                } else {
                    "Shows what is new, and how to get it.".to_owned()
                });
                get.set_label(&format!("Update to {}", update.version));
            });
            true
        });
        page.append(&group);

        let group = adw::PreferencesGroup::new();
        let check = self.pref_switch(
            "Check Automatically",
            if kind() == Kind::Packaged {
                "Looks on GitHub at the start and every few hours, and only tells you: this Kubecord is updated the way it was installed."
            } else {
                "Looks on GitHub at the start and every few hours, and tells you what is new."
            },
            |prefs| prefs.check_updates,
            |prefs, on| prefs.check_updates = on,
            "check_updates",
        );
        group.add(&check);
        let itself = self.pref_switch(
            "Update Automatically",
            if kind().installs() {
                "Downloads new versions by itself. They go on the next time Kubecord starts, never while you use it."
            } else {
                "Not here: this Kubecord is updated the way it was installed."
            },
            |prefs| prefs.auto_update,
            |prefs, on| prefs.auto_update = on,
            "auto_update",
        );
        itself.set_sensitive(kind().installs() && check.is_active());
        group.add(&itself);
        let of = itself.downgrade();
        let app = Rc::downgrade(self);
        let changed = move || {
            let Some(app) = app.upgrade() else { return };
            if !app.updates_itself() {
                return forget_next();
            }
            // One that is known of already need not wait for the next look.
            if let Some(update) = FOUND.with_borrow(Clone::clone) {
                app.fetch_for_next_start(update);
            }
        };
        let too = changed.clone();
        check.connect_active_notify(move |check| {
            if let Some(itself) = of.upgrade() {
                itself.set_sensitive(kind().installs() && check.is_active());
            }
            too();
        });
        itself.connect_active_notify(move |_| changed());
        page.append(&group);

        let group = adw::PreferencesGroup::new();
        let row = |title: &str, about: &str, does: &str| {
            let row = adw::ActionRow::builder().title(title).subtitle(about).build();
            let button = gtk::Button::with_label(does);
            button.set_valign(gtk::Align::Center);
            row.add_suffix(&button);
            group.add(&row);
            button
        };
        let app = Rc::downgrade(self);
        row("Release Notes", &format!("What is new in Kubecord {VERSION}"), "Show").connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.show_release_notes();
            }
        });
        let app = Rc::downgrade(self);
        row("All Versions", "Every release and its notes, on GitHub", "Open").connect_clicked(move |button| {
            if let Some(app) = app.upgrade() {
                app.activate_link(updates::PAGE, button.upcast_ref());
            }
        });
        page.append(&group);
        page
    }

    /// A dot that shows while there is an update, for the list of pages.
    pub(crate) fn update_dot() -> gtk::Box {
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("kc-update-dot");
        dot.set_valign(gtk::Align::Center);
        dot.set_halign(gtk::Align::End);
        dot.set_hexpand(true);
        dot.set_margin_end(6);
        dot.set_tooltip_text(Some("An update is available"));
        let of = dot.downgrade();
        on_news(move || {
            let Some(dot) = of.upgrade() else { return false };
            dot.set_visible(FOUND.with_borrow(Option::is_some));
            true
        });
        dot
    }
}

/// Runs `show` now, and whenever a look for updates starts or ends until it
/// returns false.
fn on_news(show: impl Fn() -> bool + 'static) {
    if show() {
        SHOWN.with_borrow_mut(|shown| shown.push(Box::new(show)));
    }
}

fn tell_news() {
    SHOWN.with_borrow_mut(|shown| shown.retain(|show| show()));
}

/// GitHub, for the demo: a release with a file, slowly sent; its second
/// download is damaged.
fn pretend_github() -> Option<String> {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let place = format!("http://{}", listener.local_addr().ok()?);
    let (mut content, name) = (vec![b'k'; 4_000_000], [Kind::Setup.file(), Kind::Flatpak.file()]);
    let url = format!("{place}/file");
    let notes = "## New\n\n- **Animated banners** and avatars\n- A *Mono Audio* switch, on by default\n\n## Fixed\n\n1. Names keep their fonts\n2. `Esc` closes the profile\n\n**Full Changelog**: https://example.com";
    let release = |version: &str, body: &str| {
        serde_json::json!({"tag_name": version, "body": body, "assets": name.map(|name| serde_json::json!({"name": name, "size": 4_000_000, "browser_download_url": url,
            "digest": "sha256:d1da0387fb42fae85972832a7e116c15caa1dda11db894d51284d10f22d9e472"}))})
    };
    let releases = serde_json::json!([release("v99.1.0", notes), release("v99.0.0", "Scrolls faster with the middle button.")]).to_string();
    let slow = if std::env::var_os("KUBECORD_UPDATE_FETCH").is_some() { 500 } else { 20 };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut asked = [0; 4096];
            let read = stream.read(&mut asked).unwrap_or(0);
            let body = if asked[..read].starts_with(b"GET /releases") { releases.as_bytes().to_vec() } else { std::mem::replace(&mut content, vec![b'x'; 4_000_000]) };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            for part in body.chunks(100_000) {
                if stream.write_all(part).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(if body.len() > 100_000 { slow } else { 0 }));
            }
        }
    });
    Some(place)
}

impl AppState {
    /// Demo `update`: the dialog, against a GitHub made up here. With
    /// `KUBECORD_SCREENSHOT` it stops with the dialog open.
    pub(crate) fn update_demo(self: &Rc<Self>) {
        use crate::rail::descendants;
        use crate::steady::{until, wait};
        let app = self.clone();
        glib::spawn_future_local(async move {
            let mut faults = 0;
            let mut check = |what: &str, right: bool| {
                eprintln!("update: {what}: {}", if right { "ok" } else { "FAULT" });
                faults += u32::from(!right);
            };
            check("off by default where something else updates it", !crate::settings::CapturePreferences::default().check_updates);
            if !cfg!(debug_assertions) {
                eprintln!("update: needs a debug build");
                std::process::exit(2);
            }
            let Some(place) = pretend_github() else { std::process::exit(2) };
            // SAFETY: read by this demo's own requests alone, all later.
            unsafe { std::env::set_var("KUBECORD_UPDATES_FROM", place) };
            TESTED.set(Some(match std::env::var("KUBECORD_UPDATE_KIND").as_deref() {
                Ok("flatpak") => Kind::Flatpak,
                _ => Kind::Setup,
            }));
            app.render_all();
            app.update_prefs(|prefs| prefs.check_updates = true);
            let other = adw::AlertDialog::new(Some("Another dialog"), None);
            other.present(Some(&app.window));
            app.look_for_update(|app, found| {
                if let Ok(Some(update)) = found {
                    app.tell_of_update_soon(update);
                }
            });
            check("a newer version is found", until(|| TOLD.with_borrow(Option::is_some)).await);
            wait(2500).await;
            check("it waits for another dialog", !OPEN.get());
            other.force_close();
            check("and comes up then", until(|| OPEN.get()).await);
            let widgets = || app.window.visible_dialog().map(|dialog| descendants(dialog.upcast_ref())).unwrap_or_default();
            let text = || {
                widgets().into_iter().filter_map(|widget| widget.downcast::<gtk::TextView>().ok()).next().map(|view| {
                    let buffer = view.buffer();
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string()
                })
            };
            check("with all that is new", until(|| text().is_some_and(|text| text.contains("Animated banners and avatars") && text.contains("Scrolls faster"))).await);
            check("and no line about commits", text().is_some_and(|text| !text.contains("Changelog")));
            if std::env::var_os("KUBECORD_SCREENSHOT").is_some() {
                if std::env::var_os("KUBECORD_UPDATE_FETCH").is_some() {
                    widgets().into_iter().filter_map(|widget| widget.downcast::<gtk::Button>().ok()).filter(|button| button.label().as_deref() == Some("Update")).for_each(|button| button.emit_clicked());
                }
                return;
            }
            let button = |name: &str| widgets().into_iter().filter_map(|widget| widget.downcast::<gtk::Button>().ok()).find(|button| button.label().as_deref() == Some(name));
            let says = |what: &str| widgets().into_iter().filter_map(|widget| widget.downcast::<gtk::Label>().ok()).any(|label| label.label().contains(what));
            let focused = gtk::prelude::GtkWindowExt::focus(&app.window);
            check("no button has the keyboard", focused.is_none_or(|widget| !widget.is::<gtk::Button>()));
            button("Update").inspect(|button| button.emit_clicked());
            check("it tells how far it is", until(|| says(" of ")).await);
            button("Cancel").inspect(|button| button.emit_clicked());
            check("cancelled, it closes", until(|| !OPEN.get()).await);
            app.look_for_update(|app, found| {
                if let Ok(Some(update)) = found {
                    app.show_update(update);
                }
            });
            check("asked for again, it opens again", until(|| OPEN.get()).await);
            button("Update").inspect(|button| button.emit_clicked());
            check("a damaged download is not installed", until(|| says("damaged")).await && button("Try Again").is_some());
            check("nor kept", !folder().join(Kind::Setup.file()).exists());
            // Closed, it stays within reach in Settings.
            button("Later").inspect(|button| button.emit_clicked());
            check("later, it closes", until(|| !OPEN.get()).await);
            app.show_settings_page("updates");
            check("Settings has a button to it", until(|| button("Update to 99.1.0").is_some_and(|button| button.is_mapped() && button.has_css_class("suggested-action"))).await);
            check("and one to look again", button("Check for Updates").is_some_and(|button| button.is_mapped() && button.is_sensitive()));
            button("Update to 99.1.0").inspect(|button| button.emit_clicked());
            check("which opens it", until(|| OPEN.get()).await);
            eprintln!("update: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_has_to_be_signed_as_this_one_is() {
        let ours = r#"identifier "io.github.kyleraykbs.Kubecord" and certificate root = H"65f9""#;
        assert_eq!(requirement(&format!("Executable=/x\ndesignated => {ours}\n")), Some(ours));
        assert_eq!(requirement("# designated => cdhash H\"65f9\"\n"), None);
        assert_eq!(requirement(""), None);
    }

    #[test]
    fn it_looks_by_itself_only_where_nothing_else_updates_it() {
        let kind = |program: &str, there: &[&str], appimage| kind_on_linux(Path::new(program), |file| there.contains(&file), appimage);
        assert_eq!(kind("/app/bin/kubecord", &["/.flatpak-info"], false), Kind::Flatpak);
        assert_eq!(kind("/tmp/.mount_Kube/usr/bin/kubecord", &[], true), Kind::AppImage);
        assert_eq!(kind("/usr/bin/kubecord", &["/var/lib/dpkg/info/kubecord.list"], false), Kind::Deb);
        assert_eq!(kind("/usr/bin/kubecord", &[], false), Kind::Packaged);
        assert_eq!(kind("/home/a/target/release/kubecord", &[], false), Kind::Packaged);
        // Started from an AppImage of another program.
        assert_eq!(kind("/nix/store/abc-kubecord/bin/kubecord", &[], true), Kind::Packaged);
    }

    #[test]
    fn a_waiting_version_is_put_on_once_and_only_if_it_is_whole_and_newer() {
        let folder = std::env::temp_dir().join(format!("kubecord-next-{}", std::process::id()));
        let wait = |version: &str, sha256: &str| {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("file"), "kubecord").unwrap();
            std::fs::write(folder.join(ABOUT), serde_json::json!({"version": version, "sha256": sha256}).to_string()).unwrap();
        };
        let right = "328ffae64825cd558d159f32b1e42e3c0aad6969a0ec8ba86e5d84658d85b44c";
        assert_eq!(take_next(&folder, "file", "3.0.0"), None);
        wait("3.0.1", right);
        assert_eq!(take_next(&folder, "file", "3.0.0"), Some(folder.join("file")));
        assert_eq!(std::fs::read_to_string(tried(&folder)).unwrap(), "3.0.1");
        // The next start is an ordinary one, whatever came of it.
        assert_eq!(take_next(&folder, "file", "3.0.0"), None);
        for (version, sha256) in [("3.0.0", right), ("2.9.9", right), ("3.0.1", "ab"), ("new", right)] {
            wait(version, sha256);
            assert_eq!(take_next(&folder, "file", "3.0.0"), None, "{version} {sha256}");
        }
        wait("3.0.1", right);
        std::fs::remove_file(folder.join("file")).unwrap();
        assert_eq!(take_next(&folder, "file", "3.0.0"), None);
        let _ = std::fs::remove_file(tried(&folder));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_app_is_replaced_whole_or_stays() {
        let zip = |folder: &Path, content: &str| {
            let app = folder.join("made/Kubecord.app/Contents/MacOS");
            std::fs::create_dir_all(&app).unwrap();
            std::fs::write(app.join(content), "new").unwrap();
            std::process::Command::new("zip").current_dir(folder.join("made")).args(["-qry", "../new.zip", "Kubecord.app"]).status()
        };
        let folder = std::env::temp_dir().join(format!("kubecord-app-{}", std::process::id()));
        for (content, right) in [("something", false), ("kubecord", true)] {
            let program = folder.join("Kubecord.app/Contents/MacOS/kubecord");
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(&program, "old").unwrap();
            if !cfg!(target_os = "linux") || zip(&folder, content).is_err() {
                eprintln!("skipped: no zip");
                break;
            }
            let own = app_of(&program).unwrap();
            assert_eq!(replace_app(&folder.join("new.zip"), own).is_ok(), right);
            assert_eq!(std::fs::read_to_string(&program).unwrap(), if right { "new" } else { "old" });
            assert!(!folder.join("Kubecord.update").exists());
            let _ = std::fs::remove_dir_all(folder.join("made"));
            let _ = std::fs::remove_file(folder.join("new.zip"));
        }
        let _ = std::fs::remove_dir_all(folder);
        assert_eq!(app_of(Path::new("/usr/local/bin/kubecord")), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_replaced_whole_and_can_still_be_started() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = std::env::temp_dir().join(format!("kubecord-replace-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (new, own) = (folder.join("new"), folder.join("Kubecord.AppImage"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&own, "old").unwrap();
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
        replace(&new, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::metadata(&own).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(replace(&folder.join("missing"), &own).is_err());
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
