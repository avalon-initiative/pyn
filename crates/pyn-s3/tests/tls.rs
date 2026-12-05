//! The key exchange the S3 client offers.

use pyn_s3::{S3ObjectStore, S3Settings};
use pyn_testkit::tls::{Before, HelloServer};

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
