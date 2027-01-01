//! Who an issue caller is here, and what issue operations ask of accounts.

use chrono::Duration;

use super::*;
use crate::issue::{IssueCaller, IssueHost, IssueRights, IssueWrite};
use crate::profile::{OwnerProfile, Profile};
use crate::pull::PullRequest;

const ISSUE_WINDOW: Duration = Duration::hours(1);

impl AccessService {
    /// `principal` is what the repository was opened with. A token reads as team, and writes, only with its issues
    /// grant in a repository it covers; its person's role then decides, not the permissions the token carries.
    pub async fn issue_caller(
        &self,
        repo: &RepoId,
        owner: &UserId,
        who: Option<&Identity>,
        principal: Principal,
    ) -> Result<IssueCaller> {
        let Some(who) = who else {
            return Ok(IssueCaller {
                who: None,
                rights: IssueRights::default(),
                may_write: false,
            });
        };
        let holds = |level| {
            who.covers_repo(repo, owner)
                && who
                    .require_grant(GrantNeed::new(TokenResource::Issues, level))
                    .is_ok()
        };
        let blocked = principal.require_unblocked().is_err();
        let role = match &who.credential {
            _ if blocked => BTreeSet::new(),
            Credential::Token(_) if holds(GrantLevel::Read) => {
                self.role_permissions(repo, &who.user).await?
            }
            Credential::Token(_) => BTreeSet::new(),
            _ if principal.outsider => BTreeSet::new(),
            _ => principal.permissions.clone(),
        };
        let may_write = holds(GrantLevel::Write);
        Ok(IssueCaller {
            who: Some(principal),
            rights: IssueRights::of(&role),
            may_write,
        })
    }

    /// Unassigns from open issues of `repos` those of `users` whose role there grants nothing. The change that caused it
    /// is already committed, so a failure is only logged.
    pub(super) async fn unassign_roleless(
        &self,
        repos: &[RepoId],
        users: &[UserId],
        actor: Actor<'_>,
    ) {
        if let Err(e) = self.try_unassign(repos, users, actor).await {
            tracing::warn!(error = %e, "issue assignees were not updated");
        }
    }

    async fn try_unassign(
        &self,
        repos: &[RepoId],
        users: &[UserId],
        actor: Actor<'_>,
    ) -> Result<()> {
        let Some(registry) = &self.registry else {
            return Ok(());
        };
        if repos.is_empty() || users.is_empty() {
            return Ok(());
        }
        let issues = registry.issues();
        let found = issues.open_issue_assignments(repos, users).await?;
        let mut owners = BTreeMap::new();
        let mut asked = BTreeSet::new();
        for (repo, _, user) in &found {
            let owner = match owners.get(repo) {
                Some(owner) => UserId::clone(owner),
                None => {
                    let Some(record) = registry.get_repo(repo).await? else {
                        continue;
                    };
                    owners.insert(repo.clone(), record.owner.clone());
                    record.owner
                }
            };
            asked.insert((user.clone(), repo.clone(), owner));
        }
        let kept = self.holding_roles(asked.into_iter().collect()).await?;
        for (repo, number, user) in found {
            // A repository with no record was deleted meanwhile.
            if !owners.contains_key(&repo) || kept.contains(&(repo.clone(), user.clone())) {
                continue;
            }
            let now = self.clock.now();
            match issues
                .unassign_open_issue(&repo, number, &user, actor, now)
                .await
            {
                Ok(()) | Err(PynError::IssueNotFound(_) | PynError::RepoNotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// `unassign_roleless` for one account over every repository of `org`.
    pub(super) async fn unassign_in_org(&self, org: &UserId, user: &UserId, actor: Actor<'_>) {
        let Some(registry) = &self.registry else {
            return;
        };
        match registry.list_repos(Some(org)).await {
            Ok(repos) => {
                let ids: Vec<RepoId> = repos.into_iter().map(|r| r.id).collect();
                self.unassign_roleless(&ids, std::slice::from_ref(user), actor)
                    .await;
            }
            Err(e) => tracing::warn!(%org, error = %e, "issue assignees were not updated"),
        }
    }

    /// Drops the assignees who no longer hold a role in their pull request's repository (`id`, owner).
    pub async fn retain_assigned(
        &self,
        pulls: &mut [(&RepoId, &UserId, &mut PullRequest)],
    ) -> Result<()> {
        let mut asked = BTreeSet::new();
        for (repo, owner, pull) in pulls.iter() {
            for user in &pull.assignees {
                asked.insert((user.clone(), (*repo).clone(), (*owner).clone()));
            }
        }
        let with_role = self.holding_roles(asked.into_iter().collect()).await?;
        for (repo, _, pull) in pulls.iter_mut() {
            pull.assignees
                .retain(|u| with_role.contains(&((*repo).clone(), u.clone())));
        }
        Ok(())
    }

    /// Active accounts that can be assigned (any role), after the name `after`; `query` is a prefix of the account or
    /// visible display name. The caller checks that the asker may assign.
    pub async fn assignable_accounts(
        &self,
        repo: &RepoId,
        query: Option<&str>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<(UserId, Profile)>, Option<String>)> {
        let query = profile::search_term(query)?;
        let names: Vec<UserId> = self.role_holders(repo).await?.into_keys().collect();
        let profiles = self.store.owner_profiles(&names).await?;
        let matches = |text: &str| {
            query
                .as_deref()
                .is_none_or(|q| text.to_lowercase().starts_with(q))
        };
        let found = names
            .into_iter()
            .zip(profiles)
            .filter_map(|(user, found)| match found? {
                (a, OwnerProfile::User(p)) if a.status() == AccountStatus::Active => {
                    Some((user, p.public_view()))
                }
                _ => None,
            })
            .filter(|(user, p)| {
                after.is_none_or(|a| user.as_str() > a)
                    && (matches(user.as_str())
                        || p.fields.display_name.as_deref().is_some_and(matches))
            })
            .collect();
        Ok(crate::paging::cut(
            found,
            limit,
            |(u, _): &(UserId, Profile)| u.to_string(),
        ))
    }
}

#[async_trait]
impl IssueHost for AccessService {
    async fn count_issue_write(&self, user: &UserId, write: IssueWrite, team: bool) -> Result<()> {
        let limits = &self.config.limits;
        let (kind, max) = match (write, team) {
            (IssueWrite::Open, false) => ("open", limits.issues_per_outsider),
            (IssueWrite::Open, true) => ("open", limits.issues_per_member),
            (IssueWrite::Comment, false) => ("comment", limits.comments_per_outsider),
            (IssueWrite::Comment, true) => ("comment", limits.comments_per_member),
            (IssueWrite::Change, false) => ("change", limits.comments_per_outsider),
            (IssueWrite::Change, true) => ("change", limits.comments_per_member),
        };
        if max == 0 {
            return Ok(());
        }
        let key = format!("issue-{kind}:user:{}", bounded_key(user.as_str()));
        self.count_limited(&key, max, ISSUE_WINDOW).await
    }

    async fn holds_role(&self, repo: &RepoId, user: &UserId) -> Result<bool> {
        Ok(!self.role_permissions(repo, user).await?.is_empty())
    }
}
