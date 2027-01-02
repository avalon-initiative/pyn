//! Milestones an organization shares across its repositories (docs/concepts/issues.md).

use chrono::NaiveDate;

use super::mine::{ISSUES_READ, page};
use super::*;
use crate::access::{GrantLevel, GrantNeed, Identity, RepoAccess, TokenResource};
use crate::audit::AuditScope;
use crate::issue::{
    ISSUE_PAGE_DEFAULT, ISSUE_PAGE_MAX, Issue, IssueHost, IssueRepos, IssueState, IssueWrite,
    Milestone, MilestoneCursor, MilestoneEdit, MilestoneOwner, NewMilestone, validate_due_date,
    validate_milestone_description, validate_milestone_title,
};
use crate::paging::ItemCursor;
use crate::types::AccountId;

const ISSUES_WRITE: GrantNeed = GrantNeed::new(TokenResource::Issues, GrantLevel::Write);

/// What a caller reads of an organization's milestones.
struct Reader {
    org: AccountId,
    owner: MilestoneOwner,
    /// The repositories whose issues are counted and listed.
    repos: IssueRepos,
    /// A member reads every milestone; anyone else those holding an issue they can read.
    member: bool,
}

/// A fine-grained token acts for the organization only if it is the organization's, for every repository.
pub(super) fn org_credential(who: &Identity, org: &UserId, need: GrantNeed) -> Result<()> {
    who.require_org_grant(org, need)?;
    match &who.credential {
        Credential::Token(t)
            if !t.sign_in && t.agent.is_none() && t.repo_access != RepoAccess::All =>
        {
            Err(PynError::GrantRequired(need))
        }
        _ => Ok(()),
    }
}

impl Repositories {
    async fn milestone_reader(&self, who: Option<&Identity>, org: &UserId) -> Result<Reader> {
        let account = self.access.org(org).await?;
        let ids = self.meta.issues().milestoned_repos(&account.id).await?;
        let listed = self.listable(&ids, who, ISSUES_READ).await?;
        let repos = self.issue_repos(who, &listed).await?;
        let member = match who {
            Some(who) if org_credential(who, org, ISSUES_READ).is_ok() => {
                self.access.org_role(org, &who.user).await?.is_some()
            }
            _ => false,
        };
        Ok(Reader {
            owner: MilestoneOwner::Organization(account.id.clone()),
            org: account.id,
            repos,
            member,
        })
    }

    /// `MilestoneNotFound` unless the reader may read it.
    async fn readable_milestone(&self, reader: &Reader, number: u64) -> Result<Milestone> {
        let found = self
            .meta
            .issues()
            .get_milestone(&reader.owner, number, &reader.repos)
            .await?;
        match reader.member || found.open_issues + found.closed_issues > 0 {
            true => Ok(found),
            false => Err(PynError::MilestoneNotFound(number)),
        }
    }

    /// A page, the count across pages, and the page size.
    pub async fn list_org_milestones(
        &self,
        who: Option<&Identity>,
        org: &UserId,
        state: Option<IssueState>,
        after: Option<MilestoneCursor>,
        limit: Option<usize>,
    ) -> Result<(Vec<Milestone>, u64, usize)> {
        let limit = limit.unwrap_or(ISSUE_PAGE_DEFAULT).clamp(1, ISSUE_PAGE_MAX);
        let r = self.milestone_reader(who, org).await?;
        let store = self.meta.issues();
        let found = store
            .list_milestones(&r.owner, state, &r.repos, !r.member, after, limit)
            .await?;
        let total = store
            .count_milestones(&r.owner, state, &r.repos, !r.member)
            .await?;
        Ok((found, total, limit))
    }

    pub async fn get_org_milestone(
        &self,
        who: Option<&Identity>,
        org: &UserId,
        number: u64,
    ) -> Result<Milestone> {
        let reader = self.milestone_reader(who, org).await?;
        self.readable_milestone(&reader, number).await
    }

    /// The issues of the milestone the caller can read, newest first, after the cursor `after`.
    pub async fn org_milestone_issues(
        &self,
        who: Option<&Identity>,
        org: &UserId,
        number: u64,
        state: Option<IssueState>,
        after: Option<&str>,
        limit: Option<usize>,
    ) -> Result<MinePage<Issue>> {
        let after = after.map(ItemCursor::parse).transpose()?;
        let limit = limit.unwrap_or(ISSUE_PAGE_DEFAULT).clamp(1, ISSUE_PAGE_MAX);
        let r = self.milestone_reader(who, org).await?;
        self.readable_milestone(&r, number).await?;
        let store = self.meta.issues();
        let mut found = store
            .list_milestone_issues(&r.org, number, &r.repos, state, after.as_ref(), limit + 1)
            .await?;
        let total = store
            .count_milestone_issues(&r.org, number, &r.repos, state)
            .await?;
        let ids: Vec<_> = found.iter().map(|(id, _)| id.clone()).collect();
        let records = self.meta.repos_by_id(&ids).await?;
        let records = records.into_iter().map(|r| (r.id.clone(), r)).collect();
        let reads_teams = match who {
            Some(who) => self.access.reads_teams(who, org).await?,
            None => false,
        };
        if !reads_teams {
            found.iter_mut().for_each(|(_, i)| i.team_assignees.clear());
        }
        Ok(page(found, limit, total, &records, |i| {
            (i.created_at, i.number)
        }))
    }

    /// Only the organization's owners create, edit, close and delete its milestones.
    async fn manage_org_milestones(
        &self,
        who: &Identity,
        org: &UserId,
        host: &dyn IssueHost,
    ) -> Result<()> {
        org_credential(who, org, ISSUES_WRITE)?;
        self.access.require_org_open(org).await?;
        self.access.require_org_owner(org, &who.user).await?;
        self.access.ensure_owner_writable(org).await?;
        host.count_issue_write(&who.user, IssueWrite::Change, true)
            .await
    }

    async fn audit_org_milestone(
        &self,
        who: &Identity,
        org: &UserId,
        detail: String,
    ) -> Result<()> {
        let entry = self.audit_entry(who.into(), AuditAction::OrgMilestoneChanged, detail);
        self.audit
            .record(&AuditScope::Org(org.clone()), entry)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_org_milestone(
        &self,
        who: &Identity,
        org: &UserId,
        title: &str,
        description: String,
        due_on: Option<NaiveDate>,
        host: &dyn IssueHost,
    ) -> Result<Milestone> {
        let title = validate_milestone_title(title)?;
        validate_milestone_description(&description)?;
        due_on.map_or(Ok(()), validate_due_date)?;
        self.manage_org_milestones(who, org, host).await?;
        let account = self.access.org(org).await?;
        let new = NewMilestone {
            title,
            description,
            due_on,
            now: self.clock.now(),
        };
        let owner = MilestoneOwner::Organization(account.id);
        let made = self
            .meta
            .issues()
            .create_milestone(&owner, new, who.into())
            .await;
        if made.is_err() {
            // An organization deleted meanwhile is reported as such.
            self.access.org(org).await?;
        }
        let made = made?;
        let detail = format!("milestone {} created: {}", made.number, made.title);
        self.audit_org_milestone(who, org, detail).await?;
        Ok(made)
    }

    /// Edits, closes or reopens.
    pub async fn edit_org_milestone(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        mut edit: MilestoneEdit,
        host: &dyn IssueHost,
    ) -> Result<Milestone> {
        if let Some(title) = edit.title.take() {
            edit.title = Some(validate_milestone_title(&title)?);
        }
        if let Some(text) = &edit.description {
            validate_milestone_description(text)?;
        }
        edit.due_on.flatten().map_or(Ok(()), validate_due_date)?;
        self.manage_org_milestones(who, org, host).await?;
        let r = self.milestone_reader(Some(who), org).await?;
        let (before, after) = self
            .meta
            .issues()
            .edit_milestone(
                &r.owner,
                number,
                edit,
                who.into(),
                self.clock.now(),
                &r.repos,
            )
            .await?;
        if let Some(verb) = before.change_to(&after) {
            let detail = format!("milestone {number} {verb}: {}", after.title);
            self.audit_org_milestone(who, org, detail).await?;
        }
        Ok(after)
    }

    pub async fn delete_org_milestone(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        self.manage_org_milestones(who, org, host).await?;
        let r = self.milestone_reader(Some(who), org).await?;
        let title = self.readable_milestone(&r, number).await?.title;
        self.meta
            .issues()
            .delete_milestone(&r.owner, number, who.into(), self.clock.now())
            .await?;
        let detail = format!("milestone {number} deleted: {title}");
        self.audit_org_milestone(who, org, detail).await
    }
}
