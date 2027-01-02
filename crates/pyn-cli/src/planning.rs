//! `pyn sprint` and `pyn board` on a pyn server (docs/concepts/boards.md).

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use clap::{Args, Subcommand};
use pyn_proto as api;
use serde::Serialize;
use serde_json::{Value, json};

use crate::agents::Coded;
use crate::backend::Backend;
use crate::client::{Api, HttpError};
use crate::issue::{confirm_delete, state_name};
use crate::paging::Pager;
use crate::route::route;
use crate::transport::{Call, Method, Reply};
use crate::{json_out, sanitize, table};

/// The largest page of the list routes.
const PAGE: usize = 100;

#[derive(Args)]
pub struct SprintArgs {
    /// Only this organization's boards; a change defaults to the owner of the repository you are in.
    #[arg(long, global = true, value_name = "NAME")]
    org: Option<String>,
    /// Only this board, by number or title.
    #[arg(long, global = true)]
    board: Option<String>,
    /// `current` (the running one), `open` (planned or running), a sprint's number or its name.
    #[arg(long, global = true)]
    sprint: Option<String>,
    #[command(subcommand)]
    command: SprintCommand,
}

#[derive(Subcommand)]
pub enum SprintCommand {
    /// List sprints.
    List,
    /// Show a sprint's issues by status; the running one unless `--sprint` names another.
    #[command(visible_alias = "show")]
    View {
        /// Only issues assigned to this account; `@me` for yours.
        #[arg(short, long)]
        assignee: Option<String>,
    },
    /// Plan a sprint on a board.
    Create {
        title: String,
        /// The first planned day, as `YYYY-MM-DD`.
        #[arg(long, value_name = "DATE")]
        starts: NaiveDate,
        /// The last planned day, as `YYYY-MM-DD`.
        #[arg(long, value_name = "DATE")]
        ends: NaiveDate,
    },
    /// Start a planned sprint.
    Start,
    /// Complete the running sprint, or the one `--sprint` names.
    Complete {
        /// Where its open issues go: `backlog`, or another sprint's number or name.
        #[arg(
            long,
            value_name = "SPRINT",
            required_unless_present = "new_sprint",
            conflicts_with = "new_sprint"
        )]
        move_to: Option<String>,
        /// Plan a sprint with this title and move the open issues into it.
        #[arg(long, value_name = "TITLE", requires_all = ["starts", "ends"])]
        new_sprint: Option<String>,
        /// The new sprint's first planned day, as `YYYY-MM-DD`.
        #[arg(
            long,
            value_name = "DATE",
            requires = "new_sprint",
            conflicts_with = "move_to"
        )]
        starts: Option<NaiveDate>,
        /// The new sprint's last planned day, as `YYYY-MM-DD`.
        #[arg(
            long,
            value_name = "DATE",
            requires = "new_sprint",
            conflicts_with = "move_to"
        )]
        ends: Option<NaiveDate>,
    },
    /// Delete the sprint `--sprint` names; its issues stay on the board.
    Delete {
        /// Where its open issues go, needed unless it is completed: `backlog`, or another sprint's number or name.
        #[arg(long, value_name = "SPRINT")]
        move_to: Option<String>,
        /// Do not ask first.
        #[arg(long)]
        yes: bool,
    },
    /// Put an issue of the repository into a sprint, the running one unless `--sprint` names another.
    Add {
        #[arg(value_parser = number)]
        number: u64,
    },
    /// Take an issue of the repository out of its sprint.
    Remove {
        #[arg(value_parser = number)]
        number: u64,
    },
}

#[derive(Args)]
pub struct BoardArgs {
    /// Only this organization's boards.
    #[arg(long, global = true, value_name = "NAME")]
    org: Option<String>,
    /// Only this board, by number or title.
    #[arg(long, global = true)]
    board: Option<String>,
    #[command(subcommand)]
    command: BoardCommand,
}

#[derive(Subcommand)]
pub enum BoardCommand {
    /// List boards.
    List,
    /// Show the issues on boards by status.
    #[command(visible_alias = "show")]
    View,
    /// Move an issue of the repository to a status, putting it on the board if it is not there.
    Move {
        #[arg(value_parser = number)]
        number: u64,
        /// The status's name, or `none`.
        status: String,
    },
}

/// An issue number, with or without its `#`.
fn number(s: &str) -> Result<u64, String> {
    s.strip_prefix('#')
        .unwrap_or(s)
        .parse()
        .map_err(|_| format!("{s:?} is not an issue number"))
}

/// What narrows a request.
#[derive(Clone, Default)]
struct Narrow {
    org: Option<String>,
    repo: Option<String>,
    board: Option<String>,
    sprint: Option<String>,
}

impl Narrow {
    fn query(&self, mut call: Call) -> Call {
        for (key, value) in [
            ("org", &self.org),
            ("repo", &self.repo),
            ("board", &self.board),
            ("sprint", &self.sprint),
        ] {
            if let Some(value) = value {
                call = call.query(&[(key, value)]);
            }
        }
        call
    }

    /// Whether the caller said which boards or repository they mean.
    fn narrowed(&self) -> bool {
        self.org.is_some() || self.repo.is_some() || self.board.is_some()
    }
}

/// Sends a request; a server without these routes answers a bare 404.
fn send(api: &Api, call: Call) -> Result<Reply> {
    api.send(call).map_err(|e| match e.downcast_ref::<HttpError>() {
        Some(h) if h.status == 404 => Coded {
            code: "boards_unsupported",
            message: "this server does not have these boards and sprints commands (it is older than the release that added them); upgrade it"
                .into(),
        }
        .into(),
        _ => e,
    })
}

/// Every board `narrow` takes, with its sprints only when `sprints`.
fn boards(api: &Api, narrow: &Narrow, sprints: bool) -> Result<Vec<api::MyBoard>> {
    let mut all = Vec::new();
    let mut pager = Pager::new("board");
    loop {
        let mut call = narrow
            .query(api.get("/v1/me/boards"))
            .query(&[("limit", PAGE)])
            .query(&[("sprints", sprints)]);
        if let Some(after) = pager.cursor() {
            call = call.query(&[("after", after)]);
        }
        let page: api::MyBoardList = send(api, call)?.json()?;
        let more = pager.advance(page.boards.len(), page.next_after)?;
        all.extend(page.boards);
        if !more {
            return Ok(all);
        }
    }
}

/// Up to `max` issues of the sprints asked for, and whether more follow.
fn items(
    api: &Api,
    narrow: &Narrow,
    assignee: Option<&str>,
    state: Option<&str>,
    max: usize,
) -> Result<(Vec<api::MySprintItem>, bool)> {
    let mut all = Vec::new();
    let mut pager = Pager::new("sprint issue");
    loop {
        let size = (max - all.len()).min(PAGE);
        let mut call = narrow
            .query(api.get("/v1/me/sprint-items"))
            .query(&[("limit", size)]);
        for (key, value) in [("assignee", assignee), ("state", state)] {
            if let Some(value) = value {
                call = call.query(&[(key, value)]);
            }
        }
        if let Some(after) = pager.cursor() {
            call = call.query(&[("after", after)]);
        }
        let page: api::MySprintItemPage = send(api, call)?.json()?;
        let more = pager.advance(page.items.len(), page.next_after)?;
        all.extend(page.items);
        if !more || all.len() >= max {
            return Ok((all, more));
        }
    }
}

/// `@me` as the caller's account name.
fn account(api: &Api, name: Option<String>) -> Result<Option<String>> {
    match name.as_deref() {
        Some("@me") => {
            let me: api::Account = api.send(api.get("/v1/me"))?.json()?;
            Ok(Some(me.user))
        }
        _ => Ok(name),
    }
}

fn state_word(s: api::SprintState) -> &'static str {
    match s {
        api::SprintState::Planned => "planned",
        api::SprintState::Running => "running",
        api::SprintState::Completed => "completed",
    }
}

/// Where a row is, and the columns that say so when a list spans several places.
struct Places(bool);

impl Places {
    fn of<'a>(found: impl Iterator<Item = (&'a str, u64, &'a str)>) -> Self {
        Self(found.collect::<BTreeSet<_>>().len() > 1)
    }

    /// `row` with `place` before it, when the list spans several.
    fn row<const N: usize>(&self, place: [String; N], row: Vec<String>) -> Vec<String> {
        match self.0 {
            true => place.into_iter().chain(row).collect(),
            false => row,
        }
    }

    fn header<'a>(&self, place: &[&'a str], rest: &[&'a str]) -> Vec<&'a str> {
        let place = if self.0 { place } else { &[] };
        place.iter().chain(rest).copied().collect()
    }
}

/// Says how to narrow a list that spans several boards nobody chose.
fn hint<'a>(narrow: &Narrow, found: impl Iterator<Item = (&'a str, u64)>) {
    let boards = found.collect::<BTreeSet<_>>().len();
    if !narrow.narrowed() && boards > 1 && !json_out::on() {
        eprintln!("listing {boards} boards; --org, --board or --repo narrows them");
    }
}

fn who(issue: &api::IssueSummary) -> String {
    let mut names: Vec<&str> = issue.assignees.iter().map(|a| a.user.as_str()).collect();
    names.extend(issue.team_assignees.iter().map(|t| t.slug.as_str()));
    sanitize::line(&names.join(", "))
}

fn status_name(status: Option<&api::BoardStatus>) -> String {
    status.map_or(String::new(), |s| sanitize::line(&s.name))
}

/// The sprints of `found`, each with its board.
fn sprints(found: &[api::MyBoard]) -> impl Iterator<Item = (&api::MyBoard, &api::Sprint)> {
    found
        .iter()
        .flat_map(|b| b.sprints.iter().map(move |s| (b, s)))
}

#[derive(Serialize)]
struct SprintAt<'a> {
    owner: &'a str,
    board: u64,
    board_title: &'a str,
    sprint: &'a api::Sprint,
}

fn sprint_json(b: &api::MyBoard, sprint: &api::Sprint) -> Value {
    json!(SprintAt {
        owner: &b.owner,
        board: b.board.number,
        board_title: &b.board.title,
        sprint,
    })
}

fn sprint_line(b: &api::MyBoard, s: &api::Sprint) -> String {
    format!(
        "{} board {} ({}): sprint {} {:?}, {}",
        b.owner,
        b.board.number,
        sanitize::line(&b.board.title),
        s.number,
        s.title,
        state_word(s.state)
    )
}

fn board_line(b: &api::MyBoard) -> String {
    format!(
        "{} board {} ({})",
        b.owner,
        b.board.number,
        sanitize::line(&b.board.title)
    )
}

/// The only one of `found`; a change never picks between several.
fn only<T>(mut found: Vec<T>, none: String, line: impl Fn(&T) -> String) -> Result<T> {
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => bail!("{none}"),
        _ => {
            let lines: Vec<String> = found.iter().map(|f| format!("  {}", line(f))).collect();
            bail!(
                "more than one matches; name one with --org, --board or --sprint:\n{}",
                lines.join("\n")
            )
        }
    }
}

/// The repository an issue number is in, as its owner and name.
fn repository(api: &Api, narrow: &Narrow) -> Result<(String, String)> {
    let repo = api.repo.as_deref().context(api.no_repo_message())?;
    let (owner, name) = repo
        .split_once('/')
        .with_context(|| format!("{repo:?} is not owner/name"))?;
    if let Some(org) = &narrow.org
        && !org.eq_ignore_ascii_case(owner)
    {
        bail!("--org {org} does not own {repo}");
    }
    Ok((owner.to_string(), name.to_string()))
}

/// The number of the sprint `to` names on the board of `at`, or `backlog`.
fn target(api: &Api, at: &api::MyBoard, to: &str) -> Result<String> {
    if to == "backlog" || to.parse::<u64>().is_ok() {
        return Ok(to.to_string());
    }
    let narrow = Narrow {
        org: Some(at.owner.clone()),
        board: Some(at.board.number.to_string()),
        sprint: Some(to.to_string()),
        repo: None,
    };
    let found = boards(api, &narrow, true)?;
    let (_, sprint) = only(
        sprints(&found).collect(),
        format!("no sprint {to:?} on {}", board_line(at)),
        |(b, s)| sprint_line(b, s),
    )?;
    Ok(sprint.number.to_string())
}

fn sprint_list(api: &Api, narrow: &Narrow) -> Result<()> {
    let found = boards(api, narrow, true)?;
    if json_out::on() {
        let all: Vec<Value> = sprints(&found).map(|(b, s)| sprint_json(b, s)).collect();
        json_out::print(json!({ "sprints": all }));
        return Ok(());
    }
    hint(
        narrow,
        sprints(&found).map(|(b, _)| (b.owner.as_str(), b.board.number)),
    );
    let places = Places::of(sprints(&found).map(|(b, _)| (b.owner.as_str(), b.board.number, "")));
    let rows: Vec<Vec<String>> = sprints(&found)
        .map(|(b, s)| {
            places.row(
                [b.owner.clone(), b.board.number.to_string()],
                vec![
                    s.number.to_string(),
                    state_word(s.state).to_string(),
                    s.starts_on.to_string(),
                    s.ends_on.to_string(),
                    s.issues.open.to_string(),
                    s.issues.closed.to_string(),
                    sanitize::line(&s.title),
                ],
            )
        })
        .collect();
    let header = places.header(
        &["OWNER", "BOARD"],
        &[
            "SPRINT", "STATE", "STARTS", "ENDS", "OPEN", "CLOSED", "TITLE",
        ],
    );
    table::show(&header, &rows, "no sprints");
    Ok(())
}

/// A table of sprint issues, by board and then the board's status order.
fn item_table(found: &[api::MyBoard], mut listed: Vec<api::MySprintItem>) {
    listed.sort_by_key(|i| {
        // A status a completed sprint recorded may be gone; those go last.
        let order = i.status.as_ref().map(|status| {
            let board = found
                .iter()
                .find(|b| b.owner == i.owner && b.board.number == i.board);
            let at = board.and_then(|b| b.board.statuses.iter().position(|s| s.id == status.id));
            at.unwrap_or(usize::MAX)
        });
        (i.owner.clone(), i.board, i.sprint.number, order)
    });
    let places = Places::of(
        listed
            .iter()
            .map(|i| (i.owner.as_str(), i.board, i.name.as_str())),
    );
    let rows: Vec<Vec<String>> = listed
        .iter()
        .map(|i| {
            places.row(
                [i.owner.clone(), i.board.to_string(), i.name.clone()],
                vec![
                    status_name(i.status.as_ref()),
                    format!("#{}", i.issue.number),
                    state_name(i.issue.state).to_string(),
                    who(&i.issue),
                    sanitize::line(&i.issue.title),
                ],
            )
        })
        .collect();
    let header = places.header(
        &["OWNER", "BOARD", "REPO"],
        &["STATUS", "NUMBER", "STATE", "ASSIGNEES", "TITLE"],
    );
    table::show(&header, &rows, "no issues");
}

fn sprint_view(api: &Api, mut narrow: Narrow, assignee: Option<String>) -> Result<()> {
    narrow.sprint.get_or_insert_with(|| "current".into());
    let found = boards(api, &narrow, true)?;
    let assignee = account(api, assignee)?;
    let (listed, _) = items(api, &narrow, assignee.as_deref(), None, usize::MAX)?;
    if json_out::on() {
        let all: Vec<Value> = sprints(&found).map(|(b, s)| sprint_json(b, s)).collect();
        json_out::print(json!({ "sprints": all, "items": listed }));
        return Ok(());
    }
    let shown: Vec<_> = sprints(&found).collect();
    if shown.is_empty() {
        println!("no sprints");
        return Ok(());
    }
    hint(
        &narrow,
        shown
            .iter()
            .map(|(b, _)| (b.owner.as_str(), b.board.number)),
    );
    for (b, s) in &shown {
        println!("{}, {} to {}", sprint_line(b, s), s.starts_on, s.ends_on);
        if let Some(n) = s.issues.hidden.filter(|n| *n > 0) {
            println!("{} you cannot read", table::count(n, "issue", "issues"));
        }
    }
    println!();
    item_table(&found, listed);
    Ok(())
}

/// Prints the sprint a command changed.
fn sprint_done(at: &api::MyBoard, sprint: &api::Sprint, verb: &str) {
    if json_out::on() {
        json_out::print(sprint_json(at, sprint));
    } else {
        println!(
            "{verb} sprint {}: {} on {}",
            sprint.number,
            sanitize::line(&sprint.title),
            board_line(at)
        );
    }
}

fn completed(at: &api::MyBoard, done: &api::CompletedSprint) {
    let Some(made) = &done.created else {
        return sprint_done(at, &done.sprint, "completed");
    };
    if json_out::on() {
        let mut doc = sprint_json(at, &done.sprint);
        if let Some(fields) = doc.as_object_mut() {
            fields.insert("created".into(), json!(made));
        }
        json_out::print(doc);
    } else {
        sprint_done(at, &done.sprint, "completed");
        sprint_done(at, made, "created");
    }
}

fn sprints_route(b: &api::MyBoard) -> crate::route::Route {
    route(
        "/v1/orgs/{}/boards/{}/sprints",
        &[&b.owner, &b.board.number],
    )
}

fn one_sprint_route(b: &api::MyBoard, sprint: u64) -> crate::route::Route {
    sprints_route(b).join(route("/{}", &[&sprint]))
}

/// The one sprint of the boards `narrow` takes that `keep` accepts.
fn pick<'a>(
    found: &'a [api::MyBoard],
    keep: impl Fn(&api::Sprint) -> bool,
    none: &str,
) -> Result<(&'a api::MyBoard, &'a api::Sprint)> {
    only(
        sprints(found).filter(|(_, s)| keep(s)).collect(),
        none.to_string(),
        |(b, s)| sprint_line(b, s),
    )
}

fn sprint_add(api: &Api, mut narrow: Narrow, issue: u64) -> Result<()> {
    let (owner, name) = repository(api, &narrow)?;
    narrow.org = Some(owner);
    narrow.sprint.get_or_insert_with(|| "current".into());
    let found = boards(api, &narrow, true)?;
    let (b, sprint) = pick(
        &found,
        |s| s.state != api::SprintState::Completed,
        "no sprint to add it to; name one with --sprint",
    )?;
    let path = one_sprint_route(b, sprint.number).join(route("/items/{name}/{}", &[&name, &issue]));
    let item: api::BoardItem = send(api, api.request(Method::PUT, &path))?.json()?;
    if json_out::on() {
        json_out::print(json!({ "item": item, "sprint": sprint_json(b, sprint) }));
    } else {
        println!(
            "added #{issue} to sprint {}: {} on {}",
            sprint.number,
            sanitize::line(&sprint.title),
            board_line(b)
        );
    }
    Ok(())
}

fn sprint_remove(api: &Api, mut narrow: Narrow, issue: u64) -> Result<()> {
    let (owner, name) = repository(api, &narrow)?;
    narrow.org = None;
    narrow.repo = Some(format!("{owner}/{name}"));
    // Only planned and running sprints can be left, so completed ones are never paged.
    narrow.sprint.get_or_insert_with(|| "open".into());
    let (listed, _) = items(api, &narrow, None, None, usize::MAX)?;
    let held: Vec<_> = listed
        .into_iter()
        .filter(|i| i.issue.number == issue && i.sprint.state != api::SprintState::Completed)
        .collect();
    let item = only(
        held,
        format!("#{issue} is not in a planned or running sprint"),
        |i| {
            format!(
                "{} board {}: sprint {} {:?}",
                i.owner, i.board, i.sprint.number, i.sprint.title
            )
        },
    )?;
    let path = route(
        "/v1/orgs/{}/boards/{}/sprints/{}/items/{name}/{}",
        &[&item.owner, &item.board, &item.sprint.number, &name, &issue],
    );
    send(api, api.request(Method::DELETE, &path))?;
    if json_out::on() {
        json_out::print(json!({ "removed": item }));
    } else {
        println!(
            "removed #{issue} from sprint {}: {}",
            item.sprint.number,
            sanitize::line(&item.sprint.title)
        );
    }
    Ok(())
}

pub fn sprint_command(backend: &dyn Backend, args: SprintArgs, repo: Option<&str>) -> Result<()> {
    let api = backend.pyn_server("sprint")?;
    let mut narrow = Narrow {
        org: args.org,
        repo: repo.map(str::to_string),
        board: args.board,
        sprint: args.sprint,
    };
    match args.command {
        SprintCommand::List => sprint_list(api, &narrow)?,
        SprintCommand::View { assignee } => sprint_view(api, narrow, assignee)?,
        SprintCommand::Add { number } => sprint_add(api, narrow, number)?,
        SprintCommand::Remove { number } => sprint_remove(api, narrow, number)?,
        change => {
            // A repository given for a change only says whose boards are meant.
            if let Some(repo) = narrow.repo.take() {
                let owner = repo.split('/').next().unwrap_or_default().to_string();
                if narrow
                    .org
                    .as_ref()
                    .is_some_and(|o| !o.eq_ignore_ascii_case(&owner))
                {
                    bail!("--org and --repo name different owners");
                }
                narrow.org = Some(owner);
            } else if narrow.org.is_none() {
                // Board numbers and titles repeat across organizations, so `--board` names no owner.
                let owner = api.repo.as_deref().and_then(|r| r.split_once('/'));
                let Some((owner, _)) = owner else {
                    return Err(no_owner(api, &narrow));
                };
                narrow.org = Some(owner.to_string());
            }
            change_sprint(api, narrow, change)?;
        }
    }
    Ok(())
}

/// Refuses a change that names no owner, listing the boards it could have meant.
fn no_owner(api: &Api, narrow: &Narrow) -> anyhow::Error {
    let found = match boards(api, narrow, false) {
        Ok(found) => found,
        Err(e) => return e,
    };
    let lines: String = found
        .iter()
        .map(|b| format!("\n  {}", board_line(b)))
        .collect();
    anyhow::anyhow!("not in a repository; name the owner with --org or --repo{lines}")
}

fn change_sprint(api: &Api, mut narrow: Narrow, command: SprintCommand) -> Result<()> {
    match command {
        SprintCommand::Create {
            title,
            starts,
            ends,
        } => {
            narrow.sprint = None;
            let b = only(
                boards(api, &narrow, false)?,
                "no board to plan it on".into(),
                board_line,
            )?;
            let req = api::CreateSprint {
                title,
                starts_on: starts,
                ends_on: ends,
            };
            let call = api.request(Method::POST, sprints_route(&b));
            sprint_done(&b, &send(api, call.json(&req))?.json()?, "created");
        }
        SprintCommand::Start => {
            let named = narrow.sprint.is_some();
            let found = boards(api, &narrow, true)?;
            let (b, sprint) = pick(
                &found,
                |s| named || s.state == api::SprintState::Planned,
                "no planned sprint to start",
            )?;
            let path = one_sprint_route(b, sprint.number).join("/start");
            let call = api.request(Method::POST, &path);
            sprint_done(b, &send(api, call)?.json()?, "started");
        }
        SprintCommand::Complete {
            move_to,
            new_sprint,
            starts,
            ends,
        } => {
            narrow.sprint.get_or_insert_with(|| "current".into());
            let found = boards(api, &narrow, true)?;
            let (b, sprint) = pick(&found, |_| true, "no running sprint to complete")?;
            let path = one_sprint_route(b, sprint.number).join("/complete");
            let call = api.request(Method::POST, &path);
            let call = match (move_to, new_sprint, starts, ends) {
                (_, Some(title), Some(starts), Some(ends)) => call
                    .query(&[("move_to", "new")])
                    .query(&[("title", title)])
                    .query(&[("starts_on", starts), ("ends_on", ends)]),
                (Some(to), ..) => call.query(&[("move_to", target(api, b, &to)?)]),
                _ => bail!("--move-to or --new-sprint says where its open issues go"),
            };
            let done: api::CompletedSprint = send(api, call)?.json()?;
            completed(b, &done);
        }
        SprintCommand::Delete { move_to, yes } => {
            if narrow.sprint.is_none() {
                bail!("name the sprint to delete with --sprint");
            }
            let found = boards(api, &narrow, true)?;
            let (b, sprint) = pick(&found, |_| true, "no such sprint")?;
            if move_to.is_none() && sprint.state != api::SprintState::Completed {
                bail!("--move-to (backlog or a sprint) says where its open issues go");
            }
            let move_to = move_to.map(|to| target(api, b, &to)).transpose()?;
            let question = format!("Delete {}?", sprint_line(b, sprint));
            if !yes && !confirm_delete("sprint", &question)? {
                bail!("the sprint was not deleted");
            }
            let mut call = api.request(Method::DELETE, one_sprint_route(b, sprint.number));
            if let Some(to) = move_to {
                call = call.query(&[("move_to", to)]);
            }
            send(api, call)?;
            if json_out::on() {
                json_out::print(json!({ "deleted": sprint_json(b, sprint) }));
            } else {
                println!(
                    "deleted sprint {}: {}",
                    sprint.number,
                    sanitize::line(&sprint.title)
                );
            }
        }
        SprintCommand::List
        | SprintCommand::View { .. }
        | SprintCommand::Add { .. }
        | SprintCommand::Remove { .. } => {}
    }
    Ok(())
}

fn board_list(api: &Api, narrow: &Narrow) -> Result<()> {
    let found = boards(api, narrow, false)?;
    if json_out::on() {
        let all: Vec<Value> = found
            .iter()
            .map(|b| json!({ "owner": b.owner, "board": b.board }))
            .collect();
        json_out::print(json!({ "boards": all }));
        return Ok(());
    }
    hint(
        narrow,
        found.iter().map(|b| (b.owner.as_str(), b.board.number)),
    );
    let places = Places::of(found.iter().map(|b| (b.owner.as_str(), 0, "")));
    let rows: Vec<Vec<String>> = found
        .iter()
        .map(|b| {
            let statuses: Vec<&str> = b.board.statuses.iter().map(|s| s.name.as_str()).collect();
            places.row(
                [b.owner.clone()],
                vec![
                    b.board.number.to_string(),
                    b.board.team.clone().unwrap_or_default(),
                    sanitize::line(&statuses.join(", ")),
                    sanitize::line(&b.board.title),
                ],
            )
        })
        .collect();
    let header = places.header(&["OWNER"], &["BOARD", "TEAM", "STATUSES", "TITLE"]);
    table::show(&header, &rows, "no boards");
    Ok(())
}

fn board_view(api: &Api, narrow: &Narrow) -> Result<()> {
    let found = boards(api, narrow, false)?;
    let repo = narrow.repo.as_deref().and_then(|r| r.split_once('/'));
    let mut listed: Vec<(&api::MyBoard, api::BoardItem)> = Vec::new();
    for b in &found {
        let path = route("/v1/orgs/{}/boards/{}/items", &[&b.owner, &b.board.number]);
        let items = api.all_pages(&api.get(&path), "after", |p: api::BoardItemPage| {
            (p.items, p.next_after)
        })?;
        listed.extend(
            items
                .into_iter()
                .filter(|i| repo.is_none_or(|(_, name)| i.name.eq_ignore_ascii_case(name)))
                .map(|i| (b, i)),
        );
    }
    let status = |b: &api::MyBoard, id: Option<u64>| {
        b.board
            .statuses
            .iter()
            .enumerate()
            .find(|(_, s)| Some(s.id) == id)
            .map(|(at, s)| (at, s.clone()))
    };
    listed.sort_by_key(|(b, i)| {
        let at = status(b, i.status).map(|(at, _)| at + 1);
        (b.owner.clone(), b.board.number, at)
    });
    if json_out::on() {
        let all: Vec<Value> = listed
            .iter()
            .map(|(b, i)| {
                json!({
                    "owner": b.owner,
                    "board": b.board.number,
                    "board_title": b.board.title,
                    "name": i.name,
                    "issue": i.issue,
                    "status": status(b, i.status).map(|(_, s)| s),
                    "sprint": i.sprint,
                })
            })
            .collect();
        json_out::print(json!({ "items": all }));
        return Ok(());
    }
    hint(
        narrow,
        listed
            .iter()
            .map(|(b, _)| (b.owner.as_str(), b.board.number)),
    );
    let places = Places::of(
        listed
            .iter()
            .map(|(b, i)| (b.owner.as_str(), b.board.number, i.name.as_str())),
    );
    let rows: Vec<Vec<String>> = listed
        .iter()
        .map(|(b, i)| {
            places.row(
                [b.owner.clone(), b.board.number.to_string(), i.name.clone()],
                vec![
                    status_name(status(b, i.status).map(|(_, s)| s).as_ref()),
                    format!("#{}", i.issue.number),
                    state_name(i.issue.state).to_string(),
                    who(&i.issue),
                    sanitize::line(&i.issue.title),
                ],
            )
        })
        .collect();
    let header = places.header(
        &["OWNER", "BOARD", "REPO"],
        &["STATUS", "NUMBER", "STATE", "ASSIGNEES", "TITLE"],
    );
    table::show(&header, &rows, "no issues");
    Ok(())
}

fn board_move(api: &Api, mut narrow: Narrow, issue: u64, status: &str) -> Result<()> {
    let (owner, name) = repository(api, &narrow)?;
    narrow.org = Some(owner);
    narrow.repo = None;
    let wanted = status.to_lowercase();
    let id = |b: &api::MyBoard| match wanted.as_str() {
        "none" => Some(None),
        _ => b
            .board
            .statuses
            .iter()
            .find(|s| s.name.to_lowercase() == wanted)
            .map(|s| Some(s.id)),
    };
    let mut candidates = boards(api, &narrow, false)?;
    // The boards that hold the issue come before those it would be added to.
    let path = api.repo_route(route("/issues/{}/boards", &[&issue]))?;
    let on: api::IssueBoardList = api.send(api.get(&path))?.json()?;
    let holds = |b: &api::MyBoard| on.boards.iter().any(|h| h.number == b.board.number);
    // A board that holds the issue is never passed over for one it would be added to.
    let held = candidates.iter().any(holds);
    if held {
        candidates.retain(holds);
    }
    candidates.retain(|b| id(b).is_some());
    let none = match held {
        true => format!("no board holding #{issue} has a status {status:?}; see `pyn board list`"),
        false => format!("no board has a status {status:?}; see `pyn board list`"),
    };
    let b = only(candidates, none, board_line)?;
    let path = route(
        "/v1/orgs/{}/boards/{}/items/{name}/{}",
        &[&b.owner, &b.board.number, &name, &issue],
    );
    let req = api::SetBoardItem {
        status: id(&b).flatten(),
    };
    let item: api::BoardItem = send(api, api.request(Method::PUT, &path).json(&req))?.json()?;
    if json_out::on() {
        json_out::print(json!({ "item": item, "owner": b.owner, "board": b.board.number }));
    } else {
        println!("moved #{issue} to {status} on {}", board_line(&b));
    }
    Ok(())
}

pub fn board_command(backend: &dyn Backend, args: BoardArgs, repo: Option<&str>) -> Result<()> {
    let api = backend.pyn_server("board")?;
    let narrow = Narrow {
        org: args.org,
        repo: repo.map(str::to_string),
        board: args.board,
        sprint: None,
    };
    match args.command {
        BoardCommand::List => board_list(api, &narrow),
        BoardCommand::View => board_view(api, &narrow),
        BoardCommand::Move { number, status } => board_move(api, narrow, number, &status),
    }
}

/// What `issue list --sprint` takes.
pub struct SprintIssues {
    pub org: Option<String>,
    pub repo: Option<String>,
    pub board: Option<String>,
    pub sprint: String,
    pub assignee: Option<String>,
    pub state: String,
    pub limit: usize,
}

/// `pyn issue list --sprint`: the issues of the sprints asked for.
pub fn issue_list(api: &Api, ask: SprintIssues) -> Result<()> {
    let state = match ask.state.as_str() {
        "all" => None,
        "open" | "closed" => Some(ask.state.as_str()),
        other => bail!("unknown state {other:?}: use open, closed or all"),
    };
    if ask.limit == 0 {
        bail!("--limit must be at least 1");
    }
    let narrow = Narrow {
        org: ask.org,
        repo: ask.repo,
        board: ask.board,
        sprint: Some(ask.sprint),
    };
    // Only the statuses' order is read from the boards.
    let every = Narrow {
        sprint: None,
        ..narrow.clone()
    };
    let found = boards(api, &every, false)?;
    let assignee = account(api, ask.assignee)?;
    let (listed, more) = items(api, &narrow, assignee.as_deref(), state, ask.limit)?;
    if json_out::on() {
        json_out::print(json!({ "items": listed }));
        return Ok(());
    }
    hint(&narrow, listed.iter().map(|i| (i.owner.as_str(), i.board)));
    item_table(&found, listed);
    if more {
        eprintln!("more issues: raise --limit");
    }
    Ok(())
}
