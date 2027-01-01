//! Session model — one row per live browser tab.

use spacetimedb::{table, ConnectionId, Identity, Timestamp};

/// A WebSocket connection that called `start_session`.
///
/// Every HTTP reducer call also connects and disconnects, so a disconnect only
/// means "the user left" when its connection has a row here.
#[table(accessor = session)]
pub struct Session {
    /// The WebSocket's connection.
    #[primary_key]
    pub connection_id: ConnectionId,

    /// Who is connected. Several tabs of one browser share an identity.
    #[index(btree)]
    pub identity: Identity,

    /// The domain the page was loaded from, or empty if the proxy did not vouch
    /// for one.
    pub domain: String,

    /// When the session started.
    pub started_at: Timestamp,
}
