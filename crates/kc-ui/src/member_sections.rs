//! Sections of the member list (a role, Online, Offline) folded away with a
//! click on their heading. Discord has no such thing, so it is kept here: per
//! server in `member_sections.json` in the data folder.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;

use kc_core::Snowflake;

use crate::shell::AppState;

const FILE: &str = "member_sections.json";

/// Per server (its id): the folded groups' ids.
type Record = HashMap<String, HashSet<String>>;

thread_local! {
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
}

fn path() -> Option<std::path::PathBuf> {
    kc_core::paths::data_dir().ok().map(|dir| dir.join(FILE))
}

fn with_record<R>(f: impl FnOnce(&mut Record) -> R) -> R {
    RECORD.with_borrow_mut(|slot| {
        let record = slot.get_or_insert_with(|| {
            path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        });
        f(record)
    })
}

/// The groups folded in a server.
pub(crate) fn folded(guild: Snowflake) -> HashSet<String> {
    with_record(|record| record.get(&guild.to_string()).cloned().unwrap_or_default())
}

/// Folds or unfolds `group` in `record`.
fn turn(record: &mut Record, guild: Snowflake, group: &str) {
    let groups = record.entry(guild.to_string()).or_default();
    if !groups.remove(group) {
        groups.insert(group.to_owned());
    }
    record.retain(|_, groups| !groups.is_empty());
}

fn toggle(guild: Snowflake, group: &str) {
    let text = with_record(|record| {
        turn(record, guild, group);
        serde_json::to_string(record)
    });
    let (Some(path), Ok(text)) = (path(), text) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(error) = std::fs::write(&path, text) {
        tracing::debug!(%error, "could not save the folded member sections");
    }
}

impl AppState {
    /// A section's heading, which folds and unfolds it: as a category's in
    /// the channel list.
    pub(crate) fn member_section_heading(self: &Rc<Self>, text: &str, guild: Snowflake, group: &str, folded: bool) -> gtk::Button {
        let heading = gtk::Button::new();
        heading.set_focus_on_click(false);
        heading.add_css_class("flat");
        heading.add_css_class("kc-category");
        heading.set_margin_top(10);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let arrow = gtk::Image::from_icon_name(if folded { "pan-end-symbolic" } else { "pan-down-symbolic" });
        arrow.set_pixel_size(12);
        content.append(&arrow);
        let name = gtk::Label::new(Some(text));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&name);
        heading.set_child(Some(&content));
        heading.update_state(&[gtk::accessible::State::Expanded(Some(!folded))]);
        let (app, group) = (Rc::downgrade(self), group.to_owned());
        heading.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                toggle(guild, &group);
                app.render_members();
            }
        });
        heading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_folds_in_its_own_server_only() {
        let mut record = Record::new();
        turn(&mut record, Snowflake::new(1), "online");
        turn(&mut record, Snowflake::new(2), "offline");
        assert_eq!(record["1"], HashSet::from(["online".to_owned()]));
        turn(&mut record, Snowflake::new(1), "online");
        assert_eq!(record.keys().collect::<Vec<_>>(), ["2"], "nothing is kept of a server with none folded");
    }
}
