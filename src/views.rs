//! What each client may see.
//!
//! The tables behind these views are private. A view runs as the subscribed
//! user and returns only their own data and that of people in their rooms.
//!
//! Views read through indexes only, so a change in one room does not
//! re-evaluate the views of people in other rooms.

use std::collections::{BTreeMap, BTreeSet};

use spacetimedb::{view, AnonymousViewContext, SpacetimeType, Timestamp, ViewContext};

use crate::models::activity::{
    activity__view, activity_prerequisite__view, category__view, Activity, ActivityCategory, ActivityPrerequisite,
};
use crate::models::admin::{
    activity_stats__view, admin_log__view, admin_log_head__view, site__view, ActivityStats, AdminLog, Site,
};
use crate::models::equipment::{activity_equipment__view, equipment__view, ActivityEquipment, Equipment};
use crate::models::enums::{PlayerRole, RoomActivityStatus, UserRole};
use crate::models::family::{
    done_claim__view, game_settings__view, parent_account__view, room_timer__view, room_without_dice__view, DoneClaim,
    GameSettings, ParentAccount, RoomTimer, RoomWithoutDice,
};
use crate::models::player::{player__view, player_category_preference__view, PlayerCategoryPreference};
use crate::models::player_activity::{
    player_activity__view, player_not_wanted_activity__view, player_unlocked_activity__view,
    PlayerActivity, PlayerNotWantedActivity, PlayerUnlockedActivity,
};
use crate::models::room::{
    room__view, room_invitation__view, room_member__view, room_visit__view, Room, RoomInvitation, RoomMember,
    RoomVisit,
};
use crate::models::room_activity::{
    activity_participant__view, closed_room_activity__view, room_activity__view, ActivityParticipant, RoomActivity,
};
use crate::models::user::{user__view, user_category_preference__view, User, UserCategoryPreference};
use crate::rules::{
    activity_visible, adult_allowed, room_available_activity_ids, visible_activities, visible_categories, Category,
};

/// The signed-in user, without password hash or identity.
#[derive(SpacetimeType)]
pub struct UserProfile {
    pub id: u64,
    pub username: String,
    pub role: UserRole,
}

/// A player the client may see. Does not reveal which user a roommate is.
#[derive(SpacetimeType)]
pub struct VisiblePlayer {
    pub id: u64,
    pub username: String,
    pub xp: u64,
    pub created_at: Timestamp,
    /// Whether this is one of the caller's own personas.
    pub is_mine: bool,
}

/// An open room that the caller has been in, so they can go back to it.
#[derive(SpacetimeType)]
pub struct OpenRoom {
    pub id: u64,
    pub code: String,
    pub name: String,
    /// How many people are in it now.
    pub people: u32,
    /// The caller's last role there. None if they own the room, but have not
    /// been in it since visits are recorded.
    pub role: Option<PlayerRole>,
    /// When the caller last came or went. Without a visit, when it was created.
    pub visited_at: Timestamp,
}

/// An activity the whole room can do.
#[derive(SpacetimeType)]
pub struct RoomAvailableActivity {
    pub room_id: u64,
    pub activity_id: u64,
}

// =============================================================================
// Who the caller is, and whom they can see
// =============================================================================

fn caller(ctx: &ViewContext) -> Option<User> {
    ctx.db.user().identity().find(&ctx.sender())
}

fn own_player_ids(ctx: &ViewContext) -> BTreeSet<u64> {
    caller(ctx)
        .into_iter()
        .flat_map(|u| ctx.db.player().user_id().filter(u.id))
        .map(|p| p.id)
        .collect()
}

fn current_room_ids(ctx: &ViewContext) -> BTreeSet<u64> {
    own_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.room_member().player_id().filter(id))
        .map(|m| m.room_id)
        .collect()
}

/// The caller's own players and everyone sharing a room with them.
fn visible_player_ids(ctx: &ViewContext) -> BTreeSet<u64> {
    let mut ids = own_player_ids(ctx);
    ids.extend(
        current_room_ids(ctx)
            .into_iter()
            .flat_map(|id| ctx.db.room_member().room_id().filter(id))
            .map(|m| m.player_id),
    );
    ids
}

fn caller_sees_adult(ctx: &ViewContext) -> bool {
    adult_allowed(&ctx.db, ctx.sender())
}

fn activities_for_caller(ctx: &ViewContext) -> BTreeMap<u64, Category> {
    visible_activities(&ctx.db, caller_sees_adult(ctx))
}

fn categories_for_caller(ctx: &ViewContext) -> BTreeSet<u64> {
    visible_categories(&ctx.db, caller_sees_adult(ctx))
}

// =============================================================================
// The catalogue
//
// The general part is the same for everyone, so the server works it out once.
// Adult content is a separate view that is empty unless the caller may see it.
// =============================================================================

#[view(accessor = general_category, public)]
fn general_category(ctx: &AnonymousViewContext) -> Vec<ActivityCategory> {
    ctx.db.category().adult().filter(false).collect()
}

#[view(accessor = general_activity, public)]
fn general_activity(ctx: &AnonymousViewContext) -> Vec<Activity> {
    ctx.db.category().adult().filter(false)
        .flat_map(|c| ctx.db.activity().category_id().filter(c.id))
        .collect()
}

#[view(accessor = adult_category, public)]
fn adult_category(ctx: &ViewContext) -> Vec<ActivityCategory> {
    if !caller_sees_adult(ctx) {
        return Vec::new();
    }
    ctx.db.category().adult().filter(true).collect()
}

#[view(accessor = adult_activity, public)]
fn adult_activity(ctx: &ViewContext) -> Vec<Activity> {
    adult_category(ctx)
        .into_iter()
        .flat_map(|c| ctx.db.activity().category_id().filter(c.id))
        .collect()
}

// =============================================================================
// For admins only, whatever domain they are on
// =============================================================================

fn is_admin(ctx: &ViewContext) -> bool {
    caller(ctx).is_some_and(|u| u.role == UserRole::Admin)
}

/// Every category, or none if the caller is not an admin.
#[view(accessor = admin_category, public)]
fn admin_category(ctx: &ViewContext) -> Vec<ActivityCategory> {
    if !is_admin(ctx) {
        return Vec::new();
    }
    [false, true].into_iter().flat_map(|adult| ctx.db.category().adult().filter(adult)).collect()
}

#[view(accessor = admin_activity, public)]
fn admin_activity(ctx: &ViewContext) -> Vec<Activity> {
    admin_category(ctx)
        .into_iter()
        .flat_map(|c| ctx.db.activity().category_id().filter(c.id))
        .collect()
}

#[view(accessor = admin_prerequisite, public)]
fn admin_prerequisite(ctx: &ViewContext) -> Vec<ActivityPrerequisite> {
    admin_activity(ctx)
        .into_iter()
        .flat_map(|a| ctx.db.activity_prerequisite().activity_id().filter(a.id))
        .collect()
}

#[view(accessor = admin_equipment, public)]
fn admin_equipment(ctx: &ViewContext) -> Vec<Equipment> {
    if !is_admin(ctx) {
        return Vec::new();
    }
    ctx.db.equipment().name().filter(""..).collect()
}

#[view(accessor = admin_activity_equipment, public)]
fn admin_activity_equipment(ctx: &ViewContext) -> Vec<ActivityEquipment> {
    admin_activity(ctx)
        .into_iter()
        .flat_map(|a| ctx.db.activity_equipment().activity_id().filter(a.id))
        .collect()
}

#[view(accessor = admin_activity_stats, public)]
fn admin_activity_stats(ctx: &ViewContext) -> Vec<ActivityStats> {
    admin_activity(ctx)
        .into_iter()
        .filter_map(|a| ctx.db.activity_stats().activity_id().find(&a.id))
        .collect()
}

#[view(accessor = admin_site, public)]
fn admin_site(ctx: &ViewContext) -> Vec<Site> {
    if !is_admin(ctx) {
        return Vec::new();
    }
    [false, true].into_iter().flat_map(|adult| ctx.db.site().adult().filter(adult)).collect()
}

/// How this site plays, or nothing if it has the original rules.
#[view(accessor = admin_settings, public)]
fn admin_settings(ctx: &ViewContext) -> Option<GameSettings> {
    if !is_admin(ctx) {
        return None;
    }
    ctx.db.game_settings().id().find(&0u8)
}

/// The latest 200 changes.
#[view(accessor = admin_history, public)]
fn admin_history(ctx: &ViewContext) -> Vec<AdminLog> {
    if !is_admin(ctx) {
        return Vec::new();
    }
    let last = ctx.db.admin_log_head().id().find(&0u8).map_or(0, |h| h.last);
    (last.saturating_sub(199)..=last).filter_map(|id| ctx.db.admin_log().id().find(&id)).collect()
}

// =============================================================================
// The caller's own data
// =============================================================================

#[view(accessor = my_user, public)]
fn my_user(ctx: &ViewContext) -> Option<UserProfile> {
    caller(ctx).map(|u| UserProfile { id: u.id, username: u.username, role: u.role })
}

/// Present if the caller may take the Parent role.
#[view(accessor = my_parent_account, public)]
fn my_parent_account(ctx: &ViewContext) -> Option<ParentAccount> {
    ctx.db.parent_account().user_id().find(&caller(ctx)?.id)
}

#[view(accessor = my_user_category_preference, public)]
fn my_user_category_preference(ctx: &ViewContext) -> Vec<UserCategoryPreference> {
    let visible = categories_for_caller(ctx);
    caller(ctx)
        .into_iter()
        .flat_map(|u| ctx.db.user_category_preference().user_id().filter(u.id))
        .filter(|row| visible.contains(&row.category_id))
        .collect()
}

#[view(accessor = my_player_activity, public)]
fn my_player_activity(ctx: &ViewContext) -> Vec<PlayerActivity> {
    let visible = activities_for_caller(ctx);
    own_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_activity().player_id().filter(id))
        .filter(|row| visible.contains_key(&row.activity_id))
        .collect()
}

#[view(accessor = my_unlocked_activity, public)]
fn my_unlocked_activity(ctx: &ViewContext) -> Vec<PlayerUnlockedActivity> {
    let visible = activities_for_caller(ctx);
    own_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_unlocked_activity().player_id().filter(id))
        .filter(|row| visible.contains_key(&row.activity_id))
        .collect()
}

/// Invitations to rooms the caller owns and is in.
#[view(accessor = my_room_invitation, public)]
fn my_room_invitation(ctx: &ViewContext) -> Vec<RoomInvitation> {
    let own = own_player_ids(ctx);
    current_room_ids(ctx)
        .into_iter()
        .filter_map(|id| ctx.db.room().id().find(&id))
        .filter(|r| own.contains(&r.owner_id))
        .flat_map(|r| ctx.db.room_invitation().room_id().filter(r.id))
        .collect()
}

// =============================================================================
// Shared with the people in the caller's rooms
// =============================================================================

/// The open rooms the caller has been in or owns, whether or not they are there now.
#[view(accessor = my_open_room, public)]
fn my_open_room(ctx: &ViewContext) -> Vec<OpenRoom> {
    let Some(user) = caller(ctx) else {
        return Vec::new();
    };
    let mut visits: BTreeMap<u64, Option<RoomVisit>> =
        ctx.db.room_visit().user_id().filter(user.id).map(|v| (v.room_id, Some(v))).collect();
    for player_id in own_player_ids(ctx) {
        for owned in ctx.db.room().owner_id().filter(player_id) {
            visits.entry(owned.id).or_insert(None);
        }
    }
    visits
        .into_iter()
        .filter_map(|(id, visit)| Some((ctx.db.room().id().find(&id).filter(|r| r.is_open)?, visit)))
        .map(|(room, visit)| OpenRoom {
            people: ctx.db.room_member().room_id().filter(room.id).count() as u32,
            visited_at: visit.as_ref().map_or(room.created_at, |v| v.visited_at),
            role: visit.map(|v| v.role),
            id: room.id,
            code: room.code,
            name: room.name,
        })
        .collect()
}

#[view(accessor = visible_player, public)]
fn visible_player(ctx: &ViewContext) -> Vec<VisiblePlayer> {
    let own = own_player_ids(ctx);
    visible_player_ids(ctx)
        .into_iter()
        .filter_map(|id| ctx.db.player().id().find(&id))
        .map(|p| VisiblePlayer {
            is_mine: own.contains(&p.id),
            id: p.id,
            username: p.username,
            xp: p.xp,
            created_at: p.created_at,
        })
        .collect()
}

#[view(accessor = visible_player_category_preference, public)]
fn visible_player_category_preference(ctx: &ViewContext) -> Vec<PlayerCategoryPreference> {
    let visible = categories_for_caller(ctx);
    visible_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_category_preference().player_id().filter(id))
        .filter(|row| visible.contains(&row.category_id))
        .collect()
}

#[view(accessor = visible_not_wanted_activity, public)]
fn visible_not_wanted_activity(ctx: &ViewContext) -> Vec<PlayerNotWantedActivity> {
    let visible = activities_for_caller(ctx);
    visible_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_not_wanted_activity().player_id().filter(id))
        .filter(|row| visible.contains_key(&row.activity_id))
        .collect()
}

#[view(accessor = visible_room, public)]
fn visible_room(ctx: &ViewContext) -> Vec<Room> {
    current_room_ids(ctx)
        .into_iter()
        .filter_map(|id| ctx.db.room().id().find(&id))
        .collect()
}

#[view(accessor = visible_room_member, public)]
fn visible_room_member(ctx: &ViewContext) -> Vec<RoomMember> {
    current_room_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.room_member().room_id().filter(id))
        .collect()
}

#[view(accessor = visible_room_timer, public)]
fn visible_room_timer(ctx: &ViewContext) -> Vec<RoomTimer> {
    current_room_ids(ctx)
        .into_iter()
        .filter_map(|id| ctx.db.room_timer().room_id().find(&id))
        .collect()
}

/// Which of the caller's rooms have "Choose For Me" turned off.
#[view(accessor = visible_room_without_dice, public)]
fn visible_room_without_dice(ctx: &ViewContext) -> Vec<RoomWithoutDice> {
    current_room_ids(ctx)
        .into_iter()
        .filter_map(|id| ctx.db.room_without_dice().room_id().find(&id))
        .collect()
}

/// Current activities in the caller's rooms, and finished ones they took part in
/// until the room returns to the lobby.
fn visible_room_activities(ctx: &ViewContext) -> Vec<RoomActivity> {
    let adult = caller_sees_adult(ctx);
    let own = own_player_ids(ctx);
    current_room_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.room_activity().room_id().filter(id))
        .filter(|ra| activity_visible(&ctx.db, ra.activity_id, adult))
        .filter(|ra| {
            matches!(ra.status, RoomActivityStatus::Viewing | RoomActivityStatus::InProgress)
                || (ctx.db.closed_room_activity().room_activity_id().find(ra.id).is_none()
                    && ctx.db.activity_participant()
                        .room_activity_id()
                        .filter(ra.id)
                        .any(|p| own.contains(&p.player_id)))
        })
        .collect()
}

#[view(accessor = visible_room_activity, public)]
fn visible_room_activity(ctx: &ViewContext) -> Vec<RoomActivity> {
    visible_room_activities(ctx)
}

#[view(accessor = visible_activity_participant, public)]
fn visible_activity_participant(ctx: &ViewContext) -> Vec<ActivityParticipant> {
    visible_room_activities(ctx)
        .into_iter()
        .flat_map(|ra| ctx.db.activity_participant().room_activity_id().filter(ra.id))
        .collect()
}

/// Who in the caller's rooms says their activity is done.
#[view(accessor = visible_done_claim, public)]
fn visible_done_claim(ctx: &ViewContext) -> Vec<DoneClaim> {
    visible_room_activities(ctx)
        .into_iter()
        .flat_map(|ra| ctx.db.done_claim().room_activity_id().filter(ra.id))
        .collect()
}

#[view(accessor = room_available_activity, public)]
fn room_available_activity(ctx: &ViewContext) -> Vec<RoomAvailableActivity> {
    current_room_ids(ctx)
        .into_iter()
        .flat_map(|room_id| {
            room_available_activity_ids(&ctx.db, room_id)
                .into_iter()
                .map(move |activity_id| RoomAvailableActivity { room_id, activity_id })
        })
        .collect()
}
