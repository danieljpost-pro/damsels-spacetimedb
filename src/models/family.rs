//! What sets a family site such as Chores apart: who the parents are, XP that
//! expires, the room timer, the dice switch and "I'm done!". Empty on other sites.

use spacetimedb::{table, ScheduleAt, Timestamp};

use super::enums::PlayerRole;
use crate::reducers::family::expire_xp;

/// How this site plays. Always has `id` 0.
///
/// Without a row the site has the original roles and XP never expires.
#[derive(Clone)]
#[table(accessor = game_settings)]
pub struct GameSettings {
    #[primary_key]
    pub id: u8,

    /// Roles people can choose in a room. If `Parent` is one of them, only
    /// parents can complete activities, and they earn nothing themselves.
    pub roles: Vec<PlayerRole>,

    /// How long XP lasts after an activity. `None` means for ever, and then an
    /// activity can only be done once.
    pub xp_ttl_seconds: Option<u64>,
}

/// A user who may take the Parent role.
#[table(accessor = parent_account)]
pub struct ParentAccount {
    #[primary_key]
    pub user_id: u64,
}

/// XP that a player will lose again. The database calls `expire_xp` with the
/// row when its time comes, then deletes it.
#[table(accessor = xp_grant, scheduled(expire_xp))]
pub struct XpGrant {
    #[primary_key]
    #[auto_inc]
    pub id: u64,

    /// When the XP expires.
    pub scheduled_at: ScheduleAt,

    #[index(btree)]
    pub player_id: u64,

    pub activity_id: u64,

    /// May be 0, as rewards earn nothing but do come back.
    pub amount: u64,

    pub granted_at: Timestamp,
}

/// A countdown that everyone in the room sees.
#[derive(Clone)]
#[table(accessor = room_timer)]
pub struct RoomTimer {
    #[primary_key]
    pub room_id: u64,
    pub started_at: Timestamp,
    pub ends_at: Timestamp,
    /// The player who set it.
    pub set_by: u64,
}

/// A room where a parent has turned "Choose For Me" off.
#[table(accessor = room_without_dice)]
pub struct RoomWithoutDice {
    #[primary_key]
    pub room_id: u64,
}

/// A child says their part of an activity is done and waits for a parent to check.
#[table(accessor = done_claim)]
pub struct DoneClaim {
    /// The `ActivityParticipant` who says so.
    #[primary_key]
    pub participant_id: u64,
    #[index(btree)]
    pub room_activity_id: u64,
    pub player_id: u64,
    pub claimed_at: Timestamp,
}
