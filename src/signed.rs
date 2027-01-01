//! Statements signed by the admin service and proxy, passed on by the browser.
//!
//! The module cannot see which domain a visitor used, and checking a password
//! here would stall every player. Both happen outside, and the result arrives
//! as an argument signed with the shared key from `site_secret`.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use spacetimedb::ReducerContext;

use crate::models::admin::site_secret;

/// Join fields so that no two different statements give the same bytes.
fn message(purpose: &str, fields: &[&str], expires: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    for field in [purpose].iter().chain(fields) {
        bytes.extend((field.len() as u64).to_be_bytes());
        bytes.extend(field.as_bytes());
    }
    bytes.extend(expires.to_be_bytes());
    bytes
}

fn matches(key: &[u8], message: &[u8], signature: &str) -> bool {
    let (Ok(mut mac), Ok(signature)) = (Hmac::<Sha256>::new_from_slice(key), hex::decode(signature)) else {
        return false;
    };
    mac.update(message);
    mac.verify_slice(&signature).is_ok()
}

/// Whether `signature` covers this purpose, these fields and this expiry, and
/// has not expired. `expires` is in seconds since 1970.
pub fn is_signed(ctx: &ReducerContext, purpose: &str, fields: &[&str], expires: u64, signature: &str) -> bool {
    let now = ctx.timestamp.to_micros_since_unix_epoch() / 1_000_000;
    let Some(secret) = ctx.db.site_secret().id().find(&0) else {
        return false;
    };
    i64::try_from(expires).is_ok_and(|expires| now <= expires)
        && matches(&secret.key, &message(purpose, fields, expires), signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The admin service has the same test, so the two cannot drift apart.
    #[test]
    fn agrees_with_the_admin_service() {
        let signature = "396a0c5875a2948fc9275d492bf4aab3d4241e570a900375a5c1c2665c786843";
        let signed = message("site", &["example.com"], 1_800_000_000);
        assert!(matches(b"test key", &signed, signature));
        assert!(!matches(b"other key", &signed, signature));
        assert!(!matches(b"test key", &message("site", &["example.org"], 1_800_000_000), signature));
        assert!(!matches(b"test key", &message("site", &["example.com"], 1_800_000_001), signature));
        assert!(!matches(b"test key", &signed, ""));
        assert!(!matches(b"test key", &signed, "not hex"));
    }

    #[test]
    fn fields_cannot_run_into_each_other() {
        assert_ne!(message("a", &["bc", "d"], 1), message("a", &["b", "cd"], 1));
    }
}
