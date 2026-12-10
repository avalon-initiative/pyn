//! One owner's repositories as a given viewer may see them.

use super::*;

impl Repositories {
    /// The repositories `owner` owns that the viewer may know about, by the same rule as `open_visible`
    /// (public, or the viewer holds a role), each with the viewer's role. Works without an identity.
    pub async fn visible_to(
        &self,
        owner: &UserId,
        who: Option<&Identity>,
    ) -> Result<Vec<(RepoRecord, Option<Role>)>> {
        let records = self.meta.list_repos(Some(owner)).await?;
        let known = self.only_known(records, who).await?;
        self.with_roles(known, who).await
    }

    /// One page of `visible_to`, ordered by address strictly after `after` (`owner/name`), with the next cursor.
    pub async fn visible_page(
        &self,
        owner: &UserId,
        who: Option<&Identity>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<(RepoRecord, Option<Role>)>, Option<String>)> {
        let after = after.map(repo_cursor).transpose()?;
        let mut records = self.meta.list_repos(Some(owner)).await?;
        records.retain(|r| {
            after
                .as_ref()
                .is_none_or(|(o, n)| (r.owner.as_str(), r.name.as_str()) > (o.as_str(), *n))
        });
        records.sort_by(|a, b| a.name.cmp(&b.name));
        let known = self.only_known(records, who).await?;
        let (found, next) = cut(known, limit, RepoRecord::address);
        Ok((self.with_roles(found, who).await?, next))
    }

    async fn only_known(
        &self,
        records: Vec<RepoRecord>,
        who: Option<&Identity>,
    ) -> Result<Vec<RepoRecord>> {
        let held = self.principals_for(&records, who).await?;
        Ok(records
            .into_iter()
            .zip(held)
            .filter_map(|(r, p)| p.map(|_| r))
            .collect())
    }
}
