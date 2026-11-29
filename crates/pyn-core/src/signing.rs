//! Commit signatures: whether a commit's SSH signature (git's `gpg.format=ssh`) verifies against a key an account
//! registered, and belongs to the account whose verified address is the committer email.

use pyn_object::{Algorithm, signed_payload};
use ssh_key::{HashAlg, PublicKey, SshSig};

use crate::types::{Commit, UserId};

/// The namespace git signs commits in.
pub const GIT_NAMESPACE: &str = "git";

const SSH_ARMOR: &str = "-----BEGIN SSH SIGNATURE-----";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verification {
    Unsigned,
    /// Signed by a key `signer` registered, and the committer email is one of `signer`'s verified addresses.
    Verified {
        signer: UserId,
        fingerprint: String,
    },
    /// Signed, but not verified; `fingerprint` is the signing key's when the signature names one.
    Unverified {
        reason: UnverifiedReason,
        fingerprint: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnverifiedReason {
    /// Not an SSH signature (OpenPGP, X.509), or not under the repository's signature header.
    UnsupportedFormat,
    /// Malformed, outside the `git` namespace, or not a signature of this commit's bytes.
    BadSignature,
    /// The signing key is not registered to any account.
    UnknownKey,
    /// The key's account does not hold the committer email as a verified address.
    EmailMismatch,
}

/// The signature check that needs no store: the signing key's fingerprint when the signature is good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureCheck {
    Unsigned,
    Good { fingerprint: String },
    Failed(Verification),
}

/// Checks `commit.raw`'s signature over its payload, with the key the signature itself names.
pub fn check_signature(commit: &Commit) -> SignatureCheck {
    let failed = |reason, fingerprint| {
        SignatureCheck::Failed(Verification::Unverified {
            reason,
            fingerprint,
        })
    };
    let Some((payload, armored)) = signed_payload(commit.id.algorithm(), &commit.raw) else {
        return match commit.signature {
            Some(_) => failed(UnverifiedReason::UnsupportedFormat, None),
            None => SignatureCheck::Unsigned,
        };
    };
    if !armored.trim_ascii_start().starts_with(SSH_ARMOR.as_bytes()) {
        return failed(UnverifiedReason::UnsupportedFormat, None);
    }
    let Ok(sig) = SshSig::from_pem(&armored) else {
        return failed(UnverifiedReason::BadSignature, None);
    };
    let key = PublicKey::new(sig.public_key().clone(), "");
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    match key.verify(GIT_NAMESPACE, &payload, &sig) {
        Ok(()) => SignatureCheck::Good { fingerprint },
        Err(_) => failed(UnverifiedReason::BadSignature, Some(fingerprint)),
    }
}

/// The repository's object hash, which picks the header git verifies (`gpgsig` or `gpgsig-sha256`).
pub fn signature_header(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::Sha1 => "gpgsig",
        _ => "gpgsig-sha256",
    }
}
