//! Stars as a viewer may see them: the count and the caller's own mark come with a repository the viewer can read.

use super::*;
use crate::paging::{cut, older_than, parse_time_cursor, time_cursor};

/// Starred repositories with the viewer's role and when, and the cursor of the next page.
pub type StarredPage = (
    Vec<(RepoRecord, Option<Role>, chrono::DateTime<chrono::Utc>)>,
    Option<String>,
);

/// A repository's star count and whether the viewer starred it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarState {
    pub count: u64,
    pub starred: bool,
}

impl Repositories {
    /// The count of a repository the caller already holds, and `viewer`'s own mark.
    pub async fn star_state(
        &self,
        record: &RepoRecord,
        viewer: Option<&UserId>,
    ) -> Result<StarState> {
        let starred = match viewer {
            Some(user) => self.access.is_starred(&record.id, user).await?,
            None => false,
        };
        Ok(StarState {
            count: self.access.star_count(&record.id).await?,
            starred,
        })
    }

    /// Stars or unstars `owner/name` for a signed-in full-scope actor who may read it; starring twice is not an error.
    pub async fn set_star(
        &self,
        actor: &Identity,
        owner: &str,
        name: &str,
        on: bool,
    ) -> Result<(RepoRecord, StarState)> {
        actor.require_full_scope()?;
        let (open, _) = self.open_visible(owner, name, Some(actor)).await?;
        self.access.set_star(actor, &open.record.id, on).await?;
        let state = self.star_state(&open.record, Some(&actor.user)).await?;
        Ok((open.record, state))
    }

    /// One page of the repositories `user` starred that `viewer` may see, newest first, after the `before` cursor, each
    /// with the viewer's role and when it was starred, and the cursor of the next page.
    pub async fn starred_visible_to(
        &self,
        user: &UserId,
        viewer: Option<&Identity>,
        before: Option<&str>,
        limit: usize,
    ) -> Result<StarredPage> {
        let before = before.map(parse_time_cursor).transpose()?;
        let mut seen = Vec::new();
        for (id, at) in self.access.starred_by(user).await? {
            if before.as_ref().is_some_and(|c| !older_than(at, &id, c)) {
                continue;
            }
            let Some(record) = self.meta.get_repo(&id).await? else {
                continue;
            };
            if self.principal_for(&record, viewer).await?.is_some() {
                seen.push((record, at));
                if seen.len() > limit.max(1) {
                    break;
                }
            }
        }
        let (seen, next) = cut(seen, limit, |(r, at)| time_cursor(*at, &r.id));
        let mut out = Vec::with_capacity(seen.len());
        for (record, at) in seen {
            let role = self.access.role_for(&record.id, viewer).await?;
            out.push((record, role, at));
        }
        Ok((out, next))
    }

    /// How many repositories `user` starred that `viewer` may see: one read of the stars and one of their records, and
    /// a role check only for a private one.
    pub async fn starred_count_visible_to(
        &self,
        user: &UserId,
        viewer: Option<&Identity>,
    ) -> Result<u64> {
        let ids: Vec<crate::RepoId> = self
            .access
            .starred_by(user)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let mut count = 0;
        for record in self.meta.repos_by_id(&ids).await? {
            if record.visibility == Visibility::Public
                || self.principal_for(&record, viewer).await?.is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }
}
