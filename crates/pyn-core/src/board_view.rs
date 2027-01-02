//! Saved views of a board, shared by everyone who reads it (docs/concepts/boards.md).

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::board_query::{BOARD_FILTER_HIDDEN, Filter, GroupKey, Sort};
use crate::types::AccountId;
use crate::{PynError, Result};

/// Views a board keeps at most.
pub const BOARD_VIEWS_MAX: usize = 50;
/// Characters in a view name.
pub const BOARD_VIEW_NAME_MAX: usize = 64;
/// The fields a view may hide or order.
pub const BOARD_VIEW_FIELDS: [&str; 11] = [
    "number",
    "title",
    "status",
    "type",
    "assignee",
    "label",
    "repo",
    "sprint",
    "milestone",
    "created",
    "updated",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewLayout {
    #[default]
    Table,
    Board,
    Roadmap,
}

impl ViewLayout {
    pub const ALL: [Self; 3] = [Self::Table, Self::Board, Self::Roadmap];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Board => "board",
            Self::Roadmap => "roadmap",
        }
    }
}

impl std::str::FromStr for ViewLayout {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, ()> {
        Self::ALL.into_iter().find(|l| l.as_str() == s).ok_or(())
    }
}

/// What a view shows; texts are as the items list takes them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewSettings {
    pub layout: ViewLayout,
    /// As written, rolling keywords included.
    pub filter: String,
    /// None is the board's own order.
    pub sort: Option<String>,
    pub group: Option<String>,
    pub slice: Option<String>,
    pub hidden_fields: Vec<String>,
    /// Fields it does not name follow the named ones.
    pub column_order: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedView {
    /// Never given twice.
    pub id: u64,
    pub name: String,
    pub settings: ViewSettings,
    /// Goes up with every change; a save names the one it was read at.
    pub version: u64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What is `None` stays as it is; `Some(None)` clears.
#[derive(Debug, Clone, Default)]
pub struct ViewEdit {
    pub name: Option<String>,
    pub layout: Option<ViewLayout>,
    pub filter: Option<String>,
    pub sort: Option<Option<String>>,
    pub group: Option<Option<String>>,
    pub slice: Option<Option<String>>,
    pub hidden_fields: Option<Vec<String>>,
    pub column_order: Option<Vec<String>>,
    /// Takes a new version even when nothing differs from what is held.
    pub counts_unchanged: bool,
}

impl ViewEdit {
    pub fn applied(self, held: &ViewSettings) -> ViewSettings {
        ViewSettings {
            layout: self.layout.unwrap_or(held.layout),
            filter: self.filter.unwrap_or_else(|| held.filter.clone()),
            sort: self.sort.unwrap_or_else(|| held.sort.clone()),
            group: self.group.unwrap_or_else(|| held.group.clone()),
            slice: self.slice.unwrap_or_else(|| held.slice.clone()),
            hidden_fields: self
                .hidden_fields
                .unwrap_or_else(|| held.hidden_fields.clone()),
            column_order: self
                .column_order
                .unwrap_or_else(|| held.column_order.clone()),
        }
    }

    /// Checks what is set; the name comes back trimmed.
    pub fn validated(mut self) -> Result<Self> {
        let invalid = |why: String| PynError::InvalidRequest(why);
        if let Some(name) = self.name.take() {
            self.name = Some(validate_view_name(&name)?);
        }
        if let Some(filter) = &self.filter {
            let parsed = Filter::parse(filter)?;
            let hidden = |v: &str| v.eq_ignore_ascii_case(BOARD_FILTER_HIDDEN);
            if parsed.private_names().any(|(_, v)| hidden(v)) {
                let why = "the filter still holds a name hidden from you: replace or remove it";
                return Err(invalid(why.into()));
            }
        }
        if let Some(Some(sort)) = &self.sort {
            Sort::parse(sort)?;
        }
        for group in [&self.group, &self.slice].into_iter().flatten().flatten() {
            GroupKey::parse(group)?;
        }
        for fields in [&self.hidden_fields, &self.column_order]
            .into_iter()
            .flatten()
        {
            let mut seen = std::collections::BTreeSet::new();
            let known = |f: &String| BOARD_VIEW_FIELDS.contains(&f.as_str());
            if fields.len() > BOARD_VIEW_FIELDS.len()
                || !fields.iter().all(|f| known(f) && seen.insert(f))
            {
                let why = format!("fields are some of {}, once", BOARD_VIEW_FIELDS.join(", "));
                return Err(invalid(why));
            }
        }
        Ok(self)
    }
}

/// A view name is one line of 1 to `BOARD_VIEW_NAME_MAX` characters.
pub fn validate_view_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > BOARD_VIEW_NAME_MAX
        || name.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "a view name is 1 to {BOARD_VIEW_NAME_MAX} characters on one line"
        )));
    }
    Ok(name.to_string())
}

/// `InvalidRequest` unless `order` names each of `held` exactly once.
pub fn check_view_order(held: &[u64], order: &[u64]) -> Result<()> {
    let mut named = order.to_vec();
    let mut held = held.to_vec();
    named.sort_unstable();
    held.sort_unstable();
    match named == held {
        true => Ok(()),
        false => Err(PynError::InvalidRequest(
            "name each view of the board exactly once".into(),
        )),
    }
}

/// Storage for saved views. Every write is an atomic check-and-write; `BoardNotFound` without the board.
#[async_trait]
pub trait ViewStore: Send + Sync {
    /// In their order.
    async fn views(&self, org: &AccountId, number: u64) -> Result<Vec<SavedView>>;

    /// Adds a view last, at version 1. `InvalidRequest` past `BOARD_VIEWS_MAX`.
    async fn create_view(
        &self,
        org: &AccountId,
        number: u64,
        name: &str,
        settings: ViewSettings,
        now: DateTime<Utc>,
    ) -> Result<SavedView>;

    /// The view before and after; `BoardViewNotFound`, or `BoardViewStale` unless it is at `version`. An edit that
    /// changes nothing keeps the version, unless `counts_unchanged`.
    async fn edit_view(
        &self,
        org: &AccountId,
        number: u64,
        view: u64,
        version: u64,
        edit: ViewEdit,
        now: DateTime<Utc>,
    ) -> Result<(SavedView, SavedView)>;

    /// The view as it was; `BoardViewNotFound`.
    async fn delete_view(&self, org: &AccountId, number: u64, view: u64) -> Result<SavedView>;

    /// `InvalidRequest` unless `order` names each view once. True when the order changed; versions stay.
    async fn reorder_views(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
    ) -> Result<(bool, Vec<SavedView>)>;
}
