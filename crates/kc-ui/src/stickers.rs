//! Stickers: drawing them (Discord's own are Lottie animations, drawn with
//! rlottie), the sticker picker, sending one, and "Wave to say hi" on a
//! join message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_media::lottie::Animation;
use kc_state::{Message, Sticker, StickerItem, StickerPack};

use crate::fitted::Fitted;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::label;

/// Discord's waving Wumpus, the sticker its "Wave to say hi" sends.
pub(crate) const WAVE_STICKER: Snowflake = Snowflake(749_054_660_769_218_631);

/// The stickers a join message's "Wave to say hi!" picks from (id and
/// format), in the web client's order (bundle of 2026-11).
const GREET_STICKERS: [(Snowflake, u8); 6] = [
    (WAVE_STICKER, LOTTIE),
    (Snowflake(751_606_379_340_365_864), LOTTIE),
    (Snowflake(754_108_890_559_283_200), LOTTIE),
    (Snowflake(781_291_131_828_699_156), 2),
    (Snowflake(816_087_792_291_282_944), LOTTIE),
    (Snowflake(819_128_604_311_027_752), LOTTIE),
];

/// The sticker a join message offers this account, as the web client picks
/// it: by the creation times of the account and the message, so it stays
/// the same each time the message is drawn.
fn greet_sticker(me: Option<Snowflake>, message: Snowflake) -> (Snowflake, u8) {
    let sum = me.map_or(0, Snowflake::timestamp) + message.timestamp();
    GREET_STICKERS[(sum % GREET_STICKERS.len() as u64) as usize]
}
const LOTTIE: u8 = 3;
/// Shown in a message, and in the picker.
const MESSAGE_SIZE: i32 = 160;
const PICKER_SIZE: i32 = 80;

thread_local! {
    /// Discord's sticker packs, fetched the first time the picker opens.
    static PACKS: RefCell<Option<Rc<Vec<StickerPack>>>> = const { RefCell::new(None) };
}

/// Demos: Discord's packs from a saved `/sticker-packs` answer.
pub(crate) fn demo_packs(json: &str) {
    if let Ok(body) = serde_json::from_str::<serde_json::Value>(json)
        && let Ok(packs) = serde_json::from_value::<Vec<StickerPack>>(body["sticker_packs"].clone())
    {
        PACKS.with_borrow_mut(|cached| *cached = Some(Rc::new(packs)));
    }
}

/// A Lottie sticker's animation file.
fn lottie_url(id: Snowflake) -> String {
    format!("https://cdn.discordapp.com/stickers/{id}.json")
}

/// An rlottie frame (premultiplied ARGB words) as a texture.
fn frame_texture(pixels: Vec<u32>, size: usize) -> gtk::gdk::MemoryTexture {
    let bytes: Vec<u8> = pixels.into_iter().flat_map(u32::to_ne_bytes).collect();
    let format = if cfg!(target_endian = "little") {
        gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gtk::gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    gtk::gdk::MemoryTexture::new(size as i32, size as i32, format, &glib::Bytes::from_owned(bytes), size * 4)
}

impl AppState {
    /// A sticker in a message.
    pub(crate) fn sticker_widget(self: &Rc<Self>, sticker: &StickerItem) -> gtk::Widget {
        let widget = self.sticker_picture(sticker.id, sticker.format_type, MESSAGE_SIZE, true);
        widget.set_tooltip_text(Some(&sticker.name));
        widget.set_halign(gtk::Align::Start);
        widget
    }

    /// A sticker's picture at `size` pixels. A Lottie one plays on its own
    /// when `always` is set, else while the pointer is over it.
    pub(crate) fn sticker_picture(self: &Rc<Self>, id: Snowflake, format_type: u8, size: i32, always: bool) -> gtk::Widget {
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Contain);
        let around = gtk::Overlay::new();
        around.set_child(Some(&picture));
        let url = if format_type == LOTTIE { Some(lottie_url(id)) } else { cdn::sticker(id, format_type) };
        if let Some(url) = url {
            if format_type == LOTTIE {
                self.play_lottie(&picture, &url, size, always);
            } else {
                self.images.set_picture(&picture, &url);
            }
            self.images.loader_over(&around, &picture, &[&url], if size > 100 { 32 } else { 20 });
        }
        // Centred, where its place is wider than it.
        let place = Fitted::new(&around, (size, size));
        place.set_halign(gtk::Align::Center);
        place.set_valign(gtk::Align::Center);
        place.upcast()
    }

    /// Draws a Lottie animation into `picture`, a frame at a time.
    fn play_lottie(self: &Rc<Self>, picture: &gtk::Picture, url: &str, size: i32, always: bool) {
        let key = url.to_owned();
        let target = picture.downgrade();
        self.images.file(url, "json", move |path| {
            let Some(picture) = target.upgrade() else {
                return;
            };
            let animation = path
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|json| Animation::from_json(&json, &key));
            let Some(animation) = animation else {
                return;
            };
            let frames = animation.frames().max(1);
            let rate = animation.framerate().max(1.0);
            let animation = RefCell::new(animation);
            // Drawn at the screen's scale, so it stays sharp.
            let pixels = size as usize * crate::interface_size::picture_scale(&picture) as usize;
            let draw = move |picture: &gtk::Picture, frame: usize| {
                let pixels_now = animation.borrow_mut().render(frame, pixels, pixels);
                picture.set_paintable(Some(&frame_texture(pixels_now, pixels)));
            };
            // At rest it shows its middle (many start on an empty frame).
            let resting = frames / 2;
            draw(&picture, resting);

            let hovered = Rc::new(Cell::new(false));
            if !always {
                let motion = gtk::EventControllerMotion::new();
                let (enter, leave) = (hovered.clone(), hovered.clone());
                motion.connect_enter(move |_, _, _| enter.set(true));
                motion.connect_leave(move |_| leave.set(false));
                picture.add_controller(motion);
            }
            let start: Cell<Option<i64>> = Cell::new(None);
            let shown = Cell::new(resting);
            picture.add_tick_callback(move |picture, clock| {
                let playing = (always || hovered.get()) && picture.is_mapped();
                if !playing {
                    // Back to rest, and from the start next time.
                    start.set(None);
                    if shown.replace(resting) != resting {
                        draw(picture, resting);
                    }
                    return glib::ControlFlow::Continue;
                }
                let now = clock.frame_time();
                let began = *start.get().get_or_insert(now);
                start.set(Some(began));
                let frame = ((now - began) as f64 / 1e6 * rate) as usize % frames;
                if shown.replace(frame) != frame {
                    draw(picture, frame);
                }
                glib::ControlFlow::Continue
            });
        });
    }

    /// Sends a sticker to the open channel (replying, if a reply is set).
    fn send_sticker(self: &Rc<Self>, sticker: Snowflake) {
        let Some((channel_id, reply_to, mention)) = self
            .with_session(|session| session.selected_channel.map(|channel| (channel, session.reply_to, self.context_ping.is_active())))
            .flatten()
        else {
            return;
        };
        let Some((_, http, _)) = self.active() else {
            return;
        };
        if reply_to.is_some() {
            self.cancel_context();
        }
        // A reply's reference names the server, as the web client's does.
        let guild_id = self
            .with_session(|session| {
                session.store.read(|state| state.channels.get(&channel_id).and_then(|known| known.guild_id))
            })
            .flatten();
        let message = kc_http::Outgoing {
            sticker_ids: vec![sticker],
            reply_to,
            mention_reply: mention,
            guild_id,
            ..kc_http::Outgoing::default()
        };
        self.spawn(async move { http.send(channel_id, &message).await }, |app, result| {
            if let Err(error) = result {
                app.set_status(&format!("Could not send the sticker: {error}"));
            }
        });
    }

    /// "Wave to say hi": greets someone who just joined with `sticker`, as
    /// a reply to their join message in `guild_id`'s channel.
    fn wave_to(
        self: &Rc<Self>,
        message: &Message,
        guild_id: Option<Snowflake>,
        sticker: Snowflake,
        button: &gtk::Button,
    ) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let (channel_id, message_id) = (message.channel_id, message.id);
        button.set_sensitive(false);
        let button = button.clone();
        spawn_local(
            self,
            async move { http.greet(channel_id, sticker, Some((guild_id, message_id))).await },
            move |app, result| {
                if let Err(error) = result {
                    button.set_sensitive(true);
                    app.set_status(&format!("Could not wave: {error}"));
                }
            },
        );
    }

    /// The "Wave to say hi!" button under a join message in `guild_id`.
    pub(crate) fn wave_button(
        self: &Rc<Self>,
        message: &Message,
        guild_id: Option<Snowflake>,
        me: Option<Snowflake>,
    ) -> gtk::Button {
        let (sticker, format) = greet_sticker(me, message.id);
        let button = gtk::Button::new();
        button.add_css_class("kc-wave");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.append(&self.sticker_picture(sticker, format, 28, true));
        content.append(&label("Wave to say hi!", &[]));
        button.set_child(Some(&content));
        button.set_halign(gtk::Align::Start);
        let app = self.clone();
        let message = message.clone();
        button.connect_clicked(move |button| app.wave_to(&message, guild_id, sticker, button));
        button
    }

    /// The sticker picker, pointing at `anchor`.
    pub(crate) fn show_sticker_picker(self: &Rc<Self>, anchor: &gtk::Widget) -> Option<gtk::Popover> {
        let Some(sections) = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                Some(session.store.read(|state| {
                    let guild_id = state.channels.get(&channel).and_then(|channel| channel.guild_id);
                    let nitro = state.me.as_ref().is_some_and(kc_state::User::has_nitro);
                    // This server's own first; others' only with Nitro.
                    let mut sections: Vec<(String, Vec<Sticker>)> = Vec::new();
                    if let Some(guild) = guild_id.and_then(|id| state.guilds.get(&id)) {
                        sections.push((guild.name.clone(), guild.stickers.clone()));
                    }
                    if nitro {
                        for guild in state.ordered_guilds() {
                            if Some(guild.id) != guild_id && !guild.stickers.is_empty() {
                                sections.push((guild.name.clone(), guild.stickers.clone()));
                            }
                        }
                    }
                    sections
                }))
            })
            .flatten()
        else {
            return None;
        };

        let popover = gtk::Popover::new();
        popover.set_parent(anchor);
        popover.set_position(gtk::PositionType::Top);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_size_request(400, 440);
        // Tabs: the servers' own stickers, and Discord's packs.
        let server_tab = gtk::ToggleButton::with_label("Server");
        let discord_tab = gtk::ToggleButton::with_label("Discord");
        discord_tab.set_group(Some(&server_tab));
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("linked");
        tabs.set_homogeneous(true);
        tabs.append(&server_tab);
        tabs.append(&discord_tab);
        content.append(&tabs);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Find stickers"));
        content.append(&search);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));
        content.append(&scroll);
        popover.set_child(Some(&content));
        popover.connect_closed(|popover| popover.unparent());

        // Opens on the servers' tab when there is anything on it.
        let has_server = sections.iter().any(|(_, stickers)| stickers.iter().any(|sticker| sticker.available));
        if has_server {
            server_tab.set_active(true);
        } else {
            discord_tab.set_active(true);
        }
        let sections = Rc::new(RefCell::new(sections));
        let fill: Rc<dyn Fn()> = {
            let (app, list, search, sections, popover, discord_tab) =
                (self.clone(), list.clone(), search.clone(), sections.clone(), popover.clone(), discord_tab.clone());
            Rc::new(move || {
                let discord = discord_tab.is_active();
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                let query = search.text().to_lowercase();
                let wanted = |sticker: &Sticker| {
                    sticker.available
                        && (query.is_empty()
                            || sticker.name.to_lowercase().contains(&query)
                            || sticker.tags.to_lowercase().contains(&query))
                };
                let packs = PACKS.with_borrow(Clone::clone);
                let all: Vec<(String, Vec<Sticker>)> = if discord {
                    packs
                        .iter()
                        .flat_map(|packs| packs.iter().map(|pack| (pack.name.clone(), pack.stickers.clone())))
                        .collect()
                } else {
                    sections.borrow().clone()
                };
                let mut any = false;
                for (name, stickers) in all {
                    let shown: Vec<&Sticker> = stickers.iter().filter(|sticker| wanted(sticker)).collect();
                    if shown.is_empty() {
                        continue;
                    }
                    any = true;
                    let heading = label(&name.to_uppercase(), &["caption-heading", "dim-label"]);
                    heading.set_xalign(0.0);
                    list.append(&heading);
                    let grid = gtk::FlowBox::new();
                    grid.set_selection_mode(gtk::SelectionMode::None);
                    grid.set_homogeneous(true);
                    grid.set_max_children_per_line(4);
                    grid.set_min_children_per_line(4);
                    for sticker in shown {
                        let button = gtk::Button::new();
                        button.add_css_class("flat");
                        button.add_css_class("kc-sticker-choice");
                        button.set_tooltip_text(Some(&sticker.name));
                        button.set_child(Some(&app.sticker_picture(sticker.id, sticker.format_type, PICKER_SIZE, false)));
                        let (app, popover, id) = (app.clone(), popover.clone(), sticker.id);
                        button.connect_clicked(move |_| {
                            popover.popdown();
                            app.send_sticker(id);
                        });
                        grid.append(&button);
                    }
                    list.append(&grid);
                }
                if !any && discord && packs.is_none() {
                    list.append(&crate::widgets::list_loader());
                } else if !any {
                    let empty = label(
                        if !discord && query.is_empty() {
                            "This server has no stickers"
                        } else {
                            "No stickers found"
                        },
                        &["dim-label"],
                    );
                    empty.set_margin_top(24);
                    list.append(&empty);
                }
            })
        };
        fill();
        {
            let fill = fill.clone();
            search.connect_search_changed(move |_| fill());
        }
        {
            let fill = fill.clone();
            discord_tab.connect_toggled(move |_| fill());
        }
        if PACKS.with_borrow(Option::is_none)
            && let Some((_, http, _)) = self.active()
        {
            let fill = fill.clone();
            spawn_local(self, async move { http.sticker_packs().await }, move |app, result| match result {
                Ok(packs) => {
                    PACKS.with_borrow_mut(|cached| *cached = Some(Rc::new(packs)));
                    fill();
                }
                Err(error) => app.set_status(&format!("Could not load Discord's stickers: {error}")),
            });
        }
        // Demos open it without a click, which a compositor won't grant a
        // grab for.
        if std::env::var_os("KUBECORD_DEMO").is_some() {
            popover.set_autohide(false);
        }
        popover.popup();
        search.grab_focus();
        Some(popover)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The web client's pick: (account time + message time) mod 6.
    #[test]
    fn a_join_message_offers_the_web_clients_sticker() {
        let at = |unix_ms: u64| Snowflake::from_unix_millis(unix_ms, 0);
        let me = at(1_600_000_000_000);
        assert_eq!(greet_sticker(Some(me), at(1_700_000_000_000)).0, GREET_STICKERS[(3_300_000_000_000u64 % 6) as usize].0);
        assert_eq!(greet_sticker(Some(me), at(1_700_000_000_001)).0, GREET_STICKERS[(3_300_000_000_001u64 % 6) as usize].0);
        assert_eq!(greet_sticker(None, at(1_700_000_000_000)).0, GREET_STICKERS[(1_700_000_000_000u64 % 6) as usize].0);
    }

    #[test]
    fn a_frame_becomes_a_texture_of_its_size() {
        let texture = frame_texture(vec![0xff00_ff00; 4], 2);
        assert_eq!((texture.width(), texture.height()), (2, 2));
    }
}
