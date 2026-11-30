//! Instance announcements: published, edited and removed by server administrators, read by every signed-in user
//! until they expire.

use super::*;
use crate::announcement::{
    ANNOUNCEMENT_DEFAULT_HOURS, AnnouncementChange, AnnouncementDraft, expiry, validate_body,
    validate_link, validate_title,
};

impl AccessService {
    /// Publishes an announcement. Server administrators only.
    pub async fn create_announcement(
        &self,
        actor: &Identity,
        draft: AnnouncementDraft,
    ) -> Result<Announcement> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let now = self.clock.now();
        let hours = draft
            .expires_in_hours
            .unwrap_or(Some(ANNOUNCEMENT_DEFAULT_HOURS));
        let new = NewAnnouncement {
            title: validate_title(&draft.title)?,
            body: validate_body(draft.body.as_deref())?,
            link: validate_link(draft.link.as_deref())?,
            created_by: actor.user.clone(),
            created_at: now,
            expires_at: expiry(now, hours)?,
        };
        let created = self.store.create_announcement(new).await?;
        self.record_server(
            actor.into(),
            AuditAction::AnnouncementCreated,
            format!("announcement {}: {}", created.id, created.title),
        )
        .await?;
        Ok(created)
    }

    /// Announcements that have not expired, newest first, those older than `before` when set. The route decides who
    /// may read them.
    pub async fn list_announcements(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Announcement>> {
        let now = self.clock.now();
        self.store
            .list_announcements(before, limit, Some(now))
            .await
    }

    /// Every announcement, expired ones included, newest first. Server administrators only.
    pub async fn list_all_announcements(
        &self,
        actor: &Identity,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Announcement>> {
        self.require_server_admin(actor).await?;
        self.store.list_announcements(before, limit, None).await
    }

    /// One announcement; an expired one only for a server administrator.
    pub async fn announcement(&self, actor: &Identity, id: i64) -> Result<Announcement> {
        let found = self
            .store
            .announcement(id)
            .await?
            .ok_or(PynError::AnnouncementNotFound(id))?;
        if found.is_expired(self.clock.now()) && !self.is_server_admin(actor).await? {
            return Err(PynError::AnnouncementNotFound(id));
        }
        Ok(found)
    }

    /// Edits an announcement: its title, body, link or expiry, the last counted from now. Server administrators only.
    pub async fn update_announcement(
        &self,
        actor: &Identity,
        id: i64,
        change: AnnouncementChange,
    ) -> Result<Announcement> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let now = self.clock.now();
        let edit = AnnouncementEdit {
            title: change.title.as_deref().map(validate_title).transpose()?,
            body: change
                .body
                .map(|b| validate_body(b.as_deref()))
                .transpose()?,
            link: change
                .link
                .map(|l| validate_link(l.as_deref()))
                .transpose()?,
            expires_at: change
                .expires_in_hours
                .map(|h| expiry(now, h))
                .transpose()?,
        };
        let updated = self
            .store
            .update_announcement(id, &edit)
            .await?
            .ok_or(PynError::AnnouncementNotFound(id))?;
        self.record_server(
            actor.into(),
            AuditAction::AnnouncementUpdated,
            format!("announcement {}: {}", updated.id, updated.title),
        )
        .await?;
        Ok(updated)
    }

    /// Removes an announcement. Server administrators only.
    pub async fn delete_announcement(&self, actor: &Identity, id: i64) -> Result<()> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let removed = self
            .store
            .delete_announcement(id)
            .await?
            .ok_or(PynError::AnnouncementNotFound(id))?;
        self.record_server(
            actor.into(),
            AuditAction::AnnouncementDeleted,
            format!("announcement {}: {}", removed.id, removed.title),
        )
        .await
    }
}
