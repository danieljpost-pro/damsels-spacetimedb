//! Parents, XP that expires, the room timer and the dice switch. See `models::family`.

use spacetimedb::{reducer, ReducerContext, Table, TimeDuration};

use crate::models::enums::{ActivityStatus, PlayerRole};
use crate::models::family::{
    game_settings, parent_account, room_timer, room_without_dice, xp_grant, RoomTimer, RoomWithoutDice, XpGrant,
};
use crate::models::player::{player, Player};
use crate::models::player_activity::{player_activity, PlayerActivity};
use crate::models::room::room_member;
use crate::reducers::activity::refresh_unlocked_activities;
use crate::reducers::auth::require_user;
use crate::rules::{may_take_role, ORIGINAL_ROLES};

const MAX_TIMER_SECONDS: u64 = 24 * 60 * 60;

fn roles(ctx: &ReducerContext) -> Vec<PlayerRole> {
    ctx.db.game_settings().id().find(&0).map_or_else(|| ORIGINAL_ROLES.to_vec(), |s| s.roles)
}

/// Refuse a role that this site does not have, or that this user may not take.
pub fn check_role(ctx: &ReducerContext, user_id: u64, role: PlayerRole) -> Result<(), String> {
    let is_parent = ctx.db.parent_account().user_id().find(&user_id).is_some();
    may_take_role(&roles(ctx), role, is_parent)
}

/// On a site with parents, only let a parent seated in this room continue.
pub fn require_parent(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let has_parents = roles(ctx).contains(&PlayerRole::Parent);
    if !has_parents || is_seated_parent(ctx, player_id, room_id) {
        Ok(())
    } else {
        Err("Only a parent can do this".to_string())
    }
}

fn is_seated_parent(ctx: &ReducerContext, player_id: u64, room_id: u64) -> bool {
    ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .any(|m| m.player_id == player_id && m.role == PlayerRole::Parent)
}

/// On a site with parents, only let a parent who shares a room with this player continue.
pub fn require_parent_of(ctx: &ReducerContext, parent_id: u64, player_id: u64) -> Result<(), String> {
    if !roles(ctx).contains(&PlayerRole::Parent) {
        return Ok(());
    }
    let shares_room = ctx.db.room_member()
        .player_id()
        .filter(&player_id)
        .any(|seat| is_seated_parent(ctx, parent_id, seat.room_id));
    if shares_room { Ok(()) } else { Err("Only a parent can do this".to_string()) }
}

// =============================================================================
// XP that expires
// =============================================================================

/// Note when the XP just awarded will expire, if it does on this site.
pub fn schedule_expiry(ctx: &ReducerContext, player_id: u64, activity_id: u64, amount: u64) {
    let Some(seconds) = ctx.db.game_settings().id().find(&0).and_then(|s| s.xp_ttl_seconds) else {
        return;
    };
    ctx.db.xp_grant().insert(XpGrant {
        id: 0,
        scheduled_at: (ctx.timestamp + duration(seconds)).into(),
        player_id,
        activity_id,
        amount,
        granted_at: ctx.timestamp,
    });
}

fn duration(seconds: u64) -> TimeDuration {
    TimeDuration::from_micros(i64::try_from(seconds).unwrap_or(i64::MAX).saturating_mul(1_000_000))
}

/// Take back XP whose time is up, and let the activity be done again.
///
/// Only the database calls this. It keeps due rows while it is stopped and
/// calls this for them once it is back.
#[reducer]
pub fn expire_xp(ctx: &ReducerContext, grant: XpGrant) -> Result<(), String> {
    if ctx.sender() != ctx.database_identity() {
        return Err("Only the database can do this".to_string());
    }
    // The player may have been deleted since
    let Some(owner) = ctx.db.player().id().find(&grant.player_id) else {
        return Ok(());
    };
    ctx.db.player().id().update(Player { xp: owner.xp.saturating_sub(grant.amount), ..owner });

    // `completed_at` stays, so what this activity is a prerequisite of stays open
    let done = ctx.db.player_activity()
        .player_id()
        .filter(&grant.player_id)
        .find(|pa| pa.activity_id == grant.activity_id && pa.status == ActivityStatus::Completed);
    if let Some(pa) = done {
        ctx.db.player_activity().id().update(PlayerActivity { status: ActivityStatus::Available, ..pa });
    }
    refresh_unlocked_activities(ctx, grant.player_id);
    Ok(())
}

// =============================================================================
// The room timer
// =============================================================================

fn require_own_parent(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let user = require_user(ctx)?;
    let player = ctx.db.player().id().find(&player_id).ok_or("Player not found")?;
    if player.user_id != user.id {
        return Err("Player does not belong to you".to_string());
    }
    if is_seated_parent(ctx, player_id, room_id) { Ok(()) } else { Err("Only a parent can do this".to_string()) }
}

/// Start a countdown for the room, replacing the one it has.
#[reducer]
pub fn set_room_timer(ctx: &ReducerContext, player_id: u64, room_id: u64, seconds: u64) -> Result<(), String> {
    require_own_parent(ctx, player_id, room_id)?;
    if seconds == 0 || seconds > MAX_TIMER_SECONDS {
        return Err("A timer can last from 1 second to 24 hours".to_string());
    }
    clear_timer(ctx, room_id);
    ctx.db.room_timer().insert(RoomTimer {
        room_id,
        started_at: ctx.timestamp,
        ends_at: ctx.timestamp + duration(seconds),
        set_by: player_id,
    });
    Ok(())
}

#[reducer]
pub fn clear_room_timer(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    require_own_parent(ctx, player_id, room_id)?;
    clear_timer(ctx, room_id);
    Ok(())
}

pub fn clear_timer(ctx: &ReducerContext, room_id: u64) {
    ctx.db.room_timer().room_id().delete(&room_id);
}

// =============================================================================
// The dice
// =============================================================================

/// Turn "Choose For Me" on or off for everyone in the room.
#[reducer]
pub fn set_room_dice(ctx: &ReducerContext, player_id: u64, room_id: u64, enabled: bool) -> Result<(), String> {
    require_own_parent(ctx, player_id, room_id)?;
    ctx.db.room_without_dice().room_id().delete(&room_id);
    if !enabled {
        ctx.db.room_without_dice().insert(RoomWithoutDice { room_id });
    }
    Ok(())
}

pub fn require_dice(ctx: &ReducerContext, room_id: u64) -> Result<(), String> {
    match ctx.db.room_without_dice().room_id().find(&room_id) {
        Some(_) => Err("A parent has turned the dice off".to_string()),
        None => Ok(()),
    }
}
