//! The key exchange of the server's outbound TLS: the webhook sender and the certificate probe.

use pyn_server::certificate::{ProbeOptions, Target, probe};
use pyn_server::webhook_delivery::{HttpSender, OutgoingRequest, SafeSender};
use pyn_testkit::tls::{Before, HelloServer, ProtocolVersion, Speaks, TlsServer};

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

#[tokio::test]
async fn a_tls_1_2_receiver_is_refused_unless_allowed() {
    let receiver = TlsServer::start(Speaks::Tls12Only, Before::Nothing);
    for (allow, agreed) in [(false, None), (true, Some(ProtocolVersion::TLSv1_2))] {
        let mut sender = SafeSender::new(false, Vec::new()).allowing_loopback();
        if allow {
            sender = sender.allowing_tls12();
        }
        let request = OutgoingRequest {
            url: format!("https://127.0.0.1:{}/hook", receiver.port),
            headers: Vec::new(),
            body: Vec::new(),
        };
        // With TLS 1.2 allowed the sender stops later, at the unknown test authority.
        let err = sender.send(request).await.unwrap_err();
        assert_eq!(err.contains("PYN_WEBHOOKS_ALLOW_TLS12"), !allow, "{err}");
        assert_eq!(receiver.negotiated(), agreed);
    }
}

#[tokio::test]
async fn the_certificate_probe_requires_tls_1_3() {
    let front = TlsServer::start(Speaks::Tls12Only, Before::Nothing);
    let target = Target {
        host: "127.0.0.1".into(),
        port: front.port,
    };
    let err = probe(&target, &ProbeOptions::default()).await.unwrap_err();
    assert!(err.contains("TLS 1.3"), "{err}");

    let front = TlsServer::start(Speaks::Tls13, Before::Nothing);
    let target = Target {
        host: "127.0.0.1".into(),
        port: front.port,
    };
    probe(&target, &ProbeOptions::default()).await.unwrap();
}
