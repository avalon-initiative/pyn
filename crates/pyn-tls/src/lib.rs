//! Telling a TLS version refusal apart from other connection failures, so errors can name the way to allow TLS 1.2.

use std::error::Error;
use std::io;

use rustls::{AlertDescription, Error as TlsError};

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
    fn only_a_version_refusal_counts() {
        let refused = TlsError::AlertReceived(AlertDescription::ProtocolVersion);
        let wrapped = io::Error::other(io::Error::other(refused));
        assert!(version_refused(&wrapped));
        let other = io::Error::other(TlsError::AlertReceived(AlertDescription::UnknownCA));
        assert!(!version_refused(&other));
        assert!(!version_refused(&io::Error::other("refused")));
    }
}
