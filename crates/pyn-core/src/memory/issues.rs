//! The in-memory issue store.

use super::*;
use crate::access::Permission;
use crate::audit::Actor;
use crate::issue::{
    AssignedTeam, ISSUE_ASSIGNEES_MAX, ISSUE_LABELS_MAX, Issue, IssueComment, IssueEdit,
    IssueEvent, IssueEventKind, IssueFilter, IssueOpeners, IssueRepos, IssueState,
    IssueStateChange, IssueStore, IssueViewer, IssueVisibility, Label, LabelEdit, Milestone,
    MilestoneCursor, MilestoneEdit, MilestoneEvent, MilestoneEventKind, MilestoneFilter,
    MilestoneOwner, MilestoneRef, MilestoneScope, MilestoneStamp, NewIssue, NewIssueComment,
    NewLabel, NewMilestone, REPO_LABELS_MAX, REPO_MILESTONES_MAX, SearchQuery, search_words,
};
use crate::paging::ItemCursor;
use crate::sync::Locked;
use crate::types::{AccountId, TeamId};

#[derive(Clone)]
struct CommentRow {
    comment: IssueComment,
    deleted: bool,
}

#[derive(Default, Clone)]
pub(super) struct IssueData {
    /// The last issue number given.
    last_number: u64,
    issues: BTreeMap<u64, Issue>,
    comments: Vec<CommentRow>,
    events: Vec<IssueEvent>,
    labels: Vec<Label>,
    item_labels: BTreeSet<(u64, u64)>,
    assignees: Vec<(u64, UserId)>,
    team_assignees: Vec<(u64, AssignedTeam)>,
    /// The milestone id each issue is in.
    item_milestones: BTreeMap<u64, u64>,
    openers: IssueOpeners,
}

fn too_many(of: &str, max: usize, what: &str) -> PynError {
    PynError::InvalidRequest(format!("{of} takes at most {max} {what}"))
}

/// The milestones of one owner and their history.
#[derive(Default, Clone)]
pub(super) struct MilestoneBook {
    /// The last milestone number given.
    last_number: u64,
    /// By number, without their counts.
    rows: BTreeMap<u64, Milestone>,
    events: Vec<MilestoneEvent>,
}

impl MilestoneBook {
    pub(super) fn names_person(&self, is: impl Fn(&UserId) -> bool) -> bool {
        self.events
            .iter()
            .any(|e| is(&e.actor) || e.acting_admin.as_ref().is_some_and(&is))
    }

    pub(super) fn rename_user(&mut self, old: &UserId, new: &UserId) {
        let swap = |u: &mut UserId| {
            if u == old {
                *u = new.clone();
            }
        };
        for e in &mut self.events {
            swap(&mut e.actor);
            e.acting_admin.iter_mut().for_each(swap);
        }
    }

    fn title_taken(&self, title: &str, except: u64) -> bool {
        let title = title.to_lowercase();
        self.rows
            .values()
            .any(|m| m.number != except && m.title.to_lowercase() == title)
    }
}

/// What an event says besides its issue and actor.
struct Note {
    kind: IssueEventKind,
    visibility: IssueVisibility,
    subject: Option<UserId>,
    from: Option<String>,
    to: Option<String>,
    milestone: Option<MilestoneStamp>,
}

impl Note {
    fn new(kind: IssueEventKind, visibility: IssueVisibility) -> Self {
        Self {
            kind,
            visibility,
            subject: None,
            from: None,
            to: None,
            milestone: None,
        }
    }

    /// The event of putting an issue in `m` or taking it out, naming it as it is titled now.
    fn milestone(kind: IssueEventKind, visibility: IssueVisibility, m: &Milestone) -> Self {
        let mut note = Self::new(kind, visibility);
        note.milestone = Some(stamp(m));
        let title = Some(m.title.clone());
        match kind {
            IssueEventKind::Demilestoned => note.from = title,
            _ => note.to = title,
        }
        note
    }
}

fn stamp(m: &Milestone) -> MilestoneStamp {
    MilestoneStamp {
        id: m.id,
        scope: m.scope,
    }
}

impl IssueData {
    /// Whether anyone `is` accepts wrote, closed, commented, acted or was assigned here.
    pub(super) fn names_person(&self, is: impl Fn(&UserId) -> bool) -> bool {
        let any = |people: [Option<&UserId>; 3]| people.into_iter().flatten().any(&is);
        self.issues.values().any(|i| {
            any([
                Some(&i.author),
                i.acting_admin.as_ref(),
                i.closed_by.as_ref(),
            ])
        }) || self.comments.iter().any(|c| {
            any([
                Some(&c.comment.author),
                c.comment.acting_admin.as_ref(),
                None,
            ])
        }) || self
            .events
            .iter()
            .any(|e| any([Some(&e.actor), e.acting_admin.as_ref(), e.subject.as_ref()]))
            || self.assignees.iter().any(|(_, u)| is(u))
    }

    pub(super) fn rename_user(&mut self, old: &UserId, new: &UserId) {
        let swap = |u: &mut UserId| {
            if u == old {
                *u = new.clone();
            }
        };
        for i in self.issues.values_mut() {
            swap(&mut i.author);
            i.acting_admin.iter_mut().for_each(swap);
            i.closed_by.iter_mut().for_each(swap);
        }
        for c in &mut self.comments {
            swap(&mut c.comment.author);
            c.comment.acting_admin.iter_mut().for_each(swap);
        }
        for e in &mut self.events {
            swap(&mut e.actor);
            e.acting_admin.iter_mut().for_each(swap);
            e.subject.iter_mut().for_each(swap);
        }
        self.assignees.iter_mut().for_each(|(_, u)| swap(u));
    }
}

/// Title then body, as one text: a phrase may run from one into the other.
fn issue_words(i: &Issue) -> Vec<String> {
    let mut words = search_words(&i.title);
    words.extend(search_words(&i.body));
    words
}

fn rank_key(query: &SearchQuery, i: &Issue) -> (u32, u64) {
    let rank = query.rank(&search_words(&i.title), &search_words(&i.body));
    (rank, i.number)
}

impl IssueData {
    fn search_matches(&self, query: &SearchQuery, issue: &Issue, viewer: IssueViewer) -> bool {
        let mut texts = vec![issue_words(issue)];
        texts.extend(
            self.comments
                .iter()
                .filter(|c| {
                    c.comment.number == issue.number
                        && !c.deleted
                        && viewer.sees(c.comment.visibility)
                })
                .map(|c| search_words(&c.comment.body)),
        );
        query.matches(|term| texts.iter().any(|text| term.found_in(text)))
    }
}

impl State {
    /// True when the state changed; a reopen also restores the issue's board items.
    pub(super) fn change_issue_state(
        &mut self,
        repo: &RepoId,
        number: u64,
        change: IssueStateChange,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<bool> {
        self.ensure_not_deleted(repo)?;
        let row = self.issue_row(repo, number, viewer)?;
        let own = matches!(
            change,
            IssueStateChange::CloseOwn(_) | IssueStateChange::ReopenOwn
        );
        if own && row.closed_by.as_ref().is_some_and(|u| u != actor.user) {
            return Err(PynError::Forbidden(Permission::Checkin));
        }
        let note = match change {
            IssueStateChange::Close(reason) | IssueStateChange::CloseOwn(reason)
                if row.state != IssueState::Closed || row.state_reason != Some(reason) =>
            {
                row.state = IssueState::Closed;
                row.state_reason = Some(reason);
                row.closed_at = Some(now);
                row.closed_by = Some(actor.user.clone());
                let mut note = Note::new(IssueEventKind::Closed, row.visibility);
                note.to = Some(reason.as_str().to_string());
                Some(note)
            }
            IssueStateChange::Reopen | IssueStateChange::ReopenOwn
                if row.state != IssueState::Open =>
            {
                row.state = IssueState::Open;
                row.state_reason = None;
                row.closed_at = None;
                row.closed_by = None;
                Some(Note::new(IssueEventKind::Reopened, row.visibility))
            }
            _ => None,
        };
        let Some(note) = note else {
            return Ok(false);
        };
        row.updated_at = now;
        let reopened = note.kind == IssueEventKind::Reopened;
        self.note_issue(repo, number, actor, now, note);
        if reopened {
            self.restore_cards(repo, number, actor, now);
        }
        Ok(true)
    }

    fn issue_view(&self, data: &IssueData, row: &Issue, viewer: IssueViewer) -> Issue {
        let number = row.number;
        let mut labels: Vec<Label> = data
            .labels
            .iter()
            .filter(|l| data.item_labels.contains(&(number, l.id)))
            .cloned()
            .collect();
        labels.sort_by_key(|l| l.name.to_lowercase());
        let comments = data
            .comments
            .iter()
            .filter(|c| {
                c.comment.number == number && !c.deleted && viewer.sees(c.comment.visibility)
            })
            .count();
        Issue {
            assignees: data
                .assignees
                .iter()
                .filter(|(n, _)| *n == number)
                .map(|(_, u)| u.clone())
                .collect(),
            team_assignees: data
                .team_assignees
                .iter()
                .filter(|(n, _)| *n == number && viewer == IssueViewer::Team)
                .map(|(_, t)| t.clone())
                .collect(),
            labels,
            milestone: data
                .item_milestones
                .get(&number)
                .and_then(|id| self.milestone_by_id(*id))
                .map(|(_, m)| MilestoneRef {
                    id: m.id,
                    scope: m.scope,
                    number: m.number,
                    title: m.title.clone(),
                }),
            comments: crate::types::count_u32(comments),
            ..row.clone()
        }
    }

    /// The row of an issue `viewer` can see.
    fn visible_issue(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
    ) -> Option<(&IssueData, &Issue)> {
        let data = self.issues.get(repo)?;
        let row = data.issues.get(&number)?;
        viewer.sees(row.visibility).then_some((data, row))
    }

    pub(super) fn view(&self, repo: &RepoId, number: u64, viewer: IssueViewer) -> Result<Issue> {
        self.visible_issue(repo, number, viewer)
            .map(|(data, row)| self.issue_view(data, row, viewer))
            .ok_or(PynError::IssueNotFound(number))
    }

    fn assigned(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Vec<(RepoId, Issue)> {
        let mut out = Vec::new();
        for repo in self.issues.keys() {
            let Some(viewer) = repos.viewer(repo) else {
                continue;
            };
            let filter = IssueFilter {
                state,
                assignee: Some(user.clone()),
                ..IssueFilter::default()
            };
            let found = self.matching(repo, &filter, viewer);
            out.extend(found.into_iter().map(|i| (repo.clone(), i)));
        }
        out
    }

    fn team_assigned(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Vec<(RepoId, Issue)> {
        let mut out = Vec::new();
        for (repo, data) in &self.issues {
            let Some(viewer) = repos.viewer(repo) else {
                continue;
            };
            let filter = IssueFilter {
                state,
                ..IssueFilter::default()
            };
            let found = self.matching(repo, &filter, viewer);
            out.extend(
                found
                    .into_iter()
                    .filter(|i| {
                        !i.assignees.contains(user)
                            && data
                                .team_assignees
                                .iter()
                                .any(|(n, t)| *n == i.number && teams.contains(&t.id))
                    })
                    .map(|i| (repo.clone(), i)),
            );
        }
        out
    }

    fn matching(&self, repo: &RepoId, filter: &IssueFilter, viewer: IssueViewer) -> Vec<Issue> {
        let Some(data) = self.issues.get(repo) else {
            return Vec::new();
        };
        let mut found: Vec<Issue> = data
            .issues
            .values()
            .rev()
            .filter(|row| viewer.sees(row.visibility))
            .map(|row| self.issue_view(data, row, viewer))
            .filter(|i| {
                filter.state.is_none_or(|s| i.state == s)
                    && filter
                        .issue_type
                        .as_ref()
                        .is_none_or(|t| &i.issue_type == t)
                    && filter.author.as_ref().is_none_or(|a| &i.author == a)
                    && filter
                        .assignee
                        .as_ref()
                        .is_none_or(|a| i.assignees.contains(a))
                    && filter
                        .label
                        .is_none_or(|l| i.labels.iter().any(|x| x.id == l))
                    && filter.milestone.is_none_or(|m| {
                        let held = i.milestone.as_ref().map(|x| (x.scope, x.number));
                        match m {
                            MilestoneFilter::Any => held.is_some(),
                            MilestoneFilter::None => held.is_none(),
                            MilestoneFilter::Number(scope, n) => held == Some((scope, n)),
                        }
                    })
                    && filter
                        .search
                        .as_ref()
                        .is_none_or(|q| data.search_matches(q, i, viewer))
            })
            .collect();
        if let Some(query) = &filter.search {
            found.sort_by_cached_key(|i| std::cmp::Reverse(rank_key(query, i)));
        }
        found
    }

    /// The row of an issue `viewer` can see, to write.
    fn issue_row(&mut self, repo: &RepoId, number: u64, viewer: IssueViewer) -> Result<&mut Issue> {
        self.issues
            .get_mut(repo)
            .and_then(|d| d.issues.get_mut(&number))
            .filter(|i| viewer.sees(i.visibility))
            .ok_or(PynError::IssueNotFound(number))
    }

    fn comment_row(
        &mut self,
        repo: &RepoId,
        number: u64,
        id: u64,
        viewer: IssueViewer,
    ) -> Result<&mut CommentRow> {
        self.issues
            .get_mut(repo)
            .and_then(|d| {
                d.comments.iter_mut().find(|c| {
                    c.comment.id == id
                        && c.comment.number == number
                        && !c.deleted
                        && viewer.sees(c.comment.visibility)
                })
            })
            .ok_or(PynError::IssueCommentNotFound(id))
    }

    fn note_issue(
        &mut self,
        repo: &RepoId,
        number: u64,
        actor: Actor<'_>,
        at: DateTime<Utc>,
        note: Note,
    ) {
        self.issue_ids += 1;
        let event = IssueEvent {
            id: self.issue_ids,
            number,
            kind: note.kind,
            visibility: note.visibility,
            actor: actor.user.clone(),
            acting_admin: actor.acting_admin.cloned(),
            at,
            subject: note.subject,
            from: note.from,
            to: note.to,
            milestone: note.milestone,
        };
        self.issues
            .entry(repo.clone())
            .or_default()
            .events
            .push(event);
    }

    fn label_taken(&self, repo: &RepoId, name: &str, except: u64) -> bool {
        let name = name.to_lowercase();
        self.issues.get(repo).is_some_and(|d| {
            d.labels
                .iter()
                .any(|l| l.id != except && l.name.to_lowercase() == name)
        })
    }

    fn milestone_by_id(&self, id: u64) -> Option<(&MilestoneOwner, &Milestone)> {
        self.milestones
            .iter()
            .find_map(|(owner, book)| Some((owner, book.rows.values().find(|m| m.id == id)?)))
    }

    fn milestone_row(&self, owner: &MilestoneOwner, number: u64) -> Result<&Milestone> {
        self.milestones
            .get(owner)
            .and_then(|b| b.rows.get(&number))
            .ok_or(PynError::MilestoneNotFound(number))
    }

    /// The milestone with the counts of the issues `repos` may see.
    fn milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Milestone> {
        let mut found = self.milestone_row(owner, number)?.clone();
        for (_, issue) in self.held_by(found.id, repos) {
            match issue.state {
                IssueState::Open => found.open_issues += 1,
                IssueState::Closed => found.closed_issues += 1,
            }
        }
        Ok(found)
    }

    /// The rows of the issues in milestone `id` that `repos` may see.
    fn held_by<'a>(&'a self, id: u64, repos: &IssueRepos) -> Vec<(&'a RepoId, &'a Issue)> {
        let mut out = Vec::new();
        for (repo, data) in &self.issues {
            let Some(viewer) = repos.viewer(repo) else {
                continue;
            };
            for (number, _) in data.item_milestones.iter().filter(|(_, m)| **m == id) {
                if let Some(i) = data
                    .issues
                    .get(number)
                    .filter(|i| viewer.sees(i.visibility))
                {
                    out.push((repo, i));
                }
            }
        }
        out
    }

    fn milestones_of(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
    ) -> Result<Vec<Milestone>> {
        let mut out = Vec::new();
        for m in self
            .milestones
            .get(owner)
            .into_iter()
            .flat_map(|b| b.rows.values())
        {
            if state.is_some_and(|s| m.state != s) {
                continue;
            }
            let m = self.milestone(owner, m.number, repos)?;
            if !held || m.open_issues + m.closed_issues > 0 {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.cursor().sort_key());
        Ok(out)
    }

    fn note_milestone(
        &mut self,
        owner: &MilestoneOwner,
        m: &Milestone,
        actor: Actor<'_>,
        at: DateTime<Utc>,
        (kind, from, to): (MilestoneEventKind, Option<String>, Option<String>),
    ) {
        self.issue_ids += 1;
        let event = MilestoneEvent {
            id: self.issue_ids,
            milestone: stamp(m),
            number: m.number,
            kind,
            actor: actor.user.clone(),
            acting_admin: actor.acting_admin.cloned(),
            at,
            title: m.title.clone(),
            due_on: m.due_on,
            from,
            to,
        };
        self.milestones
            .entry(owner.clone())
            .or_default()
            .events
            .push(event);
    }

    fn remove_milestone(
        &mut self,
        owner: &MilestoneOwner,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let gone = self.milestone_row(owner, number)?.clone();
        if let Some(book) = self.milestones.get_mut(owner) {
            book.rows.remove(&number);
        }
        let mut held = Vec::new();
        for (repo, data) in &mut self.issues {
            data.item_milestones.retain(|issue, m| {
                let keep = *m != gone.id;
                if !keep {
                    held.push((repo.clone(), *issue));
                }
                keep
            });
        }
        held.sort();
        for (repo, issue) in held {
            let row = self.issue_row(&repo, issue, IssueViewer::Team)?;
            row.updated_at = now;
            let visibility = row.visibility;
            let note = Note::milestone(IssueEventKind::Demilestoned, visibility, &gone);
            self.note_issue(&repo, issue, actor, now, note);
        }
        let description = Some(gone.description.clone());
        let event = (MilestoneEventKind::Deleted, description, None);
        self.note_milestone(owner, &gone, actor, now, event);
        Ok(())
    }

    fn milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<Vec<(RepoId, Issue)>> {
        let owner = MilestoneOwner::Organization(org.clone());
        let id = self.milestone_row(&owner, number)?.id;
        let found = self.held_by(id, repos);
        Ok(found
            .into_iter()
            .filter(|(_, i)| state.is_none_or(|s| i.state == s))
            .filter_map(|(repo, i)| {
                let viewer = repos.viewer(repo)?;
                let data = self.issues.get(repo)?;
                Some((repo.clone(), self.issue_view(data, i, viewer)))
            })
            .collect())
    }

    fn label(&self, repo: &RepoId, id: u64) -> Result<Label> {
        self.issues
            .get(repo)
            .and_then(|d| d.labels.iter().find(|l| l.id == id))
            .cloned()
            .ok_or(PynError::LabelNotFound(id))
    }
}

#[async_trait::async_trait]
impl IssueStore for MemoryMetadataStore {
    async fn assigned_issue_repos(&self, user: &UserId) -> Result<Vec<RepoId>> {
        let st = self.state.locked();
        Ok(st
            .issues
            .iter()
            .filter(|(_, d)| d.assignees.iter().any(|(_, u)| u == user))
            .map(|(repo, _)| repo.clone())
            .collect())
    }

    async fn open_issue_assignments(
        &self,
        repos: &[RepoId],
        users: &[UserId],
    ) -> Result<Vec<(RepoId, u64, UserId)>> {
        let st = self.state.locked();
        let mut found = Vec::new();
        for repo in repos {
            let Some(data) = st.issues.get(repo) else {
                continue;
            };
            for (number, user) in &data.assignees {
                let open = data
                    .issues
                    .get(number)
                    .is_some_and(|i| i.state == IssueState::Open);
                if open && users.contains(user) {
                    found.push((repo.clone(), *number, user.clone()));
                }
            }
        }
        Ok(found)
    }

    async fn list_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>> {
        let mut found = self.state.locked().assigned(user, repos, state);
        found.retain(|(r, i)| after.is_none_or(|c| c.precedes(i.created_at, r, i.number)));
        found.sort_by(|(ra, a), (rb, b)| {
            (b.created_at, ra, b.number).cmp(&(a.created_at, rb, a.number))
        });
        found.truncate(limit);
        Ok(found)
    }

    async fn count_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        Ok(self.state.locked().assigned(user, repos, state).len() as u64)
    }

    async fn list_team_assigned_issues(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>> {
        let mut found = self.state.locked().team_assigned(user, teams, repos, state);
        found.retain(|(r, i)| after.is_none_or(|c| c.precedes(i.created_at, r, i.number)));
        found.sort_by(|(ra, a), (rb, b)| {
            (b.created_at, ra, b.number).cmp(&(a.created_at, rb, a.number))
        });
        found.truncate(limit);
        Ok(found)
    }

    async fn count_team_assigned_issues(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        let st = self.state.locked();
        Ok(st.team_assigned(user, teams, repos, state).len() as u64)
    }

    async fn assign_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        team: &AssignedTeam,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        st.issue_row(repo, number, viewer)?;
        let data = st.issues.entry(repo.clone()).or_default();
        // A deleted team's assignment gives way to the team that has since taken its slug.
        data.team_assignees
            .retain(|(n, t)| *n != number || t.slug != team.slug || t.id == team.id);
        let held: Vec<_> = data
            .team_assignees
            .iter()
            .filter(|(n, _)| *n == number)
            .collect();
        if held.iter().any(|(_, t)| t.id == team.id) {
            return st.view(repo, number, viewer);
        }
        if held.len() >= ISSUE_ASSIGNEES_MAX {
            return Err(too_many("an issue", ISSUE_ASSIGNEES_MAX, "teams"));
        }
        data.team_assignees.push((number, team.clone()));
        let mut note = Note::new(IssueEventKind::TeamAssigned, IssueVisibility::Internal);
        note.to = Some(team.slug.clone());
        st.note_issue(repo, number, actor, now, note);
        st.view(repo, number, viewer)
    }

    async fn unassign_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        slug: &str,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        st.issue_row(repo, number, viewer)?;
        let data = st.issues.entry(repo.clone()).or_default();
        let before = data.team_assignees.len();
        data.team_assignees
            .retain(|(n, t)| *n != number || t.slug != slug);
        if data.team_assignees.len() == before {
            return st.view(repo, number, viewer);
        }
        let mut note = Note::new(IssueEventKind::TeamUnassigned, IssueVisibility::Internal);
        note.from = Some(slug.to_string());
        st.note_issue(repo, number, actor, now, note);
        st.view(repo, number, viewer)
    }

    async fn unassign_open_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        team: &TeamId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        if st.issue_row(repo, number, IssueViewer::Team)?.state != IssueState::Open {
            return Ok(false);
        }
        let data = st.issues.entry(repo.clone()).or_default();
        let found = data
            .team_assignees
            .iter()
            .position(|(n, t)| *n == number && t.id == *team);
        let Some(at) = found else {
            return Ok(false);
        };
        let (_, gone) = data.team_assignees.remove(at);
        let mut note = Note::new(IssueEventKind::TeamUnassigned, IssueVisibility::Internal);
        note.from = Some(gone.slug);
        st.note_issue(repo, number, actor, now, note);
        Ok(true)
    }

    async fn open_issue_team_assignments(
        &self,
        repos: &[RepoId],
    ) -> Result<Vec<(RepoId, u64, AssignedTeam)>> {
        let st = self.state.locked();
        let mut found = Vec::new();
        for repo in repos {
            let Some(data) = st.issues.get(repo) else {
                continue;
            };
            for (number, team) in &data.team_assignees {
                let open = data
                    .issues
                    .get(number)
                    .is_some_and(|i| i.state == IssueState::Open);
                if open {
                    found.push((repo.clone(), *number, team.clone()));
                }
            }
        }
        Ok(found)
    }

    async fn rename_assigned_team(&self, team: &TeamId, name: &str) -> Result<()> {
        let mut st = self.state.locked();
        for data in st.issues.values_mut() {
            for (_, held) in &mut data.team_assignees {
                if held.id == *team {
                    held.name = name.to_string();
                }
            }
        }
        Ok(())
    }

    async fn create_issue(&self, repo: &RepoId, new: NewIssue) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let number = st.issues.get(repo).map_or(0, |d| d.last_number) + 1;
        let issue = Issue {
            number,
            title: new.title,
            body: new.body,
            issue_type: new.issue_type,
            state: IssueState::Open,
            state_reason: None,
            visibility: new.visibility,
            author: new.author,
            acting_admin: new.acting_admin,
            created_at: new.now,
            updated_at: new.now,
            closed_at: None,
            closed_by: None,
            assignees: Vec::new(),
            team_assignees: Vec::new(),
            labels: Vec::new(),
            milestone: None,
            comments: 0,
        };
        let data = st.issues.entry(repo.clone()).or_default();
        let (author, admin) = (issue.author.clone(), issue.acting_admin.clone());
        let visibility = issue.visibility;
        data.last_number = number;
        data.issues.insert(number, issue);
        let actor = Actor {
            user: &author,
            acting_admin: admin.as_ref(),
            agent: None,
        };
        for id in new.labels {
            let Ok(label) = st.label(repo, id) else {
                continue;
            };
            let data = st.issues.entry(repo.clone()).or_default();
            if data.item_labels.insert((number, id)) {
                let mut note = Note::new(IssueEventKind::Labeled, visibility);
                note.to = Some(label.name);
                st.note_issue(repo, number, actor, new.now, note);
            }
        }
        for user in new.assignees {
            let data = st.issues.entry(repo.clone()).or_default();
            data.assignees.push((number, user.clone()));
            let mut note = Note::new(IssueEventKind::Assigned, visibility);
            note.subject = Some(user);
            st.note_issue(repo, number, actor, new.now, note);
        }
        st.view(repo, number, IssueViewer::Team)
    }

    async fn get_issue(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
    ) -> Result<Option<Issue>> {
        let st = self.state.locked();
        Ok(st
            .visible_issue(repo, number, viewer)
            .map(|(data, row)| st.issue_view(data, row, viewer)))
    }

    async fn list_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<Issue>> {
        let state = self.state.locked();
        let mut out = state.matching(repo, filter, viewer);
        match (&filter.search, before) {
            (_, None) => {}
            (None, Some(b)) => out.retain(|i| i.number < b),
            (Some(query), Some(b)) => match state.view(repo, b, viewer) {
                Ok(cursor) => {
                    let cursor = rank_key(query, &cursor);
                    out.retain(|i| rank_key(query, i) < cursor);
                }
                Err(_) => out.clear(),
            },
        }
        out.truncate(limit);
        Ok(out)
    }

    async fn count_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
    ) -> Result<u64> {
        Ok(self.state.locked().matching(repo, filter, viewer).len() as u64)
    }

    async fn edit_issue(
        &self,
        repo: &RepoId,
        number: u64,
        edit: IssueEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let row = st.issue_row(repo, number, viewer)?;
        let to_visibility = edit
            .visibility
            .filter(|v| viewer == IssueViewer::Team && *v != row.visibility);
        // A change of visibility has an internal side, and its events take that one.
        let seen = match to_visibility {
            Some(_) => IssueVisibility::Internal,
            None => row.visibility,
        };
        let mut notes = Vec::new();
        let mut changed = false;
        if let Some(title) = edit.title.filter(|t| t != &row.title) {
            let mut note = Note::new(IssueEventKind::Retitled, seen);
            note.from = Some(std::mem::replace(&mut row.title, title.clone()));
            note.to = Some(title);
            notes.push(note);
        }
        if let Some(body) = edit.body.filter(|b| b != &row.body) {
            row.body = body;
            changed = true;
            if &row.author != actor.user || actor.acting_admin.is_some() {
                notes.push(Note::new(IssueEventKind::BodyEdited, seen));
            }
        }
        if let Some(t) = edit.issue_type.filter(|t| t != &row.issue_type) {
            let mut note = Note::new(IssueEventKind::Retyped, seen);
            note.from = Some(row.issue_type.as_str().to_string());
            note.to = Some(t.as_str().to_string());
            row.issue_type = t;
            notes.push(note);
        }
        if let Some(v) = to_visibility {
            let mut note = Note::new(IssueEventKind::VisibilityChanged, seen);
            note.from = Some(row.visibility.as_str().to_string());
            note.to = Some(v.as_str().to_string());
            row.visibility = v;
            notes.push(note);
        }
        if changed || !notes.is_empty() {
            row.updated_at = now;
        }
        for note in notes {
            st.note_issue(repo, number, actor, now, note);
        }
        st.view(repo, number, viewer)
    }

    async fn set_issue_state(
        &self,
        repo: &RepoId,
        number: u64,
        change: IssueStateChange,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.change_issue_state(repo, number, change, actor, now, viewer)?;
        st.view(repo, number, viewer)
    }

    async fn add_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        new: NewIssueComment,
        viewer: IssueViewer,
    ) -> Result<IssueComment> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let visibility = match (st.issue_row(repo, number, viewer)?.visibility, viewer) {
            (IssueVisibility::Internal, _) => IssueVisibility::Internal,
            (_, IssueViewer::Team) => new.visibility,
            (_, IssueViewer::Outsider) => IssueVisibility::Public,
        };
        if visibility == IssueVisibility::Public {
            st.issue_row(repo, number, viewer)?.updated_at = new.now;
        }
        st.issue_ids += 1;
        let comment = IssueComment {
            id: st.issue_ids,
            number,
            author: new.author,
            acting_admin: new.acting_admin,
            body: new.body,
            visibility,
            created_at: new.now,
            edited_at: None,
        };
        st.issues
            .entry(repo.clone())
            .or_default()
            .comments
            .push(CommentRow {
                comment: comment.clone(),
                deleted: false,
            });
        Ok(comment)
    }

    async fn get_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        viewer: IssueViewer,
    ) -> Result<Option<IssueComment>> {
        let st = self.state.locked();
        Ok(st
            .visible_issue(repo, number, viewer)
            .and_then(|(data, _)| {
                data.comments
                    .iter()
                    .find(|c| {
                        c.comment.id == id
                            && c.comment.number == number
                            && !c.deleted
                            && viewer.sees(c.comment.visibility)
                    })
                    .map(|c| c.comment.clone())
            }))
    }

    async fn list_issue_comments(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<IssueComment>> {
        let st = self.state.locked();
        let (data, _) = st
            .visible_issue(repo, number, viewer)
            .ok_or(PynError::IssueNotFound(number))?;
        Ok(data
            .comments
            .iter()
            .filter(|c| {
                c.comment.number == number
                    && !c.deleted
                    && viewer.sees(c.comment.visibility)
                    && after.is_none_or(|a| c.comment.id > a)
            })
            .take(limit)
            .map(|c| c.comment.clone())
            .collect())
    }

    async fn edit_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        body: &str,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<IssueComment> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        st.issue_row(repo, number, viewer)?;
        let row = st.comment_row(repo, number, id, viewer)?;
        row.comment.body = body.to_string();
        row.comment.edited_at = Some(now);
        let row = row.clone();
        if row.comment.visibility == IssueVisibility::Public {
            st.issue_row(repo, number, viewer)?.updated_at = now;
        }
        Ok(row.comment)
    }

    async fn delete_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<()> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let issue = st.issue_row(repo, number, viewer)?.visibility;
        let row = st.comment_row(repo, number, id, viewer)?;
        row.deleted = true;
        row.comment.body.clear();
        let mut note = Note::new(IssueEventKind::CommentDeleted, issue);
        if row.comment.visibility == IssueVisibility::Public {
            st.issue_row(repo, number, viewer)?.updated_at = now;
        } else {
            note.visibility = IssueVisibility::Internal;
        }
        st.note_issue(repo, number, actor, now, note);
        Ok(())
    }

    async fn issue_events(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<IssueEvent>> {
        let st = self.state.locked();
        let (data, _) = st
            .visible_issue(repo, number, viewer)
            .ok_or(PynError::IssueNotFound(number))?;
        Ok(data
            .events
            .iter()
            .filter(|e| {
                e.number == number && viewer.sees(e.visibility) && after.is_none_or(|a| e.id > a)
            })
            .take(limit)
            .cloned()
            .collect())
    }

    async fn is_issue_author(
        &self,
        repo: &RepoId,
        number: u64,
        comment: Option<u64>,
        user: &UserId,
    ) -> Result<bool> {
        let st = self.state.locked();
        let Some(data) = st.issues.get(repo) else {
            return Ok(false);
        };
        Ok(match comment {
            None => data.issues.get(&number).is_some_and(|i| &i.author == user),
            Some(id) => data.comments.iter().any(|c| {
                c.comment.id == id && c.comment.number == number && &c.comment.author == user
            }),
        })
    }

    async fn issue_openers(&self, repo: &RepoId) -> Result<IssueOpeners> {
        let st = self.state.locked();
        Ok(st.issues.get(repo).map(|d| d.openers).unwrap_or_default())
    }

    async fn set_issue_openers(&self, repo: &RepoId, openers: IssueOpeners) -> Result<()> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        st.issues.entry(repo.clone()).or_default().openers = openers;
        Ok(())
    }

    async fn create_label(&self, repo: &RepoId, new: NewLabel) -> Result<Label> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        if st.label_taken(repo, &new.name, 0) {
            return Err(PynError::LabelExists(new.name));
        }
        if st.issues.get(repo).map_or(0, |d| d.labels.len()) >= REPO_LABELS_MAX {
            return Err(too_many("a repository", REPO_LABELS_MAX, "labels"));
        }
        st.issue_ids += 1;
        let label = Label {
            id: st.issue_ids,
            name: new.name,
            color: new.color,
            description: new.description,
        };
        st.issues
            .entry(repo.clone())
            .or_default()
            .labels
            .push(label.clone());
        Ok(label)
    }

    async fn list_labels(&self, repo: &RepoId) -> Result<Vec<Label>> {
        let st = self.state.locked();
        let mut out = st
            .issues
            .get(repo)
            .map_or_else(Vec::new, |d| d.labels.clone());
        out.sort_by_key(|l| l.name.to_lowercase());
        Ok(out)
    }

    async fn labels_named(&self, repos: &[RepoId], names: &[String]) -> Result<Vec<String>> {
        let st = self.state.locked();
        let books = repos.iter().filter_map(|r| st.issues.get(r));
        let held = books.flat_map(|d| d.labels.iter().map(|l| &l.name));
        let named = held.filter(|n| names.contains(&n.to_lowercase()));
        Ok(named.cloned().collect())
    }

    async fn milestones_named(
        &self,
        owners: &[MilestoneOwner],
        titles: &[String],
    ) -> Result<Vec<String>> {
        let st = self.state.locked();
        let books = owners.iter().filter_map(|o| st.milestones.get(o));
        let held = books.flat_map(|b| b.rows.values().map(|m| &m.title));
        let named = held.filter(|t| titles.contains(&t.to_lowercase()));
        Ok(named.cloned().collect())
    }

    async fn edit_label(&self, repo: &RepoId, id: u64, edit: LabelEdit) -> Result<Label> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let mut label = st.label(repo, id)?;
        if let Some(name) = edit.name {
            if st.label_taken(repo, &name, id) {
                return Err(PynError::LabelExists(name));
            }
            label.name = name;
        }
        label.color = edit.color.unwrap_or(label.color);
        label.description = edit.description.unwrap_or(label.description);
        let data = st.issues.entry(repo.clone()).or_default();
        for l in data.labels.iter_mut().filter(|l| l.id == id) {
            *l = label.clone();
        }
        Ok(label)
    }

    async fn delete_label(&self, repo: &RepoId, id: u64) -> Result<()> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        st.label(repo, id)?;
        let data = st.issues.entry(repo.clone()).or_default();
        data.labels.retain(|l| l.id != id);
        data.item_labels.retain(|(_, l)| *l != id);
        Ok(())
    }

    async fn set_issue_label(
        &self,
        repo: &RepoId,
        number: u64,
        label: u64,
        on: bool,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let visibility = st.issue_row(repo, number, viewer)?.visibility;
        let name = st.label(repo, label)?.name;
        let data = st.issues.entry(repo.clone()).or_default();
        let held = data
            .item_labels
            .iter()
            .filter(|(n, _)| *n == number)
            .count();
        if on && held >= ISSUE_LABELS_MAX && !data.item_labels.contains(&(number, label)) {
            return Err(too_many("an issue", ISSUE_LABELS_MAX, "labels"));
        }
        let changed = match on {
            true => data.item_labels.insert((number, label)),
            false => data.item_labels.remove(&(number, label)),
        };
        if changed {
            let kind = if on {
                IssueEventKind::Labeled
            } else {
                IssueEventKind::Unlabeled
            };
            let mut note = Note::new(kind, visibility);
            *(if on { &mut note.to } else { &mut note.from }) = Some(name);
            st.issue_row(repo, number, viewer)?.updated_at = now;
            st.note_issue(repo, number, actor, now, note);
        }
        st.view(repo, number, viewer)
    }

    async fn set_issue_assignee(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        on: bool,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let visibility = st.issue_row(repo, number, viewer)?.visibility;
        let found = st.issues.get(repo).and_then(|d| {
            d.assignees
                .iter()
                .position(|(n, u)| *n == number && u == assignee)
        });
        let data = st.issues.entry(repo.clone()).or_default();
        let held = data.assignees.iter().filter(|(n, _)| *n == number).count();
        if on && found.is_none() && held >= ISSUE_ASSIGNEES_MAX {
            return Err(too_many("an issue", ISSUE_ASSIGNEES_MAX, "assignees"));
        }
        let kind = match (on, found) {
            (true, None) => {
                data.assignees.push((number, assignee.clone()));
                IssueEventKind::Assigned
            }
            (false, Some(at)) => {
                data.assignees.remove(at);
                IssueEventKind::Unassigned
            }
            _ => return st.view(repo, number, viewer),
        };
        let mut note = Note::new(kind, visibility);
        note.subject = Some(assignee.clone());
        st.issue_row(repo, number, viewer)?.updated_at = now;
        st.note_issue(repo, number, actor, now, note);
        st.view(repo, number, viewer)
    }

    async fn unassign_open_issue(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        #[cfg(feature = "test-support")]
        {
            use std::sync::atomic::Ordering::Relaxed;
            let failures = &self.unassign_failures;
            if failures
                .try_update(Relaxed, Relaxed, |n| n.checked_sub(1))
                .is_ok()
            {
                return Err(PynError::Storage("unassign failed".into()));
            }
        }
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let issue = st.issue_row(repo, number, IssueViewer::Team)?;
        if issue.state != IssueState::Open {
            return Ok(false);
        }
        let visibility = issue.visibility;
        let data = st.issues.entry(repo.clone()).or_default();
        let found = data
            .assignees
            .iter()
            .position(|(n, u)| *n == number && u == assignee);
        let Some(at) = found else {
            return Ok(false);
        };
        data.assignees.remove(at);
        let mut note = Note::new(IssueEventKind::Unassigned, visibility);
        note.subject = Some(assignee.clone());
        st.issue_row(repo, number, IssueViewer::Team)?.updated_at = now;
        st.note_issue(repo, number, actor, now, note);
        Ok(true)
    }

    async fn create_milestone(
        &self,
        owner: &MilestoneOwner,
        new: NewMilestone,
        actor: Actor<'_>,
    ) -> Result<Milestone> {
        let mut st = self.state.locked();
        if let MilestoneOwner::Repository(repo) = owner {
            st.ensure_not_deleted(repo)?;
        }
        let book = st.milestones.get(owner);
        if book.is_some_and(|b| b.title_taken(&new.title, 0)) {
            return Err(PynError::MilestoneExists(new.title));
        }
        if book.map_or(0, |b| b.rows.len()) >= REPO_MILESTONES_MAX {
            return Err(too_many("an owner", REPO_MILESTONES_MAX, "milestones"));
        }
        st.issue_ids += 1;
        let id = st.issue_ids;
        let book = st.milestones.entry(owner.clone()).or_default();
        book.last_number += 1;
        let milestone = Milestone {
            id,
            scope: owner.scope(),
            number: book.last_number,
            title: new.title,
            description: new.description,
            due_on: new.due_on,
            state: IssueState::Open,
            created_at: new.now,
            updated_at: new.now,
            closed_at: None,
            open_issues: 0,
            closed_issues: 0,
        };
        book.rows.insert(milestone.number, milestone.clone());
        let description = Some(milestone.description.clone());
        let event = (MilestoneEventKind::Created, None, description);
        st.note_milestone(owner, &milestone, actor, new.now, event);
        Ok(milestone)
    }

    async fn get_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Milestone> {
        self.state.locked().milestone(owner, number, repos)
    }

    async fn list_milestones(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
        after: Option<MilestoneCursor>,
        limit: usize,
    ) -> Result<Vec<Milestone>> {
        let mut out = self
            .state
            .locked()
            .milestones_of(owner, state, repos, held)?;
        out.retain(|m| after.is_none_or(|a| m.cursor().sort_key() > a.sort_key()));
        out.truncate(limit);
        Ok(out)
    }

    async fn count_milestones(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
    ) -> Result<u64> {
        let st = self.state.locked();
        Ok(st.milestones_of(owner, state, repos, held)?.len() as u64)
    }

    async fn edit_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        edit: MilestoneEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        repos: &IssueRepos,
    ) -> Result<(Milestone, Milestone)> {
        let mut st = self.state.locked();
        if let MilestoneOwner::Repository(repo) = owner {
            st.ensure_not_deleted(repo)?;
        }
        let before = st.milestone(owner, number, repos)?;
        let book = st.milestones.entry(owner.clone()).or_default();
        if let Some(title) = &edit.title
            && book.title_taken(title, number)
        {
            return Err(PynError::MilestoneExists(title.clone()));
        }
        if let Some(row) = book.rows.get_mut(&number) {
            let mut new = row.clone();
            new.title = edit.title.unwrap_or(new.title);
            new.description = edit.description.unwrap_or(new.description);
            new.due_on = edit.due_on.unwrap_or(new.due_on);
            if let Some(state) = edit.state.filter(|s| *s != new.state) {
                new.state = state;
                new.closed_at = (state == IssueState::Closed).then_some(now);
            }
            if new != *row {
                new.updated_at = now;
                *row = new;
            }
        }
        let after = st.milestone(owner, number, repos)?;
        for change in MilestoneEvent::changes(&before, &after) {
            st.note_milestone(owner, &after, actor, now, change);
        }
        Ok((before, after))
    }

    async fn delete_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut st = self.state.locked();
        if let MilestoneOwner::Repository(repo) = owner {
            st.ensure_not_deleted(repo)?;
        }
        st.remove_milestone(owner, number, actor, now)
    }

    async fn milestone_events(
        &self,
        owner: &MilestoneOwner,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<MilestoneEvent>> {
        let st = self.state.locked();
        Ok(st
            .milestones
            .get(owner)
            .into_iter()
            .flat_map(|b| &b.events)
            .filter(|e| after.is_none_or(|a| e.id > a))
            .take(limit)
            .cloned()
            .collect())
    }

    async fn set_issue_milestone(
        &self,
        repo: &RepoId,
        org: Option<&AccountId>,
        number: u64,
        milestone: Option<(MilestoneScope, u64)>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        viewer: IssueViewer,
    ) -> Result<Issue> {
        let mut st = self.state.locked();
        st.ensure_not_deleted(repo)?;
        let visibility = st.issue_row(repo, number, viewer)?.visibility;
        let new = milestone
            .map(|(scope, n)| {
                let owner = match scope {
                    MilestoneScope::Repository => MilestoneOwner::Repository(repo.clone()),
                    MilestoneScope::Organization => MilestoneOwner::Organization(
                        org.ok_or(PynError::MilestoneNotFound(n))?.clone(),
                    ),
                };
                st.milestone_row(&owner, n).cloned()
            })
            .transpose()?;
        let old = st
            .issues
            .get(repo)
            .and_then(|d| d.item_milestones.get(&number))
            .copied();
        if old == new.as_ref().map(|m| m.id) {
            return st.view(repo, number, viewer);
        }
        let old = old.and_then(|id| st.milestone_by_id(id).map(|(_, m)| m.clone()));
        let data = st.issues.entry(repo.clone()).or_default();
        match &new {
            Some(m) => data.item_milestones.insert(number, m.id),
            None => data.item_milestones.remove(&number),
        };
        st.issue_row(repo, number, viewer)?.updated_at = now;
        for (kind, m) in [
            (IssueEventKind::Demilestoned, old),
            (IssueEventKind::Milestoned, new),
        ] {
            if let Some(m) = m {
                let note = Note::milestone(kind, visibility, &m);
                st.note_issue(repo, number, actor, now, note);
            }
        }
        st.view(repo, number, viewer)
    }

    async fn milestoned_repos(&self, org: &AccountId) -> Result<Vec<RepoId>> {
        let st = self.state.locked();
        let owner = MilestoneOwner::Organization(org.clone());
        let ids: BTreeSet<u64> = st
            .milestones
            .get(&owner)
            .into_iter()
            .flat_map(|b| b.rows.values().map(|m| m.id))
            .collect();
        Ok(st
            .issues
            .iter()
            .filter(|(_, d)| d.item_milestones.values().any(|m| ids.contains(m)))
            .map(|(repo, _)| repo.clone())
            .collect())
    }

    async fn list_milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>> {
        let mut found = self
            .state
            .locked()
            .milestone_issues(org, number, repos, state)?;
        found.retain(|(r, i)| after.is_none_or(|c| c.precedes(i.created_at, r, i.number)));
        found.sort_by(|(ra, a), (rb, b)| {
            (b.created_at, ra, b.number).cmp(&(a.created_at, rb, a.number))
        });
        found.truncate(limit);
        Ok(found)
    }

    async fn count_milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        let st = self.state.locked();
        Ok(st.milestone_issues(org, number, repos, state)?.len() as u64)
    }
}
