//! Keys and signed commits made by ssh-keygen and git: stored keys and history must read and verify unchanged.

use base64::{Engine, engine::general_purpose::STANDARD};
use pyn_core::signing::check_signature;
use pyn_core::types::Commit;
use pyn_core::{SignatureCheck, UnverifiedReason, Verification, ssh};
use pyn_object::Algorithm;
use serde_json::Value;

const VECTORS: &str = include_str!("fixtures/signatures/ssh.json");

fn vectors() -> Vec<Value> {
    serde_json::from_str(VECTORS).unwrap()
}

fn text<'a>(v: &'a Value, field: &str) -> &'a str {
    v[field].as_str().unwrap()
}

#[test]
fn stored_keys_keep_their_form_and_fingerprint() {
    for v in vectors() {
        let parsed = ssh::parse(text(&v, "public_key")).unwrap();
        assert_eq!(parsed.public_key, text(&v, "public_key"), "{}", v["name"]);
        assert_eq!(parsed.fingerprint, text(&v, "fingerprint"), "{}", v["name"]);
    }
}

#[test]
fn commits_signed_by_git_still_verify() {
    for v in vectors() {
        for c in v["commits"].as_array().unwrap() {
            let algorithm = match text(c, "object_format") {
                "sha1" => Algorithm::Sha1,
                _ => Algorithm::Sha256,
            };
            let raw = STANDARD.decode(text(c, "raw")).unwrap();
            let commit = Commit::from_raw(algorithm, raw, None).unwrap();
            let good = SignatureCheck::Good {
                fingerprint: text(&v, "fingerprint").into(),
            };
            assert_eq!(check_signature(&commit), good, "{}", v["name"]);
        }
    }
}

// git signs with a 1024-bit key; verification has always required 2048 bits.
#[test]
fn a_small_rsa_signature_is_refused() {
    let raw = include_bytes!("fixtures/signatures/rsa1024.commit").to_vec();
    let commit = Commit::from_raw(Algorithm::Sha1, raw, None).unwrap();
    let refused = SignatureCheck::Failed(Verification::Unverified {
        reason: UnverifiedReason::BadSignature,
        fingerprint: Some("SHA256:83VJQOILIJwhk4YuLnCl/Q2NzLihCxD+z+seMWAqzBs".into()),
    });
    assert_eq!(check_signature(&commit), refused);
}

#[test]
fn the_largest_accepted_rsa_key_verifies() {
    let key = ssh::parse(include_str!("fixtures/keys/rsa8192.pub")).unwrap();
    let raw = include_bytes!("fixtures/signatures/rsa8192.commit").to_vec();
    let commit = Commit::from_raw(Algorithm::Sha1, raw, None).unwrap();
    let good = SignatureCheck::Good {
        fingerprint: key.fingerprint,
    };
    assert_eq!(check_signature(&commit), good);
}
