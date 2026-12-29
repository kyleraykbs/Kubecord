//! The lazily loaded guild member list (gateway op 14 and
//! `GUILD_MEMBER_LIST_UPDATE`).

use std::collections::HashSet;

use kc_core::Snowflake;
use serde_json::Value;

use crate::channel::Overwrite;
use crate::permissions::VIEW_CHANNEL;

/// Discord identifies a guild's member list by its *audience*: the default
/// `"everyone"`, or a hash of the channel's view-permission overwrites when the
/// channel is restricted. A guild therefore has one member list per distinct
/// audience, keyed by this id -- storing a single list per guild lets an update
/// for one audience wipe another's rows. This computes the id for a channel the
/// same way the official client does (MurmurHash3 of the sorted overwrite
/// strings), so the right list can be selected for display.
pub fn compute_list_id(overwrites: &[Overwrite], _guild_id: Snowflake) -> String {
    let mut parts: Vec<String> = Vec::new();
    for overwrite in overwrites {
        if overwrite.allow & VIEW_CHANNEL != 0 {
            parts.push(format!("allow:{}", overwrite.id));
        } else if overwrite.deny & VIEW_CHANNEL != 0 {
            parts.push(format!("deny:{}", overwrite.id));
        }
    }
    if parts.is_empty() {
        return "everyone".to_owned();
    }
    parts.sort();
    murmur3_32(parts.join(",").as_bytes(), 0).to_string()
}

/// MurmurHash3 x86 32-bit, the variant Discord uses to key member lists.
pub(crate) fn murmur3_32(data: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;
    let mut hash = seed;
    let mut chunks = data.chunks_exact(4);
    for chunk in &mut chunks {
        let mut k = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        k = k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
        hash ^= k;
        hash = hash.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    let tail = chunks.remainder();
    if !tail.is_empty() {
        let mut k: u32 = 0;
        for (i, &byte) in tail.iter().enumerate() {
            k ^= u32::from(byte) << (8 * i);
        }
        k = k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
        hash ^= k;
    }
    hash ^= data.len() as u32;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85eb_ca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2_ae35);
    hash ^= hash >> 16;
    hash
}

/// The rows to subscribe to while rows `first` to `last` of `total` show:
/// the top hundred always, the hundred looked at and, near its end, the
/// next. Three at most, as the web client keeps it (known from its code;
/// no capture of a scrolled list yet).
pub fn ranges(first: usize, last: usize, total: usize) -> Vec<[u32; 2]> {
    let end = total.saturating_sub(1) / BLOCK;
    let from = (first / BLOCK).min(end);
    let to = ((last + AHEAD) / BLOCK).clamp(from, end).min(from + 1);
    let mut blocks = vec![0, from, to];
    blocks.dedup();
    blocks.into_iter().map(block_range).collect()
}

/// Members are subscribed to by the hundred.
const BLOCK: usize = 100;
/// Asked for this many rows before they show.
const AHEAD: usize = 40;

fn block_range(block: usize) -> [u32; 2] {
    [(block * BLOCK) as u32, (block * BLOCK + BLOCK - 1) as u32]
}

/// One row of the member list, in render order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberListItem {
    /// A group header: a hoisted role id, or `online` / `offline`.
    Group {
        id: String,
        count: u32,
    },
    Member {
        user_id: Snowflake,
    },
}

/// The member list of one guild as the server last described it. Rows that
/// were never synced (outside the subscribed ranges) are `None`.
#[derive(Clone, Debug, Default)]
pub struct MemberList {
    pub id: String,
    pub member_count: u32,
    pub online_count: u32,
    /// Member count per group id. Group rows inside `items` do not always
    /// carry their count; this table is refreshed with every update.
    pub group_counts: std::collections::HashMap<String, u32>,
    /// The group ids in the order they are listed.
    pub group_order: Vec<String>,
    pub items: Vec<Option<MemberListItem>>,
}

impl MemberList {
    pub fn parse_item(item: &Value) -> Option<MemberListItem> {
        if let Some(group) = item.get("group") {
            return Some(MemberListItem::Group {
                id: group["id"].as_str()?.to_owned(),
                count: group["count"].as_u64().unwrap_or(0) as u32,
            });
        }
        let user_id = item
            .pointer("/member/user/id")
            .and_then(Value::as_str)?
            .parse()
            .ok()?;
        Some(MemberListItem::Member { user_id })
    }

    /// SYNC: replaces the rows starting at `start`, growing the list.
    pub fn sync(&mut self, start: usize, items: Vec<Option<MemberListItem>>) {
        let end = start + items.len();
        if self.items.len() < end {
            self.items.resize(end, None);
        }
        for (offset, item) in items.into_iter().enumerate() {
            self.items[start + offset] = item;
        }
    }

    pub fn insert(&mut self, index: usize, item: Option<MemberListItem>) {
        if index <= self.items.len() {
            self.items.insert(index, item);
        }
    }

    pub fn update(&mut self, index: usize, item: Option<MemberListItem>) {
        if let Some(slot) = self.items.get_mut(index) {
            *slot = item;
        }
    }

    pub fn delete(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    /// How many rows the whole list has, those not known yet included.
    pub fn total(&self) -> usize {
        let groups = self.group_counts.values().filter(|count| **count > 0);
        groups.map(|count| *count as usize + 1).sum::<usize>().max(self.items.len())
    }

    /// The groups that have anyone, in order: where their heading is in the
    /// whole list, and how many are in them.
    fn groups(&self) -> impl Iterator<Item = (usize, &str, usize)> {
        let mut next = 0;
        self.group_order.iter().filter_map(move |id| {
            let count = self.group_counts.get(id).copied().filter(|count| *count > 0)? as usize;
            let at = next;
            next += count + 1;
            Some((at, id.as_str(), count))
        })
    }

    /// The list without the members of the `folded` groups: each row's place
    /// in the whole list, and the row where it is known. The headings are
    /// known from the counts, also far below what was subscribed to.
    pub fn unfolded<'a>(&'a self, folded: &'a HashSet<String>) -> impl Iterator<Item = (usize, Option<MemberListItem>)> + 'a {
        self.groups().flat_map(move |(at, id, count)| {
            let heading = MemberListItem::Group { id: id.to_owned(), count: count as u32 };
            let members = if folded.contains(id) { 0 } else { count };
            let known = move |place: usize| self.items.get(place).cloned().flatten().filter(|item| matches!(item, MemberListItem::Member { .. }));
            std::iter::once((at, Some(heading))).chain((at + 1..=at + members).map(move |place| (place, known(place))))
        })
    }

    /// How many rows [`Self::unfolded`] has.
    pub fn unfolded_total(&self, folded: &HashSet<String>) -> usize {
        self.groups().map(|(_, id, count)| if folded.contains(id) { 1 } else { count + 1 }).sum()
    }

    /// As [`ranges`], with groups folded: what to subscribe to while `rows`
    /// rows from the one at `place` show. What is folded is not asked for.
    pub fn unfolded_ranges(&self, folded: &HashSet<String>, place: usize, rows: usize) -> Vec<[u32; 2]> {
        let mut blocks = vec![0];
        let near = self.unfolded(folded).skip_while(|(at, _)| *at < place).take(rows + AHEAD);
        for (at, _) in near.filter(|(_, row)| !matches!(row, Some(MemberListItem::Group { .. }))) {
            if !blocks.contains(&(at / BLOCK)) {
                blocks.push(at / BLOCK);
            }
            if blocks.len() == 3 {
                break;
            }
        }
        blocks.into_iter().map(block_range).collect()
    }

    /// Known rows, in order.
    pub fn rows(&self) -> impl Iterator<Item = &MemberListItem> {
        self.items.iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: u64) -> Option<MemberListItem> {
        Some(MemberListItem::Member {
            user_id: Snowflake(id),
        })
    }

    #[test]
    fn ops_shift_rows_like_the_server_expects() {
        let mut list = MemberList::default();
        list.sync(0, vec![member(1), member(2), member(3)]);
        list.insert(1, member(9));
        assert_eq!(list.items, vec![member(1), member(9), member(2), member(3)]);
        list.delete(0);
        list.update(0, member(8));
        assert_eq!(list.items, vec![member(8), member(2), member(3)]);
        // Out-of-range ops are ignored rather than panicking.
        list.delete(50);
        list.update(50, member(1));
        list.insert(50, member(1));
        assert_eq!(list.items.len(), 3);
    }

    #[test]
    fn folded_groups_leave_their_headings() {
        let mut list = MemberList { group_order: ["7", "online", "none", "offline"].map(str::to_owned).to_vec(), ..MemberList::default() };
        list.group_counts = [("7", 2), ("online", 229), ("none", 0), ("offline", 300)].map(|(id, count)| (id.to_owned(), count)).into();
        let head = |id: &str, count| Some(MemberListItem::Group { id: id.to_owned(), count });
        list.sync(0, vec![head("7", 2), member(1), member(2), head("online", 229), member(3)]);
        let none = HashSet::new();
        assert_eq!(list.unfolded(&none).count(), 534);
        assert_eq!((list.unfolded_total(&none), list.total()), (534, 534));
        let folded = HashSet::from(["online".to_owned()]);
        let rows: Vec<_> = list.unfolded(&folded).take(6).collect();
        assert_eq!(rows, [(0, head("7", 2)), (1, member(1)), (2, member(2)), (3, head("online", 229)), (233, head("offline", 300)), (234, None)]);
        assert_eq!(list.unfolded_total(&folded), 305);
        // Who is offline is asked for past everyone folded away.
        assert_eq!(list.unfolded_ranges(&folded, 0, 15), [[0, 99], [200, 299]]);
        assert_eq!(list.unfolded_ranges(&folded, 380, 15), [[0, 99], [300, 399], [400, 499]]);
        let all = HashSet::from(["7", "online", "offline"].map(str::to_owned));
        assert_eq!(list.unfolded_ranges(&all, 0, 3), [[0, 99]]);
    }

    #[test]
    fn murmur3_matches_known_vectors() {
        // The canonical MurmurHash3 x86-32 test vectors (seed 0).
        assert_eq!(murmur3_32(b"", 0), 0);
        assert_eq!(murmur3_32(b"hello", 0), 613_153_351);
        assert_eq!(murmur3_32(b"The quick brown fox jumps over the lazy dog", 0), 776_992_547);
    }

    #[test]
    fn list_id_is_everyone_without_view_overwrites() {
        // No overwrites, or overwrites that do not touch VIEW_CHANNEL, are the
        // default audience.
        assert_eq!(compute_list_id(&[], Snowflake(1)), "everyone");
        let other = Overwrite {
            id: Snowflake(2),
            kind: Overwrite::ROLE,
            allow: 1 << 11,
            deny: 0,
        };
        assert_eq!(compute_list_id(&[other], Snowflake(1)), "everyone");
    }

    #[test]
    fn list_id_hashes_view_overwrites() {
        // A deny of VIEW_CHANNEL for @everyone plus an allow for a role hashes
        // the sorted "deny:.../allow:..." strings -- a stable, non-"everyone" id.
        let overwrites = vec![
            Overwrite {
                id: Snowflake(1),
                kind: Overwrite::ROLE,
                allow: 0,
                deny: VIEW_CHANNEL,
            },
            Overwrite {
                id: Snowflake(42),
                kind: Overwrite::ROLE,
                allow: VIEW_CHANNEL,
                deny: 0,
            },
        ];
        let id = compute_list_id(&overwrites, Snowflake(1));
        assert_ne!(id, "everyone");
        // sorted(["deny:1", "allow:42"]) = ["allow:42", "deny:1"] -> "allow:42,deny:1"
        assert_eq!(id, murmur3_32(b"allow:42,deny:1", 0).to_string());
    }

    #[test]
    fn the_rows_looked_at_and_the_next_are_asked_for() {
        assert_eq!(ranges(0, 25, 229), [[0, 99]]);
        assert_eq!(ranges(40, 65, 229), [[0, 99], [100, 199]]);
        assert_eq!(ranges(170, 195, 229), [[0, 99], [100, 199], [200, 299]]);
        assert_eq!(ranges(205, 228, 229), [[0, 99], [200, 299]], "nothing after the last");
        assert_eq!(ranges(70, 99, 100), [[0, 99]]);
        assert_eq!(ranges(0, 0, 0), [[0, 99]]);
        assert_eq!(ranges(380, 405, 5000), [[0, 99], [300, 399], [400, 499]]);
    }
}
