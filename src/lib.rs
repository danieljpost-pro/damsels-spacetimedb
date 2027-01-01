//! Damsels - SpacetimeDB Game Backend
//!
//! A session-based, real-time multiplayer game with an Activity Tree
//! progression system.
//!
//! ## Module Structure
//!
//! - `models` - Database table definitions (Player, Room, Activity, etc.)
//! - `reducers` - Client-callable functions organized by domain
//! - `views` - What each client may see; most tables are private
//! - `rules` - Shared game rules, unit tested
//! - `utils` - Helper functions
//! - `admin` - Development-only admin reducers (behind `dev` feature)

use spacetimedb::CaseConversionPolicy;

// =============================================================================
// Module Declarations
// =============================================================================

pub mod models;
pub mod reducers;
pub mod rules;
pub mod utils;
pub mod views;

/// Development-only admin module (conditionally compiled)
#[cfg(feature = "dev")]
pub mod admin;

// =============================================================================
// Module Settings
// =============================================================================

/// Keep table, column and enum variant names exactly as written in the source.
///
/// SpacetimeDB 2.x otherwise changes the case of enum variants (`Player` becomes
/// `player`), which breaks existing databases and the web client.
#[spacetimedb::settings]
const CASE_CONVERSION_POLICY: CaseConversionPolicy = CaseConversionPolicy::None;

// =============================================================================
// Re-exports
// =============================================================================

// Re-export models for SpacetimeDB table registration
pub use models::*;

// Re-export reducers (required for SpacetimeDB to find them)
pub use reducers::*;

// Re-export admin reducers in dev mode
#[cfg(feature = "dev")]
pub use admin::*;
