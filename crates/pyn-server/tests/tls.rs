//! The key exchange of the server's outbound TLS: the webhook sender and the certificate probe.

use pyn_server::certificate::{ProbeOptions, Target, probe};
use pyn_server::webhook_delivery::{HttpSender, OutgoingRequest, SafeSender};
use pyn_testkit::tls::{Before, HelloServer};

#[tokio::test]
async fn webhook_delivery_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let request = OutgoingRequest {
        url: format!("https://127.0.0.1:{}/hook", server.port),
        headers: Vec::new(),
        body: Vec::new(),
    };
    let sender = SafeSender::new(false, Vec::new()).allowing_loopback();
    assert!(sender.send(request).await.is_err());
    server.assert_hybrid_first();
}

#[tokio::test]
async fn the_certificate_probe_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let target = Target {
        host: "127.0.0.1".into(),
        port: server.port,
    };
    assert!(probe(&target, &ProbeOptions::default()).await.is_err());
    server.assert_hybrid_first();
}
