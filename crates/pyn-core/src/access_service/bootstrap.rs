//! Declarative bootstrap: the first administrator, the setup choices and service credentials applied from
//! configuration at start. Idempotent and safe with several server copies.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::access::service_credential;

/// The audit actor and `created_by` of everything the bootstrap file creates.
pub const BOOTSTRAP_ACTOR: &str = "@bootstrap";

const MIN_DISTINCT_SECRET_NIBBLES: usize = 10;
const MAX_REPEAT_PERIOD: usize = 16;

/// A secret that never appears in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct Sensitive(String);

impl Sensitive {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Sensitive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Reads the initial password when it is needed; the error names the field and never a value.
pub type PasswordSource = Arc<dyn Fn() -> std::result::Result<Sensitive, String> + Send + Sync>;

/// The first administrator. The password is resolved only while the server is not set up.
#[derive(Clone)]
pub struct BootstrapAdministrator {
    pub username: String,
    pub email: Option<String>,
    pub password: PasswordSource,
}

impl BootstrapAdministrator {
    pub fn with_password(
        username: impl Into<String>,
        email: Option<String>,
        password: Sensitive,
    ) -> Self {
        Self {
            username: username.into(),
            email,
            password: Arc::new(move || Ok(password.clone())),
        }
    }
}

impl std::fmt::Debug for BootstrapAdministrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BootstrapAdministrator")
            .field("username", &self.username)
            .field("email", &self.email)
            .field("password", &"[redacted]")
            .finish()
    }
}

/// The setup choices as written; unset ones take the configured defaults, and they are parsed only at setup.
#[derive(Debug, Clone, Default)]
pub struct BootstrapServer {
    pub name: Option<String>,
    pub public_url: Option<String>,
    /// `open`, `invite` or `closed`.
    pub registration: Option<String>,
    /// `private` or `public`.
    pub access: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BootstrapCredential {
    pub name: String,
    /// The full credential string, `pyns_<12 hex>_<64 hex>`, as clients present it.
    pub secret: Sensitive,
    pub scopes: BTreeSet<ServiceScope>,
    pub expires_at: Option<DateTime<Utc>>,
    pub allowed_sources: Vec<String>,
    pub rate_limit_per_minute: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Bootstrap {
    pub administrator: Option<BootstrapAdministrator>,
    pub server: BootstrapServer,
    pub credentials: Vec<BootstrapCredential>,
}

/// What a bootstrap run did; names only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BootstrapReport {
    /// The administrator created by this run; none when the server was already set up.
    pub administrator: Option<UserId>,
    pub created: Vec<String>,
    /// Existing, with the same secret and the same settings.
    pub present: Vec<String>,
    /// Existing with the same secret but other settings than the file: the stored ones stay.
    pub differing: Vec<(String, Vec<&'static str>)>,
    /// Existing with the same secret and revoked: it stays revoked.
    pub revoked: Vec<String>,
}

enum Applied {
    Created,
    Present(Vec<&'static str>),
    Revoked,
}

fn invalid(message: String) -> PynError {
    PynError::InvalidRequest(message)
}

/// Rejects obviously degenerate secrets: few distinct hex digits or a short repeating pattern. Not a measure of
/// entropy; a value from a random source always passes.
fn looks_random(secret: &str) -> bool {
    let hex = secret.to_ascii_lowercase();
    let distinct = hex.bytes().collect::<BTreeSet<_>>().len();
    let bytes = hex.as_bytes();
    let periodic = (1..=MAX_REPEAT_PERIOD)
        .any(|p| bytes.len() > p && bytes.iter().zip(bytes.iter().skip(p)).all(|(a, b)| a == b));
    distinct >= MIN_DISTINCT_SECRET_NIBBLES && !periodic
}

impl BootstrapCredential {
    /// The id and secret hash the secret stands for, after the format and degeneracy checks.
    fn identity(&self) -> Result<(TokenId, String)> {
        let name = &self.name;
        let (id, secret) = service_credential::parse(self.secret.expose()).ok_or_else(|| {
            invalid(format!(
                "service credential {name}: the secret must be a credential string, pyns_ then 12 hex characters, _, then 64 hex characters"
            ))
        })?;
        if !looks_random(secret) {
            return Err(invalid(format!(
                "service credential {name}: the secret looks degenerate (too few distinct digits or a short repeating pattern); generate it from a random source"
            )));
        }
        Ok((id, token::hash_secret(secret)))
    }

    fn validate(&self) -> Result<()> {
        service_credential::validate_name(&self.name)?;
        let name = &self.name;
        self.identity()?;
        if self.scopes.is_empty() {
            return Err(invalid(format!(
                "service credential {name}: at least one scope is needed"
            )));
        }
        if self
            .rate_limit_per_minute
            .is_some_and(|n| n == 0 || i32::try_from(n).is_err())
        {
            return Err(invalid(format!(
                "service credential {name}: rate_limit_per_minute must be a positive number"
            )));
        }
        if self.allowed_sources.len() > MAX_SERVICE_SOURCES {
            return Err(invalid(format!(
                "service credential {name}: at most {MAX_SERVICE_SOURCES} allowed sources"
            )));
        }
        source_range::parse_all(&self.allowed_sources)
            .map_err(|e| invalid(format!("service credential {name}: {e}")))?;
        Ok(())
    }
}

impl Bootstrap {
    pub fn is_empty(&self) -> bool {
        self.administrator.is_none() && self.credentials.is_empty()
    }

    /// What every start checks: the credentials and the file's structure. The administrator and `[server]` are not
    /// checked here, because a server that is already set up ignores them.
    pub fn validate(&self) -> Result<()> {
        let s = &self.server;
        if self.administrator.is_none()
            && (s.name.is_some()
                || s.public_url.is_some()
                || s.registration.is_some()
                || s.access.is_some())
        {
            return Err(invalid(
                "the [server] settings need an [administrator]: setup creates both".into(),
            ));
        }
        let mut names = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for credential in &self.credentials {
            credential.validate()?;
            if !names.insert(credential.name.as_str()) {
                return Err(invalid(format!(
                    "service credential {} is listed twice",
                    credential.name
                )));
            }
            let (id, _) = credential.identity()?;
            if !ids.insert(id) {
                return Err(invalid(format!(
                    "service credential {} reuses another entry's secret",
                    credential.name
                )));
            }
        }
        Ok(())
    }

    /// The administrator and `[server]` entries without their password: what `--check-config` can say without
    /// reading it. A set-up server never runs this.
    pub fn check_setup_entries(&self) -> Result<()> {
        self.setup_choices().map(|_| ())
    }

    fn setup_choices(&self) -> Result<(Option<RegistrationMode>, Option<AccessMode>)> {
        let Some(admin) = &self.administrator else {
            return Ok((None, None));
        };
        account::validate_username(&admin.username)?;
        admin
            .email
            .as_deref()
            .map(account::normalize_email)
            .transpose()?;
        setup::clean_server_name(self.server.name.as_deref())?;
        setup::clean_public_url(self.server.public_url.as_deref())?;
        let registration = self
            .server
            .registration
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(|e| invalid(format!("[server] registration: {e}")))?;
        let access = self
            .server
            .access
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(|e| invalid(format!("[server] access: {e}")))?;
        Ok((registration, access))
    }
}

impl AccessService {
    /// Applies `plan`: setup while the server is not set up, then each credential that does not exist yet.
    /// A credential present under another secret is an error and nothing after it is applied.
    pub async fn apply_bootstrap(&self, plan: &Bootstrap) -> Result<BootstrapReport> {
        plan.validate()?;
        let actor = UserId::new(BOOTSTRAP_ACTOR);
        let mut report = BootstrapReport::default();
        if plan.administrator.is_some() {
            report.administrator = self.bootstrap_setup(&actor, plan).await?;
        }
        for credential in &plan.credentials {
            match self.bootstrap_credential(&actor, credential).await? {
                Applied::Created => report.created.push(credential.name.clone()),
                Applied::Present(drift) if drift.is_empty() => {
                    report.present.push(credential.name.clone());
                }
                Applied::Present(drift) => report.differing.push((credential.name.clone(), drift)),
                Applied::Revoked => report.revoked.push(credential.name.clone()),
            }
        }
        Ok(report)
    }

    async fn bootstrap_setup(&self, actor: &UserId, plan: &Bootstrap) -> Result<Option<UserId>> {
        let Some(admin) = &plan.administrator else {
            return Ok(None);
        };
        if self.is_initialised().await? {
            return Ok(None);
        }
        let (registration, access_mode) = plan.setup_choices()?;
        let password = (admin.password)().map_err(invalid)?;
        let request = SetupRequest {
            token: "",
            username: &admin.username,
            password: password.expose(),
            email: admin.email.as_deref(),
            server_name: plan.server.name.as_deref(),
            public_url: plan.server.public_url.as_deref(),
            registration: registration.unwrap_or(self.config.registration),
            access_mode,
            client: None,
        };
        match self.create_first_administrator(&request, Some(actor)).await {
            Ok(user) => Ok(Some(user)),
            Err(PynError::AlreadyInitialised) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn bootstrap_credential(
        &self,
        actor: &UserId,
        entry: &BootstrapCredential,
    ) -> Result<Applied> {
        let (id, secret_hash) = entry.identity()?;
        if let Some(existing) = self
            .bootstrap_credential_present(entry, &id, &secret_hash)
            .await?
        {
            return Ok(Self::applied_to_existing(entry, &existing));
        }
        let now = self.clock.now();
        if entry.expires_at.is_some_and(|t| t <= now) {
            return Err(invalid(format!(
                "service credential {}: expires_at is in the past",
                entry.name
            )));
        }
        let record = ServiceCredentialRecord {
            id,
            name: entry.name.clone(),
            secret_hash: secret_hash.clone(),
            scopes: entry.scopes.clone(),
            created_by: actor.clone(),
            created_at: now,
            revoked_at: None,
            last_used_at: None,
            last_used_from: None,
            expires_at: entry.expires_at,
            allowed_sources: source_range::parse_all(&entry.allowed_sources)?,
            rate_limit_per_minute: entry.rate_limit_per_minute,
        };
        // A copy racing on the same id can fail on the primary key instead of the name; either way, look again.
        let inserted = self.store.create_service_credential(record.clone()).await;
        if !matches!(inserted, Ok(true)) {
            if let Some(existing) = self
                .bootstrap_credential_present(entry, &record.id, &secret_hash)
                .await?
            {
                return Ok(Self::applied_to_existing(entry, &existing));
            }
            inserted?;
            return Err(PynError::ServiceCredentialExists(entry.name.clone()));
        }
        let mut detail = format!(
            "service credential {} ({}) bootstrapped: scopes [{}]",
            record.name,
            record.id,
            join(record.scopes.iter())
        );
        if !record.allowed_sources.is_empty() {
            detail.push_str(&format!(", from [{}]", record.allowed_sources.join(", ")));
        }
        if let Some(n) = record.rate_limit_per_minute {
            detail.push_str(&format!(", {n} requests per minute"));
        }
        let mut detail = AuditDetail::from(detail);
        if let Some(t) = record.expires_at {
            detail = detail.time("expires_at", t);
        }
        self.record_server(
            actor.into(),
            AuditAction::ServiceCredentialBootstrapped,
            detail,
        )
        .await?;
        Ok(Applied::Created)
    }

    /// Which settings of the stored credential differ from the file's.
    fn applied_to_existing(
        entry: &BootstrapCredential,
        existing: &ServiceCredentialRecord,
    ) -> Applied {
        if existing.revoked_at.is_some() {
            return Applied::Revoked;
        }
        let mut drift = Vec::new();
        if existing.scopes != entry.scopes {
            drift.push("scopes");
        }
        if existing.expires_at != entry.expires_at {
            drift.push("expires_at");
        }
        let sorted = |v: &[String]| {
            let mut v = v.to_vec();
            v.sort();
            v
        };
        let wanted = source_range::parse_all(&entry.allowed_sources).unwrap_or_default();
        if sorted(&existing.allowed_sources) != sorted(&wanted) {
            drift.push("allowed_sources");
        }
        if existing.rate_limit_per_minute != entry.rate_limit_per_minute {
            drift.push("rate_limit_per_minute");
        }
        Applied::Present(drift)
    }

    /// The stored credential when the name exists under this very secret; the same name under another one is refused.
    async fn bootstrap_credential_present(
        &self,
        entry: &BootstrapCredential,
        id: &TokenId,
        secret_hash: &str,
    ) -> Result<Option<ServiceCredentialRecord>> {
        let all = self.store.list_service_credentials().await?;
        if let Some(existing) = all.iter().find(|c| c.name == entry.name) {
            if existing.id == *id && token::hashes_match(&existing.secret_hash, secret_hash) {
                return Ok(Some(existing.clone()));
            }
            return Err(invalid(format!(
                "service credential {} already exists with a different secret; rotate by adding a new name and revoking the old one, never by changing the secret under a name",
                entry.name
            )));
        }
        if all.iter().any(|c| c.id == *id) {
            return Err(invalid(format!(
                "service credential {}: its secret is already used by another credential",
                entry.name
            )));
        }
        Ok(None)
    }
}
