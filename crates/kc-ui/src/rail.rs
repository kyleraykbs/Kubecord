//! The server rail: home, unread direct messages, guilds and guild folders.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, ChannelType, GuildEntry, State, VoiceActivity};

use crate::rail_pill::Beside;
use crate::rail_drag::RailItem;
use crate::shell::AppState;
use crate::widgets::{badge, first_icon, hex_color};

const ICON: i32 = 48;

/// The colours a folder can have (Discord's choices); the first is the
/// default, saved as no colour.
const FOLDER_COLORS: [u32; 10] = [
    0x5865f2, 0x3498db, 0x1abc9c, 0x2ecc71, 0xf1c40f, 0xe67e22, 0xe74c3c, 0xe91e63, 0x9b59b6, 0x95a5a6,
];

/// What the rail needs to draw one guild.
#[derive(Hash)]
struct GuildItem {
    id: Snowflake,
    name: String,
    icon: Option<String>,
    unread: bool,
    mentions: u32,
    voice: Option<RailVoice>,
    /// While sorting by use, a top-level server's pin: pinned or not.
    pin: Option<bool>,
}

/// The badge in the top-right corner of a server's icon: what is going on
/// in its voice channels, green when the account is in one of them.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct RailVoice {
    activity: VoiceActivity,
    connected: bool,
}

#[derive(Hash)]
enum RailEntry {
    Guild(GuildItem),
    Folder {
        id: i64,
        name: Option<String>,
        color: Option<u32>,
        guilds: Vec<GuildItem>,
        /// While sorting by use: pinned or not.
        pin: Option<bool>,
    },
}

/// What the rail is made of. Each piece keeps its widget, in its place, as
/// long as it would be drawn the same: taken apart and put back whole at
/// every click on a server, a long rail held the window for two frames.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Piece {
    Home,
    ReadAll,
    Dm(Snowflake),
    Separator,
    Add,
    Order,
    /// Under the pinned ones.
    Line,
    Guild(Snowflake),
    /// A folder's button, with its pill when closed.
    Folder(i64),
    /// What an open folder and its servers stand in.
    Group(i64),
}

fn hash_of(what: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

fn take_out(widget: &gtk::Widget) {
    if let Some(parent) = widget.parent().and_downcast::<gtk::Box>() {
        parent.remove(widget);
    }
}

/// Fills a box from its top, moving nothing that is where it should be.
struct Placing {
    into: gtk::Box,
    last: Option<gtk::Widget>,
}

impl Placing {
    fn new(into: &gtk::Box) -> Self {
        Self { into: into.clone(), last: None }
    }

    fn next(&self) -> Option<gtk::Widget> {
        match &self.last {
            Some(last) => last.next_sibling(),
            None => self.into.first_child(),
        }
    }

    fn put(&mut self, widget: gtk::Widget) {
        if self.next().as_ref() != Some(&widget) {
            if widget.parent().as_ref() == Some(self.into.upcast_ref()) {
                self.into.reorder_child_after(&widget, self.last.as_ref());
            } else {
                take_out(&widget);
                self.into.insert_child_after(&widget, self.last.as_ref());
            }
        }
        self.last = Some(widget);
    }

    /// Takes out what is left after the last one put.
    fn end(&self) {
        while let Some(more) = self.next() {
            self.into.remove(&more);
        }
    }
}

impl AppState {
    pub(crate) fn render_guilds(self: &Rc<Self>) {
        // Sorting by use: pins to draw, and Discord's record to fetch once.
        let sorting = self.auto_sort_servers();
        let pins = if sorting { self.server_pins() } else { Default::default() };
        if sorting {
            self.ensure_server_usage();
        }
        let pin_of = |item: RailItem| sorting.then(|| pins.contains(&item));
        let snapshot = self.with_session(|session| {
            let own_call = session
                .voice
                .as_ref()
                .map(|voice| (voice.guild_id, voice.channel_id));
            session.store.read(|state| {
                let news = state.guilds_unread();
                let item = |id: Snowflake| -> Option<GuildItem> {
                    let guild = state.guilds.get(&id)?;
                    let (unread, mentions) = news.get(&id).copied().unwrap_or_default();
                    Some(GuildItem {
                        id,
                        name: if guild.name.is_empty() {
                            "Unavailable server".to_owned()
                        } else {
                            guild.name.clone()
                        },
                        icon: guild
                            .icon
                            .as_deref()
                            .map(|hash| cdn::guild_icon(id, hash, ICON as u32 * 2)),
                        unread,
                        mentions,
                        voice: rail_voice(state, id, own_call),
                        pin: None,
                    })
                };
                let entries: Vec<RailEntry> = state
                    .guild_entries()
                    .into_iter()
                    .filter_map(|entry| match entry {
                        GuildEntry::Guild(id) => item(id).map(|mut guild| {
                            guild.pin = pin_of(RailItem::Guild(id));
                            RailEntry::Guild(guild)
                        }),
                        GuildEntry::Folder {
                            id,
                            name,
                            color,
                            guild_ids,
                        } => Some(RailEntry::Folder {
                            id,
                            name,
                            color,
                            guilds: guild_ids.into_iter().filter_map(item).collect(),
                            pin: pin_of(RailItem::Folder(id)),
                        }),
                    })
                    .collect();
                let unread_dms: Vec<(Channel, String, Option<String>, u32)> = state
                    .unread_dms()
                    .into_iter()
                    .take(8)
                    .map(|(channel, count)| {
                        let icon = match channel.dm_recipient() {
                            Some(user) => Some(cdn::user_avatar(
                                user.id,
                                user.avatar.as_deref(),
                                ICON as u32 * 2,
                            )),
                            None => channel
                                .icon
                                .as_deref()
                                .map(|hash| cdn::channel_icon(channel.id, hash, ICON as u32 * 2)),
                        };
                        (channel.clone(), state.channel_title(channel), icon, count)
                    })
                    .collect();
                (entries, unread_dms)
            })
        });
        let Some((entries, unread_dms)) = snapshot else {
            return;
        };
        let (selected_guild, dm_mode, open_folders) = self
            .with_session(|session| {
                (
                    session.selected_guild,
                    session.dm_mode,
                    session.open_folders.clone(),
                )
            })
            .unwrap_or((None, true, Default::default()));

        let read_all = self.capture.borrow().read_all_button;
        // The rail is a pure function of this snapshot and the selection, so
        // a rebuild that would draw the same thing (a read-state or presence
        // event that changed nothing visible here) is skipped. Recreating an
        // avatar per server is what made a busy account's sidebar hitch.
        let fingerprint = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            entries.hash(&mut hasher);
            for (channel, title, icon, count) in &unread_dms {
                channel.id.hash(&mut hasher);
                title.hash(&mut hasher);
                icon.hash(&mut hasher);
                count.hash(&mut hasher);
            }
            selected_guild.hash(&mut hasher);
            dm_mode.hash(&mut hasher);
            read_all.hash(&mut hasher);
            let mut folders: Vec<i64> = open_folders.iter().copied().collect();
            folders.sort_unstable();
            folders.hash(&mut hasher);
            hasher.finish()
        };
        if self.rail_fingerprint.get() == Some(fingerprint) {
            return;
        }
        self.rail_fingerprint.set(Some(fingerprint));

        // The list stays where it is. GTK would give the focus of a button
        // that goes (the folder just clicked) to the first one and show that.
        if let Some(root) = self.guild_box.root()
            && root.focus().is_some_and(|focus| focus.is_ancestor(&self.guild_box))
        {
            root.set_focus(gtk::Widget::NONE);
        }
        let scrolled = self
            .guild_box
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .is_some_and(|list| list.vadjustment().value() > 0.0);
        // Pieces no longer there go first, so the others find their places.
        let mut present: std::collections::HashSet<Piece> =
            [Piece::Home, Piece::Separator, Piece::Add, Piece::Order].into();
        present.extend(read_all.then_some(Piece::ReadAll));
        present.extend(unread_dms.iter().map(|(channel, ..)| Piece::Dm(channel.id)));
        for entry in &entries {
            if entry_pin(entry) == Some(true) {
                present.insert(Piece::Line);
            }
            match entry {
                RailEntry::Guild(guild) => {
                    present.insert(Piece::Guild(guild.id));
                }
                RailEntry::Folder { id, guilds, .. } => {
                    present.insert(Piece::Folder(*id));
                    if open_folders.contains(id) {
                        present.insert(Piece::Group(*id));
                    }
                    present.extend(guilds.iter().map(|guild| Piece::Guild(guild.id)));
                }
            }
        }
        let gone: Vec<gtk::Widget> =
            self.rail_pieces.borrow_mut().extract_if(|piece, _| !present.contains(piece)).map(|(_, (_, widget))| widget).collect();
        gone.iter().for_each(take_out);
        let mut rail = Placing::new(&self.guild_box);

        // Home.
        rail.put(self.rail_piece(Piece::Home, hash_of(dm_mode), || {
            let home = gtk::Button::new();
            home.add_css_class("kc-rail-button");
            home.add_css_class(if dm_mode { "suggested-action" } else { "flat" });
            home.set_icon_name(first_icon(&["user-home-symbolic", "go-home-symbolic"]));
            crate::rail_card::attach_name(&home, "Direct Messages");
            let app = self.clone();
            home.connect_clicked(move |_| app.open_home());
            rail_slot(&home, Some(Beside::Home), dm_mode, false, 0, None).upcast()
        }));

        // Settings → Features → Read All Button: every server read at once.
        if read_all {
            let any_unread = entries.iter().any(|entry| match entry {
                RailEntry::Guild(guild) => guild.unread,
                RailEntry::Folder { guilds, .. } => guilds.iter().any(|guild| guild.unread),
            });
            rail.put(self.rail_piece(Piece::ReadAll, hash_of(any_unread), || {
                let button = gtk::Button::new();
                button.add_css_class("kc-rail-button");
                button.add_css_class("flat");
                button.add_css_class("kc-rail-read-all");
                button.set_icon_name("kc-read-all-symbolic");
                crate::rail_card::attach_name(&button, if any_unread { "Mark All Servers as Read" } else { "No Unread Servers" });
                button.set_sensitive(any_unread);
                let app = self.clone();
                button.connect_clicked(move |_| app.read_all_servers());
                rail_slot(&button, None, false, false, 0, None).upcast()
            }));
        }

        for (channel, title, icon, count) in unread_dms {
            rail.put(self.rail_piece(Piece::Dm(channel.id), hash_of((&title, &icon, count)), || {
                let button = gtk::Button::new();
                button.add_css_class("kc-rail-button");
                button.add_css_class("flat");
                button.set_child(Some(&self.images.avatar(ICON, &title, icon.as_deref())));
                crate::rail_card::attach_name(&button, &title);
                let app = self.clone();
                let id = channel.id;
                button.connect_clicked(move |_| app.open_channel(channel.clone()));
                rail_slot(&button, Some(Beside::Dm(id)), false, true, count, None).upcast()
            }));
        }

        rail.put(self.rail_piece(Piece::Separator, 0, || {
            let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
            separator.set_margin_start(20);
            separator.set_margin_end(20);
            separator.upcast()
        }));

        // Add or join a server: first in the servers section.
        rail.put(self.rail_piece(Piece::Add, 0, || {
            let add = gtk::Button::new();
            add.add_css_class("kc-rail-button");
            add.add_css_class("flat");
            add.add_css_class("kc-rail-add");
            add.set_icon_name("list-add-symbolic");
            crate::rail_card::attach_name(&add, "Add a Server");
            let app = self.clone();
            add.connect_clicked(move |_| app.add_server_dialog());
            rail_slot(&add, None, false, false, 0, None).upcast()
        }));

        // How the list is ordered: Settings → Server List.
        rail.put(self.rail_piece(Piece::Order, 0, || {
            let order = gtk::Button::new();
            order.add_css_class("kc-rail-button");
            order.add_css_class("flat");
            order.add_css_class("kc-rail-order");
            order.set_icon_name("emblem-system-symbolic");
            crate::rail_card::attach_name(&order, "Server List Settings");
            let app = self.clone();
            order.connect_clicked(move |_| app.show_settings_page("servers"));
            rail_slot(&order, None, false, false, 0, None).upcast()
        }));

        // While sorting, a line between the pinned items and the rest.
        let any_pinned = entries.iter().any(|entry| entry_pin(entry) == Some(true));
        let mut divided = false;
        let mut pieces: Vec<Option<RailEntry>> = Vec::new();
        for entry in entries {
            if any_pinned && !divided && entry_pin(&entry) == Some(false) {
                divided = true;
                pieces.push(None);
            }
            pieces.push(Some(entry));
        }
        self.feel_for_pointer();
        // The first screenful now, the rest a batch at a time between
        // frames: hundreds of servers built at once held the window still
        // as an account came in. A newer rail (its fingerprint differs)
        // stops the filling of this one.
        // Tiles already made (any later rebuild) go back all at once,
        // which is cheap and keeps the rail from flickering shorter. So does
        // a list that is scrolled down: shorter, it would jump to the top.
        const FIRST: usize = 16;
        const BATCH: usize = 24;
        let uncached = {
            let kept = self.rail_pieces.borrow();
            pieces
                .iter()
                .flatten()
                .flat_map(|entry| match entry {
                    RailEntry::Guild(guild) => vec![guild.id],
                    RailEntry::Folder { id, guilds, .. } if open_folders.contains(id) => guilds.iter().map(|g| g.id).collect(),
                    // A closed folder makes no tiles of its servers.
                    RailEntry::Folder { .. } => Vec::new(),
                })
                .filter(|id| !kept.contains_key(&Piece::Guild(*id)))
                .count()
        };
        let first = if uncached > FIRST && !scrolled { FIRST } else { usize::MAX };
        let mut pieces = pieces.into_iter();
        for piece in pieces.by_ref().take(first) {
            self.put_rail_entry(&mut rail, piece, dm_mode, selected_guild, &open_folders);
        }
        rail.end();
        let rest: Vec<Option<RailEntry>> = pieces.collect();
        if rest.is_empty() {
            return;
        }
        let rest = std::cell::RefCell::new((rail, rest.into_iter()));
        let app = self.clone();
        glib::idle_add_local(move || {
            if app.rail_fingerprint.get() != Some(fingerprint) {
                return glib::ControlFlow::Break;
            }
            let (rail, rest) = &mut *rest.borrow_mut();
            let mut added = 0;
            for piece in rest.by_ref().take(BATCH) {
                app.put_rail_entry(rail, piece, dm_mode, selected_guild, &open_folders);
                added += 1;
            }
            if added < BATCH {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Adds one rail entry (a server, or a folder with its servers when
    /// open), or the line under the pinned ones (`None`).
    fn put_rail_entry(
        self: &Rc<Self>,
        rail: &mut Placing,
        piece: Option<RailEntry>,
        dm_mode: bool,
        selected_guild: Option<Snowflake>,
        open_folders: &std::collections::HashSet<i64>,
    ) {
        let Some(entry) = piece else {
            rail.put(self.rail_piece(Piece::Line, 0, || {
                let line = gtk::Separator::new(gtk::Orientation::Horizontal);
                line.set_margin_start(24);
                line.set_margin_end(24);
                line.set_tooltip_text(Some("Pinned above; sorted by use below"));
                line.upcast()
            }));
            return;
        };
        match entry {
            RailEntry::Guild(guild) => {
                let selected = !dm_mode && selected_guild == Some(guild.id);
                rail.put(self.kept_guild_slot(&guild, selected));
            }
            RailEntry::Folder {
                id,
                name,
                color,
                guilds,
                pin,
            } => {
                let open = open_folders.contains(&id);
                let unread = guilds.iter().any(|guild| guild.unread);
                let mentions: u32 = guilds.iter().map(|guild| guild.mentions).sum();
                // A closed folder shows only the call the account is in.
                let voice = guilds
                    .iter()
                    .filter_map(|guild| guild.voice)
                    .find(|voice| voice.connected);
                let contains_selected =
                    !dm_mode && guilds.iter().any(|guild| selected_guild == Some(guild.id));

                if open {
                    // The folder background is inset from the rail edges;
                    // the pills of its guilds sit just inside it.
                    let group = self.rail_piece(Piece::Group(id), 0, || {
                        let group = gtk::Box::new(gtk::Orientation::Vertical, 8);
                        group.add_css_class("kc-folder");
                        group.set_margin_start(4);
                        group.set_margin_end(4);
                        group.upcast()
                    });
                    let named: Vec<(Snowflake, &str)> = guilds.iter().map(|guild| (guild.id, guild.name.as_str())).collect();
                    let header = self.rail_piece(Piece::Folder(id), hash_of((true, &name, color, pin, named)), || {
                        let folder = self.folder_button(id, name.as_deref(), color, &guilds, true);
                        let header = rail_slot(&folder, None, false, false, 0, None);
                        self.attach_rail_drop(&header, RailItem::Folder(id), true);
                        if let Some(pinned) = pin {
                            self.add_pin(&header, RailItem::Folder(id), pinned);
                        }
                        header.upcast()
                    });
                    let Some(inside) = group.downcast_ref::<gtk::Box>() else { return };
                    let mut inside = Placing::new(inside);
                    inside.put(header);
                    for guild in &guilds {
                        let selected = !dm_mode && selected_guild == Some(guild.id);
                        inside.put(self.kept_guild_slot(guild, selected));
                    }
                    inside.end();
                    rail.put(group);
                } else {
                    let drawn = hash_of((false, &name, color, pin, &guilds, contains_selected));
                    rail.put(self.rail_piece(Piece::Folder(id), drawn, || {
                        let folder = self.folder_button(id, name.as_deref(), color, &guilds, false);
                        let slot = rail_slot(&folder, Some(Beside::Folder(id)), contains_selected, unread, mentions, voice);
                        self.attach_rail_drop(&slot, RailItem::Folder(id), false);
                        if let Some(pinned) = pin {
                            self.add_pin(&slot, RailItem::Folder(id), pinned);
                        }
                        slot.upcast()
                    }));
                }
            }
        }
    }

    /// The widget of `piece`: the one there is if it was made for the same
    /// `drawn`, else a new one from `make`.
    fn rail_piece(&self, piece: Piece, drawn: u64, make: impl FnOnce() -> gtk::Widget) -> gtk::Widget {
        if let Some((known, widget)) = self.rail_pieces.borrow().get(&piece)
            && *known == drawn
        {
            return widget.clone();
        }
        let widget = make();
        let old = self.rail_pieces.borrow_mut().insert(piece, (drawn, widget.clone()));
        if let Some((_, old)) = old {
            take_out(&old);
        }
        widget
    }

    fn kept_guild_slot(self: &Rc<Self>, guild: &GuildItem, selected: bool) -> gtk::Widget {
        self.rail_piece(Piece::Guild(guild.id), hash_of((guild, selected)), || self.guild_slot(guild, selected).upcast())
    }

    fn guild_slot(self: &Rc<Self>, guild: &GuildItem, selected: bool) -> gtk::Overlay {
        let button = gtk::Button::new();
        button.add_css_class("kc-rail-button");
        button.add_css_class("flat");
        button.set_child(Some(&self.images.avatar(
            ICON,
            &guild.name,
            guild.icon.as_deref(),
        )));
        // Hovered: its name, and who is in its voice channels.
        let app = self.clone();
        let id = guild.id;
        let name = guild.name.clone();
        button.set_widget_name(&format!("rail-{id}"));
        crate::rail_card::attach(&button, &guild.name, move || app.guild_card(id, &name));
        let app = self.clone();
        button.connect_clicked(move |_| app.select_guild(id));

        // Right-click: mark the whole server read.
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        // The button from the gesture: held here it would hold itself.
        menu.connect_pressed(move |gesture, _, _, _| {
            let Some(anchor) = gesture.widget() else { return };
            let popover = gtk::Popover::new();
            popover.set_parent(&anchor);
            let mark = gtk::Button::with_label("Mark As Read");
            mark.add_css_class("flat");
            let app = app.clone();
            let inner = popover.clone();
            let app_raw = app.clone();
            mark.connect_clicked(move |_| {
                inner.popdown();
                app.mark_guild_read(id);
            });
            let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
            items.append(&mark);
            if app_raw.view_raw_on() {
                let raw = gtk::Button::with_label("View Raw");
                raw.add_css_class("flat");
                let inner = popover.clone();
                raw.connect_clicked(move |_| {
                    inner.popdown();
                    app_raw.show_raw(crate::view_raw::RawTarget::Guild(id));
                });
                items.append(&raw);
            }
            popover.set_child(Some(&items));
            popover.connect_closed(|popover| popover.unparent());
            popover.popup();
        });
        button.add_controller(menu);

        let card_name = guild.name.clone();
        let card_icon = guild.icon.clone();
        let images = self.images.clone();
        self.attach_rail_drag(&button, RailItem::Guild(id), move || {
            let avatar = images.avatar(32, &card_name, card_icon.as_deref());
            crate::channel_drag::drag_card(avatar.upcast(), &card_name).upcast()
        });
        let slot = rail_slot(&button, Some(Beside::Guild(id)), selected, guild.unread, guild.mentions, guild.voice);
        self.attach_rail_drop(&slot, RailItem::Guild(id), false);
        if let Some(pinned) = guild.pin {
            self.add_pin(&slot, RailItem::Guild(id), pinned);
        }
        slot
    }

    /// The pin in a top-level item's top-left corner while sorting by use:
    /// always shown when pinned, on hover when not. Pinned items stay at
    /// the top, in the order they are dragged to.
    fn add_pin(self: &Rc<Self>, slot: &gtk::Overlay, item: RailItem, pinned: bool) {
        let pin = gtk::Button::new();
        let image = gtk::Image::from_icon_name(crate::widgets::first_icon(&["view-pin-symbolic", "pin-symbolic"]));
        image.set_pixel_size(10);
        pin.set_child(Some(&image));
        pin.add_css_class("kc-pin");
        if pinned {
            pin.add_css_class("kc-pinned");
        }
        pin.set_halign(gtk::Align::Start);
        pin.set_valign(gtk::Align::Start);
        pin.set_margin_start(6);
        pin.set_tooltip_text(Some(if pinned { "Unpin" } else { "Pin to the Top" }));
        let app = self.clone();
        pin.connect_clicked(move |_| app.toggle_server_pin(item));
        slot.add_overlay(&pin);
    }

    /// What was made anew under a resting pointer does not know of it until
    /// it moves. GTK means to look again once the window is laid out, but
    /// without Wayland's frame signals waits for the next event to do it.
    fn feel_for_pointer(&self) {
        let window = self.window.downgrade();
        glib::spawn_future_local(async move {
            crate::stalls::after_a_frame().await;
            if let Some(window) = window.upgrade() {
                window.queue_allocate();
            }
            crate::stalls::after_a_frame().await;
            if let Some(clock) = window.upgrade().and_then(|window| window.frame_clock()) {
                clock.request_phase(gtk::gdk::FrameClockPhase::FLUSH_EVENTS);
            }
        });
    }

    /// A folder's button: open, its glyph in the folder's colour; closed, up
    /// to four of its servers' icons in a tile of that colour, as Discord
    /// draws it. Click opens or closes it, right-click offers its settings,
    /// and it can be dragged.
    fn folder_button(
        self: &Rc<Self>,
        id: i64,
        name: Option<&str>,
        color: Option<u32>,
        guilds: &[GuildItem],
        open: bool,
    ) -> gtk::Button {
        let folder = gtk::Button::new();
        folder.add_css_class("kc-rail-button");
        folder.add_css_class("flat");
        let color = color.filter(|color| *color != 0);
        let tint = |widget: &gtk::Widget, css: String| {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&css);
            #[allow(deprecated)]
            widget
                .style_context()
                .add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        };
        if open {
            let image = gtk::Image::from_icon_name("folder-open-symbolic");
            image.set_pixel_size(24);
            if let Some(color) = color {
                tint(image.upcast_ref(), format!("image {{ color: {}; }}", hex_color(color)));
            }
            folder.set_child(Some(&image));
        } else {
            let tile = gtk::Grid::new();
            tile.add_css_class("kc-folder-tile");
            tile.set_row_spacing(4);
            tile.set_column_spacing(4);
            tile.set_halign(gtk::Align::Center);
            tile.set_valign(gtk::Align::Center);
            for (index, guild) in guilds.iter().take(4).enumerate() {
                let icon = self.images.avatar(16, &guild.name, guild.icon.as_deref());
                tile.attach(&icon, (index % 2) as i32, (index / 2) as i32, 1, 1);
            }
            let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
            frame.add_css_class("kc-folder-closed");
            frame.set_size_request(ICON, ICON);
            tile.set_vexpand(true);
            frame.append(&tile);
            if let Some(color) = color {
                tint(
                    frame.upcast_ref(),
                    format!("box {{ background-color: alpha({}, 0.4); }}", hex_color(color)),
                );
            }
            folder.set_child(Some(&frame));
        }
        let tooltip = name.map(str::to_owned).unwrap_or_else(|| {
            guilds
                .iter()
                .map(|guild| guild.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        });
        folder.set_widget_name(&format!("rail-folder-{id}"));
        crate::rail_card::attach_name(&folder, &tooltip);
        let app = self.clone();
        folder.connect_clicked(move |_| {
            app.with_session_mut(|session| {
                if !session.open_folders.remove(&id) {
                    session.open_folders.insert(id);
                }
            });
            app.render_guilds();
        });

        // Right-click: its settings, ungrouping it, marking it read.
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let guild_ids: Vec<Snowflake> = guilds.iter().map(|guild| guild.id).collect();
        // The button from the gesture: held here it would hold itself.
        menu.connect_pressed(move |gesture, _, _, _| {
            let Some(anchor) = gesture.widget() else { return };
            let popover = gtk::Popover::new();
            popover.set_parent(&anchor);
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let item = |label: &str, action: Box<dyn Fn()>| {
                let button = gtk::Button::with_label(label);
                button.add_css_class("flat");
                button.child().and_downcast::<gtk::Label>().inspect(|label| label.set_xalign(0.0));
                let inner = popover.clone();
                button.connect_clicked(move |_| {
                    inner.popdown();
                    action();
                });
                column.append(&button);
            };
            let settings = app.clone();
            item("Folder Settings", Box::new(move || settings.folder_settings_dialog(id)));
            let read = app.clone();
            let ids = guild_ids.clone();
            item(
                "Mark Folder As Read",
                // One bulk ack for the whole folder, as the web client sends.
                Box::new(move || read.mark_guilds_read(&ids)),
            );
            let ungroup = app.clone();
            item("Ungroup Folder", Box::new(move || ungroup.ungroup_folder(id)));
            popover.set_child(Some(&column));
            popover.connect_closed(|popover| popover.unparent());
            popover.popup();
        });
        folder.add_controller(menu);

        let card_name = tooltip;
        self.attach_rail_drag(&folder, RailItem::Folder(id), move || {
            let image = gtk::Image::from_icon_name("folder-symbolic");
            image.set_pixel_size(24);
            crate::channel_drag::drag_card(image.upcast(), &card_name).upcast()
        });
        folder
    }

    /// Changes a folder's name and colour.
    fn folder_settings_dialog(self: &Rc<Self>, id: i64) {
        let Some((name, color)) = self.rail_folder(id) else {
            return;
        };
        let dialog = adw::AlertDialog::new(Some("Folder Settings"), None);
        dialog.add_responses(&[("cancel", "Cancel"), ("save", "Done")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Folder name"));
        entry.set_max_length(32);
        entry.set_text(name.as_deref().unwrap_or_default());
        entry.set_activates_default(true);
        fields.append(&gtk::Label::builder().label("Name").xalign(0.0).css_classes(["heading"]).build());
        fields.append(&entry);
        fields.append(&gtk::Label::builder().label("Color").xalign(0.0).css_classes(["heading"]).build());
        let swatches = gtk::FlowBox::new();
        swatches.set_selection_mode(gtk::SelectionMode::Single);
        swatches.set_max_children_per_line(10);
        swatches.set_min_children_per_line(5);
        let chosen = Rc::new(std::cell::Cell::new(color.filter(|color| *color != 0)));
        for (index, swatch) in FOLDER_COLORS.iter().enumerate() {
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("kc-folder-swatch");
            dot.set_size_request(24, 24);
            if index == 0 {
                dot.set_tooltip_text(Some("Default"));
            }
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&format!("box {{ background-color: {}; }}", hex_color(*swatch)));
            #[allow(deprecated)]
            dot.style_context()
                .add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            swatches.insert(&dot, -1);
            let is_chosen = match chosen.get() {
                None => index == 0,
                Some(color) => color == *swatch,
            };
            if is_chosen && let Some(child) = swatches.child_at_index(index as i32) {
                swatches.select_child(&child);
            }
        }
        let picked = chosen.clone();
        swatches.connect_selected_children_changed(move |swatches| {
            if let Some(child) = swatches.selected_children().first() {
                let index = child.index().max(0) as usize;
                picked.set((index > 0).then(|| FOLDER_COLORS[index]));
            }
        });
        fields.append(&swatches);
        dialog.set_extra_child(Some(&fields));
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response != "save" {
                return;
            }
            let name = entry.text().trim().to_owned();
            let name = (!name.is_empty()).then_some(name);
            let color = chosen.get();
            app.change_folders(|folders| {
                let folder = folders.iter_mut().find(|folder| folder.id == Some(id))?;
                if folder.name == name && folder.color.filter(|c| *c != 0) == color {
                    return None;
                }
                folder.name = name;
                folder.color = color;
                Some(())
            });
        });
        dialog.present(Some(&self.window));
    }

    /// Takes a folder's servers out of it, where it was.
    fn ungroup_folder(self: &Rc<Self>, id: i64) {
        self.change_folders(|folders| {
            let index = folders.iter().position(|folder| folder.id == Some(id))?;
            let folder = folders.remove(index);
            for (offset, guild) in folder.guild_ids.into_iter().enumerate() {
                folders.insert(
                    index + offset,
                    kc_state::GuildFolder {
                        guild_ids: vec![guild],
                        ..kc_state::GuildFolder::default()
                    },
                );
            }
            Some(())
        });
    }

    /// A folder's name and colour, as the rail has them.
    fn rail_folder(&self, id: i64) -> Option<(Option<String>, Option<u32>)> {
        self.with_session(|session| {
            session.store.read(|state| {
                state.guild_entries().into_iter().find_map(|entry| match entry {
                    GuildEntry::Folder { id: folder, name, color, .. } if folder == id => Some((name, color)),
                    _ => None,
                })
            })
        })
        .flatten()
    }

    /// Edits the saved server list with `change` and saves it, unless it
    /// returns `None` (nothing changed).
    fn change_folders(self: &Rc<Self>, change: impl FnOnce(&mut Vec<kc_state::GuildFolder>) -> Option<()>) {
        let entries = self
            .with_session(|session| session.store.read(|state| state.guild_entries()))
            .unwrap_or_default();
        let mut folders = crate::rail_drag::as_saved(&entries);
        if change(&mut folders).is_some() {
            self.save_guild_folders(folders);
        }
    }

    /// Acknowledges the newest message of every unread channel in a guild.
    pub(crate) fn mark_guild_read(self: &Rc<Self>, guild_id: Snowflake) {
        self.mark_guilds_read(&[guild_id]);
    }

    /// The Read All button: marks every server with anything unread read,
    /// asking first when that is more than a few.
    fn read_all_servers(self: &Rc<Self>) {
        /// More servers than this, and the button asks first.
        const ASK_OVER: usize = 3;
        let guilds = self
            .with_session(|session| session.store.read(|state| state.unread_guilds()))
            .unwrap_or_default();
        if guilds.is_empty() {
            return;
        }
        if guilds.len() <= ASK_OVER {
            self.mark_guilds_read(&guilds);
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Mark All as Read?"),
            Some(&format!("{} servers have unread messages.", guilds.len())),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("read", "Mark as Read")]);
        dialog.set_response_appearance("read", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("read"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response == "read" {
                app.mark_guilds_read(&guilds);
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Marks servers read, here at once and on Discord in one bulk ack, as
    /// the web client's "Mark As Read" on a server or folder does
    /// ([`kc_state::State::guild_read_acks`]).
    pub(crate) fn mark_guilds_read(self: &Rc<Self>, guild_ids: &[Snowflake]) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        let now = Snowflake::from_unix_millis(kc_state::time::unix_millis_now(), 0);
        let acks: Vec<(Snowflake, Snowflake)> =
            store.read(|state| state.guild_read_acks(guild_ids, now));
        if acks.is_empty() {
            return;
        }
        for (channel, message) in &acks {
            store.mark_read(*channel, *message);
        }
        self.render_guilds();
        self.render_channels();
        self.spawn(async move { http.ack_bulk(&acks).await }, |app, result| {
            if let Err(error) = result {
                app.set_status(&format!("Could not mark as read: {error}"));
            }
        });
    }
}

/// Demo `rail-folder` (see demo.rs).
impl AppState {
    pub(crate) fn demo_rail_folder(self: &Rc<Self>, store: &kc_state::Store) {
        // Thirty servers, a folder of thirty never opened, thirty more.
        let ids = |from: u64| (from..from + 30).map(Snowflake::new).collect::<Vec<_>>();
        for id in 600..690 {
            store.apply(
                "GUILD_CREATE",
                &serde_json::json!({"id": id.to_string(), "name": format!("Server {id}"), "channels": [], "roles": [],
                                    "joined_at": "2024-01-01T00:00:00+00:00"}),
            );
        }
        let folder = |id, guild_ids| kc_state::GuildFolder { id, name: None, color: None, guild_ids };
        store.write(|state| {
            let loose = |from| ids(from).into_iter().map(|id| folder(None, vec![id]));
            state.guild_folders = loose(600).chain([folder(Some(9), ids(630))]).chain(loose(660)).collect();
        });
        self.render_guilds();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = || glib::timeout_future(std::time::Duration::from_millis(700));
            wait().await;
            let list = app.guild_box.ancestor(gtk::ScrolledWindow::static_type());
            let at = list.and_downcast::<gtk::ScrolledWindow>().expect("the list scrolls").vadjustment();
            // On a busy PC the list may still be growing to its full length.
            for _ in 0..20 {
                at.set_value(1500.0);
                wait().await;
                if (at.value() - 1500.0).abs() <= 1.0 {
                    break;
                }
            }
            let mut faults = 0;
            for what in ["opened", "closed", "opened again"] {
                let button = descendants(app.guild_box.upcast_ref()).into_iter().find(|widget| {
                    widget.widget_name() == "rail-folder-9"
                });
                let button = button.and_downcast::<gtk::Button>().expect("the folder is there");
                let place = |list: &gtk::Box, button: &gtk::Widget| button.compute_point(list, &gtk::graphene::Point::zero()).map(|at| at.y());
                let before = place(&app.guild_box, button.upcast_ref());
                // As a click does.
                button.grab_focus();
                button.emit_clicked();
                wait().await;
                let value = at.value();
                let fault = (value - 1500.0).abs() > 1.0;
                faults += u32::from(fault);
                eprintln!("rail-folder: {}{what}: at {value} of {}, the folder was at {before:?}", if fault { "FAULT " } else { "" }, at.upper());
            }
            eprintln!("rail-folder: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}

/// Demo `rail-hover`: a folder to click for real (xdotool, or a program under
/// Wine). Says where it is, and whenever its looks change whether it shows
/// the pointer over it.
impl AppState {
    pub(crate) fn demo_rail_hover(self: &Rc<Self>, store: &kc_state::Store) {
        for id in 600..606 {
            store.apply(
                "GUILD_CREATE",
                &serde_json::json!({"id": id.to_string(), "name": format!("Server {id}"), "channels": [], "roles": [],
                                    "joined_at": "2024-01-01T00:00:00+00:00"}),
            );
        }
        store.write(|state| {
            state.guild_folders = vec![kc_state::GuildFolder {
                id: Some(9),
                name: Some("Folder".to_owned()),
                color: None,
                guild_ids: (600..606).map(Snowflake::new).collect(),
            }];
        });
        self.render_guilds();
        let app = Rc::downgrade(self);
        let mut said = String::new();
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            let folder = descendants(app.guild_box.upcast_ref())
                .into_iter()
                .find(|widget| widget.widget_name() == "rail-folder-9");
            let Some(folder) = folder else { return glib::ControlFlow::Continue };
            let open = app.with_session(|session| session.open_folders.contains(&9)).unwrap_or(false);
            let middle = gtk::graphene::Point::new(folder.width() as f32 / 2.0, folder.height() as f32 / 2.0);
            let at = folder.compute_point(&app.window, &middle).unwrap_or(middle);
            let hovered = folder.state_flags().contains(gtk::StateFlags::PRELIGHT);
            let now = format!("at {:.0},{:.0}, open {open}, hovered {hovered}", at.x(), at.y());
            if now != said {
                eprintln!("demo: rail-hover: {now}");
                said = now;
            }
            glib::ControlFlow::Continue
        });
    }
}

fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        found.extend(descendants(&widget));
        found.push(widget);
    }
    found
}

/// An entry's pin, while sorting by use.
fn entry_pin(entry: &RailEntry) -> Option<bool> {
    match entry {
        RailEntry::Guild(guild) => guild.pin,
        RailEntry::Folder { pin, .. } => *pin,
    }
}

/// The voice badge for a server. In the server whose call the account is
/// in, it describes that call (as the web client does: a stage, our own
/// stream, anyone's camera, else just voice); elsewhere it is what other
/// people are doing ([`State::guild_voice_activity`]).
fn rail_voice(
    state: &State,
    guild_id: Snowflake,
    own_call: Option<(Option<Snowflake>, Snowflake)>,
) -> Option<RailVoice> {
    if let Some((Some(guild), channel_id)) = own_call
        && guild == guild_id
    {
        // Our stream once Discord has it, not the moment the button is hit.
        let streaming = state
            .my_id()
            .and_then(|me| state.voice_states.get(&(Some(guild), me)))
            .is_some_and(|voice| voice.self_stream);
        let stage = state
            .channels
            .get(&channel_id)
            .is_some_and(|channel| channel.kind == ChannelType::GuildStageVoice);
        let video = state
            .voice_states
            .values()
            .any(|voice| voice.channel_id == Some(channel_id) && voice.self_video);
        let activity = if stage {
            VoiceActivity::Stage
        } else if streaming {
            VoiceActivity::Screen
        } else if video {
            VoiceActivity::Video
        } else {
            VoiceActivity::Voice
        };
        return Some(RailVoice {
            activity,
            connected: true,
        });
    }
    state
        .guild_voice_activity(guild_id)
        .map(|activity| RailVoice {
            activity,
            connected: false,
        })
}

fn voice_badge(voice: RailVoice) -> gtk::Widget {
    let icons: &[&str] = match voice.activity {
        VoiceActivity::Voice => &["audio-volume-high-symbolic"],
        VoiceActivity::Video => &["camera-web-symbolic", "camera-video-symbolic"],
        VoiceActivity::Screen => &["video-display-symbolic"],
        VoiceActivity::Stage => &["microphone-sensitivity-high-symbolic", "audio-input-microphone-symbolic"],
    };
    let image = gtk::Image::from_icon_name(first_icon(icons));
    image.set_pixel_size(10);
    let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    badge.add_css_class("kc-voice-badge");
    if voice.connected {
        badge.add_css_class("kc-voice-badge-connected");
    }
    badge.append(&image);
    image.set_hexpand(true);
    image.set_halign(gtk::Align::Center);
    badge.set_halign(gtk::Align::End);
    badge.set_valign(gtk::Align::Start);
    badge.set_margin_end(8);
    // Clicks go to the server button under it.
    badge.set_can_target(false);
    badge.upcast()
}

/// Puts what `button` shows into a square of the button's own size, which
/// takes the pointer for it: the picture grows when hovered and shrinks when
/// pressed, and a click by its edge was lost as it shrank from under it.
fn steady_face(button: &gtk::Button) {
    let Some(shown) = button.child() else { return };
    button.set_child(gtk::Widget::NONE);
    let face = gtk::Box::new(gtk::Orientation::Vertical, 0);
    face.add_css_class("kc-rail-face");
    shown.set_vexpand(true);
    shown.set_can_target(false);
    face.append(&shown);
    button.set_child(Some(&face));
}

/// Centres a rail button and decorates it with the selection/unread pill on
/// the left edge, the voice badge in the top corner and the mention badge in
/// the bottom one.
fn rail_slot(
    button: &gtk::Button,
    beside: Option<Beside>,
    selected: bool,
    unread: bool,
    mentions: u32,
    voice: Option<RailVoice>,
) -> gtk::Overlay {
    button.set_halign(gtk::Align::Center);
    let slot = gtk::Overlay::new();
    steady_face(button);
    slot.set_child(Some(button));

    if let Some(beside) = beside {
        slot.add_overlay(&crate::rail_pill::new(beside, selected, unread));
    }
    if mentions > 0 {
        let count = badge(mentions);
        count.set_margin_end(8);
        slot.add_overlay(&count);
    }
    if let Some(voice) = voice {
        slot.add_overlay(&voice_badge(voice));
    }
    slot
}
