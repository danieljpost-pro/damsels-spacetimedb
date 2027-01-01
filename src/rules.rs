//! Game rules shared by reducers and views.
//!
//! The decisions are plain functions so they can be unit tested; the database
//! lookups that feed them are at the bottom.

use std::collections::BTreeSet;

use spacetimedb::LocalReadOnly;

use crate::models::activity::activity__view;
use crate::models::enums::ActivityStatus;
use crate::models::player::player_category_preference__view;
use crate::models::player_activity::{
    player_activity__view, player_not_wanted_activity__view, player_unlocked_activity__view,
};
use crate::models::room::room_member__view;

/// Categories with an ID below this are the defaults for players without preferences.
pub const DEFAULT_CATEGORY_THRESHOLD: u64 = 100;

/// What one room member contributes to the shared activity list.
#[derive(Default)]
pub struct MemberRules {
    pub unlocked: BTreeSet<u64>,
    /// Activities already done. They can be repeated with someone who hasn't.
    pub completed: BTreeSet<u64>,
    /// Chosen categories. Empty means the defaults.
    pub categories: BTreeSet<u64>,
    pub not_wanted: BTreeSet<u64>,
}

impl MemberRules {
    fn allows_category(&self, category_id: u64) -> bool {
        if self.categories.is_empty() {
            category_id < DEFAULT_CATEGORY_THRESHOLD
        } else {
            self.categories.contains(&category_id)
        }
    }
}

/// Activities new to at least one member and unlocked or already done by the
/// rest, in every member's categories, and marked "not wanted" by nobody.
pub fn shared_activity_ids(
    members: &[MemberRules],
    category_of: impl Fn(u64) -> Option<u64>,
) -> Vec<u64> {
    // Completing an activity removes it from that member's unlocked list
    let new_to_someone: BTreeSet<u64> = members.iter().flat_map(|m| &m.unlocked).copied().collect();
    new_to_someone
        .into_iter()
        .filter(|id| members.iter().all(|m| m.unlocked.contains(id) || m.completed.contains(id)))
        .filter(|id| !members.iter().any(|m| m.not_wanted.contains(id)))
        .filter(|id| {
            category_of(*id).is_some_and(|cat| members.iter().all(|m| m.allows_category(cat)))
        })
        .collect()
}

/// Index of the weight that `point` falls in, for `point` in `0..sum(weights)`.
pub fn pick_weighted(weights: &[u64], point: u64) -> Option<usize> {
    let mut cumulative = 0;
    weights.iter().position(|weight| {
        cumulative += weight;
        point < cumulative
    })
}

/// The player who should own a room, given its `(joined_at, seat_id, player_id)` seats.
///
/// A seated owner stays. Otherwise the longest-present member takes over.
/// `None` means the room is empty, and the next person to join will own it.
pub fn room_owner<T: Ord>(current: u64, seats: impl IntoIterator<Item = (T, u64, u64)>) -> Option<u64> {
    let seats: Vec<_> = seats.into_iter().collect();
    if seats.iter().any(|(_, _, player_id)| *player_id == current) {
        return Some(current);
    }
    seats.into_iter().min().map(|(_, _, player_id)| player_id)
}

/// Activities the whole room can do. The lobby list, "Choose for me" and
/// selecting an activity all use this, so they cannot disagree.
pub fn room_available_activity_ids(db: &LocalReadOnly, room_id: u64) -> Vec<u64> {
    let members: Vec<MemberRules> = db.room_member()
        .room_id()
        .filter(&room_id)
        .map(|seat| MemberRules {
            unlocked: db.player_unlocked_activity()
                .player_id()
                .filter(&seat.player_id)
                .map(|ua| ua.activity_id)
                .collect(),
            completed: db.player_activity()
                .player_id()
                .filter(&seat.player_id)
                .filter(|pa| pa.status == ActivityStatus::Completed)
                .map(|pa| pa.activity_id)
                .collect(),
            categories: db.player_category_preference()
                .player_id()
                .filter(&seat.player_id)
                .map(|p| p.category_id)
                .collect(),
            not_wanted: db.player_not_wanted_activity()
                .player_id()
                .filter(&seat.player_id)
                .map(|nw| nw.activity_id)
                .collect(),
        })
        .collect();

    shared_activity_ids(&members, |id| db.activity().id().find(&id).map(|a| a.category_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(unlocked: &[u64], categories: &[u64], not_wanted: &[u64]) -> MemberRules {
        MemberRules {
            unlocked: unlocked.iter().copied().collect(),
            categories: categories.iter().copied().collect(),
            not_wanted: not_wanted.iter().copied().collect(),
            ..Default::default()
        }
    }

    /// Activities 1-9 are in category 1, 10-19 in category 2, 20+ in category 1000.
    fn category(id: u64) -> Option<u64> {
        Some(match id {
            1..=9 => 1,
            10..=19 => 2,
            20..=29 => 1000,
            _ => return None,
        })
    }

    #[test]
    fn only_activities_unlocked_by_everyone_are_shared() {
        let members = [member(&[1, 2, 3], &[1], &[]), member(&[2, 3, 4], &[1], &[])];
        assert_eq!(shared_activity_ids(&members, category), [2, 3]);
    }

    #[test]
    fn completed_activity_returns_only_for_someone_new_to_it() {
        let done = || MemberRules { completed: [1].into(), ..member(&[2], &[1], &[]) };
        assert_eq!(shared_activity_ids(&[done(), done()], category), [2]);
        assert_eq!(shared_activity_ids(&[done(), done(), member(&[1, 2], &[1], &[])], category), [1, 2]);
        // Still locked for the newcomer
        assert_eq!(shared_activity_ids(&[done(), member(&[2], &[1], &[])], category), [2]);
        // Done by one, locked for another, new to a third
        assert_eq!(shared_activity_ids(&[done(), member(&[2], &[1], &[]), member(&[1, 2], &[1], &[])], category), [2]);
        // Someone who has done it can still refuse a repeat
        let refuses = MemberRules { not_wanted: [1].into(), ..done() };
        assert_eq!(shared_activity_ids(&[refuses, member(&[1, 2], &[1], &[])], category), [2]);
    }

    #[test]
    fn one_not_wanted_vetoes_for_all() {
        let members = [member(&[1, 2], &[1], &[]), member(&[1, 2], &[1], &[2])];
        assert_eq!(shared_activity_ids(&members, category), [1]);
    }

    #[test]
    fn category_must_suit_everyone() {
        let members = [member(&[1, 10], &[1, 2], &[]), member(&[1, 10], &[2], &[])];
        assert_eq!(shared_activity_ids(&members, category), [10]);
    }

    #[test]
    fn no_preferences_means_default_categories_only() {
        let members = [member(&[1, 20], &[], &[]), member(&[1, 20], &[1, 1000], &[])];
        assert_eq!(shared_activity_ids(&members, category), [1]);
    }

    #[test]
    fn empty_room_and_unknown_activity_share_nothing() {
        assert!(shared_activity_ids(&[], category).is_empty());
        assert!(shared_activity_ids(&[member(&[99], &[], &[])], category).is_empty());
    }

    #[test]
    fn weighted_pick_covers_exact_ranges() {
        let weights = [100, 300, 200];
        assert_eq!(pick_weighted(&weights, 0), Some(0));
        assert_eq!(pick_weighted(&weights, 99), Some(0));
        assert_eq!(pick_weighted(&weights, 100), Some(1));
        assert_eq!(pick_weighted(&weights, 399), Some(1));
        assert_eq!(pick_weighted(&weights, 599), Some(2));
        assert_eq!(pick_weighted(&weights, 600), None);
        assert_eq!(pick_weighted(&[], 0), None);
    }

    #[test]
    fn owner_stays_until_gone_then_longest_present_takes_over() {
        assert_eq!(room_owner(7, [(20, 2, 8), (30, 3, 7)]), Some(7));
        assert_eq!(room_owner(7, [(30, 1, 9), (20, 2, 8)]), Some(8));
        assert_eq!(room_owner(7, Vec::<(i64, u64, u64)>::new()), None);
    }
}
