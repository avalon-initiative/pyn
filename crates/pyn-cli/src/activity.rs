//! `pyn activity`: recent events across the repositories the signed-in account takes part in or watches.

use anyhow::Result;
use clap::ValueEnum;
use pyn_proto as api;

use crate::address;
use crate::client::Api;
use crate::commit_format;
use crate::json_out;
use crate::table;
use crate::time;

#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    /// File versions checked in, pushed, deleted or restored.
    Push,
    /// Branches created, deleted, renamed or merged.
    Branch,
    /// Tags created or deleted.
    Tag,
    /// Locks taken, released or forced.
    Lock,
    /// Members and roles changed (shown where you may view the audit log or manage members).
    Access,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Branch => "branch",
            Self::Tag => "tag",
            Self::Lock => "lock",
            Self::Access => "access",
        }
    }
}

pub struct Filter {
    pub owner: Option<String>,
    pub repo: Option<String>,
    pub kind: Option<Kind>,
    pub before: Option<i64>,
    pub limit: usize,
}

pub fn activity(api: &Api, filter: Filter) -> Result<()> {
    let mut query: Vec<(&str, String)> = vec![("limit", filter.limit.to_string())];
    match &filter.repo {
        Some(repo) => {
            let (owner, name) = address::split_repo(repo)?;
            query.push(("owner", owner.to_string()));
            query.push(("name", name.to_string()));
        }
        None => query.extend(filter.owner.map(|o| ("owner", o))),
    }
    query.extend(filter.kind.map(|k| ("kind", k.as_str().to_string())));
    query.extend(filter.before.map(|b| ("before", b.to_string())));
    let page: api::RecentActivityPage =
        api.send(api.get("/v1/me/activity").query(&query))?.json()?;
    if json_out::on() {
        json_out::print(serde_json::json!({
            "entries": page.entries,
            "next_before": page.next_before,
        }));
        return Ok(());
    }
    let rows: Vec<Vec<String>> = page
        .entries
        .iter()
        .map(|e| {
            vec![
                e.id.to_string(),
                time::local(e.at),
                format!("{}/{}", e.owner, e.name),
                commit_format::actor_as(
                    e.actor.as_deref().unwrap_or(crate::lock_view::UNNAMED),
                    e.actor_current.as_deref(),
                    e.acting_admin.as_deref(),
                ),
                e.action.clone(),
                e.path.clone().unwrap_or_else(|| "-".into()),
                commit_format::detail_with_times(&e.detail, &e.times),
            ]
        })
        .collect();
    table::show(
        &[
            "ID",
            "WHEN",
            "REPOSITORY",
            "ACTOR",
            "ACTION",
            "PATH",
            "DETAIL",
        ],
        &rows,
        "no recent activity",
    );
    if let Some(next) = page.next_before {
        eprintln!("more: --before {next}");
    }
    Ok(())
}
