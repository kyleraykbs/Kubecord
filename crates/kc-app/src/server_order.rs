//! The order of the server list: folders, and what a drag does to it.

use kc_core::Snowflake;
use kc_state::{GuildEntry, GuildFolder};

/// The colours a folder can have (Discord's choices); the first is the
/// default, saved as no colour.
pub const FOLDER_COLORS: [u32; 10] = [
    0x5865f2, 0x3498db, 0x1abc9c, 0x2ecc71, 0xf1c40f, 0xe67e22, 0xe74c3c, 0xe91e63, 0x9b59b6, 0x95a5a6,
];

/// One thing in the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailItem {
    Guild(Snowflake),
    Folder(i64),
}

/// Where a dragged item lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailDrop {
    Before(RailItem),
    After(RailItem),
    /// Onto a server (the two become a new folder) or a folder (joins it,
    /// last).
    Join(RailItem),
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Guild(Snowflake),
    Folder {
        id: i64,
        name: Option<String>,
        color: Option<u32>,
        guilds: Vec<Snowflake>,
    },
}

fn nodes(entries: &[GuildEntry]) -> Vec<Node> {
    entries
        .iter()
        .map(|entry| match entry {
            GuildEntry::Guild(id) => Node::Guild(*id),
            GuildEntry::Folder { id, name, color, guild_ids } => Node::Folder {
                id: *id,
                name: name.clone(),
                color: *color,
                guilds: guild_ids.clone(),
            },
        })
        .collect()
}

/// The folder a server is in, if any.
pub fn folder_of(entries: &[GuildEntry], guild: Snowflake) -> Option<i64> {
    entries.iter().find_map(|entry| match entry {
        GuildEntry::Folder { id, guild_ids, .. } if guild_ids.contains(&guild) => Some(*id),
        _ => None,
    })
}

/// What dropping `dragged` on `target` at `fraction` of its height (0 top,
/// 1 bottom) does. `None` where it cannot go.
pub fn drop_for(
    entries: &[GuildEntry],
    dragged: RailItem,
    target: RailItem,
    fraction: f64,
    open: bool,
) -> Option<RailDrop> {
    if dragged == target {
        return None;
    }
    let upper = fraction < 0.5;
    let half = |item| if upper { RailDrop::Before(item) } else { RailDrop::After(item) };
    let thirds = |item| {
        if fraction < 0.25 {
            RailDrop::Before(item)
        } else if fraction > 0.75 {
            RailDrop::After(item)
        } else {
            RailDrop::Join(item)
        }
    };
    match (dragged, target) {
        // A folder moves among the top-level items only.
        (RailItem::Folder(_), RailItem::Guild(guild)) if folder_of(entries, guild).is_some() => None,
        (RailItem::Folder(_), _) => Some(half(target)),
        // Inside a folder: above or below.
        (RailItem::Guild(_), RailItem::Guild(guild)) if folder_of(entries, guild).is_some() => {
            Some(half(target))
        }
        // An open folder's header: above it, or into it (first, as its
        // servers show under the header).
        (RailItem::Guild(_), RailItem::Folder(folder)) if open => {
            if fraction < 0.35 {
                return Some(RailDrop::Before(target));
            }
            let first = entries.iter().find_map(|entry| match entry {
                GuildEntry::Folder { id, guild_ids, .. } if *id == folder => guild_ids.first().copied(),
                _ => None,
            });
            Some(match first {
                Some(first) if RailItem::Guild(first) != dragged => RailDrop::Before(RailItem::Guild(first)),
                _ => RailDrop::Join(target),
            })
        }
        (RailItem::Guild(_), _) => Some(thirds(target)),
    }
}

/// The rail after `dragged` is dropped at `drop`, as the `guild_folders`
/// setting saves it, or `None` when nothing would change (or it cannot go
/// there). `new_folder` is the id for a folder the drop makes.
pub fn plan_rail_move(
    entries: &[GuildEntry],
    dragged: RailItem,
    drop: RailDrop,
    new_folder: i64,
) -> Option<Vec<GuildFolder>> {
    let before = nodes(entries);
    let mut list = before.clone();

    // Take the dragged item out.
    let moving = match dragged {
        RailItem::Guild(guild) => {
            if let Some(index) = list.iter().position(|node| *node == Node::Guild(guild)) {
                list.remove(index);
            } else {
                let folder = list.iter_mut().find_map(|node| match node {
                    Node::Folder { guilds, .. } if guilds.contains(&guild) => Some(guilds),
                    _ => None,
                })?;
                folder.retain(|id| *id != guild);
            }
            Node::Guild(guild)
        }
        RailItem::Folder(folder) => {
            let index = list
                .iter()
                .position(|node| matches!(node, Node::Folder { id, .. } if *id == folder))?;
            list.remove(index)
        }
    };

    let top_level = |list: &[Node], item: RailItem| {
        list.iter().position(|node| match (node, item) {
            (Node::Guild(id), RailItem::Guild(guild)) => *id == guild,
            (Node::Folder { id, .. }, RailItem::Folder(folder)) => *id == folder,
            _ => false,
        })
    };
    match drop {
        RailDrop::Before(target) | RailDrop::After(target) => {
            let after = usize::from(matches!(drop, RailDrop::After(_)));
            if let Some(index) = top_level(&list, target) {
                list.insert(index + after, moving);
            } else {
                // A server inside a folder: the dragged server goes beside
                // it; a folder cannot.
                let (RailItem::Guild(target), Node::Guild(guild)) = (target, &moving) else {
                    return None;
                };
                let guilds = list.iter_mut().find_map(|node| match node {
                    Node::Folder { guilds, .. } if guilds.contains(&target) => Some(guilds),
                    _ => None,
                })?;
                let index = guilds.iter().position(|id| *id == target)?;
                guilds.insert(index + after, *guild);
            }
        }
        RailDrop::Join(target) => {
            let Node::Guild(guild) = moving else {
                return None;
            };
            let index = top_level(&list, target)?;
            match &mut list[index] {
                Node::Guild(other) => {
                    let other = *other;
                    list[index] = Node::Folder {
                        id: new_folder,
                        name: None,
                        color: None,
                        guilds: vec![other, guild],
                    };
                }
                Node::Folder { guilds, .. } => guilds.push(guild),
            }
        }
    }

    list.retain(|node| !matches!(node, Node::Folder { guilds, .. } if guilds.is_empty()));
    if list == before {
        return None;
    }
    Some(
        list.into_iter()
            .map(|node| match node {
                Node::Guild(id) => GuildFolder {
                    guild_ids: vec![id],
                    ..GuildFolder::default()
                },
                Node::Folder { id, name, color, guilds } => GuildFolder {
                    id: Some(id),
                    name,
                    color,
                    guild_ids: guilds,
                },
            })
            .collect(),
    )
}

/// The rail as the `guild_folders` setting saves it, unchanged.
pub fn as_saved(entries: &[GuildEntry]) -> Vec<GuildFolder> {
    nodes(entries)
        .into_iter()
        .map(|node| match node {
            Node::Guild(id) => GuildFolder {
                guild_ids: vec![id],
                ..GuildFolder::default()
            },
            Node::Folder { id, name, color, guilds } => GuildFolder {
                id: Some(id),
                name,
                color,
                guild_ids: guilds,
            },
        })
        .collect()
}

/// A folder id no folder has, as the web client picks one (a random 32-bit
/// number).
pub fn fresh_folder_id(entries: &[GuildEntry]) -> i64 {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let hasher = std::collections::hash_map::RandomState::new().build_hasher();
        let id = i64::from(hasher.finish() as u32);
        let taken = entries
            .iter()
            .any(|entry| matches!(entry, GuildEntry::Folder { id: used, .. } if *used == id));
        if id != 0 && !taken {
            return id;
        }
    }
}

/// The id of a folder in `after` that `entries` did not have.
pub fn new_folder_of(entries: &[GuildEntry], after: &[GuildFolder]) -> Option<i64> {
    after.iter().filter(|folder| folder.is_folder()).find_map(|folder| {
        let id = folder.id?;
        let known = entries
            .iter()
            .any(|entry| matches!(entry, GuildEntry::Folder { id: old, .. } if *old == id));
        (!known).then_some(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(id: u64) -> GuildEntry {
        GuildEntry::Guild(Snowflake::new(id))
    }

    fn f(id: i64, guilds: &[u64]) -> GuildEntry {
        GuildEntry::Folder {
            id,
            name: Some("Games".into()),
            color: Some(0xff0000),
            guild_ids: guilds.iter().map(|id| Snowflake::new(*id)).collect(),
        }
    }

    fn guild(id: u64) -> RailItem {
        RailItem::Guild(Snowflake::new(id))
    }

    /// The saved list, written as the rail: `1` a server, `[7: 2 3]` a folder.
    fn shape(folders: &[GuildFolder]) -> String {
        folders
            .iter()
            .map(|folder| {
                let ids: Vec<String> = folder.guild_ids.iter().map(|id| id.to_string()).collect();
                match folder.id {
                    Some(id) => format!("[{id}: {}]", ids.join(" ")),
                    None => ids.join(" "),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn plan(entries: &[GuildEntry], dragged: RailItem, drop: RailDrop) -> Option<String> {
        plan_rail_move(entries, dragged, drop, 99).map(|folders| shape(&folders))
    }

    #[test]
    fn servers_move_above_and_below() {
        let rail = [g(1), g(2), g(3)];
        assert_eq!(plan(&rail, guild(3), RailDrop::Before(guild(1))).as_deref(), Some("3 1 2"));
        assert_eq!(plan(&rail, guild(1), RailDrop::After(guild(2))).as_deref(), Some("2 1 3"));
        // Where it already is: nothing to save.
        assert_eq!(plan(&rail, guild(1), RailDrop::Before(guild(2))), None);
    }

    #[test]
    fn a_server_dropped_on_another_makes_a_folder() {
        let rail = [g(1), g(2), g(3)];
        assert_eq!(plan(&rail, guild(3), RailDrop::Join(guild(1))).as_deref(), Some("[99: 1 3] 2"));
    }

    #[test]
    fn servers_join_and_leave_folders() {
        let rail = [g(1), f(7, &[2, 3])];
        assert_eq!(
            plan(&rail, guild(1), RailDrop::Join(RailItem::Folder(7))).as_deref(),
            Some("[7: 2 3 1]")
        );
        assert_eq!(plan(&rail, guild(1), RailDrop::Before(guild(3))).as_deref(), Some("[7: 2 1 3]"));
        assert_eq!(plan(&rail, guild(3), RailDrop::Before(guild(1))).as_deref(), Some("3 1 [7: 2]"));
        // The folder's name and colour stay.
        let kept = plan_rail_move(&rail, guild(3), RailDrop::Before(guild(1)), 99).unwrap();
        assert_eq!(kept[2].name.as_deref(), Some("Games"));
        assert_eq!(kept[2].color, Some(0xff0000));
    }

    #[test]
    fn an_emptied_folder_goes_away() {
        let rail = [g(1), f(7, &[2])];
        assert_eq!(plan(&rail, guild(2), RailDrop::Before(guild(1))).as_deref(), Some("2 1"));
    }

    #[test]
    fn folders_move_but_never_into_folders() {
        let rail = [g(1), f(7, &[2, 3]), f(8, &[4])];
        assert_eq!(
            plan(&rail, RailItem::Folder(8), RailDrop::Before(guild(1))).as_deref(),
            Some("[8: 4] 1 [7: 2 3]")
        );
        assert_eq!(plan(&rail, RailItem::Folder(8), RailDrop::Before(guild(2))), None);
        assert_eq!(plan(&rail, RailItem::Folder(8), RailDrop::Join(guild(1))), None);
        assert_eq!(drop_for(&rail, RailItem::Folder(8), guild(2), 0.1, false), None);
        assert_eq!(drop_for(&rail, RailItem::Folder(8), guild(1), 0.5, false), Some(RailDrop::After(guild(1))));
    }

    #[test]
    fn where_on_an_icon_decides_the_drop() {
        let rail = [g(1), g(2), f(7, &[3, 4])];
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.1, false), Some(RailDrop::Before(guild(2))));
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.5, false), Some(RailDrop::Join(guild(2))));
        assert_eq!(drop_for(&rail, guild(1), guild(2), 0.9, false), Some(RailDrop::After(guild(2))));
        // Inside a folder there is no joining, only above or below.
        assert_eq!(drop_for(&rail, guild(1), guild(3), 0.5, false), Some(RailDrop::After(guild(3))));
        // An open folder's header: below it means first inside it.
        assert_eq!(
            drop_for(&rail, guild(1), RailItem::Folder(7), 0.8, true),
            Some(RailDrop::Before(guild(3)))
        );
        assert_eq!(drop_for(&rail, guild(1), guild(1), 0.5, false), None);
    }
}
