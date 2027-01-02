//! Issues of a repository, with comments, a timeline, labels and assignees.

use std::collections::BTreeSet;

use chrono::{DateTime, Datelike, NaiveDate, Utc};

use crate::access::{Permission, Principal};
use crate::audit::Actor;
use crate::error::{PynError, Result};
use crate::paging::ItemCursor;
use crate::types::{AccountId, RepoId, TeamId, UserId};

/// Characters in an issue title.
pub const ISSUE_TITLE_MAX: usize = 256;
/// Bytes in an issue or comment body.
pub const ISSUE_BODY_MAX: usize = 64 * 1024;
pub const ISSUE_PAGE_DEFAULT: usize = 30;
pub const ISSUE_PAGE_MAX: usize = 100;
pub const ISSUE_LABELS_MAX: usize = 50;
pub const ISSUE_ASSIGNEES_MAX: usize = 10;
pub const REPO_LABELS_MAX: usize = 1000;
pub const LABEL_NAME_MAX: usize = 50;
pub const LABEL_DESCRIPTION_MAX: usize = 256;
pub const REPO_MILESTONES_MAX: usize = 1000;
pub const MILESTONE_TITLE_MAX: usize = 256;
/// Bytes in a milestone description.
pub const MILESTONE_DESCRIPTION_MAX: usize = 4096;
/// Characters in an issue search.
pub const ISSUE_SEARCH_MAX: usize = 256;
/// Words and phrases in an issue search.
pub const ISSUE_SEARCH_TERMS_MAX: usize = 16;

/// Who may open issues and comment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IssueOpeners {
    #[default]
    Everyone,
    Members,
    Nobody,
}

impl IssueOpeners {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Everyone => "everyone",
            Self::Members => "members",
            Self::Nobody => "nobody",
        }
    }

    /// A value this release does not know lets nobody in.
    pub fn stored(s: &str) -> Self {
        match s {
            "everyone" => Self::Everyone,
            "members" => Self::Members,
            _ => Self::Nobody,
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match Self::stored(s) {
            Self::Nobody if s != "nobody" => Err(PynError::InvalidRequest(format!(
                "unknown value {s:?}; use everyone, members or nobody"
            ))),
            v => Ok(v),
        }
    }
}

/// What a person's role gives on the issues of a repository; the only place permissions turn into issue rights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IssueRights {
    /// Holds a role: reads internal issues and comments.
    pub team: bool,
    /// Labels, assigns, edits, closes and reopens any, deletes comments.
    pub triage: bool,
    pub labels: bool,
}

impl IssueRights {
    pub fn of(role: &BTreeSet<Permission>) -> Self {
        Self {
            team: !role.is_empty(),
            triage: role.contains(&Permission::Checkin),
            labels: role.contains(&Permission::EditPolicy),
        }
    }

    /// Changing the issue settings goes by the credential's own permissions, not the issues grant.
    pub fn configures(who: &Principal) -> Result<()> {
        who.require(Permission::ManageRoles)
    }

    pub fn viewer(self) -> IssueViewer {
        match self.team {
            true => IssueViewer::Team,
            false => IssueViewer::Outsider,
        }
    }
}

/// The caller of an issue operation, as `AccessService::issue_caller` finds them.
#[derive(Debug, Clone)]
pub struct IssueCaller {
    /// `None` when signed out.
    pub who: Option<Principal>,
    pub rights: IssueRights,
    /// Whether the credential may write issues here at all.
    pub may_write: bool,
    /// The organization that owns the repository, if one does.
    pub org: Option<AccountId>,
    /// Whether the caller reads the organization's teams: a member whose credential may.
    pub teams: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueWrite {
    Open,
    Comment,
    /// An edit, close or reopen.
    Change,
}

/// What issue operations ask of the accounts service.
#[async_trait::async_trait]
pub trait IssueHost: Send + Sync {
    /// Counts an issue write against the account; `TooManyAttempts` past its hourly limit.
    async fn count_issue_write(&self, user: &UserId, write: IssueWrite, team: bool) -> Result<()>;

    async fn holds_role(&self, repo: &RepoId, user: &UserId) -> Result<bool>;

    /// Takes off a reopened issue those of `assignees` with no role left, audited; answers who went.
    async fn unassign_reopened(
        &self,
        repo: &RepoId,
        number: u64,
        assignees: &[UserId],
        actor: Actor<'_>,
    ) -> Vec<UserId>;

    /// The team, if the repository's organization has it and it holds a role here that grants something.
    async fn assignable_team(&self, repo: &RepoId, slug: &str) -> Result<Option<AssignedTeam>>;

    /// `unassign_reopened` for the teams that lost access.
    async fn unassign_reopened_teams(
        &self,
        repo: &RepoId,
        number: u64,
        actor: Actor<'_>,
    ) -> Vec<TeamId>;
}

/// A title is one line of 1 to `ISSUE_TITLE_MAX` characters.
pub fn validate_issue_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > ISSUE_TITLE_MAX
        || title.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "an issue title is 1 to {ISSUE_TITLE_MAX} characters on one line"
        )));
    }
    Ok(title.to_string())
}

/// At most `ISSUE_BODY_MAX` bytes without control characters other than newline and tab.
pub fn validate_issue_body(body: &str) -> Result<()> {
    if body.len() > ISSUE_BODY_MAX
        || body
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(PynError::InvalidRequest(format!(
            "text is at most {ISSUE_BODY_MAX} bytes without control characters other than newline and tab"
        )));
    }
    Ok(())
}

pub fn validate_label_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > LABEL_NAME_MAX
        || name.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "a label name is 1 to {LABEL_NAME_MAX} characters on one line"
        )));
    }
    Ok(name.to_string())
}

pub fn validate_label_color(color: &str) -> Result<String> {
    if color.len() != 6 || !color.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PynError::InvalidRequest(
            "a label color is six hex digits".into(),
        ));
    }
    Ok(color.to_ascii_lowercase())
}

pub fn validate_label_description(text: &str) -> Result<()> {
    if text.chars().count() > LABEL_DESCRIPTION_MAX || text.chars().any(char::is_control) {
        return Err(PynError::InvalidRequest(format!(
            "a label description is at most {LABEL_DESCRIPTION_MAX} characters on one line"
        )));
    }
    Ok(())
}

pub fn validate_milestone_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > MILESTONE_TITLE_MAX
        || title.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "a milestone title is 1 to {MILESTONE_TITLE_MAX} characters on one line"
        )));
    }
    Ok(title.to_string())
}

pub fn validate_milestone_description(text: &str) -> Result<()> {
    if text.len() > MILESTONE_DESCRIPTION_MAX
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(PynError::InvalidRequest(format!(
            "a milestone description is at most {MILESTONE_DESCRIPTION_MAX} bytes without control characters other than newline and tab"
        )));
    }
    Ok(())
}

pub fn validate_due_date(date: NaiveDate) -> Result<()> {
    match (1970..=9999).contains(&date.year()) {
        true => Ok(()),
        false => Err(PynError::InvalidRequest(
            "a due date is in the years 1970 to 9999".into(),
        )),
    }
}

impl IssueCaller {
    /// `issue` as this caller may read it.
    pub fn shown(&self, mut issue: Issue) -> Issue {
        if !self.teams {
            issue.team_assignees.clear();
        }
        issue
    }

    /// The one writing: signed in, and with a credential that writes issues here.
    pub fn writer(&self) -> Result<(&Principal, Actor<'_>)> {
        let who = self
            .who
            .as_ref()
            .ok_or_else(|| PynError::Unauthenticated("sign in to write".into()))?;
        who.require_unblocked()?;
        if !self.may_write {
            return Err(PynError::GrantRequired(crate::access::GrantNeed::new(
                crate::access::TokenResource::Issues,
                crate::access::GrantLevel::Write,
            )));
        }
        Ok((who, Actor::from(who)))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum IssueType {
    Epic,
    #[default]
    Issue,
    Task,
    Bug,
    /// A stored type this release does not know.
    Other(String),
}

impl IssueType {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Epic => "epic",
            Self::Issue => "issue",
            Self::Task => "task",
            Self::Bug => "bug",
            Self::Other(s) => s,
        }
    }

    /// As read from storage: an unknown value is kept, never an error.
    pub fn stored(s: &str) -> Self {
        match s {
            "epic" => Self::Epic,
            "issue" => Self::Issue,
            "task" => Self::Task,
            "bug" => Self::Bug,
            other => Self::Other(other.to_string()),
        }
    }

    /// As named by a request.
    pub fn parse(s: &str) -> Result<Self> {
        match Self::stored(s) {
            Self::Other(o) => Err(PynError::InvalidRequest(format!(
                "unknown issue type {o:?}"
            ))),
            t => Ok(t),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
}

impl IssueState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "open" => Ok(Self::Open),
            "closed" => Ok(Self::Closed),
            other => Err(PynError::InvalidRequest(format!(
                "unknown issue state {other:?}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Completed,
    NotPlanned,
    Duplicate,
}

impl CloseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NotPlanned => "not_planned",
            Self::Duplicate => "duplicate",
        }
    }

    /// `None` for a reason this release does not know.
    pub fn stored(s: &str) -> Option<Self> {
        match s {
            "completed" => Some(Self::Completed),
            "not_planned" => Some(Self::NotPlanned),
            "duplicate" => Some(Self::Duplicate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueVisibility {
    Public,
    /// The repository's team only.
    Internal,
}

impl IssueVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
        }
    }

    /// Anything but `public` is team-only.
    pub fn stored(s: &str) -> Self {
        match s {
            "public" => Self::Public,
            _ => Self::Internal,
        }
    }
}

/// Who is reading: the caller decides which from the repository roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueViewer {
    Team,
    Outsider,
}

impl IssueViewer {
    pub fn sees(self, visibility: IssueVisibility) -> bool {
        self == Self::Team || visibility == IssueVisibility::Public
    }
}

/// The repositories a list across repositories reads, by what the asker sees in each.
#[derive(Debug, Clone, Default)]
pub struct IssueRepos {
    /// Internal issues and comments included.
    pub team: Vec<RepoId>,
    /// Public issues and comments only.
    pub outsider: Vec<RepoId>,
}

impl IssueRepos {
    pub fn one(repo: &RepoId, viewer: IssueViewer) -> Self {
        let mut out = Self::default();
        match viewer {
            IssueViewer::Team => out.team.push(repo.clone()),
            IssueViewer::Outsider => out.outsider.push(repo.clone()),
        }
        out
    }

    pub fn viewer(&self, repo: &RepoId) -> Option<IssueViewer> {
        if self.team.contains(repo) {
            Some(IssueViewer::Team)
        } else {
            self.outsider
                .contains(repo)
                .then_some(IssueViewer::Outsider)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub id: u64,
    pub name: String,
    /// Six hex digits.
    pub color: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct NewLabel {
    pub name: String,
    pub color: String,
    pub description: String,
}

#[derive(Debug, Clone, Default)]
pub struct LabelEdit {
    pub name: Option<String>,
    pub color: Option<String>,
    pub description: Option<String>,
}

/// Who owns a milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MilestoneScope {
    Repository,
    Organization,
}

impl MilestoneScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repository => "repository",
            Self::Organization => "organization",
        }
    }

    pub fn stored(s: &str) -> Option<Self> {
        [Self::Repository, Self::Organization]
            .into_iter()
            .find(|x| x.as_str() == s)
    }
}

/// The account or repository a milestone belongs to; its number and title are unique within it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum MilestoneOwner {
    Repository(RepoId),
    Organization(AccountId),
}

impl MilestoneOwner {
    pub fn scope(&self) -> MilestoneScope {
        match self {
            Self::Repository(_) => MilestoneScope::Repository,
            Self::Organization(_) => MilestoneScope::Organization,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Milestone {
    /// Never given twice, on the whole server.
    pub id: u64,
    pub scope: MilestoneScope,
    /// Counted apart from issues and pull requests, never given twice.
    pub number: u64,
    pub title: String,
    pub description: String,
    pub due_on: Option<NaiveDate>,
    pub state: IssueState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    /// Issues the viewer can read.
    pub open_issues: u64,
    pub closed_issues: u64,
}

#[derive(Debug, Clone)]
pub struct NewMilestone {
    pub title: String,
    pub description: String,
    pub due_on: Option<NaiveDate>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct MilestoneEdit {
    pub title: Option<String>,
    pub description: Option<String>,
    /// `Some(None)` removes the date.
    pub due_on: Option<Option<NaiveDate>>,
    pub state: Option<IssueState>,
}

/// A place in the list order: by due date, the undated last, then by number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MilestoneCursor {
    pub due_on: Option<NaiveDate>,
    pub number: u64,
}

impl MilestoneCursor {
    pub fn sort_key(&self) -> (bool, Option<NaiveDate>, u64) {
        (self.due_on.is_none(), self.due_on, self.number)
    }

    pub fn parse(s: &str) -> Result<Self> {
        let parsed = s.split_once(':').and_then(|(date, number)| {
            let due_on = match date {
                "" => None,
                d => Some(d.parse().ok()?),
            };
            let number = number.parse().ok()?;
            Some(Self { due_on, number })
        });
        parsed.ok_or_else(|| PynError::InvalidRequest(format!("unknown milestone cursor {s:?}")))
    }
}

impl std::fmt::Display for MilestoneCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(date) = self.due_on {
            write!(f, "{date}")?;
        }
        write!(f, ":{}", self.number)
    }
}

impl Milestone {
    /// What an edit did, for the audit log; `None` if it changed nothing.
    pub fn change_to(&self, after: &Milestone) -> Option<&'static str> {
        match after.state {
            IssueState::Closed if self.state != after.state => Some("closed"),
            IssueState::Open if self.state != after.state => Some("reopened"),
            _ => {
                let kept = (&self.title, &self.description, self.due_on);
                let now = (&after.title, &after.description, after.due_on);
                (kept != now).then_some("edited")
            }
        }
    }

    pub fn cursor(&self) -> MilestoneCursor {
        MilestoneCursor {
            due_on: self.due_on,
            number: self.number,
        }
    }
}

/// The milestone an issue is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneRef {
    pub id: u64,
    pub scope: MilestoneScope,
    pub number: u64,
    pub title: String,
}

/// Which issues a list keeps, by milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MilestoneFilter {
    Any,
    None,
    Number(MilestoneScope, u64),
}

impl MilestoneFilter {
    /// `*`, `none`, or a number, of the repository unless written `organization:<number>`.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "*" => Ok(Self::Any),
            "none" => Ok(Self::None),
            _ => {
                let (scope, number) = match s.split_once(':') {
                    Some((scope, number)) => (MilestoneScope::stored(scope), number),
                    None => (Some(MilestoneScope::Repository), s),
                };
                scope
                    .zip(number.parse().ok())
                    .map(|(scope, number)| Self::Number(scope, number))
                    .ok_or_else(|| {
                        PynError::InvalidRequest(format!(
                            "unknown milestone {s:?}; use a number, none or *"
                        ))
                    })
            }
        }
    }
}

/// A team as an assignment holds it; it may since have been deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignedTeam {
    pub id: TeamId,
    pub slug: String,
    pub name: String,
}

/// How a person's own list relates them to an issue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IssueRelation {
    #[default]
    Assigned,
    /// Through a team they are in, and not assigned to them.
    TeamAssigned,
}

impl IssueRelation {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "assigned" => Ok(Self::Assigned),
            "team_assigned" => Ok(Self::TeamAssigned),
            other => Err(PynError::InvalidRequest(format!(
                "unknown issue relation {other:?}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub issue_type: IssueType,
    pub state: IssueState,
    pub state_reason: Option<CloseReason>,
    pub visibility: IssueVisibility,
    pub author: UserId,
    /// The administrator who opened it as `author` in an access session.
    pub acting_admin: Option<UserId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub closed_by: Option<UserId>,
    /// In the order assigned.
    pub assignees: Vec<UserId>,
    /// In the order assigned; empty for a viewer outside the team.
    pub team_assignees: Vec<AssignedTeam>,
    /// By name.
    pub labels: Vec<Label>,
    pub milestone: Option<MilestoneRef>,
    /// Comments the viewer can read.
    pub comments: u32,
}

#[derive(Debug, Clone)]
pub struct NewIssue {
    pub title: String,
    pub body: String,
    pub issue_type: IssueType,
    pub visibility: IssueVisibility,
    pub author: UserId,
    pub acting_admin: Option<UserId>,
    pub now: DateTime<Utc>,
    /// Label ids set with the issue, at most `ISSUE_LABELS_MAX`; one since deleted is passed over.
    pub labels: Vec<u64>,
    /// Distinct, at most `ISSUE_ASSIGNEES_MAX`.
    pub assignees: Vec<UserId>,
}

#[derive(Debug, Clone, Default)]
pub struct IssueEdit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub issue_type: Option<IssueType>,
    pub visibility: Option<IssueVisibility>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueStateChange {
    Close(CloseReason),
    Reopen,
    /// The author's own close or reopen: `Forbidden` while someone else has it closed.
    CloseOwn(CloseReason),
    ReopenOwn,
}

#[derive(Debug, Clone, Default)]
pub struct IssueFilter {
    pub state: Option<IssueState>,
    pub issue_type: Option<IssueType>,
    pub author: Option<UserId>,
    pub assignee: Option<UserId>,
    pub label: Option<u64>,
    pub milestone: Option<MilestoneFilter>,
    /// Orders the list by `SearchQuery::rank`, then newest first.
    pub search: Option<SearchQuery>,
}

/// A word or quoted phrase of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTerm {
    /// Lowercase words that must be adjacent.
    pub words: Vec<String>,
    pub negated: bool,
}

impl SearchTerm {
    pub fn phrase(&self) -> String {
        self.words.join(" ")
    }

    /// Whether the words are adjacent in `text`, itself split by `search_words`.
    pub fn found_in(&self, text: &[String]) -> bool {
        text.windows(self.words.len()).any(|w| w == self.words)
    }
}

/// The words a search compares: runs of letters and digits, lowercased.
pub fn search_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Web search syntax: every term is required, `or` separates alternatives, `"..."` is a phrase, `-` excludes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// Alternatives, each a list of terms that must all hold; empty matches nothing.
    pub any: Vec<Vec<SearchTerm>>,
}

impl SearchQuery {
    /// `None` for a blank search.
    pub fn parse(q: &str) -> Result<Option<Self>> {
        if q.chars().count() > ISSUE_SEARCH_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a search is at most {ISSUE_SEARCH_MAX} characters"
            )));
        }
        if q.trim().is_empty() {
            return Ok(None);
        }
        let mut any = vec![Vec::new()];
        let mut rest = q.trim_start();
        while !rest.is_empty() {
            let negated = rest.starts_with('-');
            rest = rest.trim_start_matches('-');
            let (token, quoted, tail) = match rest.strip_prefix('"') {
                Some(open) => {
                    let (token, tail) = open.split_once('"').unwrap_or((open, ""));
                    (token, true, tail)
                }
                None => {
                    let end = rest
                        .find(|c: char| c.is_whitespace() || c == '"')
                        .unwrap_or(rest.len());
                    (&rest[..end], false, &rest[end..])
                }
            };
            rest = tail.trim_start();
            if !quoted && !negated && token.eq_ignore_ascii_case("or") {
                any.push(Vec::new());
                continue;
            }
            let words = search_words(token);
            if let Some(group) = any.last_mut()
                && !words.is_empty()
            {
                group.push(SearchTerm { words, negated });
            }
        }
        any.retain(|group| !group.is_empty());
        if any.iter().map(Vec::len).sum::<usize>() > ISSUE_SEARCH_TERMS_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a search is at most {ISSUE_SEARCH_TERMS_MAX} words and phrases"
            )));
        }
        Ok(Some(Self { any }))
    }

    /// The terms that are searched for, not excluded, each once.
    pub fn wanted(&self) -> Vec<&SearchTerm> {
        let mut terms: Vec<&SearchTerm> = Vec::new();
        for term in self.any.iter().flatten().filter(|t| !t.negated) {
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
        terms
    }

    /// Whether an issue matches, `held` saying whether any of its readable text holds a term.
    pub fn matches(&self, held: impl Fn(&SearchTerm) -> bool) -> bool {
        self.any
            .iter()
            .any(|group| group.iter().all(|t| held(t) != t.negated))
    }

    /// Per wanted term, 2 in the title and 1 in the body; comments add nothing.
    pub fn rank(&self, title: &[String], body: &[String]) -> u32 {
        let score = |t: &SearchTerm| match (t.found_in(title), t.found_in(body)) {
            (true, _) => 2,
            (_, true) => 1,
            _ => 0,
        };
        self.wanted().into_iter().map(score).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueComment {
    /// Unique and increasing.
    pub id: u64,
    pub number: u64,
    pub author: UserId,
    pub acting_admin: Option<UserId>,
    pub body: String,
    /// Fixed when written; a comment written on an internal issue is internal.
    pub visibility: IssueVisibility,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct NewIssueComment {
    pub author: UserId,
    pub acting_admin: Option<UserId>,
    pub body: String,
    pub visibility: IssueVisibility,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueEventKind {
    Closed,
    Reopened,
    Retitled,
    Retyped,
    VisibilityChanged,
    Labeled,
    Unlabeled,
    Assigned,
    Unassigned,
    CommentDeleted,
    /// Someone other than the author changed the body.
    BodyEdited,
    Milestoned,
    Demilestoned,
    TeamAssigned,
    TeamUnassigned,
}

impl IssueEventKind {
    pub const ALL: [IssueEventKind; 15] = [
        Self::Closed,
        Self::Reopened,
        Self::Retitled,
        Self::Retyped,
        Self::VisibilityChanged,
        Self::Labeled,
        Self::Unlabeled,
        Self::Assigned,
        Self::Unassigned,
        Self::CommentDeleted,
        Self::BodyEdited,
        Self::Milestoned,
        Self::Demilestoned,
        Self::TeamAssigned,
        Self::TeamUnassigned,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Reopened => "reopened",
            Self::Retitled => "retitled",
            Self::Retyped => "retyped",
            Self::VisibilityChanged => "visibility_changed",
            Self::Labeled => "labeled",
            Self::Unlabeled => "unlabeled",
            Self::Assigned => "assigned",
            Self::Unassigned => "unassigned",
            Self::CommentDeleted => "comment_deleted",
            Self::BodyEdited => "body_edited",
            Self::Milestoned => "milestoned",
            Self::Demilestoned => "demilestoned",
            Self::TeamAssigned => "team_assigned",
            Self::TeamUnassigned => "team_unassigned",
        }
    }

    /// `None` for a kind this release does not know: such an event is left out of the timeline.
    pub fn stored(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueEvent {
    /// Unique and increasing.
    pub id: u64,
    pub number: u64,
    pub kind: IssueEventKind,
    pub visibility: IssueVisibility,
    pub actor: UserId,
    pub acting_admin: Option<UserId>,
    pub at: DateTime<Utc>,
    /// The person an assignment names.
    pub subject: Option<UserId>,
    /// The title, type, visibility, label name or milestone title before the change.
    pub from: Option<String>,
    /// The same after it, or the reason of a close.
    pub to: Option<String>,
    /// The milestone a `milestoned` or `demilestoned` names, whose title then is `to` or `from`.
    pub milestone: Option<MilestoneStamp>,
}

/// A milestone as an event names it; it may since be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MilestoneStamp {
    pub id: u64,
    pub scope: MilestoneScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MilestoneEventKind {
    Created,
    Retitled,
    Described,
    DueChanged,
    Closed,
    Reopened,
    Deleted,
}

impl MilestoneEventKind {
    pub const ALL: [MilestoneEventKind; 7] = [
        Self::Created,
        Self::Retitled,
        Self::Described,
        Self::DueChanged,
        Self::Closed,
        Self::Reopened,
        Self::Deleted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Retitled => "retitled",
            Self::Described => "described",
            Self::DueChanged => "due_changed",
            Self::Closed => "closed",
            Self::Reopened => "reopened",
            Self::Deleted => "deleted",
        }
    }

    /// `None` for a kind this release does not know.
    pub fn stored(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// What happened to a milestone; kept after it is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneEvent {
    /// Unique and increasing.
    pub id: u64,
    pub milestone: MilestoneStamp,
    pub number: u64,
    pub kind: MilestoneEventKind,
    pub actor: UserId,
    pub acting_admin: Option<UserId>,
    pub at: DateTime<Utc>,
    /// The title and due date after the event.
    pub title: String,
    pub due_on: Option<NaiveDate>,
    /// The changed value before and after: title, description, date or state; a creation or deletion holds the
    /// description.
    pub from: Option<String>,
    pub to: Option<String>,
}

impl MilestoneEvent {
    /// The events of an edit as `(kind, from, to)`, one for each field it changed.
    pub fn changes(
        before: &Milestone,
        after: &Milestone,
    ) -> Vec<(MilestoneEventKind, Option<String>, Option<String>)> {
        let mut out = Vec::new();
        if before.title != after.title {
            let (from, to) = (before.title.clone(), after.title.clone());
            out.push((MilestoneEventKind::Retitled, Some(from), Some(to)));
        }
        if before.description != after.description {
            let (from, to) = (before.description.clone(), after.description.clone());
            out.push((MilestoneEventKind::Described, Some(from), Some(to)));
        }
        if before.due_on != after.due_on {
            let date = |d: Option<NaiveDate>| d.map(|d| d.to_string());
            let (from, to) = (date(before.due_on), date(after.due_on));
            out.push((MilestoneEventKind::DueChanged, from, to));
        }
        if before.state != after.state {
            let kind = match after.state {
                IssueState::Closed => MilestoneEventKind::Closed,
                IssueState::Open => MilestoneEventKind::Reopened,
            };
            let (from, to) = (before.state.as_str(), after.state.as_str());
            out.push((kind, Some(from.into()), Some(to.into())));
        }
        out
    }
}

/// Storage for issues, reached through `MetadataStore::issues`. Every write is an atomic check-and-write that records
/// its timeline event with it, team-only for good if the issue was internal on either side of it; who may do what is the caller's. Reads show only what `viewer` may see.
#[async_trait::async_trait]
pub trait IssueStore: Send + Sync {
    /// The repositories with an issue assigned to `user`, in any state.
    async fn assigned_issue_repos(&self, user: &UserId) -> Result<Vec<RepoId>>;

    /// Every assignment of one of `users` to an open issue of `repos`.
    async fn open_issue_assignments(
        &self,
        repos: &[RepoId],
        users: &[UserId],
    ) -> Result<Vec<(RepoId, u64, UserId)>>;

    /// The issues of `repos` assigned to `user`, newest first, after `after`.
    async fn list_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>>;

    async fn count_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64>;

    /// Numbers the repository's issues from 1, apart from its pull requests.
    async fn create_issue(&self, repo: &RepoId, new: NewIssue) -> Result<Issue>;

    async fn get_issue(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
    ) -> Result<Option<Issue>>;

    /// Newest first, the numbers below `before` when given. A search orders by rank first, and `before` is then the
    /// last issue of the previous page: the list goes on after it, and is empty if `viewer` cannot see it.
    async fn list_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<Issue>>;

    async fn count_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
    ) -> Result<u64>;

    /// `IssueNotFound`, also for an issue `viewer` cannot see, as every write to an issue here; an outsider's
    /// edit leaves the visibility alone.
    async fn edit_issue(
        &self,
        repo: &RepoId,
        number: u64,
        edit: IssueEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// `IssueNotFound`. A change to the state it already has writes nothing, except a different close reason. The
    /// `Own` changes compare account ids with whoever closed it.
    async fn set_issue_state(
        &self,
        repo: &RepoId,
        number: u64,
        change: IssueStateChange,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// `IssueNotFound`, also for an issue `viewer` cannot see; an outsider's comment is always public, one on an
    /// internal issue always internal. Only a public
    /// comment moves the issue's update time.
    async fn add_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        new: NewIssueComment,
        viewer: IssueViewer,
    ) -> Result<IssueComment>;

    async fn get_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        viewer: IssueViewer,
    ) -> Result<Option<IssueComment>>;

    /// Oldest first, ids above `after`; `IssueNotFound`, also for an issue `viewer` cannot see.
    async fn list_issue_comments(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<IssueComment>>;

    /// `IssueCommentNotFound`.
    async fn edit_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        body: &str,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<IssueComment>;

    /// Removes the text and leaves an event, internal if the comment or the issue is; `IssueCommentNotFound`.
    async fn delete_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<()>;

    /// Oldest first, ids above `after`; `IssueNotFound`, also for an issue `viewer` cannot see.
    async fn issue_events(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<IssueEvent>>;

    /// Whether the issue, or its comment `comment`, was written by the account `user` now names.
    async fn is_issue_author(
        &self,
        repo: &RepoId,
        number: u64,
        comment: Option<u64>,
        user: &UserId,
    ) -> Result<bool>;

    async fn issue_openers(&self, repo: &RepoId) -> Result<IssueOpeners>;

    async fn set_issue_openers(&self, repo: &RepoId, openers: IssueOpeners) -> Result<()>;

    /// `LabelExists` for a name taken in any letter case; `InvalidRequest` past `REPO_LABELS_MAX`.
    async fn create_label(&self, repo: &RepoId, new: NewLabel) -> Result<Label>;

    /// By name.
    async fn list_labels(&self, repo: &RepoId) -> Result<Vec<Label>>;

    /// The label names of `repos` that are one of `names` (lowercase) in any letter case.
    async fn labels_named(&self, repos: &[RepoId], names: &[String]) -> Result<Vec<String>>;

    /// The milestone titles of `owners` that are one of `titles` (lowercase) in any letter case.
    async fn milestones_named(
        &self,
        owners: &[MilestoneOwner],
        titles: &[String],
    ) -> Result<Vec<String>>;

    /// `LabelNotFound`, or `LabelExists`.
    async fn edit_label(&self, repo: &RepoId, id: u64, edit: LabelEdit) -> Result<Label>;

    /// Takes it off every issue; `LabelNotFound`.
    async fn delete_label(&self, repo: &RepoId, id: u64) -> Result<()>;

    /// Puts the label on the issue or takes it off; `IssueNotFound`, `LabelNotFound`, or `InvalidRequest` past
    /// `ISSUE_LABELS_MAX`.
    #[allow(clippy::too_many_arguments)]
    async fn set_issue_label(
        &self,
        repo: &RepoId,
        number: u64,
        label: u64,
        on: bool,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// Assigns the person or takes them off; `IssueNotFound`, or `InvalidRequest` past `ISSUE_ASSIGNEES_MAX`.
    #[allow(clippy::too_many_arguments)]
    async fn set_issue_assignee(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        on: bool,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// Takes the person off the issue only while it is open, checked in the write; whether they were taken off.
    async fn unassign_open_issue(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool>;

    /// Assigns the team, replacing a deleted one of the same slug; `IssueNotFound`, or `InvalidRequest` past
    /// `ISSUE_ASSIGNEES_MAX` teams. Its events are team-only.
    async fn assign_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        team: &AssignedTeam,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// Takes every team of that slug off the issue; `IssueNotFound`.
    async fn unassign_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        slug: &str,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// `unassign_open_issue` for a team.
    async fn unassign_open_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        team: &TeamId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool>;

    /// Every team assignment on an open issue of `repos`.
    async fn open_issue_team_assignments(
        &self,
        repos: &[RepoId],
    ) -> Result<Vec<(RepoId, u64, AssignedTeam)>>;

    async fn rename_assigned_team(&self, team: &TeamId, name: &str) -> Result<()>;

    /// The issues of `repos` assigned to one of `teams` and not to `user`, newest first, after `after`.
    async fn list_team_assigned_issues(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>>;

    async fn count_team_assigned_issues(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64>;

    /// `MilestoneExists` for a title taken in any letter case; `InvalidRequest` past `REPO_MILESTONES_MAX`.
    async fn create_milestone(
        &self,
        owner: &MilestoneOwner,
        new: NewMilestone,
        actor: Actor<'_>,
    ) -> Result<Milestone>;

    /// `MilestoneNotFound`. Counts hold the issues of `repos` that its viewer of each can see.
    async fn get_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Milestone>;

    /// In `MilestoneCursor` order, those past `after`; all states without `state`. `held` keeps only those with a
    /// counted issue.
    #[allow(clippy::too_many_arguments)]
    async fn list_milestones(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
        after: Option<MilestoneCursor>,
        limit: usize,
    ) -> Result<Vec<Milestone>>;

    async fn count_milestones(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
    ) -> Result<u64>;

    /// The milestone before and after; `MilestoneNotFound`, or `MilestoneExists`. An edit that changes nothing
    /// leaves the update time.
    async fn edit_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        edit: MilestoneEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        repos: &IssueRepos,
    ) -> Result<(Milestone, Milestone)>;

    /// Takes every issue out of it, with a `demilestoned` event on each; `MilestoneNotFound`.
    async fn delete_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()>;

    /// Events of the owner's milestones, deleted ones too, oldest first, ids above `after`.
    async fn milestone_events(
        &self,
        owner: &MilestoneOwner,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<MilestoneEvent>>;

    /// Moves the issue into the milestone, or out of any; `IssueNotFound` or `MilestoneNotFound`. `org` is the
    /// account of the organization owning `repo`, whose milestones it may also be in.
    #[allow(clippy::too_many_arguments)]
    async fn set_issue_milestone(
        &self,
        repo: &RepoId,
        org: Option<&AccountId>,
        number: u64,
        milestone: Option<(MilestoneScope, u64)>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue>;

    /// The repositories with an issue in one of the organization's milestones.
    async fn milestoned_repos(&self, org: &AccountId) -> Result<Vec<RepoId>>;

    /// The issues of `repos` in the organization's milestone, newest first, after `after`; `MilestoneNotFound`.
    async fn list_milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>>;

    async fn count_milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(q: &str) -> Vec<Vec<(String, bool)>> {
        let query = SearchQuery::parse(q).unwrap().unwrap();
        let term = |t: &SearchTerm| (t.phrase(), t.negated);
        query
            .any
            .iter()
            .map(|g| g.iter().map(term).collect())
            .collect()
    }

    #[test]
    fn a_search_is_read_as_web_search_syntax() {
        let w = |s: &str| (s.to_string(), false);
        let not = |s: &str| (s.to_string(), true);
        assert_eq!(
            read("Crash -\"on start\" or src/main.rs"),
            [vec![w("crash"), not("on start")], vec![w("src main rs")]]
        );
        assert_eq!(
            read("\"or\" \"open quote"),
            [vec![w("or"), w("open quote")]]
        );
        assert_eq!(read("or -- ??"), Vec::<Vec<(String, bool)>>::new());
        assert_eq!(SearchQuery::parse("  ").unwrap(), None);
        assert!(SearchQuery::parse(&"a".repeat(ISSUE_SEARCH_MAX + 1)).is_err());
    }
}
