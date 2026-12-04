//! Proof that a device signed in to an account before: an expiry and a nonce, authenticated with the account's
//! stored password hash, so a password change revokes every proof and none needs storing.

use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::access::token;
use crate::error::Result;
use crate::types::UserId;

/// How long a proof lasts; every sign-in issues a fresh one.
pub const DEVICE_PROOF_DAYS: i64 = 90;

const VERSION: &str = "pynd1";

fn mac(password_hash: &str, user: &UserId, expires: i64, nonce: &str) -> Option<Hmac<Sha256>> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(password_hash.as_bytes()).ok()?;
    mac.update(format!("{VERSION}\0{}\0{expires}\0{nonce}", user.as_str()).as_bytes());
    Some(mac)
}

pub(crate) fn issue(
    password_hash: &str,
    user: &UserId,
    now: DateTime<Utc>,
) -> Result<Option<String>> {
    let expires = crate::clock::saturating_add(now, Duration::days(DEVICE_PROOF_DAYS)).timestamp();
    let nonce = token::random_hex(16)?;
    Ok(mac(password_hash, user, expires, &nonce).map(|m| {
        let tag = hex::encode(m.finalize().into_bytes());
        format!("{VERSION}.{expires}.{nonce}.{tag}")
    }))
}

/// The proof's nonce when it is this account's, unexpired and made since the last password change.
pub(crate) fn verify<'a>(
    password_hash: &str,
    user: &UserId,
    proof: &'a str,
    now: DateTime<Utc>,
) -> Option<&'a str> {
    let mut parts = proof.split('.');
    let (version, expires, nonce, tag) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let expires: i64 = expires.parse().ok()?;
    if version != VERSION || parts.next().is_some() || expires <= now.timestamp() {
        return None;
    }
    mac(password_hash, user, expires, nonce)?
        .verify_slice(&hex::decode(tag).ok()?)
        .ok()?;
    Some(nonce)
}
