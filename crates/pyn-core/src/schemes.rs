//! Names of the algorithms behind stored secrets and credential digests (decision #1987). A value is read under the
//! scheme recorded beside it; a name not listed here is refused, never guessed at.

use crate::error::{PynError, Result};

fn unknown(what: &str, name: &str) -> PynError {
    PynError::Storage(format!("unknown {what} {name:?}"))
}

/// How a sealed blob (webhook secret, two-factor seed) is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealScheme {
    /// AES-256-GCM with a random 12-byte nonce in front of the ciphertext and a per-kind AAD.
    Aes256GcmV1,
}

impl SealScheme {
    pub const CURRENT: Self = Self::Aes256GcmV1;

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aes256GcmV1 => "aes-256-gcm-v1",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "aes-256-gcm-v1" => Ok(Self::Aes256GcmV1),
            _ => Err(unknown("encryption scheme", name)),
        }
    }
}

/// The HMAC hash of a two-factor authenticator code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TotpAlgorithm {
    Sha1,
}

impl TotpAlgorithm {
    pub const CURRENT: Self = Self::Sha1;

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA1",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "SHA1" => Ok(Self::Sha1),
            _ => Err(unknown("TOTP algorithm", name)),
        }
    }
}

/// How a credential's digest is computed from what the holder presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashScheme {
    /// Lowercase hex of SHA-256 over the secret (tokens, session cookies, email tokens).
    Sha256,
    /// Lowercase hex of SHA-256 over `pyn-recovery-code-v1:` and the normalised recovery code.
    RecoverySha256V1,
}

impl HashScheme {
    pub const CURRENT: Self = Self::Sha256;
    pub const CURRENT_RECOVERY: Self = Self::RecoverySha256V1;

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::RecoverySha256V1 => "recovery-sha256-v1",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "sha256" => Ok(Self::Sha256),
            "recovery-sha256-v1" => Ok(Self::RecoverySha256V1),
            _ => Err(unknown("hash scheme", name)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_unknown_ones_are_refused() {
        assert_eq!(
            SealScheme::parse(SealScheme::CURRENT.as_str()).unwrap(),
            SealScheme::CURRENT
        );
        assert_eq!(
            TotpAlgorithm::parse(TotpAlgorithm::CURRENT.as_str()).unwrap(),
            TotpAlgorithm::CURRENT
        );
        for s in [HashScheme::Sha256, HashScheme::RecoverySha256V1] {
            assert_eq!(HashScheme::parse(s.as_str()).unwrap(), s);
        }
        assert!(SealScheme::parse("chacha20").is_err());
        assert!(TotpAlgorithm::parse("SHA256").is_err());
        assert!(HashScheme::parse("sha3").is_err());
        assert!(HashScheme::parse("").is_err());
    }
}
