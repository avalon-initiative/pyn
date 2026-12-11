//! Webhook subscriptions: server ones for administrators and `manage_webhooks` credentials, organization ones for
//! the organization's owners, repository ones for the repository's administrators.

use super::*;
use crate::limit_events::DomainEvent;
use crate::repo::RepoRecord;
use crate::webhook::{
    Counted, Delivery, DeliveryQuery, DeliveryStatus, MAX_ACTIVE_SECRETS, NewSubscription,
    PING_EVENT, Subscription, SubscriptionCap, SubscriptionUpdate, WebhookScope, WebhookSecret,
    WebhookStore,
};
use crate::webhook_secret::{SecretKey, generate_secret};
use crate::webhook_url::{origin_of, validate_event_types, validate_url};

/// Subscriptions one repository may have, unless the operator sets another cap.
pub const DEFAULT_MAX_WEBHOOKS_PER_REPO: u64 = 20;

/// Subscriptions the repositories of one owner may have together.
pub const DEFAULT_MAX_WEBHOOKS_PER_OWNER: u64 = 200;

/// Subscriptions one organization may have of its own, unless the operator sets another cap.
pub const DEFAULT_MAX_WEBHOOKS_PER_ORG: u64 = 20;

/// Operator settings for webhook subscriptions.
#[derive(Debug, Clone, Default)]
pub struct WebhookSettings {
    /// Encrypts signing secrets at rest when set.
    pub secret_key: Option<SecretKey>,
    /// Accept `http` subscription URLs.
    pub allow_http: bool,
}

impl AccessService {
    /// Lock events of one repository after `after`; the caller has already checked read access.
    pub async fn lock_events_after(
        &self,
        repo_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<crate::webhook::OutboxEvent>> {
        self.webhooks.lock_events_after(repo_id, after, limit).await
    }

    pub async fn lock_events_head(&self) -> Result<i64> {
        self.webhooks.lock_events_head().await
    }
}

/// What an administrator may know of a stored secret: never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookSecretInfo {
    pub id: i64,
    pub created_at: DateTime<Utc>,
    pub encrypted: bool,
}

impl From<&WebhookSecret> for WebhookSecretInfo {
    fn from(s: &WebhookSecret) -> Self {
        Self {
            id: s.id,
            created_at: s.created_at,
            encrypted: s.encrypted,
        }
    }
}

/// A subscription with its active secrets, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDetail {
    pub subscription: Subscription,
    pub secrets: Vec<WebhookSecretInfo>,
}

/// What an administrator supplies to create a subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWebhook {
    pub name: String,
    pub url: String,
    /// Empty means every event type.
    pub event_types: Vec<String>,
    pub enabled: bool,
}

/// Default and largest page of deliveries.
pub const DELIVERY_PAGE: u32 = 50;
pub const MAX_DELIVERY_PAGE: u32 = 200;

/// One page of a subscription's deliveries, newest event first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryPage {
    pub deliveries: Vec<Delivery>,
    /// The event id to pass as `before` for the next, older page; `None` on the last.
    pub next_before: Option<i64>,
}

/// A secret just generated: the only time its value is available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedSecret {
    pub info: WebhookSecretInfo,
    pub value: String,
}

#[cfg(any(feature = "test-support", feature = "contract"))]
pub(super) type Interleave =
    std::sync::Mutex<Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>>>;

/// Where a subscription lives, where its changes are audited and which caps apply to it.
struct Hooks {
    scope: WebhookScope,
    audit: AuditScope,
    repo: Option<RepoRecord>,
    org: Option<UserId>,
}

impl Hooks {
    fn server() -> Self {
        Self {
            scope: WebhookScope::Server,
            audit: AuditScope::Server,
            repo: None,
            org: None,
        }
    }

    fn organization(org: &AccountRecord) -> Self {
        Self {
            scope: WebhookScope::Organization(org.id.clone()),
            audit: AuditScope::Org(org.user.clone()),
            repo: None,
            org: Some(org.user.clone()),
        }
    }

    fn repository(record: &RepoRecord) -> Self {
        Self {
            scope: WebhookScope::Repository(record.id.clone()),
            audit: AuditScope::Repo(record.id.clone()),
            repo: Some(record.clone()),
            org: None,
        }
    }
}

impl AccessService {
    /// Runs `step` once, just before the next webhook is stored.
    #[cfg(any(feature = "test-support", feature = "contract"))]
    pub fn interleave_webhook_create(
        &self,
        step: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        *self
            .webhook_interleave
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::pin(step));
    }

    #[cfg(any(feature = "test-support", feature = "contract"))]
    async fn run_webhook_interleave(&self) {
        let step = self
            .webhook_interleave
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(step) = step {
            step.await;
        }
    }

    /// Where subscriptions and secrets live; the default is in memory.
    pub fn with_webhooks(
        mut self,
        store: Arc<dyn WebhookStore>,
        settings: WebhookSettings,
    ) -> Self {
        self.webhooks = store;
        self.webhook_settings = settings;
        self
    }

    /// The most webhooks one repository may have, and the repositories of one owner together.
    pub fn with_webhook_caps(mut self, per_repository: u64, per_owner: u64) -> Self {
        self.webhook_caps = (per_repository, per_owner);
        self
    }

    /// The most webhooks one organization may have of its own.
    pub fn with_org_webhook_cap(mut self, per_organization: u64) -> Self {
        self.org_webhook_cap = per_organization;
        self
    }

    pub(crate) async fn limit_result<T>(
        &self,
        owner: &UserId,
        result: Result<T>,
        now: DateTime<Utc>,
    ) -> Result<T> {
        let id = self.account_id(owner);
        crate::limit_events::limit_result(self.limit_events.as_ref(), owner, id, result, now).await
    }

    pub fn webhook_secret_key(&self) -> Option<&SecretKey> {
        self.webhook_settings.secret_key.as_ref()
    }

    /// The key new secrets are sealed under; without one the server stores none.
    pub(crate) fn require_secret_key(&self) -> Result<&SecretKey> {
        self.webhook_secret_key().ok_or(PynError::SecretKeyRequired)
    }

    async fn issue_secret(&self, subscription_id: i64) -> Result<Option<IssuedSecret>> {
        let value = generate_secret()?;
        let stored = self.require_secret_key()?.seal(&value)?;
        Ok(self
            .webhooks
            .add_secret(subscription_id, stored, self.clock.now())
            .await?
            .map(|row| IssuedSecret {
                info: (&row).into(),
                value,
            }))
    }

    async fn detail(&self, subscription: Subscription) -> Result<WebhookDetail> {
        let secrets = self.webhooks.list_active_secrets(subscription.id).await?;
        Ok(WebhookDetail {
            subscription,
            secrets: secrets.iter().map(Into::into).collect(),
        })
    }

    /// The subscription of this scope; one of another scope reads as absent.
    async fn require_webhook(&self, hooks: &Hooks, id: i64) -> Result<Subscription> {
        self.webhooks
            .get_subscription(id)
            .await?
            .filter(|s| s.scope == hooks.scope)
            .ok_or(PynError::WebhookNotFound(id))
    }

    async fn caps_on(&self, hooks: &Hooks) -> Result<Vec<SubscriptionCap>> {
        let scope = |what: String, limit| SubscriptionCap {
            what,
            limit,
            counted: Counted::Scope,
        };
        let mut caps = Vec::new();
        if let Some(org) = &hooks.org {
            caps.push(scope(org.to_string(), self.org_webhook_cap));
        }
        let Some(record) = &hooks.repo else {
            return Ok(caps);
        };
        let (per_repo, per_owner) = self.webhook_caps;
        caps.push(scope(record.address(), per_repo));
        if let Some(registry) = &self.registry {
            let owned = registry.list_repos(Some(&record.owner)).await?;
            caps.push(SubscriptionCap {
                what: record.owner.to_string(),
                limit: per_owner,
                counted: Counted::Repositories(owned.into_iter().map(|r| r.id).collect()),
            });
        }
        Ok(caps)
    }

    async fn create_in(
        &self,
        hooks: &Hooks,
        actor: &Identity,
        req: CreateWebhook,
    ) -> Result<(WebhookDetail, IssuedSecret)> {
        self.require_secret_key()?;
        let new = NewSubscription {
            scope: hooks.scope.clone(),
            name: validate_label("webhook name", &req.name)?,
            url: validate_url(&req.url, self.webhook_settings.allow_http)?,
            event_types: validate_event_types(&req.event_types)?,
            enabled: req.enabled,
            created_by: actor.user.clone(),
        };
        let caps = self.caps_on(hooks).await?;
        #[cfg(any(feature = "test-support", feature = "contract"))]
        self.run_webhook_interleave().await;
        let sub = self
            .webhooks
            .create_capped_subscription(new, &caps, self.clock.now())
            .await?;
        let issued = match self.issue_secret(sub.id).await {
            Ok(Some(issued)) => issued,
            failed => {
                self.webhooks.delete_subscription(sub.id).await?;
                return Err(failed.err().unwrap_or(PynError::WebhookNotFound(sub.id)));
            }
        };
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookCreated,
            format!("webhook {} ({}): {}", sub.id, sub.name, origin_of(&sub.url)),
        )
        .await?;
        let detail = self.detail(sub).await?;
        Ok((detail, issued))
    }

    async fn list_in(&self, hooks: &Hooks) -> Result<Vec<WebhookDetail>> {
        let mut out = Vec::new();
        for sub in self.webhooks.list_subscriptions(&hooks.scope).await? {
            out.push(self.detail(sub).await?);
        }
        Ok(out)
    }

    async fn update_in(
        &self,
        hooks: &Hooks,
        actor: &Identity,
        id: i64,
        update: SubscriptionUpdate,
    ) -> Result<WebhookDetail> {
        let mut changed = Vec::new();
        let update = SubscriptionUpdate {
            name: update
                .name
                .map(|n| validate_label("webhook name", &n))
                .transpose()?,
            url: update
                .url
                .map(|u| validate_url(&u, self.webhook_settings.allow_http))
                .transpose()?,
            event_types: update
                .event_types
                .map(|t| validate_event_types(&t))
                .transpose()?,
            enabled: update.enabled,
        };
        for (field, set) in [
            ("name", update.name.is_some()),
            ("url", update.url.is_some()),
            ("event_types", update.event_types.is_some()),
            ("enabled", update.enabled.is_some()),
        ] {
            if set {
                changed.push(field);
            }
        }
        if changed.is_empty() {
            return Err(PynError::InvalidRequest(
                "nothing to change: send at least one of name, url, event_types, enabled".into(),
            ));
        }
        self.require_webhook(hooks, id).await?;
        let origin = update.url.as_deref().map(origin_of);
        let sub = self
            .webhooks
            .update_subscription(id, update, self.clock.now())
            .await?
            .ok_or(PynError::WebhookNotFound(id))?;
        let mut detail = format!(
            "webhook {} ({}): changed {}",
            sub.id,
            sub.name,
            changed.join(", ")
        );
        if let Some(origin) = origin {
            detail.push_str(&format!("; now {origin}"));
        }
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookUpdated,
            detail,
        )
        .await?;
        self.detail(sub).await
    }

    async fn delete_in(&self, hooks: &Hooks, actor: &Identity, id: i64) -> Result<()> {
        let sub = self.require_webhook(hooks, id).await?;
        if !self.webhooks.delete_subscription(id).await? {
            return Err(PynError::WebhookNotFound(id));
        }
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookDeleted,
            format!("webhook {} ({}): {}", sub.id, sub.name, origin_of(&sub.url)),
        )
        .await
    }

    async fn rotate_in(&self, hooks: &Hooks, actor: &Identity, id: i64) -> Result<IssuedSecret> {
        let sub = self.require_webhook(hooks, id).await?;
        if self.webhooks.list_active_secrets(id).await?.len() >= MAX_ACTIVE_SECRETS {
            return Err(PynError::WebhookSecretLimit(MAX_ACTIVE_SECRETS));
        }
        let issued = self
            .issue_secret(id)
            .await?
            .ok_or(PynError::WebhookNotFound(id))?;
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookSecretRotated,
            format!(
                "webhook {} ({}): secret {} added",
                sub.id, sub.name, issued.info.id
            ),
        )
        .await?;
        Ok(issued)
    }

    async fn retire_in(
        &self,
        hooks: &Hooks,
        actor: &Identity,
        id: i64,
        secret_id: i64,
    ) -> Result<()> {
        let sub = self.require_webhook(hooks, id).await?;
        let active = self.webhooks.list_active_secrets(id).await?;
        if !active.iter().any(|s| s.id == secret_id) {
            return Err(PynError::WebhookSecretNotFound {
                webhook: id,
                secret: secret_id,
            });
        }
        if active.len() < 2 {
            return Err(PynError::WebhookLastSecret);
        }
        if !self
            .webhooks
            .retire_secret(id, secret_id, self.clock.now())
            .await?
        {
            return Err(PynError::WebhookSecretNotFound {
                webhook: id,
                secret: secret_id,
            });
        }
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookSecretRetired,
            format!(
                "webhook {} ({}): secret {} retired",
                sub.id, sub.name, secret_id
            ),
        )
        .await
    }

    async fn deliveries_in(
        &self,
        hooks: &Hooks,
        id: i64,
        status: Option<DeliveryStatus>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<DeliveryPage> {
        self.require_webhook(hooks, id).await?;
        let limit = limit.unwrap_or(DELIVERY_PAGE).clamp(1, MAX_DELIVERY_PAGE);
        let mut rows = self
            .webhooks
            .list_deliveries(
                id,
                &DeliveryQuery {
                    status,
                    before_event: before,
                    limit: limit + 1,
                },
            )
            .await?;
        let keep = usize::try_from(limit).unwrap_or(usize::MAX);
        let next_before = (rows.len() > keep)
            .then(|| {
                rows.truncate(keep);
                rows.last().map(|r| r.event_id)
            })
            .flatten();
        Ok(DeliveryPage {
            deliveries: rows,
            next_before,
        })
    }

    async fn redeliver_in(
        &self,
        hooks: &Hooks,
        actor: &Identity,
        id: i64,
        delivery_id: &str,
    ) -> Result<Delivery> {
        let sub = self.require_webhook(hooks, id).await?;
        let not_found = || PynError::WebhookDeliveryNotFound {
            webhook: id,
            delivery: delivery_id.to_string(),
        };
        let current = self
            .webhooks
            .get_delivery(delivery_id)
            .await?
            .filter(|d| d.subscription_id == id)
            .ok_or_else(not_found)?;
        let delivery = self
            .webhooks
            .redeliver(&current.id, self.clock.now())
            .await?
            .ok_or_else(not_found)?;
        self.record(
            hooks.audit.clone(),
            actor.into(),
            AuditAction::WebhookRedelivered,
            format!(
                "webhook {} ({}): delivery {} redelivered",
                sub.id, sub.name, delivery.id
            ),
        )
        .await?;
        Ok(delivery)
    }

    /// Creates a subscription with its first secret, returned here and never again.
    pub async fn create_webhook(
        &self,
        actor: &Identity,
        req: CreateWebhook,
    ) -> Result<(WebhookDetail, IssuedSecret)> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.create_in(&Hooks::server(), actor, req).await
    }

    /// Server subscriptions in creation order.
    pub async fn list_webhooks(&self, actor: &Identity) -> Result<Vec<WebhookDetail>> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.list_in(&Hooks::server()).await
    }

    pub async fn get_webhook(&self, actor: &Identity, id: i64) -> Result<WebhookDetail> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        let sub = self.require_webhook(&Hooks::server(), id).await?;
        self.detail(sub).await
    }

    /// Changes the fields set in `update`; the audit entry names the fields and a new URL's origin only.
    pub async fn update_webhook(
        &self,
        actor: &Identity,
        id: i64,
        update: SubscriptionUpdate,
    ) -> Result<WebhookDetail> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.update_in(&Hooks::server(), actor, id, update).await
    }

    /// Deletes the subscription with its secrets and deliveries.
    pub async fn delete_webhook(&self, actor: &Identity, id: i64) -> Result<()> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.delete_in(&Hooks::server(), actor, id).await
    }

    /// Adds a second active secret, returned here and never again; the old one keeps signing until it is retired.
    pub async fn rotate_webhook_secret(&self, actor: &Identity, id: i64) -> Result<IssuedSecret> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.rotate_in(&Hooks::server(), actor, id).await
    }

    /// Stops signing with one active secret; the last active one cannot be retired.
    pub async fn retire_webhook_secret(
        &self,
        actor: &Identity,
        id: i64,
        secret_id: i64,
    ) -> Result<()> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.retire_in(&Hooks::server(), actor, id, secret_id).await
    }

    /// A page of the subscription's deliveries, optionally one status; `limit` defaults to 50 and is capped at 200.
    pub async fn list_webhook_deliveries(
        &self,
        actor: &Identity,
        id: i64,
        status: Option<DeliveryStatus>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<DeliveryPage> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.deliveries_in(&Hooks::server(), id, status, before, limit)
            .await
    }

    /// Resets one delivery of the subscription to pending, due now, keeping its delivery id.
    pub async fn redeliver_webhook(
        &self,
        actor: &Identity,
        id: i64,
        delivery_id: &str,
    ) -> Result<Delivery> {
        self.require_admin_scope(actor, ServiceScope::ManageWebhooks)
            .await?;
        self.redeliver_in(&Hooks::server(), actor, id, delivery_id)
            .await
    }

    /// The repository's webhooks are for those who administer it; `write` also refuses a frozen owner and a
    /// restricted repository.
    async fn repo_hooks(&self, who: &Principal, record: &RepoRecord, write: bool) -> Result<Hooks> {
        who.require(Permission::ManageRoles)?;
        record.ensure_readable()?;
        if write {
            record.ensure_writable()?;
            self.ensure_owner_writable(&record.owner).await?;
        }
        Ok(Hooks::repository(record))
    }

    pub async fn create_repo_webhook(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        req: CreateWebhook,
    ) -> Result<(WebhookDetail, IssuedSecret)> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.create_in(&hooks, actor, req).await
    }

    pub async fn list_repo_webhooks(
        &self,
        who: &Principal,
        record: &RepoRecord,
    ) -> Result<Vec<WebhookDetail>> {
        let hooks = self.repo_hooks(who, record, false).await?;
        self.list_in(&hooks).await
    }

    pub async fn get_repo_webhook(
        &self,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
    ) -> Result<WebhookDetail> {
        let hooks = self.repo_hooks(who, record, false).await?;
        let sub = self.require_webhook(&hooks, id).await?;
        self.detail(sub).await
    }

    pub async fn update_repo_webhook(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
        update: SubscriptionUpdate,
    ) -> Result<WebhookDetail> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.update_in(&hooks, actor, id, update).await
    }

    pub async fn delete_repo_webhook(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
    ) -> Result<()> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.delete_in(&hooks, actor, id).await
    }

    pub async fn rotate_repo_webhook_secret(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
    ) -> Result<IssuedSecret> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.rotate_in(&hooks, actor, id).await
    }

    pub async fn retire_repo_webhook_secret(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
        secret_id: i64,
    ) -> Result<()> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.retire_in(&hooks, actor, id, secret_id).await
    }

    pub async fn list_repo_webhook_deliveries(
        &self,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
        status: Option<DeliveryStatus>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<DeliveryPage> {
        let hooks = self.repo_hooks(who, record, false).await?;
        self.deliveries_in(&hooks, id, status, before, limit).await
    }

    pub async fn redeliver_repo_webhook(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
        delivery_id: &str,
    ) -> Result<Delivery> {
        let hooks = self.repo_hooks(who, record, true).await?;
        self.redeliver_in(&hooks, actor, id, delivery_id).await
    }

    async fn ping_in(
        &self,
        hooks: &Hooks,
        actor: &Identity,
        id: i64,
        owner: &UserId,
        repo: Option<(String, RepoId)>,
    ) -> Result<Delivery> {
        let sub = self.require_webhook(hooks, id).await?;
        if !sub.enabled {
            return Err(PynError::WebhookDisabled(id));
        }
        let draft = self.draft(DomainEvent::WebhookPing {
            owner: owner.clone(),
            owner_id: self.account_id(owner).await?,
            repo,
            webhook_id: id,
            actor: actor.user.clone(),
        })?;
        let (_, delivery) = self
            .webhooks
            .append_direct_event(id, PING_EVENT, &draft.payload, self.clock.now())
            .await?
            .ok_or(PynError::WebhookNotFound(id))?;
        Ok(delivery)
    }

    /// Queues a `ping` for this webhook alone, whatever event types it lists. Refused while it is turned off, as
    /// nothing would send it.
    pub async fn ping_repo_webhook(
        &self,
        actor: &Identity,
        who: &Principal,
        record: &RepoRecord,
        id: i64,
    ) -> Result<Delivery> {
        let hooks = self.repo_hooks(who, record, true).await?;
        let repo = Some((record.name.clone(), record.id.clone()));
        self.ping_in(&hooks, actor, id, &record.owner, repo).await
    }

    /// An organization's webhooks are for its owners, through a full sign-in or a token holding the organization's
    /// administration grant; `write` also refuses a frozen organization.
    async fn org_hooks(&self, actor: &Identity, org: &UserId, write: bool) -> Result<Hooks> {
        let need = if write {
            ORG_ADMINISTRATION_WRITE
        } else {
            ORG_ADMINISTRATION_READ
        };
        actor.require_org_grant(org, need)?;
        let account = self.org(org).await?;
        self.require_org_owner(org, &actor.user).await?;
        if write {
            self.ensure_owner_writable(org).await?;
        }
        Ok(Hooks::organization(&account))
    }

    /// Whether `actor` may see the organization's webhooks.
    pub async fn require_org_webhooks(&self, actor: &Identity, org: &UserId) -> Result<()> {
        self.org_hooks(actor, org, false).await.map(|_| ())
    }

    pub async fn create_org_webhook(
        &self,
        actor: &Identity,
        org: &UserId,
        req: CreateWebhook,
    ) -> Result<(WebhookDetail, IssuedSecret)> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.create_in(&hooks, actor, req).await
    }

    pub async fn list_org_webhooks(
        &self,
        actor: &Identity,
        org: &UserId,
    ) -> Result<Vec<WebhookDetail>> {
        let hooks = self.org_hooks(actor, org, false).await?;
        self.list_in(&hooks).await
    }

    pub async fn get_org_webhook(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
    ) -> Result<WebhookDetail> {
        let hooks = self.org_hooks(actor, org, false).await?;
        let sub = self.require_webhook(&hooks, id).await?;
        self.detail(sub).await
    }

    pub async fn update_org_webhook(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
        update: SubscriptionUpdate,
    ) -> Result<WebhookDetail> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.update_in(&hooks, actor, id, update).await
    }

    pub async fn delete_org_webhook(&self, actor: &Identity, org: &UserId, id: i64) -> Result<()> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.delete_in(&hooks, actor, id).await
    }

    pub async fn rotate_org_webhook_secret(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
    ) -> Result<IssuedSecret> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.rotate_in(&hooks, actor, id).await
    }

    pub async fn retire_org_webhook_secret(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
        secret_id: i64,
    ) -> Result<()> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.retire_in(&hooks, actor, id, secret_id).await
    }

    pub async fn list_org_webhook_deliveries(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
        status: Option<DeliveryStatus>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<DeliveryPage> {
        let hooks = self.org_hooks(actor, org, false).await?;
        self.deliveries_in(&hooks, id, status, before, limit).await
    }

    pub async fn redeliver_org_webhook(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
        delivery_id: &str,
    ) -> Result<Delivery> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.redeliver_in(&hooks, actor, id, delivery_id).await
    }

    pub async fn ping_org_webhook(
        &self,
        actor: &Identity,
        org: &UserId,
        id: i64,
    ) -> Result<Delivery> {
        let hooks = self.org_hooks(actor, org, true).await?;
        self.ping_in(&hooks, actor, id, org, None).await
    }
}
