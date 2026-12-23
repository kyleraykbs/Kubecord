//! Being dropped by a friend, a group DM or a server: what is kept of it,
//! and how it is said. [`crate::account_watch`] notices it.

use std::collections::HashSet;

use kc_core::Snowflake;

use crate::account_watch::{Removal, RemovalKind, Snapshot, with_saved, write_saved};

/// More removals than this at one login make one notification, not one each.
pub const SEPARATE_AT_MOST: usize = 3;

/// What happened, as a notification's title.
pub fn headline(removal: &Removal) -> String {
    match removal.kind {
        RemovalKind::Friend => format!("{} removed you as a friend", removal.name),
        RemovalKind::Group => format!("You were removed from {}", removal.name),
        RemovalKind::Server => format!("You're no longer in {}", removal.name),
    }
}

/// What happened, as the list says it under the name.
pub fn what(removal: &Removal) -> &'static str {
    match removal.kind {
        RemovalKind::Friend => "Removed you as a friend",
        RemovalKind::Group => "Removed you from the group",
        RemovalKind::Server => "Kicked or banned you, or was deleted",
    }
}

/// The notification for several removals found at once.
pub fn summary(removals: &[Removal]) -> (String, String) {
    let count = |kind| removals.iter().filter(|removal| removal.kind == kind).count();
    let mut parts = Vec::new();
    for (kind, one, many) in [
        (RemovalKind::Friend, "friend", "friends"),
        (RemovalKind::Group, "group DM", "group DMs"),
        (RemovalKind::Server, "server", "servers"),
    ] {
        match count(kind) {
            0 => {}
            1 => parts.push(format!("1 {one}")),
            n => parts.push(format!("{n} {many}")),
        }
    }
    let title = format!("Dropped by {} while Kubecord was closed", parts.join(", "));
    let mut names: Vec<&str> = removals.iter().map(|removal| removal.name.as_str()).take(5).collect();
    if removals.len() > names.len() {
        names.push("…");
    }
    (title, names.join(", "))
}

/// The rest of the notification for one removal.
pub fn details(removal: &Removal) -> String {
    let what = match removal.kind {
        RemovalKind::Friend | RemovalKind::Group => "",
        RemovalKind::Server => "You were kicked or banned, or the server was deleted.",
    };
    if removal.while_closed { format!("While Kubecord was closed. {what}").trim().to_owned() } else { what.to_owned() }
}

/// The notifications for what was found at a login: title, text and
/// picture of each.
pub fn notices(found: &[Removal]) -> Vec<(String, String, Option<String>)> {
    if found.len() > SEPARATE_AT_MOST {
        let (title, text) = summary(found);
        return vec![(title, text, None)];
    }
    found.iter().map(|removal| (headline(removal), details(removal), removal.icon.clone())).collect()
}

/// READY is in: compares what the account has (`now`; `related` is everyone
/// it has any relationship with) with what it had last time, keeps the new
/// snapshot, and lists and answers what went meanwhile, of the kinds
/// `wanted`.
pub fn after_login(
    user_id: Snowflake,
    mut now: Snapshot,
    related: &HashSet<String>,
    wanted: impl Fn(RemovalKind) -> bool,
) -> Vec<Removal> {
    let at = kc_state::time::unix_millis_now();
    let found = with_saved(user_id, |saved| {
        let found = match &saved.snapshot {
            Some(old) => {
                now.keep_names(old);
                // Nothing at all came: keep the old one, judge nothing.
                if now.is_empty() {
                    return Vec::new();
                }
                now.gone_since(old, related, at)
            }
            None => Vec::new(),
        };
        saved.snapshot = Some(now);
        let found: Vec<Removal> = found.into_iter().filter(|removal| wanted(removal.kind)).collect();
        saved.add_removals(found.clone());
        found
    });
    write_saved(user_id);
    found
}

/// Dropped just now; `list` puts it among the removals.
pub fn dropped(user_id: Snowflake, removal: &Removal, list: bool) {
    with_saved(user_id, |saved| {
        // Out of the snapshot at once, so a restart before it is redone
        // does not report it again.
        if let Some(snapshot) = &mut saved.snapshot {
            let had = match removal.kind {
                RemovalKind::Friend => &mut snapshot.friends,
                RemovalKind::Group => &mut snapshot.groups,
                RemovalKind::Server => &mut snapshot.guilds,
            };
            had.remove(&removal.id);
        }
        if list {
            saved.add_removals([removal.clone()]);
        }
    });
    write_saved(user_id);
}

/// Redoes the account's snapshot, so what it had stays known for the next
/// login.
pub fn retake(user_id: Snowflake, mut now: Snapshot) {
    let changed = with_saved(user_id, |saved| {
        // Not before this login's READY was compared with it.
        let Some(old) = &saved.snapshot else {
            return false;
        };
        now.keep_names(old);
        if now.is_empty() || &now == old {
            return false;
        }
        saved.snapshot = Some(now);
        true
    });
    if changed {
        write_saved(user_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removal(kind: RemovalKind, name: &str) -> Removal {
        Removal { kind, id: name.into(), name: name.into(), icon: None, at: 0, while_closed: true }
    }

    #[test]
    fn notices_say_what_happened() {
        assert_eq!(headline(&removal(RemovalKind::Friend, "Ada")), "Ada removed you as a friend");
        assert_eq!(headline(&removal(RemovalKind::Server, "Rust")), "You're no longer in Rust");
        let (title, body) = summary(&[
            removal(RemovalKind::Friend, "Ada"),
            removal(RemovalKind::Friend, "Grace"),
            removal(RemovalKind::Server, "Rust"),
            removal(RemovalKind::Server, "Nix"),
            removal(RemovalKind::Group, "Pals"),
        ]);
        assert_eq!(title, "Dropped by 2 friends, 1 group DM, 2 servers while Kubecord was closed");
        assert_eq!(body, "Ada, Grace, Rust, Nix, Pals");
    }
}
