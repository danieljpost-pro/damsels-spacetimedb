//! Room models — ephemeral game sessions.

use spacetimedb::{table, Timestamp};
use super::enums::{InvitationStatus, PlayerRole, RoomInvitationStatus};

/// An ephemeral game room where Players gather.
///
/// Rooms stay open when empty, so people can rejoin by code. The owner is the
/// longest-present member once the original owner leaves.
#[derive(Clone)]
#[table(accessor = room)]
pub struct Room {
    /// Unique room identifier.
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// Shareable room code (e.g., "ABCD-1234").
    #[unique]
    pub code: String,

    /// Room name for display.
    pub name: String,

    /// Player who created the room.
    #[index(btree)]
    pub owner_id: u64,

    /// Whether the room is open for new members.
    pub is_open: bool,

    /// When the room was created.
    pub created_at: Timestamp,
}

/// An invitation for a player to join a room.
///
/// Created by room owner. Players can accept with the invitation token.
#[table(accessor = room_invitation)]
pub struct RoomInvitation {
    /// Unique identifier.
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// The room being invited to.
    #[index(btree)]
    pub room_id: u64,

    /// Unique invitation token (shareable).
    #[unique]
    pub token: String,

    /// Player who created this invitation.
    pub created_by: u64,

    /// Optional: restrict to specific player name.
    pub for_username: Option<String>,

    /// Status of the invitation.
    pub status: RoomInvitationStatus,

    /// When the invitation was created.
    pub created_at: Timestamp,

    /// Player who accepted this invitation (if accepted).
    pub accepted_by: Option<u64>,
}

/// A Player's membership in a Room.
#[table(accessor = room_member)]
pub struct RoomMember {
    /// Unique identifier.
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// The room.
    #[index(btree)]
    pub room_id: u64,

    /// The player.
    #[index(btree)]
    pub player_id: u64,

    /// Role chosen by the player for this room session.
    pub role: PlayerRole,

    /// When the player joined.
    pub joined_at: Timestamp,
}

/// A room that a user has been in, so they can find it again without its code.
///
/// Seats are deleted when someone leaves or drops out. This stays until the
/// room is closed, or the user has been in enough other rooms since.
#[table(accessor = room_visit)]
pub struct RoomVisit {
    /// Unique identifier.
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// Who was there, whichever of their players they used.
    #[index(btree)]
    pub user_id: u64,

    /// The room.
    #[index(btree)]
    pub room_id: u64,

    /// The last role they had there.
    pub role: PlayerRole,

    /// When they last came or went.
    pub visited_at: Timestamp,
}

/// A Room with at least one person in it.
///
/// Empty rooms stay open, so this is what tells the busy ones apart without
/// scanning them all.
#[table(accessor = occupied_room)]
pub struct OccupiedRoom {
    #[primary_key]
    pub room_id: u64,
}

/// An invitation to join an activity within a Room.
///
/// Invitations are between players already in the same Room.
#[table(accessor = invitation)]
pub struct Invitation {
    /// Unique identifier.
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// The room where this invitation was sent.
    #[index(btree)]
    pub room_id: u64,

    /// Player who sent the invitation.
    #[index(btree)]
    pub inviter_id: u64,

    /// Player who received the invitation.
    #[index(btree)]
    pub invitee_id: u64,

    /// Current status of the invitation.
    pub status: InvitationStatus,

    /// When the invitation was sent.
    pub created_at: Timestamp,
}

