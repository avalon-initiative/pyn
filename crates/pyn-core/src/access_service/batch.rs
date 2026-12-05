//! The role, star and watch reads of many repositories at once, for listings.

use std::collections::BTreeSet;

use super::*;

/// What decides a user's role in one repository.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoleFacts {
    pub direct: Option<Role>,
    pub team: Option<Role>,
    /// The user's role in the organization that owns the repository.
    pub org_role: Option<OrgRole>,
    pub base: Option<Role>,
}

/// A repository's star and watch counts, and the viewer's own marks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SocialFacts {
    pub stars: u64,
    pub starred: bool,
    pub watch: Option<WatchLevel>,
    pub watchers: u64,
}

impl RoleFacts {
    /// The strongest role and its source; `own` when the repository is in the user's own namespace.
    pub(super) fn resolve(self, own: bool) -> Option<(Role, RoleSource)> {
        let mut best = None;
        if let Some(role) = self.direct {
            best = stronger(best, (role, RoleSource::Direct));
        }
        if best.is_some_and(|(role, _)| role == Role::Admin) {
            return best;
        }
        if let Some(role) = self.team {
            best = stronger(best, (role, RoleSource::Team));
        }
        if own {
            return stronger(best, (Role::Admin, RoleSource::Direct));
        }
        match self.org_role {
            Some(OrgRole::Owner) => best = stronger(best, (Role::Admin, RoleSource::OrgOwner)),
            Some(_) => {}
            None => return best,
        }
        if let Some(role) = self.base {
            best = stronger(best, (role, RoleSource::Base));
        }
        best
    }
}

impl AccessService {
    /// `role_in` for each `(repository, owner)`, in order, in a fixed number of reads.
    pub(crate) async fn roles_in(
        &self,
        repos: &[(RepoId, UserId)],
        user: &UserId,
    ) -> Result<Vec<Option<Role>>> {
        if repos.is_empty() {
            return Ok(Vec::new());
        }
        let facts = self.store.role_facts(user, repos).await?;
        let registered = self.registry.is_some();
        let own_namespace =
            registered && repos.iter().any(|(_, o)| o == user) && !self.is_org(user).await?;
        Ok(facts
            .into_iter()
            .zip(repos)
            .map(|(mut f, (_, owner))| {
                if !registered {
                    f.org_role = None;
                }
                f.resolve(own_namespace && owner == user)
                    .map(|(role, _)| role)
            })
            .collect())
    }

    /// `role_permissions` for each `(repository, owner)`, in order.
    pub(crate) async fn permissions_in(
        &self,
        repos: &[(RepoId, UserId)],
        user: &UserId,
    ) -> Result<Vec<BTreeSet<Permission>>> {
        let roles = self.roles_in(repos, user).await?;
        let ids: Vec<RepoId> = repos.iter().map(|(id, _)| id.clone()).collect();
        let definitions = self.store.role_definitions_many(&ids).await?;
        Ok(roles
            .into_iter()
            .zip(definitions)
            .map(|(role, d)| role.map(|r| d.get(r).clone()).unwrap_or_default())
            .collect())
    }

    pub(crate) async fn social_facts(
        &self,
        repos: &[RepoId],
        viewer: Option<&UserId>,
    ) -> Result<Vec<SocialFacts>> {
        self.store.social_facts(repos, viewer).await
    }

    /// The account id of each owner, in order, read together where the account exists.
    pub(crate) async fn account_ids(&self, owners: &[UserId]) -> Result<Vec<AccountId>> {
        let found = self.store.owner_profiles(owners).await?;
        let mut out = Vec::with_capacity(owners.len());
        for (owner, found) in owners.iter().zip(found) {
            out.push(match found {
                Some((account, _)) => account.id,
                None => self.account_id(owner).await?,
            });
        }
        Ok(out)
    }
}
