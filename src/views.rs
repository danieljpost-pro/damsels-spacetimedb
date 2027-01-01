//! What each client may see.
//!
//! The tables behind these views are private. A view runs as the subscribed
//! user and returns only their own data and that of people in their rooms.
//!
//! Views read through indexes only, so a change in one room does not
//! re-evaluate the views of people in other rooms.

use std::collections::BTreeSet;

use spacetimedb::{view, SpacetimeType, Timestamp, ViewContext};

use crate::models::enums::{RoomActivityStatus, UserRole};
use crate::models::player::{player__view, player_category_preference__view, PlayerCategoryPreference};
use crate::models::player_activity::{
    player_activity__view, player_not_wanted_activity__view, player_unlocked_activity__view,
    PlayerActivity, PlayerNotWantedActivity, PlayerUnlockedActivity,
};
use crate::models::room::{room__view, room_invitation__view, room_member__view, Room, RoomInvitation, RoomMember};
use crate::models::room_activity::{
    activity_participant__view, closed_room_activity__view, room_activity__view, ActivityParticipant, RoomActivity,
};
use crate::models::user::{user__view, user_category_preference__view, User, UserCategoryPreference};
use crate::rules::room_available_activity_ids;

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

// =============================================================================
// The caller's own data
// =============================================================================

#[view(accessor = my_user, public)]
fn my_user(ctx: &ViewContext) -> Option<UserProfile> {
    caller(ctx).map(|u| UserProfile { id: u.id, username: u.username, role: u.role })
}

#[view(accessor = my_user_category_preference, public)]
fn my_user_category_preference(ctx: &ViewContext) -> Vec<UserCategoryPreference> {
    caller(ctx)
        .into_iter()
        .flat_map(|u| ctx.db.user_category_preference().user_id().filter(u.id))
        .collect()
}

#[view(accessor = my_player_activity, public)]
fn my_player_activity(ctx: &ViewContext) -> Vec<PlayerActivity> {
    own_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_activity().player_id().filter(id))
        .collect()
}

#[view(accessor = my_unlocked_activity, public)]
fn my_unlocked_activity(ctx: &ViewContext) -> Vec<PlayerUnlockedActivity> {
    own_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_unlocked_activity().player_id().filter(id))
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
    visible_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_category_preference().player_id().filter(id))
        .collect()
}

#[view(accessor = visible_not_wanted_activity, public)]
fn visible_not_wanted_activity(ctx: &ViewContext) -> Vec<PlayerNotWantedActivity> {
    visible_player_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.player_not_wanted_activity().player_id().filter(id))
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

/// Current activities in the caller's rooms, and finished ones they took part in
/// until the room returns to the lobby.
fn visible_room_activities(ctx: &ViewContext) -> Vec<RoomActivity> {
    let own = own_player_ids(ctx);
    current_room_ids(ctx)
        .into_iter()
        .flat_map(|id| ctx.db.room_activity().room_id().filter(id))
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
