//! Issues: who may open, comment, edit, close, label and assign (docs/concepts/issues.md).

use super::RepoService;
use crate::access::{Permission, Principal};
use crate::audit::{Actor, AuditAction, AuditScope, NewAuditEvent};
use crate::error::{PynError, Result};
use crate::issue::{
    CloseReason, ISSUE_ASSIGNEES_MAX, ISSUE_LABELS_MAX, ISSUE_PAGE_DEFAULT, ISSUE_PAGE_MAX, Issue,
    IssueCaller, IssueComment, IssueEdit, IssueEvent, IssueEventKind, IssueFilter, IssueHost,
    IssueOpeners, IssueRepos, IssueRights, IssueState, IssueStateChange, IssueStore, IssueType,
    IssueVisibility, IssueWrite, Label, LabelEdit, Milestone, MilestoneCursor, MilestoneEdit,
    MilestoneOwner, MilestoneScope, NewIssue, NewIssueComment, NewLabel, NewMilestone,
    validate_due_date, validate_issue_body, validate_issue_title, validate_label_color,
    validate_label_description, validate_label_name, validate_milestone_description,
    validate_milestone_title,
};
use crate::types::UserId;

#[derive(Debug, Clone, Default)]
pub struct OpenIssue {
    pub title: String,
    pub body: String,
    /// The template's, or `issue`, when `None`.
    pub issue_type: Option<IssueType>,
    /// Team only.
    pub internal: bool,
    /// The file name of a template whose labels, assignees and type apply.
    pub template: Option<String>,
    /// Label names, replacing the template's; for who may label.
    pub labels: Option<Vec<String>>,
    /// Replacing the template's; for who may assign.
    pub assignees: Option<Vec<String>>,
}

fn page(limit: Option<usize>) -> usize {
    limit.unwrap_or(ISSUE_PAGE_DEFAULT).clamp(1, ISSUE_PAGE_MAX)
}

fn visibility(internal: bool) -> IssueVisibility {
    match internal {
        true => IssueVisibility::Internal,
        false => IssueVisibility::Public,
    }
}

fn forbidden() -> PynError {
    PynError::Forbidden(Permission::Checkin)
}

fn comment_body(body: &str) -> Result<()> {
    if body.trim().is_empty() {
        return Err(PynError::InvalidRequest("a comment needs a body".into()));
    }
    validate_issue_body(body)
}

fn require_triage(caller: &IssueCaller) -> Result<()> {
    caller.rights.triage.then_some(()).ok_or_else(forbidden)
}

fn require_labels(caller: &IssueCaller) -> Result<()> {
    caller
        .rights
        .labels
        .then_some(())
        .ok_or(PynError::Forbidden(Permission::EditPolicy))
}

impl RepoService {
    fn issues(&self) -> &dyn IssueStore {
        self.meta.issues()
    }

    fn milestone_owner(&self) -> MilestoneOwner {
        MilestoneOwner::Repository(self.repo.clone())
    }

    fn milestone_readers(&self, caller: &IssueCaller) -> IssueRepos {
        IssueRepos::one(&self.repo, caller.rights.viewer())
    }

    pub async fn get_issue(&self, caller: &IssueCaller, number: u64) -> Result<Issue> {
        self.issues()
            .get_issue(&self.repo, number, caller.rights.viewer())
            .await?
            .map(|i| caller.shown(i))
            .ok_or(PynError::IssueNotFound(number))
    }

    /// A page newest first, the count across pages, and the page size.
    pub async fn list_issues(
        &self,
        caller: &IssueCaller,
        filter: &IssueFilter,
        before: Option<u64>,
        limit: Option<usize>,
    ) -> Result<(Vec<Issue>, u64, usize)> {
        let limit = page(limit);
        let viewer = caller.rights.viewer();
        let issues = self
            .issues()
            .list_issues(&self.repo, filter, viewer, before, limit)
            .await?;
        let total = self
            .issues()
            .count_issues(&self.repo, filter, viewer)
            .await?;
        let issues = issues.into_iter().map(|i| caller.shown(i)).collect();
        Ok((issues, total, limit))
    }

    pub async fn issue_comments(
        &self,
        caller: &IssueCaller,
        number: u64,
        after: Option<u64>,
        limit: Option<usize>,
    ) -> Result<(Vec<IssueComment>, usize)> {
        let limit = page(limit);
        let comments = self
            .issues()
            .list_issue_comments(&self.repo, number, caller.rights.viewer(), after, limit)
            .await?;
        Ok((comments, limit))
    }

    pub async fn issue_timeline(
        &self,
        caller: &IssueCaller,
        number: u64,
        after: Option<u64>,
        limit: Option<usize>,
    ) -> Result<(Vec<IssueEvent>, usize)> {
        let limit = page(limit);
        let mut events = Vec::new();
        let mut after = after;
        // Hidden events are skipped without shortening the page.
        loop {
            let found = self
                .issues()
                .issue_events(&self.repo, number, caller.rights.viewer(), after, limit)
                .await?;
            let more = found.len() == limit;
            after = found.last().map(|e| e.id);
            events.extend(found.into_iter().filter(|e| {
                caller.teams
                    || !matches!(
                        e.kind,
                        IssueEventKind::TeamAssigned | IssueEventKind::TeamUnassigned
                    )
            }));
            if !more || events.len() >= limit {
                break;
            }
        }
        events.truncate(limit);
        Ok((events, limit))
    }

    /// Refuses an account the repository's setting keeps from opening and commenting.
    async fn require_contributor(&self, caller: &IssueCaller) -> Result<()> {
        match self.issues().issue_openers(&self.repo).await? {
            IssueOpeners::Everyone => Ok(()),
            IssueOpeners::Members if caller.rights.team => Ok(()),
            IssueOpeners::Members => Err(PynError::IssuesRestricted(
                "only people with a role here may open issues and comment".into(),
            )),
            IssueOpeners::Nobody => Err(PynError::IssuesRestricted(
                "opening issues and commenting is turned off here".into(),
            )),
        }
    }

    fn require_team_for_internal(caller: &IssueCaller, internal: bool) -> Result<()> {
        match internal && !caller.rights.team {
            true => Err(PynError::IssuesRestricted(
                "only people with a role here write internal issues and comments".into(),
            )),
            false => Ok(()),
        }
    }

    pub async fn open_issue(
        &self,
        caller: &IssueCaller,
        req: OpenIssue,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (who, actor) = caller.writer()?;
        self.ensure_writable().await?;
        self.require_contributor(caller).await?;
        Self::require_team_for_internal(caller, req.internal)?;
        let title = validate_issue_title(&req.title)?;
        validate_issue_body(&req.body)?;
        if req.labels.is_some() || req.assignees.is_some() {
            require_triage(caller)?;
        }
        let asked = |list: &Option<Vec<String>>, max: usize, what: &str| match list {
            Some(l) if l.len() > max => Err(PynError::InvalidRequest(format!(
                "an issue takes at most {max} {what}"
            ))),
            _ => Ok(()),
        };
        asked(&req.labels, ISSUE_LABELS_MAX, "labels")?;
        asked(&req.assignees, ISSUE_ASSIGNEES_MAX, "assignees")?;
        host.count_issue_write(&who.user, IssueWrite::Open, caller.rights.team)
            .await?;
        let template = match &req.template {
            Some(id) => Some(
                self.read_templates(Some(id))
                    .await?
                    .templates
                    .pop()
                    .ok_or_else(|| {
                        PynError::InvalidRequest(format!("there is no issue template {id}"))
                    })?,
            ),
            None => None,
        };
        let (mut labels, mut assignees, mut issue_type) = (Vec::new(), Vec::new(), req.issue_type);
        if let Some(t) = template {
            (labels, assignees) = (t.labels, t.assignees);
            issue_type = issue_type.or(t.issue_type);
        }
        let labels = self.known_labels(&req.labels.unwrap_or(labels)).await?;
        let assignees = self
            .with_role(&req.assignees.unwrap_or(assignees), host)
            .await?;
        let mut issue = self
            .issues()
            .create_issue(
                &self.repo,
                NewIssue {
                    title,
                    body: req.body,
                    issue_type: issue_type.unwrap_or_default(),
                    visibility: visibility(req.internal),
                    author: who.user.clone(),
                    acting_admin: who.acting_admin.clone(),
                    now: self.clock.now(),
                    labels,
                    assignees,
                },
            )
            .await?;
        // A role removed since the check above may have swept before this write.
        // Best effort: the issue exists, so an error here would have the caller open it again.
        for user in issue.assignees.clone() {
            let removed = match host.holds_role(&self.repo, &user).await {
                Ok(true) => continue,
                Ok(false) => {
                    self.issues()
                        .set_issue_assignee(
                            &self.repo,
                            issue.number,
                            &user,
                            false,
                            actor,
                            self.clock.now(),
                            caller.rights.viewer(),
                        )
                        .await
                }
                Err(e) => Err(e),
            };
            match removed {
                Ok(updated) => issue = updated,
                Err(error) => {
                    tracing::warn!(repo = %self.repo, issue = issue.number, %user, %error, "issue assignee was not checked again");
                }
            }
        }
        Ok(caller.shown(issue))
    }

    /// The ids of the labels of these names, whatever their case; the rest are passed over.
    async fn known_labels(&self, names: &[String]) -> Result<Vec<u64>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let labels = self.issues().list_labels(&self.repo).await?;
        let mut ids = Vec::new();
        for name in names.iter().map(|n| n.to_lowercase()) {
            if let Some(l) = labels.iter().find(|l| l.name.to_lowercase() == name)
                && !ids.contains(&l.id)
            {
                ids.push(l.id);
            }
        }
        Ok(ids)
    }

    /// Those of `names` with a role here, each once.
    async fn with_role(&self, names: &[String], host: &dyn IssueHost) -> Result<Vec<UserId>> {
        let mut out: Vec<UserId> = Vec::new();
        for name in names.iter().filter(|n| !n.chars().any(char::is_control)) {
            let user = UserId::new(name.as_str());
            if !out.contains(&user) && host.holds_role(&self.repo, &user).await? {
                out.push(user);
            }
        }
        Ok(out)
    }

    /// The author of the issue, or whoever may triage.
    async fn require_own_or_triage(&self, caller: &IssueCaller, number: u64) -> Result<()> {
        if caller.rights.triage {
            return Ok(());
        }
        let (who, _) = caller.writer()?;
        match self
            .issues()
            .is_issue_author(&self.repo, number, None, &who.user)
            .await?
        {
            true => Ok(()),
            false => Err(forbidden()),
        }
    }

    /// Visibility is changed by triage only.
    pub async fn edit_issue(
        &self,
        caller: &IssueCaller,
        number: u64,
        mut edit: IssueEdit,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (who, actor) = caller.writer()?;
        self.ensure_writable().await?;
        let issue = self.get_issue(caller, number).await?;
        self.require_own_or_triage(caller, number).await?;
        if edit.visibility.is_some_and(|v| v != issue.visibility) {
            require_triage(caller)?;
        }
        let text = edit.title.is_some() || edit.body.is_some() || edit.issue_type.is_some();
        if text && !caller.rights.triage {
            self.require_contributor(caller).await?;
        }
        if let Some(title) = edit.title.take() {
            edit.title = Some(validate_issue_title(&title)?);
        }
        if let Some(body) = &edit.body {
            validate_issue_body(body)?;
        }
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        self.issues()
            .edit_issue(
                &self.repo,
                number,
                edit,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await
            .map(|i| caller.shown(i))
    }

    /// A role or access may have gone while the issue was closed.
    pub(crate) async fn clean_reopened(
        &self,
        issue: &mut Issue,
        actor: Actor<'_>,
        host: &dyn IssueHost,
    ) {
        if !issue.assignees.is_empty() {
            let gone = host
                .unassign_reopened(&self.repo, issue.number, &issue.assignees, actor)
                .await;
            issue.assignees.retain(|user| !gone.contains(user));
        }
        let gone = host
            .unassign_reopened_teams(&self.repo, issue.number, actor)
            .await;
        issue.team_assignees.retain(|team| !gone.contains(&team.id));
    }

    /// Closes with `reason`, or reopens without one.
    pub async fn set_issue_state(
        &self,
        caller: &IssueCaller,
        number: u64,
        reason: Option<CloseReason>,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (who, actor) = caller.writer()?;
        self.ensure_writable().await?;
        self.get_issue(caller, number).await?;
        self.require_own_or_triage(caller, number).await?;
        let change = match (reason, caller.rights.triage) {
            (Some(r), true) => IssueStateChange::Close(r),
            (Some(r), false) => IssueStateChange::CloseOwn(r),
            (None, true) => IssueStateChange::Reopen,
            (None, false) => IssueStateChange::ReopenOwn,
        };
        if change == IssueStateChange::ReopenOwn {
            self.require_contributor(caller).await?;
        }
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        let mut issue = self
            .issues()
            .set_issue_state(
                &self.repo,
                number,
                change,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await?;
        if reason.is_none() {
            self.clean_reopened(&mut issue, actor, host).await;
        }
        Ok(caller.shown(issue))
    }

    pub async fn comment_issue(
        &self,
        caller: &IssueCaller,
        number: u64,
        body: String,
        internal: bool,
        host: &dyn IssueHost,
    ) -> Result<IssueComment> {
        let (who, _) = caller.writer()?;
        self.ensure_writable().await?;
        self.get_issue(caller, number).await?;
        self.require_contributor(caller).await?;
        Self::require_team_for_internal(caller, internal)?;
        comment_body(&body)?;
        host.count_issue_write(&who.user, IssueWrite::Comment, caller.rights.team)
            .await?;
        self.issues()
            .add_issue_comment(
                &self.repo,
                number,
                NewIssueComment {
                    author: who.user.clone(),
                    acting_admin: who.acting_admin.clone(),
                    body,
                    visibility: visibility(internal),
                    now: self.clock.now(),
                },
                caller.rights.viewer(),
            )
            .await
    }

    /// `IssueNotFound` or `IssueCommentNotFound` for what the caller cannot see.
    async fn require_comment(&self, caller: &IssueCaller, number: u64, id: u64) -> Result<()> {
        self.get_issue(caller, number).await?;
        self.issues()
            .get_issue_comment(&self.repo, number, id, caller.rights.viewer())
            .await?
            .map(|_| ())
            .ok_or(PynError::IssueCommentNotFound(id))
    }

    pub async fn edit_issue_comment(
        &self,
        caller: &IssueCaller,
        number: u64,
        id: u64,
        body: &str,
        host: &dyn IssueHost,
    ) -> Result<IssueComment> {
        let (who, _) = caller.writer()?;
        // A comment edit leaves no event to name the administrator.
        if who.acting_admin.is_some() {
            return Err(PynError::AccessSessionNotAllowed);
        }
        self.ensure_writable().await?;
        self.require_comment(caller, number, id).await?;
        let own = self
            .issues()
            .is_issue_author(&self.repo, number, Some(id), &who.user)
            .await?;
        if !own {
            require_triage(caller)?;
            return Err(PynError::IssuesRestricted(
                "only its author edits a comment".into(),
            ));
        }
        if !caller.rights.triage {
            self.require_contributor(caller).await?;
        }
        comment_body(body)?;
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        self.issues()
            .edit_issue_comment(
                &self.repo,
                number,
                id,
                body,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await
    }

    pub async fn delete_issue_comment(
        &self,
        caller: &IssueCaller,
        number: u64,
        id: u64,
    ) -> Result<()> {
        let (_, actor) = caller.writer()?;
        self.ensure_writable().await?;
        self.require_comment(caller, number, id).await?;
        require_triage(caller)?;
        self.issues()
            .delete_issue_comment(
                &self.repo,
                number,
                id,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await
    }

    pub async fn set_issue_label(
        &self,
        caller: &IssueCaller,
        number: u64,
        label: u64,
        on: bool,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (who, actor) = caller.writer()?;
        self.ensure_writable().await?;
        require_triage(caller)?;
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        self.issues()
            .set_issue_label(
                &self.repo,
                number,
                label,
                on,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await
            .map(|i| caller.shown(i))
    }

    /// Who may see the people that can be assigned: whoever may assign.
    pub fn require_assigner(&self, caller: &IssueCaller) -> Result<()> {
        caller.writer()?;
        require_triage(caller)
    }

    /// Only someone with a role can be assigned; anyone can be taken off.
    pub async fn set_issue_assignee(
        &self,
        caller: &IssueCaller,
        number: u64,
        assignee: &UserId,
        on: bool,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (_, actor) = caller.writer()?;
        self.ensure_writable().await?;
        require_triage(caller)?;
        if on && !host.holds_role(&self.repo, assignee).await? {
            return Err(PynError::InvalidRequest(format!(
                "{assignee} has no role here"
            )));
        }
        let set = |on| {
            self.issues().set_issue_assignee(
                &self.repo,
                number,
                assignee,
                on,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
        };
        let issue = set(on).await?;
        // A role removed since the check above may have swept before this write.
        if on && !host.holds_role(&self.repo, assignee).await? {
            set(false).await?;
            return Err(PynError::InvalidRequest(format!(
                "{assignee} has no role here"
            )));
        }
        Ok(caller.shown(issue))
    }

    /// Only a team with access can be assigned; any can be taken off.
    pub async fn set_issue_team(
        &self,
        caller: &IssueCaller,
        number: u64,
        slug: &str,
        on: bool,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (_, actor) = caller.writer()?;
        self.ensure_writable().await?;
        require_triage(caller)?;
        // The same answer for every slug, whether the team exists or the caller may not know.
        let refused = || PynError::InvalidRequest(format!("the team {slug} has no access here"));
        if !caller.teams {
            return Err(refused());
        }
        let viewer = caller.rights.viewer();
        let unassign = || {
            self.issues().unassign_issue_team(
                &self.repo,
                number,
                slug,
                actor,
                self.clock.now(),
                viewer,
            )
        };
        if !on {
            return unassign().await;
        }
        let team = host
            .assignable_team(&self.repo, slug)
            .await?
            .ok_or_else(refused)?;
        let issue = self
            .issues()
            .assign_issue_team(&self.repo, number, &team, actor, self.clock.now(), viewer)
            .await?;
        // Access removed since the check above may have swept before this write.
        if host
            .assignable_team(&self.repo, slug)
            .await?
            .is_none_or(|t| t.id != team.id)
        {
            unassign().await?;
            return Err(refused());
        }
        Ok(issue)
    }

    pub async fn list_labels(&self) -> Result<Vec<Label>> {
        self.issues().list_labels(&self.repo).await
    }

    pub async fn create_label(&self, caller: &IssueCaller, mut new: NewLabel) -> Result<Label> {
        caller.writer()?;
        self.ensure_writable().await?;
        require_labels(caller)?;
        new.name = validate_label_name(&new.name)?;
        new.color = validate_label_color(&new.color)?;
        validate_label_description(&new.description)?;
        self.issues().create_label(&self.repo, new).await
    }

    pub async fn edit_label(
        &self,
        caller: &IssueCaller,
        id: u64,
        mut edit: LabelEdit,
    ) -> Result<Label> {
        caller.writer()?;
        self.ensure_writable().await?;
        require_labels(caller)?;
        if let Some(name) = edit.name.take() {
            edit.name = Some(validate_label_name(&name)?);
        }
        if let Some(color) = edit.color.take() {
            edit.color = Some(validate_label_color(&color)?);
        }
        if let Some(text) = &edit.description {
            validate_label_description(text)?;
        }
        self.issues().edit_label(&self.repo, id, edit).await
    }

    pub async fn delete_label(&self, caller: &IssueCaller, id: u64) -> Result<()> {
        caller.writer()?;
        self.ensure_writable().await?;
        require_labels(caller)?;
        self.issues().delete_label(&self.repo, id).await
    }

    pub async fn issue_openers(&self) -> Result<IssueOpeners> {
        self.issues().issue_openers(&self.repo).await
    }

    /// Needs a role with `manage_roles`; the route asks the credential for administration write.
    pub async fn set_issue_openers(
        &self,
        caller: &IssueCaller,
        openers: IssueOpeners,
    ) -> Result<()> {
        let who = caller
            .who
            .as_ref()
            .ok_or_else(|| PynError::Unauthenticated("sign in to write".into()))?;
        IssueRights::configures(who)?;
        self.ensure_writable().await?;
        self.issues().set_issue_openers(&self.repo, openers).await?;
        let detail = format!("issues may be opened by {}", openers.as_str());
        self.audit_issues(who, detail).await
    }

    async fn audit_issues(&self, who: &Principal, detail: String) -> Result<()> {
        let event = NewAuditEvent {
            at: self.clock.now(),
            actor: who.user.clone(),
            acting_admin: who.acting_admin.clone(),
            action: AuditAction::RepoUpdated,
            path: None,
            detail,
            times: Default::default(),
        };
        self.audit
            .record(&AuditScope::Repo(self.repo.clone()), event)
            .await
    }

    pub async fn list_milestones(
        &self,
        caller: &IssueCaller,
        state: Option<IssueState>,
        after: Option<MilestoneCursor>,
        limit: Option<usize>,
    ) -> Result<(Vec<Milestone>, u64, usize)> {
        let limit = page(limit);
        let (owner, repos) = (self.milestone_owner(), self.milestone_readers(caller));
        let found = self
            .issues()
            .list_milestones(&owner, state, &repos, false, after, limit)
            .await?;
        let total = self
            .issues()
            .count_milestones(&owner, state, &repos, false)
            .await?;
        Ok((found, total, limit))
    }

    pub async fn get_milestone(&self, caller: &IssueCaller, number: u64) -> Result<Milestone> {
        self.issues()
            .get_milestone(
                &self.milestone_owner(),
                number,
                &self.milestone_readers(caller),
            )
            .await
    }

    /// Who may create, edit, close and delete milestones: `checkin`, as GitHub's write role.
    async fn manage_milestones<'a>(
        &self,
        caller: &'a IssueCaller,
        host: &dyn IssueHost,
    ) -> Result<&'a Principal> {
        let (who, _) = caller.writer()?;
        self.ensure_writable().await?;
        require_triage(caller)?;
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        Ok(who)
    }

    pub async fn create_milestone(
        &self,
        caller: &IssueCaller,
        title: &str,
        description: String,
        due_on: Option<chrono::NaiveDate>,
        host: &dyn IssueHost,
    ) -> Result<Milestone> {
        let title = validate_milestone_title(title)?;
        validate_milestone_description(&description)?;
        due_on.map_or(Ok(()), validate_due_date)?;
        let who = self.manage_milestones(caller, host).await?;
        let new = NewMilestone {
            title,
            description,
            due_on,
            now: self.clock.now(),
        };
        let (_, actor) = caller.writer()?;
        let made = self
            .issues()
            .create_milestone(&self.milestone_owner(), new, actor)
            .await?;
        let detail = format!("milestone {} created: {}", made.number, made.title);
        self.audit_issues(who, detail).await?;
        Ok(made)
    }

    /// Edits, closes or reopens.
    pub async fn edit_milestone(
        &self,
        caller: &IssueCaller,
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
        let who = self.manage_milestones(caller, host).await?;
        let (_, actor) = caller.writer()?;
        let (before, after) = self
            .issues()
            .edit_milestone(
                &self.milestone_owner(),
                number,
                edit,
                actor,
                self.clock.now(),
                &self.milestone_readers(caller),
            )
            .await?;
        if let Some(verb) = before.change_to(&after) {
            let detail = format!("milestone {number} {verb}: {}", after.title);
            self.audit_issues(who, detail).await?;
        }
        Ok(after)
    }

    pub async fn delete_milestone(
        &self,
        caller: &IssueCaller,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let who = self.manage_milestones(caller, host).await?;
        let title = self.get_milestone(caller, number).await?.title;
        let (_, actor) = caller.writer()?;
        self.issues()
            .delete_milestone(&self.milestone_owner(), number, actor, self.clock.now())
            .await?;
        let detail = format!("milestone {number} deleted: {title}");
        self.audit_issues(who, detail).await
    }

    pub async fn set_issue_milestone(
        &self,
        caller: &IssueCaller,
        number: u64,
        milestone: Option<(MilestoneScope, u64)>,
        host: &dyn IssueHost,
    ) -> Result<Issue> {
        let (who, actor) = caller.writer()?;
        self.ensure_writable().await?;
        require_triage(caller)?;
        host.count_issue_write(&who.user, IssueWrite::Change, caller.rights.team)
            .await?;
        self.issues()
            .set_issue_milestone(
                &self.repo,
                caller.org.as_ref(),
                number,
                milestone,
                actor,
                self.clock.now(),
                caller.rights.viewer(),
            )
            .await
            .map(|i| caller.shown(i))
    }
}
