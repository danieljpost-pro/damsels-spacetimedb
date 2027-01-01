//! Reducers behind the admin page.
//!
//! `admin_*` needs a signed-in user with the Admin role. `owner_*` needs the
//! identity that published the database, which only the admin service holds; it
//! passes on the name of the admin it acts for. Every change is recorded in
//! `admin_log`.

use spacetimedb::{reducer, Identity, ReducerContext, Table, Timestamp};
use std::collections::HashMap;

use crate::models::activity::{activity, activity_prerequisite, category};
use crate::models::admin::{
    activity_stats, admin_log, admin_log_head, module_owner, site, site_secret, suspended_user, AdminLog,
    AdminLogHead, Site, SiteSecret, SuspendedUser,
};
use crate::models::enums::PlayerRole;
use crate::models::equipment::{activity_equipment, equipment};
use crate::models::family::{game_settings, parent_account, GameSettings, ParentAccount};
use crate::models::player::player_category_preference;
use crate::models::player_activity::player_not_wanted_activity;
use crate::models::room::{occupied_room, room, room_member, RoomMember};
use crate::models::user::{user, user_category_preference, User};
use crate::reducers::activity::{refresh_activity_for_online_players, update_listing};
use crate::reducers::auth::{insert_user, release_identity, require_user};
use crate::reducers::room_activity::get_active_room_activity;
use crate::reducers::seats::{drop_room_activity, shut_room};
use crate::rules::{activity_visible, adult_allowed};
use crate::models::player::player;
use crate::{Activity, ActivityCategory, ActivityEquipment, ActivityKind, ActivityPrerequisite, Equipment, UserRole};

// =============================================================================
// Who may do what
// =============================================================================

fn require_admin(ctx: &ReducerContext) -> Result<User, String> {
    let user = require_user(ctx)?;
    if user.role != UserRole::Admin {
        return Err("Admin role required".to_string());
    }
    Ok(user)
}

/// Require the identity that published the database.
pub fn require_owner(ctx: &ReducerContext) -> Result<(), String> {
    match ctx.db.module_owner().id().find(&0) {
        Some(owner) if owner.identity == ctx.sender() => Ok(()),
        _ => Err("Only the database owner can do this".to_string()),
    }
}

/// Add an entry to the change history.
fn record(ctx: &ReducerContext, admin: &str, action: &str, detail: String) {
    let head = ctx.db.admin_log_head().id().find(&0);
    let id = head.as_ref().map_or(0, |h| h.last) + 1;
    if head.is_some() {
        ctx.db.admin_log_head().id().update(AdminLogHead { id: 0, last: id });
    } else {
        ctx.db.admin_log_head().insert(AdminLogHead { id: 0, last: id });
    }
    log::info!("[ADMIN] {} {}: {}", admin, action, detail);
    ctx.db.admin_log().insert(AdminLog {
        id,
        at: ctx.timestamp,
        admin: admin.to_string(),
        action: action.to_string(),
        detail,
    });
}

/// Succeeds if the caller is an admin. The admin service checks logins with it.
#[reducer]
pub fn admin_check(ctx: &ReducerContext) -> Result<(), String> {
    require_admin(ctx).map(|_| ())
}

// =============================================================================
// For the admin service
// =============================================================================

/// Set the key the proxy and admin service sign with.
#[reducer]
pub fn owner_set_site_secret(ctx: &ReducerContext, key: Vec<u8>) -> Result<(), String> {
    require_owner(ctx)?;
    if key.len() < 32 {
        return Err("The key must be at least 32 bytes".to_string());
    }
    ctx.db.site_secret().id().delete(&0);
    ctx.db.site_secret().insert(SiteSecret { id: 0, key });
    Ok(())
}

/// Set how this site plays. Done once, when it is set up.
#[reducer]
pub fn owner_set_game(
    ctx: &ReducerContext,
    roles: Vec<PlayerRole>,
    xp_ttl_seconds: Option<u64>,
) -> Result<(), String> {
    require_owner(ctx)?;
    if roles.is_empty() {
        return Err("A game needs at least one role".to_string());
    }
    check_xp_lifetime(xp_ttl_seconds)?;
    ctx.db.game_settings().id().delete(&0);
    ctx.db.game_settings().insert(GameSettings { id: 0, roles, xp_ttl_seconds });
    Ok(())
}

/// Create an admin, or make an existing user one with a new password.
#[reducer]
pub fn owner_create_admin(ctx: &ReducerContext, username: String, password_hash: String) -> Result<(), String> {
    require_owner(ctx)?;
    if username.trim().is_empty() {
        return Err("Username cannot be empty".to_string());
    }
    if let Some(existing) = ctx.db.user().username().find(&username) {
        set_password(ctx, existing.id, password_hash)?;
        let existing = ctx.db.user().id().find(&existing.id).ok_or("User not found")?;
        ctx.db.suspended_user().user_id().delete(&existing.id);
        ctx.db.user().id().update(User { role: UserRole::Admin, ..existing });
    } else {
        insert_user(ctx, User {
            id: 0,
            identity: unused_identity(&username, ctx.timestamp),
            username: username.clone(),
            password_hash,
            role: UserRole::Admin,
            created_at: ctx.timestamp,
            last_seen: ctx.timestamp,
        })?;
    }
    record(ctx, "(server)", "admin.create", username);
    Ok(())
}

/// Give a user a new password and sign them out.
#[reducer]
pub fn owner_reset_password(
    ctx: &ReducerContext,
    admin: String,
    user_id: u64,
    password_hash: String,
) -> Result<(), String> {
    require_owner(ctx)?;
    let username = set_password(ctx, user_id, password_hash)?;
    record(ctx, &admin, "user.reset-password", username);
    Ok(())
}

/// Record something the admin service did, such as a backup.
#[reducer]
pub fn owner_record(ctx: &ReducerContext, admin: String, action: String, detail: String) -> Result<(), String> {
    require_owner(ctx)?;
    record(ctx, &admin, &action, detail);
    Ok(())
}

fn set_password(ctx: &ReducerContext, user_id: u64, password_hash: String) -> Result<String, String> {
    let target = ctx.db.user().id().find(&user_id).ok_or("User not found")?;
    release_identity(ctx, target.identity);
    let target = ctx.db.user().id().find(&user_id).ok_or("User not found")?;
    let username = target.username.clone();
    ctx.db.user().id().update(User { password_hash, ..target });
    Ok(username)
}

/// An identity nobody can connect as, for an account that has never signed in.
fn unused_identity(username: &str, now: Timestamp) -> Identity {
    use sha2::{Digest, Sha256};
    let seed = format!("damsels:never-signed-in:{}:{}", username, now.to_micros_since_unix_epoch());
    Identity::from_byte_array(Sha256::digest(seed).into())
}

// =============================================================================
// Categories
// =============================================================================

fn required(field: &str, value: String) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    Ok(value.to_string())
}

#[reducer]
pub fn admin_create_category(
    ctx: &ReducerContext,
    name: String,
    description: String,
    display_order: u32,
    adult: bool,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let name = required("Name", name)?;
    // Seeded rows have fixed IDs, so automatic numbering could clash with them
    let id = ctx.db.category().iter().map(|c| c.id).max().unwrap_or(0) + 1;
    ctx.db.category().insert(ActivityCategory {
        id,
        name: name.clone(),
        description: description.trim().to_string(),
        display_order,
        adult,
    });
    record(ctx, &admin.username, "category.create", format!("{} (#{}){}", name, id, if adult { ", adult" } else { "" }));
    Ok(())
}

#[reducer]
pub fn admin_update_category(
    ctx: &ReducerContext,
    category_id: u64,
    name: String,
    description: String,
    display_order: u32,
    adult: bool,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let old = ctx.db.category().id().find(&category_id).ok_or("Category not found")?;
    let new = ActivityCategory {
        id: category_id,
        name: required("Name", name)?,
        description: description.trim().to_string(),
        display_order,
        adult,
    };

    let mut changes = Vec::new();
    change(&mut changes, "name", &old.name, &new.name);
    change(&mut changes, "description", &old.description, &new.description);
    change(&mut changes, "order", &old.display_order, &new.display_order);
    change(&mut changes, "adult", &old.adult, &new.adult);
    if changes.is_empty() {
        return Ok(());
    }

    let detail = format!("{} (#{}): {}", new.name, category_id, changes.join("; "));
    let renamed = old.name != new.name;
    let became_adult = new.adult && !old.adult;
    ctx.db.category().id().update(new);
    let activities: Vec<u64> = ctx.db.activity().category_id().filter(&category_id).map(|a| a.id).collect();
    for id in activities {
        update_listing(ctx, id);
        if renamed {
            refresh_activity_for_online_players(ctx, id);
        }
    }
    if became_adult {
        drop_disallowed_activities(ctx);
    }
    record(ctx, &admin.username, "category.update", detail);
    Ok(())
}

/// Put the categories in this order. The list must hold every category once.
#[reducer]
pub fn admin_order_categories(ctx: &ReducerContext, category_ids: Vec<u64>) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let mut categories: HashMap<u64, ActivityCategory> = ctx.db.category().iter().map(|c| (c.id, c)).collect();
    let in_order: Vec<ActivityCategory> = category_ids.iter().filter_map(|id| categories.remove(id)).collect();
    if in_order.len() != category_ids.len() || !categories.is_empty() {
        return Err("The list of categories has changed. Please try again".to_string());
    }

    let names: Vec<String> = in_order.iter().map(|c| c.name.clone()).collect();
    let mut is_changed = false;
    for (position, category) in in_order.into_iter().enumerate() {
        let display_order = position as u32 + 1;
        if category.display_order != display_order {
            is_changed = true;
            ctx.db.category().id().update(ActivityCategory { display_order, ..category });
        }
    }
    if is_changed {
        record(ctx, &admin.username, "category.order", names.join(", "));
    }
    Ok(())
}

#[reducer]
pub fn admin_delete_category(ctx: &ReducerContext, category_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let cat = ctx.db.category().id().find(&category_id).ok_or("Category not found")?;
    let in_use = ctx.db.activity().category_id().filter(&category_id).count();
    if in_use > 0 {
        return Err(format!("{} still has {} activities. Move or delete them first", cat.name, in_use));
    }
    ctx.db.player_category_preference().category_id().delete(&category_id);
    ctx.db.user_category_preference().category_id().delete(&category_id);
    ctx.db.category().id().delete(&category_id);
    record(ctx, &admin.username, "category.delete", format!("{} (#{})", cat.name, category_id));
    Ok(())
}

/// Describe a changed field. Long texts are only named.
fn change<T: PartialEq + ToString>(changes: &mut Vec<String>, field: &str, old: &T, new: &T) {
    if old == new {
        return;
    }
    let (old, new) = (old.to_string(), new.to_string());
    changes.push(if old.chars().count().max(new.chars().count()) > 80 {
        format!("{} changed", field)
    } else {
        format!("{} \"{}\" → \"{}\"", field, old, new)
    });
}

// =============================================================================
// Activities
// =============================================================================

/// Trim a video link. Only web addresses are accepted, because players' browsers open it.
fn video_link(url: Option<String>) -> Result<Option<String>, String> {
    let Some(url) = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) else {
        return Ok(None);
    };
    let lower = url.to_ascii_lowercase();
    let is_web = lower.starts_with("https://") || lower.starts_with("http://");
    if !is_web || url.len() > 2000 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The video must be a web link starting with https:// or http://".to_string());
    }
    Ok(Some(url))
}

#[reducer]
pub fn admin_create_activity(
    ctx: &ReducerContext,
    category_id: u64,
    kind: ActivityKind,
    name: String,
    description: String,
    instructions: String,
    video_url: Option<String>,
    xp_required: u64,
    xp_reward: u64,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    ctx.db.category().id().find(&category_id).ok_or("Category not found")?;

    let id = ctx.db.activity().iter().map(|a| a.id).max().unwrap_or(0) + 1;
    let act = ctx.db.activity().insert(Activity {
        id,
        category_id,
        kind,
        name: required("Name", name)?,
        description: description.trim().to_string(),
        instructions: instructions.trim().to_string(),
        video_url: video_link(video_url)?,
        xp_required,
        xp_reward,
    });
    update_listing(ctx, id);
    refresh_activity_for_online_players(ctx, id);
    record(ctx, &admin.username, "activity.create", format!("{} (#{})", act.name, id));
    Ok(())
}

#[reducer]
pub fn admin_update_activity(
    ctx: &ReducerContext,
    activity_id: u64,
    category_id: u64,
    kind: ActivityKind,
    name: String,
    description: String,
    instructions: String,
    video_url: Option<String>,
    xp_required: u64,
    xp_reward: u64,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let old = ctx.db.activity().id().find(&activity_id).ok_or("Activity not found")?;
    let category_name = |id: u64| ctx.db.category().id().find(&id).map(|c| c.name);
    let new_category = category_name(category_id).ok_or("Category not found")?;

    let new = Activity {
        id: activity_id,
        category_id,
        kind,
        name: required("Name", name)?,
        description: description.trim().to_string(),
        instructions: instructions.trim().to_string(),
        video_url: video_link(video_url)?,
        xp_required,
        xp_reward,
    };

    let mut changes = Vec::new();
    change(&mut changes, "name", &old.name, &new.name);
    change(&mut changes, "category", &category_name(old.category_id).unwrap_or_default(), &new_category);
    change(&mut changes, "type", &format!("{:?}", old.kind), &format!("{:?}", new.kind));
    change(&mut changes, "description", &old.description, &new.description);
    change(&mut changes, "instructions", &old.instructions, &new.instructions);
    let video = |a: &Activity| a.video_url.clone().unwrap_or_default();
    change(&mut changes, "video", &video(&old), &video(&new));
    change(&mut changes, "XP required", &old.xp_required, &new.xp_required);
    change(&mut changes, "XP reward", &old.xp_reward, &new.xp_reward);
    if changes.is_empty() {
        return Ok(());
    }

    let detail = format!("{} (#{}): {}", new.name, activity_id, changes.join("; "));
    ctx.db.activity().id().update(new);
    update_listing(ctx, activity_id);
    refresh_activity_for_online_players(ctx, activity_id);
    drop_disallowed_activities(ctx);
    record(ctx, &admin.username, "activity.update", detail);
    Ok(())
}

/// Delete an activity. People who completed it keep their XP.
#[reducer]
pub fn admin_delete_activity(ctx: &ReducerContext, activity_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let act = ctx.db.activity().id().find(&activity_id).ok_or("Activity not found")?;

    ctx.db.activity_prerequisite().activity_id().delete(&activity_id);
    ctx.db.activity_prerequisite().prerequisite_id().delete(&activity_id);
    ctx.db.activity_equipment().activity_id().delete(&activity_id);
    ctx.db.player_not_wanted_activity().activity_id().delete(&activity_id);
    ctx.db.activity_stats().activity_id().delete(&activity_id);
    ctx.db.activity().id().delete(&activity_id);

    update_listing(ctx, activity_id);
    refresh_activity_for_online_players(ctx, activity_id);
    drop_disallowed_activities(ctx);
    record(ctx, &admin.username, "activity.delete", format!("{} (#{})", act.name, activity_id));
    Ok(())
}

/// Cancel running activities that someone in the room may no longer see,
/// because adult mode, a category or the activity itself changed.
fn drop_disallowed_activities(ctx: &ReducerContext) {
    let db = &ctx.as_read_only().db;
    let rooms: Vec<u64> = ctx.db.occupied_room().iter().map(|r| r.room_id).collect();
    for room_id in rooms {
        let Some(current) = get_active_room_activity(ctx, room_id) else {
            continue;
        };
        let all_may_see = ctx.db.room_member().room_id().filter(&room_id).all(|seat| {
            let identity = ctx.db.player().id().find(&seat.player_id)
                .and_then(|p| ctx.db.user().id().find(&p.user_id))
                .map(|u| u.identity);
            identity.is_some_and(|id| activity_visible(db, current.activity_id, adult_allowed(db, id)))
        });
        if !all_may_see {
            drop_room_activity(ctx, current.id);
        }
    }
}

// =============================================================================
// Prerequisites and equipment
// =============================================================================

fn activity_name(ctx: &ReducerContext, id: u64) -> Result<String, String> {
    ctx.db.activity().id().find(&id).map(|a| a.name).ok_or_else(|| "Activity not found".to_string())
}

/// Whether `activity_id` needs `target` first, directly or through others.
fn depends_on(ctx: &ReducerContext, activity_id: u64, target: u64) -> bool {
    let mut seen = vec![activity_id];
    let mut next = 0;
    while let Some(&id) = seen.get(next) {
        next += 1;
        if id == target {
            return true;
        }
        for p in ctx.db.activity_prerequisite().activity_id().filter(&id) {
            if !seen.contains(&p.prerequisite_id) {
                seen.push(p.prerequisite_id);
            }
        }
    }
    false
}

#[reducer]
pub fn admin_add_prerequisite(ctx: &ReducerContext, activity_id: u64, prerequisite_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let name = activity_name(ctx, activity_id)?;
    let needs = activity_name(ctx, prerequisite_id)?;
    if depends_on(ctx, prerequisite_id, activity_id) {
        return Err(format!("{} already needs {}, so neither could ever be unlocked", needs, name));
    }
    if ctx.db.activity_prerequisite().activity_id().filter(&activity_id).any(|p| p.prerequisite_id == prerequisite_id) {
        return Err("Prerequisite already exists".to_string());
    }
    ctx.db.activity_prerequisite().insert(ActivityPrerequisite { id: 0, activity_id, prerequisite_id });
    refresh_activity_for_online_players(ctx, activity_id);
    record(ctx, &admin.username, "prerequisite.add", format!("{} needs {}", name, needs));
    Ok(())
}

#[reducer]
pub fn admin_remove_prerequisite(ctx: &ReducerContext, prerequisite_relation_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let link = ctx.db.activity_prerequisite().id().find(&prerequisite_relation_id).ok_or("Prerequisite not found")?;
    ctx.db.activity_prerequisite().id().delete(&link.id);
    refresh_activity_for_online_players(ctx, link.activity_id);
    record(ctx, &admin.username, "prerequisite.remove", format!(
        "{} no longer needs {}",
        activity_name(ctx, link.activity_id).unwrap_or_default(),
        activity_name(ctx, link.prerequisite_id).unwrap_or_default(),
    ));
    Ok(())
}

#[reducer]
pub fn admin_create_equipment(ctx: &ReducerContext, name: String, description: Option<String>) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let name = required("Name", name)?;
    let id = ctx.db.equipment().iter().map(|e| e.id).max().unwrap_or(0) + 1;
    ctx.db.equipment().insert(Equipment { id, name: name.clone(), description });
    record(ctx, &admin.username, "equipment.create", format!("{} (#{})", name, id));
    Ok(())
}

#[reducer]
pub fn admin_update_equipment(
    ctx: &ReducerContext,
    equipment_id: u64,
    name: String,
    description: Option<String>,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let old = ctx.db.equipment().id().find(&equipment_id).ok_or("Equipment not found")?;
    let name = required("Name", name)?;
    let detail = format!("{} → {} (#{})", old.name, name, equipment_id);
    ctx.db.equipment().id().update(Equipment { id: equipment_id, name, description });
    record(ctx, &admin.username, "equipment.update", detail);
    Ok(())
}

#[reducer]
pub fn admin_delete_equipment(ctx: &ReducerContext, equipment_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let old = ctx.db.equipment().id().find(&equipment_id).ok_or("Equipment not found")?;
    ctx.db.activity_equipment().equipment_id().delete(&equipment_id);
    ctx.db.equipment().id().delete(&equipment_id);
    record(ctx, &admin.username, "equipment.delete", format!("{} (#{})", old.name, equipment_id));
    Ok(())
}

#[reducer]
pub fn admin_add_activity_equipment(
    ctx: &ReducerContext,
    activity_id: u64,
    equipment_id: u64,
    notes: Option<String>,
) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let name = activity_name(ctx, activity_id)?;
    let item = ctx.db.equipment().id().find(&equipment_id).ok_or("Equipment not found")?;
    if ctx.db.activity_equipment().activity_id().filter(&activity_id).any(|e| e.equipment_id == equipment_id) {
        return Err("Activity already has this equipment".to_string());
    }
    ctx.db.activity_equipment().insert(ActivityEquipment { id: 0, activity_id, equipment_id, notes });
    record(ctx, &admin.username, "equipment.link", format!("{} uses {}", name, item.name));
    Ok(())
}

#[reducer]
pub fn admin_remove_activity_equipment(ctx: &ReducerContext, activity_equipment_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let link = ctx.db.activity_equipment().id().find(&activity_equipment_id).ok_or("Link not found")?;
    ctx.db.activity_equipment().id().delete(&link.id);
    let item = ctx.db.equipment().id().find(&link.equipment_id).map(|e| e.name).unwrap_or_default();
    let name = activity_name(ctx, link.activity_id).unwrap_or_default();
    record(ctx, &admin.username, "equipment.unlink", format!("{} no longer uses {}", name, item));
    Ok(())
}

// =============================================================================
// Users and rooms
// =============================================================================

/// Refuse to take away the last admin who can still sign in.
fn keep_an_admin(ctx: &ReducerContext, target: &User) -> Result<(), String> {
    let has_other = ctx.db.user().role().filter(UserRole::Admin)
        .any(|u| u.id != target.id && ctx.db.suspended_user().user_id().find(&u.id).is_none());
    if target.role == UserRole::Admin && !has_other {
        return Err("This is the last admin. Make someone else an admin first".to_string());
    }
    Ok(())
}

#[reducer]
pub fn admin_set_role(ctx: &ReducerContext, user_id: u64, role: UserRole) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let target = ctx.db.user().id().find(&user_id).ok_or("User not found")?;
    if target.role == role {
        return Ok(());
    }
    if role != UserRole::Admin {
        keep_an_admin(ctx, &target)?;
    }
    let detail = format!("{}: {:?} → {:?}", target.username, target.role, role);
    ctx.db.user().id().update(User { role, ..target });
    record(ctx, &admin.username, "user.role", detail);
    Ok(())
}

/// Let a user take the Parent role, or stop them. Any room they are in as a
/// parent then sees them as a child.
#[reducer]
pub fn admin_set_parent(ctx: &ReducerContext, user_id: u64, parent: bool) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let target = ctx.db.user().id().find(&user_id).ok_or("User not found")?;
    if ctx.db.parent_account().user_id().find(&user_id).is_some() == parent {
        return Ok(());
    }
    if parent {
        ctx.db.parent_account().insert(ParentAccount { user_id });
    } else {
        ctx.db.parent_account().user_id().delete(&user_id);
        let seats: Vec<RoomMember> = ctx.db.player().user_id().filter(&user_id)
            .flat_map(|p| ctx.db.room_member().player_id().filter(p.id))
            .filter(|seat| seat.role == PlayerRole::Parent)
            .collect();
        for seat in seats {
            ctx.db.room_member().id().update(RoomMember { role: PlayerRole::Child, ..seat });
        }
    }
    let action = if parent { "user.parent" } else { "user.not-parent" };
    record(ctx, &admin.username, action, target.username);
    Ok(())
}

/// Suspend a user, which signs them out everywhere, or let them back in.
#[reducer]
pub fn admin_set_suspended(ctx: &ReducerContext, user_id: u64, suspended: bool) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let target = ctx.db.user().id().find(&user_id).ok_or("User not found")?;
    let is_suspended = ctx.db.suspended_user().user_id().find(&user_id).is_some();
    if suspended == is_suspended {
        return Ok(());
    }
    if suspended {
        keep_an_admin(ctx, &target)?;
        ctx.db.suspended_user().insert(SuspendedUser { user_id, suspended_at: ctx.timestamp });
        release_identity(ctx, target.identity);
    } else {
        ctx.db.suspended_user().user_id().delete(&user_id);
    }
    let action = if suspended { "user.suspend" } else { "user.unsuspend" };
    record(ctx, &admin.username, action, target.username);
    Ok(())
}

#[reducer]
pub fn admin_close_room(ctx: &ReducerContext, room_id: u64) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    let target = ctx.db.room().id().find(&room_id).ok_or("Room not found")?;
    if !target.is_open {
        return Err("Room is already closed".to_string());
    }
    let detail = format!("{} ({})", target.name, target.code);
    shut_room(ctx, target);
    record(ctx, &admin.username, "room.close", detail);
    Ok(())
}

// =============================================================================
// How long XP lasts
// =============================================================================

fn check_xp_lifetime(seconds: Option<u64>) -> Result<(), String> {
    const YEAR: u64 = 366 * 24 * 60 * 60;
    match seconds {
        Some(s) if s == 0 || s > YEAR => Err("XP can last from 1 second to 366 days".to_string()),
        _ => Ok(()),
    }
}

/// Change how long XP lasts, or make it last for ever. XP already earned keeps
/// the time it was given.
#[reducer]
pub fn admin_set_xp_lifetime(ctx: &ReducerContext, seconds: Option<u64>) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    check_xp_lifetime(seconds)?;
    let old = ctx.db.game_settings().id().find(&0).ok_or("XP does not expire on this site")?;
    if old.xp_ttl_seconds == seconds {
        return Ok(());
    }
    let text = |s: Option<u64>| s.map_or("for ever".to_string(), |s| format!("{s} seconds"));
    let detail = format!("XP lasts {} → {}", text(old.xp_ttl_seconds), text(seconds));
    ctx.db.game_settings().id().update(GameSettings { xp_ttl_seconds: seconds, ..old });
    record(ctx, &admin.username, "settings.xp-lifetime", detail);
    Ok(())
}

// =============================================================================
// Domains
// =============================================================================

/// Add a domain or change its adult mode. Takes effect at once for everyone on it.
#[reducer]
pub fn admin_set_site(ctx: &ReducerContext, domain: String, adult: bool) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    set_site(ctx, &admin.username, domain, adult)
}

/// The same, for setting up a new database.
#[reducer]
pub fn owner_set_site(ctx: &ReducerContext, domain: String, adult: bool) -> Result<(), String> {
    require_owner(ctx)?;
    set_site(ctx, "(server)", domain, adult)
}

fn set_site(ctx: &ReducerContext, admin: &str, domain: String, adult: bool) -> Result<(), String> {
    let domain = domain.trim().to_ascii_lowercase();
    let is_host = !domain.is_empty()
        && domain.len() <= 253
        && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !is_host {
        return Err("Enter a domain like play.example.com, without https:// or a port".to_string());
    }
    if ctx.db.site().domain().find(&domain).is_some() {
        ctx.db.site().domain().update(Site { domain: domain.clone(), adult });
    } else {
        ctx.db.site().insert(Site { domain: domain.clone(), adult });
    }
    if !adult {
        drop_disallowed_activities(ctx);
    }
    record(ctx, admin, "site.update", format!("{}: adult mode {}", domain, if adult { "on" } else { "off" }));
    Ok(())
}

/// Forget a domain. If it is still served, it counts as non-adult.
#[reducer]
pub fn admin_delete_site(ctx: &ReducerContext, domain: String) -> Result<(), String> {
    let admin = require_admin(ctx)?;
    if !ctx.db.site().domain().delete(&domain) {
        return Err("Domain not found".to_string());
    }
    drop_disallowed_activities(ctx);
    record(ctx, &admin.username, "site.delete", domain);
    Ok(())
}
