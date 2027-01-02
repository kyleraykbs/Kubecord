//! Development aid: demo `nitro`, a profile with everything Nitro has, made
//! up here. Nothing is asked of Discord.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use kc_http::cdn;
use libadwaita::prelude::*;
use serde_json::json;

use crate::moving::Scene;
use crate::shell::AppState;

/// Writes an animated PNG of `frames`, whose pixels `color` says: from x and
/// y, both 0 to 1, and how far along it is.
fn draw(file: PathBuf, (width, height): (u32, u32), frames: u32, color: impl Fn(f32, f32, f32) -> [f32; 4]) -> Option<PathBuf> {
    let mut encoder = png::Encoder::new(File::create(&file).ok()?, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    if frames > 1 {
        encoder.set_animated(frames, 0).ok()?;
        encoder.set_frame_delay(1, 20).ok()?;
    }
    let mut writer = encoder.write_header().ok()?;
    for frame in 0..frames {
        let along = frame as f32 / frames as f32;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let color = color(x as f32 / width as f32, y as f32 / height as f32, along);
                pixels.extend(color.map(|part| (part.clamp(0.0, 1.0) * 255.0) as u8));
            }
        }
        writer.write_image_data(&pixels).ok()?;
    }
    writer.finish().ok()?;
    Some(file)
}

const NONE: [f32; 4] = [0.0; 4];

/// Petals that fall.
fn petals(x: f32, y: f32, along: f32) -> [f32; 4] {
    for n in 0..14 {
        let n = n as f32;
        let across = (n * 0.618).fract() + 0.03 * (along * 6.28 + n).sin();
        let down = (n * 0.37 + along).fract();
        if ((x - across) * 300.0).hypot((y - down) * 586.0) < 6.0 {
            return [1.0, 0.72, 0.82, 0.95];
        }
    }
    NONE
}

/// Hills of cloud with a sun behind, along the top of a card.
fn clouds(x: f32, y: f32, _: f32) -> [f32; 4] {
    let (across, down) = (x * 1312.0, y * 460.0);
    for n in 0..9 {
        let centre = n as f32 * 164.0;
        if (across - centre).hypot(down - 330.0) < 95.0 {
            return [0.93, 0.9, 1.0, 1.0];
        }
    }
    let sun = (across - 656.0).hypot(down - 200.0);
    if sun < 170.0 { [1.0, 0.75, 0.35, 1.0] } else { NONE }
}

/// The memory in use, in MB. For people to read: no check depends on it.
fn memory() -> u64 {
    let pages = std::fs::read_to_string("/proc/self/statm").ok().and_then(|all| all.split(' ').nth(1)?.parse::<u64>().ok());
    pages.unwrap_or(0) * 4096 / 1_000_000
}

/// Writes down how far apart frames are, in milliseconds.
fn frame_times(window: &impl IsA<gtk::Widget>) -> Rc<std::cell::RefCell<Vec<f64>>> {
    let all = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (weak, last) = (Rc::downgrade(&all), std::cell::Cell::new(None::<std::time::Instant>));
    window.add_tick_callback(move |_, _| {
        let Some(all) = weak.upgrade() else { return glib::ControlFlow::Break };
        if let Some(last) = last.replace(Some(std::time::Instant::now())) {
            all.borrow_mut().push(last.elapsed().as_secs_f64() * 1000.0);
        }
        glib::ControlFlow::Continue
    });
    all
}

fn told(what: &str, times: &[f64]) {
    let most = times.iter().copied().fold(0.0, f64::max);
    let late = times.iter().filter(|time| **time > 25.0).count();
    let when: Vec<String> = times.iter().enumerate().filter(|(_, time)| **time > 25.0).map(|(n, time)| format!("{time:.0} at {n}")).collect();
    eprintln!("nitro: {what}: {} frames, the longest {most:.1} ms, {late} over 25 ms ({}), {} MB", times.len(), when.join(", "), memory());
}

/// Threads decoding pictures right now.
fn decoders() -> usize {
    let Ok(all) = std::fs::read_dir("/proc/self/task") else { return 0 };
    all.flatten().filter(|task| std::fs::read_to_string(task.path().join("comm")).is_ok_and(|name| name.trim() == "kc-moving")).count()
}

impl AppState {
    /// Makes the pictures and says where they are.
    fn nitro_pictures(&self, folder: &Path, user: Snowflake) -> Option<()> {
        let pretend = crate::images::pretend;
        let banner = draw(folder.join("banner.png"), (300, 106), 12, |x, y, along| {
            let wave = ((x * 3.0 + y - along) * 6.28).sin() * 0.5 + 0.5;
            [0.35 + 0.6 * wave, 0.25 + 0.3 * y, 0.9 - 0.4 * wave, 1.0]
        })?;
        let hash = "a_0123456789abcdef0123456789abcdef";
        let still = cdn::user_banner(user, hash, 600);
        pretend(&cdn::moving(&still, 600)?, banner.clone());
        pretend(&cdn::in_size(&still, 1024), banner.clone());
        pretend(&still, banner);
        let face = draw(folder.join("face.png"), (128, 128), 12, |x, y, along| {
            let turned = (y - 0.5).atan2(x - 0.5) + along * 6.28;
            // See-through but for a part that goes round.
            let there = if turned.sin() > 0.0 { 1.0 } else { 0.0 };
            [0.5 + 0.5 * turned.sin(), 0.45, 0.5 + 0.5 * turned.cos(), there]
        })?;
        for size in [32, 40, 44, 48, 64, 80, 96, 128, 160, 240, 256] {
            let still = cdn::user_avatar(user, Some(hash), size);
            for pixels in [22, 28, 32, 40, 44, 48, 60, 64, 80, 96, 120, 160, 240, 256, 320] {
                pretend(&cdn::moving(&still, pixels)?, face.clone());
            }
            pretend(&still, face.clone());
            pretend(&cdn::in_size(&still, size), face.clone());
        }
        // A real decoration, when there is one to look at.
        let around = match std::env::var_os("KUBECORD_NITRO_DECORATION") {
            Some(file) => PathBuf::from(file),
            None => draw(folder.join("around.png"), (288, 288), 12, |x, y, along| {
                let (x, y) = (x - 0.5, y - 0.5);
                let turned = (y.atan2(x) / 6.28 + along).rem_euclid(1.0);
                if (0.42..0.49).contains(&x.hypot(y)) { [1.0, turned, 0.3, 1.0] } else { NONE }
            })?,
        };
        for moves in [true, false] {
            pretend(&cdn::shop_picture(Snowflake::new(71), None, moves), around.clone());
        }
        pretend("demo:petals", draw(folder.join("petals.png"), (300, 586), 16, petals)?);
        let flash = |_: f32, y: f32, along: f32| [1.0, 0.9, 0.95, (1.0 - (y - along).abs() * 5.0).max(0.0) * 0.8];
        pretend("demo:opening", draw(folder.join("opening.png"), (150, 293), 12, flash)?);
        pretend(&cdn::shop_picture(Snowflake::new(73), Some("1"), false), draw(folder.join("clouds.png"), (656, 230), 1, clouds)?);
        let sides = |x: f32, _: f32, _: f32| if !(0.05..0.95).contains(&x) { [0.75, 0.68, 1.0, 1.0] } else { NONE };
        pretend(&cdn::shop_picture(Snowflake::new(73), Some("2"), false), draw(folder.join("sides.png"), (1312, 400), 1, sides)?);
        Some(())
    }

    /// Sixty DMs; every other one is with somebody whose name has a font and
    /// colours of its own.
    fn many_named_dms(self: &Rc<Self>) {
        let Some(store) = self.with_session(|session| session.store.clone()) else { return };
        for n in 0..60u64 {
            let mut who = json!({"id": (8_810_000 + n).to_string(), "username": format!("person{n}"), "global_name": format!("Person {n}")});
            if n % 2 == 1 {
                who["global_name"] = json!(format!("★ | named {n}"));
                let font = [3, 6, 7, 8, 10, 12, 14][n as usize / 2 % 7];
                let colors: &[u32] = if n % 4 == 1 { &[0x5bcefa, 0xb080ff] } else { &[] };
                who["display_name_styles"] = json!({"font_id": font, "effect_id": 2, "colors": colors});
            }
            store.apply("CHANNEL_CREATE", &json!({"id": (8_820_000 + n).to_string(), "type": 1, "last_message_id": (9_100_000_000_100 - n).to_string(), "recipients": [who]}));
        }
        self.names_changed();
        // None is cut off: there is room for all of them.
        let app = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
            fn labels(widget: &gtk::Widget, found: &mut Vec<gtk::Label>) {
                if let Some(label) = widget.downcast_ref::<gtk::Label>().filter(|label| label.has_css_class("kc-channel-name")) {
                    found.push(label.clone());
                }
                let mut child = widget.first_child();
                while let Some(widget) = child {
                    labels(&widget, found);
                    child = widget.next_sibling();
                }
            }
            let mut found = Vec::new();
            labels(app.window.upcast_ref(), &mut found);
            let cut: Vec<_> = found.iter().filter(|label| label.layout().is_ellipsized()).collect();
            for label in &cut {
                let other = label.create_pango_layout(None);
                other.set_markup(&label.label());
                eprintln!("nitro: cut off: {} given {} wants {:?}, its letters {:?} of 1024", label.text(), label.width(), label.measure(gtk::Orientation::Horizontal, -1), other.size());
            }
            eprintln!("nitro: {} of {} names are cut off: {}", cut.len(), found.len(), if cut.is_empty() { "ok" } else { "FAULT" });
        });
    }

    /// Demo `nitro`: the profile of someone with a moving banner and avatar,
    /// a decoration, two colours, an effect and a frame. Everything must
    /// play, and nothing be left of it once the profile is closed. Ends with
    /// PASS. `KUBECORD_NITRO_LOOK` stops with the profile open, and
    /// `KUBECORD_NITRO_EFFECT` picks the effect of the name.
    pub(crate) fn nitro_demo(self: &Rc<Self>, store: &kc_state::Store, guild: u64, person: u64) {
        let user = Snowflake::new(person);
        let folder = std::env::temp_dir().join(format!("kc-nitro-{}", std::process::id()));
        let made = std::fs::create_dir_all(&folder).is_ok() && self.nitro_pictures(&folder, user).is_some();
        let hash = "a_0123456789abcdef0123456789abcdef";
        let effect = std::env::var("KUBECORD_NITRO_EFFECT").ok().and_then(|effect| effect.parse().ok()).unwrap_or(2);
        // `KUBECORD_NITRO_NAME=<font>:<name>`: somebody else's name.
        let own = std::env::var("KUBECORD_NITRO_NAME").unwrap_or_else(|_| "0:Ada Lovelace".to_owned());
        let (font, called) = own.split_once(':').unwrap_or(("0", &own));
        let font: u32 = font.parse().unwrap_or(0);
        let names = json!({"font_id": font, "effect_id": effect, "colors": [0x5bcefa, 0xf5a9b8, 0xffffff, 0xf5a9b8, 0x5bcefa]});
        let who = json!({"id": person.to_string(), "username": "ada", "global_name": called, "avatar": hash,
            "avatar_decoration_data": {"asset": "a_1", "sku_id": "71"}, "display_name_styles": names,
            "primary_guild": {"identity_guild_id": guild.to_string(), "identity_enabled": true, "tag": "DRAW", "badge": null}});
        store.apply("GUILD_MEMBER_UPDATE", &json!({"guild_id": guild.to_string(), "user": who, "roles": []}));
        store.apply("CHANNEL_CREATE", &json!({"id": "8800021", "type": 1, "last_message_id": "9100000000005", "recipients": [who]}));
        crate::nitro::know(Snowflake::new(72), json!({"items": [{"type": 1, "reducedMotionSrc": "demo:petals", "effects": [
            {"src": "demo:opening", "loop": false, "duration": 1000, "start": 0, "position": {"x": 0, "y": 0}, "zIndex": 101},
            {"src": "demo:petals", "loop": true, "loopDelay": 0, "duration": 2000, "start": 500, "position": {"x": 0, "y": 0}, "zIndex": 100}]}]}));
        crate::nitro::know(Snowflake::new(73), json!({"items": [{"type": 3, "inner_width": 1200, "overflow_top": 304, "overflow_bottom": 212,
            "overflow_horizontal": 56, "layers": [
                {"id": "1", "type": "staple", "order": "back", "anchor": "top", "responsive": false},
                {"id": "2", "type": "border", "order": "front", "anchor": "center", "responsive": false}]}]}));
        let colors = [0x8a2be2, 0x20b0c0];
        let profile = json!({"user": who, "user_profile": {"bio": "Counting engines since 1843.", "pronouns": "she/her", "banner": hash,
                "theme_colors": colors, "collectibles": [{"sku_id": "72", "type": 1}, {"sku_id": "73", "type": 3}]},
            "connected_accounts": [], "mutual_guilds": [], "mutual_friends": []});
        if let Some((_, http, _)) = self.active() {
            for guild in [None, Some(Snowflake::new(guild))] {
                http.seed_profile(user, guild, profile.clone());
            }
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let mut good = true;
            let mut check = |what: &str, ok: bool| {
                eprintln!("nitro: {what}: {}", if ok { "ok" } else { "FAULT" });
                good &= ok;
            };
            check("the pictures were made", made);
            // Only the list, for a mouse of its own (`KUBECORD_NITRO_LIST`).
            if let Ok(how) = std::env::var("KUBECORD_NITRO_LIST") {
                // `many`: a long one, every other person with a name in a font.
                // `busy`: the status of the first keeps changing.
                if how == "busy" {
                    let store = app.with_session(|session| session.store.clone());
                    glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
                        thread_local!(static TIMES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
                        TIMES.set(TIMES.get() + 1);
                        if let Some(store) = &store {
                            store.apply("PRESENCE_UPDATE", &json!({"user": {"id": person.to_string()}, "status": "online", "client_status": {"desktop": "online"},
                                "activities": [{"type": 4, "id": "custom", "name": "Custom Status", "state": format!("Counting: {}", TIMES.get())}]}));
                        }
                        app.queue_sidebar();
                        glib::ControlFlow::Continue
                    });
                    return;
                }
                if how == "many" {
                    app.many_named_dms();
                }
                return;
            }
            if std::env::var_os("KUBECORD_NITRO_LOOK").is_some() {
                libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
            }
            crate::steady::wait(1200).await;
            app.capture.borrow_mut().animate_gifs_unfocused = true;
            crate::animation::set_animate_unfocused(true);
            let before = crate::moving::live();
            check("nobody is pointed at, so nothing plays", decoders() == 0);
            let anchor = app.window.clone().upcast::<gtk::Widget>();
            eprintln!("nitro: before: {} MB", memory());
            let times = frame_times(&app.window);
            let switch = |on: bool| {
                app.update_prefs(|prefs| {
                    (prefs.profile_colors, prefs.profile_effects, prefs.profile_frames, prefs.profile_backdrop) = (on, on, on, on);
                    (prefs.moving_banners, prefs.moving_avatars, prefs.avatar_decorations, prefs.name_effects) = (on, on, on, on);
                    prefs.profile_banners = on;
                });
                // As the switches in the settings do.
                app.names_changed();
            };
            if std::env::var_os("KUBECORD_NITRO_TIMES").is_some() {
                for (what, on) in [("plain", false), ("plain again", false), ("nitro", true), ("nitro again", true), ("nitro a third time", true)] {
                    switch(on);
                    crate::steady::wait(1000).await;
                    times.borrow_mut().clear();
                    app.show_profile(user, &anchor);
                    crate::steady::wait(1500).await;
                    told(&format!("{what}, opened"), &times.take());
                    if let Some(dialog) = app.window.visible_dialog() {
                        dialog.close();
                    }
                    crate::steady::wait(1000).await;
                    told(&format!("{what}, closed"), &times.take());
                }
            }
            crate::steady::wait(300).await;
            times.borrow_mut().clear();
            app.show_profile(user, &anchor);
            let scenes = || {
                let Some(dialog) = app.window.visible_dialog() else { return Vec::new() };
                crate::rail::descendants(dialog.upcast_ref()).into_iter().filter_map(|widget| widget.downcast::<Scene>().ok()).collect::<Vec<_>>()
            };
            // Banner, avatar, effect, and the frame's two.
            check("all that belongs to it is there", crate::steady::until(|| scenes().len() == 5).await);
            check("banner, avatar and effect move", crate::steady::until(|| scenes().iter().filter(|scene| scene.moves_now()).count() == 3).await);
            let find = |class: &str| crate::rail::descendants(app.window.upcast_ref()).into_iter().find(|widget| widget.has_css_class(class) && widget.is_mapped());
            let still_shows = |avatar: &gtk::Widget| avatar.first_child().is_some_and(|picture| picture.opacity() > 0.0);
            check("the still avatar is not behind the moving one", find("kc-profile-avatar").is_some_and(|avatar| !still_shows(&avatar)));
            let behind = || {
                let Some(dialog) = app.window.visible_dialog() else { return false };
                crate::rail::descendants(dialog.upcast_ref()).into_iter().filter_map(|widget| widget.downcast::<crate::nitro::Backdrop>().ok()).any(|back| back.has_picture())
            };
            check("their banner is behind it too", crate::steady::until(behind).await);
            let stretched = || {
                let dialog = app.window.visible_dialog()?;
                crate::rail::descendants(dialog.upcast_ref()).into_iter().filter_map(|widget| widget.downcast::<crate::nitro::Backdrop>().ok()).find_map(|back| back.stretched())
            };
            let in_shape = || stretched().is_some_and(|(across, down)| (across / down - 1.0).abs() < 0.02);
            check("it is not out of shape", crate::steady::until(in_shape).await);
            eprintln!("nitro: the banner behind is drawn {:?} times its size", stretched());
            check("it has its owner's colours", find("kc-profile-tinted").is_some());
            if let (Some(window), Some(card)) = (find("kc-profile-window"), find("kc-profile-card")) {
                let place = card.compute_bounds(&window).map(|at| (at.x() as i32, at.y() as i32, at.width() as i32, at.height() as i32));
                eprintln!("nitro: window {} by {}, card at {place:?}", window.width(), window.height());
            }
            if std::env::var_os("KUBECORD_NITRO_LOOK").is_some() {
                return;
            }
            told("opening", &times.take());
            crate::steady::wait(2500).await;
            told("playing", &times.take());
            check("the opening is over, the other four go on", crate::steady::until(|| decoders() == 4).await);
            if let Some(dialog) = app.window.visible_dialog() {
                dialog.close();
            }
            check("closed, nothing plays", crate::steady::until(|| decoders() == 0).await);
            check("and nothing of it is left", crate::steady::until(|| crate::moving::live() <= before).await);
            crate::steady::wait(500).await;
            told("closed", &times.take());
            // In a list: gone while it moves, back once it does not.
            let listed = crate::rail::descendants(app.window.upcast_ref()).into_iter().filter_map(|widget| widget.downcast::<Scene>().ok());
            let listed = listed.filter(|scene| scene.is_mapped()).find_map(|scene| Some((scene.parent()?.first_child()?.downcast::<libadwaita::Avatar>().ok()?, scene)));
            check("someone with a moving avatar is in a list", listed.is_some());
            if let Some((avatar, scene)) = listed {
                scene.set_hovered(true);
                check("pointed at, it moves and the still is gone", crate::steady::until(|| scene.moves_now() && !still_shows(avatar.upcast_ref())).await);
                scene.set_hovered(false);
                check("and is back after", !scene.moves_now() && still_shows(avatar.upcast_ref()));
            }
            // A switch takes effect the next time.
            switch(false);
            app.show_profile(user, &anchor);
            crate::steady::wait(1500).await;
            check("switched off, no picture of theirs is left in the profile", scenes().is_empty() && !behind() && find("kc-profile-tinted").is_none());
            check("nor around avatars elsewhere", crate::steady::until(|| crate::moving::live() == 0 && decoders() == 0).await);
            if std::env::var_os("KUBECORD_NITRO_OFF").is_some() {
                return;
            }
            if let Some(dialog) = app.window.visible_dialog() {
                dialog.close();
            }
            let _ = std::fs::remove_dir_all(&folder);
            eprintln!("nitro: {}", if good { "PASS" } else { "FAIL" });
            app.window.close();
        });
    }
}
