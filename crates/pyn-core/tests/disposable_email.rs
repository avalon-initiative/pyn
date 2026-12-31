//! Refusing domains (#2840): every place that takes a new address asks the policy; held addresses stay.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{TimeZone, Utc};
use pyn_core::memory::MemoryAccessStore;
use pyn_core::{
    AccessConfig, AccessService, Credential, EmailDomainPolicy, Identity, ManualClock,
    MemoryEmailSender, NewServerInvitation, PynError, Registration, RegistrationMode, SetupRequest,
    UserId,
};

const PASSWORD: &str = "correct horse battery";
const TOKEN: &str = "test-setup-token";

#[derive(Default)]
struct Policy {
    off: AtomicBool,
}

impl EmailDomainPolicy for Policy {
    fn refuses(&self, domain: &str) -> bool {
        !self.off.load(Ordering::SeqCst) && domain == "throwaway.example"
    }
}

fn service(verification: bool) -> (AccessService, Arc<Policy>, Arc<MemoryEmailSender>) {
    let policy = Arc::new(Policy::default());
    let mail = Arc::new(MemoryEmailSender::new());
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let svc = AccessService::new(
        Arc::new(MemoryAccessStore::new()),
        clock,
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        registration: RegistrationMode::Open,
        require_email_verification: verification,
        public_url: "https://pyn.example".into(),
        ..AccessConfig::default()
    })
    .with_email(mail.clone())
    .with_email_domains(policy.clone());
    (svc, policy, mail)
}

fn session(name: &str) -> Identity {
    Identity {
        user: UserId::new(name),
        credential: Credential::Session,
    }
}

fn refused(error: PynError) {
    assert_eq!(error.code(), "email_refused", "{error}");
    assert!(error.to_string().contains("disposable"), "{error}");
}

#[tokio::test]
async fn sign_up_refuses_the_domain_with_and_without_verification() {
    for verification in [true, false] {
        let (svc, _, mail) = service(verification);
        let request = Registration::new("alice", PASSWORD).email("a@Throwaway.Example");
        refused(svc.register(request).await.unwrap_err());
        assert!(mail.sent().is_empty());
        svc.register(Registration::new("alice", PASSWORD).email("a@example.org"))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn adding_an_address_is_refused_and_a_held_one_stays() {
    let (svc, policy, _) = service(false);
    policy.off.store(true, Ordering::SeqCst);
    svc.register(Registration::new("alice", PASSWORD).email("old@throwaway.example"))
        .await
        .unwrap();
    policy.off.store(false, Ordering::SeqCst);

    let alice = session("alice");
    refused(
        svc.add_email(&alice, "new@throwaway.example")
            .await
            .unwrap_err(),
    );
    svc.login("alice", PASSWORD, None).await.unwrap();
    svc.add_email(&alice, "a@example.org").await.unwrap();
    let held = svc.list_emails(&alice).await.unwrap();
    assert!(held.iter().any(|e| e.address == "old@throwaway.example"));
}

#[tokio::test]
async fn an_emailed_invitation_to_the_domain_is_refused() {
    let (svc, _, mail) = service(false);
    svc.admin_for_tests(&UserId::new("root")).await.unwrap();
    let request = NewServerInvitation {
        email: Some("x@throwaway.example".into()),
        grant: None,
        days: None,
    };
    refused(
        svc.create_server_invitation(&session("root"), request)
            .await
            .unwrap_err(),
    );
    assert!(mail.sent().is_empty());
}

#[tokio::test]
async fn setup_refuses_the_domain() {
    let (svc, ..) = service(false);
    let svc = svc.with_setup_token(TOKEN).unwrap();
    let request = SetupRequest {
        token: TOKEN,
        username: "root",
        password: PASSWORD,
        email: Some("root@throwaway.example"),
        server_name: None,
        public_url: None,
        registration: RegistrationMode::Closed,
        access_mode: None,
        client: None,
    };
    refused(svc.complete_setup(request).await.unwrap_err());
}
