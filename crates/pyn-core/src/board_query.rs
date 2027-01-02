//! Filter, sort and group of a board's items (docs/concepts/boards.md).

use std::collections::HashSet;
use std::ops::Range;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::board::BoardStatus;
use crate::board_item::{BoardItemFilter, SprintScope};
use crate::issue::IssueState;
use crate::sprint::Sprint;
use crate::types::{RepoId, UserId};
use crate::webhook_secret::SecretKey;
use crate::{PynError, Result};

/// Bytes in a filter.
pub const BOARD_FILTER_MAX: usize = 1024;
/// Tokens in a filter.
pub const BOARD_FILTER_TOKENS_MAX: usize = 32;
/// Comma separated values in a filter, repeats in a part not counted.
pub const BOARD_FILTER_LIST_MAX: usize = 64;
/// Values a filter key is offered at most.
pub const BOARD_FILTER_VALUES_MAX: usize = 1000;

/// A filter key. The names stay reserved against custom field names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKey {
    Status,
    Label,
    Assignee,
    Repo,
    Sprint,
    Milestone,
    Type,
    Is,
    No,
    Has,
    Date,
}

impl FilterKey {
    pub const ALL: [Self; 11] = [
        Self::Status,
        Self::Label,
        Self::Assignee,
        Self::Repo,
        Self::Sprint,
        Self::Milestone,
        Self::Type,
        Self::Is,
        Self::No,
        Self::Has,
        Self::Date,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Label => "label",
            Self::Assignee => "assignee",
            Self::Repo => "repo",
            Self::Sprint => "sprint",
            Self::Milestone => "milestone",
            Self::Type => "type",
            Self::Is => "is",
            Self::No => "no",
            Self::Has => "has",
            Self::Date => "date",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str().eq_ignore_ascii_case(s))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// Any of `values`; no key for one this release does not know.
    Key {
        key: Option<FilterKey>,
        values: Vec<String>,
    },
    Text(String),
    /// `14` also matches as text, `#14` does not.
    Number {
        number: u64,
        text: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub negated: bool,
    pub term: Term,
}

/// A parsed filter: every token must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub tokens: Vec<Token>,
}

/// A character of a token and whether quotes held it.
type Word = Vec<(char, bool)>;

/// Each with the bytes it takes. An unclosed quote runs to the end; `\` escapes inside quotes.
fn words(query: &str) -> Vec<(Range<usize>, Word)> {
    let mut out = Vec::new();
    let mut word = Word::new();
    let (mut start, mut quoted) = (0, false);
    let mut chars = query.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => word.extend(chars.next().map(|(_, c)| (c, true))),
            c if c.is_whitespace() && !quoted => {
                out.push((start..at, std::mem::take(&mut word)));
                start = at + c.len_utf8();
            }
            c => word.push((c, quoted)),
        }
    }
    out.push((start..query.len(), word));
    out.retain(|(_, w)| !w.is_empty());
    out
}

/// Stands in a filter for a name its reader may not read; it matches nothing.
pub const BOARD_FILTER_HIDDEN: &str = "@hidden";

/// Whether a value of `key` names something not every member of the organization may read.
fn names_private(key: FilterKey, value: &str) -> bool {
    match key {
        FilterKey::Repo | FilterKey::Label | FilterKey::Milestone => true,
        FilterKey::Assignee => value.starts_with('@') && !value.eq_ignore_ascii_case("@me"),
        _ => false,
    }
}

fn quoted(value: &str) -> String {
    let plain = !value
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, ',' | '"' | '\\'));
    match plain {
        true => value.to_string(),
        false => format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

impl Filter {
    /// The values naming repositories, labels, milestones and teams.
    pub fn private_names(&self) -> impl Iterator<Item = (FilterKey, &str)> {
        let keyed = self.tokens.iter().filter_map(|t| match &t.term {
            Term::Key {
                key: Some(key),
                values,
            } => Some(values.iter().map(|v| (*key, v.as_str()))),
            _ => None,
        });
        keyed.flatten().filter(|(k, v)| names_private(*k, v))
    }
}

/// `query` as written, except that parts with a private name `readable` refuses say `@hidden` instead.
pub fn redact_filter(query: &str, readable: impl Fn(FilterKey, &str) -> bool) -> String {
    let mut out = String::new();
    let mut copied = 0;
    for (range, word) in words(query) {
        let Some(Token {
            negated,
            term: Term::Key {
                key: Some(key),
                values,
            },
        }) = token(&word)
        else {
            continue;
        };
        let refused = |v: &String| names_private(key, v) && !readable(key, v);
        if !values.iter().any(refused) {
            continue;
        }
        let mut shown: Vec<String> = Vec::new();
        for value in &values {
            let value = match refused(value) {
                true => BOARD_FILTER_HIDDEN.to_string(),
                false => quoted(value),
            };
            if !shown.contains(&value) {
                shown.push(value);
            }
        }
        out.push_str(&query[copied..range.start]);
        let sign = if negated { "-" } else { "" };
        out.push_str(&format!("{sign}{}:{}", key.as_str(), shown.join(",")));
        copied = range.end;
    }
    out.push_str(&query[copied..]);
    out
}

fn string(word: &[(char, bool)]) -> String {
    word.iter().map(|(c, _)| c).collect()
}

fn token(mut word: &[(char, bool)]) -> Option<Token> {
    let mut negated = false;
    if let [('-', false), rest @ ..] = word
        && !rest.is_empty()
    {
        (negated, word) = (true, rest);
    }
    let mut parts = word.splitn(2, |c| *c == (':', false));
    if let (Some(name), Some(rest)) = (parts.next(), parts.next())
        && !name.is_empty()
        && name
            .iter()
            .all(|(c, q)| !q && (c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
    {
        let mut seen = HashSet::new();
        let values: Vec<String> = rest
            .split(|c| *c == (',', false))
            .filter(|v| !v.is_empty())
            .map(string)
            .filter(|v| seen.insert(v.to_lowercase()))
            .collect();
        // A key still waiting for its value narrows nothing.
        return (!values.is_empty()).then(|| Token {
            negated,
            term: Term::Key {
                key: FilterKey::parse(&string(name)),
                values,
            },
        });
    }
    let text = string(word);
    let digits = text.strip_prefix('#').unwrap_or(&text);
    let plain = word.iter().all(|(_, q)| !q) && digits.bytes().all(|b| b.is_ascii_digit());
    let term = match digits.parse::<u64>() {
        Ok(number) if plain => Term::Number {
            number,
            text: (!text.starts_with('#')).then_some(text),
        },
        _ => Term::Text(text),
    };
    Some(Token { negated, term })
}

impl Filter {
    /// `InvalidRequest` only past the length limits; anything else parses.
    pub fn parse(query: &str) -> Result<Self> {
        let long = || PynError::InvalidRequest("the filter is too long".into());
        if query.len() > BOARD_FILTER_MAX || query.contains('\0') {
            return Err(long());
        }
        let words = words(query);
        if words.len() > BOARD_FILTER_TOKENS_MAX {
            return Err(long());
        }
        let tokens: Vec<Token> = words.iter().filter_map(|(_, w)| token(w)).collect();
        let listed = tokens.iter().map(|t| match &t.term {
            Term::Key { values, .. } => values.len(),
            _ => 0,
        });
        if listed.sum::<usize>() > BOARD_FILTER_LIST_MAX {
            return Err(long());
        }
        Ok(Self { tokens })
    }
}

/// One thing an item can be. Names are lowercase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Test {
    Status(u64),
    HasStatus,
    /// The name of the status a completed sprint recorded.
    RecordedStatus(String),
    Repo(RepoId),
    Label(String),
    HasLabel,
    Assignee(String),
    /// A team's slug; only where the caller sees team assignees.
    Team(String),
    HasAssignee,
    Milestone(String),
    HasMilestone,
    Type(String),
    State(IssueState),
    /// The number of a planned or running sprint.
    Sprint(u64),
    /// The id of a completed sprint that held it.
    HeldSprint(u64),
    HasSprint,
    Text(String),
    Number(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Atom {
    pub inverted: bool,
    pub test: Test,
}

impl From<Test> for Atom {
    fn from(test: Test) -> Self {
        Self {
            inverted: false,
            test,
        }
    }
}

/// Holds when any atom does, or when none does if negated. No atom: nothing matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub negated: bool,
    pub any: Vec<Atom>,
}

/// What names in a filter stand for, as far as the caller may know them.
#[derive(Debug, Clone, Copy)]
pub struct Names<'a> {
    pub org: &'a str,
    pub me: &'a UserId,
    pub statuses: &'a [BoardStatus],
    pub repos: &'a [(RepoId, String)],
    pub sprints: &'a [Sprint],
    /// The items are a completed sprint's, which `status:` takes by the names it recorded.
    pub recorded: bool,
}

impl Names<'_> {
    fn atoms(&self, key: FilterKey, value: &str) -> Vec<Atom> {
        let lower = value.to_lowercase();
        let one = |test: Test| vec![Atom::from(test)];
        match key {
            FilterKey::Status if self.recorded => one(Test::RecordedStatus(lower)),
            FilterKey::Status => self
                .statuses
                .iter()
                .filter(|s| s.name.to_lowercase() == lower)
                .map(|s| Test::Status(s.id).into())
                .collect(),
            FilterKey::Label => one(Test::Label(lower)),
            FilterKey::Milestone => one(Test::Milestone(lower)),
            FilterKey::Type => one(Test::Type(lower)),
            FilterKey::Assignee => match lower.strip_prefix('@') {
                Some("me") => one(Test::Assignee(self.me.as_str().to_lowercase())),
                Some(team) => match team.split_once('/') {
                    Some((org, slug)) if org.eq_ignore_ascii_case(self.org) => {
                        one(Test::Team(slug.to_string()))
                    }
                    _ => Vec::new(),
                },
                None => one(Test::Assignee(lower)),
            },
            FilterKey::Repo => {
                let name = match lower.split_once('/') {
                    Some((org, name)) if org.eq_ignore_ascii_case(self.org) => name,
                    _ => &lower,
                };
                self.repos
                    .iter()
                    .filter(|(_, n)| n.to_lowercase() == name)
                    .map(|(id, _)| Test::Repo(id.clone()).into())
                    .collect()
            }
            FilterKey::Sprint => picked(self.sprints, &lower)
                .into_iter()
                .map(|s| match s.completed_at {
                    Some(_) => Test::HeldSprint(s.id).into(),
                    None => Test::Sprint(s.number).into(),
                })
                .collect(),
            FilterKey::Is => match lower.as_str() {
                "open" => one(Test::State(IssueState::Open)),
                "closed" => one(Test::State(IssueState::Closed)),
                _ => Vec::new(),
            },
            FilterKey::No | FilterKey::Has => {
                let test = match lower.as_str() {
                    "status" => Test::HasStatus,
                    "label" => Test::HasLabel,
                    "assignee" => Test::HasAssignee,
                    "sprint" => Test::HasSprint,
                    "milestone" => Test::HasMilestone,
                    _ => return Vec::new(),
                };
                vec![Atom {
                    inverted: key == FilterKey::No,
                    test,
                }]
            }
            FilterKey::Date => Vec::new(),
        }
    }

    /// The completed sprint the filter lists: every `sprint:` part that names one sprint alone names it.
    pub fn completed_sprint(&self, filter: &Filter) -> Option<u64> {
        let mut found = None;
        for token in filter.tokens.iter().filter(|t| !t.negated) {
            let Term::Key {
                key: Some(FilterKey::Sprint),
                values,
            } = &token.term
            else {
                continue;
            };
            let named = values
                .iter()
                .flat_map(|v| picked(self.sprints, &v.to_lowercase()));
            let ids: HashSet<u64> = named.clone().map(|s| s.id).collect();
            let Some(sprint) = named.clone().next().filter(|_| ids.len() == 1) else {
                continue;
            };
            if sprint.completed_at.is_none() || found.is_some_and(|id| id != sprint.id) {
                return None;
            }
            found = Some(sprint.id);
        }
        found
    }

    pub fn clauses(&self, filter: &Filter) -> Vec<Clause> {
        filter
            .tokens
            .iter()
            .map(|token| Clause {
                negated: token.negated,
                any: match &token.term {
                    Term::Text(text) => vec![Test::Text(text.to_lowercase()).into()],
                    Term::Number { number, text } => std::iter::once(Test::Number(*number))
                        .chain(text.clone().map(Test::Text))
                        .map(Atom::from)
                        .collect(),
                    Term::Key { key, values } => values
                        .iter()
                        .flat_map(|v| key.map_or_else(Vec::new, |k| self.atoms(k, v)))
                        .collect(),
                },
            })
            .collect()
    }
}

/// The sprints a lowercase `sprint:` value names: a keyword, a number or a title. `current` and `open` are keywords as
/// for the CLI; bare `next` and `previous` only while no sprint is titled so.
fn picked<'a>(sprints: &'a [Sprint], value: &str) -> Vec<&'a Sprint> {
    let titled = || {
        let named = sprints.iter().filter(|s| s.title.to_lowercase() == value);
        named.collect::<Vec<_>>()
    };
    let running = sprints.iter().find(|s| s.is_running());
    let next = || {
        sprints
            .iter()
            .filter(|s| s.started_at.is_none() && s.completed_at.is_none())
            .filter(|s| running.is_none_or(|r| s.starts_on > r.starts_on))
            .min_by_key(|s| s.starts_on)
    };
    let previous = || {
        let completed = sprints.iter().filter(|s| s.completed_at.is_some());
        completed.max_by_key(|s| (s.completed_at, s.number))
    };
    match value {
        "@current" | "current" => running.into_iter().collect(),
        "@open" | "open" => sprints
            .iter()
            .filter(|s| s.completed_at.is_none())
            .collect(),
        "@next" => next().into_iter().collect(),
        "@previous" => previous().into_iter().collect(),
        "next" | "previous" if titled().is_empty() => match value {
            "next" => next().into_iter().collect(),
            _ => previous().into_iter().collect(),
        },
        _ => match value.parse::<u64>() {
            Ok(n) => sprints.iter().filter(|s| s.number == n).collect(),
            Err(_) => titled(),
        },
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortKey {
    /// The board's own order.
    #[default]
    Manual,
    Number,
    Title,
    Status,
    Type,
    Repo,
    Sprint,
    Milestone,
    Assignee,
    Created,
    Updated,
}

impl SortKey {
    pub const ALL: [Self; 11] = [
        Self::Manual,
        Self::Number,
        Self::Title,
        Self::Status,
        Self::Type,
        Self::Repo,
        Self::Sprint,
        Self::Milestone,
        Self::Assignee,
        Self::Created,
        Self::Updated,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Number => "number",
            Self::Title => "title",
            Self::Status => "status",
            Self::Type => "type",
            Self::Repo => "repo",
            Self::Sprint => "sprint",
            Self::Milestone => "milestone",
            Self::Assignee => "assignee",
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}

/// Items without the sorted value come last either way; ties go by manual order, repository and number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Sort {
    /// A key, with `-` in front for descending.
    pub fn parse(s: &str) -> Result<Self> {
        let (name, descending) = match s.strip_prefix('-') {
            Some(name) => (name, true),
            None => (s, false),
        };
        let key = SortKey::ALL.into_iter().find(|k| k.as_str() == name);
        let key = key.ok_or_else(|| PynError::InvalidRequest(format!("unknown sort {s:?}")))?;
        Ok(Self { key, descending })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKey {
    Status,
    Assignee,
    Label,
    Repo,
    Sprint,
    Milestone,
    Type,
}

impl GroupKey {
    pub const ALL: [Self; 7] = [
        Self::Status,
        Self::Assignee,
        Self::Label,
        Self::Repo,
        Self::Sprint,
        Self::Milestone,
        Self::Type,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Assignee => "assignee",
            Self::Label => "label",
            Self::Repo => "repo",
            Self::Sprint => "sprint",
            Self::Milestone => "milestone",
            Self::Type => "type",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        let found = Self::ALL.into_iter().find(|k| k.as_str() == s);
        found.ok_or_else(|| PynError::InvalidRequest(format!("unknown group {s:?}")))
    }
}

/// How many items of a group; a team's value is `@slug`, no value is none.
pub type GroupCount = (Option<String>, u64);

/// Puts none first, statuses in board order, sprints by number, the rest by name.
pub fn order_groups(key: GroupKey, statuses: &[BoardStatus], groups: &mut [GroupCount]) {
    groups.sort_by_cached_key(|(value, _)| {
        let value = value.as_deref()?;
        let at = match key {
            // A name a completed sprint recorded and no status has now goes last.
            GroupKey::Status => {
                let at = statuses.iter().position(|s| s.name == value);
                Some(at.unwrap_or(usize::MAX))
            }
            GroupKey::Sprint => value.parse().ok(),
            _ => None,
        };
        Some((at, value.to_lowercase()))
    });
}

/// What a store takes to list, count and group a board's items.
#[derive(Debug, Clone, Default)]
pub struct ItemQuery {
    pub status: BoardItemFilter,
    pub sprint: SprintScope,
    pub clauses: Vec<Clause>,
    pub sort: Sort,
    /// The repositories where the caller sees team assignees.
    pub teams: Vec<RepoId>,
}

/// An item a move is placed behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRef {
    pub repo: RepoId,
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SortValue {
    Number(i64),
    Text(String),
}

/// Where an item stands in a sorted list: its sort value, then the ties. A cursor is one, sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemPlace {
    pub value: Option<SortValue>,
    pub rank: i64,
    pub repo: String,
    pub number: u64,
}

/// A cursor opens only for the board and order it was made for.
fn cursor_aad(board: u64, sort: Sort) -> Vec<u8> {
    let (key, descending) = (sort.key.as_str(), sort.descending);
    format!("pyn-board-cursor-v1 {board} {key} {descending}").into_bytes()
}

impl ItemPlace {
    /// Encrypted under the board's `key`: the rank counts items the reader may not see.
    pub fn seal(&self, key: &[u8; 32], board: u64, sort: Sort) -> Result<String> {
        let plain = serde_json::to_vec(self).map_err(|e| PynError::Storage(e.to_string()))?;
        let key = SecretKey::from_hex(&hex::encode(key))?;
        let sealed = key.seal_bytes(&plain, &cursor_aad(board, sort))?;
        Ok(URL_SAFE_NO_PAD.encode(sealed))
    }

    pub fn open(cursor: &str, key: &[u8; 32], board: u64, sort: Sort) -> Result<Self> {
        let bad = || bad_cursor(cursor);
        let sealed = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| bad())?;
        let key = SecretKey::from_hex(&hex::encode(key))?;
        let plain = key.open_bytes(&sealed, &cursor_aad(board, sort));
        serde_json::from_slice(&plain.map_err(|_| bad())?).map_err(|_| bad())
    }
}

pub fn bad_cursor(cursor: &str) -> PynError {
    PynError::InvalidRequest(format!("{cursor:?} is not a cursor of this list"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(negated: bool, key: Option<FilterKey>, values: &[&str]) -> Token {
        let values = values.iter().map(|v| v.to_string()).collect();
        Token {
            negated,
            term: Term::Key { key, values },
        }
    }

    fn text(negated: bool, text: &str) -> Token {
        Token {
            negated,
            term: Term::Text(text.into()),
        }
    }

    #[test]
    fn a_filter_is_keys_negations_quotes_commas_and_text() {
        let found = Filter::parse(
            r#"-status:"In Progress" Label:bug,"a, \"b\"" fix "no:key" owner:x - -login status:"#,
        )
        .unwrap();
        assert_eq!(
            found.tokens,
            [
                key(true, Some(FilterKey::Status), &["In Progress"]),
                key(false, Some(FilterKey::Label), &["bug", "a, \"b\""]),
                text(false, "fix"),
                text(false, "no:key"),
                key(false, None, &["x"]),
                text(false, "-"),
                text(true, "login"),
            ]
        );
    }

    #[test]
    fn a_redacted_filter_keeps_all_but_the_refused_names() {
        let filter = r#"-repo:secret,game  label:"in the dark",bug assignee:@me,@acme/art sprint:@current "repo:x""#;
        let shown = redact_filter(filter, |_, v| matches!(v, "game" | "bug"));
        assert_eq!(
            shown,
            r#"-repo:@hidden,game  label:@hidden,bug assignee:@me,@hidden sprint:@current "repo:x""#
        );
        assert_eq!(redact_filter(filter, |_, _| true), filter);
    }

    #[test]
    fn sprint_keywords_move_with_the_sprints_and_give_way_to_a_title() {
        let sprint = |number: u32, title: &str, started: bool, completed: bool| {
            let at = chrono::DateTime::from_timestamp(number.into(), 0);
            let day = chrono::NaiveDate::from_ymd_opt(2027, 1, number).unwrap();
            Sprint {
                id: number.into(),
                number: number.into(),
                title: title.into(),
                starts_on: day,
                ends_on: day,
                started_at: at.filter(|_| started),
                completed_at: at.filter(|_| completed),
                created_at: at.unwrap(),
                updated_at: at.unwrap(),
            }
        };
        let mut sprints = vec![
            sprint(1, "a", true, true),
            sprint(2, "b", true, true),
            sprint(3, "c", true, false),
            sprint(4, "d", false, false),
            sprint(5, "e", false, false),
        ];
        let of = |sprints: &[Sprint], value| {
            let found = picked(sprints, value).into_iter().map(|s| s.number);
            found.collect::<Vec<_>>()
        };
        for (value, numbers) in [
            ("@current", vec![3]),
            ("current", vec![3]),
            ("@next", vec![4]),
            ("next", vec![4]),
            ("@previous", vec![2]),
            ("previous", vec![2]),
            ("open", vec![3, 4, 5]),
            ("e", vec![5]),
            ("1", vec![1]),
        ] {
            assert_eq!(of(&sprints, value), numbers, "{value}");
        }
        sprints[4].title = "Next".into();
        assert_eq!(of(&sprints, "next"), [5]);
        assert_eq!(of(&sprints, "@next"), [4]);
    }

    #[test]
    fn a_number_is_also_text_unless_marked() {
        let found = Filter::parse(r#"14 -#15 "16""#).unwrap();
        let number = |n, t: Option<&str>| Term::Number {
            number: n,
            text: t.map(Into::into),
        };
        let terms: Vec<_> = found.tokens.iter().map(|t| t.term.clone()).collect();
        assert_eq!(
            terms,
            [
                number(14, Some("14")),
                number(15, None),
                Term::Text("16".into())
            ]
        );
        assert!(Filter::parse(&"a ".repeat(BOARD_FILTER_TOKENS_MAX + 1)).is_err());
        assert!(Filter::parse(&"a".repeat(BOARD_FILTER_MAX + 1)).is_err());
    }

    #[test]
    fn values_are_taken_once_and_only_so_many() {
        let found = Filter::parse("label:a,A,b,a").unwrap();
        assert_eq!(
            found.tokens,
            [key(false, Some(FilterKey::Label), &["a", "b"])]
        );
        let listed = |n: usize| {
            let values: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            Filter::parse(&format!("label:{}", values.join(",")))
        };
        assert!(listed(BOARD_FILTER_LIST_MAX).is_ok());
        assert!(listed(BOARD_FILTER_LIST_MAX + 1).is_err());
    }

    #[test]
    fn a_cursor_hides_its_place_and_keeps_to_its_list() {
        let place = ItemPlace {
            value: Some(SortValue::Text("zebra".into())),
            rank: 41,
            repo: "game".into(),
            number: 7,
        };
        let sort = Sort::parse("title").unwrap();
        let cursor = place.seal(&[1; 32], 3, sort).unwrap();
        assert!(!cursor.contains("zebra") && !cursor.contains("game"));
        assert_eq!(ItemPlace::open(&cursor, &[1; 32], 3, sort).unwrap(), place);
        let other = Sort::parse("-title").unwrap();
        for (cursor, key, board, sort) in [
            (cursor.as_str(), [2; 32], 3, sort),
            (&cursor, [1; 32], 4, sort),
            (&cursor, [1; 32], 3, other),
            ("7/game", [1; 32], 3, sort),
        ] {
            assert!(ItemPlace::open(cursor, &key, board, sort).is_err());
        }
    }
}
