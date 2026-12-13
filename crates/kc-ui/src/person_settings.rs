//! Settings for one person, from the cog on their profile: for now, how
//! long the message logger keeps their messages.

use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::logger::{Keep, KeepPair};
use crate::shell::AppState;

/// The keep times a new rule for someone starts from.
pub(crate) const NEW_RULE: KeepPair = KeepPair {
    text: Keep::Forever,
    media: Keep::Year,
};

/// A short description of a rule: "Text forever · media 1 year".
pub(crate) fn describe(rule: KeepPair) -> String {
    let part = |keep: Keep| match keep {
        Keep::Off => "not kept".to_owned(),
        Keep::Forever => "forever".to_owned(),
        other => other.label().to_lowercase(),
    };
    format!("Text {} · media {}", part(rule.text), part(rule.media))
}

impl AppState {
    /// The rule set for `user`, if any.
    pub(crate) fn person_rule(&self, user: Snowflake) -> Option<KeepPair> {
        self.capture.borrow().logger_people.get(&user.to_string()).copied()
    }

    /// Sets (or with `None` removes) the rule for `user`.
    pub(crate) fn set_person_rule(self: &Rc<Self>, user: Snowflake, rule: Option<KeepPair>) {
        self.update_prefs(|prefs| match rule {
            Some(rule) => {
                prefs.logger_people.insert(user.to_string(), rule);
            }
            None => {
                prefs.logger_people.remove(&user.to_string());
            }
        });
    }

    /// The settings dialog for `user` (`name` as shown on their profile).
    pub(crate) fn show_person_settings(self: &Rc<Self>, user: Snowflake, name: &str) {
        let page = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::new();
        group.set_title("Message Logger");
        group.set_description(Some(
            "How long Kubecord keeps their messages, wherever they post them. This wins over the Message Logger's other rules, shorter or longer.",
        ));
        let custom = adw::SwitchRow::new();
        custom.set_title("Custom Times");
        custom.set_subtitle("Off, their messages follow the usual rules.");
        group.add(&custom);
        let labels: Vec<&str> = Keep::ALL.iter().map(|keep| keep.label()).collect();
        let combo = |title: &str, chosen: Keep| {
            let row = adw::ComboRow::new();
            row.set_title(title);
            row.set_model(Some(&gtk::StringList::new(&labels)));
            row.set_selected(Keep::ALL.iter().position(|keep| *keep == chosen).unwrap_or(0) as u32);
            group.add(&row);
            row
        };
        let rule = self.person_rule(user);
        let shown = rule.unwrap_or(NEW_RULE);
        let text = combo("Keep Their Text", shown.text);
        let media = combo("Keep Their Media", shown.media);
        custom.set_active(rule.is_some());
        let sync = {
            let app = self.clone();
            let (custom, text, media) = (custom.clone(), text.clone(), media.clone());
            move || {
                let on = custom.is_active();
                text.set_sensitive(on);
                media.set_sensitive(on);
                let pick = |row: &adw::ComboRow| Keep::ALL.get(row.selected() as usize).copied().unwrap_or(Keep::Forever);
                let rule = on.then(|| KeepPair { text: pick(&text), media: pick(&media) });
                if app.person_rule(user) != rule {
                    app.set_person_rule(user, rule);
                }
            }
        };
        let sync = Rc::new(sync);
        text.set_sensitive(rule.is_some());
        media.set_sensitive(rule.is_some());
        {
            let sync = sync.clone();
            custom.connect_active_notify(move |_| sync());
        }
        {
            let sync = sync.clone();
            text.connect_selected_notify(move |_| sync());
        }
        media.connect_selected_notify(move |_| sync());
        page.add(&group);

        let dialog = adw::Dialog::new();
        dialog.set_title(&format!("Settings for {name}"));
        dialog.set_content_width(460);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&page));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_reads_plainly() {
        assert_eq!(describe(NEW_RULE), "Text forever · media 1 year");
        assert_eq!(
            describe(KeepPair { text: Keep::Week, media: Keep::Off }),
            "Text 1 week · media not kept"
        );
    }
}
