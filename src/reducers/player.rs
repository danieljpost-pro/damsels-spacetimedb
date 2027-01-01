//! Player-related reducers for room operations.
//!
//! All room operations require:
//! 1. An authenticated User (via login_user)
//! 2. A selected Player ID that belongs to that User

use spacetimedb::{reducer, ReducerContext, Table};

use crate::models::player::{player, Player};
use crate::models::room::{room, room_member, room_invitation, Room, RoomMember, RoomInvitation};
use crate::models::enums::{PlayerRole, RoomInvitationStatus};
use crate::reducers::auth::require_user;
use crate::reducers::seats::{empty_room, leave_room_internal, require_session, take_seat};
use crate::utils::{generate_invitation_token, generate_room_code};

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

/// Create a new room with the specified player as owner.
/// A player can be in multiple rooms simultaneously.
#[reducer]
pub fn create_room(
    ctx: &ReducerContext,
    player_id: u64,
    room_name: String,
    role: PlayerRole,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    require_session(ctx)?;
    let code = generate_room_code(ctx);
    let display_name = if room_name.trim().is_empty() {
        format!("{}'s Room", player.username)
    } else {
        room_name
    };

    let new_room = ctx.db.room().insert(Room {
        id: 0,
        code: code.clone(),
        name: display_name.clone(),
        owner_id: player.id,
        is_open: true,
        created_at: ctx.timestamp,
    });
    
    take_seat(ctx, new_room.id, &player, role);
    
    log::info!("Player {} created room {} ({})", player.id, display_name, code);
    Ok(())
}

/// Join an existing room by code.
///
/// Joining a room you are already in replaces your seat, so a user never holds
/// two. Whoever joins an empty room becomes its owner.
#[reducer]
pub fn join_room(
    ctx: &ReducerContext,
    player_id: u64,
    room_code: String,
    role: PlayerRole,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    require_session(ctx)?;
    let target_room = ctx.db.room().code().find(&room_code)
        .ok_or("Room not found")?;

    if !target_room.is_open {
        return Err("Room is closed".to_string());
    }
    
    take_seat(ctx, target_room.id, &player, role);

    log::info!("Player {} joined room {}", player.id, room_code);
    Ok(())
}

/// Accept an invitation and join a room.
#[reducer]
pub fn accept_invitation(
    ctx: &ReducerContext,
    player_id: u64,
    invitation_token: String,
    role: PlayerRole,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    require_session(ctx)?;
    let invitation = ctx.db.room_invitation().token().find(&invitation_token)
        .ok_or("Invalid invitation token")?;

    if invitation.status != RoomInvitationStatus::Active {
        return Err("Invitation is no longer valid".to_string());
    }

    // Check if restricted to specific player name
    if let Some(ref required_username) = invitation.for_username {
        if &player.username != required_username {
            return Err("This invitation is for a different player".to_string());
        }
    }

    let target_room = ctx.db.room().id().find(&invitation.room_id)
        .ok_or("Room no longer exists")?;

    if !target_room.is_open {
        return Err("Room is closed".to_string());
    }

    // Mark invitation as used
    ctx.db.room_invitation().id().update(RoomInvitation {
        status: RoomInvitationStatus::Used,
        accepted_by: Some(player.id),
        ..invitation
    });

    take_seat(ctx, target_room.id, &player, role);

    log::info!("Player {} accepted invitation and joined room {}", player.id, target_room.id);
    Ok(())
}

/// Leave a specific room.
///
/// If the owner leaves, the longest-present member takes over.
#[reducer]
pub fn leave_room(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;

    if !leave_room_internal(ctx, room_id, player.id) {
        return Err("Not a member of this room".to_string());
    }

    log::info!("Player {} left room {}", player.id, room_id);
    Ok(())
}

/// Change role within a specific room.
#[reducer]
pub fn change_role(ctx: &ReducerContext, player_id: u64, room_id: u64, new_role: PlayerRole) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    let membership = ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .find(|m| m.player_id == player.id)
        .ok_or("Not a member of this room")?;
    
    ctx.db.room_member().id().update(RoomMember {
        role: new_role,
        ..membership
    });
    
    log::info!("Player {} changed role to {:?} in room {}", player.id, new_role, room_id);
    Ok(())
}

/// Create an invitation for a specific room (owner only).
/// The owner receives the token through the `my_room_invitation` view.
#[reducer]
pub fn create_room_invitation(
    ctx: &ReducerContext,
    player_id: u64,
    room_id: u64,
    for_username: Option<String>,
) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    // Verify room exists and player owns it
    let room = ctx.db.room().id().find(&room_id)
        .ok_or("Room not found")?;
    
    if room.owner_id != player.id {
        return Err("You don't own this room".to_string());
    }
    
    if !room.is_open {
        return Err("Room is closed".to_string());
    }
    
    // Generate invitation token
    let token = generate_invitation_token(ctx);
    
    ctx.db.room_invitation().insert(RoomInvitation {
        id: 0,
        room_id,
        token: token.clone(),
        created_by: player.id,
        for_username,
        status: RoomInvitationStatus::Active,
        accepted_by: None,
        created_at: ctx.timestamp,
    });
    
    log::info!("Player {} created invitation {} for room {}", player.id, token, room_id);
    Ok(())
}

/// Close a specific room and remove everyone in it (owner only).
#[reducer]
pub fn close_room(ctx: &ReducerContext, player_id: u64, room_id: u64) -> Result<(), String> {
    let player = get_user_player(ctx, player_id)?;
    
    let room = ctx.db.room().id().find(&room_id)
        .ok_or("Room not found")?;
    
    if room.owner_id != player.id {
        return Err("You don't own this room".to_string());
    }
    
    if !room.is_open {
        return Err("Room is already closed".to_string());
    }
    
    ctx.db.room().id().update(Room {
        is_open: false,
        ..room
    });
    empty_room(ctx, room_id);
    
    // Invalidate all active invitations
    for inv in ctx.db.room_invitation().room_id().filter(&room_id) {
        if inv.status == RoomInvitationStatus::Active {
            ctx.db.room_invitation().id().update(RoomInvitation {
                status: RoomInvitationStatus::Revoked,
                ..inv
            });
        }
    }
    
    log::info!("Player {} closed room {}", player.id, room_id);
    Ok(())
}
