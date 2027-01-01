//! A person's own issues and pull requests across the repositories they can read.

use super::*;
use crate::access::{GrantLevel, GrantNeed, TokenResource, needs};
use crate::issue::{ISSUE_PAGE_MAX, Issue, IssueRelation, IssueRepos, IssueState};
use crate::paging::ItemCursor;
use crate::pull::{PullRelation, PullRequest, PullState};

pub(super) const ISSUES_READ: GrantNeed = GrantNeed::new(TokenResource::Issues, GrantLevel::Read);

/// A page of items with their repositories, newest first.
#[derive(Debug)]
pub struct MinePage<T> {
    pub items: Vec<(RepoRecord, T)>,
    pub next_after: Option<String>,
    /// Across every page.
    pub total: u64,
}

impl<T> MinePage<T> {
    fn empty() -> Self {
        Self {
            items: Vec::new(),
            next_after: None,
            total: 0,
        }
    }
}

/// `found` holds one item past the page when more follow.
pub(super) fn page<T>(
    mut found: Vec<(RepoId, T)>,
    limit: usize,
    total: u64,
    records: &HashMap<RepoId, RepoRecord>,
    key: impl Fn(&T) -> (DateTime<Utc>, u64),
) -> MinePage<T> {
    let more = found.len() > limit;
    found.truncate(limit);
    let next_after = found.last().filter(|_| more).map(|(repo, item)| {
        let (at, number) = key(item);
        ItemCursor {
            at,
            repo: repo.clone(),
            number,
        }
        .encode()
    });
    let items = found
        .into_iter()
        .filter_map(|(repo, item)| Some((records.get(&repo)?.clone(), item)))
        .collect();
    MinePage {
        items,
        next_after,
        total,
    }
}

impl Repositories {
    /// Those of `ids` where the repository's own list, which needs `need`, would answer the caller.
    pub(super) async fn listable(
        &self,
        ids: &[RepoId],
        who: Option<&Identity>,
        need: GrantNeed,
    ) -> Result<Vec<(RepoRecord, Principal)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let records = self.meta.repos_by_id(ids).await?;
        let held = self.principals_for(&records, who).await?;
        Ok(records
            .into_iter()
            .zip(held)
            .filter_map(|(r, p)| {
                let p = p?;
                r.ensure_readable().ok()?;
                let public = r.visibility == Visibility::Public;
                let granted = public || who.is_some_and(|w| w.require_grant(need).is_ok());
                (granted && p.require_need(need).is_ok()).then_some((r, p))
            })
            .collect())
    }

    /// Splits the repositories by whether the caller reads internal issues there, as `issue_caller` does for one.
    pub(super) async fn issue_repos(
        &self,
        who: Option<&Identity>,
        listed: &[(RepoRecord, Principal)],
    ) -> Result<IssueRepos> {
        // A token's principal holds the role cut to its grants; team goes by the role itself.
        let roles = match who {
            Some(who) if matches!(who.credential, Credential::Token(_)) => {
                let targets: Vec<_> = listed
                    .iter()
                    .map(|(r, _)| (r.id.clone(), r.owner.clone()))
                    .collect();
                let roles = self.access.permissions_in(&targets, &who.user).await?;
                Some((who, roles.into_iter()))
            }
            _ => None,
        };
        let mut out = IssueRepos::default();
        let mut roles = roles;
        for (record, held) in listed {
            let team = match &mut roles {
                Some((who, roles)) => {
                    let role = roles.next().is_some_and(|r| !r.is_empty());
                    role && who.covers_repo(&record.id, &record.owner)
                        && who.require_grant(ISSUES_READ).is_ok()
                }
                None => !held.outsider && !held.permissions.is_empty(),
            };
            match team {
                true => out.team.push(record.id.clone()),
                false => out.outsider.push(record.id.clone()),
            }
        }
        Ok(out)
    }

    /// The issues assigned to the caller, or to their teams, newest first, after the cursor `after`.
    pub async fn my_issues(
        &self,
        who: &Identity,
        relation: IssueRelation,
        state: Option<IssueState>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MinePage<Issue>> {
        let after = after.map(ItemCursor::parse).transpose()?;
        let limit = limit.clamp(1, ISSUE_PAGE_MAX);
        if matches!(who.credential, Credential::Service(_)) {
            return Ok(MinePage::empty());
        }
        let store = self.meta.issues();
        let (ids, teams) = match relation {
            IssueRelation::Assigned => (store.assigned_issue_repos(&who.user).await?, Vec::new()),
            IssueRelation::TeamAssigned => self.access.teams_with_repos(&who.user).await?,
        };
        let mut listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        let mut readers = BTreeSet::new();
        for (record, _) in &listed {
            if self.access.reads_teams(who, &record.owner).await? {
                readers.insert(record.id.clone());
            }
        }
        if relation == IssueRelation::TeamAssigned {
            listed.retain(|(r, _)| readers.contains(&r.id));
        }
        let repos = self.issue_repos(Some(who), &listed).await?;
        let (after, user) = (after.as_ref(), &who.user);
        let (mut found, total) = match relation {
            IssueRelation::Assigned => (
                store
                    .list_assigned_issues(user, &repos, state, after, limit + 1)
                    .await?,
                store.count_assigned_issues(user, &repos, state).await?,
            ),
            IssueRelation::TeamAssigned => (
                store
                    .list_team_assigned_issues(user, &teams, &repos, state, after, limit + 1)
                    .await?,
                store
                    .count_team_assigned_issues(user, &teams, &repos, state)
                    .await?,
            ),
        };
        let records = listed.into_iter().map(|(r, _)| (r.id.clone(), r)).collect();
        for (_, issue) in found.iter_mut().filter(|(id, _)| !readers.contains(id)) {
            issue.team_assignees.clear();
        }
        Ok(page(found, limit, total, &records, |i| {
            (i.created_at, i.number)
        }))
    }

    /// The pull requests the caller stands in `relation` to, newest first, after the cursor `after`. Review requests
    /// outlive a merge or close, so with no `state` a relation that holds them lists the open ones.
    pub async fn my_pulls(
        &self,
        who: &Identity,
        relation: PullRelation,
        state: Option<PullState>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MinePage<PullRequest>> {
        let after = after.map(ItemCursor::parse).transpose()?;
        let limit = limit.clamp(1, crate::pull::PULL_LIST_MAX);
        let state = state.or((relation != PullRelation::Authored).then_some(PullState::Open));
        if matches!(who.credential, Credential::Service(_)) {
            return Ok(MinePage::empty());
        }
        let store = self.meta.pulls();
        let ids = store.related_pull_repos(&who.user, relation).await?;
        let listed = self.listable(&ids, Some(who), needs::CONTENTS_READ).await?;
        let records: HashMap<_, _> = listed.into_iter().map(|(r, _)| (r.id.clone(), r)).collect();
        let repos: Vec<_> = records.keys().cloned().collect();
        let targets: Vec<_> = records
            .values()
            .map(|r| (r.id.clone(), r.owner.clone()))
            .collect();
        let roles = self.access.permissions_in(&targets, &who.user).await?;
        let assigned_in: Vec<_> = targets
            .into_iter()
            .zip(roles)
            .filter(|(_, role)| !role.is_empty())
            .map(|((id, _), _)| id)
            .collect();
        let mut found = store
            .list_related_pulls(
                &who.user,
                relation,
                &repos,
                &assigned_in,
                state,
                after.as_ref(),
                limit + 1,
            )
            .await?;
        let total = store
            .count_related_pulls(&who.user, relation, &repos, &assigned_in, state)
            .await?;
        let mut held: Vec<_> = found
            .iter_mut()
            .filter_map(|(id, p)| Some((&*id, &records.get(id)?.owner, p)))
            .collect();
        self.access.retain_assigned(&mut held).await?;
        Ok(page(found, limit, total, &records, |p| {
            (p.created_at, p.number)
        }))
    }
}
