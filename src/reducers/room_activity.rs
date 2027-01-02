//! Room Activity reducers for activity selection and completion flow.
//!
//! This module handles the lifecycle of activities within a room:
//! 1. Select/View an activity (Viewing state)
//! 2. Start the activity (InProgress state, records participants)
//! 3. Complete the activity (awards XP to all participants)
//! 4. Cancel at any point (returns to lobby)

use spacetimedb::rand::Rng;
use spacetimedb::{reducer, ReducerContext, Table};

use crate::models::activity::activity;
use crate::models::player::{player, Player};
use crate::models::room::room_member;
use crate::models::room_activity::{
    activity_participant, activity_under_way, closed_room_activity, room_activity, ActivityParticipant,
    ActivityUnderWay, ClosedRoomActivity, RoomActivity,
};
use crate::models::player_activity::{player_activity, player_not_wanted_activity, PlayerActivity, PlayerNotWantedActivity};
use crate::models::enums::{ActivityStatus, PlayerRole, RoomActivityStatus};
use crate::models::admin::{activity_stats, ActivityStats};
use crate::reducers::auth::require_user;
use crate::reducers::family::{clear_done_claims, clear_timer, require_dice, require_parent, schedule_expiry};
use crate::reducers::seats::drop_room_activity;
use crate::reducers::activity::refresh_unlocked_activities;
use crate::rules::{pick_weighted, room_available_activity_ids};

/// Helper: Get a player that belongs to the authenticated user.
fn get_user_player(ctx: &ReducerContext, player_id: u64) -> Result<Player, String> {
    let user = require_user(ctx)?;
    
    let player = ctx.db.player().id().find(&player_id)
        .ok_or("Player not found")?;
    
    if player.user_id != user.id {
        return Err("Player does not belong to you".to_string());
    }
    
    Ok(player)
}

/// Helper: Verify player is a member of the room.
fn verify_room_membership(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let is_member = ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .any(|m| m.player_id == player_id);
    
    if !is_member {
        return Err("You are not a member of this room".to_string());
    }
    
    Ok(())
}

/// Helper: Get the current active room activity (Viewing or InProgress).
pub fn get_active_room_activity(ctx: &ReducerContext, room_id: u64) -> Option<RoomActivity> {
    ctx.db.room_activity()
        .room_id()
        .filter(&room_id)
        .find(|ra| ra.status == RoomActivityStatus::Viewing || ra.status == RoomActivityStatus::InProgress)
}

/// Select an activity to view in detail.
///
/// Creates a RoomActivity in "Viewing" state. All room members will see
/// this activity displayed in full detail.
///
/// # Arguments
/// * `player_id` - The player selecting the activity
/// * `room_id` - The room where the activity will be viewed
/// * `activity_id` - The activity to view
///
/// # Errors
/// - Player not in room
/// - Activity not found
/// - Activity not available to the whole room
/// - Another activity already in progress
#[reducer]
pub fn select_room_activity(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
    activity_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    // Verify activity exists
    let act = ctx.db.activity().id().find(&activity_id)
        .ok_or("Activity not found")?;
    
    if !room_available_activity_ids(&ctx.as_read_only().db, room_id).contains(&activity_id) {
        return Err("This activity is not available to everyone in the room".to_string());
    }
    
    // Check for existing active activity
    if let Some(existing) = get_active_room_activity(ctx, room_id) {
        if existing.status == RoomActivityStatus::InProgress {
            return Err("Another activity is already in progress".to_string());
        }
        // Delete existing Viewing activity (no record preserved)
        ctx.db.room_activity().id().delete(&existing.id);
    }
    
    // Create new room activity in Viewing state
    ctx.db.room_activity().insert(RoomActivity {
        id: 0,
        room_id,
        activity_id,
        status: RoomActivityStatus::Viewing,
        started_by: player.id,
        created_at: ctx.timestamp,
        started_at: None,
        completed_at: None,
    });
    
    log::info!("Player {} selected activity '{}' for viewing in room {}", 
        player.id, act.name, room_id);
    Ok(())
}

/// Randomly select one of the activities the whole room can do.
///
/// Chooses from the same list the lobby shows (see `rules`).
///
/// Uses weighted random selection based on ratings from all room members.
/// Activities rated highly by room members are more likely to be selected.
/// Unrated activities use a default weight of 3 (middle of 1-5 scale).
///
/// # Algorithm
/// 1. Get the activities available to every room member
/// 2. For each activity, calculate average rating from all room members
/// 3. Use weighted random selection where weight = average rating
///
/// # Arguments
/// * `player_id` - The player triggering the random selection
/// * `room_id` - The room where the activity will be viewed
///
/// # Errors
/// - Player not in room
/// - A parent has turned the dice off, and the player is not a parent
/// - No activities available to the whole room
/// - Another activity already in progress
#[reducer]
pub fn random_room_activity(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    require_dice(ctx, player.id, room_id)?;
    
    // Check for existing in-progress activity
    if let Some(existing) = get_active_room_activity(ctx, room_id) {
        if existing.status == RoomActivityStatus::InProgress {
            return Err("Another activity is already in progress".to_string());
        }
        // Delete existing Viewing activity (no record preserved)
        ctx.db.room_activity().id().delete(&existing.id);
    }
    
    let available = room_available_activity_ids(&ctx.as_read_only().db, room_id);
    if available.is_empty() {
        return Err("No activities are available to everyone in the room".to_string());
    }
    
    // Get all room member IDs for rating lookup
    let room_member_ids: Vec<u64> = ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .map(|m| m.player_id)
        .collect();
    
    // Calculate weights for each activity based on room members' ratings
    let weights: Vec<u64> = available
        .iter()
        .map(|activity_id| {
            let ratings: Vec<u64> = room_member_ids
                .iter()
                .filter_map(|member_id| {
                    ctx.db.player_activity()
                        .player_id()
                        .filter(member_id)
                        .find(|pa| pa.activity_id == *activity_id)
                })
                .filter_map(|pa| pa.rating.map(u64::from))
                .collect();
            if ratings.is_empty() {
                300 // Unrated counts as a rating of 3
            } else {
                ratings.iter().sum::<u64>() * 100 / ratings.len() as u64
            }
        })
        .collect();
    
    // Ratings are 1-5, so the total is never zero
    let point = ctx.rng().gen_range(0..weights.iter().sum::<u64>());
    let activity_id = available[pick_weighted(&weights, point).ok_or("Could not pick an activity")?];
    
    // Create new room activity in Viewing state
    ctx.db.room_activity().insert(RoomActivity {
        id: 0,
        room_id,
        activity_id,
        status: RoomActivityStatus::Viewing,
        started_by: player.id,
        created_at: ctx.timestamp,
        started_at: None,
        completed_at: None,
    });
    
    log::info!("Player {} randomly selected activity {} for room {} (weighted by ratings)", 
        player.id, activity_id, room_id);
    Ok(())
}

/// Start the currently viewed activity.
///
/// Moves the room activity from "Viewing" to "InProgress" state.
/// Records all current room members as participants with their roles.
///
/// # Arguments
/// * `player_id` - The player starting the activity
/// * `room_id` - The room where the activity is being started
///
/// # Errors
/// - Player not in room
/// - No activity currently being viewed
/// - Activity already in progress
#[reducer]
pub fn start_room_activity(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    // Get current viewing activity
    let room_act = get_active_room_activity(ctx, room_id)
        .ok_or("No activity is currently being viewed")?;
    
    if room_act.status != RoomActivityStatus::Viewing {
        return Err("Activity is already in progress".to_string());
    }
    
    // Someone may have joined since it was selected
    if !room_available_activity_ids(&ctx.as_read_only().db, room_id).contains(&room_act.activity_id) {
        return Err("This activity is no longer available to everyone in the room".to_string());
    }
    
    // Update to InProgress
    ctx.db.room_activity().id().update(RoomActivity {
        status: RoomActivityStatus::InProgress,
        started_at: Some(ctx.timestamp),
        ..room_act.clone()
    });
    ctx.db.activity_under_way().insert(ActivityUnderWay { room_activity_id: room_act.id });
    
    // Record all room members as participants with their current roles
    for member in ctx.db.room_member().room_id().filter(&room_id) {
        ctx.db.activity_participant().insert(ActivityParticipant {
            id: 0,
            room_activity_id: room_act.id,
            player_id: member.player_id,
            role: member.role,
            xp_earned: 0,
            completed: false,
        });
    }
    
    log::info!("Player {} started activity {} in room {}", 
        player.id, room_act.activity_id, room_id);
    Ok(())
}

/// Complete the current room activity.
///
/// Awards XP to participants still in the room and records the activity as completed
/// for each player. Updates player XP and refreshes unlocked activities.
///
/// # Arguments
/// * `player_id` - The player marking the activity as complete
/// * `room_id` - The room where the activity was performed
///
/// # Errors
/// - Player not in room
/// - Player is not a parent, on a site that has parents
/// - No activity currently in progress
#[reducer]
pub fn complete_room_activity(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    require_parent(ctx, player.id, room_id)?;
    
    // Get current in-progress activity
    let room_act = get_active_room_activity(ctx, room_id)
        .ok_or("No activity is currently in progress")?;
    
    if room_act.status != RoomActivityStatus::InProgress {
        return Err("Activity is not in progress".to_string());
    }
    
    // Get the activity to find XP reward
    let act = ctx.db.activity().id().find(&room_act.activity_id)
        .ok_or("Activity not found")?;
    
    let xp_reward = act.xp_reward;
    
    // Update room activity to Completed
    ctx.db.room_activity().id().update(RoomActivity {
        status: RoomActivityStatus::Completed,
        completed_at: Some(ctx.timestamp),
        ..room_act.clone()
    });
    ctx.db.activity_under_way().room_activity_id().delete(&room_act.id);
    clear_timer(ctx, room_id);
    clear_done_claims(ctx, room_act.id);
    match ctx.db.activity_stats().activity_id().find(&act.id) {
        Some(stats) => {
            ctx.db.activity_stats().activity_id().update(ActivityStats { completed: stats.completed + 1, ..stats });
        }
        None => {
            ctx.db.activity_stats().insert(ActivityStats { activity_id: act.id, completed: 1 });
        }
    }
    
    // Award XP to the participants who are still in the room. Someone who dropped
    // out and rejoined as the same player still counts.
    let participants: Vec<_> = ctx.db.activity_participant()
        .room_activity_id()
        .filter(&room_act.id)
        .filter(|p| verify_room_membership(ctx, p.player_id, room_id).is_ok())
        .collect();
    
    let participant_count = participants.len();
    
    for participant in participants {
        let progress = ctx.db.player_activity()
            .player_id()
            .filter(&participant.player_id)
            .find(|pa| pa.activity_id == room_act.activity_id);
        
        // A repeat earns nothing and keeps the original completion record.
        // Parents only check that it was done
        let earns_nothing = participant.role == PlayerRole::Parent
            || progress.as_ref().is_some_and(|pa| pa.status == ActivityStatus::Completed);
        let xp_earned = if earns_nothing { 0 } else { xp_reward };
        
        ctx.db.activity_participant().id().update(ActivityParticipant {
            xp_earned,
            completed: true,
            ..participant.clone()
        });
        
        if earns_nothing {
            continue;
        }
        
        // Award XP to player
        if let Some(p) = ctx.db.player().id().find(&participant.player_id) {
            let new_xp = p.xp.saturating_add(xp_earned);
            ctx.db.player().id().update(Player {
                xp: new_xp,
                ..p.clone()
            });
            
            log::info!("Player {} earned {} XP (now has {} XP)", 
                participant.player_id, xp_earned, new_xp);
        }
        schedule_expiry(ctx, participant.player_id, act.id, xp_earned);
        
        if let Some(pa) = progress {
            // Update to completed
            ctx.db.player_activity().id().update(PlayerActivity {
                status: ActivityStatus::Completed,
                completed_at: Some(ctx.timestamp),
                completed_by: Some(player.id),
                ..pa
            });
        } else {
            // Create new completed record
            ctx.db.player_activity().insert(PlayerActivity {
                id: 0,
                player_id: participant.player_id,
                activity_id: room_act.activity_id,
                status: ActivityStatus::Completed,
                completed_at: Some(ctx.timestamp),
                completed_by: Some(player.id),
                vouched: false,
                rating: None, // Player can rate after completion
            });
        }
        
        // Refresh unlocked activities for this player
        refresh_unlocked_activities(ctx, participant.player_id);
    }
    
    log::info!("Activity {} completed in room {} by player {}. {} participants, {} XP each unless repeating.", 
        room_act.activity_id, room_id, player.id, participant_count, xp_reward);
    Ok(())
}

/// Take the whole room from the completion screen back to the lobby.
///
/// Closes the room's finished activities, which removes them from everyone's
/// view. Does nothing if there are none, so several members may call it at once.
/// An activity being viewed or in progress is not affected.
#[reducer]
pub fn return_to_lobby(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    let closed = ctx.db.closed_room_activity();
    for room_act in ctx.db.room_activity().room_id().filter(&room_id) {
        if room_act.status == RoomActivityStatus::Completed
            && closed.room_activity_id().find(&room_act.id).is_none()
        {
            closed.insert(ClosedRoomActivity { room_activity_id: room_act.id });
        }
    }
    Ok(())
}

/// Cancel the current room activity.
///
/// Deletes the room activity and any participant records. No record is
/// preserved of cancelled activities - it's as if they never happened.
/// No XP is awarded.
///
/// # Arguments
/// * `player_id` - The player cancelling the activity
/// * `room_id` - The room where the activity is being cancelled
///
/// # Errors
/// - Player not in room
/// - No active activity to cancel
#[reducer]
pub fn cancel_room_activity(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    // Get current active activity
    let room_act = get_active_room_activity(ctx, room_id)
        .ok_or("No active activity to cancel")?;
    
    drop_room_activity(ctx, room_act.id);
    
    log::info!("Player {} cancelled and deleted activity {} in room {}", 
        player.id, room_act.activity_id, room_id);
    Ok(())
}

/// Get the current room activity state.
///
/// Returns the currently active room activity (if any) for subscription updates.
/// This is primarily for debugging; clients should subscribe to room_activity table.
#[reducer]
pub fn get_room_activity_state(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    if let Some(room_act) = get_active_room_activity(ctx, room_id) {
        let act = ctx.db.activity().id().find(&room_act.activity_id);
        let act_name = act.map(|a| a.name.clone()).unwrap_or_else(|| "Unknown".to_string());
        
        log::info!("Room {} activity state: {:?} - {} (id: {})", 
            room_id, room_act.status, act_name, room_act.activity_id);
    } else {
        log::info!("Room {} has no active activity", room_id);
    }
    
    Ok(())
}

/// Refresh the available activities for a room.
/// 
/// This triggers a log message with the count of available activities after
/// filtering by category preferences and not-wanted lists. Clients receive the
/// list itself through the `room_available_activity` view.
/// 
/// # Arguments
/// * `player_id` - The player requesting the refresh
/// * `room_id` - The room to check activities for
#[reducer]
pub fn refresh_room_activities(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    verify_room_membership(ctx, player.id, room_id)?;
    
    let available_count = room_available_activity_ids(&ctx.as_read_only().db, room_id).len();
    log::info!("Room {} has {} activities available to everyone", room_id, available_count);
    Ok(())
}

/// Mark an activity as "not wanted" by a player.
///
/// Activities marked as not wanted by any room member will not appear in
/// that room's activity list or be selected by "Choose for me".
///
/// # Arguments
/// * `player_id` - The player marking the activity
/// * `activity_id` - The activity to mark as not wanted
///
/// # Errors
/// - Player not found
/// - Activity not found
/// - Already marked as not wanted
#[reducer]
pub fn mark_activity_not_wanted(
    ctx: &ReducerContext,
    player_id: u64,
    activity_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    // Verify activity exists
    let act = ctx.db.activity().id().find(&activity_id)
        .ok_or("Activity not found")?;
    
    // Check if already marked
    let already_marked = ctx.db.player_not_wanted_activity()
        .player_id()
        .filter(&player.id)
        .any(|nw| nw.activity_id == activity_id);
    
    if already_marked {
        return Err("Activity is already marked as not wanted".to_string());
    }
    
    // Create the not-wanted record
    ctx.db.player_not_wanted_activity().insert(PlayerNotWantedActivity {
        id: 0,
        player_id: player.id,
        activity_id,
        created_at: ctx.timestamp,
    });
    
    log::info!("Player {} marked activity '{}' (id: {}) as not wanted", 
        player.id, act.name, activity_id);
    Ok(())
}

/// Remove an activity from a player's "not wanted" list.
///
/// After calling this, the activity will appear again in rooms where
/// this player is a member (unless another member has it marked).
///
/// # Arguments
/// * `player_id` - The player unmarking the activity
/// * `activity_id` - The activity to remove from not-wanted list
///
/// # Errors
/// - Player not found
/// - Activity not in not-wanted list
#[reducer]
pub fn unmark_activity_not_wanted(
    ctx: &ReducerContext,
    player_id: u64,
    activity_id: u64,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    // Find and delete the not-wanted record
    let nw_record = ctx.db.player_not_wanted_activity()
        .player_id()
        .filter(&player.id)
        .find(|nw| nw.activity_id == activity_id)
        .ok_or("Activity is not in your not-wanted list")?;
    
    ctx.db.player_not_wanted_activity().id().delete(&nw_record.id);
    
    log::info!("Player {} removed activity {} from not-wanted list", 
        player.id, activity_id);
    Ok(())
}

