//! Discord Activities: listing, launching and joining them in a call, and
//! running one in a window that answers its Embedded App SDK the way the
//! official client does.
//!
//! An Activity is a web page at `https://{app}.discordsays.com`, framed by
//! the client. The page talks to its parent with `postMessage`
//! (`[opcode, payload]`: 0 handshake, 1 frame, 2 close, 3 hello) and asks
//! for things by RPC command (AUTHORIZE, AUTHENTICATE, GET_CHANNEL, …). Here
//! the parent is a small page WebKit loads as `https://discord.com/` - the
//! origin the SDK accepts - which forwards the frame's messages to us and
//! delivers our answers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use kc_core::Snowflake;
use kc_http::{Command, CommandScope, InteractionPlace, cdn};
use serde_json::Value;

use crate::interactions::Waiting;
use crate::session::AccountId;
use crate::shell::AppState;
use crate::widgets::clear_box;

#[cfg(not(windows))]
const NO_WEB_VIEW: &str = "This build of Kubecord has no web view, so it cannot show Activities";

/// How long a fetched shelf is shown before it is fetched again.
const SHELF_AGE: Duration = Duration::from_secs(10 * 60);

/// A running Activity, as `EMBEDDED_ACTIVITY_UPDATE_V2` describes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Instance {
    pub application_id: Snowflake,
    pub launch_id: String,
    /// `i-<launch>-gc-<guild>-<channel>`: what the frame calls its instance.
    pub composite_id: String,
    /// `gc-<guild>-<channel>` or `pc-<channel>`.
    pub location_id: String,
    pub channel_id: Snowflake,
    pub guild_id: Option<Snowflake>,
    /// Everyone in it: (user, gateway session).
    pub participants: Vec<(Snowflake, String)>,
}

fn snowflake(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

impl Instance {
    pub(crate) fn from_update(data: &Value) -> Option<Self> {
        let location = &data["location"];
        Some(Self {
            application_id: snowflake(&data["application_id"])?,
            launch_id: data["launch_id"].as_str()?.to_owned(),
            composite_id: data["composite_instance_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            location_id: location["id"].as_str()?.to_owned(),
            channel_id: snowflake(&location["channel_id"])?,
            guild_id: snowflake(&location["guild_id"]).or_else(|| snowflake(&data["guild_id"])),
            participants: data["participants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|person| {
                    Some((
                        snowflake(&person["user_id"])?,
                        person["session_id"].as_str().unwrap_or_default().to_owned(),
                    ))
                })
                .collect(),
        })
    }

    /// Whether this account's gateway session is in it.
    fn has(&self, user: Option<Snowflake>, session: Option<&str>) -> bool {
        self.participants
            .iter()
            .any(|(id, at)| Some(*id) == user && Some(at.as_str()) == session)
    }

    /// The people in it, each once.
    fn people(&self) -> Vec<Snowflake> {
        let mut people: Vec<Snowflake> = self.participants.iter().map(|(id, _)| *id).collect();
        people.sort();
        people.dedup();
        people
    }
}

/// An Activity on the shelf.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShelfApp {
    pub id: Snowflake,
    pub name: String,
    pub icon: Option<String>,
}

/// The Activities a desktop client can launch, in the shelf's order.
pub(crate) fn shelf_apps(shelf: &Value) -> Vec<ShelfApp> {
    let named: HashMap<Snowflake, (String, Option<String>)> = shelf["applications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|app| {
            Some((
                snowflake(&app["id"])?,
                (
                    app["name"].as_str()?.to_owned(),
                    app["icon"].as_str().map(str::to_owned),
                ),
            ))
        })
        .collect();
    let mut ranked: Vec<(i64, ShelfApp)> = shelf["activities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|activity| {
            // The desktop client reads the web entry.
            let web = &activity["client_platform_config"]["web"];
            let on_web = !web.is_null()
                || activity["supported_platforms"]
                    .as_array()
                    .is_some_and(|platforms| platforms.iter().any(|platform| platform == "web"));
            if !on_web || web["release_phase"] == "in_development" {
                return None;
            }
            let id = snowflake(&activity["application_id"])?;
            let (name, icon) = named.get(&id)?.clone();
            let rank = activity["shelf_rank"].as_i64().unwrap_or(i64::MAX);
            Some((rank, ShelfApp { id, name, icon }))
        })
        .collect();
    ranked.sort_by_key(|(rank, app)| (*rank, app.name.to_lowercase()));
    ranked.into_iter().map(|(_, app)| app).collect()
}

/// What a failed launch's `reason_code` means (INTERACTION_FAILURE).
pub(crate) fn launch_failure(code: u64) -> Option<&'static str> {
    Some(match code {
        3 => "This Activity could not be launched",
        4 => "This Activity is not available here",
        5 => "You need to be in the voice channel to start this Activity",
        6 => "This channel cannot host Activities",
        7 => "This Activity is not available to your account yet",
        8 => "This Activity is not available in this server",
        9 => "You do not have permission to start Activities here",
        10 => "This Activity is already running here",
        11 => "This Activity is age-restricted",
        12 => "This server's verification level blocks this Activity",
        13 => "This Activity is not available in DMs",
        14 => "This Activity is full",
        15 | 16 => "This Activity is not available on desktop",
        17 | 18 => "This Activity is not available right now",
        19 => "This Activity needs an update to the app",
        20 => "This Activity is not available in your region",
        _ => return None,
    })
}

/// The shelf per server (None: outside servers), and when it came.
type Shelves = HashMap<Option<Snowflake>, (Instant, Vec<ShelfApp>)>;

/// Activities' names and icons by app; None while a lookup is on its way.
type KnownApps = HashMap<Snowflake, Option<(String, Option<String>)>>;

/// How long a window this session closed stays closed while the gateway
/// still lists us in its instance (the leave is on its way).
const LEFT_GRACE: Duration = Duration::from_secs(20);

thread_local! {
    /// Running Activities the gateway told us about, by launch id.
    static INSTANCES: RefCell<HashMap<String, Instance>> = RefCell::new(HashMap::new());
    static SHELF: RefCell<Shelves> = RefCell::new(HashMap::new());
    /// Activities' names and icons, from the shelf or looked up when one
    /// is seen running; None while a lookup is on its way.
    static APPS: RefCell<KnownApps> = RefCell::new(HashMap::new());
    /// Instances whose window this session closed, by launch id: (app,
    /// when).
    static LEFT: RefCell<HashMap<String, (Snowflake, Instant)>> = RefCell::new(HashMap::new());
    /// Proxy tickets asked for ahead of a launch or join, by (app, channel).
    static TICKETS: RefCell<HashMap<(Snowflake, Snowflake), Ticket>> = RefCell::new(HashMap::new());
    /// Game Invitation cards on screen: (channel, message, card), redrawn
    /// when an Activity starts or ends in their channel.
    static GAME_INVITES: RefCell<Vec<(Snowflake, Snowflake, gtk::glib::WeakRef<gtk::Box>)>> =
        const { RefCell::new(Vec::new()) };
}

/// What a Game Invitation card's button does, as the web client decides it
/// (`ACTIVITY_INSTANCE_EMBED`): with nothing running, Play starts a new
/// game where Activities may start; a running one is joined, and one this
/// session is in shows as Joined.
#[derive(Clone, Debug, PartialEq, Eq)]
enum InviteAction {
    Launch,
    /// Nothing runs and none may start here: the reason.
    CannotLaunch,
    Join,
    Joined,
}

impl InviteAction {
    fn label(&self) -> &'static str {
        match self {
            Self::Launch | Self::CannotLaunch => "Play",
            Self::Join => "Join",
            Self::Joined => "Joined",
        }
    }

    /// The line under the app's name when nothing is running.
    fn ended_text(&self) -> &'static str {
        match self {
            Self::CannotLaunch => "Game has ended.",
            _ => "Game ended. Start a new one?",
        }
    }

    fn pick(running: Option<&Instance>, mine: bool, can_launch: bool) -> Self {
        match running {
            None if can_launch => Self::Launch,
            None => Self::CannotLaunch,
            Some(_) if mine => Self::Joined,
            Some(_) => Self::Join,
        }
    }
}

/// Who waits for a proxy ticket asked for ahead of time.
type TicketWaiter = Box<dyn FnOnce(&Rc<AppState>, Option<String>)>;

/// A proxy ticket asked for before the launch: still on its way (with whoever
/// waits for it), or here.
enum Ticket {
    Pending(Vec<TicketWaiter>),
    Ready(Option<String>, Instant),
}

#[cfg(any(windows, target_os = "macos", feature = "activities"))]
impl AppState {
    /// Demo `activity`: opens the Activity `KUBECORD_ACTIVITY_APP` in its
    /// window as if it had just started in a call. It gets as far as asking
    /// Discord who plays. `KUBECORD_ACTIVITY_PICTURE` is the last picture
    /// of the window before the game gives up; then the program ends.
    pub(crate) fn demo_activity(self: &Rc<Self>, account: AccountId) {
        let app_id = std::env::var("KUBECORD_ACTIVITY_APP").ok().and_then(|id| id.parse().ok()).unwrap_or(832012774040141894);
        let instance = Instance {
            application_id: Snowflake::new(app_id),
            launch_id: "1".to_owned(),
            composite_id: "i-1-gc-10-20".to_owned(),
            location_id: "gc-10-20".to_owned(),
            channel_id: Snowflake::new(20),
            guild_id: Some(Snowflake::new(10)),
            participants: Vec::new(),
        };
        TICKETS.with_borrow_mut(|tickets| {
            tickets.insert((instance.application_id, instance.channel_id), Ticket::Ready(None, Instant::now()));
        });
        frame::update(self, account, instance, true);
        let Ok(path) = std::env::var("KUBECORD_ACTIVITY_PICTURE") else { return };
        let app = self.clone();
        gtk::glib::spawn_future_local(async move {
            // The last one before the game gives up (nobody is signed in).
            let mut last = Err("no picture".to_owned());
            for _ in 0..40 {
                gtk::glib::timeout_future(Duration::from_millis(200)).await;
                match frame::picture(&app, "1", std::path::Path::new(&path)) {
                    Ok(()) => last = Ok(()),
                    Err(why) if why.contains("gone") => break,
                    Err(_) => {}
                }
            }
            eprintln!("activity: {}", last.map_or_else(|why| format!("FAULT {why}"), |()| "picture taken".to_owned()));
            app.window.close();
        });
    }
}

/// How long a ticket asked for ahead stays good to use.
const TICKET_AGE: Duration = Duration::from_secs(60);

/// What the web client does just before it launches or joins an Activity
/// (capture `14-activities`): asks for the proxy ticket and warms up the
/// Activity's host, both before `POST /activities/{channel}/{app}` or the
/// launch command, not once the instance has arrived. The ticket is kept
/// for the window ([`take_ticket`]).
fn prefetch_ticket(app: &Rc<AppState>, application_id: Snowflake, channel_id: Snowflake) {
    let key = (application_id, channel_id);
    let asked = TICKETS.with_borrow(|tickets| match tickets.get(&key) {
        Some(Ticket::Pending(_)) => true,
        Some(Ticket::Ready(_, at)) => at.elapsed() < TICKET_AGE,
        None => false,
    });
    let Some((_, http, _)) = app.active().filter(|_| !asked) else {
        return;
    };
    TICKETS.with_borrow_mut(|tickets| tickets.insert(key, Ticket::Pending(Vec::new())));
    crate::video_setup::spawn_local(
        app,
        async move {
            let (ticket, _) = tokio::join!(
                http.activity_proxy_ticket(application_id, channel_id),
                cdn::activity_prewarm(application_id),
            );
            ticket
                .inspect_err(|error| tracing::warn!(%error, "activity proxy ticket"))
                .ok()
                .flatten()
        },
        move |app, ticket| {
            let waiting = TICKETS.with_borrow_mut(|tickets| {
                match tickets.insert(key, Ticket::Ready(ticket.clone(), Instant::now())) {
                    Some(Ticket::Pending(waiting)) => waiting,
                    _ => Vec::new(),
                }
            });
            if !waiting.is_empty() {
                TICKETS.with_borrow_mut(|tickets| tickets.remove(&key));
            }
            for waiter in waiting {
                waiter(app, ticket.clone());
            }
        },
    );
}

/// Hands `done` the proxy ticket for a window: the one asked for ahead of
/// the launch (waiting for it if it is on its way), else a new one (joining
/// an instance this session did not start).
#[cfg_attr(not(any(windows, target_os = "macos", feature = "activities")), allow(dead_code))]
fn take_ticket(
    app: &Rc<AppState>,
    application_id: Snowflake,
    channel_id: Snowflake,
    done: impl FnOnce(&Rc<AppState>, Option<String>) + 'static,
) {
    let key = (application_id, channel_id);
    let mut done = Some(done);
    let kept = TICKETS.with_borrow_mut(|tickets| match tickets.remove(&key) {
        Some(Ticket::Pending(mut waiting)) => {
            if let Some(done) = done.take() {
                waiting.push(Box::new(done));
            }
            tickets.insert(key, Ticket::Pending(waiting));
            None
        }
        Some(Ticket::Ready(ticket, at)) if at.elapsed() < TICKET_AGE => Some(Some(ticket)),
        _ => Some(None),
    });
    let Some(done) = done else {
        return;
    };
    match kept {
        None => {}
        Some(Some(ticket)) => done(app, ticket),
        Some(None) => {
            let Some((_, http, _)) = app.active() else {
                return;
            };
            crate::video_setup::spawn_local(
                app,
                async move { http.activity_proxy_ticket(application_id, channel_id).await },
                move |app, ticket| {
                    let ticket = ticket
                        .inspect_err(|error| tracing::warn!(%error, "activity proxy ticket"))
                        .ok()
                        .flatten();
                    done(app, ticket);
                },
            );
        }
    }
}

/// An Activity's name, if known.
fn app_name(id: Snowflake) -> Option<String> {
    APPS.with_borrow(|apps| apps.get(&id).cloned().flatten().map(|(name, _)| name))
}

/// An Activity's name, if Kubecord has seen it (on the shelf or running).
pub(crate) fn known_app_name(id: Snowflake) -> Option<String> {
    app_name(id)
}

/// An Activity's icon hash, if known.
pub(crate) fn app_icon(id: Snowflake) -> Option<String> {
    APPS.with_borrow(|apps| apps.get(&id).cloned().flatten().and_then(|(_, icon)| icon))
}

fn remember_apps(apps: &[ShelfApp]) {
    APPS.with_borrow_mut(|known| {
        for app in apps {
            known.insert(app.id, Some((app.name.clone(), app.icon.clone())));
        }
    });
}

/// Whether `user` is in an Activity running in `channel`.
pub(crate) fn in_activity(user: Snowflake, channel: Snowflake) -> bool {
    INSTANCES.with_borrow(|instances| {
        instances
            .values()
            .any(|instance| instance.channel_id == channel && instance.people().contains(&user))
    })
}

/// The Activities running in `channel`.
fn running_in(channel: Snowflake) -> Vec<Instance> {
    let mut running: Vec<Instance> = INSTANCES.with_borrow(|instances| {
        instances
            .values()
            .filter(|instance| instance.channel_id == channel)
            .cloned()
            .collect()
    });
    running.sort_by(|a, b| a.launch_id.cmp(&b.launch_id));
    running
}

/// Whether this session just closed `launch_id`'s window.
fn just_left(launch_id: &str) -> bool {
    LEFT.with_borrow_mut(|left| {
        left.retain(|_, (_, when)| when.elapsed() < LEFT_GRACE);
        left.contains_key(launch_id)
    })
}

/// Joining or launching `application_id` again: its windows may open.
fn forget_left(application_id: Snowflake) {
    LEFT.with_borrow_mut(|left| left.retain(|_, (app, _)| *app != application_id));
}

/// Where an Activity runs: (channel, server).
type Place = (Snowflake, Option<Snowflake>);

/// Channels the official client starts Activities in: text and voice
/// channels and DMs, not threads, forums or announcements.
fn hosts_activities(kind: kc_state::ChannelType) -> bool {
    use kc_state::ChannelType::{Dm, GroupDm, GuildText, GuildVoice};
    matches!(kind, GuildText | GuildVoice | Dm | GroupDm)
}

impl AppState {
    /// The call this account is in.
    fn call_place(&self) -> Option<Place> {
        self.with_session(|session| {
            let voice = session.voice.as_ref()?;
            Some((voice.channel_id, voice.guild_id))
        })?
    }

    /// The open channel, if Activities can run in it (most need no call).
    pub(crate) fn channel_place(&self) -> Option<Place> {
        self.with_session(|session| {
            let channel_id = session.selected_channel?;
            session.store.read(|state| {
                let channel = state.channels.get(&channel_id)?;
                hosts_activities(channel.kind).then_some((channel_id, channel.guild_id))
            })
        })?
    }

    /// The Activities menu over the voice panel's button, for the call.
    pub(crate) fn show_activities(self: &Rc<Self>, anchor: &gtk::Widget) {
        match self.call_place() {
            Some(place) => self.show_activities_in(anchor, place),
            None => self.set_status("Join a voice channel to start an Activity"),
        }
    }

    /// The Activities menu from the message box, for the open channel.
    pub(crate) fn show_activities_here(self: &Rc<Self>, anchor: &gtk::Widget) {
        match self.channel_place() {
            Some(place) => self.show_activities_in(anchor, place),
            None => self.set_status("Activities cannot be started in this channel"),
        }
    }

    /// What is running in `place`, to join, and the shelf, to launch.
    fn show_activities_in(self: &Rc<Self>, anchor: &gtk::Widget, place: Place) {
        let (channel_id, guild_id) = place;
        let Some((account, http, _)) = self.active() else {
            return;
        };
        let allowed = guild_id.is_none()
            || self
                .with_session(|session| {
                    session.store.read(|state| {
                        state.permissions_in(channel_id)
                            & kc_state::permissions::USE_EMBEDDED_ACTIVITIES
                            != 0
                    })
                })
                .unwrap_or(false);

        let popover = gtk::Popover::new();
        popover.set_parent(anchor);
        popover.set_position(gtk::PositionType::Top);
        popover.connect_closed(|popover| popover.unparent());
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        // A scroller that never scrolls sideways takes its child's minimum
        // width, which ellipsized names make tiny: the width is set here.
        content.set_width_request(300);
        content.set_margin_top(6);
        content.set_margin_bottom(6);
        content.set_margin_start(6);
        content.set_margin_end(6);
        let heading = gtk::Label::new(Some("Activities"));
        heading.add_css_class("heading");
        heading.set_xalign(0.0);
        content.append(&heading);

        // Running here, and this session not in it: join.
        let me = self
            .with_session(|session| session.user.as_ref().map(|user| user.id))
            .flatten();
        let session_id = crate::session::session_id(account);
        let running: Vec<Instance> = INSTANCES.with_borrow(|instances| {
            instances
                .values()
                .filter(|instance| instance.channel_id == channel_id)
                .filter(|instance| !instance.has(me, session_id.as_deref()))
                .cloned()
                .collect()
        });
        for instance in running {
            let name =
                app_name(instance.application_id).unwrap_or_else(|| "an Activity".to_owned());
            let count = instance.people().len();
            let join = gtk::Button::with_label(&format!(
                "Join {name} ({count} {})",
                if count == 1 { "person" } else { "people" }
            ));
            join.add_css_class("suggested-action");
            let app = self.clone();
            let menu = popover.downgrade();
            join.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.popdown();
                }
                app.join_activity(instance.application_id, place);
            });
            content.append(&join);
        }

        if !allowed {
            let note =
                gtk::Label::new(Some("You do not have permission to start Activities here."));
            note.add_css_class("dim-label");
            note.set_wrap(true);
            note.set_xalign(0.0);
            content.append(&note);
        }

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search Activities"));
        content.append(&search);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        // Typing narrows the list to the names that contain the text.
        let shown = list.downgrade();
        search.connect_search_changed(move |search| {
            let Some(list) = shown.upgrade() else {
                return;
            };
            let wanted = search.text().to_lowercase();
            let mut child = list.first_child();
            while let Some(row) = child {
                child = row.next_sibling();
                let name = row.widget_name().to_lowercase();
                row.set_visible(wanted.is_empty() || name.contains(wanted.trim()));
            }
        });
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(420);
        scroll.set_child(Some(&list));
        content.append(&scroll);
        popover.set_child(Some(&content));

        let fill = {
            let app = self.clone();
            let list = list.downgrade();
            let menu = popover.downgrade();
            move |apps: &[ShelfApp]| {
                let (Some(list), Some(menu)) = (list.upgrade(), menu.upgrade()) else {
                    return;
                };
                clear_box(&list);
                if apps.is_empty() {
                    let none = gtk::Label::new(Some("No Activities are available here."));
                    none.add_css_class("dim-label");
                    list.append(&none);
                }
                for shelf_app in apps {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                    let icon = gtk::Image::new();
                    icon.set_pixel_size(28);
                    if let Some(hash) = &shelf_app.icon {
                        app.images
                            .set_image(&icon, &cdn::app_icon(shelf_app.id, hash, 64));
                    }
                    row.append(&icon);
                    let name = gtk::Label::new(Some(&shelf_app.name));
                    name.set_xalign(0.0);
                    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name.set_hexpand(true);
                    row.append(&name);
                    let launch = gtk::Button::new();
                    launch.add_css_class("flat");
                    // What the search matches against.
                    launch.set_widget_name(&shelf_app.name);
                    launch.set_child(Some(&row));
                    launch.set_sensitive(allowed);
                    let id = shelf_app.id;
                    let app = app.clone();
                    let menu = menu.downgrade();
                    launch.connect_clicked(move |_| {
                        if let Some(menu) = menu.upgrade() {
                            menu.popdown();
                        }
                        app.launch_activity(id, place);
                    });
                    list.append(&launch);
                }
            }
        };

        let cached = SHELF.with_borrow(|shelves| {
            shelves
                .get(&guild_id)
                .filter(|(when, _)| when.elapsed() < SHELF_AGE)
                .map(|(_, apps)| apps.clone())
        });
        let typing = search.downgrade();
        popover.connect_map(move |_| {
            if let Some(search) = typing.upgrade() {
                search.grab_focus();
            }
        });
        match cached {
            Some(apps) => fill(&apps),
            None => {
                let spinner = crate::widgets::loader(28);
                spinner.set_margin_top(24);
                spinner.set_margin_bottom(24);
                list.append(&spinner);
                crate::video_setup::spawn_local(
                    self,
                    async move { http.activity_shelf(guild_id).await },
                    move |app, result| match result {
                        Ok(shelf) => {
                            let apps = shelf_apps(&shelf);
                            remember_apps(&apps);
                            SHELF.with_borrow_mut(|shelves| {
                                shelves.insert(guild_id, (Instant::now(), apps.clone()));
                            });
                            fill(&apps);
                        }
                        Err(error) => {
                            tracing::warn!(%error, "activity shelf");
                            app.set_status(&format!("Could not list Activities: {error}"));
                            fill(&[]);
                        }
                    },
                );
            }
        }
        popover.popup();
    }

    /// Development aid (`KUBECORD_ACTIVITY`): launches `application_id` in
    /// the open channel, or the call when the channel cannot host it.
    pub(crate) fn launch_activity_here(self: &Rc<Self>, application_id: Snowflake) {
        match self.channel_place().or_else(|| self.call_place()) {
            Some(place) => {
                tracing::info!(app = %application_id, channel = %place.0, "launching an activity (KUBECORD_ACTIVITY)");
                self.launch_activity(application_id, place);
            }
            None => tracing::warn!(
                "KUBECORD_ACTIVITY: no channel open to launch in (set KUBECORD_OPEN)"
            ),
        }
    }

    /// Development aid (`KUBECORD_ACTIVITY_JOIN`): joins the running
    /// instance of `application_id` with the most people.
    pub(crate) fn join_running_activity(self: &Rc<Self>, application_id: Snowflake) {
        let best = INSTANCES.with_borrow(|instances| {
            instances
                .values()
                .filter(|instance| instance.application_id == application_id)
                .max_by_key(|instance| instance.people().len())
                .cloned()
        });
        match best {
            Some(instance) => {
                tracing::info!(app = %application_id, channel = %instance.channel_id, launch = %instance.launch_id, "joining an activity (KUBECORD_ACTIVITY_JOIN)");
                self.join_activity(application_id, (instance.channel_id, instance.guild_id));
            }
            None => {
                tracing::warn!(app = %application_id, "KUBECORD_ACTIVITY_JOIN: no running instance seen")
            }
        }
    }

    /// Starts `application_id` in `place`, as the official client does: by
    /// its launch (primary entry point) command. The instance, and with it
    /// the window, comes on the gateway.
    pub(crate) fn launch_activity(self: &Rc<Self>, application_id: Snowflake, place: Place) {
        if !self.can_show_activities() {
            return;
        }
        let (channel_id, guild_id) = place;
        forget_left(application_id);
        let Some((account, http, _)) = self.active() else {
            return;
        };
        let Some(session_id) = crate::session::session_id(account) else {
            self.set_status("Not connected to Discord yet");
            return;
        };
        prefetch_ticket(self, application_id, channel_id);
        let lookup = http.clone();
        crate::video_setup::spawn_local(
            self,
            async move {
                lookup
                    .command_index(CommandScope::Application(application_id))
                    .await
            },
            move |app, result| {
                let launch = result.ok().and_then(|index| {
                    index.commands.into_iter().find(|command| {
                        command.kind == Command::PRIMARY_ENTRY_POINT
                            && command.application_id == application_id
                    })
                });
                let Some(launch) = launch else {
                    // Older Activities have no launch command: join (which
                    // starts one when none is running).
                    app.join_activity(application_id, place);
                    return;
                };
                let place = InteractionPlace {
                    application_id,
                    guild_id,
                    channel_id,
                    session_id,
                };
                let nonce = kc_http::HttpClient::new_nonce();
                let body = place.command(&launch, Vec::new(), false, &nonce);
                app.send_interaction(http, body, nonce, Waiting::Outcome(Box::new(|_| {})));
            },
        );
    }

    /// Joins `application_id` running in `place` (or starts it). Whether
    /// Discord was asked to.
    pub(crate) fn join_activity(self: &Rc<Self>, application_id: Snowflake, place: Place) -> bool {
        if !self.can_show_activities() {
            return false;
        }
        let (channel_id, guild_id) = place;
        forget_left(application_id);
        let Some((account, http, _)) = self.active() else {
            return false;
        };
        let Some(session_id) = crate::session::session_id(account) else {
            return false;
        };
        prefetch_ticket(self, application_id, channel_id);
        crate::video_setup::spawn_local(
            self,
            async move {
                http.join_activity(channel_id, application_id, &session_id, guild_id)
                    .await
            },
            |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Could not join the Activity: {error}"));
                }
            },
        );
        true
    }

    /// Looks up the names and icons of the `ids` not known yet, all in one
    /// request as the web client does, then calls `then`.
    pub(crate) fn with_app_info(self: &Rc<Self>, ids: Vec<Snowflake>, then: impl FnOnce() + 'static) {
        let mut unknown: Vec<Snowflake> =
            APPS.with_borrow(|apps| ids.into_iter().filter(|id| !matches!(apps.get(id), Some(Some(_)))).collect());
        let mut seen = std::collections::HashSet::new();
        unknown.retain(|id| seen.insert(*id));
        let Some((_, http, _)) = self.active().filter(|_| !unknown.is_empty()) else {
            return then();
        };
        crate::video_setup::spawn_local(
            self,
            async move { http.public_applications(&unknown).await },
            move |_, result| {
                APPS.with_borrow_mut(|apps| {
                    for found in result.ok().as_ref().and_then(Value::as_array).into_iter().flatten() {
                        if let Some(id) = snowflake(&found["id"]) {
                            let name = found["name"].as_str().unwrap_or("Activity").to_owned();
                            apps.insert(id, Some((name, found["icon"].as_str().map(str::to_owned))));
                        }
                    }
                });
                then();
            },
        );
    }

    /// Looks up an Activity's name and icon the first time it is seen
    /// running, as the web client does, and redraws what shows it.
    fn ensure_app_info(self: &Rc<Self>, application_id: Snowflake) {
        let unknown = APPS.with_borrow_mut(|apps| {
            if apps.contains_key(&application_id) {
                return false;
            }
            apps.insert(application_id, None);
            true
        });
        let Some((_, http, _)) = self.active().filter(|_| unknown) else {
            return;
        };
        crate::video_setup::spawn_local(
            self,
            async move { http.public_applications(&[application_id]).await },
            move |app, result| {
                let found = result.ok().and_then(|apps| {
                    apps.as_array()?.iter().find_map(|found| {
                        (snowflake(&found["id"]) == Some(application_id)).then(|| {
                            (
                                found["name"].as_str().unwrap_or("Activity").to_owned(),
                                found["icon"].as_str().map(str::to_owned),
                            )
                        })
                    })
                });
                match found {
                    Some(info) => {
                        APPS.with_borrow_mut(|apps| apps.insert(application_id, Some(info)));
                        app.queue_sidebar();
                        app.refresh_voice_view();
                    }
                    // Looked up again next time it is seen.
                    None => {
                        APPS.with_borrow_mut(|apps| apps.remove(&application_id));
                    }
                }
            },
        );
    }

    /// Tiles for the Activities running in a voice channel's call, beside
    /// the people and streams: what it is, who plays, and a way in.
    pub(crate) fn activity_tiles(
        self: &Rc<Self>,
        channel_id: Snowflake,
        guild_id: Option<Snowflake>,
        joined: bool,
        mini: Option<(i32, i32)>,
    ) -> Vec<gtk::Widget> {
        let Some(account) = self.active().map(|(account, ..)| account) else {
            return Vec::new();
        };
        let me = self
            .with_session(|session| session.user.as_ref().map(|user| user.id))
            .flatten();
        let session_id = crate::session::session_id(account);
        running_in(channel_id)
            .into_iter()
            .map(|instance| {
                let name =
                    app_name(instance.application_id).unwrap_or_else(|| "Activity".to_owned());
                let tile = gtk::Overlay::new();
                tile.add_css_class("kc-tile");
                tile.add_css_class("kc-tile-dark");
                tile.set_overflow(gtk::Overflow::Hidden);
                if let Some((width, height)) = mini {
                    tile.set_size_request(width, height);
                }
                let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
                column.set_halign(gtk::Align::Center);
                column.set_valign(gtk::Align::Center);
                let icon = gtk::Image::new();
                icon.set_pixel_size(if mini.is_some() { 36 } else { 72 });
                match app_icon(instance.application_id) {
                    Some(hash) => self
                        .images
                        .set_image(&icon, &cdn::app_icon(instance.application_id, &hash, 128)),
                    None => icon.set_icon_name(Some(crate::widgets::first_icon(&[
                        "applications-games-symbolic",
                        "input-gaming-symbolic",
                    ]))),
                }
                column.append(&icon);
                let title = gtk::Label::new(Some(&name));
                title.add_css_class("kc-tile-caption");
                title.add_css_class("heading");
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                column.append(&title);
                if mini.is_none() {
                    let count = instance.people().len();
                    let playing = gtk::Label::new(Some(&format!(
                        "{count} {} playing",
                        if count == 1 { "person" } else { "people" }
                    )));
                    playing.add_css_class("kc-tile-caption");
                    column.append(&playing);
                }
                let mine = instance.has(me, session_id.as_deref());
                let action: gtk::Widget = if mine {
                    let open = gtk::Button::with_label("Open");
                    open.add_css_class("kc-watch");
                    let launch = instance.launch_id.clone();
                    #[cfg(any(windows, target_os = "macos", feature = "activities"))]
                    open.connect_clicked(move |_| {
                        frame::present(&launch);
                    });
                    #[cfg(not(any(windows, target_os = "macos", feature = "activities")))]
                    let _ = launch;
                    open.upcast()
                } else if joined {
                    let join = gtk::Button::with_label(if mini.is_some() {
                        "Join"
                    } else {
                        "Join Activity"
                    });
                    join.add_css_class("kc-watch");
                    join.add_css_class("suggested-action");
                    let app = self.clone();
                    let application_id = instance.application_id;
                    join.connect_clicked(move |button| {
                        button.set_sensitive(!app.join_activity(application_id, (channel_id, guild_id)));
                    });
                    join.upcast()
                } else {
                    let note = gtk::Label::new(Some("Join to play"));
                    note.add_css_class("kc-tile-caption");
                    note.upcast()
                };
                action.set_halign(gtk::Align::Center);
                column.append(&action);
                tile.set_child(Some(&column));
                tile.set_tooltip_text(Some(&name));
                tile.upcast()
            })
            .collect()
    }

    /// Whether an Activity could be shown; says why when not. Asked before
    /// joining one: Discord lists who joins, window or not.
    fn can_show_activities(self: &Rc<Self>) -> bool {
        #[cfg(windows)]
        return !crate::platform::web_view_missing(self, "Activities");
        #[cfg(not(windows))]
        {
            let can = cfg!(any(target_os = "macos", feature = "activities"));
            if !can {
                self.set_status(NO_WEB_VIEW);
            }
            can
        }
    }

    /// Tells Discord that this session is no longer in `instance`: its window
    /// was closed, or could not be opened.
    fn leave_activity(self: &Rc<Self>, account: AccountId, instance: &Instance) {
        // Until the leave lands, updates may still list us: the window must
        // not come back.
        LEFT.with_borrow_mut(|left| {
            left.insert(instance.launch_id.clone(), (instance.application_id, Instant::now()));
        });
        let Some((_, http, _)) = self.active().filter(|(active, ..)| *active == account) else {
            return;
        };
        let Some(session_id) = crate::session::session_id(account) else {
            return;
        };
        let instance = instance.clone();
        let launch = instance.launch_id.clone();
        crate::video_setup::spawn_local(
            self,
            async move {
                http.leave_activity(instance.application_id, &instance.location_id, &instance.launch_id, &session_id)
                    .await
            },
            move |app, result| match result {
                Ok(()) => tracing::info!(%launch, "left the activity"),
                Err(error) => {
                    tracing::warn!(%error, %launch, "leaving an activity");
                    app.set_status(&format!("Could not leave the Activity: {error}"));
                }
            },
        );
    }

    /// `EMBEDDED_ACTIVITY_UPDATE_V2`: an Activity started, changed hands or
    /// ended. One this session is in gets a window; one it left loses it.
    pub(crate) fn on_activity_update(self: &Rc<Self>, account: AccountId, data: &Value) {
        let Some(instance) = Instance::from_update(data) else {
            return;
        };
        let me = self
            .with_session(|session| session.user.as_ref().map(|user| user.id))
            .flatten();
        let session_id = crate::session::session_id(account);
        let mine = instance.has(me, session_id.as_deref());
        let changed = INSTANCES.with_borrow_mut(|instances| {
            if instance.participants.is_empty() {
                instances.remove(&instance.launch_id).is_some()
            } else {
                instances
                    .insert(instance.launch_id.clone(), instance.clone())
                    .as_ref()
                    != Some(&instance)
            }
        });
        if changed {
            tracing::info!(
                app = %instance.application_id,
                launch = %instance.launch_id,
                people = instance.people().len(),
                mine,
                "activity instance changed"
            );
            self.ensure_app_info(instance.application_id);
            // The call's tiles and the sidebar's icons show who plays what.
            self.queue_sidebar();
            let open = self
                .with_session(|session| session.selected_channel)
                .flatten();
            if open == Some(instance.channel_id) {
                self.refresh_voice_view();
                self.refresh_game_invites(instance.channel_id);
            }
        }
        #[cfg(any(windows, target_os = "macos", feature = "activities"))]
        frame::update(self, account, instance, mine);
        #[cfg(not(any(windows, target_os = "macos", feature = "activities")))]
        if mine && !just_left(&instance.launch_id) {
            self.set_status(NO_WEB_VIEW);
            self.leave_activity(account, &instance);
        }
    }
}

impl AppState {
    /// The "Game Invitation" card under an app's message that started an
    /// Activity (`activity_instance`), as the web client draws it: the
    /// app, whether a game runs here and who plays, and Play or Join.
    pub(crate) fn activity_invite_card(
        self: &Rc<Self>,
        message: &kc_state::Message,
        guild_id: Option<Snowflake>,
        state: &kc_state::State,
    ) -> Option<gtk::Widget> {
        let application = message.application.as_ref()?;
        message.activity_instance.as_ref()?;
        let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
        card.add_css_class("kc-app-invite");
        card.set_halign(gtk::Align::Start);
        card.set_width_request(360);
        card.set_margin_top(4);
        let can_launch = state
            .channels
            .get(&message.channel_id)
            .is_some_and(|channel| hosts_activities(channel.kind))
            && (guild_id.is_none()
                || state.can(message.channel_id, kc_state::permissions::USE_EMBEDDED_ACTIVITIES));
        self.fill_game_invite(&card, application, message.channel_id, guild_id, can_launch);
        GAME_INVITES.with_borrow_mut(|cards| {
            cards.retain(|(_, id, card)| *id != message.id && card.upgrade().is_some());
            cards.push((message.channel_id, message.id, card.downgrade()));
        });
        // Keep what it knows of the app for the call's tiles and the shelf.
        APPS.with_borrow_mut(|apps| {
            if !matches!(apps.get(&application.id), Some(Some(_))) && !application.name.is_empty() {
                apps.insert(application.id, Some((application.name.clone(), application.icon.clone())));
            }
        });
        Some(card.upcast())
    }

    fn fill_game_invite(
        self: &Rc<Self>,
        card: &gtk::Box,
        application: &kc_state::MessageApplication,
        channel_id: Snowflake,
        guild_id: Option<Snowflake>,
        can_launch: bool,
    ) {
        clear_box(card);
        let running = running_in(channel_id)
            .into_iter()
            .filter(|instance| instance.application_id == application.id)
            .max_by_key(|instance| instance.people().len());
        let me = self
            .with_session(|session| session.user.as_ref().map(|user| user.id))
            .flatten();
        let session_id = self
            .active()
            .and_then(|(account, ..)| crate::session::session_id(account));
        let mine = running
            .as_ref()
            .is_some_and(|instance| instance.has(me, session_id.as_deref()));
        let action = InviteAction::pick(running.as_ref(), mine, can_launch);

        let header = gtk::Label::new(Some("Game Invitation"));
        header.add_css_class("caption-heading");
        header.add_css_class("dim-label");
        header.set_xalign(0.0);
        card.append(&header);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let icon = gtk::Image::new();
        icon.set_pixel_size(56);
        icon.add_css_class("kc-app-invite-icon");
        icon.set_overflow(gtk::Overflow::Hidden);
        match &application.icon {
            Some(hash) => self.images.set_image(&icon, &cdn::app_icon(application.id, hash, 128)),
            None => icon.set_icon_name(Some(crate::widgets::first_icon(&[
                "applications-games-symbolic",
                "input-gaming-symbolic",
            ]))),
        }
        row.append(&icon);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        let name = if application.name.is_empty() {
            app_name(application.id).unwrap_or_else(|| "Activity".to_owned())
        } else {
            application.name.clone()
        };
        let title = gtk::Label::new(Some(&name));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.append(&title);
        let info = match &running {
            None => action.ended_text().to_owned(),
            Some(instance) => format!("{} playing", instance.people().len()),
        };
        let info = gtk::Label::new(Some(&info));
        info.add_css_class("caption");
        info.set_xalign(0.0);
        info.set_wrap(true);
        text.append(&info);
        row.append(&text);
        card.append(&row);

        let button = gtk::Button::with_label(action.label());
        button.add_css_class("kc-app-invite-play");
        button.set_hexpand(true);
        match action {
            InviteAction::CannotLaunch => {
                button.set_sensitive(false);
                button.set_tooltip_text(Some("You cannot launch an activity here"));
            }
            InviteAction::Joined => button.set_sensitive(false),
            InviteAction::Launch | InviteAction::Join => {
                let app = self.clone();
                let application_id = application.id;
                button.connect_clicked(move |button| {
                    if !app.can_show_activities() {
                        return;
                    }
                    button.set_sensitive(false);
                    if action == InviteAction::Launch {
                        app.launch_activity(application_id, (channel_id, guild_id));
                    } else {
                        app.join_activity(application_id, (channel_id, guild_id));
                    }
                });
            }
        }
        card.append(&button);
    }

    /// An Activity started, changed or ended in `channel_id`: its Game
    /// Invitation cards show Play, Join or Joined again.
    fn refresh_game_invites(self: &Rc<Self>, channel_id: Snowflake) {
        let messages: Vec<Snowflake> = GAME_INVITES.with_borrow_mut(|cards| {
            cards.retain(|(_, _, card)| card.upgrade().is_some());
            cards
                .iter()
                .filter(|(channel, ..)| *channel == channel_id)
                .map(|(_, message, _)| *message)
                .collect()
        });
        for message in messages {
            self.message_updated(channel_id, message);
        }
    }
}

#[cfg(all(not(any(windows, target_os = "macos")), feature = "activities"))]
#[path = "activity_webkit.rs"]
mod shown;
#[cfg(windows)]
#[path = "activity_webview2.rs"]
mod shown;
#[cfg(target_os = "macos")]
#[path = "activity_wkwebview.rs"]
mod shown;

#[cfg(any(windows, target_os = "macos", feature = "activities"))]
mod frame {
    //! The window an Activity runs in, and the SDK's RPC.

    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::rc::{Rc, Weak};

    use gtk::glib;
    use kc_core::Snowflake;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use serde_json::{Value, json};


    use super::shown::Shown;
    use super::{Instance, app_name};
    use crate::session::AccountId;
    use crate::shell::AppState;

    /// RPC error codes the SDK knows.
    const INVALID_COMMAND: u64 = 4002;
    const INVALID_CHANNEL: u64 = 4005;
    const OAUTH2_ERROR: u64 = 5000;
    /// The page is told to go: a normal close.
    const CLOSE_NORMAL: u64 = 1000;

    pub(super) struct Frame {
        app: Weak<AppState>,
        account: AccountId,
        instance: RefCell<Instance>,
        name: String,
        frame_id: String,
        pub(super) shown: Shown,
        /// The parent page, once built, to load again on Reload with Mods.
        page: RefCell<Option<String>>,
        subscriptions: RefCell<HashSet<String>>,
        talk: Rc<Talk>,
        /// Gone from the instance (the gateway said so): no leave to send.
        gone: Cell<bool>,
    }

    thread_local! {
        /// Open windows, by launch id.
        static FRAMES: RefCell<HashMap<String, Rc<Frame>>> = RefCell::new(HashMap::new());
    }

    /// Opens, refreshes or closes `instance`'s window as this session joins
    /// or leaves it.
    pub(super) fn update(app: &Rc<AppState>, account: AccountId, instance: Instance, mine: bool) {
        let open = FRAMES.with_borrow(|frames| frames.get(&instance.launch_id).cloned());
        match (open, mine) {
            (Some(frame), true) => frame.participants_changed(instance),
            (Some(frame), false) => {
                frame.gone.set(true);
                frame.shown.close();
            }
            (None, true) if super::just_left(&instance.launch_id) => {
                tracing::info!(launch = %instance.launch_id, "activity still lists us after we left; not reopening");
            }
            (None, true) => open_frame(app, account, instance),
            (None, false) => {}
        }
    }

    /// Saves a picture of `launch_id`'s window, or says why there is none.
    pub(super) fn picture(app: &Rc<AppState>, launch_id: &str, path: &std::path::Path) -> Result<(), String> {
        let frame = FRAMES.with_borrow(|frames| frames.get(launch_id).cloned()).ok_or("its window is gone")?;
        #[cfg(target_os = "macos")]
        {
            let _ = app;
            frame.shown.picture(path)
        }
        #[cfg(not(target_os = "macos"))]
        crate::app::save_window_png(&frame.shown.parent(app), path)
    }

    /// Brings `launch_id`'s window to the front.
    pub(super) fn present(launch_id: &str) {
        if let Some(frame) = FRAMES.with_borrow(|frames| frames.get(launch_id).cloned()) {
            frame.shown.present();
        }
    }

    fn open_frame(app: &Rc<AppState>, account: AccountId, instance: Instance) {
        let name = app_name(instance.application_id).unwrap_or_else(|| "Activity".to_owned());
        tracing::info!(app = %instance.application_id, launch = %instance.launch_id, %name, "opening an activity");
        let slot: Rc<RefCell<Weak<Frame>>> = Rc::default();
        let Some(shown) = Shown::open(app, &name, instance.application_id, slot.clone()) else {
            app.set_status("The Activity's window could not be opened, so you left it");
            app.leave_activity(account, &instance);
            return;
        };
        let frame = Rc::new(Frame {
            app: Rc::downgrade(app),
            account,
            instance: RefCell::new(instance.clone()),
            name,
            frame_id: glib::uuid_string_random().to_string(),
            shown,
            page: RefCell::new(None),
            subscriptions: RefCell::new(HashSet::new()),
            talk: Rc::default(),
            gone: Cell::new(false),
        });
        FRAMES.with_borrow_mut(|frames| {
            frames.insert(instance.launch_id.clone(), frame.clone());
        });

        *slot.borrow_mut() = Rc::downgrade(&frame);
        frame.shown.present();

        // The proxy ticket lets the Activity's servers know who is asking;
        // it was asked for before the launch.
        let (application_id, channel_id) = (instance.application_id, instance.channel_id);
        let weak = Rc::downgrade(&frame);
        super::take_ticket(
            app,
            application_id,
            channel_id,
            move |_, ticket| {
                let Some(frame) = weak.upgrade() else {
                    return;
                };
                let dark = adw::StyleManager::default().is_dark();
                let page = host_page(
                    &frame.instance.borrow(),
                    ticket.as_deref(),
                    &frame.frame_id,
                    dark,
                );
                frame.shown.load(&page);
                frame.page.replace(Some(page));
            },
        );
    }

    /// The parent page: the Activity in a frame, as the official client
    /// frames it, and the bridge for its messages.
    pub(super) fn host_page(
        instance: &Instance,
        ticket: Option<&str>,
        frame_id: &str,
        dark: bool,
    ) -> String {
        let id = instance.application_id.to_string();
        let origin = format!("https://{id}.discordsays.com");
        let mut params: Vec<(&str, String)> = vec![
            (
                "instance_id",
                if instance.composite_id.is_empty() {
                    instance.launch_id.clone()
                } else {
                    instance.composite_id.clone()
                },
            ),
            ("location_id", instance.location_id.clone()),
            ("launch_id", instance.launch_id.clone()),
        ];
        // The frame URL's parameters in the web client's order and with its
        // values (capture `14-activities`): the appearance settings it
        // passes on, at their defaults, then the ticket and where it runs.
        for (name, value) in [
            ("referrer_id", "undefined"),
            ("custom_id", "undefined"),
            ("theme", if dark { "darker" } else { "light" }),
            ("ui_density", "default"),
            ("message_display_compact", "false"),
            ("font_scale", "100"),
            ("reduced_motion", "false"),
            ("high_contrast", "false"),
            ("forced_colors", "false"),
            ("underline_links", "false"),
            ("hide_personal_information", "false"),
        ] {
            params.push((name, value.to_owned()));
        }
        if let Some(ticket) = ticket {
            params.push(("discord_proxy_ticket", ticket.to_owned()));
        }
        if let Some(guild) = instance.guild_id {
            params.push(("guild_id", guild.to_string()));
        }
        params.push(("channel_id", instance.channel_id.to_string()));
        params.push(("frame_id", frame_id.to_owned()));
        params.push(("platform", "desktop".to_owned()));
        params.push(("discord_shim", "1".to_owned()));
        let query = params
            .iter()
            .map(|(name, value)| format!("{name}={}", glib::Uri::escape_string(value, None, false)))
            .collect::<Vec<_>>()
            .join("&");
        // The frame's hello carries what it always did: where it runs, not
        // the appearance settings.
        let hello: serde_json::Map<String, Value> = params
            .iter()
            .filter(|(name, _)| {
                matches!(
                    *name,
                    "instance_id"
                        | "location_id"
                        | "launch_id"
                        | "theme"
                        | "discord_proxy_ticket"
                        | "guild_id"
                        | "channel_id"
                        | "frame_id"
                        | "platform"
                )
            })
            .map(|(name, value)| ((*name).to_owned(), Value::String(value.clone())))
            .collect();
        // JSON for the script, with `<` escaped so nothing can close the tag.
        let js = |value: Value| value.to_string().replace('<', "\\u003c");
        let origin_js = js(json!(origin));
        let id_js = js(json!(id));
        let src_js = js(json!(format!("{origin}/?{query}")));
        let hello_js = js(Value::Object(hello));
        format!(
            r#"<!doctype html>
<html><head><meta charset="utf-8">
<style>
html, body {{ margin: 0; height: 100%; overflow: hidden; background: #000; }}
iframe {{ border: 0; width: 100%; height: 100%; display: block; }}
</style></head>
<body>
<iframe id="frame" sandbox="allow-pointer-lock allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox"
  allow="autoplay; encrypted-media; fullscreen" referrerpolicy="origin"></iframe>
<script>
const ORIGIN = {origin_js};
const ID = {id_js};
const frame = document.getElementById("frame");
let peer = ORIGIN;
function allowed(origin) {{
  try {{
    const host = new URL(origin).hostname;
    return host === ID + ".discordsays.com"
      || (host.startsWith(ID + "--") && host.endsWith(".discordsays.com"));
  }} catch (_) {{ return false; }}
}}
window.addEventListener("message", (event) => {{
  if (event.source !== frame.contentWindow || !allowed(event.origin)) return;
  peer = event.origin;
  window.webkit.messageHandlers.kubecord.postMessage(JSON.stringify(event.data));
}});
window.kcDeliver = (message) => frame.contentWindow.postMessage(message, peer);
frame.addEventListener("load", () => frame.contentWindow.postMessage([3, {hello_js}], ORIGIN));
frame.src = {src_js};
</script>
</body></html>"#
        )
    }

    /// What the Activity asked for and has no answer to yet, for the log: one
    /// that stays black is mostly waiting for something. Names only, never
    /// what was said: there are login codes among it.
    #[derive(Default)]
    pub(super) struct Talk {
        waiting: RefCell<Vec<(String, Value, std::time::Instant)>>,
        told: Cell<u32>,
    }

    impl Talk {
        /// So many lines for one Activity: some ask all the time.
        const MOST: u32 = 80;
        const LATE: std::time::Duration = std::time::Duration::from_secs(8);

        fn may_tell(&self) -> bool {
            self.told.set(self.told.get().saturating_add(1));
            self.told.get() <= Self::MOST
        }

        fn started(&self) {
            self.waiting.borrow_mut().clear();
            self.told.set(0);
        }

        fn asked(self: &Rc<Self>, cmd: &str, evt: Option<&str>, nonce: &Value) {
            if self.may_tell() {
                tracing::info!(cmd = %name(cmd), evt = %name(evt.unwrap_or_default()), "the activity asks");
            }
            self.waiting.borrow_mut().push((cmd.to_owned(), nonce.clone(), std::time::Instant::now()));
            let (talk, nonce) = (Rc::downgrade(self), nonce.clone());
            glib::timeout_add_local_once(Self::LATE, move || {
                let Some(talk) = talk.upgrade() else { return };
                if let Some((cmd, ..)) = talk.waiting.borrow().iter().find(|(_, of, _)| *of == nonce) {
                    tracing::warn!(cmd = %name(cmd), "the activity has had no answer for 8 s");
                }
            });
        }

        fn answered(&self, cmd: &str, nonce: &Value, error: Option<u64>) {
            let since = {
                let mut waiting = self.waiting.borrow_mut();
                waiting.iter().position(|(_, of, _)| of == nonce).map(|at| waiting.remove(at).2)
            };
            let after_ms = since.map_or(0, |since| since.elapsed().as_millis() as u64);
            match error {
                Some(code) => tracing::warn!(cmd = %name(cmd), code, after_ms, "the activity is refused"),
                // The quick ones are as expected.
                None if after_ms >= 100 && self.may_tell() => tracing::info!(cmd = %name(cmd), after_ms, "the activity is answered"),
                None => {}
            }
        }
    }

    /// A command's name as the log may have it: it comes from a website.
    fn name(cmd: &str) -> String {
        cmd.chars().filter(|sign| sign.is_ascii_uppercase() || *sign == '_').take(60).collect()
    }

    impl Frame {
        fn app(&self) -> Option<Rc<AppState>> {
            self.app.upgrade()
        }

        /// Posts `[opcode, payload]` to the Activity.
        fn post(&self, opcode: u64, payload: Value) {
            let message = json!([opcode, payload]).to_string();
            self.shown
                .run(&format!("window.kcDeliver && window.kcDeliver({message});"));
        }

        fn reply(&self, cmd: &str, nonce: &Value, data: Value) {
            self.talk.answered(cmd, nonce, None);
            self.post(
                1,
                json!({ "cmd": cmd, "data": data, "evt": null, "nonce": nonce }),
            );
        }

        fn error(&self, cmd: &str, nonce: &Value, code: u64, message: &str) {
            self.talk.answered(cmd, nonce, Some(code));
            self.post(
                1,
                json!({ "cmd": cmd, "evt": "ERROR", "data": { "code": code, "message": message }, "nonce": nonce }),
            );
        }

        fn dispatch(&self, evt: &str, data: Value) {
            if self.subscriptions.borrow().contains(evt) {
                self.post(
                    1,
                    json!({ "cmd": "DISPATCH", "evt": evt, "data": data, "nonce": null }),
                );
            }
        }

        /// A message from the Activity, as the page forwarded it.
        pub(super) fn received(self: &Rc<Self>, text: &str) {
            let Ok(Value::Array(message)) = serde_json::from_str::<Value>(text) else {
                return;
            };
            let payload = message.get(1).cloned().unwrap_or(Value::Null);
            match message.first().and_then(Value::as_u64) {
                Some(0) => self.handshake(&payload),
                Some(1) => {
                    let cmd = payload["cmd"].as_str().unwrap_or_default().to_owned();
                    let nonce = payload["nonce"].clone();
                    self.talk.asked(&cmd, payload["evt"].as_str(), &nonce);
                    self.command(
                        &cmd,
                        payload["args"].clone(),
                        payload["evt"].as_str(),
                        nonce,
                    );
                }
                Some(2) => {
                    let code = payload["code"].as_u64().unwrap_or(CLOSE_NORMAL);
                    tracing::info!(code, "the activity closes itself");
                    if code != CLOSE_NORMAL
                        && let (Some(app), Some(why)) = (self.app(), payload["message"].as_str())
                    {
                        app.set_status(&format!("{} closed: {why}", self.name));
                    }
                    self.shown.close();
                }
                _ => {}
            }
        }

        fn handshake(&self, payload: &Value) {
            self.talk.started();
            let app_id = self.instance.borrow().application_id.to_string();
            tracing::info!(
                known_frame = payload["frame_id"].as_str() == Some(self.frame_id.as_str()),
                known_app = payload["client_id"].as_str() == Some(app_id.as_str()),
                "the activity says hello"
            );
            if payload["frame_id"].as_str() != Some(self.frame_id.as_str()) {
                self.post(
                    2,
                    json!({ "code": 1003, "message": "Unrecognized iframe ID" }),
                );
                return;
            }
            if payload["client_id"].as_str() != Some(app_id.as_str()) {
                self.post(2, json!({ "code": 4001, "message": "Invalid Origin" }));
                return;
            }
            let user = self.app().and_then(|app| {
                app.with_session(|session| session.user.as_ref().map(user_json))
                    .flatten()
            });
            let mut data = json!({
                "v": 1,
                "config": {
                    "cdn_host": "cdn.discordapp.com",
                    "api_endpoint": "//discord.com/api",
                    "environment": "production",
                },
            });
            if let Some(user) = user {
                data["user"] = user;
            }
            self.post(
                1,
                json!({ "cmd": "DISPATCH", "evt": "READY", "data": data, "nonce": null }),
            );
        }

        fn command(self: &Rc<Self>, cmd: &str, args: Value, evt: Option<&str>, nonce: Value) {
            let Some(app) = self.app() else {
                return;
            };
            match cmd {
                "AUTHORIZE" => self.authorize(&app, args, nonce),
                "AUTHENTICATE" => self.authenticate(&app, args, nonce),
                "GET_CHANNEL" => {
                    let channel = args["channel_id"]
                        .as_str()
                        .and_then(|id| id.parse::<Snowflake>().ok())
                        .unwrap_or(self.instance.borrow().channel_id);
                    match channel_json(&app, channel) {
                        Some(data) => self.reply(cmd, &nonce, data),
                        None => self.error(cmd, &nonce, INVALID_CHANNEL, "Unknown channel"),
                    }
                }
                "GET_ACTIVITY_INSTANCE_CONNECTED_PARTICIPANTS" => {
                    let people = participants_json(&app, &self.instance.borrow());
                    self.reply(cmd, &nonce, json!({ "participants": people }));
                }
                "GET_CHANNEL_PERMISSIONS" => {
                    let channel = self.instance.borrow().channel_id;
                    let granted = app
                        .with_session(|session| {
                            session.store.read(|state| state.permissions_in(channel))
                        })
                        .unwrap_or(0);
                    self.reply(cmd, &nonce, json!({ "permissions": granted.to_string() }));
                }
                "SUBSCRIBE" | "UNSUBSCRIBE" => {
                    let event = evt.unwrap_or_default().to_owned();
                    if cmd == "SUBSCRIBE" {
                        self.subscriptions.borrow_mut().insert(event.clone());
                    } else {
                        self.subscriptions.borrow_mut().remove(&event);
                    }
                    self.reply(cmd, &nonce, json!({ "evt": event }));
                }
                "SET_ACTIVITY" => {
                    // The activity as Discord sets it: named after the app,
                    // "Playing" unless the app said otherwise (the SDK
                    // rejects a reply without both).
                    let mut activity = args["activity"].clone();
                    if !activity.is_object() {
                        activity = json!({});
                    }
                    if activity["name"].as_str().is_none() {
                        activity["name"] = json!(self.name);
                    }
                    if activity["type"].as_u64().is_none() {
                        activity["type"] = json!(0);
                    }
                    activity["application_id"] =
                        json!(self.instance.borrow().application_id.to_string());
                    self.reply(cmd, &nonce, activity);
                }
                "SET_CONFIG" => self.reply(cmd, &nonce, args),
                "CAPTURE_LOG" => {
                    tracing::debug!(activity = %self.name, level = %args["level"], message = %args["message"], "activity log");
                    self.reply(cmd, &nonce, Value::Null);
                }
                "ENCOURAGE_HW_ACCELERATION" => self.reply(cmd, &nonce, json!({ "enabled": true })),
                "GET_PLATFORM_BEHAVIORS" => self.reply(cmd, &nonce, json!({})),
                "USER_SETTINGS_GET_LOCALE" => {
                    self.reply(cmd, &nonce, json!({ "locale": locale() }))
                }
                "SET_ORIENTATION_LOCK_STATE" | "OPEN_INVITE_DIALOG" | "SEND_ANALYTICS_EVENT" => {
                    self.reply(cmd, &nonce, Value::Null)
                }
                "OPEN_EXTERNAL_LINK" => {
                    let url = args["url"].as_str().unwrap_or_default();
                    let opened = url.starts_with("https://") || url.starts_with("http://");
                    if opened {
                        crate::widgets::open_uri(Some(&self.shown.parent(&app)), url);
                    }
                    self.reply(cmd, &nonce, json!({ "opened": opened }));
                }
                "GET_SKUS" | "GET_SKUS_EMBEDDED" => self.reply(cmd, &nonce, json!({ "skus": [] })),
                "GET_ENTITLEMENTS" | "GET_ENTITLEMENTS_EMBEDDED" => {
                    self.reply(cmd, &nonce, json!({ "entitlements": [] }));
                }
                "REQUEST_PROXY_TICKET_REFRESH" => {
                    let Some((_, http, _)) = app.active() else {
                        return;
                    };
                    let (application_id, channel_id) = {
                        let instance = self.instance.borrow();
                        (instance.application_id, instance.channel_id)
                    };
                    let frame = Rc::downgrade(self);
                    crate::video_setup::spawn_local(
                        &app,
                        async move { http.activity_proxy_ticket(application_id, channel_id).await },
                        move |_, result| {
                            let Some(frame) = frame.upgrade() else {
                                return;
                            };
                            match result {
                                Ok(Some(ticket)) => frame.reply(
                                    "REQUEST_PROXY_TICKET_REFRESH",
                                    &nonce,
                                    json!({ "ticket": ticket }),
                                ),
                                _ => frame.error(
                                    "REQUEST_PROXY_TICKET_REFRESH",
                                    &nonce,
                                    OAUTH2_ERROR,
                                    "No ticket",
                                ),
                            }
                        },
                    );
                }
                _ => {
                    self.error(cmd, &nonce, INVALID_COMMAND, "Unsupported command");
                }
            }
        }

        /// AUTHORIZE: an OAuth2 code for the Activity, granted silently when
        /// it asks so (`prompt: none`) and the account already agreed, and
        /// otherwise after asking.
        fn authorize(self: &Rc<Self>, app: &Rc<AppState>, args: Value, nonce: Value) {
            const CMD: &str = "AUTHORIZE";
            let (application_id, guild_id, channel_id) = {
                let instance = self.instance.borrow();
                (
                    instance.application_id,
                    instance.guild_id,
                    instance.channel_id,
                )
            };
            if args["client_id"].as_str() != Some(application_id.to_string().as_str()) {
                self.error(
                    CMD,
                    &nonce,
                    OAUTH2_ERROR,
                    "client_id does not match this Activity",
                );
                return;
            }
            if args["response_type"] == "token" || !args["redirect_uri"].is_null() {
                self.error(
                    CMD,
                    &nonce,
                    OAUTH2_ERROR,
                    "Unsupported authorization request",
                );
                return;
            }
            let scopes: Vec<String> = match (&args["scope"], &args["scopes"]) {
                (Value::Array(list), _) | (_, Value::Array(list)) => list
                    .iter()
                    .filter_map(|scope| scope.as_str().map(str::to_owned))
                    .collect(),
                (Value::String(text), _) | (_, Value::String(text)) => {
                    text.split_whitespace().map(str::to_owned).collect()
                }
                _ => Vec::new(),
            };
            let mut query = vec![
                ("client_id".to_owned(), application_id.to_string()),
                ("response_type".to_owned(), "code".to_owned()),
                ("scope".to_owned(), scopes.join(" ")),
            ];
            // `state` goes even when empty (`state=`), as the web client
            // sends it (capture `14-activities`).
            query.push((
                "state".to_owned(),
                args["state"].as_str().unwrap_or_default().to_owned(),
            ));
            for name in ["code_challenge", "code_challenge_method", "nonce"] {
                if let Some(value) = args[name].as_str() {
                    query.push((name.to_owned(), value.to_owned()));
                }
            }
            let silent = args["prompt"] == "none";
            // The integration type the SDK asked for, else a user install:
            // named on the preview's query and in the grant's body, but not
            // on the grant's query (capture `14-activities`).
            let integration_type = args["integration_type"].as_u64().unwrap_or(1);
            let Some((_, http, _)) = app.active() else {
                return;
            };
            let mut preview_pairs = query.clone();
            preview_pairs.push(("integration_type".to_owned(), integration_type.to_string()));
            let preview_query = encode(&preview_pairs);
            let preview_http = http.clone();
            let frame = Rc::downgrade(self);
            crate::video_setup::spawn_local(
                app,
                async move { preview_http.oauth2_authorize_preview(&preview_query).await },
                move |app, preview| {
                    let Some(frame) = frame.upgrade() else {
                        return;
                    };
                    let preview = match preview {
                        Ok(preview) => preview,
                        Err(error) => {
                            frame.error(CMD, &nonce, OAUTH2_ERROR, &error.to_string());
                            return;
                        }
                    };
                    let channel_type = app
                        .with_session(|session| {
                            session.store.read(|state| {
                                state
                                    .channels
                                    .get(&channel_id)
                                    .map(|channel| channel.kind.as_u8())
                            })
                        })
                        .flatten()
                        .unwrap_or(2);
                    let body = json!({
                        "authorize": true,
                        "integration_type": integration_type,
                        "location_context": {
                            "guild_id": guild_id.map_or_else(|| "10000".to_owned(), |guild| guild.to_string()),
                            "channel_id": channel_id.to_string(),
                            "channel_type": channel_type,
                        },
                    });
                    let grant = {
                        let frame = Rc::downgrade(&frame);
                        let app = app.clone();
                        let nonce = nonce.clone();
                        move || {
                            let query = encode(&query);
                            let frame = frame.clone();
                            let nonce = nonce.clone();
                            crate::video_setup::spawn_local(
                                &app,
                                async move { http.oauth2_authorize(&query, &body).await },
                                move |_, answer| {
                                    let Some(frame) = frame.upgrade() else {
                                        return;
                                    };
                                    let location = answer
                                        .as_ref()
                                        .ok()
                                        .and_then(|answer| {
                                            answer["location"].as_str().or(answer["url"].as_str())
                                        })
                                        .unwrap_or_default()
                                        .to_owned();
                                    match (answer, query_param(&location, "code")) {
                                        (Ok(_), Some(code)) => {
                                            frame.reply(CMD, &nonce, json!({ "code": code }))
                                        }
                                        (Ok(_), None) => {
                                            let why = query_param(&location, "error_description")
                                                .or_else(|| query_param(&location, "error"))
                                                .unwrap_or_else(|| "No code was given".to_owned());
                                            frame.error(CMD, &nonce, OAUTH2_ERROR, &why);
                                        }
                                        (Err(error), _) => frame.error(
                                            CMD,
                                            &nonce,
                                            OAUTH2_ERROR,
                                            &error.to_string(),
                                        ),
                                    }
                                },
                            );
                        }
                    };
                    // Development aid: consent given without asking.
                    let automatic = std::env::var_os("KUBECORD_ACTIVITY_AUTHORIZE").is_some();
                    if automatic || (silent && preview["authorized"] == true) {
                        grant();
                        return;
                    }
                    let app_name = preview["application"]["name"]
                        .as_str()
                        .map_or_else(|| frame.name.clone(), str::to_owned);
                    let dialog = adw::AlertDialog::new(
                        Some(&format!("Authorize {app_name}?")),
                        Some(&consent_text(&scopes)),
                    );
                    dialog.add_response("cancel", "Cancel");
                    dialog.add_response("authorize", "Authorize");
                    dialog.set_response_appearance("authorize", adw::ResponseAppearance::Suggested);
                    dialog.set_default_response(Some("authorize"));
                    dialog.set_close_response("cancel");
                    let declined = Rc::downgrade(&frame);
                    let grant = RefCell::new(Some(grant));
                    dialog.connect_response(None, move |_, response| {
                        if response == "authorize" {
                            if let Some(grant) = grant.borrow_mut().take() {
                                grant();
                            }
                        } else if let Some(frame) = declined.upgrade() {
                            frame.error(CMD, &nonce, OAUTH2_ERROR, "User declined authorization");
                        }
                    });
                    dialog.present(Some(&frame.shown.parent(&app)));
                },
            );
        }

        /// AUTHENTICATE: checks the Activity's token is for this account and
        /// app, and tells it who that is.
        fn authenticate(self: &Rc<Self>, app: &Rc<AppState>, args: Value, nonce: Value) {
            const CMD: &str = "AUTHENTICATE";
            let Some(token) = args["access_token"].as_str().map(str::to_owned) else {
                self.error(CMD, &nonce, OAUTH2_ERROR, "No access token");
                return;
            };
            let application_id = self.instance.borrow().application_id.to_string();
            let me = app
                .with_session(|session| session.user.as_ref().map(|user| user.id.to_string()))
                .flatten();
            let Some((_, http, _)) = app.active() else {
                return;
            };
            let frame = Rc::downgrade(self);
            let checked = token.clone();
            crate::video_setup::spawn_local(
                app,
                async move { http.oauth2_me(&checked).await },
                move |_, answer| {
                    let Some(frame) = frame.upgrade() else {
                        return;
                    };
                    let answer = match answer {
                        Ok(answer) => answer,
                        Err(error) => {
                            frame.error(CMD, &nonce, OAUTH2_ERROR, &error.to_string());
                            return;
                        }
                    };
                    if answer["application"]["id"].as_str() != Some(application_id.as_str())
                        || answer["user"]["id"].as_str() != me.as_deref()
                    {
                        frame.error(
                            CMD,
                            &nonce,
                            OAUTH2_ERROR,
                            "The token is not for this Activity and account",
                        );
                        return;
                    }
                    frame.reply(
                        CMD,
                        &nonce,
                        json!({
                            "access_token": token,
                            "user": without_nulls(&answer["user"]),
                            "scopes": answer["scopes"],
                            "expires": answer["expires"],
                            "application": without_nulls(&answer["application"]),
                        }),
                    );
                },
            );
        }

        /// Reads the mods again (files and switches) and reloads the
        /// Activity with them.
        pub(super) fn reload_with_mods(&self) {
            let Some(app) = self.app() else {
                return;
            };
            let application_id = self.instance.borrow().application_id;
            self.shown
                .set_mods(&app.capture.borrow().enabled_activity_mods, application_id);
            if let Some(page) = self.page.borrow().as_deref() {
                self.subscriptions.borrow_mut().clear();
                self.shown.load(page);
            }
        }

        /// The instance changed (someone joined or left).
        fn participants_changed(&self, instance: Instance) {
            let changed = *self.instance.borrow() != instance;
            *self.instance.borrow_mut() = instance;
            if changed && let Some(app) = self.app() {
                let people = participants_json(&app, &self.instance.borrow());
                self.dispatch(
                    "ACTIVITY_INSTANCE_PARTICIPANTS_UPDATE",
                    json!({ "participants": people }),
                );
            }
        }

        /// The window is going: leave the instance (unless it already let
        /// us go) and forget the frame.
        pub(super) fn closed(&self) {
            let instance = self.instance.borrow().clone();
            FRAMES.with_borrow_mut(|frames| {
                frames.remove(&instance.launch_id);
            });
            if self.gone.get() {
                tracing::info!(launch = %instance.launch_id, "activity window closed: the instance let us go");
                return;
            }
            if let Some(app) = self.app() {
                app.leave_activity(self.account, &instance);
            }
        }
    }

    /// A user as the SDK reads one: no null fields (its schema allows a
    /// missing avatar, not a null one, and READY never resolves on null).
    fn user_json(user: &kc_state::User) -> Value {
        let mut out = json!({
            "id": user.id.to_string(),
            "username": user.username,
            "discriminator": user.discriminator.clone().unwrap_or_else(|| "0".to_owned()),
            "bot": user.bot.unwrap_or(false),
            "flags": 0,
            "premium_type": user.premium_type.unwrap_or(0),
        });
        if let Some(name) = &user.global_name {
            out["global_name"] = json!(name);
        }
        if let Some(avatar) = &user.avatar {
            out["avatar"] = json!(avatar);
        }
        out
    }

    fn without_nulls(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(_, value)| !value.is_null())
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn participants_json(app: &Rc<AppState>, instance: &Instance) -> Vec<Value> {
        let guild = instance.guild_id;
        app.with_session(|session| {
            session.store.read(|state| {
                instance
                    .people()
                    .into_iter()
                    .filter_map(|id| {
                        let user = state.users.get(&id)?;
                        let mut person = user_json(user);
                        person["public_flags"] = json!(0);
                        if let Some(nick) =
                            guild.and_then(|guild| state.member(guild, id)?.nick.clone())
                        {
                            person["nickname"] = json!(nick);
                        }
                        Some(person)
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
    }

    fn channel_json(app: &Rc<AppState>, channel_id: Snowflake) -> Option<Value> {
        app.with_session(|session| {
            session.store.read(|state| {
                let channel = state.channels.get(&channel_id)?;
                let guild = channel.guild_id;
                let voice_states: Vec<Value> = state
                    .voice_states
                    .values()
                    .filter(|voice| voice.channel_id == Some(channel_id))
                    .filter_map(|voice| {
                        let user = state.users.get(&voice.user_id)?;
                        Some(json!({
                            "mute": voice.mute,
                            "nick": state.display_name(guild, user),
                            "user": user_json(user),
                            "voice_state": {
                                "mute": voice.mute,
                                "deaf": voice.deaf,
                                "self_mute": voice.self_mute,
                                "self_deaf": voice.self_deaf,
                                "suppress": false,
                            },
                            "volume": 100,
                        }))
                    })
                    .collect();
                let mut out = json!({
                    "id": channel_id.to_string(),
                    "type": channel.kind.as_u8(),
                    "voice_states": voice_states,
                    "messages": [],
                });
                if let Some(guild) = guild {
                    out["guild_id"] = json!(guild.to_string());
                }
                // A DM has no name of its own: the one the client shows.
                out["name"] = json!(
                    channel
                        .name
                        .clone()
                        .unwrap_or_else(|| state.channel_title(channel))
                );
                if let Some(topic) = &channel.topic {
                    out["topic"] = json!(topic);
                }
                if let Some(position) = channel.position {
                    out["position"] = json!(position);
                }
                Some(out)
            })
        })
        .flatten()
    }

    /// The language Kubecord runs in, as a Discord locale (`en-US`).
    fn locale() -> String {
        glib::language_names()
            .iter()
            .map(|name| {
                name.split(['.', '@'])
                    .next()
                    .unwrap_or_default()
                    .replace('_', "-")
            })
            .find(|name| name.contains('-'))
            .unwrap_or_else(|| "en-US".to_owned())
    }

    fn encode(pairs: &[(String, String)]) -> String {
        pairs
            .iter()
            .map(|(name, value)| format!("{name}={}", glib::Uri::escape_string(value, None, false)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// A query parameter of `url`, decoded.
    pub(super) fn query_param(url: &str, name: &str) -> Option<String> {
        let query = url.split_once('?')?.1.split('#').next()?;
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| {
                glib::Uri::unescape_string(&value.replace('+', " "), None::<&str>)
                    .map_or_else(|| value.to_owned(), |value| value.to_string())
            })
        })
    }

    /// What the Activity will be allowed to do, for the consent prompt.
    fn consent_text(scopes: &[String]) -> String {
        let lines: Vec<String> = scopes
            .iter()
            .map(|scope| {
                match scope.as_str() {
                    "identify" => "Know your username, avatar and banner",
                    "email" => "Know your email address",
                    "guilds" => "Know which servers you are in",
                    "guilds.members.read" => "Read your nickname, avatar and roles in servers",
                    "rpc.activities.write" => "Show what you are doing in it on your profile",
                    "rpc.voice.read" => "Know who is talking in the call",
                    "applications.commands" => "Use its commands",
                    "relationships.read" => "Know who your friends are",
                    other => other,
                }
                .to_owned()
            })
            .map(|line| format!("• {line}"))
            .collect();
        if lines.is_empty() {
            "It asks to know who you are.".to_owned()
        } else {
            format!("It will be able to:\n{}", lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_update_reads_the_instance() {
        let data = json!({
            "application_id": "1211781489931452447",
            "launch_id": "1577",
            "composite_instance_id": "i-1577-gc-10-20",
            "location": {"id": "gc-10-20", "kind": "gc", "channel_id": "20", "guild_id": "10"},
            "participants": [
                {"user_id": "5", "session_id": "abc", "nonce": "1"},
                {"user_id": "5", "session_id": "def", "nonce": "2"},
                {"user_id": "6", "session_id": "ghi", "nonce": "3"},
            ],
        });
        let instance = Instance::from_update(&data).unwrap();
        assert_eq!(instance.application_id, Snowflake::new(1211781489931452447));
        assert_eq!(instance.channel_id, Snowflake::new(20));
        assert_eq!(instance.guild_id, Some(Snowflake::new(10)));
        assert_eq!(instance.location_id, "gc-10-20");
        assert!(instance.has(Some(Snowflake::new(5)), Some("def")));
        // Another session of the same account is not this one.
        assert!(!instance.has(Some(Snowflake::new(5)), Some("zzz")));
        assert_eq!(instance.people().len(), 2);
    }

    #[test]
    fn the_shelf_keeps_desktop_activities_in_order() {
        let shelf = json!({
            "activities": [
                {"application_id": "2", "shelf_rank": 5, "client_platform_config": {"web": {"release_phase": "global_launch"}}},
                {"application_id": "1", "shelf_rank": 1, "supported_platforms": ["web", "ios"]},
                {"application_id": "3", "shelf_rank": 0, "client_platform_config": {"ios": {"release_phase": "global_launch"}}},
                {"application_id": "4", "shelf_rank": 2, "client_platform_config": {"web": {"release_phase": "in_development"}}},
            ],
            "applications": [
                {"id": "1", "name": "Wordle", "icon": "abc"},
                {"id": "2", "name": "Putt Party"},
                {"id": "3", "name": "Phone Only"},
                {"id": "4", "name": "Unfinished"},
            ],
        });
        let apps = shelf_apps(&shelf);
        let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Wordle", "Putt Party"]);
        assert_eq!(apps[0].icon.as_deref(), Some("abc"));
    }

    /// The card's button, as the web client's: Play with nothing running
    /// (disabled where none may start), Join, or Joined once in it.
    #[test]
    fn a_game_invitation_offers_play_join_or_joined() {
        let instance = Instance {
            application_id: Snowflake::new(1),
            launch_id: "9".into(),
            composite_id: String::new(),
            location_id: "pc-2".into(),
            channel_id: Snowflake::new(2),
            guild_id: None,
            participants: vec![(Snowflake::new(3), "s".into())],
        };
        assert_eq!(InviteAction::pick(None, false, true), InviteAction::Launch);
        assert_eq!(InviteAction::pick(None, false, false), InviteAction::CannotLaunch);
        assert_eq!(InviteAction::pick(Some(&instance), false, true), InviteAction::Join);
        assert_eq!(InviteAction::pick(Some(&instance), true, true), InviteAction::Joined);
        assert_eq!(InviteAction::Launch.ended_text(), "Game ended. Start a new one?");
        assert_eq!(InviteAction::CannotLaunch.ended_text(), "Game has ended.");
        assert_eq!(InviteAction::CannotLaunch.label(), "Play");
    }

    #[test]
    fn launch_failures_read_as_reasons() {
        assert!(launch_failure(20).unwrap().contains("region"));
        assert_eq!(launch_failure(1), None);
    }

    #[cfg(any(windows, target_os = "macos", feature = "activities"))]
    #[test]
    fn the_host_page_frames_the_activity_as_discord_does() {
        let instance = Instance {
            application_id: Snowflake::new(1211781489931452447),
            launch_id: "1577".to_owned(),
            composite_id: "i-1577-gc-10-20".to_owned(),
            location_id: "gc-10-20".to_owned(),
            channel_id: Snowflake::new(20),
            guild_id: Some(Snowflake::new(10)),
            participants: Vec::new(),
        };
        let page = frame::host_page(&instance, Some("t</script>"), "f-1", true);
        assert!(
            page.contains(
                "https://1211781489931452447.discordsays.com/?instance_id=i-1577-gc-10-20"
            )
        );
        // The web client's parameters, in its order (capture `14-activities`).
        assert!(page.contains(
            "&location_id=gc-10-20&launch_id=1577&referrer_id=undefined&custom_id=undefined&theme=darker&ui_density=default&message_display_compact=false&font_scale=100&reduced_motion=false&high_contrast=false&forced_colors=false&underline_links=false&hide_personal_information=false&discord_proxy_ticket="
        ));
        assert!(page.contains("&guild_id=10&channel_id=20&frame_id=f-1&platform=desktop&discord_shim=1"));
        assert!(page.contains("frame_id=f-1"));
        assert!(page.contains("platform=desktop"));
        assert!(page.contains("referrerpolicy=\"origin\""));
        // A value cannot close the script.
        assert_eq!(page.matches("</script>").count(), 1);
        assert_eq!(
            frame::query_param("https://x.example/cb?code=abc%20d&state=1", "code").as_deref(),
            Some("abc d")
        );
    }
}
