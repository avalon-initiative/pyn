//! Filtered, sorted and grouped board items. Everything a caller sends is bound; the SQL is fixed.

use pyn_core::board::Board;
use pyn_core::board_query::{GroupCount, GroupKey, ItemQuery, ItemRef, SortKey, Test, bad_cursor};
use pyn_core::issue::{IssueRepos, IssueState};
use pyn_core::{RepoId, Result};
use serde_json::{Value, json};
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::query::Query;
use sqlx::{PgConnection, Postgres, Row};

use super::db;
use crate::board_items::{held_items, scoped, status_id};
use crate::issues::{across_select, assignee_name, name, not_retaken, scope};
use crate::num::{key, row_limit, stored};

/// `keyed`: every item of the scope the caller sees, with its sort value. `$1` to `$9`.
macro_rules! keyed {
    () => {
        concat!(
            held_items!("$4", "$5"),
            ", keyed AS (
                SELECT h.repo, h.number, h.status_id, h.sprint, h.carried,
                    COALESCE(h.rank, 9223372036854775807) AS rank,
                    CASE $7::text
                        WHEN 'manual' THEN h.rank
                        WHEN 'number' THEN h.number
                        WHEN 'status' THEN array_position($8::bigint[], h.status_id)::bigint
                        WHEN 'sprint' THEN h.sprint
                        WHEN 'created' THEN (extract(epoch FROM i.created_at) * 1000000)::bigint
                        WHEN 'updated' THEN (extract(epoch FROM i.updated_at) * 1000000)::bigint
                    END AS knum,
                    CASE $7::text
                        WHEN 'title' THEN lower(i.title)
                        WHEN 'type' THEN i.type
                        WHEN 'repo' THEN (SELECT lower(r.name) FROM repositories r WHERE r.id = i.repo)
                        WHEN 'milestone' THEN (SELECT lower(m.title) FROM item_milestones s
                            JOIN milestones m ON m.id = s.milestone_id
                            WHERE s.repo = i.repo AND s.kind = 'issue' AND s.number = i.number)
                        WHEN 'assignee' THEN (SELECT min(lower(",
            assignee_name!(),
            ") COLLATE \"C\") FROM item_assignees a
                            WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number)
                    END AS ktext
                FROM held h JOIN issues i ON i.repo = h.repo AND i.number = h.number
                WHERE i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')) "
        )
    };
}

/// `matched`: those of `keyed` that the clauses `$6` take; `$9` are the repositories showing team assignees.
macro_rules! matched {
    () => {
        concat!(
            keyed!(),
            ", matched AS (
                SELECT k.* FROM keyed k JOIN issues i ON i.repo = k.repo AND i.number = k.number
                WHERE NOT EXISTS (SELECT 1 FROM jsonb_to_recordset($6::text::jsonb) AS c(neg boolean, atoms jsonb)
                    WHERE c.neg = EXISTS (SELECT 1 FROM jsonb_to_recordset(c.atoms)
                            AS t(test text, inv boolean, id bigint, s text)
                        WHERE t.inv <> CASE t.test
                            WHEN 'status' THEN COALESCE(k.status_id = t.id, false)
                            WHEN 'has_status' THEN k.status_id IS NOT NULL
                            WHEN 'repo' THEN i.repo = t.s
                            WHEN 'state' THEN i.state = t.s
                            WHEN 'type' THEN lower(i.type) = t.s
                            WHEN 'number' THEN i.number = t.id
                            WHEN 'text' THEN strpos(lower(i.title), lower(t.s)) > 0
                                OR strpos(lower(i.body), lower(t.s)) > 0
                            WHEN 'label' THEN EXISTS (SELECT 1 FROM item_labels il
                                JOIN labels l ON l.id = il.label_id
                                WHERE il.repo = i.repo AND il.kind = 'issue' AND il.number = i.number
                                  AND lower(l.name) = lower(t.s))
                            WHEN 'has_label' THEN EXISTS (SELECT 1 FROM item_labels il
                                WHERE il.repo = i.repo AND il.kind = 'issue' AND il.number = i.number)
                            WHEN 'assignee' THEN EXISTS (SELECT 1 FROM item_assignees a
                                WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number
                                  AND lower(",
            assignee_name!(),
            ") = lower(t.s)",
            not_retaken!("a.account_id", "t.s"),
            ")
                            WHEN 'team' THEN i.repo = ANY($9) AND EXISTS (SELECT 1 FROM item_team_assignees ta
                                WHERE ta.repo = i.repo AND ta.kind = 'issue' AND ta.number = i.number
                                  AND lower(ta.slug) = lower(t.s))
                            WHEN 'has_assignee' THEN EXISTS (SELECT 1 FROM item_assignees a
                                    WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number)
                                OR (i.repo = ANY($9) AND EXISTS (SELECT 1 FROM item_team_assignees ta
                                    WHERE ta.repo = i.repo AND ta.kind = 'issue' AND ta.number = i.number))
                            WHEN 'milestone' THEN EXISTS (SELECT 1 FROM item_milestones s
                                JOIN milestones m ON m.id = s.milestone_id
                                WHERE s.repo = i.repo AND s.kind = 'issue' AND s.number = i.number
                                  AND lower(m.title) = lower(t.s))
                            WHEN 'has_milestone' THEN EXISTS (SELECT 1 FROM item_milestones s
                                WHERE s.repo = i.repo AND s.kind = 'issue' AND s.number = i.number)
                            WHEN 'sprint' THEN COALESCE(k.sprint = t.id, false)
                            WHEN 'held_sprint' THEN EXISTS (SELECT 1 FROM board_item_events e
                                WHERE e.board_id = $1 AND e.from_sprint_id = t.id AND e.repo = i.repo
                                  AND e.item_kind = 'issue' AND e.item_number = i.number
                                  AND e.kind IN ('sprint_finished', 'sprint_carried'))
                            WHEN 'has_sprint' THEN k.sprint IS NOT NULL
                            ELSE false
                        END))) "
        )
    };
}

/// The sort columns of `from`, as a row comparison reads them.
macro_rules! ordered {
    ($name:literal, $from:literal) => {
        concat!(
            ", ",
            $name,
            " AS (SELECT repo, number, status_id, sprint, carried, rank,
                knum IS NULL AND ktext IS NULL AS knull,
                COALESCE(knum, 0) AS n, COALESCE(ktext, '') COLLATE \"C\" AS t, repo COLLATE \"C\" AS r
             FROM ",
            $from,
            ") "
        )
    };
}

/// The test, its number and its text, as `matched` reads them.
fn atom(test: &Test) -> (&'static str, Option<i64>, Option<&str>) {
    match test {
        Test::Status(id) => ("status", Some(key(*id)), None),
        Test::HasStatus => ("has_status", None, None),
        Test::Repo(id) => ("repo", None, Some(id.as_str())),
        Test::Label(s) => ("label", None, Some(s)),
        Test::HasLabel => ("has_label", None, None),
        Test::Assignee(s) => ("assignee", None, Some(s)),
        Test::Team(s) => ("team", None, Some(s)),
        Test::HasAssignee => ("has_assignee", None, None),
        Test::Milestone(s) => ("milestone", None, Some(s)),
        Test::HasMilestone => ("has_milestone", None, None),
        Test::Type(s) => ("type", None, Some(s)),
        Test::State(s) => ("state", None, Some(IssueState::as_str(*s))),
        Test::Sprint(n) => ("sprint", i64::try_from(*n).ok(), None),
        Test::HeldSprint(id) => ("held_sprint", Some(key(*id)), None),
        Test::HasSprint => ("has_sprint", None, None),
        Test::Text(s) => ("text", None, Some(s)),
        Test::Number(n) => ("number", i64::try_from(*n).ok(), None),
    }
}

fn atoms_json(query: &ItemQuery) -> Value {
    let clauses = query.clauses.iter().map(|c| {
        let atoms: Vec<Value> = c
            .any
            .iter()
            .map(|a| {
                let (test, id, s) = atom(&a.test);
                json!({ "test": test, "inv": a.inverted, "id": id, "s": s })
            })
            .collect();
        json!({ "neg": c.negated, "atoms": atoms })
    });
    Value::Array(clauses.collect())
}

type Sql<'q> = Query<'q, Postgres, PgArguments>;

/// The values `$1` to `$9`.
struct Bound<'a> {
    board: i64,
    team: Vec<&'a str>,
    all: Vec<&'a str>,
    scope: &'static str,
    sprint: Option<i64>,
    clauses: String,
    sort: &'static str,
    statuses: Vec<i64>,
    teams: Vec<&'a str>,
}

impl<'a> Bound<'a> {
    fn new(board: &Board, repos: &'a IssueRepos, query: &'a ItemQuery) -> Self {
        let (team, all) = scope(repos);
        let (scope, sprint) = scoped(query.sprint);
        Self {
            board: key(board.id),
            team,
            all,
            scope,
            sprint,
            clauses: atoms_json(query).to_string(),
            sort: query.sort.key.as_str(),
            statuses: board.statuses.iter().map(|s| key(s.id)).collect(),
            teams: query.teams.iter().map(RepoId::as_str).collect(),
        }
    }

    fn bind<'q>(&'q self, sql: Sql<'q>) -> Sql<'q> {
        sql.bind(self.board)
            .bind(&self.team)
            .bind(&self.all)
            .bind(self.scope)
            .bind(self.sprint)
            .bind(&self.clauses)
            .bind(self.sort)
            .bind(&self.statuses)
            .bind(&self.teams)
    }
}

/// Whether the clauses search text, which may run long.
pub(crate) fn searches(query: &ItemQuery) -> bool {
    let mut atoms = query.clauses.iter().flat_map(|c| &c.any);
    atoms.any(|a| matches!(a.test, Test::Text(_)))
}

/// The rows of the page, with the columns `across_select` takes.
pub(crate) async fn page_rows(
    conn: &mut PgConnection,
    board: &Board,
    repos: &IssueRepos,
    query: &ItemQuery,
    after: Option<&ItemRef>,
    limit: usize,
) -> std::result::Result<Vec<PgRow>, PageError> {
    let bound = Bound::new(board, repos, query);
    if let Some(at) = after {
        let found = bound
            .bind(sqlx::query(concat!(
                keyed!(),
                "SELECT 1 FROM keyed WHERE repo = $10 AND number = $11 AND $6::text::jsonb IS NOT NULL
                   AND $9::text[] IS NOT NULL"
            )))
            .bind(at.repo.as_str())
            .bind(key(at.number))
            .fetch_optional(&mut *conn)
            .await?;
        if found.is_none() {
            return Err(PageError::Cursor);
        }
    }
    let status = query.status;
    let rows = bound
        .bind(sqlx::query(concat!(
            matched!(),
            ordered!("o", "matched"),
            ordered!("anchor", "keyed WHERE repo = $10 AND number = $11"),
            across_select!(),
            ", o.status_id, o.sprint, o.carried FROM o
             JOIN issues i ON i.repo = o.repo AND i.number = o.number
             LEFT JOIN anchor a ON true
             WHERE ($12 OR o.status_id IS NOT DISTINCT FROM $13)
               AND ($10::text IS NULL OR o.knull > a.knull OR (o.knull = a.knull AND (
                    (NOT $14 AND (o.n, o.t) > (a.n, a.t)) OR ($14 AND (o.n, o.t) < (a.n, a.t))
                    OR ((o.n, o.t) = (a.n, a.t) AND (o.rank, o.r, o.number) > (a.rank, a.r, a.number)))))
             ORDER BY o.knull, CASE WHEN NOT $14 THEN o.n END, CASE WHEN $14 THEN o.n END DESC,
                 CASE WHEN NOT $14 THEN o.t END, CASE WHEN $14 THEN o.t END DESC,
                 o.rank, o.r, o.number
             LIMIT $15"
        )))
        .bind(after.map(|a| a.repo.as_str()))
        .bind(after.map(|a| key(a.number)))
        .bind(status == pyn_core::board_item::BoardItemFilter::All)
        .bind(match status {
            pyn_core::board_item::BoardItemFilter::Status(id) => Some(key(id)),
            _ => None,
        })
        .bind(query.sort.descending)
        .bind(row_limit(limit))
        .fetch_all(&mut *conn)
        .await?;
    Ok(rows)
}

pub(crate) enum PageError {
    Cursor,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for PageError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

impl PageError {
    pub(crate) fn into_cursor(after: Option<&ItemRef>) -> pyn_core::PynError {
        bad_cursor(&after.map(ItemRef::encode).unwrap_or_default())
    }
}

pub(crate) async fn status_counts(
    conn: &mut PgConnection,
    board: &Board,
    repos: &IssueRepos,
    query: &ItemQuery,
) -> std::result::Result<Vec<PgRow>, sqlx::Error> {
    // Counts take no order.
    let mut bound = Bound::new(board, repos, query);
    bound.sort = SortKey::Manual.as_str();
    bound
        .bind(sqlx::query(concat!(
            matched!(),
            "SELECT status_id, count(*) AS items FROM matched GROUP BY status_id
             ORDER BY status_id NULLS FIRST"
        )))
        .fetch_all(conn)
        .await
}

pub(crate) fn status_count(row: &PgRow) -> Result<(Option<u64>, u64)> {
    let items = stored(row.get::<i64, _>("items"), "items")?;
    Ok((status_id(row.get("status_id"))?, items))
}

pub(crate) async fn group_counts(
    conn: &mut PgConnection,
    board: &Board,
    repos: &IssueRepos,
    query: &ItemQuery,
    group: GroupKey,
) -> Result<Vec<GroupCount>> {
    let mut bound = Bound::new(board, repos, query);
    bound.sort = SortKey::Manual.as_str();
    let status = match query.status {
        pyn_core::board_item::BoardItemFilter::Status(id) => Some(key(id)),
        _ => None,
    };
    let rows = bound
        .bind(sqlx::query(concat!(
            matched!(),
            "SELECT min(v.value COLLATE \"C\") AS value, count(*) AS items
             FROM matched k JOIN issues i ON i.repo = k.repo AND i.number = k.number
             LEFT JOIN LATERAL (
                 SELECT s.name AS value FROM board_statuses s WHERE $10 = 'status' AND s.id = k.status_id
                 UNION ALL SELECT r.name FROM repositories r WHERE $10 = 'repo' AND r.id = i.repo
                 UNION ALL SELECT i.type WHERE $10 = 'type'
                 UNION ALL SELECT k.sprint::text WHERE $10 = 'sprint' AND k.sprint IS NOT NULL
                 UNION ALL SELECT m.title FROM item_milestones s JOIN milestones m ON m.id = s.milestone_id
                     WHERE $10 = 'milestone' AND s.repo = i.repo AND s.kind = 'issue' AND s.number = i.number
                 UNION ALL SELECT l.name FROM item_labels il JOIN labels l ON l.id = il.label_id
                     WHERE $10 = 'label' AND il.repo = i.repo AND il.kind = 'issue' AND il.number = i.number
                 UNION ALL SELECT ",
            assignee_name!(),
            " FROM item_assignees a
                     WHERE $10 = 'assignee' AND a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number
                 UNION ALL SELECT '@' || ta.slug FROM item_team_assignees ta
                     WHERE $10 = 'assignee' AND i.repo = ANY($9) AND ta.repo = i.repo AND ta.kind = 'issue'
                       AND ta.number = i.number
             ) v ON true
             WHERE ($11 OR k.status_id IS NOT DISTINCT FROM $12)
             GROUP BY lower(v.value)"
        )))
        .bind(group.as_str())
        .bind(query.status == pyn_core::board_item::BoardItemFilter::All)
        .bind(status)
        .fetch_all(conn)
        .await
        .map_err(db)?;
    rows.iter()
        .map(|row| {
            let items = stored(row.get::<i64, _>("items"), "items")?;
            Ok((row.get("value"), items))
        })
        .collect()
}
