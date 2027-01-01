//! Authentication reducers for User registration and login.

use sha2::{Sha256, Digest};
use spacetimedb::{reducer, Identity, ReducerContext, Table};

use crate::models::user::{user, User};
use crate::models::player::{player, Player};
use crate::models::room::room_member;
use crate::models::enums::UserRole;
use crate::models::admin::suspended_user;
use crate::reducers::seats::leave_all_rooms;
use crate::signed::is_signed;

/// Sign out whichever user holds this identity.
///
/// Identities are unique, so this must happen before another account can use
/// one. The user gets a placeholder that no client can connect as, and gives up
/// their seats.
pub fn release_identity(ctx: &ReducerContext, identity: Identity) {
    let Some(holder) = ctx.db.user().identity().find(&identity) else {
        return;
    };
    leave_all_rooms(ctx, holder.id);
    let placeholder: [u8; 32] = Sha256::digest(format!("damsels:signed-out:{}", holder.id)).into();
    ctx.db.user().id().update(User {
        identity: Identity::from_byte_array(placeholder),
        last_seen: ctx.timestamp,
        ..holder
    });
}

/// Insert a user with the next free ID.
///
/// Seeded users have fixed IDs, which the automatic numbering eventually runs
/// into. Each attempt moves it on by one.
pub fn insert_user(ctx: &ReducerContext, new: User) -> Result<User, String> {
    if ctx.db.user().username().find(&new.username).is_some() {
        return Err("Username already taken".to_string());
    }
    for _ in 0..1000 {
        if let Ok(user) = ctx.db.user().try_insert(User { id: 0, ..new.clone() }) {
            return Ok(user);
        }
    }
    Err("Could not create the account. Please try again".to_string())
}

/// Register a new account and sign this browser in.
///
/// The admin service hashes the password and signs the result, so neither this
/// module nor the database's log ever holds the password.
#[reducer]
pub fn register_user(
    ctx: &ReducerContext,
    username: String,
    password_hash: String,
    expires: u64,
    signature: String,
) -> Result<(), String> {
    if username.trim().is_empty() {
        return Err("Username cannot be empty".to_string());
    }
    let identity = ctx.sender().to_hex().to_string();
    if !is_signed(ctx, "register", &[&username, &password_hash, &identity], expires, &signature) {
        return Err("Registration expired. Please try again".to_string());
    }

    release_identity(ctx, ctx.sender());
    insert_user(ctx, User {
        id: 0,
        identity: ctx.sender(),
        username: username.clone(),
        password_hash,
        role: UserRole::Player,
        created_at: ctx.timestamp,
        last_seen: ctx.timestamp,
    })?;

    log::info!("User registered: {}", username);
    Ok(())
}

/// Sign this browser in to an account.
///
/// The admin service checks the password, then signs a pass that only this
/// browser can use, for a short time.
#[reducer]
pub fn login_user(ctx: &ReducerContext, user_id: u64, expires: u64, signature: String) -> Result<(), String> {
    let identity = ctx.sender().to_hex().to_string();
    if !is_signed(ctx, "login", &[&user_id.to_string(), &identity], expires, &signature) {
        return Err("Login expired. Please try again".to_string());
    }
    let user = ctx.db.user().id().find(&user_id)
        .ok_or("Invalid username or password")?;
    if ctx.db.suspended_user().user_id().find(&user_id).is_some() {
        return Err("This account is suspended".to_string());
    }

    // Signing in from a new browser moves the account there. Signing in again
    // from the same browser keeps the seats its other tabs hold.
    if user.identity != ctx.sender() {
        release_identity(ctx, ctx.sender());
        leave_all_rooms(ctx, user.id);
    }

    log::info!("User logged in: {}", user.username);
    ctx.db.user().id().update(User {
        identity: ctx.sender(),
        last_seen: ctx.timestamp,
        ..user
    });
    Ok(())
}

/// Logout the current user.
/// Leaves all rooms and detaches this browser's identity. The client should clear its token after calling this.
#[reducer]
pub fn logout_user(ctx: &ReducerContext) -> Result<(), String> {
    let user = require_user(ctx)?;
    
    release_identity(ctx, user.identity);

    log::info!("User logged out: {}", user.username);
    Ok(())
}

/// Get the currently authenticated user (if any).
/// This is a helper used by other reducers.
pub fn get_authenticated_user(ctx: &ReducerContext) -> Option<User> {
    ctx.db.user().identity().find(&ctx.sender())
}

/// Require an authenticated user, returning error if not logged in.
pub fn require_user(ctx: &ReducerContext) -> Result<User, String> {
    get_authenticated_user(ctx).ok_or_else(|| "Not logged in".to_string())
}

/// Create a new player identity for the authenticated user.
/// A user can have multiple player identities.
/// The player inherits the user's category preferences (or defaults to the non-adult categories).
#[reducer]
pub fn create_player(ctx: &ReducerContext, player_name: String) -> Result<(), String> {
    let user = require_user(ctx)?;
    
    if player_name.trim().is_empty() {
        return Err("Player name cannot be empty".to_string());
    }

    // Check if player name is taken by anyone
    if ctx.db.player().username().find(&player_name).is_some() {
        return Err("Player name already taken".to_string());
    }

    // Seeded players have fixed IDs; see `insert_user`
    let new_player = (0..1000)
        .find_map(|_| {
            ctx.db.player().try_insert(Player {
                id: 0,
                user_id: user.id,
                username: player_name.clone(),
                xp: 0,
                created_at: ctx.timestamp,
            }).ok()
        })
        .ok_or("Could not create the player. Please try again")?;

    // Copy user preferences to the new player
    crate::reducers::preferences::copy_user_prefs_to_player(ctx, user.id, new_player.id);

    log::info!("Player created: {} for user {}", player_name, user.username);
    Ok(())
}

/// Get all player identities for the authenticated user.
/// Returns a list of player IDs and names via subscription.
/// (Client should subscribe to player table filtered by user_id)

/// Delete a player identity (only if not currently in a room).
#[reducer]
pub fn delete_player(ctx: &ReducerContext, player_id: u64) -> Result<(), String> {
    let user = require_user(ctx)?;
    
    let player = ctx.db.player().id().find(&player_id)
        .ok_or("Player not found")?;
    
    if player.user_id != user.id {
        return Err("You can only delete your own players".to_string());
    }

    // Check if player is in any room
    let in_room = ctx.db.room_member()
        .player_id()
        .filter(&player_id)
        .count() > 0;
    
    if in_room {
        return Err("Cannot delete player while in a room".to_string());
    }

    ctx.db.player().id().delete(&player_id);
    log::info!("Player {} deleted", player_id);
    Ok(())
}

/// Rename a player identity.
#[reducer]
pub fn rename_player(ctx: &ReducerContext, player_id: u64, new_name: String) -> Result<(), String> {
    let user = require_user(ctx)?;
    
    if new_name.trim().is_empty() {
        return Err("Player name cannot be empty".to_string());
    }
    
    let player = ctx.db.player().id().find(&player_id)
        .ok_or("Player not found")?;
    
    if player.user_id != user.id {
        return Err("You can only rename your own players".to_string());
    }

    // Check if new name is taken by another player
    if let Some(existing) = ctx.db.player().username().find(&new_name) {
        if existing.id != player_id {
            return Err("Player name already taken".to_string());
        }
    }

    ctx.db.player().id().update(Player {
        username: new_name.clone(),
        ..player
    });

    log::info!("Player {} renamed to {}", player_id, new_name);
    Ok(())
}

