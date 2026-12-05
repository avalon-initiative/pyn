//! The key exchange the smart-HTTP and LFS client offers.

use crate::common::{connector, env};
use pyn_gittransport::exchange::list_remote_refs;
use pyn_gitwire::LsRefsOptions;
use pyn_testkit::tls::{Before, HelloServer};

#[test]
fn the_client_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let home = tempfile::tempdir().unwrap();
    let url = format!("https://127.0.0.1:{}/repo.git", server.port);
    let listed = connector("", env(home.path()))
        .connect(&url, false)
        .and_then(|mut c| {
            list_remote_refs(&mut *c.transport, None, &LsRefsOptions::default()).map(drop)
        });
    assert!(listed.is_err());
    server.assert_hybrid_first();
}
