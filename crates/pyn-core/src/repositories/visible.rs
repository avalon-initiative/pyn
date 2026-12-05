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
        let held = self.principals_for(&records, who).await?;
        let known = records
            .into_iter()
            .zip(held)
            .filter_map(|(r, p)| p.map(|_| r))
            .collect();
        self.with_roles(known, who).await
    }
}
