//! Settings → Features: the optional extras, each switched on or off as a
//! whole, with its own options inside. Every feature reads its settings
//! from `CapturePreferences` where it runs; this page only edits them.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::settings::CapturePreferences;
use crate::settings_panel::{mark_declared, page_box, section_title};
use crate::shell::AppState;

type Get = fn(&CapturePreferences) -> bool;
type Set = fn(&mut CapturePreferences, bool);

impl AppState {
    pub(crate) fn features_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Features"));
        let intro = gtk::Label::new(Some(
            "Extras on top of Discord. Switch each on or off, and open it for its options. \
             None of them change what Discord's servers see of the app, except where a feature says so.",
        ));
        intro.set_wrap(true);
        intro.set_xalign(0.0);
        page.append(&intro);

        // Chat.
        let chat = group("Chat");
        self.feature(
            &chat,
            "Message Link Previews",
            "A link to a Discord message shows that message under it.",
            "message_link_embeds",
            |p| p.message_link_embeds,
            |p, on| p.message_link_embeds = on,
        );
        let reacted = self.feature(
            &chat,
            "Who Reacted",
            "Point at a reaction to see who reacted with it.",
            "who_reacted",
            |p| p.who_reacted,
            |p, on| p.who_reacted = on,
        );
        self.option(
            &reacted,
            "Faces Beside Reactions",
            "Show the first few people's faces next to each reaction. Asks Discord for the reactors of each message shown, which the website only does when you point at a reaction.",
            "who_reacted_inline",
            |p| p.who_reacted_inline,
            |p, on| p.who_reacted_inline = on,
        );
        self.feature(
            &chat,
            "Remove Link Tracking",
            "Take tracking parameters (utm_…, si=, fbclid and the like) out of links in messages you send.",
            "strip_tracking",
            |p| p.strip_tracking,
            |p, on| p.strip_tracking = on,
        );
        self.feature(
            &chat,
            "View Raw",
            "Adds View Raw to the menus of messages, channels, servers and people: the data Discord sent, to read or copy.",
            "view_raw",
            |p| p.view_raw,
            |p, on| p.view_raw = on,
        );
        page.append(&chat);

        // Servers and DMs.
        let places = group("Servers and DMs");
        self.feature(
            &places,
            "Show Hidden Channels",
            "List the channels you can't open, with a lock, so you can see they exist and read their topic.",
            "show_hidden_channels",
            |p| p.show_hidden_channels,
            |p, on| p.show_hidden_channels = on,
        );
        self.feature(
            &places,
            "Pin DMs",
            "Right-click a DM to pin it to the top of the list. Pins are kept on this computer, per account.",
            "pin_dms",
            |p| p.pin_dms,
            |p, on| p.pin_dms = on,
        );
        self.feature(
            &places,
            "Read All Button",
            "A button over the server list that marks every server read.",
            "read_all_button",
            |p| p.read_all_button,
            |p, on| p.read_all_button = on,
        );
        self.feature(
            &places,
            "Permissions Viewer",
            "Adds Permissions to the menus of members, roles and channels: what someone can do, and which roles and overrides decide it.",
            "permissions_viewer",
            |p| p.permissions_viewer,
            |p, on| p.permissions_viewer = on,
        );
        self.feature(
            &places,
            "Mutual Group DMs",
            "Profiles list the group DMs you share with that person.",
            "mutual_group_dms",
            |p| p.mutual_group_dms,
            |p, on| p.mutual_group_dms = on,
        );
        page.append(&places);

        // Account.
        let account = group("Account");
        let notifier = self.feature(
            &account,
            "Removal Notices",
            "Tell you when you're dropped: noticed as it happens, and on login for anything that happened while Kubecord was closed.",
            "relationship_notifier",
            |p| p.relationship_notifier,
            |p, on| p.relationship_notifier = on,
        );
        self.option(
            &notifier,
            "Friends",
            "Someone removes you as a friend.",
            "notify_friend_removed",
            |p| p.notify_friend_removed,
            |p, on| p.notify_friend_removed = on,
        );
        self.option(
            &notifier,
            "Group DMs",
            "Someone removes you from a group DM.",
            "notify_group_removed",
            |p| p.notify_group_removed,
            |p, on| p.notify_group_removed = on,
        );
        self.option(
            &notifier,
            "Servers",
            "You're kicked or banned from a server, or it's deleted.",
            "notify_server_removed",
            |p| p.notify_server_removed,
            |p, on| p.notify_server_removed = on,
        );
        let removals = adw::ActionRow::new();
        removals.set_title("Removals");
        removals.set_subtitle("Everyone and everything that dropped you, and when.");
        let show = gtk::Button::with_label("Show");
        show.set_valign(gtk::Align::Center);
        let app = self.clone();
        show.connect_clicked(move |_| app.show_removals());
        removals.add_suffix(&show);
        removals.set_activatable_widget(Some(&show));
        notifier.add_row(&removals);

        let joined = self.feature(
            &account,
            "Settings for New Servers",
            "When you join a server, give it these notification settings. They're saved to Discord, like changing them yourself.",
            "new_server_settings",
            |p| p.new_server_settings,
            |p, on| p.new_server_settings = on,
        );
        self.option(
            &joined,
            "Mute the Server",
            "No unread marks or notifications unless you're mentioned.",
            "new_server_mute",
            |p| p.new_server_mute,
            |p, on| p.new_server_mute = on,
        );
        self.option(
            &joined,
            "Suppress @everyone and @here",
            "",
            "new_server_suppress_everyone",
            |p| p.new_server_suppress_everyone,
            |p, on| p.new_server_suppress_everyone = on,
        );
        self.option(
            &joined,
            "Suppress All Role @mentions",
            "",
            "new_server_suppress_roles",
            |p| p.new_server_suppress_roles,
            |p, on| p.new_server_suppress_roles = on,
        );
        self.option(
            &joined,
            "Mute New Events",
            "",
            "new_server_mute_events",
            |p| p.new_server_mute_events,
            |p, on| p.new_server_mute_events = on,
        );
        self.option(
            &joined,
            "Hide Muted Channels",
            "",
            "new_server_hide_muted_channels",
            |p| p.new_server_hide_muted_channels,
            |p, on| p.new_server_hide_muted_channels = on,
        );
        self.option(
            &joined,
            "Mobile Push Notifications",
            "Leave on to still get this server's notifications on your phone.",
            "new_server_mobile_push",
            |p| p.new_server_mobile_push,
            |p, on| p.new_server_mobile_push = on,
        );
        self.option(
            &joined,
            "Say What Was Set",
            "After you join, a message lists the settings applied, with a way to change them.",
            "new_server_popup",
            |p| p.new_server_popup,
            |p, on| p.new_server_popup = on,
        );

        let devices = self.feature(
            &account,
            "New Device Alerts",
            "Tell you when a device you haven't seen before logs in to your account.",
            "new_device_alerts",
            |p| p.new_device_alerts,
            |p, on| p.new_device_alerts = on,
        );
        let list = adw::ActionRow::new();
        list.set_title("Logged-In Devices");
        list.set_subtitle("See where your account is logged in, and log devices out.");
        let open = gtk::Button::with_label("Show");
        open.set_valign(gtk::Align::Center);
        let app = self.clone();
        open.connect_clicked(move |_| app.show_devices());
        list.add_suffix(&open);
        list.set_activatable_widget(Some(&open));
        devices.add_row(&list);
        page.append(&account);

        // Media.
        let media = group("Media");
        self.feature(
            &media,
            "Open Media in the Window",
            "Pictures, videos and GIFs open over the chat, with the rest dimmed, as on Discord. A button on them still pops them out into a window of their own.",
            "media_in_window",
            |p| p.media_in_window,
            |p, on| p.media_in_window = on,
        );
        #[cfg(not(windows))]
        self.feature(
            &media,
            "Keep Videos Playing",
            "A YouTube video that is playing moves to a corner of the window when you open another chat, instead of stopping.",
            "mini_player",
            |p| p.mini_player,
            |p, on| p.mini_player = on,
        );
        page.append(&media);
        page
    }

    /// A feature's row: its switch turns it on or off, and opening it shows
    /// its options (added with [`AppState::option`]).
    fn feature(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        title: &str,
        subtitle: &str,
        key: &str,
        get: Get,
        set: Set,
    ) -> adw::ExpanderRow {
        let row = adw::ExpanderRow::new();
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_subtitle_lines(0);
        row.set_show_enable_switch(true);
        mark_declared(&row, key);
        row.set_enable_expansion(get(&self.capture.borrow()));
        // Closed until opened, whatever the switch: the page stays short.
        row.set_expanded(false);
        let app = self.clone();
        row.connect_enable_expansion_notify(move |row| {
            let on = row.enables_expansion();
            app.update_prefs(|prefs| set(prefs, on));
            app.features_changed();
        });
        group.add(&row);
        row
    }

    /// One of a feature's options, inside its row.
    fn option(
        self: &Rc<Self>,
        feature: &adw::ExpanderRow,
        title: &str,
        subtitle: &str,
        key: &str,
        get: Get,
        set: Set,
    ) -> adw::SwitchRow {
        let row = adw::SwitchRow::new();
        row.set_title(title);
        if !subtitle.is_empty() {
            row.set_subtitle(subtitle);
            row.set_subtitle_lines(0);
        }
        mark_declared(&row, key);
        row.set_active(get(&self.capture.borrow()));
        let app = self.clone();
        row.connect_active_notify(move |row| {
            let on = row.is_active();
            app.update_prefs(|prefs| set(prefs, on));
            app.features_changed();
        });
        feature.add_row(&row);
        row
    }

    /// A feature switched or changed: redraw what may show it.
    pub(crate) fn features_changed(self: &Rc<Self>) {
        self.sync_logger_pins();
        self.channels_fingerprint.set(None);
        self.rail_fingerprint.set(None);
        self.queue_render_all();
    }
}

fn group(title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.set_title(title);
    group
}
