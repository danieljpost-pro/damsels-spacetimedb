//! Room seats: who sits where, and who owns the room.
//!
//! These are helpers, not reducers. Every way in or out of a room goes through
//! here: joining, leaving, disconnecting, signing out and closing.

use spacetimedb::{Identity, ReducerContext, Table};

use crate::models::enums::{PlayerRole, RoomActivityStatus, RoomInvitationStatus};
use crate::models::player::{player, Player};
use crate::models::room::{
    occupied_room, room, room_invitation, room_member, room_visit, OccupiedRoom, Room, RoomInvitation, RoomMember,
    RoomVisit,
};
use crate::models::room_activity::{activity_participant, activity_under_way, room_activity};
use crate::models::session::session;
use crate::reducers::family::{clear_done_claims, clear_timer};
use crate::rules::{room_owner, visits_to_forget};

/// How many rooms each user can find again without a code.
const ROOMS_REMEMBERED: usize = 10;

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
    record_visit(ctx, room_id, player.user_id, role);
    settle_room(ctx, room_id);
}

/// Note that a user was in a room just now, so they can find it again.
fn record_visit(ctx: &ReducerContext, room_id: u64, user_id: u64, role: PlayerRole) {
    let earlier = ctx.db.room_visit().user_id().filter(&user_id).find(|v| v.room_id == room_id);
    if let Some(visit) = earlier {
        ctx.db.room_visit().id().update(RoomVisit { role, visited_at: ctx.timestamp, ..visit });
        return;
    }
    ctx.db.room_visit().insert(RoomVisit { id: 0, user_id, room_id, role, visited_at: ctx.timestamp });
    let visits = ctx.db.room_visit().user_id().filter(&user_id).map(|v| (v.visited_at, v.id)).collect();
    for id in visits_to_forget(visits, ROOMS_REMEMBERED) {
        ctx.db.room_visit().id().delete(&id);
    }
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
    let Some(seat) = seats.first() else {
        return false;
    };
    if let Some(player) = ctx.db.player().id().find(&player_id) {
        record_visit(ctx, room_id, player.user_id, seat.role);
    }
    settle_room(ctx, room_id);
    true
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
    settle_room(ctx, room_id);
    let unfinished: Vec<u64> = ctx.db.room_activity()
        .room_id()
        .filter(&room_id)
        .filter(|ra| matches!(ra.status, RoomActivityStatus::Viewing | RoomActivityStatus::InProgress))
        .map(|ra| ra.id)
        .collect();
    for id in unfinished {
        drop_room_activity(ctx, id);
    }
}

/// Close a room for good: nobody can join again and its invitations end.
pub fn shut_room(ctx: &ReducerContext, room: Room) {
    let room_id = room.id;
    ctx.db.room().id().update(Room { is_open: false, ..room });
    empty_room(ctx, room_id);
    ctx.db.room_visit().room_id().delete(&room_id);
    for inv in ctx.db.room_invitation().room_id().filter(&room_id) {
        if inv.status == RoomInvitationStatus::Active {
            ctx.db.room_invitation().id().update(RoomInvitation {
                status: RoomInvitationStatus::Revoked,
                ..inv
            });
        }
    }
}

/// Remove an unfinished activity without a trace.
pub fn drop_room_activity(ctx: &ReducerContext, room_activity_id: u64) {
    if let Some(dropped) = ctx.db.room_activity().id().find(&room_activity_id) {
        clear_timer(ctx, dropped.room_id);
    }
    clear_done_claims(ctx, room_activity_id);
    ctx.db.activity_participant().room_activity_id().delete(&room_activity_id);
    ctx.db.activity_under_way().room_activity_id().delete(&room_activity_id);
    ctx.db.room_activity().id().delete(&room_activity_id);
}

/// Update what depends on who is seated: whether the room is occupied, and its
/// owner. If the owner is gone, the longest-present member takes over. An empty
/// room keeps its old owner until someone joins.
fn settle_room(ctx: &ReducerContext, room_id: u64) {
    let is_occupied = ctx.db.room_member().room_id().filter(&room_id).next().is_some();
    let was_occupied = ctx.db.occupied_room().room_id().find(&room_id).is_some();
    if is_occupied && !was_occupied {
        ctx.db.occupied_room().insert(OccupiedRoom { room_id });
    } else if was_occupied && !is_occupied {
        ctx.db.occupied_room().room_id().delete(&room_id);
        clear_timer(ctx, room_id);
    }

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
