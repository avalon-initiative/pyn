//! Who an issue caller is here, and what issue operations ask of accounts.

use chrono::Duration;

use super::*;
use crate::TeamId;
use crate::issue::{AssignedTeam, IssueCaller, IssueHost, IssueRights, IssueWrite};
use crate::profile::{OwnerProfile, Profile};
use crate::pull::PullRequest;

const ISSUE_WINDOW: Duration = Duration::hours(1);
const UNASSIGN_ATTEMPTS: u32 = 3;
const UNASSIGN_RETRY_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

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
                org: self.org_account(owner).await?,
                teams: false,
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
        let teams = !blocked && self.reads_teams(who, owner).await?;
        Ok(IssueCaller {
            who: Some(principal),
            rights: IssueRights::of(&role),
            may_write,
            org: self.org_account(owner).await?,
            teams,
        })
    }

    /// Team names are for members of the organization whose credential may read its teams.
    pub(crate) async fn reads_teams(&self, who: &Identity, org: &UserId) -> Result<bool> {
        Ok(who.require_org_grant(org, ORG_TEAMS_READ).is_ok()
            && self.store.org_role(org, &who.user).await?.is_some())
    }

    /// Repeats `op` a few times before giving up; a record that is gone is final.
    pub(super) async fn retried<T, F>(&self, mut op: impl FnMut() -> F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let mut attempt = 1;
        loop {
            match op().await {
                Err(e)
                    if attempt < UNASSIGN_ATTEMPTS
                        && !matches!(e, PynError::IssueNotFound(_) | PynError::RepoNotFound(_)) =>
                {
                    self.pause.pause(UNASSIGN_RETRY_PAUSE * attempt).await;
                    attempt += 1;
                }
                done => return done,
            }
        }
    }

    /// Unassigns from open issues of `repos` those of `users` whose role there grants nothing. The change that caused it
    /// is already committed, so a failure is only logged and the rest carry on.
    pub(super) async fn unassign_roleless(
        &self,
        repos: &[RepoId],
        users: &[UserId],
        actor: Actor<'_>,
    ) {
        let Some(registry) = &self.registry else {
            return;
        };
        if repos.is_empty() || users.is_empty() {
            return;
        }
        let issues = registry.issues();
        let found = self
            .retried(|| issues.open_issue_assignments(repos, users))
            .await;
        let found = match found {
            Ok(found) => found,
            Err(e) => {
                let (repos, users) = (join(repos.iter()), join(users.iter()));
                tracing::warn!(%repos, %users, error = %e, "issue assignees were not updated");
                return;
            }
        };
        self.remove_roleless(&**registry, found, actor).await;
    }

    /// Makes each of `found` whose role grants nothing leave its open issue, and answers those.
    async fn remove_roleless(
        &self,
        registry: &dyn MetadataStore,
        found: Vec<(RepoId, u64, UserId)>,
        actor: Actor<'_>,
    ) -> Vec<(RepoId, u64, UserId)> {
        let issues = registry.issues();
        let mut removed = Vec::new();
        let mut checked = BTreeMap::new();
        for (repo, number, user) in found {
            let pair = (repo, user);
            if !checked.contains_key(&pair) {
                let lacks = self
                    .retried(|| self.lacks_role(registry, &pair.0, &pair.1))
                    .await;
                checked.insert(pair.clone(), lacks.map_err(|e| e.to_string()));
            }
            let (repo, user) = &pair;
            let failed = match checked.get(&pair) {
                Some(Ok(true)) => {
                    let now = self.clock.now();
                    let done = self
                        .retried(|| issues.unassign_open_issue(repo, number, user, actor, now))
                        .await;
                    match done {
                        Ok(true) => {
                            removed.push((repo.clone(), number, user.clone()));
                            None
                        }
                        Ok(false) => None,
                        Err(PynError::IssueNotFound(_) | PynError::RepoNotFound(_)) => None,
                        Err(e) => Some(e.to_string()),
                    }
                }
                Some(Err(e)) => Some(e.clone()),
                _ => None,
            };
            if let Some(error) = failed {
                tracing::warn!(%repo, issue = number, %user, %error, "issue assignee was not removed");
            }
        }
        removed
    }

    /// Whether `user`'s role in `repo` grants nothing; false for a repository deleted meanwhile.
    async fn lacks_role(
        &self,
        registry: &dyn MetadataStore,
        repo: &RepoId,
        user: &UserId,
    ) -> Result<bool> {
        let Some(record) = registry.get_repo(repo).await? else {
            return Ok(false);
        };
        let asked = vec![(user.clone(), repo.clone(), record.owner)];
        Ok(self.holding_roles(asked).await?.is_empty())
    }

    /// `unassign_roleless` for one account over every repository of `org`.
    pub(super) async fn unassign_in_org(&self, org: &UserId, user: &UserId, actor: Actor<'_>) {
        let Some(registry) = &self.registry else {
            return;
        };
        match self.retried(|| registry.list_repos(Some(org))).await {
            Ok(repos) => {
                let ids: Vec<RepoId> = repos.into_iter().map(|r| r.id).collect();
                self.unassign_roleless(&ids, std::slice::from_ref(user), actor)
                    .await;
            }
            Err(e) => {
                tracing::warn!(%org, %user, error = %e, "issue assignees were not updated");
            }
        }
    }

    /// Unassigns from open issues of `repos`, or only from `number`, the teams without access there, audited; answers
    /// which went. As `unassign_roleless`, a failure is only logged.
    pub(super) async fn unassign_teamless(
        &self,
        repos: &[RepoId],
        number: Option<u64>,
        actor: Actor<'_>,
    ) -> Vec<TeamId> {
        let mut gone = Vec::new();
        let Some(registry) = &self.registry else {
            return gone;
        };
        if repos.is_empty() {
            return gone;
        }
        let issues = registry.issues();
        let found = match self
            .retried(|| issues.open_issue_team_assignments(repos))
            .await
        {
            Ok(found) => found,
            Err(e) => {
                let repos = join(repos.iter());
                tracing::warn!(%repos, error = %e, "issue assignees were not updated");
                return gone;
            }
        };
        for (repo, at, team) in found {
            if number.is_some_and(|n| n != at) {
                continue;
            }
            let done = async {
                let held = self
                    .retried(|| self.assigned_team(&repo, &team.slug))
                    .await?;
                if held.is_some_and(|t| t.id == team.id) {
                    return Ok(false);
                }
                let now = self.clock.now();
                self.retried(|| issues.unassign_open_issue_team(&repo, at, &team.id, actor, now))
                    .await
            }
            .await;
            let slug = &team.slug;
            match done {
                Ok(true) => {
                    let from = match number {
                        Some(_) => "reopened issue",
                        None => "issue",
                    };
                    let detail = format!("team {slug} removed from {from} #{at}: no access");
                    let action = AuditAction::IssueAssigneeRemoved;
                    let audited = self
                        .retried(|| self.record(&repo, actor, action, detail.clone()))
                        .await;
                    if let Err(error) = audited {
                        tracing::warn!(%repo, issue = at, team = %slug, %error, "assignee removal was not audited");
                    }
                    gone.push(team.id);
                }
                Ok(false) | Err(PynError::IssueNotFound(_) | PynError::RepoNotFound(_)) => {}
                Err(error) => {
                    tracing::warn!(%repo, issue = at, team = %slug, %error, "issue assignee was not removed");
                }
            }
        }
        gone
    }

    /// The team of `repo`'s organization holding a role there that grants something.
    async fn assigned_team(&self, repo: &RepoId, slug: &str) -> Result<Option<AssignedTeam>> {
        let Some(registry) = &self.registry else {
            return Ok(None);
        };
        let Some(record) = registry.get_repo(repo).await? else {
            return Ok(None);
        };
        if !self.is_org(&record.owner).await? {
            return Ok(None);
        }
        let Some(MaybeKnown::Known(role)) = self.store.team_role(repo, slug).await? else {
            return Ok(None);
        };
        if self
            .store
            .role_definitions(repo)
            .await?
            .get(role)
            .is_empty()
        {
            return Ok(None);
        }
        let team = self.store.team(&record.owner, slug).await?;
        Ok(team.map(|t| AssignedTeam {
            id: t.id,
            slug: t.slug,
            name: t.name,
        }))
    }

    /// The teams that can be assigned in `repo`, by slug; `query` is a prefix of the slug or name. None for a caller
    /// who does not read teams; the caller checks that the asker may assign.
    pub async fn assignable_teams(
        &self,
        caller: &IssueCaller,
        repo: &RepoId,
        query: Option<&str>,
    ) -> Result<Vec<AssignedTeam>> {
        if !caller.teams {
            return Ok(Vec::new());
        }
        let query = profile::search_term(query)?;
        let matches = |text: &str| {
            query
                .as_deref()
                .is_none_or(|q| text.to_lowercase().starts_with(q))
        };
        let mut out = Vec::new();
        for (slug, _) in self.store.team_grants(repo).await? {
            if let Some(team) = self.assigned_team(repo, &slug).await?
                && (matches(&team.slug) || matches(&team.name))
            {
                out.push(team);
            }
        }
        Ok(out)
    }

    /// The repositories the user's teams hold a role in, and the ids of those teams.
    pub(crate) async fn teams_with_repos(
        &self,
        user: &UserId,
    ) -> Result<(Vec<RepoId>, Vec<TeamId>)> {
        let repos = self.store.team_repos_of(user).await?;
        let mut orgs = BTreeSet::new();
        if let Some(registry) = &self.registry {
            for repo in &repos {
                if let Some(record) = registry.get_repo(repo).await? {
                    orgs.insert(record.owner);
                }
            }
        }
        let mut teams = Vec::new();
        for org in orgs {
            for slug in self.store.teams_of(&org, user).await? {
                if let Some(team) = self.store.team(&org, &slug).await? {
                    teams.push(team.id);
                }
            }
        }
        Ok((repos, teams))
    }

    async fn org_account(&self, owner: &UserId) -> Result<Option<crate::types::AccountId>> {
        let account = self.store.account(owner).await?;
        Ok(account.filter(|a| a.kind == AccountKind::Org).map(|a| a.id))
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

    async fn unassign_reopened(
        &self,
        repo: &RepoId,
        number: u64,
        assignees: &[UserId],
        actor: Actor<'_>,
    ) -> Vec<UserId> {
        let Some(registry) = &self.registry else {
            return Vec::new();
        };
        let found = assignees
            .iter()
            .map(|user| (repo.clone(), number, user.clone()))
            .collect();
        let mut gone = Vec::new();
        for (_, _, user) in self.remove_roleless(&**registry, found, actor).await {
            let detail = format!("{user} removed from reopened issue #{number}: no role");
            let action = AuditAction::IssueAssigneeRemoved;
            let audited = self
                .retried(|| self.record(repo, actor, action, detail.clone()))
                .await;
            if let Err(error) = audited {
                tracing::warn!(%repo, issue = number, %user, %error, "assignee removal was not audited");
            }
            gone.push(user);
        }
        gone
    }

    async fn assignable_team(&self, repo: &RepoId, slug: &str) -> Result<Option<AssignedTeam>> {
        self.assigned_team(repo, slug).await
    }

    async fn unassign_reopened_teams(
        &self,
        repo: &RepoId,
        number: u64,
        actor: Actor<'_>,
    ) -> Vec<TeamId> {
        self.unassign_teamless(std::slice::from_ref(repo), Some(number), actor)
            .await
    }
}
