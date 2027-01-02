//! Issues in PostgreSQL. A person is stored as an account id and a name; the account's current name wins when read.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::issue::{
    AssignedTeam, CloseReason, ISSUE_ASSIGNEES_MAX, ISSUE_LABELS_MAX, Issue, IssueComment,
    IssueEdit, IssueEvent, IssueEventKind, IssueFilter, IssueOpeners, IssueRepos, IssueState,
    IssueStateChange, IssueStore, IssueType, IssueViewer, IssueVisibility, Label, LabelEdit,
    Milestone, MilestoneCursor, MilestoneEdit, MilestoneEvent, MilestoneEventKind, MilestoneFilter,
    MilestoneOwner, MilestoneRef, MilestoneScope, MilestoneStamp, NewIssue, NewIssueComment,
    NewLabel, NewMilestone, REPO_LABELS_MAX, REPO_MILESTONES_MAX, SearchQuery, SearchTerm,
};
use pyn_core::paging::ItemCursor;
use pyn_core::{AccountId, Actor, Permission, PynError, RepoId, Result, TeamId, UserId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, Connection, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, QUERY_CANCELED, UNIQUE_VIOLATION, db, hold_deletions, hold_repo};
use crate::board_items::restore_cards;
use crate::num::{key, row_limit, stored};
use crate::numbers::next_number;

/// The current name of a stored person.
macro_rules! name {
    ($table:literal, $column:literal) => {
        concat!(
            "COALESCE((SELECT u.id FROM users u WHERE u.account_id = ",
            $table,
            ".",
            $column,
            "_account_id), ",
            $table,
            ".",
            $column,
            ")"
        )
    };
}

pub(crate) use name;

/// The current name of an assignee row `a`.
macro_rules! assignee_name {
    () => {
        "COALESCE((SELECT u.id FROM users u WHERE u.account_id = a.account_id), a.name)"
    };
}

pub(crate) use assignee_name;

/// Assignee rows `a` of the account named `$1`.
macro_rules! own_assignee {
    () => {
        "a.account_id = (SELECT account_id FROM users WHERE id = $1)"
    };
}

/// The issues assigned to `$1` in the repositories `$3`, with internal ones only in `$2`, in state `$4`.
macro_rules! assigned_from {
    () => {
        concat!(
            "FROM item_assignees a JOIN issues i ON i.repo = a.repo AND i.number = a.number
             WHERE a.kind = 'issue' AND ",
            own_assignee!(),
            " AND i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
             AND ($4::text IS NULL OR i.state = $4) "
        )
    };
}

/// The issues assigned to one of the teams `$5` and not to `$1`, otherwise as `assigned_from`.
macro_rules! team_assigned_from {
    () => {
        concat!(
            "FROM issues i WHERE EXISTS (SELECT 1 FROM item_team_assignees t
                 WHERE t.repo = i.repo AND t.kind = 'issue' AND t.number = i.number AND t.team_id = ANY($5))
             AND NOT EXISTS (SELECT 1 FROM item_assignees a
                 WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number AND ",
            own_assignee!(),
            ") AND i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
             AND ($4::text IS NULL OR i.state = $4) "
        )
    };
}

/// The team repositories, and every listed one.
pub(crate) fn scope(repos: &IssueRepos) -> (Vec<&str>, Vec<&str>) {
    let team: Vec<&str> = repos.team.iter().map(RepoId::as_str).collect();
    let mut all = team.clone();
    all.extend(repos.outsider.iter().map(RepoId::as_str));
    (team, all)
}

/// `$2` is whether the viewer is of the team.
macro_rules! issue_select {
    ($($tail:expr),+) => {
        concat!(
            "SELECT i.number, i.title, i.body, i.type, i.state, i.state_reason, i.visibility, i.created_at,
                    i.updated_at, i.closed_at, ",
            name!("i", "author"), " AS author, ",
            name!("i", "acting_admin"), " AS acting_admin, ",
            name!("i", "closed_by"), " AS closed_by,
                    (SELECT count(*) FROM issue_comments c
                      WHERE c.repo = i.repo AND c.number = i.number AND c.deleted_at IS NULL
                        AND ($2 OR c.visibility = 'public')) AS comments
             FROM issues i WHERE i.repo = $1 AND ($2 OR i.visibility = 'public') ",
            $($tail),+
        )
    };
}

/// A name kept from a deleted account never matches the account that has since taken it.
macro_rules! not_retaken {
    ($account:literal, $name:literal) => {
        concat!(
            " AND (",
            $account,
            " IS NOT NULL OR NOT EXISTS (SELECT 1 FROM users u WHERE lower(u.id) = lower(",
            $name,
            ")))"
        )
    };
}

pub(crate) use not_retaken;

/// `$3` to `$9` are the filter.
macro_rules! issue_filter {
    () => {
        concat!(
            "AND ($3::text IS NULL OR i.state = $3) AND ($4::text IS NULL OR i.type = $4)
             AND ($5::text IS NULL OR (",
            name!("i", "author"),
            " = $5",
            not_retaken!("i.author_account_id", "$5"),
            "))
             AND ($6::text IS NULL OR EXISTS (SELECT 1 FROM item_assignees a
                    WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number AND ",
            assignee_name!(),
            " = $6",
            not_retaken!("a.account_id", "$6"),
            "))
             AND ($7::bigint IS NULL OR EXISTS (SELECT 1 FROM item_labels l
                    WHERE l.repo = i.repo AND l.kind = 'issue' AND l.number = i.number AND l.label_id = $7))
             AND ($8::boolean IS NULL OR $8 = EXISTS (SELECT 1 FROM item_milestones s
                    WHERE s.repo = i.repo AND s.kind = 'issue' AND s.number = i.number
                      AND ($9::bigint IS NULL OR s.milestone_id IN
                          (SELECT m.id FROM milestones m WHERE (m.repo = i.repo AND m.number = $9)
                              OR (m.org_account_id IS NOT NULL AND m.number = -$9))))) "
        )
    };
}

/// Bounds the statements of a search, keeping a shorter server bound, and gives its hashed sets room.
pub(crate) async fn bound_search(conn: &mut PgConnection) -> Result<()> {
    sqlx::query(
        "SELECT set_config(name, CASE name
                WHEN 'statement_timeout' THEN LEAST(NULLIF(setting::bigint, 0), 5000)
                ELSE GREATEST(setting::bigint, 32768) END::text, true)
         FROM pg_settings WHERE name IN ('statement_timeout', 'work_mem')",
    )
    .execute(conn)
    .await
    .map_err(db)?;
    Ok(())
}

/// A search that ran out of time is the request's to narrow, not a busy server.
pub(crate) fn search_error(e: sqlx::Error, searching: bool) -> PynError {
    match &e {
        sqlx::Error::Database(d) if searching && d.code().as_deref() == Some(QUERY_CANCELED) => {
            tracing::warn!(error = %e, "an issue search ran out of time");
            PynError::InvalidRequest(
                "the search took too long; search for fewer or less common words".into(),
            )
        }
        _ => db(e),
    }
}

/// A search as SQL over `issues i`, its phrases bound from `$10` on.
struct SearchSql {
    phrases: Vec<String>,
    condition: String,
    /// `SearchQuery::rank`: the title carries weight `A`.
    rank: String,
}

impl SearchSql {
    fn new(query: Option<&SearchQuery>) -> Self {
        let mut phrases: Vec<String> = Vec::new();
        let Some(query) = query else {
            return Self {
                phrases,
                condition: "TRUE".into(),
                rank: "0::int".into(),
            };
        };
        let mut param = |term: &SearchTerm| {
            let phrase = format!("\"{}\"", term.phrase());
            let at = phrases
                .iter()
                .position(|p| *p == phrase)
                .unwrap_or_else(|| {
                    phrases.push(phrase);
                    phrases.len() - 1
                });
            format!("websearch_to_tsquery('simple', ${})", at + 10)
        };
        let groups: Vec<String> = query
            .any
            .iter()
            .map(|group| {
                let terms: Vec<String> = group
                    .iter()
                    .map(|term| {
                        let is = if term.negated { "IS NOT TRUE" } else { "IS TRUE" };
                        let t = param(term);
                        // `IS` keeps the planner from joining the terms to each other.
                        format!(
                            "(i.number IN (SELECT s.number FROM issues s WHERE s.repo = $1 AND s.search @@ {t}
                              UNION ALL SELECT c.number FROM issue_comments c
                              WHERE c.repo = $1 AND c.search @@ {t} AND c.deleted_at IS NULL
                                AND ($2 OR c.visibility = 'public'))) {is}"
                        )
                    })
                    .collect();
                format!("({})", terms.join(" AND "))
            })
            .collect();
        let scores: Vec<String> = query
            .wanted()
            .into_iter()
            .map(|term| {
                let t = param(term);
                format!(
                    "CASE WHEN ts_filter(i.search, '{{a}}') @@ {t} THEN 2 WHEN i.search @@ {t} THEN 1 ELSE 0 END"
                )
            })
            .collect();
        let or = |parts: Vec<String>, sep: &str, none: &str| match parts.is_empty() {
            true => none.to_string(),
            false => parts.join(sep),
        };
        Self {
            condition: or(groups, " OR ", "FALSE"),
            // A bare integer in ORDER BY names a column.
            rank: or(scores, " + ", "0::int"),
            phrases,
        }
    }

    /// The first parameter after the phrases.
    fn next_param(&self) -> usize {
        10 + self.phrases.len()
    }
}

/// Binds `$1` to `$9` of `issue_filter!` and the phrases after them.
macro_rules! bind_filter {
    ($query:expr, $repo:expr, $filter:expr, $viewer:expr, $search:expr) => {{
        let mut query = $query
            .bind($repo.as_str())
            .bind($viewer == IssueViewer::Team)
            .bind($filter.state.map(IssueState::as_str))
            .bind($filter.issue_type.as_ref().map(IssueType::as_str))
            .bind($filter.author.as_ref().map(UserId::as_str))
            .bind($filter.assignee.as_ref().map(UserId::as_str))
            .bind($filter.label.map(key))
            .bind(milestone_binds($filter.milestone).0)
            .bind(milestone_binds($filter.milestone).1);
        for phrase in &$search.phrases {
            query = query.bind(phrase);
        }
        query
    }};
}

macro_rules! comment_select {
    ($tail:literal) => {
        concat!(
            "SELECT c.id, c.number, c.body, c.visibility, c.created_at, c.edited_at, ",
            name!("c", "author"),
            " AS author, ",
            name!("c", "acting_admin"),
            " AS acting_admin
             FROM issue_comments c WHERE c.repo = $1 AND c.number = $2 AND c.deleted_at IS NULL ",
            $tail
        )
    };
}

fn person(row: &PgRow, column: &str) -> Option<UserId> {
    row.get::<Option<String>, _>(column).map(UserId::new)
}

fn issue_from(row: &PgRow) -> Result<Issue> {
    Ok(Issue {
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
        body: row.get("body"),
        issue_type: IssueType::stored(&row.get::<String, _>("type")),
        state: IssueState::parse(&row.get::<String, _>("state"))?,
        state_reason: row
            .get::<Option<String>, _>("state_reason")
            .and_then(|r| CloseReason::stored(&r)),
        visibility: IssueVisibility::stored(&row.get::<String, _>("visibility")),
        author: UserId::new(row.get::<String, _>("author")),
        acting_admin: person(row, "acting_admin"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        closed_at: row.get("closed_at"),
        closed_by: person(row, "closed_by"),
        assignees: Vec::new(),
        team_assignees: Vec::new(),
        labels: Vec::new(),
        milestone: None,
        comments: stored(row.get::<i64, _>("comments"), "comments")?,
    })
}

fn comment_from(row: &PgRow) -> Result<IssueComment> {
    Ok(IssueComment {
        id: stored(row.get::<i64, _>("id"), "id")?,
        number: stored(row.get::<i64, _>("number"), "number")?,
        author: UserId::new(row.get::<String, _>("author")),
        acting_admin: person(row, "acting_admin"),
        body: row.get("body"),
        visibility: IssueVisibility::stored(&row.get::<String, _>("visibility")),
        created_at: row.get("created_at"),
        edited_at: row.get("edited_at"),
    })
}

fn label_from(row: &PgRow) -> Result<Label> {
    Ok(Label {
        id: stored(row.get::<i64, _>("id"), "id")?,
        name: row.get("name"),
        color: row.get("color"),
        description: row.get("description"),
    })
}

/// Fills in the assignees, labels and milestone of `issues`.
async fn fill(
    conn: &mut PgConnection,
    repo: &RepoId,
    issues: &mut [Issue],
    viewer: IssueViewer,
) -> Result<()> {
    let mut all: Vec<_> = issues.iter_mut().map(|i| (repo, i)).collect();
    fill_across(conn, &mut all).await?;
    match viewer {
        IssueViewer::Team => fill_teams(conn, &mut all).await,
        IssueViewer::Outsider => Ok(()),
    }
}

/// Adds the teams assigned to issues the reader is of the team for.
async fn fill_teams(conn: &mut PgConnection, issues: &mut [(&RepoId, &mut Issue)]) -> Result<()> {
    let repos: Vec<&str> = issues.iter().map(|(r, _)| r.as_str()).collect();
    let numbers: Vec<i64> = issues.iter().map(|(_, i)| key(i.number)).collect();
    let teams = sqlx::query(
        "SELECT repo, number, team_id, slug, name FROM item_team_assignees
         WHERE kind = 'issue' AND (repo, number) IN (SELECT * FROM unnest($1::text[], $2::bigint[]))
         ORDER BY id",
    )
    .bind(&repos)
    .bind(&numbers)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (repo, issue) in issues {
        let number = key(issue.number);
        issue.team_assignees = teams
            .iter()
            .filter(|r| {
                r.get::<&str, _>("repo") == repo.as_str() && r.get::<i64, _>("number") == number
            })
            .map(team_from)
            .collect();
    }
    Ok(())
}

fn team_from(row: &PgRow) -> AssignedTeam {
    AssignedTeam {
        id: TeamId::new(row.get::<String, _>("team_id")),
        slug: row.get("slug"),
        name: row.get("name"),
    }
}

/// Adds the assignees, labels and milestone of issues of any repositories.
async fn fill_across(conn: &mut PgConnection, issues: &mut [(&RepoId, &mut Issue)]) -> Result<()> {
    let repos: Vec<&str> = issues.iter().map(|(r, _)| r.as_str()).collect();
    let numbers: Vec<i64> = issues.iter().map(|(_, i)| key(i.number)).collect();
    let assignees = sqlx::query(concat!(
        "SELECT a.repo, a.number, ",
        assignee_name!(),
        " AS name FROM item_assignees a
         WHERE a.kind = 'issue' AND (a.repo, a.number) IN (SELECT * FROM unnest($1::text[], $2::bigint[]))
         ORDER BY a.id"
    ))
    .bind(&repos)
    .bind(&numbers)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let labels = sqlx::query(
        "SELECT i.repo, i.number, l.id, l.name, l.color, l.description FROM item_labels i
         JOIN labels l ON l.id = i.label_id
         WHERE i.kind = 'issue' AND (i.repo, i.number) IN (SELECT * FROM unnest($1::text[], $2::bigint[]))
         ORDER BY lower(l.name) COLLATE \"C\"",
    )
    .bind(&repos)
    .bind(&numbers)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let milestones = sqlx::query(
        "SELECT i.repo, i.number, m.id, m.number AS milestone, m.title,
             m.org_account_id IS NOT NULL AS of_org FROM item_milestones i
         JOIN milestones m ON m.id = i.milestone_id
         WHERE i.kind = 'issue' AND (i.repo, i.number) IN (SELECT * FROM unnest($1::text[], $2::bigint[]))",
    )
    .bind(&repos)
    .bind(&numbers)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (repo, issue) in issues {
        let number = key(issue.number);
        let of = |r: &&PgRow| {
            r.get::<&str, _>("repo") == repo.as_str() && r.get::<i64, _>("number") == number
        };
        issue.assignees = assignees
            .iter()
            .filter(of)
            .map(|r| UserId::new(r.get::<String, _>("name")))
            .collect();
        issue.milestone = milestones
            .iter()
            .find(of)
            .map(|r| {
                Ok::<_, PynError>(MilestoneRef {
                    id: stored(r.get::<i64, _>("id"), "id")?,
                    scope: scope_of(r),
                    number: stored(r.get::<i64, _>("milestone"), "milestone")?,
                    title: r.get("title"),
                })
            })
            .transpose()?;
        issue.labels = labels
            .iter()
            .filter(of)
            .map(label_from)
            .collect::<Result<_>>()?;
    }
    Ok(())
}

async fn load(
    conn: &mut PgConnection,
    repo: &RepoId,
    number: u64,
    viewer: IssueViewer,
) -> Result<Option<Issue>> {
    let row = sqlx::query(issue_select!("AND i.number = $3"))
        .bind(repo.as_str())
        .bind(viewer == IssueViewer::Team)
        .bind(key(number))
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    let mut issues = [issue_from(&row)?];
    fill(conn, repo, &mut issues, viewer).await?;
    let [issue] = issues;
    Ok(Some(issue))
}

/// The issue `viewer` can see, its row locked until the transaction ends.
pub(crate) async fn locked(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    number: u64,
    viewer: IssueViewer,
) -> Result<Issue> {
    sqlx::query("SELECT 1 FROM issues WHERE repo = $1 AND number = $2 FOR UPDATE")
        .bind(repo.as_str())
        .bind(key(number))
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
    load(tx, repo, number, viewer)
        .await?
        .ok_or(PynError::IssueNotFound(number))
}

/// Closes or reopens the issue `old`, whose row is locked; true when the state changed. A reopen also restores its
/// board items.
pub(crate) async fn change_state(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    old: &Issue,
    change: IssueStateChange,
    actor: Actor<'_>,
    now: DateTime<Utc>,
) -> Result<bool> {
    let number = old.number;
    let (state, reason) = match change {
        IssueStateChange::Close(r) | IssueStateChange::CloseOwn(r) => (IssueState::Closed, Some(r)),
        IssueStateChange::Reopen | IssueStateChange::ReopenOwn => (IssueState::Open, None),
    };
    let own = matches!(
        change,
        IssueStateChange::CloseOwn(_) | IssueStateChange::ReopenOwn
    );
    if own && old.state == IssueState::Closed {
        let closer: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM issues i JOIN users u ON u.account_id = i.closed_by_account_id
              WHERE i.repo = $1 AND i.number = $2 AND u.id = $3)",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(actor.user.as_str())
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if !closer {
            return Err(PynError::Forbidden(Permission::Checkin));
        }
    }
    if old.state == state && (reason.is_none() || old.state_reason == reason) {
        return Ok(false);
    }
    let closed = (state == IssueState::Closed).then_some((now, actor.user.as_str()));
    sqlx::query(
        "UPDATE issues SET state = $3, state_reason = $4, closed_at = $5, closed_by = $6,
             closed_by_account_id = (SELECT account_id FROM users WHERE id = $6), updated_at = $7
         WHERE repo = $1 AND number = $2",
    )
    .bind(repo.as_str())
    .bind(key(number))
    .bind(state.as_str())
    .bind(reason.map(CloseReason::as_str))
    .bind(closed.map(|c| c.0))
    .bind(closed.map(|c| c.1))
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let kind = match state {
        IssueState::Closed => IssueEventKind::Closed,
        IssueState::Open => IssueEventKind::Reopened,
    };
    let mut event = Note::new(kind, old.visibility);
    event.to = reason.map(|r| r.as_str().to_string());
    note(tx, repo, number, actor, now, event).await?;
    if state == IssueState::Open {
        restore_cards(tx, repo, number, actor, now).await?;
    }
    Ok(true)
}

async fn finish(
    mut tx: Transaction<'_, Postgres>,
    repo: &RepoId,
    number: u64,
    viewer: IssueViewer,
) -> Result<Issue> {
    let issue = load(&mut tx, repo, number, viewer)
        .await?
        .ok_or(PynError::IssueNotFound(number))?;
    tx.commit().await.map_err(db)?;
    Ok(issue)
}

async fn touch(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    number: u64,
    now: DateTime<Utc>,
) -> Result<()> {
    sqlx::query("UPDATE issues SET updated_at = $3 WHERE repo = $1 AND number = $2")
        .bind(repo.as_str())
        .bind(key(number))
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

fn too_many(of: &str, max: usize, what: &str) -> PynError {
    PynError::InvalidRequest(format!("{of} takes at most {max} {what}"))
}

/// What an event says besides its issue and actor. The subject is a name and its account.
struct Note {
    kind: IssueEventKind,
    visibility: IssueVisibility,
    subject: Option<(String, Option<String>)>,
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
}

async fn note(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    number: u64,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    note: Note,
) -> Result<()> {
    let (subject, account) = note.subject.unzip();
    sqlx::query(
        "INSERT INTO issue_events (repo, number, kind, visibility, actor, actor_account_id, acting_admin,
             acting_admin_account_id, subject, subject_account_id, old_value, new_value, at,
             milestone_id, milestone_scope)
         VALUES ($1, $2, $3, $4, $5, (SELECT account_id FROM users WHERE id = $5),
             $6, (SELECT account_id FROM users WHERE id = $6), $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(repo.as_str())
    .bind(key(number))
    .bind(note.kind.as_str())
    .bind(note.visibility.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(subject)
    .bind(account.flatten())
    .bind(note.from)
    .bind(note.to)
    .bind(at)
    .bind(note.milestone.map(|m| key(m.id)))
    .bind(note.milestone.map(|m| m.scope.as_str()))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Serializes the milestone writes of an owner, so each event names the membership it changed.
async fn hold_milestones(tx: &mut Transaction<'_, Postgres>, owner: &MilestoneOwner) -> Result<()> {
    let name = match owner {
        MilestoneOwner::Repository(repo) => format!("milestones:{repo}:"),
        MilestoneOwner::Organization(org) => format!("milestones:@{org}:"),
    };
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || current_schema()::text, 0))")
        .bind(name)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

/// Holds off the organization's deletion, or fails with `gone`. Taken before any milestone, board or number row: a
/// write of one needs this row for its key, and the deletion locks it first and then cascades into them.
pub(crate) async fn hold_org(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    gone: PynError,
) -> Result<()> {
    sqlx::query("SELECT 1 FROM users WHERE account_id = $1 FOR KEY SHARE")
        .bind(org.as_str())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .map(drop)
        .ok_or(gone)
}

/// The repositories with an issue in the organization's milestone `number`, in locking order.
async fn repos_in_milestone(
    conn: &mut PgConnection,
    org: &AccountId,
    number: u64,
) -> Result<Vec<RepoId>> {
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT s.repo FROM milestones m JOIN item_milestones s ON s.milestone_id = m.id
         WHERE m.org_account_id = $1 AND m.number = $2 AND s.kind = 'issue'",
    )
    .bind(org.as_str())
    .bind(key(number))
    .fetch_all(conn)
    .await
    .map_err(db)?;
    let mut repos: Vec<RepoId> = found.into_iter().map(RepoId::new).collect();
    repos.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    Ok(repos)
}

/// The column that holds the owner, and its value.
fn owner_column(owner: &MilestoneOwner) -> (&'static str, &str) {
    match owner {
        MilestoneOwner::Repository(repo) => ("repo", repo.as_str()),
        MilestoneOwner::Organization(org) => ("org_account_id", org.as_str()),
    }
}

/// The scope of a milestone row with the column `of_org`.
fn scope_of(row: &PgRow) -> MilestoneScope {
    match row.get("of_org") {
        true => MilestoneScope::Organization,
        false => MilestoneScope::Repository,
    }
}

async fn note_milestone(
    tx: &mut Transaction<'_, Postgres>,
    owner: &MilestoneOwner,
    m: &Milestone,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    (kind, from, to): (MilestoneEventKind, Option<String>, Option<String>),
) -> Result<()> {
    let (column, value) = owner_column(owner);
    let sql = format!(
        "INSERT INTO milestone_events ({column}, milestone_id, scope, number, kind, actor, actor_account_id,
             acting_admin, acting_admin_account_id, at, title, due_on, old_value, new_value)
         VALUES ($1, $2, $3, $4, $5, $6, (SELECT account_id FROM users WHERE id = $6),
             $7, (SELECT account_id FROM users WHERE id = $7), $8, $9, $10, $11, $12)"
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(value)
        .bind(key(m.id))
        .bind(m.scope.as_str())
        .bind(key(m.number))
        .bind(kind.as_str())
        .bind(actor.user.as_str())
        .bind(actor.acting_admin.map(UserId::as_str))
        .bind(at)
        .bind(&m.title)
        .bind(m.due_on)
        .bind(from)
        .bind(to)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

/// The stamp in the columns `milestone_id` and `scope`, absent for an event naming no milestone.
fn stamp_from(row: &PgRow, id: &str, scope: &str) -> Result<Option<MilestoneStamp>> {
    let found: Option<i64> = row.get(id);
    let scope: Option<String> = row.get(scope);
    let Some((id, scope)) = found.zip(scope.as_deref().and_then(MilestoneScope::stored)) else {
        return Ok(None);
    };
    Ok(Some(MilestoneStamp {
        id: stored(id, "milestone_id")?,
        scope,
    }))
}

/// Whether the issue must be in a milestone, and which.
fn milestone_binds(filter: Option<MilestoneFilter>) -> (Option<bool>, Option<i64>) {
    match filter {
        None => (None, None),
        Some(MilestoneFilter::Any) => (Some(true), None),
        Some(MilestoneFilter::None) => (Some(false), None),
        Some(MilestoneFilter::Number(MilestoneScope::Repository, n)) => (Some(true), Some(key(n))),
        // A negative number names the organization's.
        Some(MilestoneFilter::Number(MilestoneScope::Organization, n)) => {
            (Some(true), Some(-key(n)))
        }
    }
}

/// `$1` is the owner, `$2` the repositories read as the team and `$3` all that are read.
fn milestone_select(owner: &MilestoneOwner, tail: &str) -> String {
    let (column, _) = owner_column(owner);
    format!(
        "SELECT m.id, m.number, m.title, m.description, m.due_on, m.state, m.created_at, m.updated_at, m.closed_at,
                m.org_account_id IS NOT NULL AS of_org,
                count(i.number) FILTER (WHERE i.state = 'open') AS open_issues,
                count(i.number) FILTER (WHERE i.state = 'closed') AS closed_issues
         FROM milestones m
         LEFT JOIN item_milestones s ON s.milestone_id = m.id AND s.kind = 'issue' AND s.repo = ANY($3)
         LEFT JOIN issues i ON i.repo = s.repo AND i.number = s.number
              AND (i.repo = ANY($2) OR i.visibility = 'public')
         WHERE m.{column} = $1 {tail}"
    )
}

fn milestone_from(row: &PgRow) -> Result<Milestone> {
    Ok(Milestone {
        id: stored(row.get::<i64, _>("id"), "id")?,
        scope: scope_of(row),
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
        description: row.get("description"),
        due_on: row.get("due_on"),
        state: IssueState::parse(&row.get::<String, _>("state"))?,
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        closed_at: row.get("closed_at"),
        open_issues: stored(row.get::<i64, _>("open_issues"), "open_issues")?,
        closed_issues: stored(row.get::<i64, _>("closed_issues"), "closed_issues")?,
    })
}

async fn load_milestone(
    conn: &mut PgConnection,
    owner: &MilestoneOwner,
    number: u64,
    repos: &IssueRepos,
) -> Result<Milestone> {
    let (team, all) = scope(repos);
    let sql = milestone_select(owner, "AND m.number = $4 GROUP BY m.id");
    let row = sqlx::query(AssertSqlSafe(sql))
        .bind(owner_column(owner).1)
        .bind(&team)
        .bind(&all)
        .bind(key(number))
        .fetch_optional(conn)
        .await
        .map_err(db)?
        .ok_or(PynError::MilestoneNotFound(number))?;
    milestone_from(&row)
}

/// Removes the milestone, with an event on each issue it held and one of its own.
async fn remove_milestone(
    tx: &mut Transaction<'_, Postgres>,
    owner: &MilestoneOwner,
    number: u64,
    actor: Actor<'_>,
    now: DateTime<Utc>,
) -> Result<()> {
    let gone = load_milestone(tx, owner, number, &IssueRepos::default()).await?;
    // First, so the visibility each event takes cannot change under it.
    sqlx::query(
        "UPDATE issues i SET updated_at = $2 FROM item_milestones s
         WHERE s.milestone_id = $1 AND s.kind = 'issue' AND i.repo = s.repo AND i.number = s.number",
    )
    .bind(key(gone.id))
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO issue_events (repo, number, kind, visibility, actor, actor_account_id, acting_admin,
             acting_admin_account_id, old_value, at, milestone_id, milestone_scope)
         SELECT i.repo, i.number, $2, i.visibility, $3, (SELECT account_id FROM users WHERE id = $3),
             $4, (SELECT account_id FROM users WHERE id = $4), $5, $6, $1, $7
         FROM item_milestones s JOIN issues i ON i.repo = s.repo AND i.number = s.number
         WHERE s.milestone_id = $1 AND s.kind = 'issue' ORDER BY i.repo, i.number",
    )
    .bind(key(gone.id))
    .bind(IssueEventKind::Demilestoned.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(&gone.title)
    .bind(now)
    .bind(gone.scope.as_str())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query("DELETE FROM milestones WHERE id = $1")
        .bind(key(gone.id))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let description = Some(gone.description.clone());
    let event = (MilestoneEventKind::Deleted, description, None);
    note_milestone(tx, owner, &gone, actor, now, event).await
}

/// The issues of milestone `$1` in the repositories `$3`, with internal ones only in `$2`, in state `$4`.
macro_rules! milestoned_from {
    () => {
        "FROM item_milestones s JOIN issues i ON i.repo = s.repo AND i.number = s.number
         WHERE s.milestone_id = $1 AND s.kind = 'issue' AND i.repo = ANY($3)
           AND (i.repo = ANY($2) OR i.visibility = 'public') AND ($4::text IS NULL OR i.state = $4) "
    };
}

/// Every column of `issue_from`, with the repository; internal comments counted in the repositories `$2`.
macro_rules! across_select {
    () => {
        concat!(
            "SELECT i.repo, i.number, i.title, i.body, i.type, i.state, i.state_reason, i.visibility,
                    i.created_at, i.updated_at, i.closed_at, ",
            name!("i", "author"),
            " AS author, ",
            name!("i", "acting_admin"),
            " AS acting_admin, ",
            name!("i", "closed_by"),
            " AS closed_by,
                    (SELECT count(*) FROM issue_comments c
                      WHERE c.repo = i.repo AND c.number = i.number AND c.deleted_at IS NULL
                        AND (i.repo = ANY($2) OR c.visibility = 'public')) AS comments "
        )
    };
}

pub(crate) use across_select;

/// Issues of several repositories, with their assignees, labels and milestone.
pub(crate) async fn issues_across(
    conn: &mut PgConnection,
    rows: &[PgRow],
    repos: &IssueRepos,
) -> Result<Vec<(RepoId, Issue)>> {
    let mut found = rows
        .iter()
        .map(|row| Ok((RepoId::new(row.get::<String, _>("repo")), issue_from(row)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut all: Vec<_> = found.iter_mut().map(|(r, i)| (&*r, i)).collect();
    fill_across(conn, &mut all).await?;
    all.retain(|(r, _)| repos.team.contains(r));
    fill_teams(conn, &mut all).await?;
    Ok(found)
}

/// `MilestoneExists` when the title is what an insert or update ran into.
fn milestone_error(e: sqlx::Error, title: &str) -> PynError {
    let taken = e
        .as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION);
    match taken {
        true => PynError::MilestoneExists(title.to_string()),
        false => db(e),
    }
}

/// `LabelExists` when the name is what an insert or update ran into.
fn label_error(e: sqlx::Error, name: &str) -> PynError {
    let taken = e
        .as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION);
    match taken {
        true => PynError::LabelExists(name.to_string()),
        false => db(e),
    }
}

impl PgMetadataStore {
    /// A transaction for a write to `repo`, which holds off its deletion.
    async fn write_to(&self, repo: &RepoId) -> Result<Transaction<'_, Postgres>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        Ok(tx)
    }

    /// A transaction holding organization milestone `number` and each repository with an issue in it. Repositories
    /// first, as `set_issue_milestone` takes them, so it starts over if one joined in between.
    async fn write_to_milestoned(
        &self,
        org: &AccountId,
        number: u64,
    ) -> Result<Transaction<'_, Postgres>> {
        let owner = MilestoneOwner::Organization(org.clone());
        loop {
            let mut tx = self.pool.begin().await.map_err(db)?;
            let repos = repos_in_milestone(&mut tx, org, number).await?;
            for repo in &repos {
                match hold_repo(&mut tx, repo).await {
                    // Its issues went with it.
                    Ok(()) | Err(PynError::RepoNotFound(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            hold_org(&mut tx, org, PynError::MilestoneNotFound(number)).await?;
            hold_milestones(&mut tx, &owner).await?;
            let now = repos_in_milestone(&mut tx, org, number).await?;
            if now.iter().all(|r| repos.contains(r)) {
                return Ok(tx);
            }
        }
    }
}

/// `IssueNotFound` unless `viewer` can see the issue.
pub(crate) async fn require_issue(
    conn: &mut PgConnection,
    repo: &RepoId,
    number: u64,
    viewer: IssueViewer,
) -> Result<()> {
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM issues
          WHERE repo = $1 AND number = $2 AND ($3 OR visibility = 'public'))",
    )
    .bind(repo.as_str())
    .bind(key(number))
    .bind(viewer == IssueViewer::Team)
    .fetch_one(conn)
    .await
    .map_err(db)?;
    match found {
        true => Ok(()),
        false => Err(PynError::IssueNotFound(number)),
    }
}

#[async_trait]
impl IssueStore for PgMetadataStore {
    async fn assigned_issue_repos(&self, user: &UserId) -> Result<Vec<RepoId>> {
        let found: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT DISTINCT a.repo FROM item_assignees a WHERE a.kind = 'issue' AND ",
            own_assignee!()
        ))
        .bind(user.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(found.into_iter().map(RepoId::new).collect())
    }

    async fn open_issue_assignments(
        &self,
        repos: &[RepoId],
        users: &[UserId],
    ) -> Result<Vec<(RepoId, u64, UserId)>> {
        let repos: Vec<&str> = repos.iter().map(RepoId::as_str).collect();
        let users: Vec<&str> = users.iter().map(UserId::as_str).collect();
        let rows = sqlx::query(concat!(
            "SELECT a.repo, a.number, ",
            assignee_name!(),
            " AS name FROM item_assignees a JOIN issues i ON i.repo = a.repo AND i.number = a.number
             WHERE a.kind = 'issue' AND i.state = 'open' AND a.repo = ANY($1) AND ",
            assignee_name!(),
            " = ANY($2) ORDER BY a.repo, a.number, a.id"
        ))
        .bind(repos)
        .bind(users)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.into_iter()
            .map(|r| {
                let repo: String = r.try_get("repo").map_err(db)?;
                let number: i64 = r.try_get("number").map_err(db)?;
                let name: String = r.try_get("name").map_err(db)?;
                Ok((
                    RepoId::new(repo),
                    stored(number, "number")?,
                    UserId::new(name),
                ))
            })
            .collect()
    }

    async fn list_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, Issue)>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let (team, all) = scope(repos);
        let rows = sqlx::query(concat!(
            across_select!(),
            assigned_from!(),
            "AND ($5::timestamptz IS NULL OR i.created_at < $5
                  OR (i.created_at = $5 AND (i.repo > $6 OR (i.repo = $6 AND i.number < $7))))
             ORDER BY i.created_at DESC, i.repo, i.number DESC LIMIT $8"
        ))
        .bind(user.as_str())
        .bind(&team)
        .bind(&all)
        .bind(state.map(IssueState::as_str))
        .bind(after.map(|c| c.at))
        .bind(after.map(|c| c.repo.as_str()))
        .bind(after.map(|c| key(c.number)))
        .bind(row_limit(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let found = issues_across(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        Ok(found)
    }

    async fn count_assigned_issues(
        &self,
        user: &UserId,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        let (team, all) = scope(repos);
        let n: i64 = sqlx::query_scalar(concat!("SELECT count(*) ", assigned_from!()))
            .bind(user.as_str())
            .bind(&team)
            .bind(&all)
            .bind(state.map(IssueState::as_str))
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        stored(n, "issues")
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
        let mut tx = self.pool.begin().await.map_err(db)?;
        let (team, all) = scope(repos);
        let teams: Vec<&str> = teams.iter().map(TeamId::as_str).collect();
        let rows = sqlx::query(concat!(
            across_select!(),
            team_assigned_from!(),
            "AND ($6::timestamptz IS NULL OR i.created_at < $6
                  OR (i.created_at = $6 AND (i.repo > $7 OR (i.repo = $7 AND i.number < $8))))
             ORDER BY i.created_at DESC, i.repo, i.number DESC LIMIT $9"
        ))
        .bind(user.as_str())
        .bind(&team)
        .bind(&all)
        .bind(state.map(IssueState::as_str))
        .bind(&teams)
        .bind(after.map(|c| c.at))
        .bind(after.map(|c| c.repo.as_str()))
        .bind(after.map(|c| key(c.number)))
        .bind(row_limit(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let found = issues_across(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        Ok(found)
    }

    async fn count_team_assigned_issues(
        &self,
        user: &UserId,
        teams: &[TeamId],
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        let (team, all) = scope(repos);
        let teams: Vec<&str> = teams.iter().map(TeamId::as_str).collect();
        let n: i64 = sqlx::query_scalar(concat!("SELECT count(*) ", team_assigned_from!()))
            .bind(user.as_str())
            .bind(&team)
            .bind(&all)
            .bind(state.map(IssueState::as_str))
            .bind(&teams)
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        stored(n, "issues")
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
        let mut tx = self.write_to(repo).await?;
        locked(&mut tx, repo, number, viewer).await?;
        // A deleted team's assignment gives way to the team that has since taken its slug.
        sqlx::query(
            "DELETE FROM item_team_assignees
             WHERE repo = $1 AND kind = 'issue' AND number = $2 AND slug = $3 AND team_id <> $4",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(&team.slug)
        .bind(team.id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT team_id FROM item_team_assignees WHERE repo = $1 AND kind = 'issue' AND number = $2",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        if held.iter().any(|id| id == team.id.as_str()) {
            return finish(tx, repo, number, viewer).await;
        }
        if held.len() >= ISSUE_ASSIGNEES_MAX {
            return Err(too_many("an issue", ISSUE_ASSIGNEES_MAX, "teams"));
        }
        sqlx::query(
            "INSERT INTO item_team_assignees (repo, kind, number, team_id, slug, name)
             VALUES ($1, 'issue', $2, $3, $4, $5)",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(team.id.as_str())
        .bind(&team.slug)
        .bind(&team.name)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let mut event = Note::new(IssueEventKind::TeamAssigned, IssueVisibility::Internal);
        event.to = Some(team.slug.clone());
        note(&mut tx, repo, number, actor, now, event).await?;
        finish(tx, repo, number, viewer).await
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
        let mut tx = self.write_to(repo).await?;
        locked(&mut tx, repo, number, viewer).await?;
        let gone = sqlx::query(
            "DELETE FROM item_team_assignees WHERE repo = $1 AND kind = 'issue' AND number = $2 AND slug = $3",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(slug)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        if gone > 0 {
            let mut event = Note::new(IssueEventKind::TeamUnassigned, IssueVisibility::Internal);
            event.from = Some(slug.to_string());
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        finish(tx, repo, number, viewer).await
    }

    async fn unassign_open_issue_team(
        &self,
        repo: &RepoId,
        number: u64,
        team: &TeamId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut tx = self.write_to(repo).await?;
        // The row lock holds the state until commit.
        let issue = locked(&mut tx, repo, number, IssueViewer::Team).await?;
        if issue.state != IssueState::Open {
            return Ok(false);
        }
        let slug: Option<String> = sqlx::query_scalar(
            "DELETE FROM item_team_assignees
             WHERE repo = $1 AND kind = 'issue' AND number = $2 AND team_id = $3 RETURNING slug",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(team.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(slug) = slug else {
            return Ok(false);
        };
        let mut event = Note::new(IssueEventKind::TeamUnassigned, IssueVisibility::Internal);
        event.from = Some(slug);
        note(&mut tx, repo, number, actor, now, event).await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    async fn open_issue_team_assignments(
        &self,
        repos: &[RepoId],
    ) -> Result<Vec<(RepoId, u64, AssignedTeam)>> {
        let repos: Vec<&str> = repos.iter().map(RepoId::as_str).collect();
        let rows = sqlx::query(
            "SELECT t.repo, t.number, t.team_id, t.slug, t.name FROM item_team_assignees t
             JOIN issues i ON i.repo = t.repo AND i.number = t.number
             WHERE t.kind = 'issue' AND i.state = 'open' AND t.repo = ANY($1)
             ORDER BY t.repo, t.number, t.id",
        )
        .bind(repos)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let number = stored(r.get::<i64, _>("number"), "number")?;
                let repo = RepoId::new(r.get::<String, _>("repo"));
                Ok((repo, number, team_from(r)))
            })
            .collect()
    }

    async fn rename_assigned_team(&self, team: &TeamId, name: &str) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        // Rows of many repositories, which a deletion takes in an order of its own.
        hold_deletions(&mut tx).await?;
        sqlx::query("UPDATE item_team_assignees SET name = $2 WHERE team_id = $1")
            .bind(team.as_str())
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    async fn create_issue(&self, repo: &RepoId, new: NewIssue) -> Result<Issue> {
        let mut tx = self.write_to(repo).await?;
        let number = next_number(&mut tx, repo, "issue").await?;
        sqlx::query(
            "INSERT INTO issues (repo, number, title, body, type, state, visibility, author, author_account_id,
                 acting_admin, acting_admin_account_id, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, 'open', $6, $7, (SELECT account_id FROM users WHERE id = $7),
                 $8, (SELECT account_id FROM users WHERE id = $8), $9, $9)",
        )
        .bind(repo.as_str())
        .bind(number)
        .bind(&new.title)
        .bind(&new.body)
        .bind(new.issue_type.as_str())
        .bind(new.visibility.as_str())
        .bind(new.author.as_str())
        .bind(new.acting_admin.as_ref().map(UserId::as_str))
        .bind(new.now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let number = stored(number, "number")?;
        let actor = Actor {
            user: &new.author,
            acting_admin: new.acting_admin.as_ref(),
            agent: None,
        };
        for label in new.labels {
            // Held, so the label is not deleted before the item row names it.
            let name: Option<String> = sqlx::query_scalar(
                "SELECT name FROM labels WHERE repo = $1 AND id = $2 FOR KEY SHARE",
            )
            .bind(repo.as_str())
            .bind(key(label))
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            let Some(name) = name else { continue };
            sqlx::query(
                "INSERT INTO item_labels (repo, kind, number, label_id) VALUES ($1, 'issue', $2, $3)",
            )
            .bind(repo.as_str())
            .bind(key(number))
            .bind(key(label))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            let mut event = Note::new(IssueEventKind::Labeled, new.visibility);
            event.to = Some(name);
            note(&mut tx, repo, number, actor, new.now, event).await?;
        }
        for assignee in new.assignees {
            let account: Option<String> = sqlx::query_scalar(
                "INSERT INTO item_assignees (repo, kind, number, name, account_id)
                 VALUES ($1, 'issue', $2, $3, (SELECT account_id FROM users WHERE id = $3))
                 RETURNING account_id",
            )
            .bind(repo.as_str())
            .bind(key(number))
            .bind(assignee.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            let mut event = Note::new(IssueEventKind::Assigned, new.visibility);
            event.subject = Some((assignee.to_string(), account));
            note(&mut tx, repo, number, actor, new.now, event).await?;
        }
        finish(tx, repo, number, IssueViewer::Team).await
    }

    async fn get_issue(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
    ) -> Result<Option<Issue>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, repo, number, viewer).await
    }

    async fn list_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<Issue>> {
        let searching = filter.search.is_some();
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let mut tx = conn.begin().await.map_err(db)?;
        if searching {
            bound_search(&mut tx).await?;
        }
        let search = SearchSql::new(filter.search.as_ref());
        let SearchSql {
            condition, rank, ..
        } = &search;
        let (at, max) = (search.next_param(), search.next_param() + 1);
        let tail = match &filter.search {
            None => format!(
                "AND (${at}::bigint IS NULL OR i.number < ${at}) ORDER BY i.number DESC LIMIT ${max}"
            ),
            Some(_) => format!(
                "AND ({condition})
                 AND (${at}::bigint IS NULL OR ({rank}, i.number) < (SELECT {rank}, i.number FROM issues i
                      WHERE i.repo = $1 AND i.number = ${at} AND ($2 OR i.visibility = 'public')))
                 ORDER BY {rank} DESC, i.number DESC LIMIT ${max}"
            ),
        };
        let sql = format!("{}{tail}", issue_select!(issue_filter!()));
        let rows = bind_filter!(
            sqlx::query(AssertSqlSafe(sql)),
            repo,
            filter,
            viewer,
            search
        )
        .bind(before.map(key))
        .bind(row_limit(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| search_error(e, searching))?;
        let mut issues = rows.iter().map(issue_from).collect::<Result<Vec<_>>>()?;
        fill(&mut tx, repo, &mut issues, viewer).await?;
        tx.commit().await.map_err(db)?;
        Ok(issues)
    }

    async fn count_issues(
        &self,
        repo: &RepoId,
        filter: &IssueFilter,
        viewer: IssueViewer,
    ) -> Result<u64> {
        let searching = filter.search.is_some();
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let mut tx = conn.begin().await.map_err(db)?;
        if searching {
            bound_search(&mut tx).await?;
        }
        let search = SearchSql::new(filter.search.as_ref());
        let sql = format!(
            "{}AND ({})",
            concat!(
                "SELECT count(*) FROM issues i WHERE i.repo = $1 AND ($2 OR i.visibility = 'public') ",
                issue_filter!()
            ),
            search.condition
        );
        let n: i64 = bind_filter!(
            sqlx::query_scalar(AssertSqlSafe(sql)),
            repo,
            filter,
            viewer,
            search
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| search_error(e, searching))?;
        tx.commit().await.map_err(db)?;
        stored(n, "issues")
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
        let mut tx = self.write_to(repo).await?;
        let old = locked(&mut tx, repo, number, viewer).await?;
        let title = edit.title.filter(|t| t != &old.title);
        let body = edit.body.filter(|b| b != &old.body);
        let issue_type = edit.issue_type.filter(|t| t != &old.issue_type);
        let visibility = edit
            .visibility
            .filter(|v| viewer == IssueViewer::Team && *v != old.visibility);
        if title.is_none() && body.is_none() && issue_type.is_none() && visibility.is_none() {
            return finish(tx, repo, number, viewer).await;
        }
        sqlx::query(
            "UPDATE issues SET title = COALESCE($3, title), body = COALESCE($4, body), type = COALESCE($5, type),
                 visibility = COALESCE($6, visibility), updated_at = $7
             WHERE repo = $1 AND number = $2",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(title.as_deref())
        .bind(body.as_deref())
        .bind(issue_type.as_ref().map(IssueType::as_str))
        .bind(visibility.map(IssueVisibility::as_str))
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        // A change of visibility has an internal side, and its events take that one.
        let seen = match visibility {
            Some(_) => IssueVisibility::Internal,
            None => old.visibility,
        };
        if let Some(to) = title {
            let mut event = Note::new(IssueEventKind::Retitled, seen);
            (event.from, event.to) = (Some(old.title), Some(to));
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        if body.is_some() {
            let author: bool = sqlx::query_scalar(concat!(
                "SELECT EXISTS (SELECT 1 FROM issues i WHERE i.repo = $1 AND i.number = $2 AND ",
                name!("i", "author"),
                " = $3",
                not_retaken!("i.author_account_id", "$3"),
                ")"
            ))
            .bind(repo.as_str())
            .bind(key(number))
            .bind(actor.user.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if !author || actor.acting_admin.is_some() {
                let event = Note::new(IssueEventKind::BodyEdited, seen);
                note(&mut tx, repo, number, actor, now, event).await?;
            }
        }
        if let Some(to) = issue_type {
            let mut event = Note::new(IssueEventKind::Retyped, seen);
            event.from = Some(old.issue_type.as_str().to_string());
            event.to = Some(to.as_str().to_string());
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        if let Some(to) = visibility {
            let mut event = Note::new(IssueEventKind::VisibilityChanged, seen);
            event.from = Some(old.visibility.as_str().to_string());
            event.to = Some(to.as_str().to_string());
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        finish(tx, repo, number, viewer).await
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
        let mut tx = self.write_to(repo).await?;
        let old = locked(&mut tx, repo, number, viewer).await?;
        change_state(&mut tx, repo, &old, change, actor, now).await?;
        finish(tx, repo, number, viewer).await
    }

    async fn add_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        new: NewIssueComment,
        viewer: IssueViewer,
    ) -> Result<IssueComment> {
        let mut tx = self.write_to(repo).await?;
        let issue = locked(&mut tx, repo, number, viewer).await?;
        let visibility = match (issue.visibility, viewer) {
            (IssueVisibility::Internal, _) => IssueVisibility::Internal,
            (_, IssueViewer::Team) => new.visibility,
            (_, IssueViewer::Outsider) => IssueVisibility::Public,
        };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO issue_comments (repo, number, body, visibility, author, author_account_id, acting_admin,
                 acting_admin_account_id, created_at)
             VALUES ($1, $2, $3, $4, $5, (SELECT account_id FROM users WHERE id = $5),
                 $6, (SELECT account_id FROM users WHERE id = $6), $7)
             RETURNING id",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(&new.body)
        .bind(visibility.as_str())
        .bind(new.author.as_str())
        .bind(new.acting_admin.as_ref().map(UserId::as_str))
        .bind(new.now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if visibility == IssueVisibility::Public {
            touch(&mut tx, repo, number, new.now).await?;
        }
        tx.commit().await.map_err(db)?;
        Ok(IssueComment {
            id: stored(id, "id")?,
            number,
            author: new.author,
            acting_admin: new.acting_admin,
            body: new.body,
            visibility,
            created_at: new.now,
            edited_at: None,
        })
    }

    async fn get_issue_comment(
        &self,
        repo: &RepoId,
        number: u64,
        id: u64,
        viewer: IssueViewer,
    ) -> Result<Option<IssueComment>> {
        let row = sqlx::query(comment_select!(
            "AND c.id = $3 AND ($4 OR c.visibility = 'public') AND EXISTS (SELECT 1 FROM issues i
                 WHERE i.repo = c.repo AND i.number = c.number AND ($4 OR i.visibility = 'public'))"
        ))
        .bind(repo.as_str())
        .bind(key(number))
        .bind(key(id))
        .bind(viewer == IssueViewer::Team)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(comment_from).transpose()
    }

    async fn list_issue_comments(
        &self,
        repo: &RepoId,
        number: u64,
        viewer: IssueViewer,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<IssueComment>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        require_issue(&mut conn, repo, number, viewer).await?;
        drop(conn);
        let rows = sqlx::query(comment_select!(
            "AND ($3 OR c.visibility = 'public') AND c.id > $4 ORDER BY c.id LIMIT $5"
        ))
        .bind(repo.as_str())
        .bind(key(number))
        .bind(viewer == IssueViewer::Team)
        .bind(after.map_or(0, key))
        .bind(row_limit(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(comment_from).collect()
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
        let mut tx = self.write_to(repo).await?;
        locked(&mut tx, repo, number, viewer).await?;
        let visibility: Option<String> = sqlx::query_scalar(
            "UPDATE issue_comments SET body = $4, edited_at = $5
             WHERE repo = $1 AND number = $2 AND id = $3 AND deleted_at IS NULL AND ($6 OR visibility = 'public')
             RETURNING visibility",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(key(id))
        .bind(body)
        .bind(now)
        .bind(viewer == IssueViewer::Team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let visibility = visibility.ok_or(PynError::IssueCommentNotFound(id))?;
        if IssueVisibility::stored(&visibility) == IssueVisibility::Public {
            touch(&mut tx, repo, number, now).await?;
        }
        let row = sqlx::query(comment_select!("AND c.id = $3"))
            .bind(repo.as_str())
            .bind(key(number))
            .bind(key(id))
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let comment = comment_from(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(comment)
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
        let mut tx = self.write_to(repo).await?;
        let issue = locked(&mut tx, repo, number, viewer).await?;
        let visibility: Option<String> = sqlx::query_scalar(
            "UPDATE issue_comments SET body = '', deleted_at = $4
             WHERE repo = $1 AND number = $2 AND id = $3 AND deleted_at IS NULL AND ($5 OR visibility = 'public')
             RETURNING visibility",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(key(id))
        .bind(now)
        .bind(viewer == IssueViewer::Team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let visibility = visibility.ok_or(PynError::IssueCommentNotFound(id))?;
        let mut event = Note::new(IssueEventKind::CommentDeleted, issue.visibility);
        if IssueVisibility::stored(&visibility) == IssueVisibility::Public {
            touch(&mut tx, repo, number, now).await?;
        } else {
            event.visibility = IssueVisibility::Internal;
        }
        note(&mut tx, repo, number, actor, now, event).await?;
        tx.commit().await.map_err(db)?;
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
        let mut conn = self.pool.acquire().await.map_err(db)?;
        require_issue(&mut conn, repo, number, viewer).await?;
        drop(conn);
        let known: Vec<&str> = IssueEventKind::ALL.iter().map(|k| k.as_str()).collect();
        let rows = sqlx::query(concat!(
            "SELECT e.id, e.number, e.kind, e.visibility, e.at, e.old_value, e.new_value, e.milestone_id,
                 e.milestone_scope, ",
            name!("e", "actor"),
            " AS actor, ",
            name!("e", "acting_admin"),
            " AS acting_admin, ",
            name!("e", "subject"),
            " AS subject
             FROM issue_events e
             WHERE e.repo = $1 AND e.number = $2 AND ($3 OR e.visibility = 'public') AND e.id > $4
               AND e.kind = ANY($5)
             ORDER BY e.id LIMIT $6"
        ))
        .bind(repo.as_str())
        .bind(key(number))
        .bind(viewer == IssueViewer::Team)
        .bind(after.map_or(0, key))
        .bind(&known)
        .bind(row_limit(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut events = Vec::with_capacity(rows.len());
        for row in &rows {
            let Some(kind) = IssueEventKind::stored(&row.get::<String, _>("kind")) else {
                continue;
            };
            events.push(IssueEvent {
                id: stored(row.get::<i64, _>("id"), "id")?,
                number: stored(row.get::<i64, _>("number"), "number")?,
                kind,
                visibility: IssueVisibility::stored(&row.get::<String, _>("visibility")),
                actor: UserId::new(row.get::<String, _>("actor")),
                acting_admin: person(row, "acting_admin"),
                at: row.get("at"),
                subject: person(row, "subject"),
                from: row.get("old_value"),
                to: row.get("new_value"),
                milestone: stamp_from(row, "milestone_id", "milestone_scope")?,
            });
        }
        Ok(events)
    }

    async fn is_issue_author(
        &self,
        repo: &RepoId,
        number: u64,
        comment: Option<u64>,
        user: &UserId,
    ) -> Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (
               SELECT 1 FROM issues i JOIN users u ON u.account_id = i.author_account_id
                WHERE $4::bigint IS NULL AND i.repo = $1 AND i.number = $2 AND u.id = $3
               UNION ALL
               SELECT 1 FROM issue_comments c JOIN users u ON u.account_id = c.author_account_id
                WHERE c.repo = $1 AND c.number = $2 AND c.id = $4 AND u.id = $3)",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(user.as_str())
        .bind(comment.map(key))
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn issue_openers(&self, repo: &RepoId) -> Result<IssueOpeners> {
        let stored: Option<String> =
            sqlx::query_scalar("SELECT openers FROM issue_settings WHERE repo = $1")
                .bind(repo.as_str())
                .fetch_optional(&self.pool)
                .await
                .map_err(db)?;
        Ok(stored.map_or_else(IssueOpeners::default, |s| IssueOpeners::stored(&s)))
    }

    async fn set_issue_openers(&self, repo: &RepoId, openers: IssueOpeners) -> Result<()> {
        let mut tx = self.write_to(repo).await?;
        sqlx::query(
            "INSERT INTO issue_settings (repo, openers) VALUES ($1, $2)
             ON CONFLICT (repo) DO UPDATE SET openers = excluded.openers",
        )
        .bind(repo.as_str())
        .bind(openers.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    async fn create_label(&self, repo: &RepoId, new: NewLabel) -> Result<Label> {
        let mut tx = self.write_to(repo).await?;
        // One creation at a time, so the count holds.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("repo-labels:{repo}"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let held: i64 = sqlx::query_scalar("SELECT count(*) FROM labels WHERE repo = $1")
            .bind(repo.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let full = held >= row_limit(REPO_LABELS_MAX);
        let row = sqlx::query(
            "INSERT INTO labels (repo, name, color, description) VALUES ($1, $2, $3, $4)
             RETURNING id, name, color, description",
        )
        .bind(repo.as_str())
        .bind(&new.name)
        .bind(&new.color)
        .bind(&new.description)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| label_error(e, &new.name))?;
        // After the insert, so a taken name is reported as taken.
        if full {
            return Err(too_many("a repository", REPO_LABELS_MAX, "labels"));
        }
        let label = label_from(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(label)
    }

    async fn list_labels(&self, repo: &RepoId) -> Result<Vec<Label>> {
        let rows = sqlx::query(
            "SELECT id, name, color, description FROM labels WHERE repo = $1 ORDER BY lower(name) COLLATE \"C\"",
        )
        .bind(repo.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(label_from).collect()
    }

    async fn labels_named(&self, repos: &[RepoId], names: &[String]) -> Result<Vec<String>> {
        let repos: Vec<&str> = repos.iter().map(RepoId::as_str).collect();
        sqlx::query_scalar("SELECT name FROM labels WHERE repo = ANY($1) AND lower(name) = ANY($2)")
            .bind(repos)
            .bind(names)
            .fetch_all(&self.pool)
            .await
            .map_err(db)
    }

    async fn milestones_named(
        &self,
        owners: &[MilestoneOwner],
        titles: &[String],
    ) -> Result<Vec<String>> {
        let (mut repos, mut orgs) = (Vec::new(), Vec::new());
        for owner in owners {
            match owner {
                MilestoneOwner::Repository(repo) => repos.push(repo.as_str()),
                MilestoneOwner::Organization(org) => orgs.push(org.as_str()),
            }
        }
        sqlx::query_scalar(
            "SELECT title FROM milestones
             WHERE (repo = ANY($1) OR org_account_id = ANY($2)) AND lower(title) = ANY($3)",
        )
        .bind(repos)
        .bind(orgs)
        .bind(titles)
        .fetch_all(&self.pool)
        .await
        .map_err(db)
    }

    async fn edit_label(&self, repo: &RepoId, id: u64, edit: LabelEdit) -> Result<Label> {
        let mut tx = self.write_to(repo).await?;
        let row = sqlx::query(
            "UPDATE labels SET name = COALESCE($3, name), color = COALESCE($4, color),
                 description = COALESCE($5, description)
             WHERE repo = $1 AND id = $2
             RETURNING id, name, color, description",
        )
        .bind(repo.as_str())
        .bind(key(id))
        .bind(edit.name.as_deref())
        .bind(edit.color.as_deref())
        .bind(edit.description.as_deref())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| label_error(e, edit.name.as_deref().unwrap_or_default()))?
        .ok_or(PynError::LabelNotFound(id))?;
        let label = label_from(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(label)
    }

    async fn delete_label(&self, repo: &RepoId, id: u64) -> Result<()> {
        let mut tx = self.write_to(repo).await?;
        let gone = sqlx::query("DELETE FROM labels WHERE repo = $1 AND id = $2")
            .bind(repo.as_str())
            .bind(key(id))
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
        if gone == 0 {
            return Err(PynError::LabelNotFound(id));
        }
        tx.commit().await.map_err(db)?;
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
        let mut tx = self.write_to(repo).await?;
        let issue = locked(&mut tx, repo, number, viewer).await?;
        // Held, so the label is not deleted before the item row names it.
        let name: String =
            sqlx::query_scalar("SELECT name FROM labels WHERE repo = $1 AND id = $2 FOR KEY SHARE")
                .bind(repo.as_str())
                .bind(key(label))
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(PynError::LabelNotFound(label))?;
        let sql = match on {
            true => {
                "INSERT INTO item_labels (repo, kind, number, label_id) VALUES ($1, 'issue', $2, $3) ON CONFLICT DO NOTHING"
            }
            false => {
                "DELETE FROM item_labels WHERE repo = $1 AND kind = 'issue' AND number = $2 AND label_id = $3"
            }
        };
        let changed = sqlx::query(sql)
            .bind(repo.as_str())
            .bind(key(number))
            .bind(key(label))
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
        if on && changed > 0 && issue.labels.len() >= ISSUE_LABELS_MAX {
            return Err(too_many("an issue", ISSUE_LABELS_MAX, "labels"));
        }
        if changed > 0 {
            let kind = if on {
                IssueEventKind::Labeled
            } else {
                IssueEventKind::Unlabeled
            };
            let mut event = Note::new(kind, issue.visibility);
            *(if on { &mut event.to } else { &mut event.from }) = Some(name);
            touch(&mut tx, repo, number, now).await?;
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        finish(tx, repo, number, viewer).await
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
        let mut tx = self.write_to(repo).await?;
        let mut issue = locked(&mut tx, repo, number, viewer).await?;
        if on {
            // A deleted account's assignment gives way to the account that has since taken its name.
            let stale = sqlx::query(
                "DELETE FROM item_assignees WHERE repo = $1 AND kind = 'issue' AND number = $2 AND name = $3
                   AND account_id IS NULL AND EXISTS (SELECT 1 FROM users WHERE id = $3)",
            )
            .bind(repo.as_str())
            .bind(key(number))
            .bind(assignee.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if stale > 0 {
                fill(&mut tx, repo, std::slice::from_mut(&mut issue), viewer).await?;
            }
        }
        if issue.assignees.contains(assignee) == on {
            return finish(tx, repo, number, viewer).await;
        }
        if on && issue.assignees.len() >= ISSUE_ASSIGNEES_MAX {
            return Err(too_many("an issue", ISSUE_ASSIGNEES_MAX, "assignees"));
        }
        let sql = match on {
            true => {
                "INSERT INTO item_assignees (repo, kind, number, name, account_id)
                 VALUES ($1, 'issue', $2, $3, (SELECT account_id FROM users WHERE id = $3))
                 RETURNING account_id"
            }
            false => concat!(
                "DELETE FROM item_assignees a WHERE a.repo = $1 AND a.kind = 'issue' AND a.number = $2 AND ",
                assignee_name!(),
                " = $3 RETURNING a.account_id"
            ),
        };
        let account: Option<String> = sqlx::query_scalar(sql)
            .bind(repo.as_str())
            .bind(key(number))
            .bind(assignee.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let kind = if on {
            IssueEventKind::Assigned
        } else {
            IssueEventKind::Unassigned
        };
        let mut event = Note::new(kind, issue.visibility);
        event.subject = Some((assignee.to_string(), account));
        touch(&mut tx, repo, number, now).await?;
        note(&mut tx, repo, number, actor, now, event).await?;
        finish(tx, repo, number, viewer).await
    }

    async fn unassign_open_issue(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut tx = self.write_to(repo).await?;
        // The row lock holds the state until commit.
        let issue = locked(&mut tx, repo, number, IssueViewer::Team).await?;
        if issue.state != IssueState::Open || !issue.assignees.contains(assignee) {
            return Ok(false);
        }
        let account: Option<String> = sqlx::query_scalar(concat!(
            "DELETE FROM item_assignees a WHERE a.repo = $1 AND a.kind = 'issue' AND a.number = $2 AND ",
            assignee_name!(),
            " = $3 RETURNING a.account_id"
        ))
        .bind(repo.as_str())
        .bind(key(number))
        .bind(assignee.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let mut event = Note::new(IssueEventKind::Unassigned, issue.visibility);
        event.subject = Some((assignee.to_string(), account));
        touch(&mut tx, repo, number, now).await?;
        note(&mut tx, repo, number, actor, now, event).await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    async fn create_milestone(
        &self,
        owner: &MilestoneOwner,
        new: NewMilestone,
        actor: Actor<'_>,
    ) -> Result<Milestone> {
        // Holds the sequence, so one creation at a time and the count holds.
        let (mut tx, number) = match owner {
            MilestoneOwner::Repository(repo) => {
                let mut tx = self.write_to(repo).await?;
                let number = next_number(&mut tx, repo, "milestone").await?;
                (tx, number)
            }
            MilestoneOwner::Organization(org) => {
                let mut tx = self.pool.begin().await.map_err(db)?;
                hold_org(&mut tx, org, PynError::OrgNotFound(org.to_string())).await?;
                let number: i64 = sqlx::query_scalar(
                    "INSERT INTO org_milestone_numbers AS n (org_account_id, last) VALUES ($1, 1)
                     ON CONFLICT (org_account_id) DO UPDATE SET last = n.last + 1 RETURNING last",
                )
                .bind(org.as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                (tx, number)
            }
        };
        let (column, value) = owner_column(owner);
        let held: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT count(*) FROM milestones WHERE {column} = $1"
        )))
        .bind(value)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO milestones ({column}, number, title, description, due_on, state, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, 'open', $6, $6)"
        )))
        .bind(value)
        .bind(number)
        .bind(&new.title)
        .bind(&new.description)
        .bind(new.due_on)
        .bind(new.now)
        .execute(&mut *tx)
        .await
        .map_err(|e| milestone_error(e, &new.title))?;
        // After the insert, so a taken title is reported as taken.
        if held >= row_limit(REPO_MILESTONES_MAX) {
            return Err(too_many("an owner", REPO_MILESTONES_MAX, "milestones"));
        }
        let number = stored(number, "number")?;
        let made = load_milestone(&mut tx, owner, number, &IssueRepos::default()).await?;
        let description = Some(made.description.clone());
        let event = (MilestoneEventKind::Created, None, description);
        note_milestone(&mut tx, owner, &made, actor, new.now, event).await?;
        tx.commit().await.map_err(db)?;
        Ok(made)
    }

    async fn get_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Milestone> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_milestone(&mut conn, owner, number, repos).await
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
        let (team, all) = scope(repos);
        let sql = milestone_select(
            owner,
            "AND ($4::text IS NULL OR m.state = $4)
             AND ($5::bigint IS NULL OR CASE WHEN $6::date IS NULL THEN m.due_on IS NULL AND m.number > $5
                  ELSE m.due_on IS NULL OR (m.due_on, m.number) > ($6, $5) END)
             GROUP BY m.id
             HAVING NOT $8 OR count(i.number) > 0
             ORDER BY m.due_on NULLS LAST, m.number
             LIMIT $7",
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(owner_column(owner).1)
            .bind(&team)
            .bind(&all)
            .bind(state.map(IssueState::as_str))
            .bind(after.map(|a| key(a.number)))
            .bind(after.and_then(|a| a.due_on))
            .bind(row_limit(limit))
            .bind(held)
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        rows.iter().map(milestone_from).collect()
    }

    async fn count_milestones(
        &self,
        owner: &MilestoneOwner,
        state: Option<IssueState>,
        repos: &IssueRepos,
        held: bool,
    ) -> Result<u64> {
        let (team, all) = scope(repos);
        let (column, value) = owner_column(owner);
        let sql = format!(
            "SELECT count(*) FROM milestones m
             WHERE m.{column} = $1 AND ($4::text IS NULL OR m.state = $4)
               AND (NOT $5 OR EXISTS (SELECT 1 FROM item_milestones s
                    JOIN issues i ON i.repo = s.repo AND i.number = s.number
                    WHERE s.milestone_id = m.id AND s.kind = 'issue' AND i.repo = ANY($3)
                      AND (i.repo = ANY($2) OR i.visibility = 'public')))"
        );
        let n: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(value)
            .bind(&team)
            .bind(&all)
            .bind(state.map(IssueState::as_str))
            .bind(held)
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        stored(n, "count")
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
        let mut tx = match owner {
            MilestoneOwner::Repository(repo) => self.write_to(repo).await?,
            MilestoneOwner::Organization(org) => {
                let mut tx = self.pool.begin().await.map_err(db)?;
                hold_org(&mut tx, org, PynError::MilestoneNotFound(number)).await?;
                tx
            }
        };
        hold_milestones(&mut tx, owner).await?;
        let old = load_milestone(&mut tx, owner, number, repos).await?;
        let title = edit.title.unwrap_or_else(|| old.title.clone());
        let description = edit.description.unwrap_or_else(|| old.description.clone());
        let due_on = edit.due_on.unwrap_or(old.due_on);
        let state = edit.state.unwrap_or(old.state);
        if (&title, &description, due_on, state)
            == (&old.title, &old.description, old.due_on, old.state)
        {
            return Ok((old.clone(), old));
        }
        let closed_at = match state {
            _ if state == old.state => old.closed_at,
            IssueState::Closed => Some(now),
            IssueState::Open => None,
        };
        sqlx::query(
            "UPDATE milestones SET title = $2, description = $3, due_on = $4, state = $5, closed_at = $6,
                 updated_at = $7
             WHERE id = $1",
        )
        .bind(key(old.id))
        .bind(&title)
        .bind(&description)
        .bind(due_on)
        .bind(state.as_str())
        .bind(closed_at)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| milestone_error(e, &title))?;
        let after = load_milestone(&mut tx, owner, number, repos).await?;
        for change in MilestoneEvent::changes(&old, &after) {
            note_milestone(&mut tx, owner, &after, actor, now, change).await?;
        }
        tx.commit().await.map_err(db)?;
        Ok((old, after))
    }

    async fn delete_milestone(
        &self,
        owner: &MilestoneOwner,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut tx = match owner {
            MilestoneOwner::Repository(repo) => {
                let mut tx = self.write_to(repo).await?;
                hold_milestones(&mut tx, owner).await?;
                tx
            }
            MilestoneOwner::Organization(org) => self.write_to_milestoned(org, number).await?,
        };
        remove_milestone(&mut tx, owner, number, actor, now).await?;
        tx.commit().await.map_err(db)
    }

    async fn milestone_events(
        &self,
        owner: &MilestoneOwner,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<MilestoneEvent>> {
        let known: Vec<&str> = MilestoneEventKind::ALL.iter().map(|k| k.as_str()).collect();
        let (column, value) = owner_column(owner);
        let sql = format!(
            "{}{}{}{}{}WHERE e.{column} = $1 AND e.id > $2 AND e.kind = ANY($3) ORDER BY e.id LIMIT $4",
            "SELECT e.id, e.milestone_id, e.scope, e.number, e.kind, e.at, e.title, e.due_on, e.old_value,
                 e.new_value, ",
            name!("e", "actor"),
            " AS actor, ",
            name!("e", "acting_admin"),
            " AS acting_admin FROM milestone_events e ",
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(value)
            .bind(after.map_or(0, key))
            .bind(&known)
            .bind(row_limit(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let mut events = Vec::with_capacity(rows.len());
        for row in &rows {
            let kind = MilestoneEventKind::stored(&row.get::<String, _>("kind"));
            let Some((kind, milestone)) = kind.zip(stamp_from(row, "milestone_id", "scope")?)
            else {
                continue;
            };
            events.push(MilestoneEvent {
                id: stored(row.get::<i64, _>("id"), "id")?,
                milestone,
                number: stored(row.get::<i64, _>("number"), "number")?,
                kind,
                actor: UserId::new(row.get::<String, _>("actor")),
                acting_admin: person(row, "acting_admin"),
                at: row.get("at"),
                title: row.get("title"),
                due_on: row.get("due_on"),
                from: row.get("old_value"),
                to: row.get("new_value"),
            });
        }
        Ok(events)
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
        let mut tx = self.write_to(repo).await?;
        // The organization's first, as its deletes take it before any issue row.
        let org = org.map(|o| MilestoneOwner::Organization(o.clone()));
        if let Some(org) = &org {
            hold_milestones(&mut tx, org).await?;
        }
        let own = MilestoneOwner::Repository(repo.clone());
        hold_milestones(&mut tx, &own).await?;
        let issue = locked(&mut tx, repo, number, viewer).await?;
        let new = match milestone {
            Some((scope, n)) => {
                let owner = match scope {
                    MilestoneScope::Repository => &own,
                    MilestoneScope::Organization => {
                        org.as_ref().ok_or(PynError::MilestoneNotFound(n))?
                    }
                };
                Some(load_milestone(&mut tx, owner, n, &IssueRepos::default()).await?)
            }
            None => None,
        };
        if issue.milestone.as_ref().map(|m| m.id) == new.as_ref().map(|m| m.id) {
            return finish(tx, repo, number, viewer).await;
        }
        let change = match new {
            Some(_) => {
                "INSERT INTO item_milestones (repo, kind, number, milestone_id) VALUES ($1, 'issue', $2, $3)
                 ON CONFLICT (repo, kind, number) DO UPDATE SET milestone_id = excluded.milestone_id"
            }
            None => {
                "DELETE FROM item_milestones WHERE repo = $1 AND kind = 'issue' AND number = $2
                   AND $3::bigint IS NULL"
            }
        };
        sqlx::query(change)
            .bind(repo.as_str())
            .bind(key(number))
            .bind(new.as_ref().map(|m| key(m.id)))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        touch(&mut tx, repo, number, now).await?;
        if let Some(old) = issue.milestone {
            let mut event = Note::new(IssueEventKind::Demilestoned, issue.visibility);
            event.from = Some(old.title);
            event.milestone = Some(MilestoneStamp {
                id: old.id,
                scope: old.scope,
            });
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        if let Some(new) = new {
            let mut event = Note::new(IssueEventKind::Milestoned, issue.visibility);
            event.to = Some(new.title);
            event.milestone = Some(MilestoneStamp {
                id: new.id,
                scope: new.scope,
            });
            note(&mut tx, repo, number, actor, now, event).await?;
        }
        finish(tx, repo, number, viewer).await
    }

    async fn milestoned_repos(&self, org: &AccountId) -> Result<Vec<RepoId>> {
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT s.repo FROM milestones m JOIN item_milestones s ON s.milestone_id = m.id
             WHERE m.org_account_id = $1 AND s.kind = 'issue'",
        )
        .bind(org.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(found.into_iter().map(RepoId::new).collect())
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
        let owner = MilestoneOwner::Organization(org.clone());
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = load_milestone(&mut tx, &owner, number, &IssueRepos::default())
            .await?
            .id;
        let (team, all) = scope(repos);
        let rows = sqlx::query(concat!(
            across_select!(),
            milestoned_from!(),
            "AND ($5::timestamptz IS NULL OR i.created_at < $5
                  OR (i.created_at = $5 AND (i.repo > $6 OR (i.repo = $6 AND i.number < $7))))
             ORDER BY i.created_at DESC, i.repo, i.number DESC LIMIT $8"
        ))
        .bind(key(id))
        .bind(&team)
        .bind(&all)
        .bind(state.map(IssueState::as_str))
        .bind(after.map(|c| c.at))
        .bind(after.map(|c| c.repo.as_str()))
        .bind(after.map(|c| key(c.number)))
        .bind(row_limit(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let found = issues_across(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        Ok(found)
    }

    async fn count_milestone_issues(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        state: Option<IssueState>,
    ) -> Result<u64> {
        let owner = MilestoneOwner::Organization(org.clone());
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = load_milestone(&mut tx, &owner, number, &IssueRepos::default())
            .await?
            .id;
        let (team, all) = scope(repos);
        let n: i64 = sqlx::query_scalar(concat!("SELECT count(*) ", milestoned_from!()))
            .bind(key(id))
            .bind(&team)
            .bind(&all)
            .bind(state.map(IssueState::as_str))
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        stored(n, "issues")
    }
}
