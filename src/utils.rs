//! Utility functions for the Damsels SpacetimeDB module.

use spacetimedb::rand::Rng;
use spacetimedb::ReducerContext;

use crate::models::room::{room, room_invitation};

/// Pick `len` random characters from `chars`.
fn random_code(ctx: &ReducerContext, chars: &[u8], len: usize) -> String {
    (0..len).map(|_| chars[ctx.rng().gen_range(0..chars.len())] as char).collect()
}

/// Generate an unused 5-character room code.
/// Uses alphanumeric characters excluding ambiguous ones (0, O, I, L, 1).
pub fn generate_room_code(ctx: &ReducerContext) -> String {
    loop {
        let code = random_code(ctx, b"ABCDEFGHJKMNPQRSTUVWXYZ23456789", 5);
        if ctx.db.room().code().find(&code).is_none() {
            return code;
        }
    }
}

/// Generate an unused 16-character invitation token.
pub fn generate_invitation_token(ctx: &ReducerContext) -> String {
    loop {
        let token = random_code(ctx, b"abcdefghjkmnpqrstuvwxyz23456789", 16);
        if ctx.db.room_invitation().token().find(&token).is_none() {
            return token;
        }
    }
}
