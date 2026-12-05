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
        let mut starred = self.access.starred_by(user).await?;
        starred.retain(|(id, at)| before.as_ref().is_none_or(|c| older_than(*at, id, c)));
        let mut seen = Vec::new();
        for chunk in starred.chunks(limit.max(1) + 1) {
            let ids: Vec<_> = chunk.iter().map(|(id, _)| id.clone()).collect();
            let mut known = self.known_to(&ids, viewer).await?;
            seen.extend(
                chunk
                    .iter()
                    .filter_map(|(id, at)| known.remove(id).map(|r| (r, *at))),
            );
            if seen.len() > limit.max(1) {
                break;
            }
        }
        let (seen, next) = cut(seen, limit, |(r, at)| time_cursor(*at, &r.id));
        let (records, times): (Vec<_>, Vec<_>) = seen.into_iter().unzip();
        let out = self.with_roles(records, viewer).await?;
        let out = out.into_iter().zip(times);
        Ok((out.map(|((r, role), at)| (r, role, at)).collect(), next))
    }

    /// How many repositories `user` starred that `viewer` may see, in a fixed number of reads.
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
        Ok(self.known_to(&ids, viewer).await?.len() as u64)
    }
}
