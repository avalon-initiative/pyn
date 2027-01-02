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
        let asked: Vec<_> = repos
            .iter()
            .map(|(repo, owner)| (user.clone(), repo.clone(), owner.clone()))
            .collect();
        self.roles_of(&asked).await
    }

    /// `role_in` for each `(user, repository, owner)`, in order, in a fixed number of reads.
    async fn roles_of(&self, asked: &[(UserId, RepoId, UserId)]) -> Result<Vec<Option<Role>>> {
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        let facts = self.store.role_facts_of(asked).await?;
        let registered = self.registry.is_some();
        let mut own: Vec<UserId> = asked
            .iter()
            .filter(|(user, _, owner)| registered && user == owner)
            .map(|(user, _, _)| user.clone())
            .collect();
        own.sort();
        own.dedup();
        if !own.is_empty() {
            let found = self.store.owner_profiles(&own).await?;
            let mut accounts = found.into_iter();
            own.retain(|_| {
                let account = accounts.next().flatten();
                account.is_none_or(|(a, _)| a.kind != AccountKind::Org)
            });
        }
        Ok(facts
            .into_iter()
            .zip(asked)
            .map(|(mut f, (user, _, owner))| {
                if !registered {
                    f.org_role = None;
                }
                f.resolve(owner == user && own.binary_search(user).is_ok())
                    .map(|(role, _)| role)
            })
            .collect())
    }

    /// The `(user, repository, owner)` triples of `asked` whose role grants anything there.
    pub(crate) async fn holding_roles(
        &self,
        asked: Vec<(UserId, RepoId, UserId)>,
    ) -> Result<BTreeSet<(RepoId, UserId)>> {
        let roles = self.roles_of(&asked).await?;
        let ids: Vec<RepoId> = asked.iter().map(|(_, repo, _)| repo.clone()).collect();
        let definitions = self.store.role_definitions_many(&ids).await?;
        Ok(asked
            .into_iter()
            .zip(roles)
            .zip(definitions)
            .filter(|((_, role), d)| role.is_some_and(|r| !d.get(r).is_empty()))
            .map(|(((user, repo, _), _), _)| (repo, user))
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
