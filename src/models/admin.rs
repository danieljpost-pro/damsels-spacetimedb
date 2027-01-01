//! Administration models — who runs the server, per-domain settings and history.

use spacetimedb::{table, Identity, Timestamp};

/// The identity that published this database.
///
/// Only it can seed data, create the first admin and set the site secret.
/// Always has `id` 0.
#[table(accessor = module_owner)]
pub struct ModuleOwner {
    #[primary_key]
    pub id: u8,
    pub identity: Identity,
}

/// Key shared with the proxy, which signs the domain a visitor came through.
/// Always has `id` 0.
#[table(accessor = site_secret)]
pub struct SiteSecret {
    #[primary_key]
    pub id: u8,
    pub key: Vec<u8>,
}

/// Settings for a domain the game is served on. Unlisted domains are non-adult.
#[derive(Clone)]
#[table(accessor = site)]
pub struct Site {
    /// Host name as the browser shows it, without the port.
    #[primary_key]
    pub domain: String,

    /// Whether visitors on this domain get adult categories and activities.
    #[index(btree)]
    pub adult: bool,
}

/// An account that may not sign in.
#[table(accessor = suspended_user)]
pub struct SuspendedUser {
    #[primary_key]
    pub user_id: u64,
    pub suspended_at: Timestamp,
}

/// One change made by an admin.
#[table(accessor = admin_log)]
pub struct AdminLog {
    #[primary_key]
    pub id: u64,
    pub at: Timestamp,
    /// Username at the time, kept even if the account is later removed.
    pub admin: String,
    /// What was done, e.g. "activity.update".
    pub action: String,
    pub detail: String,
}

/// The newest `admin_log` ID, so that views can read the latest entries by
/// index. Always has `id` 0.
#[table(accessor = admin_log_head)]
pub struct AdminLogHead {
    #[primary_key]
    pub id: u8,
    pub last: u64,
}

/// How often an activity has been completed, counted once per room.
#[table(accessor = activity_stats)]
pub struct ActivityStats {
    #[primary_key]
    pub activity_id: u64,
    pub completed: u64,
}
