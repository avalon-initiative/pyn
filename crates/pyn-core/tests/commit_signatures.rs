//! The verified state of signed commits (#1427): SSH signatures over the commit without its signature header, checked
//! against the keys accounts registered and the committer's verified address.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{TimeZone, Utc};
use pyn_core::memory::MemoryAccessStore;
use pyn_core::signing::signature_header;
use pyn_core::{
    AccessService, AccessStore, Commit, Credential, Identity, ManualClock, RepoId, Role,
    UnverifiedReason, UserId, Verification,
};
use pyn_object::{Algorithm, Kind, Signature, hash_object};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{HashAlg, LineEnding, PrivateKey};

const PGP: &str =
    "-----BEGIN PGP SIGNATURE-----\n\niQEzBAABCAAdFiEE\n=abcd\n-----END PGP SIGNATURE-----";

fn key(seed: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
}

fn fingerprint(k: &PrivateKey) -> String {
    k.public_key().fingerprint(HashAlg::Sha256).to_string()
}

fn person(email: &str) -> Signature {
    Signature {
        name: b"Alice".to_vec(),
        email: email.as_bytes().to_vec(),
        time: 1_790_000_000,
        offset_minutes: 0,
    }
}

fn unsigned(algorithm: Algorithm, committer: &str) -> pyn_object::Commit {
    pyn_object::Commit {
        tree: hash_object(algorithm, Kind::Tree, b"").unwrap(),
        parents: vec![],
        author: person("alice@example.org"),
        committer: person(committer),
        extra_headers: vec![],
        message: b"signed change\n".to_vec(),
    }
}

/// The commit with `armored` in the signature header `algorithm` verifies, as git writes it.
fn with_signature(algorithm: Algorithm, mut c: pyn_object::Commit, armored: &str) -> Commit {
    let header = signature_header(algorithm).as_bytes().to_vec();
    c.extra_headers
        .push((header, armored.trim_end().as_bytes().to_vec()));
    Commit::from_raw(algorithm, c.encode(algorithm).unwrap(), None).unwrap()
}

fn ssh_signed(algorithm: Algorithm, by: &PrivateKey, namespace: &str, committer: &str) -> Commit {
    let c = unsigned(algorithm, committer);
    let payload = c.encode(algorithm).unwrap();
    let sig = by.sign(namespace, HashAlg::Sha512, &payload).unwrap();
    with_signature(algorithm, c, &sig.to_pem(LineEnding::LF).unwrap())
}

struct World {
    access: AccessService,
    alice: Identity,
}

async fn world() -> World {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 11, 29, 9, 0, 0).unwrap(),
    ));
    let store = Arc::new(MemoryAccessStore::new());
    let access = AccessService::new(
        store.clone(),
        clock.clone(),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    );
    let root = UserId::new("root");
    access.admin_for_tests(&root).await.unwrap();
    let repo = RepoId::new("game");
    access.add_creator(&repo, &root).await.unwrap();
    let session = |name: &str| Identity {
        user: UserId::new(name),
        credential: Credential::Session,
    };
    access
        .add_user(
            &session("root"),
            &repo,
            "alice",
            "a long password",
            Role::Writer,
        )
        .await
        .unwrap();
    let alice = UserId::new("alice");
    let now = Utc.with_ymd_and_hms(2026, 11, 29, 9, 0, 0).unwrap();
    store
        .add_email(&alice, "alice@example.org", now)
        .await
        .unwrap();
    assert!(
        store
            .confirm_added_email(&alice, "alice@example.org", now)
            .await
            .unwrap()
    );
    store
        .add_email(&alice, "unconfirmed@example.org", now)
        .await
        .unwrap();
    let public = key(1).public_key().to_openssh().unwrap();
    access
        .add_ssh_key(&session("alice"), None, &public)
        .await
        .unwrap();
    World {
        access,
        alice: session("alice"),
    }
}

async fn verify(w: &World, c: &Commit) -> Verification {
    w.access.verify_signatures(&[c]).await.unwrap().remove(0)
}

fn unverified(reason: UnverifiedReason, k: Option<&PrivateKey>) -> Verification {
    Verification::Unverified {
        reason,
        fingerprint: k.map(fingerprint),
    }
}

#[tokio::test]
async fn a_registered_key_and_a_verified_committer_address_verify() {
    let w = world().await;
    for algorithm in [Algorithm::Sha256, Algorithm::Sha1] {
        let c = ssh_signed(algorithm, &key(1), "git", "Alice@Example.org");
        assert_eq!(
            verify(&w, &c).await,
            Verification::Verified {
                signer: UserId::new("alice"),
                fingerprint: fingerprint(&key(1)),
            },
            "{algorithm:?}"
        );
    }
}

#[tokio::test]
async fn an_unregistered_key_or_another_address_is_unverified() {
    let w = world().await;
    let stranger = ssh_signed(Algorithm::Sha256, &key(2), "git", "alice@example.org");
    assert_eq!(
        verify(&w, &stranger).await,
        unverified(UnverifiedReason::UnknownKey, Some(&key(2)))
    );
    for email in ["bob@example.org", "unconfirmed@example.org"] {
        let c = ssh_signed(Algorithm::Sha256, &key(1), "git", email);
        assert_eq!(
            verify(&w, &c).await,
            unverified(UnverifiedReason::EmailMismatch, Some(&key(1))),
            "{email}"
        );
    }
}

#[tokio::test]
async fn a_tampered_commit_or_another_namespace_is_a_bad_signature() {
    let w = world().await;
    let good = ssh_signed(Algorithm::Sha256, &key(1), "git", "alice@example.org");
    let mut raw = good.raw.clone();
    let at = raw.len() - 2;
    raw[at] ^= 1;
    let tampered = Commit::from_raw(Algorithm::Sha256, raw, None).unwrap();
    assert_eq!(
        verify(&w, &tampered).await,
        unverified(UnverifiedReason::BadSignature, Some(&key(1)))
    );
    let file = ssh_signed(Algorithm::Sha256, &key(1), "file", "alice@example.org");
    assert_eq!(
        verify(&w, &file).await,
        unverified(UnverifiedReason::BadSignature, Some(&key(1)))
    );
    let garbage = with_signature(
        Algorithm::Sha256,
        unsigned(Algorithm::Sha256, "alice@example.org"),
        "-----BEGIN SSH SIGNATURE-----\nnot base64\n-----END SSH SIGNATURE-----",
    );
    assert_eq!(
        verify(&w, &garbage).await,
        unverified(UnverifiedReason::BadSignature, None)
    );
}

#[tokio::test]
async fn unsigned_and_openpgp_commits() {
    let w = world().await;
    let plain = Commit::from_raw(
        Algorithm::Sha256,
        unsigned(Algorithm::Sha256, "alice@example.org")
            .encode(Algorithm::Sha256)
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(verify(&w, &plain).await, Verification::Unsigned);
    let pgp = with_signature(
        Algorithm::Sha256,
        unsigned(Algorithm::Sha256, "alice@example.org"),
        PGP,
    );
    assert_eq!(
        verify(&w, &pgp).await,
        unverified(UnverifiedReason::UnsupportedFormat, None)
    );
    let mut c = unsigned(Algorithm::Sha256, "alice@example.org");
    let payload = c.encode(Algorithm::Sha256).unwrap();
    let sig = key(1).sign("git", HashAlg::Sha512, &payload).unwrap();
    let pem = sig.to_pem(LineEnding::LF).unwrap();
    c.extra_headers
        .push((b"gpgsig".to_vec(), pem.trim_end().as_bytes().to_vec()));
    let other_header = Commit::from_raw(
        Algorithm::Sha256,
        c.encode(Algorithm::Sha256).unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(
        verify(&w, &other_header).await,
        unverified(UnverifiedReason::UnsupportedFormat, None),
        "a SHA-256 repository verifies gpgsig-sha256 only, as git does"
    );
}

#[tokio::test]
async fn removing_the_key_unverifies_on_the_next_read() {
    let w = world().await;
    let c = ssh_signed(Algorithm::Sha256, &key(1), "git", "alice@example.org");
    let page = [&c, &c];
    let both = w.access.verify_signatures(&page).await.unwrap();
    assert!(
        both.iter()
            .all(|v| matches!(v, Verification::Verified { .. }))
    );
    let keys = w
        .access
        .list_ssh_keys(&w.alice, &UserId::new("alice"))
        .await
        .unwrap();
    w.access
        .delete_ssh_key(&w.alice, &UserId::new("alice"), &keys[0].id)
        .await
        .unwrap();
    assert_eq!(
        verify(&w, &c).await,
        unverified(UnverifiedReason::UnknownKey, Some(&key(1)))
    );
}

/// A good signature with the `nth` (or every) `from` in its blob replaced by `to`.
fn rewritten(from: &[u8], to: &[u8], nth: Option<usize>) -> Commit {
    let c = unsigned(Algorithm::Sha256, "alice@example.org");
    let payload = c.encode(Algorithm::Sha256).unwrap();
    let pem = key(1)
        .sign("git", HashAlg::Sha512, &payload)
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap();
    let body: String = pem.lines().filter(|l| !l.starts_with('-')).collect();
    let mut blob = STANDARD.decode(body).unwrap();
    let found: Vec<usize> = (0..blob.len())
        .filter(|&i| blob[i..].starts_with(from))
        .collect();
    assert!(!found.is_empty());
    for (n, at) in found.into_iter().enumerate() {
        if nth.is_none_or(|wanted| wanted == n) {
            blob.splice(at..at + from.len(), to.iter().copied());
        }
    }
    let lines: Vec<String> = STANDARD
        .encode(blob)
        .as_bytes()
        .chunks(70)
        .map(|l| String::from_utf8(l.to_vec()).unwrap())
        .collect();
    let armored = format!(
        "-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----",
        lines.join("\n")
    );
    with_signature(Algorithm::Sha256, c, &armored)
}

#[tokio::test]
async fn an_unknown_signature_algorithm_or_version_is_unsupported() {
    let w = world().await;
    let cases = [
        ("key name", rewritten(b"ssh-ed25519", b"ssh-ed99999", None)),
        (
            "vendor key",
            rewritten(b"ssh-ed25519", b"x@y.invalid", None),
        ),
        (
            "signature name",
            rewritten(b"ssh-ed25519", b"ssh-ed99999", Some(1)),
        ),
        ("hash name", rewritten(b"sha512", b"sha999", None)),
        (
            "version",
            rewritten(b"SSHSIG\0\0\0\x01", b"SSHSIG\0\0\0\x02", None),
        ),
    ];
    for (what, commit) in cases {
        let found = verify(&w, &commit).await;
        assert!(
            matches!(
                found,
                Verification::Unverified {
                    reason: UnverifiedReason::UnsupportedFormat,
                    ..
                }
            ),
            "{what}: {found:?}"
        );
    }
}
