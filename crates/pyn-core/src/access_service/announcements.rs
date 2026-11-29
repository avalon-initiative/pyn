//! Instance announcements: published and removed by server administrators, read by every signed-in user.

use super::*;
use crate::announcement::{validate_link, validate_title};

impl AccessService {
    /// Publishes an announcement. Server administrators only.
    pub async fn create_announcement(
        &self,
        actor: &Identity,
        title: &str,
        link: Option<&str>,
    ) -> Result<Announcement> {
        actor.require_full_scope()?;
        self.require_server_admin(actor).await?;
        let new = NewAnnouncement {
            title: validate_title(title)?,
            link: validate_link(link)?,
            created_by: actor.user.clone(),
            created_at: self.clock.now(),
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

    /// Announcements newest first, those older than `before` when set. The route decides who may read them.
    pub async fn list_announcements(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Announcement>> {
        self.store.list_announcements(before, limit).await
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
