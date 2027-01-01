//! Lifecycle reducers for client connection events.

use spacetimedb::{reducer, ReducerContext, Table};

use crate::models::admin::{module_owner, ModuleOwner};
use crate::models::session::{session, Session};
use crate::models::user::{user, User};
use crate::reducers::seats::{has_session, leave_all_rooms};
use crate::signed::is_signed;

/// Record who published the database. They alone may seed it and add the first admin.
#[reducer(init)]
pub fn init(ctx: &ReducerContext) {
    ctx.db.module_owner().insert(ModuleOwner { id: 0, identity: ctx.sender() });
}

/// Register the calling WebSocket as a live browser session.
///
/// The database's own notice of a new connection does not say this, because
/// every reducer call over HTTP is a connection too.
///
/// `domain` is where the page was loaded from, signed by the proxy. It decides
/// whether adult content may be sent, so an unsigned one is dropped.
///
/// Must be called over the WebSocket, before anything else. Seats left over
/// from an earlier visit are cleared, unless another tab is still open.
#[reducer]
pub fn start_session(
    ctx: &ReducerContext,
    domain: String,
    expires: u64,
    signature: String,
) -> Result<(), String> {
    let connection_id = ctx.connection_id().ok_or("A connection is required")?;

    if !has_session(ctx, ctx.sender()) {
        if let Some(existing_user) = ctx.db.user().identity().find(&ctx.sender()) {
            leave_all_rooms(ctx, existing_user.id);
        }
    }
    if ctx.db.session().connection_id().find(&connection_id).is_none() {
        ctx.db.session().insert(Session {
            connection_id,
            identity: ctx.sender(),
            domain: if is_signed(ctx, "site", &[&domain], expires, &signature) { domain } else { String::new() },
            started_at: ctx.timestamp,
        });
    }
    Ok(())
}

/// Called when a client disconnects, and after every reducer call over HTTP.
///
/// Closing a user's last tab gives up all of their seats immediately.
#[reducer(client_disconnected)]
pub fn client_disconnected(ctx: &ReducerContext) {
    let Some(connection_id) = ctx.connection_id() else {
        return;
    };
    if !ctx.db.session().connection_id().delete(&connection_id) || has_session(ctx, ctx.sender()) {
        return;
    }

    if let Some(existing_user) = ctx.db.user().identity().find(&ctx.sender()) {
        leave_all_rooms(ctx, existing_user.id);
        log::info!("User {} disconnected", existing_user.id);
        ctx.db.user().id().update(User {
            last_seen: ctx.timestamp,
            ..existing_user
        });
    }
}
