//! The key exchange the database connection offers. Needs no database.

use pyn_postgres::PgMetadataStore;
use pyn_testkit::tls::{Before, HelloServer};

#[tokio::test]
async fn the_client_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::PostgresSslRequest);
    let url = format!(
        "postgres://pyn@127.0.0.1:{}/pyn?sslmode=require",
        server.port
    );
    assert!(PgMetadataStore::connect(&url, false).await.is_err());
    server.assert_hybrid_first();
}
