//! The TLS listener: TLS 1.3 only, the caller's address reaches handlers, and bad files are refused.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use axum::Router;
use axum::extract::ConnectInfo;
use axum::routing::get;
use axum::serve::ListenerExt;
use pyn_server::tls_listener::{TlsFiles, TlsListener, TlsServer};
use rustls::RootCertStore;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;

fn openssl(dir: &Path, args: &[&str]) {
    let out = Command::new("openssl")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the openssl command is needed for these tests");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A leaf for `localhost` signed by a fresh CA; the CA certificate is `<name>-ca.pem`.
fn make_cert(dir: &Path, name: &str) -> TlsFiles {
    let ca = format!("{name}-ca");
    let leaf = name;
    openssl(
        dir,
        &[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-days",
            "30",
            "-subj",
            "/CN=test ca",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-keyout",
            &format!("{ca}.key"),
            "-out",
            &format!("{ca}.pem"),
        ],
    );
    openssl(
        dir,
        &[
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-subj",
            "/CN=localhost",
            "-keyout",
            &format!("{leaf}.key"),
            "-out",
            &format!("{leaf}.csr"),
        ],
    );
    std::fs::write(
        dir.join(format!("{leaf}.ext")),
        "subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n",
    )
    .unwrap();
    openssl(
        dir,
        &[
            "x509",
            "-req",
            "-in",
            &format!("{leaf}.csr"),
            "-CA",
            &format!("{ca}.pem"),
            "-CAkey",
            &format!("{ca}.key"),
            "-CAcreateserial",
            "-days",
            "30",
            "-extfile",
            &format!("{leaf}.ext"),
            "-out",
            &format!("{leaf}.pem"),
        ],
    );
    TlsFiles {
        cert: dir.join(format!("{leaf}.pem")),
        key: dir.join(format!("{leaf}.key")),
    }
}

fn client(
    files: &TlsFiles,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> TlsConnector {
    let ca = files.cert.with_file_name(format!(
        "{}-ca.pem",
        files.cert.file_stem().unwrap().to_string_lossy()
    ));
    let der = std::fs::read(ca).unwrap();
    let mut roots = RootCertStore::empty();
    let pem = rustls::pki_types::pem::PemObject::pem_slice_iter(&der)
        .collect::<Result<Vec<CertificateDer>, _>>()
        .unwrap();
    roots.add(pem[0].clone()).unwrap();
    let config =
        rustls::ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_protocol_versions(versions)
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

async fn serve(server: TlsServer) -> std::net::SocketAddr {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listener = TlsListener::new(tcp, server).unwrap().tap_io(|_| {});
    let addr = axum::serve::Listener::local_addr(&listener).unwrap();
    let app =
        Router::new().route(
            "/peer",
            get(
                |ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>| async move {
                    peer.ip().to_string()
                },
            ),
        );
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    addr
}

#[tokio::test]
async fn serves_tls13_with_the_caller_address() {
    let dir = tempfile::tempdir().unwrap();
    let files = make_cert(dir.path(), "a");
    let addr = serve(TlsServer::new(files.clone()).unwrap()).await;
    let tcp = TcpStream::connect(addr).await.unwrap();
    let mut tls = client(&files, &[&rustls::version::TLS13])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    tls.write_all(b"GET /peer HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut body = String::new();
    tls.read_to_string(&mut body).await.unwrap();
    assert!(body.starts_with("HTTP/1.1 200"), "{body}");
    assert!(body.ends_with("127.0.0.1"), "{body}");
}

#[tokio::test]
async fn refuses_tls12() {
    let dir = tempfile::tempdir().unwrap();
    let files = make_cert(dir.path(), "a");
    let addr = serve(TlsServer::new(files.clone()).unwrap()).await;
    let tcp = TcpStream::connect(addr).await.unwrap();
    let refused = client(&files, &[&rustls::version::TLS12])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await;
    assert!(refused.is_err());
}

#[tokio::test]
async fn refuses_unusable_files() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (make_cert(dir.path(), "a"), make_cert(dir.path(), "b"));
    let mismatch = TlsServer::new(TlsFiles {
        cert: a.cert.clone(),
        key: b.key,
    });
    assert!(mismatch.err().unwrap().contains("does not match"));
    let missing = TlsServer::new(TlsFiles {
        cert: dir.path().join("none.pem"),
        key: a.key,
    });
    assert!(missing.err().unwrap().contains("cannot read"));
}
