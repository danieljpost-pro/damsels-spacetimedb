//! Room seats: who sits where, and who owns the room.
//!
//! These are helpers, not reducers. Every way in or out of a room goes through
//! here: joining, leaving, disconnecting, signing out and closing.

use spacetimedb::{Identity, ReducerContext, Table};

use crate::models::enums::{PlayerRole, RoomActivityStatus};
use crate::models::player::{player, Player};
use crate::models::room::{room, room_member, Room, RoomMember};
use crate::models::room_activity::{activity_participant, room_activity};
use crate::models::session::session;
use crate::rules::room_owner;

/// Whether this identity has a live browser session.
pub fn has_session(ctx: &ReducerContext, identity: Identity) -> bool {
    ctx.db.session().identity().filter(&identity).next().is_some()
}

/// Seats are given up on disconnect, so taking one needs a live session.
pub fn require_session(ctx: &ReducerContext) -> Result<(), String> {
    if has_session(ctx, ctx.sender()) {
        Ok(())
    } else {
        Err("No live connection. Reload the page and try again".to_string())
    }
}

/// Seat a player, replacing any seat the same user already has in the room.
pub fn take_seat(ctx: &ReducerContext, room_id: u64, player: &Player, role: PlayerRole) {
    let mut own_seats = ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .filter(|m| {
            ctx.db.player().id().find(&m.player_id).is_some_and(|p| p.user_id == player.user_id)
        })
        .collect::<Vec<_>>()
        .into_iter();

    if let Some(seat) = own_seats.next() {
        // Owning the room follows the user when they switch persona.
        if let Some(room) = ctx.db.room().id().find(&room_id) {
            let owned_by_user = ctx.db.player().id().find(&room.owner_id)
                .is_some_and(|p| p.user_id == player.user_id);
            if owned_by_user && room.owner_id != player.id {
                ctx.db.room().id().update(Room { owner_id: player.id, ..room });
            }
        }
        ctx.db.room_member().id().update(RoomMember { player_id: player.id, role, ..seat });
        for extra in own_seats {
            ctx.db.room_member().id().delete(&extra.id);
        }
    } else {
        ctx.db.room_member().insert(RoomMember {
            id: 0,
            room_id,
            player_id: player.id,
            role,
            joined_at: ctx.timestamp,
        });
    }
    settle_owner(ctx, room_id);
}

/// Give up a player's seat. Returns false if they had none.
pub fn leave_room_internal(ctx: &ReducerContext, room_id: u64, player_id: u64) -> bool {
    let seats: Vec<_> = ctx.db.room_member()
        .room_id()
        .filter(&room_id)
        .filter(|m| m.player_id == player_id)
        .collect();
    for seat in &seats {
        ctx.db.room_member().id().delete(&seat.id);
    }
    if !seats.is_empty() {
        settle_owner(ctx, room_id);
    }
    !seats.is_empty()
}

/// Give up every seat held by any of a user's players.
pub fn leave_all_rooms(ctx: &ReducerContext, user_id: u64) {
    for player in ctx.db.player().user_id().filter(&user_id) {
        let room_ids: Vec<u64> = ctx.db.room_member()
            .player_id()
            .filter(&player.id)
            .map(|m| m.room_id)
            .collect();
        for room_id in room_ids {
            leave_room_internal(ctx, room_id, player.id);
        }
    }
}

/// Remove everyone from a room and drop its unfinished activity.
pub fn empty_room(ctx: &ReducerContext, room_id: u64) {
    let seats: Vec<u64> = ctx.db.room_member().room_id().filter(&room_id).map(|m| m.id).collect();
    for seat_id in seats {
        ctx.db.room_member().id().delete(&seat_id);
    }
    let unfinished: Vec<u64> = ctx.db.room_activity()
        .room_id()
        .filter(&room_id)
        .filter(|ra| matches!(ra.status, RoomActivityStatus::Viewing | RoomActivityStatus::InProgress))
        .map(|ra| ra.id)
        .collect();
    for id in unfinished {
        ctx.db.activity_participant().room_activity_id().delete(&id);
        ctx.db.room_activity().id().delete(&id);
    }
}

/// Hand the room to its longest-present member if the owner is gone.
/// An empty room keeps its old owner until someone joins and takes over.
fn settle_owner(ctx: &ReducerContext, room_id: u64) {
    let Some(room) = ctx.db.room().id().find(&room_id) else {
        return;
    };
    let seats = ctx.db.room_member().room_id().filter(&room_id).map(|m| (m.joined_at, m.id, m.player_id));
    if let Some(owner_id) = room_owner(room.owner_id, seats) {
        if owner_id != room.owner_id {
            log::info!("Player {} now owns room {}", owner_id, room_id);
            ctx.db.room().id().update(Room { owner_id, ..room });
        }
    }
}
