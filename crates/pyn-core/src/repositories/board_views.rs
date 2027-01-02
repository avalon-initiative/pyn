//! Saved board views: whoever reads the board reads them, whoever manages it writes them.

use super::boards::Member;
use super::mine::ISSUES_READ;
use super::*;
use crate::access::Identity;
use crate::board_query::{Filter, FilterKey, redact_filter};
use crate::board_view::{SavedView, ViewEdit, ViewSettings, validate_view_name};
use crate::issue::{ISSUE_PAGE_MAX, IssueHost, MilestoneCursor, MilestoneOwner};

/// A view to add: what `edit` sets, over the view `from` or the defaults.
#[derive(Debug, Clone, Default)]
pub struct NewViewAsk {
    pub from: Option<u64>,
    pub edit: ViewEdit,
}

/// The private names some filters use that one caller may read, lowercase.
#[derive(Default)]
struct ReadableNames {
    org: String,
    repos: BTreeSet<String>,
    labels: BTreeSet<String>,
    milestones: BTreeSet<String>,
    teams: BTreeSet<String>,
}

impl ReadableNames {
    fn holds(&self, key: FilterKey, value: &str) -> bool {
        let lower = value.to_lowercase();
        let within = |name: &str| {
            name.split_once('/')
                .map(|(o, n)| (o == self.org, n.to_string()))
        };
        match key {
            FilterKey::Label => self.labels.contains(&lower),
            FilterKey::Milestone => self.milestones.contains(&lower),
            FilterKey::Repo => match within(&lower) {
                Some((ours, name)) => ours && self.repos.contains(&name),
                None => self.repos.contains(&lower),
            },
            FilterKey::Assignee => lower
                .strip_prefix('@')
                .and_then(within)
                .is_some_and(|(ours, slug)| ours && self.teams.contains(&slug)),
            _ => true,
        }
    }

    fn shown(&self, mut view: SavedView) -> SavedView {
        view.settings.filter = redact_filter(&view.settings.filter, |k, v| self.holds(k, v));
        view
    }
}

impl Repositories {
    /// What of the names in `views` the caller may read, looking only for the kinds they use.
    async fn readable_names(
        &self,
        who: &Identity,
        org: &UserId,
        member: &Member,
        views: &[SavedView],
    ) -> Result<ReadableNames> {
        let filters: Vec<Filter> = views
            .iter()
            .filter_map(|v| Filter::parse(&v.settings.filter).ok())
            .collect();
        let named: Vec<(FilterKey, String)> = filters
            .iter()
            .flat_map(Filter::private_names)
            .map(|(k, v)| (k, v.to_lowercase()))
            .collect();
        let wanted = |key| -> BTreeSet<&str> {
            let of = named.iter().filter(|(k, _)| *k == key);
            of.map(|(_, v)| v.as_str()).collect()
        };
        let mut out = ReadableNames {
            org: org.as_str().to_lowercase(),
            ..ReadableNames::default()
        };
        if !wanted(FilterKey::Assignee).is_empty() && self.access.reads_teams(who, org).await? {
            out.teams = member.teams.iter().map(|t| t.slug.to_lowercase()).collect();
        }
        let (labels, mut milestones) = (wanted(FilterKey::Label), wanted(FilterKey::Milestone));
        if labels.is_empty() && milestones.is_empty() && wanted(FilterKey::Repo).is_empty() {
            return Ok(out);
        }
        let owned = self.meta.list_repos(Some(org)).await?;
        let ids: Vec<RepoId> = owned.into_iter().map(|r| r.id).collect();
        let listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        out.repos = listed.iter().map(|(r, _)| r.name.to_lowercase()).collect();
        let store = self.meta.issues();
        for (record, _) in &listed {
            if labels.iter().all(|l| out.labels.contains(*l)) {
                break;
            }
            let found = store.list_labels(&record.id).await?;
            out.labels
                .extend(found.iter().map(|l| l.name.to_lowercase()));
        }
        let repos = self.issue_repos(Some(who), &listed).await?;
        let owners = std::iter::once(MilestoneOwner::Organization(member.org.clone())).chain(
            listed
                .iter()
                .map(|(r, _)| MilestoneOwner::Repository(r.id.clone())),
        );
        for owner in owners {
            let mut after = None;
            milestones.retain(|m| !out.milestones.contains(*m));
            while !milestones.is_empty() {
                let page = store
                    .list_milestones(&owner, None, &repos, false, after, ISSUE_PAGE_MAX)
                    .await?;
                out.milestones
                    .extend(page.iter().map(|m| m.title.to_lowercase()));
                milestones.retain(|m| !out.milestones.contains(*m));
                after = page.last().map(|m| MilestoneCursor {
                    due_on: m.due_on,
                    number: m.number,
                });
                if page.len() < ISSUE_PAGE_MAX {
                    break;
                }
            }
        }
        Ok(out)
    }

    async fn shown_views(
        &self,
        who: &Identity,
        org: &UserId,
        member: &Member,
        views: Vec<SavedView>,
    ) -> Result<Vec<SavedView>> {
        let names = self.readable_names(who, org, member, &views).await?;
        Ok(views.into_iter().map(|v| names.shown(v)).collect())
    }

    async fn shown_view(
        &self,
        who: &Identity,
        org: &UserId,
        member: &Member,
        view: SavedView,
    ) -> Result<SavedView> {
        let names = self
            .readable_names(who, org, member, std::slice::from_ref(&view))
            .await?;
        Ok(names.shown(view))
    }

    /// In their order, with the names the caller may not read hidden.
    pub async fn list_board_views(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
    ) -> Result<Vec<SavedView>> {
        let (member, _) = self.readable_board(who, org, number).await?;
        let views = self.meta.boards().views(&member.org, number).await?;
        self.shown_views(who, org, &member, views).await
    }

    async fn held_view(&self, member: &Member, number: u64, view: u64) -> Result<SavedView> {
        let views = self.meta.boards().views(&member.org, number).await?;
        let found = views.into_iter().find(|v| v.id == view);
        found.ok_or(PynError::BoardViewNotFound(view))
    }

    /// A filter sent back as the caller was shown it keeps what is held, hidden names and all.
    async fn unredacted(
        &self,
        who: &Identity,
        org: &UserId,
        member: &Member,
        held: &SavedView,
        sent: Option<String>,
    ) -> Result<Option<String>> {
        let Some(sent) = sent else { return Ok(None) };
        let shown = self.shown_view(who, org, member, held.clone()).await?;
        Ok((sent != shown.settings.filter).then_some(sent))
    }

    pub async fn create_board_view(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        ask: NewViewAsk,
        host: &dyn IssueHost,
    ) -> Result<SavedView> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let NewViewAsk { from, mut edit } = ask;
        let name = validate_view_name(&edit.name.take().unwrap_or_default())?;
        let base = match from {
            Some(from) => {
                let held = self.held_view(&member, number, from).await?;
                edit.filter = self
                    .unredacted(who, org, &member, &held, edit.filter.take())
                    .await?;
                held.settings
            }
            None => ViewSettings::default(),
        };
        let settings = edit.validated()?.applied(&base);
        let now = self.clock.now();
        let made = self
            .meta
            .boards()
            .create_view(&member.org, number, &name, settings, now)
            .await?;
        let detail = format!("board {number} view created: {}", made.name);
        self.audit_board(who, org, detail).await?;
        self.shown_view(who, org, &member, made).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn edit_board_view(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        view: u64,
        version: u64,
        mut edit: ViewEdit,
        host: &dyn IssueHost,
    ) -> Result<SavedView> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let held = self.held_view(&member, number, view).await?;
        if held.version != version {
            return Err(PynError::BoardViewStale(view));
        }
        edit.filter = self
            .unredacted(who, org, &member, &held, edit.filter.take())
            .await?;
        let edit = edit.validated()?;
        let now = self.clock.now();
        let (before, after) = self
            .meta
            .boards()
            .edit_view(&member.org, number, view, version, edit, now)
            .await?;
        if before != after {
            let detail = format!("board {number} view edited: {}", after.name);
            self.audit_board(who, org, detail).await?;
        }
        self.shown_view(who, org, &member, after).await
    }

    pub async fn delete_board_view(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        view: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let gone = self
            .meta
            .boards()
            .delete_view(&member.org, number, view)
            .await?;
        let detail = format!("board {number} view deleted: {}", gone.name);
        self.audit_board(who, org, detail).await
    }

    pub async fn reorder_board_views(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        order: &[u64],
        host: &dyn IssueHost,
    ) -> Result<Vec<SavedView>> {
        let (member, _) = self.managed_board(who, org, number, host).await?;
        let (changed, views) = self
            .meta
            .boards()
            .reorder_views(&member.org, number, order)
            .await?;
        if changed {
            let detail = format!("board {number} views reordered");
            self.audit_board(who, org, detail).await?;
        }
        self.shown_views(who, org, &member, views).await
    }
}
