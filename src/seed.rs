//! Loading the starting data.
//!
//! Only the identity that published the database may call these, normally
//! through `damsels-admin setup`. Rows that already exist are left alone.

use spacetimedb::{reducer, ReducerContext, Table};

use crate::admin::require_owner;
use crate::models::activity::{activity, activity_prerequisite, category};
use crate::models::equipment::{activity_equipment, equipment};
use crate::models::player::player;
use crate::models::user::{user, User};
use crate::reducers::activity::update_listing;
use crate::{Activity, ActivityCategory, ActivityEquipment, ActivityKind, ActivityPrerequisite, Equipment, UserRole};

/// Seed a category.
/// 
/// Accepts an explicit ID for the category.
#[reducer]
pub fn seed_category(
    ctx: &ReducerContext,
    id: u64,
    name: String,
    description: String,
    display_order: u32,
    adult: bool,
) -> Result<(), String> {
    require_owner(ctx)?;

    // Check if category already exists
    if ctx.db.category().id().find(&id).is_some() {
        log::info!("[SEED] Category already exists: {} (id: {})", name, id);
        return Ok(());
    }

    ctx.db.category().insert(ActivityCategory {
        id,
        name: name.clone(),
        description,
        display_order,
        adult,
    });
    log::info!("[SEED] Category created: {} (id: {})", name, id);
    Ok(())
}

/// Seed equipment.
/// 
/// Accepts an explicit ID for the equipment.
#[reducer]
pub fn seed_equipment(
    ctx: &ReducerContext,
    id: u64,
    name: String,
    description: Option<String>,
) -> Result<(), String> {
    require_owner(ctx)?;

    // Check if equipment already exists
    if ctx.db.equipment().id().find(&id).is_some() {
        log::info!("[SEED] Equipment already exists: {} (id: {})", name, id);
        return Ok(());
    }

    ctx.db.equipment().insert(Equipment {
        id,
        name: name.clone(),
        description,
    });
    log::info!("[SEED] Equipment created: {} (id: {})", name, id);
    Ok(())
}

/// Seed an activity.
/// 
/// Accepts an explicit ID for the activity.
#[reducer]
pub fn seed_activity(
    ctx: &ReducerContext,
    id: u64,
    category_id: u64,
    kind: ActivityKind,
    name: String,
    description: String,
    instructions: String,
    video_url: Option<String>,
    xp_required: u64,
    xp_reward: u64,
) -> Result<(), String> {
    require_owner(ctx)?;

    ctx.db.category().id().find(&category_id)
        .ok_or("Category not found")?;

    // Check if activity already exists
    if ctx.db.activity().id().find(&id).is_some() {
        log::info!("[SEED] Activity already exists: {} (id: {})", name, id);
        return Ok(());
    }

    ctx.db.activity().insert(Activity {
        id,
        category_id,
        kind,
        name: name.clone(),
        description,
        instructions,
        video_url,
        xp_required,
        xp_reward,
    });
    update_listing(ctx, id);
    log::info!("[SEED] Activity created: {} (id: {})", name, id);
    Ok(())
}

/// Seed a prerequisite relationship.
#[reducer]
pub fn seed_prerequisite(
    ctx: &ReducerContext,
    activity_id: u64,
    prerequisite_id: u64,
) -> Result<(), String> {
    require_owner(ctx)?;

    ctx.db.activity().id().find(&activity_id)
        .ok_or("Activity not found")?;
    ctx.db.activity().id().find(&prerequisite_id)
        .ok_or("Prerequisite activity not found")?;

    ctx.db.activity_prerequisite().insert(ActivityPrerequisite {
        id: 0,
        activity_id,
        prerequisite_id,
    });
    log::info!("[SEED] Prerequisite: {} requires {}", activity_id, prerequisite_id);
    Ok(())
}

/// Seed activity-equipment link.
#[reducer]
pub fn seed_activity_equipment(
    ctx: &ReducerContext,
    activity_id: u64,
    equipment_id: u64,
    notes: Option<String>,
) -> Result<(), String> {
    require_owner(ctx)?;

    ctx.db.activity().id().find(&activity_id)
        .ok_or("Activity not found")?;
    ctx.db.equipment().id().find(&equipment_id)
        .ok_or("Equipment not found")?;

    ctx.db.activity_equipment().insert(ActivityEquipment {
        id: 0,
        activity_id,
        equipment_id,
        notes,
    });
    log::info!("[SEED] Equipment {} linked to activity {}", equipment_id, activity_id);
    Ok(())
}

/// Work out a seeded player's unlocked activities.
#[reducer]
pub fn seed_unlocked_activities(ctx: &ReducerContext, player_id: u64) -> Result<(), String> {
    require_owner(ctx)?;
    
    // Call the refresh function from activity reducer
    crate::reducers::activity::refresh_unlocked_activities(ctx, player_id);
    
    log::info!("[SEED] Initialized unlocked activities for player {}", player_id);
    Ok(())
}

/// Seed a user with a pre-hashed password.
/// 
/// The password must already be hashed, as the admin service does it.
#[reducer]
pub fn seed_user(
    ctx: &ReducerContext,
    id: u64,
    username: String,
    password_hash: String,
    role: UserRole,
) -> Result<(), String> {
    require_owner(ctx)?;
    
    // Check if user already exists by ID
    if ctx.db.user().id().find(&id).is_some() {
        log::info!("[SEED] User already exists: {} (id: {})", username, id);
        return Ok(());
    }
    
    // Check if username is taken
    if ctx.db.user().username().find(&username).is_some() {
        log::info!("[SEED] Username already taken: {}", username);
        return Ok(());
    }
    
    // Create a placeholder identity - seeded users won't have real identities
    // They'll get a real identity when they actually log in
    let placeholder_identity = spacetimedb::Identity::from_byte_array([
        (id & 0xFF) as u8,
        ((id >> 8) & 0xFF) as u8,
        ((id >> 16) & 0xFF) as u8,
        ((id >> 24) & 0xFF) as u8,
        0, 0, 0, 0,
        0, 0, 0, 0,
        0, 0, 0, 0,
        0, 0, 0, 0,
        0, 0, 0, 0,
        0, 0, 0, 0,
        0xDE, 0xAD, 0xBE, 0xEF, // marker bytes for seeded users
    ]);
    
    ctx.db.user().insert(User {
        id,
        identity: placeholder_identity,
        username: username.clone(),
        password_hash,
        role,
        created_at: ctx.timestamp,
        last_seen: ctx.timestamp,
    });
    
    log::info!("[SEED] User created: {} (id: {}, role: {:?})", username, id, role);
    Ok(())
}

/// Seed a user's category preference.
#[reducer]
pub fn seed_user_category_preference(
    ctx: &ReducerContext,
    user_id: u64,
    category_id: u64,
) -> Result<(), String> {
    use crate::models::user::{user_category_preference, UserCategoryPreference};
    
    require_owner(ctx)?;
    
    // Verify user exists
    ctx.db.user().id().find(&user_id)
        .ok_or("User not found")?;
    
    // Verify category exists
    ctx.db.category().id().find(&category_id)
        .ok_or("Category not found")?;
    
    // Check if preference already exists
    let exists = ctx.db.user_category_preference()
        .user_id()
        .filter(&user_id)
        .any(|p| p.category_id == category_id);
    
    if exists {
        return Ok(()); // Already exists, skip
    }
    
    ctx.db.user_category_preference().insert(UserCategoryPreference {
        id: 0,
        user_id,
        category_id,
    });
    
    log::info!("[SEED] User {} preference: category {}", user_id, category_id);
    Ok(())
}

/// Let a seeded user take the Parent role.
#[reducer]
pub fn seed_parent(ctx: &ReducerContext, user_id: u64) -> Result<(), String> {
    use crate::models::family::{parent_account, ParentAccount};
    
    require_owner(ctx)?;
    ctx.db.user().id().find(&user_id)
        .ok_or("User not found")?;
    if ctx.db.parent_account().user_id().find(&user_id).is_none() {
        ctx.db.parent_account().insert(ParentAccount { user_id });
    }
    Ok(())
}

/// Seed a player.
#[reducer]
pub fn seed_player(
    ctx: &ReducerContext,
    id: u64,
    user_id: u64,
    username: String,
    xp: u64,
) -> Result<(), String> {
    use crate::models::player::{Player};
    
    require_owner(ctx)?;
    
    // Verify user exists
    ctx.db.user().id().find(&user_id)
        .ok_or("User not found")?;
    
    // Check if player already exists by ID
    if ctx.db.player().id().find(&id).is_some() {
        log::info!("[SEED] Player already exists: {} (id: {})", username, id);
        return Ok(());
    }
    
    // Check if player username is taken
    if ctx.db.player().username().find(&username).is_some() {
        log::info!("[SEED] Player username already taken: {}", username);
        return Ok(());
    }
    
    ctx.db.player().insert(Player {
        id,
        user_id,
        username: username.clone(),
        xp,
        created_at: ctx.timestamp,
    });
    
    log::info!("[SEED] Player created: {} (id: {}, user_id: {}, xp: {})", username, id, user_id, xp);
    Ok(())
}

/// Seed a player's category preference.
#[reducer]
pub fn seed_player_category_preference(
    ctx: &ReducerContext,
    player_id: u64,
    category_id: u64,
) -> Result<(), String> {
    use crate::models::player::{player_category_preference, PlayerCategoryPreference};
    
    require_owner(ctx)?;
    
    // Verify player exists
    ctx.db.player().id().find(&player_id)
        .ok_or("Player not found")?;
    
    // Verify category exists
    ctx.db.category().id().find(&category_id)
        .ok_or("Category not found")?;
    
    // Check if preference already exists
    let exists = ctx.db.player_category_preference()
        .player_id()
        .filter(&player_id)
        .any(|p| p.category_id == category_id);
    
    if exists {
        return Ok(()); // Already exists, skip
    }
    
    ctx.db.player_category_preference().insert(PlayerCategoryPreference {
        id: 0,
        player_id,
        category_id,
    });
    
    log::info!("[SEED] Player {} preference: category {}", player_id, category_id);
    Ok(())
}
