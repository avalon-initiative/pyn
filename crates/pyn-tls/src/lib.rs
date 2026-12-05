//! Shared outbound TLS rules: which hosts count as this machine, and telling a TLS version refusal apart.

use std::error::Error;
use std::io;
use std::net::IpAddr;

use rustls::{AlertDescription, Error as TlsError};

/// Whether `host` (a name or address, IPv6 bracketed or not) is this machine, where TLS is not required.
pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// Whether the handshake behind `error` failed because the peer would not speak an allowed TLS version.
pub fn version_refused(error: &(dyn Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(e) = current {
        if let Some(tls) = e.downcast_ref::<TlsError>() {
            return matches!(
                tls,
                TlsError::AlertReceived(AlertDescription::ProtocolVersion)
                    | TlsError::PeerIncompatible(_)
            );
        }
        // An io::Error's source() skips the error it wraps.
        current = match e.downcast_ref::<io::Error>().and_then(io::Error::get_ref) {
            Some(inner) => Some(inner),
            None => e.source(),
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_names_and_addresses_are_this_machine() {
        for host in [
            "localhost",
            "LocalHost.",
            "127.0.0.1",
            "127.3.2.1",
            "::1",
            "[::1]",
            "[::ffff:127.0.0.1]",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "rustfs",
            "localhost.example.com",
            "127.0.0.1.example.com",
            "10.0.0.5",
            "0.0.0.0",
            "[fd00::1]",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn only_a_version_refusal_counts() {
        let refused = TlsError::AlertReceived(AlertDescription::ProtocolVersion);
        let wrapped = io::Error::other(io::Error::other(refused));
        assert!(version_refused(&wrapped));
        let other = io::Error::other(TlsError::AlertReceived(AlertDescription::UnknownCA));
        assert!(!version_refused(&other));
        assert!(!version_refused(&io::Error::other("refused")));
    }
}
