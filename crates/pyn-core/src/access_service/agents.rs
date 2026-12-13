//! Agent tokens: how one is made, what others are told of one, and the release of its locks when it ends.

use super::*;
use crate::access::{AgentAccess, GrantScope};
use crate::limit_events::AgentRelease;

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

    /// Builds `lock.released` for each lock released with an agent token. Like a lapsed lease, it leaves no audit entry.
    pub(super) fn agent_release_event(
        &self,
    ) -> impl Fn(AgentRelease<'_>) -> Result<EventDraft> + Send + Sync + '_ {
        move |r| {
            self.draft(DomainEvent::LockReleased {
                owner: r.owner.clone(),
                owner_id: r.owner_id.clone(),
                repo: r.repo.to_string(),
                repo_id: r.repo_id.clone(),
                path: r.lock.path.clone(),
                holder: r.lock.holder.account().clone(),
                reason: None,
                acting_admin: None,
            })
        }
    }

    /// Releases locks of agent tokens a server of the previous release ended, which knows nothing of them.
    pub async fn release_orphaned_agent_locks(&self) -> Result<u64> {
        self.store
            .release_orphaned_agent_locks(self.clock.now(), Some(&self.agent_release_event()))
            .await
    }
}
