//! The key exchange the S3 client offers.

use pyn_s3::{S3ObjectStore, S3Settings};
use pyn_testkit::tls::{Before, HelloServer, ProtocolVersion, Speaks, TlsServer};

#[tokio::test]
async fn the_client_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let spool = tempfile::tempdir().unwrap();
    let mut settings = S3Settings::new(
        format!("https://127.0.0.1:{}", server.port),
        "bucket",
        "id",
        "secret",
    );
    settings.path_style = true;
    settings.max_attempts = 1;
    settings.spool_dir = spool.path().into();
    let store = S3ObjectStore::open(settings).await.unwrap();
    assert!(store.probe().await.is_err());
    server.assert_hybrid_first();
}

#[tokio::test]
async fn a_tls_1_2_service_is_refused_unless_allowed() {
    let service = TlsServer::start(Speaks::Tls12Only, Before::Nothing);
    let spool = tempfile::tempdir().unwrap();
    for (allow, agreed) in [(false, None), (true, Some(ProtocolVersion::TLSv1_2))] {
        let mut settings = S3Settings::new(
            format!("https://127.0.0.1:{}", service.port),
            "bucket",
            "id",
            "secret",
        );
        settings.path_style = true;
        settings.max_attempts = 1;
        settings.spool_dir = spool.path().into();
        settings.allow_tls12 = allow;
        let store = S3ObjectStore::open(settings).await.unwrap();
        // With TLS 1.2 allowed the client stops later, at the unknown test authority.
        let err = store.probe().await.unwrap_err().to_string();
        assert_eq!(err.contains("PYN_S3_ALLOW_TLS12"), !allow, "{err}");
        assert_eq!(service.negotiated(), agreed);
    }
}
