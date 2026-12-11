//! Assertions signed by OpenSSL: stored passkey keys must keep verifying, and malleable Ed25519 stays refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "integration tests are outside the runtime panic lints (docs/ci.md)"
)]

use base64::{Engine, engine::general_purpose::STANDARD};
use pyn_webauthn::{ALG_EDDSA, ALG_ES256, Error, Expected, PublicKey, verify_assertion};
use serde_json::Value;

const VECTORS: &str = include_str!("fixtures/assertions.json");

fn vectors() -> Value {
    serde_json::from_str(VECTORS).unwrap()
}

fn bytes(v: &Value) -> Vec<u8> {
    STANDARD.decode(v.as_str().unwrap()).unwrap()
}

fn verify(all: &Value, cose_key: &[u8], signature: &[u8]) -> Result<(), Error> {
    let expected = Expected {
        challenge: b"vector-challenge",
        rp_id: "pyn.example",
        origins: &["https://pyn.example"],
        require_user_verification: true,
    };
    let client_data = all["client_data_json"].as_str().unwrap().as_bytes();
    let auth = bytes(&all["authenticator_data"]);
    verify_assertion(client_data, &auth, signature, cose_key, 6, &expected).map(drop)
}

#[test]
fn es256_verifies_with_either_half_of_s() {
    let all = vectors();
    let key = bytes(&all["es256"]["cose_key"]);
    assert_eq!(PublicKey::from_cose(&key).unwrap().alg(), ALG_ES256);
    for name in ["low_s", "high_s"] {
        let signature = bytes(&all["es256"]["signatures"][name]);
        assert_eq!(verify(&all, &key, &signature), Ok(()), "{name}");
    }
}

#[test]
fn ed25519_verifies_and_refuses_a_non_canonical_s() {
    let all = vectors();
    let key = bytes(&all["eddsa"]["cose_key"]);
    assert_eq!(PublicKey::from_cose(&key).unwrap().alg(), ALG_EDDSA);
    assert_eq!(
        verify(&all, &key, &bytes(&all["eddsa"]["signature"])),
        Ok(())
    );
    let malleable = bytes(&all["eddsa"]["non_canonical_s"]);
    assert_eq!(verify(&all, &key, &malleable), Err(Error::SignatureInvalid));
}

#[test]
fn ed25519_refuses_a_small_order_key() {
    let all = vectors();
    // The identity point as key and as R, with S = 0, satisfies the unstrict equation for any message.
    let mut point = [0u8; 32];
    point[0] = 1;
    let mut cose = bytes(&all["eddsa"]["cose_key"]);
    let at = cose.len() - 32;
    cose[at..].copy_from_slice(&point);
    let mut signature = [0u8; 64];
    signature[..32].copy_from_slice(&point);
    assert_eq!(
        verify(&all, &cose, &signature),
        Err(Error::SignatureInvalid)
    );
}
