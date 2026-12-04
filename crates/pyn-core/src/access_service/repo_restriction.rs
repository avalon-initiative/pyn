//! Repository restriction: an administrator disables one repository or makes it read-only, with a reason its readers
//! are shown, and lifts it the same way. Set by server administrators and `manage_freeze` service credentials.

use super::*;
use crate::freeze::FREEZE_REASON_BYTES;
use crate::repo::{self, RepoRecord, RepoRestriction, RepoUpdate, RestrictionMode};

impl AccessService {
    /// The repository at `owner/name`, or at an address a rename left behind, for an administrator.
    async fn restricted_repo(
        &self,
        actor: &Identity,
        owner: &UserId,
        name: &str,
    ) -> Result<(Arc<dyn MetadataStore>, RepoRecord)> {
        self.require_admin_scope(actor, ServiceScope::ManageFreeze)
            .await?;
        let registry = self
            .registry
            .clone()
            .ok_or_else(|| PynError::Storage("no repository registry".into()))?;
        let normalized = repo::normalize_name(name);
        let found = match registry.find_repo(owner, &normalized).await? {
            Some(record) => Some(record),
            None => registry.find_repo_redirect(owner, &normalized).await?,
        };
        let record = found.ok_or_else(|| PynError::RepoNotFound(format!("{owner}/{name}")))?;
        Ok((registry, record))
    }

    pub async fn repo_restriction(
        &self,
        actor: &Identity,
        owner: &UserId,
        name: &str,
    ) -> Result<RepoRecord> {
        Ok(self.restricted_repo(actor, owner, name).await?.1)
    }

    /// Restricting a restricted repository replaces the mode, reason and time.
    pub async fn restrict_repo(
        &self,
        actor: &Identity,
        owner: &UserId,
        name: &str,
        mode: RestrictionMode,
        reason: &str,
    ) -> Result<RepoRecord> {
        let (registry, record) = self.restricted_repo(actor, owner, name).await?;
        self.refuse_service_on_admin_owner(actor, &record.owner)
            .await?;
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > FREEZE_REASON_BYTES {
            return Err(PynError::InvalidRequest(format!(
                "a restriction needs a reason of 1 to {FREEZE_REASON_BYTES} bytes"
            )));
        }
        let restriction = RepoRestriction {
            mode,
            reason: reason.to_string(),
            at: self.clock.now(),
        };
        let update = RepoUpdate {
            restriction: Some(Some(restriction)),
            ..RepoUpdate::default()
        };
        let updated = registry.update_repo(&record.id, update).await?;
        let action = match mode {
            RestrictionMode::Disabled => AuditAction::RepoDisabled,
            RestrictionMode::ReadOnly => AuditAction::RepoMadeReadOnly,
        };
        let detail = format!("{} {mode}: {reason}", updated.address());
        self.record_restriction(&updated, actor, action, detail)
            .await?;
        Ok(updated)
    }

    /// Lifts a restriction; a repository that is not restricted is left as it is, with no audit entry.
    pub async fn lift_repo_restriction(
        &self,
        actor: &Identity,
        owner: &UserId,
        name: &str,
    ) -> Result<RepoRecord> {
        let (registry, record) = self.restricted_repo(actor, owner, name).await?;
        self.refuse_service_on_admin_owner(actor, &record.owner)
            .await?;
        if record.restriction.is_none() {
            return Ok(record);
        }
        let update = RepoUpdate {
            restriction: Some(None),
            ..RepoUpdate::default()
        };
        let updated = registry.update_repo(&record.id, update).await?;
        let detail = format!("{} restriction lifted", updated.address());
        self.record_restriction(&updated, actor, AuditAction::RepoRestrictionLifted, detail)
            .await?;
        Ok(updated)
    }

    async fn record_restriction(
        &self,
        record: &RepoRecord,
        actor: &Identity,
        action: AuditAction,
        detail: String,
    ) -> Result<()> {
        self.record(
            AuditScope::Repo(record.id.clone()),
            actor.into(),
            action,
            detail.clone(),
        )
        .await?;
        self.record_server(actor.into(), action, detail).await
    }
}
