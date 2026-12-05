//! The key exchange the OpenID Connect client offers.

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

use pyn_core::{AuthorizationRequest, OidcProvider};
use pyn_oidc::{HttpOidcProvider, OidcConfig};
use pyn_testkit::tls::{Before, HelloServer};

#[tokio::test]
async fn the_client_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let issuer = format!("https://127.0.0.1:{}", server.port);
    let provider = HttpOidcProvider::new(OidcConfig::new(&issuer, "id", "secret")).unwrap();
    let request = AuthorizationRequest {
        state: "state",
        nonce: "nonce",
        code_challenge: "challenge",
        redirect_uri: "https://pyn.example/v1/oidc/callback",
    };
    assert!(provider.authorization_url(&request).await.is_err());
    server.assert_hybrid_first();
}
