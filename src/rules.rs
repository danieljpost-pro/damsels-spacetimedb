//! Game rules shared by reducers and views.
//!
//! The decisions are plain functions so they can be unit tested; the database
//! lookups that feed them are at the bottom.

use std::collections::{BTreeMap, BTreeSet};

use spacetimedb::{Identity, LocalReadOnly};

use crate::models::activity::{activity_listing__view, category__view};
use crate::models::admin::site__view;
use crate::models::enums::{ActivityStatus, PlayerRole};
use crate::models::player::{player__view, player_category_preference__view};
use crate::models::player_activity::{
    player_activity__view, player_not_wanted_activity__view, player_unlocked_activity__view,
};
use crate::models::room::room_member__view;
use crate::models::session::session__view;
use crate::models::user::user__view;

/// The roles of a site without `GameSettings`.
pub const ORIGINAL_ROLES: [PlayerRole; 4] =
    [PlayerRole::Top, PlayerRole::Bottom, PlayerRole::Observer, PlayerRole::Photographer];

/// Whether someone may take a role on a site that offers `roles`.
pub fn may_take_role(roles: &[PlayerRole], role: PlayerRole, is_parent: bool) -> Result<(), String> {
    if !roles.contains(&role) {
        return Err("That role does not exist here".to_string());
    }
    if role == PlayerRole::Parent && !is_parent {
        return Err("Only a parent's account can enter as a parent".to_string());
    }
    Ok(())
}

/// What one room member contributes to the shared activity list.
#[derive(Default)]
pub struct MemberRules {
    pub unlocked: BTreeSet<u64>,
    /// Activities already done. They can be repeated with someone who hasn't.
    pub completed: BTreeSet<u64>,
    /// Chosen categories. Empty means every non-adult one.
    pub categories: BTreeSet<u64>,
    pub not_wanted: BTreeSet<u64>,
    /// Whether adult content may be shown to them, see [`adult_allowed`].
    pub adult_allowed: bool,
}

/// What the rules need to know about an activity's category.
#[derive(Clone, Copy)]
pub struct Category {
    pub id: u64,
    pub adult: bool,
}

impl MemberRules {
    fn allows_category(&self, category: Category) -> bool {
        if category.adult && !self.adult_allowed {
            return false;
        }
        if self.categories.is_empty() {
            !category.adult
        } else {
            self.categories.contains(&category.id)
        }
    }
}

/// Activities new to at least one member and unlocked or already done by the
/// rest, in every member's categories, and marked "not wanted" by nobody.
pub fn shared_activity_ids(
    members: &[MemberRules],
    category_of: impl Fn(u64) -> Option<Category>,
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

/// The oldest of a user's room visits, to forget so that `keep` remain.
/// Each visit is given as its time and id.
pub fn visits_to_forget<T: Ord>(mut visits: Vec<(T, u64)>, keep: usize) -> Vec<u64> {
    visits.sort();
    let surplus = visits.len().saturating_sub(keep);
    visits.into_iter().take(surplus).map(|(_, id)| id).collect()
}

/// Activities the whole room can do. The lobby list, "Choose for me" and
/// selecting an activity all use this, so they cannot disagree. Parents do not
/// take part, so their own XP and preferences do not count.
pub fn room_available_activity_ids(db: &LocalReadOnly, room_id: u64) -> Vec<u64> {
    let members: Vec<MemberRules> = db.room_member()
        .room_id()
        .filter(&room_id)
        .filter(|seat| seat.role != PlayerRole::Parent)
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
            adult_allowed: player_identity(db, seat.player_id).is_some_and(|id| adult_allowed(db, id)),
        })
        .collect();

    let activities = visible_activities(db, true);
    shared_activity_ids(&members, |id| activities.get(&id).copied())
}

fn player_identity(db: &LocalReadOnly, player_id: u64) -> Option<Identity> {
    let player = db.player().id().find(&player_id)?;
    db.user().id().find(&player.user_id).map(|u| u.identity)
}

/// The values of an `adult` column that someone with this permission may see.
fn ratings(adult_allowed: bool) -> impl Iterator<Item = bool> {
    [false, true].into_iter().filter(move |adult| adult_allowed || !adult)
}

/// The category of every activity that someone with this permission may see.
pub fn visible_activities(db: &LocalReadOnly, adult_allowed: bool) -> BTreeMap<u64, Category> {
    ratings(adult_allowed)
        .flat_map(|adult| db.activity_listing().adult().filter(adult))
        .map(|a| (a.activity_id, Category { id: a.category_id, adult: a.adult }))
        .collect()
}

/// Every category that someone with this permission may see.
pub fn visible_categories(db: &LocalReadOnly, adult_allowed: bool) -> BTreeSet<u64> {
    ratings(adult_allowed).flat_map(|adult| db.category().adult().filter(adult)).map(|c| c.id).collect()
}

/// Whether adult content may be sent to this visitor.
///
/// Every tab they have open must be on a domain with adult mode on, because all
/// their tabs receive the same data.
pub fn adult_allowed(db: &LocalReadOnly, identity: Identity) -> bool {
    let mut tabs = db.session().identity().filter(&identity).peekable();
    tabs.peek().is_some()
        && tabs.all(|tab| db.site().domain().find(&tab.domain).is_some_and(|site| site.adult))
}

/// Whether an activity exists and may be shown to someone with this permission.
pub fn activity_visible(db: &LocalReadOnly, activity_id: u64, adult_allowed: bool) -> bool {
    db.activity_listing().activity_id().find(&activity_id).is_some_and(|a| adult_allowed || !a.adult)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(unlocked: &[u64], categories: &[u64], not_wanted: &[u64]) -> MemberRules {
        MemberRules {
            unlocked: unlocked.iter().copied().collect(),
            categories: categories.iter().copied().collect(),
            not_wanted: not_wanted.iter().copied().collect(),
            adult_allowed: true,
            ..Default::default()
        }
    }

    /// Activities 1-9 are in category 1, 10-19 in category 2, 20-29 in the adult
    /// category 3.
    fn category(id: u64) -> Option<Category> {
        let (id, adult) = match id {
            1..=9 => (1, false),
            10..=19 => (2, false),
            20..=29 => (3, true),
            _ => return None,
        };
        Some(Category { id, adult })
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
    fn no_preferences_means_no_adult_categories() {
        let members = [member(&[1, 20], &[], &[]), member(&[1, 20], &[1, 3], &[])];
        assert_eq!(shared_activity_ids(&members, category), [1]);
    }

    #[test]
    fn one_member_on_a_non_adult_domain_removes_adult_for_all() {
        let chooses_adult = || member(&[1, 20], &[1, 3], &[]);
        assert_eq!(shared_activity_ids(&[chooses_adult(), chooses_adult()], category), [1, 20]);
        let non_adult = MemberRules { adult_allowed: false, ..chooses_adult() };
        assert_eq!(shared_activity_ids(&[chooses_adult(), non_adult], category), [1]);
    }

    #[test]
    fn empty_room_and_unknown_activity_share_nothing() {
        assert!(shared_activity_ids(&[], category).is_empty());
        assert!(shared_activity_ids(&[member(&[99], &[], &[])], category).is_empty());
    }

    #[test]
    fn roles_are_limited_to_the_site_and_parents_to_marked_accounts() {
        use PlayerRole::{Child, Parent, Top};
        let family = [Parent, Child];
        assert!(may_take_role(&family, Child, false).is_ok());
        assert!(may_take_role(&family, Child, true).is_ok());
        assert!(may_take_role(&family, Parent, true).is_ok());
        assert!(may_take_role(&family, Parent, false).is_err());
        assert!(may_take_role(&family, Top, true).is_err());
        for role in ORIGINAL_ROLES {
            assert!(may_take_role(&ORIGINAL_ROLES, role, false).is_ok());
        }
        for role in family {
            assert!(may_take_role(&ORIGINAL_ROLES, role, true).is_err());
        }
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
    fn oldest_visits_are_forgotten() {
        assert!(visits_to_forget(vec![(5, 1), (6, 2)], 2).is_empty());
        assert_eq!(visits_to_forget(vec![(9, 1), (5, 2), (7, 3), (6, 4)], 2), [2, 4]);
    }

    #[test]
    fn owner_stays_until_gone_then_longest_present_takes_over() {
        assert_eq!(room_owner(7, [(20, 2, 8), (30, 3, 7)]), Some(7));
        assert_eq!(room_owner(7, [(30, 1, 9), (20, 2, 8)]), Some(8));
        assert_eq!(room_owner(7, Vec::<(i64, u64, u64)>::new()), None);
    }
}
