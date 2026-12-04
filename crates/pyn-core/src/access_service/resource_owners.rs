//! Resource owners: groups of owners that share one storage budget. Managed by server administrators and
//! service credentials with `manage_limits`; the server holds no concept of what a group means.

use super::*;
use crate::resource_owner::validate_resource_owner_name;

fn show(value: Option<u64>) -> String {
    value.map_or_else(|| "unlimited".to_string(), |v| v.to_string())
}

impl AccessService {
    async fn resource_owner_named(&self, name: &str) -> Result<ResourceOwner> {
        let key = name.trim().to_lowercase();
        self.store
            .resource_owner(&key)
            .await?
            .ok_or(PynError::ResourceOwnerNotFound(key))
    }

    /// A group holding an administrator is part of that namespace's budget, so services may not change it.
    async fn refuse_service_on_admin_group(&self, actor: &Identity, id: &str) -> Result<()> {
        for owner in self.store.resource_owner_members(id).await? {
            self.refuse_service_on_admin_owner(actor, &owner).await?;
        }
        Ok(())
    }

    async fn record_resource_owner(
        &self,
        actor: &Identity,
        owner: Option<&AccountRecord>,
        action: AuditAction,
        detail: String,
    ) -> Result<()> {
        if let Some(account) = owner.filter(|a| a.kind == AccountKind::Org) {
            self.record(
                AuditScope::Org(account.user.clone()),
                actor.into(),
                action,
                detail.clone(),
            )
            .await?;
        }
        self.record_server(actor.into(), action, detail).await
    }

    /// Creates an empty resource owner with no limit.
    pub async fn create_resource_owner(
        &self,
        actor: &Identity,
        name: &str,
    ) -> Result<ResourceOwner> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        let name = validate_resource_owner_name(name)?;
        let record = ResourceOwner {
            id: format!("r{}", crate::token::random_hex(12)?),
            name: name.clone(),
            storage_bytes: None,
            created_at: self.clock.now(),
        };
        if !self.store.create_resource_owner(&record).await? {
            return Err(PynError::ResourceOwnerExists(name));
        }
        self.record_resource_owner(
            actor,
            None,
            AuditAction::ResourceOwnerCreated,
            format!("resource owner {name} created"),
        )
        .await?;
        Ok(record)
    }

    pub async fn list_resource_owners(&self, actor: &Identity) -> Result<Vec<ResourceOwner>> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        self.store.list_resource_owners().await
    }

    /// A resource owner and its members with their kind, ordered by name.
    pub async fn resource_owner(
        &self,
        actor: &Identity,
        name: &str,
    ) -> Result<(ResourceOwner, Vec<(UserId, AccountKind)>)> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        let record = self.resource_owner_named(name).await?;
        let mut members = Vec::new();
        for owner in self.store.resource_owner_members(&record.id).await? {
            if let Some(account) = self.store.account(&owner).await? {
                members.push((owner, account.kind));
            }
        }
        Ok((record, members))
    }

    /// Deletes a resource owner that has no members.
    pub async fn delete_resource_owner(&self, actor: &Identity, name: &str) -> Result<()> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        let record = self.resource_owner_named(name).await?;
        match self.store.delete_resource_owner(&record.id).await? {
            ResourceOwnerDelete::Deleted => {}
            ResourceOwnerDelete::NotEmpty => {
                return Err(PynError::ResourceOwnerNotEmpty(record.name));
            }
            ResourceOwnerDelete::NotFound => {
                return Err(PynError::ResourceOwnerNotFound(record.name));
            }
        }
        self.record_resource_owner(
            actor,
            None,
            AuditAction::ResourceOwnerDeleted,
            format!("resource owner {} deleted", record.name),
        )
        .await
    }

    /// Sets the storage limit; `None` removes it. Lowering it below current use deletes nothing.
    pub async fn set_resource_owner_limit(
        &self,
        actor: &Identity,
        name: &str,
        storage_bytes: Option<u64>,
    ) -> Result<ResourceOwner> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        if let Some(value) = storage_bytes {
            Limits {
                storage_bytes: Some(value),
                ..Limits::default()
            }
            .validate()?;
        }
        let record = self.resource_owner_named(name).await?;
        self.refuse_service_on_admin_group(actor, &record.id)
            .await?;
        let updated = self
            .store
            .set_resource_owner_limit(&record.id, storage_bytes)
            .await?
            .ok_or_else(|| PynError::ResourceOwnerNotFound(record.name.clone()))?;
        self.record_resource_owner(
            actor,
            None,
            AuditAction::ResourceOwnerLimitsChanged,
            format!(
                "resource owner {}: storage bytes {}",
                updated.name,
                show(updated.storage_bytes)
            ),
        )
        .await?;
        Ok(updated)
    }

    /// Moves a user or organization into the resource owner, out of the one it was in.
    pub async fn add_to_resource_owner(
        &self,
        actor: &Identity,
        name: &str,
        owner: &UserId,
    ) -> Result<ResourceOwner> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        let account = self.limits_account(owner).await?;
        let record = self.resource_owner_named(name).await?;
        Self::refuse_service_on_admin(actor, &account)?;
        self.refuse_service_on_admin_group(actor, &record.id)
            .await?;
        if let Some(from) = self.store.resource_owner_of(owner).await? {
            self.refuse_service_on_admin_group(actor, &from.id).await?;
        }
        let previous = match self
            .store
            .move_into_resource_owner(owner, &record.id)
            .await?
        {
            ResourceOwnerMove::Moved(previous) => previous,
            ResourceOwnerMove::NoResourceOwner => {
                return Err(PynError::ResourceOwnerNotFound(record.name));
            }
        };
        let detail = match previous.filter(|p| p.id != record.id) {
            Some(p) => format!(
                "{owner} moved from resource owner {} to {}",
                p.name, record.name
            ),
            None => format!("{owner} joined resource owner {}", record.name),
        };
        self.record_resource_owner(
            actor,
            Some(&account),
            AuditAction::ResourceOwnerMemberSet,
            detail,
        )
        .await?;
        Ok(record)
    }

    /// Takes the owner out of the named resource owner, back into one of its own; false if it was not in it.
    pub async fn remove_from_resource_owner(
        &self,
        actor: &Identity,
        name: &str,
        owner: &UserId,
    ) -> Result<bool> {
        self.require_admin_scope(actor, ServiceScope::ManageLimits)
            .await?;
        let record = self.resource_owner_named(name).await?;
        let account = self.limits_account(owner).await?;
        Self::refuse_service_on_admin(actor, &account)?;
        self.refuse_service_on_admin_group(actor, &record.id)
            .await?;
        if self
            .store
            .leave_resource_owner(owner, &record.id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        self.record_resource_owner(
            actor,
            Some(&account),
            AuditAction::ResourceOwnerMemberRemoved,
            format!("{owner} left resource owner {}", record.name),
        )
        .await?;
        Ok(true)
    }

    /// The resource owner `owner` belongs to, if it is in a group.
    pub async fn resource_owner_for(&self, owner: &UserId) -> Result<Option<ResourceOwner>> {
        self.store.resource_owner_of(owner).await
    }

    /// The member owners of a resource owner, for usage sums.
    pub async fn resource_owner_member_names(&self, id: &str) -> Result<Vec<UserId>> {
        self.store.resource_owner_members(id).await
    }
}
