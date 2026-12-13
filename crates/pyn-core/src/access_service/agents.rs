//! Agent tokens: how one is made, what others are told of one, and the release of its locks when it ends (decisions
//! #2336 and #2340).

use super::*;
use crate::access::{AgentAccess, GrantScope};
use crate::holder::Holder;
use crate::limit_events::AgentRelease;
use crate::types::{Lock, RepoPath};

/// The locks an ended token gave up, collected while the store builds their events.
type Released = Mutex<Vec<(RepoId, RepoPath, Holder)>>;

/// An agent token as an ordinary token of one resource owner, which is all anyone but its account is shown.
struct OrdinaryPart {
    owner: UserId,
    repos: Vec<RepoId>,
}

fn invalid(why: impl Into<String>) -> PynError {
    PynError::InvalidRequest(why.into())
}

impl AccessService {
    /// The grants of a requested agent token. It has no resource owner, so each grant must add something its person
    /// holds in at least one chosen repository; what they may do in each is the ceiling at use time.
    pub(super) async fn agent_grants(
        &self,
        actor: &Identity,
        req: &NewToken,
        access: AgentAccess,
    ) -> Result<BTreeMap<TokenResource, GrantLevel>> {
        if req.name != req.name.trim() || req.name.chars().any(char::is_control) {
            return Err(invalid(
                "an agent's name has no control characters or surrounding spaces",
            ));
        }
        if req.owner != actor.user {
            return Err(invalid(
                "an agent token has no resource owner: it reaches the repositories its account can use",
            ));
        }
        if req.repo_access == RepoAccess::Public {
            return Err(invalid(
                "an agent token reaches selected repositories or all of them, not public",
            ));
        }
        let grants = match access {
            AgentAccess::Full if !req.grants.is_empty() => {
                return Err(invalid("full_access takes no list of permissions"));
            }
            AgentAccess::Full => Self::token_grants(&NewToken {
                grants: TokenRecord::full_grants(),
                ..req.clone()
            })?,
            AgentAccess::Granted => Self::token_grants(req)?,
        };
        if let Some(other) = grants.keys().find(|r| r.scope() != GrantScope::Repository) {
            return Err(invalid(format!(
                "{} is not a repository permission: an agent token takes only those",
                other.as_str()
            )));
        }
        let selected = req.repo_access == RepoAccess::Selected;
        let repos = match selected {
            true => req.repos.clone(),
            false => self.repos_of(&actor.user).await?,
        };
        let mut held = BTreeSet::new();
        for repo in &repos {
            let here = self.principal_in(repo, actor).await?.permissions;
            if selected && here.is_empty() {
                return Err(PynError::Forbidden(Permission::Read));
            }
            held.extend(here);
        }
        // Every repository means the ones still to come too, so having none yet is no reason to refuse.
        if access == AgentAccess::Granted && !repos.is_empty() {
            let somewhere = Principal {
                permissions: held,
                ..Principal::unrestricted(actor.user.clone())
            };
            Self::require_grants_held(&somewhere, &grants)?;
        }
        Ok(grants)
    }

    /// The ordinary tokens an agent token looks like to others, one per resource owner. A repository of another
    /// person's account is in none: no ordinary token could reach it.
    async fn ordinary_parts(&self, record: &TokenRecord) -> Result<Vec<OrdinaryPart>> {
        let whole = |repos| OrdinaryPart {
            owner: record.user.clone(),
            repos,
        };
        let (RepoAccess::Selected, Some(registry)) = (record.repo_access, &self.registry) else {
            return Ok(vec![whole(record.repos.clone())]);
        };
        let mut parts: Vec<OrdinaryPart> = Vec::new();
        for repo in registry.repos_by_id(&record.repos).await? {
            if repo.owner != record.user && !self.is_org(&repo.owner).await? {
                continue;
            }
            match parts.iter_mut().find(|p| p.owner == repo.owner) {
                Some(part) => part.repos.push(repo.id),
                None => parts.push(OrdinaryPart {
                    owner: repo.owner,
                    repos: vec![repo.id],
                }),
            }
        }
        for part in &mut parts {
            part.repos.sort();
        }
        parts.sort_by(|a, b| a.owner.cmp(&b.owner));
        match parts.is_empty() {
            true => Ok(vec![whole(Vec::new())]),
            false => Ok(parts),
        }
    }

    /// `record` as anyone but its account sees it: nothing says it is an agent's.
    pub(super) async fn token_for_others(&self, record: TokenRecord) -> Result<TokenRecord> {
        Ok(self.tokens_for_others(&record).await?.swap_remove(0))
    }

    /// `token_for_others` for each resource owner, for the logs of its repositories. Never empty.
    pub(super) async fn tokens_for_others(&self, record: &TokenRecord) -> Result<Vec<TokenRecord>> {
        if record.agent.is_none() {
            return Ok(vec![record.clone()]);
        }
        Ok(self
            .ordinary_parts(record)
            .await?
            .into_iter()
            .map(|part| TokenRecord {
                owner: part.owner,
                repos: part.repos,
                agent: None,
                ..record.clone()
            })
            .collect())
    }

    /// Builds `lock.released` for each lock released with an agent token, noting it in `released`.
    pub(super) fn agent_release_event<'a>(
        &'a self,
        released: &'a Released,
    ) -> impl Fn(AgentRelease<'_>) -> Result<EventDraft> + Send + Sync + 'a {
        move |r| {
            let Lock { path, holder, .. } = r.lock;
            released
                .locked()
                .push((r.repo_id.clone(), path.clone(), holder.clone()));
            self.draft(DomainEvent::LockReleased {
                owner: r.owner.clone(),
                owner_id: r.owner_id.clone(),
                repo: r.repo.to_string(),
                repo_id: r.repo_id.clone(),
                path: path.clone(),
                holder: holder.account().clone(),
                reason: None,
                acting_admin: None,
            })
        }
    }

    /// Records the releases under whoever ended the token, as their release of the account's lock.
    pub(super) async fn record_agent_releases(
        &self,
        by: Actor<'_>,
        released: Released,
    ) -> Result<()> {
        let Some(store) = &self.audit else {
            return Ok(());
        };
        let released = released
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (repo, path, holder) in released {
            let detail = match holder.account() == by.user {
                true => "released".to_string(),
                false => format!("released {}'s lock", holder.account()),
            };
            let event = NewAuditEvent {
                at: self.clock.now(),
                actor: by.user.clone(),
                acting_admin: by.acting_admin.cloned(),
                action: AuditAction::Release,
                path: Some(path),
                detail,
                times: Default::default(),
            };
            store.record(&AuditScope::Repo(repo), event).await?;
        }
        Ok(())
    }

    /// Releases locks of agent tokens a server of the previous release ended, which knows nothing of them.
    pub async fn release_orphaned_agent_locks(&self) -> Result<u64> {
        let released = Released::default();
        self.store
            .release_orphaned_agent_locks(
                self.clock.now(),
                Some(&self.agent_release_event(&released)),
            )
            .await
    }
}
