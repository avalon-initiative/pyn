//! Declarative bootstrap: the first administrator, the setup choices and service credentials applied from
//! configuration at start. Idempotent and safe with several server copies.

use std::collections::BTreeSet;

use super::*;
use crate::access::service_credential;

/// The audit actor and `created_by` of everything the bootstrap file creates.
pub const BOOTSTRAP_ACTOR: &str = "@bootstrap";

const MIN_DISTINCT_SECRET_CHARS: usize = 8;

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

#[derive(Debug, Clone)]
pub struct BootstrapAdministrator {
    pub username: String,
    pub email: Option<String>,
    pub password: Sensitive,
}

/// The setup choices; unset ones take the configured defaults.
#[derive(Debug, Clone, Default)]
pub struct BootstrapServer {
    pub name: Option<String>,
    pub public_url: Option<String>,
    pub registration: Option<RegistrationMode>,
    pub access: Option<AccessMode>,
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
    pub present: Vec<String>,
}

fn invalid(message: String) -> PynError {
    PynError::InvalidRequest(message)
}

impl BootstrapCredential {
    /// The id and secret hash the secret stands for, after the format and entropy checks.
    fn identity(&self) -> Result<(TokenId, String)> {
        let name = &self.name;
        let (id, secret) = service_credential::parse(self.secret.expose()).ok_or_else(|| {
            invalid(format!(
                "service credential {name}: the secret must be a credential string, pyns_ then 12 hex characters, _, then 64 hex characters"
            ))
        })?;
        let distinct = secret.bytes().collect::<BTreeSet<_>>().len();
        if distinct < MIN_DISTINCT_SECRET_CHARS {
            return Err(invalid(format!(
                "service credential {name}: the secret has too little entropy; generate it from a random source"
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

    /// Every check that needs no store, so `--check-config` and the start report the same problems.
    pub fn validate(&self) -> Result<()> {
        match &self.administrator {
            Some(admin) => {
                account::validate_username(&admin.username)?;
                account::validate_password(admin.password.expose())?;
                admin
                    .email
                    .as_deref()
                    .map(account::normalize_email)
                    .transpose()?;
                setup::clean_server_name(self.server.name.as_deref())?;
                setup::clean_public_url(self.server.public_url.as_deref())?;
            }
            None => {
                let s = &self.server;
                if s.name.is_some()
                    || s.public_url.is_some()
                    || s.registration.is_some()
                    || s.access.is_some()
                {
                    return Err(invalid(
                        "the [server] settings need an [administrator]: setup creates both".into(),
                    ));
                }
            }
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
}

impl AccessService {
    /// Applies `plan`: setup while the server is not set up, then each credential that does not exist yet.
    /// A credential present under another secret is an error and nothing after it is applied.
    pub async fn apply_bootstrap(&self, plan: &Bootstrap) -> Result<BootstrapReport> {
        plan.validate()?;
        let actor = UserId::new(BOOTSTRAP_ACTOR);
        let mut report = BootstrapReport::default();
        if let Some(admin) = &plan.administrator {
            report.administrator = self.bootstrap_setup(&actor, admin, &plan.server).await?;
        }
        for credential in &plan.credentials {
            if self.bootstrap_credential(&actor, credential).await? {
                report.created.push(credential.name.clone());
            } else {
                report.present.push(credential.name.clone());
            }
        }
        Ok(report)
    }

    async fn bootstrap_setup(
        &self,
        actor: &UserId,
        admin: &BootstrapAdministrator,
        server: &BootstrapServer,
    ) -> Result<Option<UserId>> {
        if self.is_initialised().await? {
            return Ok(None);
        }
        let request = SetupRequest {
            token: "",
            username: &admin.username,
            password: admin.password.expose(),
            email: admin.email.as_deref(),
            server_name: server.name.as_deref(),
            public_url: server.public_url.as_deref(),
            registration: server.registration.unwrap_or(self.config.registration),
            access_mode: server.access,
            client: None,
        };
        match self.create_first_administrator(&request, Some(actor)).await {
            Ok(user) => Ok(Some(user)),
            Err(PynError::AlreadyInitialised) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// True when this call inserted it, false when it was already there with the same secret.
    async fn bootstrap_credential(
        &self,
        actor: &UserId,
        entry: &BootstrapCredential,
    ) -> Result<bool> {
        let (id, secret_hash) = entry.identity()?;
        if self
            .bootstrap_credential_present(entry, &id, &secret_hash)
            .await?
        {
            return Ok(false);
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
            if self
                .bootstrap_credential_present(entry, &record.id, &secret_hash)
                .await?
            {
                return Ok(false);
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
        Ok(true)
    }

    /// Whether the name exists under this very secret; the same name under another one is refused.
    async fn bootstrap_credential_present(
        &self,
        entry: &BootstrapCredential,
        id: &TokenId,
        secret_hash: &str,
    ) -> Result<bool> {
        let all = self.store.list_service_credentials().await?;
        if let Some(existing) = all.iter().find(|c| c.name == entry.name) {
            if existing.id == *id && token::hashes_match(&existing.secret_hash, secret_hash) {
                return Ok(true);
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
        Ok(false)
    }
}
