//! A device that signed in before stands outside the cap that unfamiliar devices share (#1918).

use std::sync::Arc;

use chrono::{Duration, TimeZone, Utc};
use pyn_core::device_proof::DEVICE_PROOF_DAYS;
use pyn_core::memory::MemoryAccessStore;
use pyn_core::{
    AccessConfig, AccessService, AccessStore, Credential, Identity, ManualClock, MemoryLimitEvents,
    Pause, PynError, RateLimits, Registration, RegistrationMode, UserId,
};

const PASSWORD: &str = "correct horse battery staple";

struct World {
    access: AccessService,
    clock: Arc<ManualClock>,
}

async fn world(cap: u32) -> World {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap(),
    ));
    let access = AccessService::new(
        Arc::new(MemoryAccessStore::new()),
        clock.clone(),
        Arc::new(MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        registration: RegistrationMode::Open,
        require_email_verification: false,
        limits: RateLimits {
            sign_in_unfamiliar: cap,
            ..RateLimits::default()
        },
        ..AccessConfig::default()
    });
    for name in ["alice", "bob"] {
        access
            .register(Registration::new(name, PASSWORD))
            .await
            .unwrap();
    }
    World { access, clock }
}

impl World {
    async fn sign_in(
        &self,
        user: &str,
        password: &str,
        client: u32,
        device: Option<&str>,
    ) -> Result<(), PynError> {
        let client = format!("203.0.113.{client}");
        self.access
            .login_from(user, password, None, Some(&client), device)
            .await
            .map(|_| ())
    }

    async fn proof(&self, user: &str) -> String {
        let user = UserId::new(user);
        self.access.device_proof(&user).await.unwrap()
    }

    /// Wrong passwords for `user`, each from its own address.
    async fn guess(&self, user: &str, times: u32) {
        for n in 0..times {
            let _ = self.sign_in(user, "wrong password", n, None).await;
        }
    }
}

fn refused(r: Result<(), PynError>) -> bool {
    matches!(r, Err(PynError::TooManyAttempts { .. }))
}

#[tokio::test]
async fn guesses_from_many_addresses_hit_a_cap_that_a_known_device_is_outside() {
    let w = world(8).await;
    let proof = w.proof("alice").await;
    w.guess("alice", 8).await;
    assert!(refused(w.sign_in("alice", PASSWORD, 100, None).await));
    w.sign_in("alice", PASSWORD, 101, Some(&proof))
        .await
        .unwrap();
    w.sign_in("bob", PASSWORD, 102, None).await.unwrap();

    w.clock.advance(Duration::minutes(15));
    w.sign_in("alice", PASSWORD, 103, None).await.unwrap();
}

#[tokio::test]
async fn right_passwords_do_not_use_up_the_cap_and_zero_turns_it_off() {
    let w = world(2).await;
    for client in 0..5 {
        w.sign_in("alice", PASSWORD, client, None).await.unwrap();
    }
    let open = world(0).await;
    open.guess("alice", 40).await;
    open.sign_in("alice", PASSWORD, 100, None).await.unwrap();
}

#[tokio::test]
async fn a_proof_is_bound_to_its_account_expires_and_cannot_be_altered() {
    let w = world(2).await;
    let (alice, bob) = (w.proof("alice").await, w.proof("bob").await);
    w.guess("alice", 2).await;
    let mut altered = alice.clone();
    altered.pop();
    for bad in [
        bob.as_str(),
        altered.as_str(),
        "pynd1.9999999999.00.00",
        "x",
    ] {
        assert!(refused(w.sign_in("alice", PASSWORD, 50, Some(bad)).await));
    }
    w.clock.advance(Duration::days(DEVICE_PROOF_DAYS));
    w.guess("alice", 2).await;
    assert!(refused(
        w.sign_in("alice", PASSWORD, 51, Some(&alice)).await
    ));
}

#[tokio::test]
async fn a_password_change_revokes_the_proofs() {
    let w = world(2).await;
    let old = w.proof("alice").await;
    w.access
        .recover_admin("alice", "another long password")
        .await
        .unwrap();
    w.guess("alice", 2).await;
    let r = w.sign_in("alice", "another long password", 50, Some(&old));
    assert!(refused(r.await));
}

#[tokio::test]
async fn a_known_device_has_its_own_limit_across_addresses() {
    let w = world(20).await;
    let proof = w.proof("alice").await;
    for client in 0..5 {
        let _ = w
            .sign_in("alice", "wrong password", client, Some(&proof))
            .await;
    }
    assert!(refused(
        w.sign_in("alice", PASSWORD, 50, Some(&proof)).await
    ));
}

#[tokio::test]
async fn a_password_change_returns_a_proof_for_the_new_password() {
    let w = world(2).await;
    let alice = Identity {
        user: UserId::new("alice"),
        credential: Credential::Session,
    };
    let new = "another long password";
    let proof = w
        .access
        .change_password(&alice, Some(PASSWORD), new, None)
        .await
        .unwrap()
        .unwrap();
    w.guess("alice", 2).await;
    w.sign_in("alice", new, 50, Some(&proof)).await.unwrap();
}

/// Gives alice bob's password while a delayed attempt waits.
struct Reset(Arc<MemoryAccessStore>);

#[async_trait::async_trait]
impl Pause for Reset {
    async fn pause(&self, _: std::time::Duration) {
        let bob = self.0.password_hash(&UserId::new("bob")).await.unwrap();
        self.0
            .set_password_hash(&UserId::new("alice"), &bob.unwrap())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_password_changed_during_the_delay_is_the_one_checked_and_proved() {
    let store = Arc::new(MemoryAccessStore::new());
    let access = AccessService::new(
        store.clone(),
        Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap(),
        )),
        Arc::new(MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        registration: RegistrationMode::Open,
        require_email_verification: false,
        ..AccessConfig::default()
    })
    .with_pause(Arc::new(Reset(store.clone())));
    let new = "bob's long password";
    for (name, password) in [("alice", PASSWORD), ("bob", new)] {
        access
            .register(Registration::new(name, password))
            .await
            .unwrap();
    }
    let sign_in = async |password: &str, n: u32| {
        let client = format!("203.0.113.{n}");
        access
            .login_from("alice", password, None, Some(&client), None)
            .await
    };
    for n in 0..5 {
        assert!(sign_in("wrong password", n).await.is_err());
    }
    let old = sign_in(PASSWORD, 10).await;
    assert!(matches!(old, Err(PynError::Unauthenticated(_))), "{old:?}");
    let (_, _, proof) = sign_in(new, 11).await.unwrap();
    let again = access
        .login_from("alice", new, None, None, proof.as_deref())
        .await;
    assert!(again.is_ok());
}

#[tokio::test]
async fn revoking_everything_makes_every_device_unfamiliar_again() {
    let w = world(2).await;
    let before = w.proof("alice").await;
    w.access.revoke_all_sessions_from_host(false).await.unwrap();
    let after = w.proof("alice").await;
    w.guess("alice", 2).await;
    assert!(refused(
        w.sign_in("alice", PASSWORD, 100, Some(&before)).await
    ));
    w.sign_in("alice", PASSWORD, 101, Some(&after))
        .await
        .unwrap();
}
