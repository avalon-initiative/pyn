use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use aes_gcm::aead::consts::U12;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::{Digest, Sha256};

use crate::access_service::AccessStore;
use crate::error::{PynError, Result};
use crate::schemes::SealScheme;
use crate::two_factor::{reveal_seed, seal_seed};
use crate::webhook::{NewSecret, WebhookSecret, WebhookStore};

/// Prefix of a generated signing secret, so a leaked one is recognisable.
pub const SECRET_PREFIX: &str = "whsec_";

const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;
const AAD: &[u8] = b"pyn-webhook-secret-v1";

fn nonce_of(bytes: &[u8; NONCE_BYTES]) -> Nonce<U12> {
    Nonce::<U12>::from(*bytes)
}

/// A fresh signing secret: `whsec_` and 64 hex characters (32 random bytes). The text is the HMAC key.
pub fn generate_secret() -> Result<String> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| PynError::Storage(format!("random source: {e}")))?;
    Ok(format!("{SECRET_PREFIX}{}", hex::encode(raw)))
}

/// The server key (`PYN_SECRET_KEY`) that encrypts signing secrets at rest with AES-256-GCM.
#[derive(Clone)]
pub struct SecretKey {
    cipher: Aes256Gcm,
    key_id: String,
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretKey")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl SecretKey {
    /// Parses 32 bytes written as 64 hex characters.
    pub fn from_hex(text: &str) -> Result<Self> {
        let invalid = || {
            PynError::InvalidRequest(format!(
                "the secret key must be {KEY_BYTES} bytes written as {} hex characters",
                KEY_BYTES * 2
            ))
        };
        let bytes = hex::decode(text.trim()).map_err(|_| invalid())?;
        if bytes.len() != KEY_BYTES {
            return Err(invalid());
        }
        let cipher = Aes256Gcm::new_from_slice(&bytes).map_err(|_| invalid())?;
        let digest = Sha256::digest(&bytes);
        Ok(Self {
            cipher,
            key_id: hex::encode(digest.iter().take(4).copied().collect::<Vec<u8>>()),
        })
    }

    /// Identifies the key without revealing it; stored beside each secret it encrypts.
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// The secret as the store keeps it: encrypted under this key.
    pub fn seal(&self, secret: &str) -> Result<NewSecret> {
        self.seal_under(secret.as_bytes(), AAD)
    }

    pub(crate) fn seal_under(&self, data: &[u8], aad: &[u8]) -> Result<NewSecret> {
        Ok(NewSecret::sealed(
            self.seal_bytes(data, aad)?,
            self.key_id.clone(),
        ))
    }

    /// Encrypts `data` bound to `aad`, so a sealed value cannot be moved to another kind of secret.
    pub(crate) fn seal_bytes(&self, data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_BYTES];
        getrandom::fill(&mut nonce)
            .map_err(|e| PynError::Storage(format!("random source: {e}")))?;
        let ciphertext = self
            .cipher
            .encrypt(&nonce_of(&nonce), Payload { msg: data, aad })
            .map_err(|_| PynError::Storage("could not encrypt a secret".into()))?;
        let mut stored = nonce.to_vec();
        stored.extend_from_slice(&ciphertext);
        Ok(stored)
    }

    pub(crate) fn open_bytes(&self, stored: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let Some((nonce, ciphertext)) = stored
            .split_first_chunk::<NONCE_BYTES>()
            .filter(|(_, c)| !c.is_empty())
        else {
            return Err(PynError::Storage("a stored secret is truncated".into()));
        };
        self.cipher
            .decrypt(
                &nonce_of(nonce),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| PynError::Storage("a stored secret could not be decrypted".into()))
    }
}

/// The HMAC key bytes of a stored secret, decrypting it when it was stored encrypted. Fails when no key is set,
/// when `key` is not the one that encrypted it, or when the data was altered.
pub fn reveal_secret(key: Option<&SecretKey>, stored: &WebhookSecret) -> Result<Vec<u8>> {
    if !stored.encrypted {
        return Ok(stored.secret.clone());
    }
    let key = key.ok_or_else(|| {
        PynError::Storage("a webhook secret is encrypted but no PYN_SECRET_KEY is set".into())
    })?;
    if stored.key_id.as_deref() != Some(key.key_id()) {
        return Err(PynError::Storage(
            "a webhook secret was encrypted under a different PYN_SECRET_KEY".into(),
        ));
    }
    let SealScheme::Aes256GcmV1 = stored.seal_scheme.unwrap_or(SealScheme::CURRENT);
    let Some((nonce, ciphertext)) = stored
        .secret
        .split_first_chunk::<NONCE_BYTES>()
        .filter(|(_, c)| !c.is_empty())
    else {
        return Err(PynError::Storage("a webhook secret is truncated".into()));
    };
    key.cipher
        .decrypt(
            &nonce_of(nonce),
            Payload {
                msg: ciphertext,
                aad: AAD,
            },
        )
        .map_err(|_| PynError::Storage("a webhook secret could not be decrypted".into()))
}

/// Re-encrypts every stored secret from `current` (plaintext rows included) to `new` in one atomic store step.
/// Fails, changing nothing, when `current` cannot decrypt every row. Returns how many were rewritten.
pub async fn rotate_secret_key(
    store: &dyn WebhookStore,
    current: Option<&SecretKey>,
    new: &SecretKey,
) -> Result<u64> {
    refuse_same_key(current, new)?;
    store
        .reseal_secrets(&|row| reseal_secret(current, new, row))
        .await
}

/// Rows still stored unencrypted, or the number of them just encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaintextSecrets {
    pub seeds: u64,
    pub secrets: u64,
}

/// Encrypts every unencrypted two-factor seed and webhook secret under `key`, all or nothing. Rows already
/// encrypted, under any key, are left alone, so copies of the server may run it at once.
pub async fn encrypt_plaintext_secrets(
    store: &dyn AccessStore,
    key: &SecretKey,
) -> Result<PlaintextSecrets> {
    let (seeds, secrets) = store
        .seal_plaintext(&|row| seal_seed(key, &row.secret), &|row| {
            key.seal_under(&row.secret, AAD)
        })
        .await?;
    Ok(PlaintextSecrets { seeds, secrets })
}

pub async fn count_plaintext_secrets(store: &dyn AccessStore) -> Result<PlaintextSecrets> {
    let (seeds, secrets) = store.count_plaintext().await?;
    Ok(PlaintextSecrets { seeds, secrets })
}

/// What `rotate_keys` rewrote; `unreadable_retired` webhook secrets stayed under whatever key sealed them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyRotation {
    pub seeds: u64,
    pub secrets: u64,
    pub unreadable_retired: u64,
}

/// Moves two-factor seeds and webhook secrets from `current` to `new` in one atomic store step. Any seed or active
/// secret `current` cannot open fails it, changing nothing; a retired secret it cannot open is skipped.
pub async fn rotate_keys(
    store: &dyn AccessStore,
    current: Option<&SecretKey>,
    new: &SecretKey,
) -> Result<KeyRotation> {
    refuse_same_key(current, new)?;
    let skipped = AtomicU64::new(0);
    let (seeds, secrets) = store
        .reseal_all(
            &|row| seal_seed(new, &reveal_seed(current, row)?),
            &|row| match reseal_secret(current, new, row) {
                Ok(sealed) => Ok(Some(sealed)),
                Err(_) if row.retired_at.is_some() => {
                    skipped.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                }
                Err(e) => Err(e),
            },
        )
        .await?;
    Ok(KeyRotation {
        seeds,
        secrets,
        unreadable_retired: skipped.into_inner(),
    })
}

fn refuse_same_key(current: Option<&SecretKey>, new: &SecretKey) -> Result<()> {
    if current.is_some_and(|c| c.key_id() == new.key_id()) {
        return Err(PynError::InvalidRequest(
            "the new secret key is the current one".into(),
        ));
    }
    Ok(())
}

fn reseal_secret(
    current: Option<&SecretKey>,
    new: &SecretKey,
    row: &WebhookSecret,
) -> Result<NewSecret> {
    let plain = reveal_secret(current, row)?;
    let text = String::from_utf8(plain)
        .map_err(|_| PynError::Storage("a webhook secret is not text".into()))?;
    new.seal(&text)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn row(new: NewSecret) -> WebhookSecret {
        let seal_scheme = new.scheme();
        let (secret, encrypted, key_id) = new.into_parts();
        WebhookSecret {
            id: 1,
            subscription_id: 1,
            secret,
            encrypted,
            key_id,
            seal_scheme,
            created_at: Utc::now(),
            retired_at: None,
        }
    }

    #[test]
    fn a_generated_secret_has_the_prefix_and_32_random_bytes() {
        let a = generate_secret().unwrap();
        assert!(a.starts_with(SECRET_PREFIX));
        assert_eq!(hex::decode(&a[SECRET_PREFIX.len()..]).unwrap().len(), 32);
        assert_ne!(a, generate_secret().unwrap());
    }

    #[test]
    fn an_encrypted_secret_round_trips_and_hides_the_plaintext() {
        let key = SecretKey::from_hex(KEY).unwrap();
        let sealed = key.seal("whsec_abc").unwrap();
        assert!(sealed.encrypted());
        assert!(!sealed.secret().windows(9).any(|w| w == b"whsec_abc"));
        assert_eq!(
            reveal_secret(Some(&key), &row(sealed)).unwrap(),
            b"whsec_abc"
        );
    }

    #[test]
    fn a_plaintext_secret_needs_no_key() {
        let plain = row(NewSecret::plaintext(b"whsec_abc".to_vec()));
        assert!(!plain.encrypted);
        assert_eq!(reveal_secret(None, &plain).unwrap(), b"whsec_abc");
    }

    #[test]
    fn the_wrong_key_none_or_tampering_fail() {
        let key = SecretKey::from_hex(KEY).unwrap();
        let other = SecretKey::from_hex(&"11".repeat(32)).unwrap();
        let stored = row(key.seal("whsec_abc").unwrap());
        assert!(reveal_secret(Some(&other), &stored).is_err());
        assert!(reveal_secret(None, &stored).is_err());
        let mut flipped = stored.clone();
        *flipped.secret.last_mut().unwrap() ^= 1;
        assert!(reveal_secret(Some(&key), &flipped).is_err());
    }

    #[test]
    fn a_bad_key_is_refused() {
        for bad in ["", "zz", &"00".repeat(31), &"00".repeat(33)] {
            assert!(SecretKey::from_hex(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn debug_shows_no_key_material() {
        let key = SecretKey::from_hex(KEY).unwrap();
        assert!(!format!("{key:?}").contains("0102"));
    }
}
