//! Second factors (decision #1097): authenticator-app factors, single-use recovery codes, the delay that grows with
//! failed attempts, and the fresh-check window that gates sensitive actions.

use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};

use crate::access_service::AccessStore;
use crate::error::{PynError, Result};
use crate::schemes::{SealScheme, TotpAlgorithm};
use crate::types::UserId;
use crate::webhook::NewSecret;
use crate::webhook_secret::SecretKey;

/// An account holds at most this many confirmed factors.
pub const MAX_FACTORS: usize = 5;
pub const RECOVERY_CODE_COUNT: usize = 10;
/// How long a passed second factor keeps sensitive actions open on the credential that passed it.
pub const FRESH_MINUTES: i64 = 15;
pub const MAX_LABEL: usize = 64;

/// Attempts at a code allowed before the delay starts, the first delay and its ceiling, and the quiet time after which
/// the count starts over.
pub const FREE_ATTEMPTS: u32 = 5;
const BASE_DELAY_SECS: i64 = 30;
const MAX_DELAY_SECS: i64 = 3600;
const QUIET_RESET_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorKind {
    Totp,
}

/// A way to pass a password sign-in's second step, as `second_factor_required` lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondFactorMethod {
    Totp,
    Passkey,
    Recovery,
}

impl FactorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Totp => "totp",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        (text == "totp").then_some(Self::Totp)
    }
}

/// A registered second factor. A factor stays pending (`confirmed_at` unset) until its first code is proved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactorRecord {
    pub id: String,
    pub user: UserId,
    pub kind: FactorKind,
    pub label: String,
    /// The seed, sealed under the server key; rows from earlier releases may be unencrypted.
    pub secret: Vec<u8>,
    pub encrypted: bool,
    pub key_id: Option<String>,
    /// How the seed was encrypted; unset for a plaintext row.
    pub seal_scheme: Option<SealScheme>,
    pub algorithm: TotpAlgorithm,
    pub created_at: DateTime<Utc>,
    pub confirmed_at: Option<DateTime<Utc>>,
    /// The latest time step accepted, so a code cannot be replayed.
    pub last_step: Option<i64>,
}

/// An account holds at most this many passkeys and security keys.
pub const MAX_PASSKEYS: usize = 10;
/// How long a passkey ceremony's challenge stays valid.
pub const CHALLENGE_MINUTES: i64 = 5;

/// A registered passkey or security key. It is a second factor and, with user verification, a sign-in on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyRecord {
    pub id: String,
    pub user: UserId,
    pub name: String,
    pub credential_id: Vec<u8>,
    /// The COSE_Key as the authenticator encoded it.
    pub public_key: Vec<u8>,
    /// The `user.id` handed to the authenticator, the same for every passkey of an account.
    pub user_handle: Vec<u8>,
    pub sign_count: u32,
    pub transports: Vec<String>,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

/// What a stored challenge was issued for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengePurpose {
    Register,
    SignIn,
    Verify,
}

impl ChallengePurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::SignIn => "sign_in",
            Self::Verify => "verify",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "register" => Some(Self::Register),
            "sign_in" => Some(Self::SignIn),
            "verify" => Some(Self::Verify),
            _ => None,
        }
    }
}

/// A challenge the server issued and has not yet seen answered. `user` is unset for a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChallengeRecord {
    pub id: String,
    pub user: Option<UserId>,
    pub purpose: ChallengePurpose,
    pub challenge: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

/// The longest grace period an administrator or organization owner may set.
pub const MAX_GRACE_DAYS: u32 = 90;
/// The grace period when none is given.
pub const DEFAULT_GRACE_DAYS: u32 = 7;

/// A requirement that accounts hold a second factor, with the time it was set and the grace period after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TwoFactorPolicy {
    pub since: DateTime<Utc>,
    pub grace_days: u32,
}

impl TwoFactorPolicy {
    /// When an account without a factor is shut out: the grace period runs from the later of the policy and the account.
    pub fn deadline(&self, account_created: DateTime<Utc>) -> DateTime<Utc> {
        self.since.max(account_created) + Duration::days(i64::from(self.grace_days))
    }
}

pub fn validate_grace_days(days: Option<u32>) -> Result<u32> {
    match days.unwrap_or(DEFAULT_GRACE_DAYS) {
        d if d <= MAX_GRACE_DAYS => Ok(d),
        _ => Err(PynError::InvalidRequest(format!(
            "the grace period is at most {MAX_GRACE_DAYS} days"
        ))),
    }
}

/// What requires an account to hold a second factor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequiredBy {
    Server,
    Org(UserId),
}

/// A requirement that applies to an account and the deadline for meeting it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub by: RequiredBy,
    pub deadline: DateTime<Utc>,
}

impl Requirement {
    /// Whether the account may no longer do anything but enrol.
    pub fn enforced(&self, now: DateTime<Utc>) -> bool {
        now >= self.deadline
    }
}

/// A message for an account that its web app shows until dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRecord {
    pub id: String,
    pub user: UserId,
    pub kind: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

/// A provider identity was linked to the account.
pub const NOTICE_IDENTITY_LINKED: &str = "identity_linked";
/// An administrator reset the account's second factors.
pub const NOTICE_TWO_FACTOR_RESET: &str = "two_factor_reset";
/// A passkey reported a signature counter that did not increase, so it may have been cloned.
pub const NOTICE_PASSKEY_CLONE_SUSPECTED: &str = "passkey_clone_suspected";

/// Every session and sign-in on the server was ended.
pub const NOTICE_SESSIONS_REVOKED: &str = "sessions_revoked";

/// The outcome of removing a factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorRemoval {
    NotFound,
    /// No confirmed factor remains: the recovery codes and the delay state went with it.
    Removed {
        second_factor_left: bool,
    },
}

/// The failed-attempt state of an account's factor checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttemptState {
    pub attempts: u32,
    pub locked_until: Option<DateTime<Utc>>,
    pub last_at: Option<DateTime<Utc>>,
}

/// Counts an attempt before it is checked. Refused (with the end of the delay) while a delay runs; otherwise the attempt
/// is allowed, and from the fifth on the next one waits 30 seconds, doubling up to an hour. A success clears the state.
pub fn count_attempt(
    mut state: AttemptState,
    now: DateTime<Utc>,
) -> (AttemptState, std::result::Result<(), DateTime<Utc>>) {
    if let Some(until) = state.locked_until.filter(|until| *until > now) {
        return (state, Err(until));
    }
    if state
        .last_at
        .is_some_and(|last| now - last > Duration::hours(QUIET_RESET_HOURS))
    {
        state = AttemptState::default();
    }
    state.attempts = state.attempts.saturating_add(1);
    state.last_at = Some(now);
    state.locked_until = (state.attempts >= FREE_ATTEMPTS).then(|| {
        let doublings = (state.attempts - FREE_ATTEMPTS).min(16);
        let secs = (BASE_DELAY_SECS << doublings).min(MAX_DELAY_SECS);
        now + Duration::seconds(secs)
    });
    (state, Ok(()))
}

pub fn too_many(until: DateTime<Utc>, now: DateTime<Utc>) -> PynError {
    PynError::TooManyAttempts {
        retry_after_secs: (until - now).num_seconds().max(1),
    }
}

/// 140 bits of lowercase base32, so an unsalted digest cannot be searched offline.
const CODE_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const CODE_LEN: usize = 28;
const CODE_GROUP: usize = 4;
/// Codes of this length from earlier releases stay valid until used or replaced.
const OLD_CODE_LEN: usize = 10;

pub fn generate_recovery_codes() -> Result<Vec<String>> {
    (0..RECOVERY_CODE_COUNT)
        .map(|_| {
            let mut raw = [0u8; CODE_LEN];
            getrandom::fill(&mut raw)
                .map_err(|e| PynError::Storage(format!("random source: {e}")))?;
            let mut code = String::new();
            for (i, b) in raw.iter().enumerate() {
                if i > 0 && i % CODE_GROUP == 0 {
                    code.push('-');
                }
                code.extend(
                    CODE_ALPHABET
                        .get(usize::from(b & 31))
                        .map(|&c| char::from(c)),
                );
            }
            Ok(code)
        })
        .collect()
}

/// A typed recovery code in its stored form: lowercase, without the dash or spaces.
pub fn normalize_recovery_code(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether `text` has the shape of a recovery code rather than an authenticator code.
pub fn looks_like_recovery_code(text: &str) -> bool {
    let code = normalize_recovery_code(text);
    matches!(code.len(), CODE_LEN | OLD_CODE_LEN) && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The hash a recovery code is stored under.
pub fn hash_recovery_code(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"pyn-recovery-code-v1:");
    hasher.update(normalize_recovery_code(text).as_bytes());
    hex::encode(hasher.finalize())
}

pub fn validate_label(label: &str) -> Result<String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL || label.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "a factor name is 1 to {MAX_LABEL} characters"
        )));
    }
    Ok(label.to_string())
}

const SEED_AAD: &[u8] = b"pyn-totp-seed-v1";

/// A seed as the store keeps it: encrypted under the server key, so a database leak alone is not a seed leak.
pub fn seal_seed(key: &SecretKey, seed: &[u8]) -> Result<NewSecret> {
    key.seal_under(seed, SEED_AAD)
}

/// The seed of a stored factor. Fails when it is encrypted and `key` is missing or is not the one that sealed it.
pub fn reveal_seed(key: Option<&SecretKey>, factor: &FactorRecord) -> Result<Vec<u8>> {
    if !factor.encrypted {
        return Ok(factor.secret.clone());
    }
    let key = key.ok_or_else(|| {
        PynError::Storage("a two-factor seed is encrypted but no PYN_SECRET_KEY is set".into())
    })?;
    if factor.key_id.as_deref() != Some(key.key_id()) {
        return Err(PynError::Storage(
            "a two-factor seed was encrypted under a different PYN_SECRET_KEY".into(),
        ));
    }
    let SealScheme::Aes256GcmV1 = factor.seal_scheme.unwrap_or(SealScheme::CURRENT);
    key.open_bytes(&factor.secret, SEED_AAD)
}

/// Re-encrypts every stored seed from `current` (plaintext rows included) to `new` in one atomic store step. Fails,
/// changing nothing, when `current` cannot open every row. Returns how many were rewritten.
pub async fn rotate_seed_key(
    store: &dyn AccessStore,
    current: Option<&SecretKey>,
    new: &SecretKey,
) -> Result<u64> {
    store
        .reseal_factor_seeds(&|row| seal_seed(new, &reveal_seed(current, row)?))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000 + secs, 0).unwrap()
    }

    #[test]
    fn the_delay_starts_at_the_fifth_attempt_and_doubles() {
        let mut state = AttemptState::default();
        let mut now = at(0);
        for n in 1..FREE_ATTEMPTS {
            let (next, allowed) = count_attempt(state, now);
            assert!(allowed.is_ok());
            assert_eq!(next.locked_until, None, "attempt {n}");
            state = next;
        }
        let (next, allowed) = count_attempt(state, now);
        assert!(allowed.is_ok(), "the fifth attempt is still checked");
        assert_eq!(next.locked_until, Some(now + Duration::seconds(30)));
        state = next;
        assert_eq!(
            count_attempt(state, now).1,
            Err(now + Duration::seconds(30))
        );
        now += Duration::seconds(30);
        let (next, allowed) = count_attempt(state, now);
        assert!(allowed.is_ok());
        assert_eq!(next.locked_until, Some(now + Duration::seconds(60)));
        state = next;
        for _ in 0..20 {
            now = state.locked_until.unwrap();
            state = count_attempt(state, now).0;
        }
        assert_eq!(
            state.locked_until,
            Some(now + Duration::seconds(MAX_DELAY_SECS))
        );
    }

    #[test]
    fn a_refused_attempt_changes_nothing() {
        let state = AttemptState {
            attempts: 6,
            locked_until: Some(at(100)),
            last_at: Some(at(0)),
        };
        let (after, refused) = count_attempt(state, at(50));
        assert_eq!(after, state);
        assert_eq!(refused, Err(at(100)));
    }

    #[test]
    fn a_long_quiet_spell_starts_the_count_over() {
        let state = AttemptState {
            attempts: 9,
            locked_until: Some(at(10)),
            last_at: Some(at(0)),
        };
        let (after, allowed) = count_attempt(state, at(25 * 3600));
        assert!(allowed.is_ok());
        assert_eq!((after.attempts, after.locked_until), (1, None));
    }

    #[test]
    fn recovery_codes_are_distinct_and_hash_by_their_normal_form() {
        let codes = generate_recovery_codes().unwrap();
        assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
        let unique: std::collections::BTreeSet<_> = codes.iter().collect();
        assert_eq!(unique.len(), RECOVERY_CODE_COUNT);
        for code in &codes {
            let groups: Vec<_> = code.split('-').collect();
            assert_eq!(groups.len(), 7);
            assert!(groups.iter().all(|g| g.len() == 4));
            assert!(
                normalize_recovery_code(code)
                    .bytes()
                    .all(|b| CODE_ALPHABET.contains(&b))
            );
            assert!(looks_like_recovery_code(code));
            assert_eq!(
                hash_recovery_code(code),
                hash_recovery_code(&code.to_uppercase())
            );
            assert_eq!(
                hash_recovery_code(code),
                hash_recovery_code(&code.replace('-', " "))
            );
        }
        assert_ne!(hash_recovery_code(&codes[0]), hash_recovery_code(&codes[1]));
    }

    #[test]
    fn a_code_from_an_earlier_release_keeps_its_shape_and_digest() {
        assert!(looks_like_recovery_code("abcde-23456"));
        assert_eq!(
            hash_recovery_code("ABCDE 23456"),
            hex::encode(Sha256::digest(b"pyn-recovery-code-v1:abcde23456"))
        );
        assert!(!looks_like_recovery_code("abcd-efgh-ijkl"));
    }

    #[test]
    fn an_authenticator_code_does_not_look_like_a_recovery_code() {
        assert!(!looks_like_recovery_code("123456"));
        assert!(!looks_like_recovery_code("12345678"));
    }

    #[test]
    fn labels_are_trimmed_and_bounded() {
        assert_eq!(validate_label("  phone ").unwrap(), "phone");
        assert!(validate_label("   ").is_err());
        assert!(validate_label(&"x".repeat(MAX_LABEL + 1)).is_err());
        assert!(validate_label("a\nb").is_err());
    }

    fn factor(sealed: NewSecret) -> FactorRecord {
        let seal_scheme = sealed.scheme();
        let (secret, encrypted, key_id) = sealed.into_parts();
        FactorRecord {
            id: "f".into(),
            user: UserId::new("alice"),
            kind: FactorKind::Totp,
            label: "phone".into(),
            secret,
            encrypted,
            key_id,
            seal_scheme,
            algorithm: TotpAlgorithm::CURRENT,
            created_at: at(0),
            confirmed_at: None,
            last_step: None,
        }
    }

    #[test]
    fn a_sealed_seed_hides_the_seed_and_needs_its_own_key() {
        let key = SecretKey::from_hex(&"07".repeat(32)).unwrap();
        let other = SecretKey::from_hex(&"08".repeat(32)).unwrap();
        let seed = [0x5au8; 20];
        let row = factor(seal_seed(&key, &seed).unwrap());
        assert!(row.encrypted);
        assert!(!row.secret.windows(seed.len()).any(|w| w == seed));
        assert_eq!(reveal_seed(Some(&key), &row).unwrap(), seed);
        assert!(reveal_seed(Some(&other), &row).is_err());
        assert!(reveal_seed(None, &row).is_err());
        let mut flipped = row.clone();
        *flipped.secret.last_mut().unwrap() ^= 1;
        assert!(reveal_seed(Some(&key), &flipped).is_err());
    }

    #[test]
    fn an_unencrypted_seed_from_an_earlier_release_needs_no_key() {
        let row = factor(NewSecret::plaintext(vec![1, 2, 3]));
        assert!(!row.encrypted);
        assert_eq!(reveal_seed(None, &row).unwrap(), [1, 2, 3]);
    }
}
