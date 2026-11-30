//! The CLI reference under `docs/cli/`, generated from the clap definitions; `make cli-docs` rewrites it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use clap::{Arg, ArgAction, Command, CommandFactory};

use crate::Cli;

/// Top-level commands that take `--json` (see `json_supported`), with the anchor of their shape in docs/cli-json.md.
const JSON: &[(&str, &str)] = &[
    ("whoami", "success"),
    ("version", "version---check"),
    ("status", "status"),
    ("branch", "branch"),
    ("log", "log"),
    ("locks", "success"),
    ("lock", "success"),
    ("unlock", "success"),
    ("files", "success"),
    ("ls", "success"),
    ("summary", "success"),
    ("activity", "success"),
    ("admin", "success"),
];

/// The concept pages that explain a command's behaviour, as (title, path under docs/).
const SEE_ALSO: &[(&str, &[(&str, &str)])] = &[
    (
        "login",
        &[(
            "Accounts and signing in",
            "concepts/access.md#accounts-and-signing-in",
        )],
    ),
    (
        "logout",
        &[(
            "Accounts and signing in",
            "concepts/access.md#accounts-and-signing-in",
        )],
    ),
    (
        "register",
        &[("Joining a server", "concepts/access.md#joining-a-server")],
    ),
    (
        "account",
        &[
            (
                "Accounts and signing in",
                "concepts/access.md#accounts-and-signing-in",
            ),
            (
                "Deleting an account",
                "concepts/access.md#deleting-an-account",
            ),
        ],
    ),
    (
        "password",
        &[(
            "Accounts and signing in",
            "concepts/access.md#accounts-and-signing-in",
        )],
    ),
    (
        "clone",
        &[
            ("Pull, clone and push", "concepts/git/pull-clone-push.md"),
            ("The .pyn/ folder", "concepts/workspace.md"),
        ],
    ),
    ("repo", &[("Repositories", "concepts/repositories.md")]),
    (
        "org",
        &[("Organizations", "concepts/repositories.md#organizations")],
    ),
    (
        "invitation",
        &[("Organizations", "concepts/repositories.md#organizations")],
    ),
    (
        "team",
        &[
            ("Organizations", "concepts/repositories.md#organizations"),
            ("Access", "concepts/access.md"),
        ],
    ),
    ("branch", &[("Branches", "concepts/branches.md")]),
    ("switch", &[("Branches", "concepts/branches.md")]),
    ("checkout", &[("Branches", "concepts/branches.md")]),
    (
        "merge",
        &[
            ("Merging", "concepts/merging.md"),
            ("Merging on a git home", "concepts/git/merge.md"),
        ],
    ),
    ("pr", &[("Pull requests", "concepts/pull-requests.md")]),
    (
        "tag",
        &[("Tags and signing", "concepts/git/tags-and-signing.md")],
    ),
    (
        "stash",
        &[(
            "Stash and choosing hunks",
            "concepts/git/stash-and-hunks.md",
        )],
    ),
    (
        "worktree",
        &[("Work trees and submodules", "concepts/git/work-trees.md")],
    ),
    (
        "submodule",
        &[("Work trees and submodules", "concepts/git/work-trees.md")],
    ),
    (
        "clean",
        &[(
            "Ignored files, attributes and pathspecs",
            "concepts/git/files.md",
        )],
    ),
    (
        "grep",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "bisect",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "blame",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "annotate",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "reflog",
        &[(
            "Commits, branches and reset",
            "concepts/git/commits-and-branches.md",
        )],
    ),
    ("lfs", &[("Git LFS", "concepts/git/lfs.md")]),
    (
        "rebase",
        &[("Cherry-pick, revert and rebase", "concepts/git/rebase.md")],
    ),
    (
        "migrate",
        &[("The local store", "concepts/workspace.md#the-local-store")],
    ),
    (
        "cherry-pick",
        &[("Cherry-pick, revert and rebase", "concepts/git/rebase.md")],
    ),
    (
        "revert",
        &[("Cherry-pick, revert and rebase", "concepts/git/rebase.md")],
    ),
    (
        "reset",
        &[(
            "Commits, branches and reset",
            "concepts/git/commits-and-branches.md",
        )],
    ),
    ("remote", &[("Remotes", "concepts/git/remotes.md")]),
    (
        "fetch",
        &[("Pull, clone and push", "concepts/git/pull-clone-push.md")],
    ),
    (
        "pull",
        &[("Pull, clone and push", "concepts/git/pull-clone-push.md")],
    ),
    (
        "push",
        &[("Pull, clone and push", "concepts/git/pull-clone-push.md")],
    ),
    (
        "ls-remote",
        &[("Transports and credentials", "concepts/git/transports.md")],
    ),
    (
        "bundle",
        &[("Transports and credentials", "concepts/git/transports.md")],
    ),
    (
        "status",
        &[
            (
                "Working in a workspace",
                "concepts/workspace.md#working-in-a-workspace",
            ),
            ("Log, show and status", "concepts/git/log-and-status.md"),
        ],
    ),
    (
        "init",
        &[(
            "Starting a repository",
            "concepts/workspace.md#starting-a-repository",
        )],
    ),
    ("init-git", &[("On a git home", "concepts/git/git-home.md")]),
    ("convert", &[("On a git home", "concepts/git/git-home.md")]),
    (
        "update",
        &[(
            "Working in a workspace",
            "concepts/workspace.md#working-in-a-workspace",
        )],
    ),
    ("diff", &[("Diffs", "concepts/diff.md")]),
    (
        "rev-parse",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "check-attr",
        &[(
            "Ignored files, attributes and pathspecs",
            "concepts/git/files.md",
        )],
    ),
    (
        "ls-files",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "ls-tree",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "cat-file",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "verify-commit",
        &[("Tags and signing", "concepts/git/tags-and-signing.md")],
    ),
    (
        "verify-tag",
        &[("Tags and signing", "concepts/git/tags-and-signing.md")],
    ),
    (
        "show-ref",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "sparse-checkout",
        &[("Work trees and submodules", "concepts/git/work-trees.md")],
    ),
    (
        "count-objects",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "fsck",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "prune",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "gc",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "pack-refs",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "prune-packed",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "pack-objects",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "unpack-objects",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "maintenance",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "repack",
        &[("Storage maintenance and packs", "concepts/git/storage.md")],
    ),
    (
        "shortlog",
        &[("Log, show and status", "concepts/git/log-and-status.md")],
    ),
    (
        "check-mailmap",
        &[("Log, show and status", "concepts/git/log-and-status.md")],
    ),
    (
        "describe",
        &[("Tags and signing", "concepts/git/tags-and-signing.md")],
    ),
    (
        "name-rev",
        &[("Search and inspection", "concepts/git/inspection.md")],
    ),
    (
        "format-patch",
        &[("Patches and hooks", "concepts/git/patches-and-hooks.md")],
    ),
    (
        "apply",
        &[("Patches and hooks", "concepts/git/patches-and-hooks.md")],
    ),
    (
        "am",
        &[("Patches and hooks", "concepts/git/patches-and-hooks.md")],
    ),
    (
        "show",
        &[
            ("Commits, snapshots and diff", "concepts/commits.md"),
            ("Log, show and status", "concepts/git/log-and-status.md"),
        ],
    ),
    (
        "config",
        &[
            ("Settings", "concepts/workspace.md#settings"),
            (
                "The user configuration file",
                "concepts/workspace.md#the-user-configuration-file",
            ),
        ],
    ),
    ("whoami", &[("Access", "concepts/access.md")]),
    ("profile", &[("Profiles", "concepts/profiles.md")]),
    ("key", &[("SSH keys", "concepts/access.md#ssh-keys")]),
    (
        "invite",
        &[("Joining a server", "concepts/access.md#joining-a-server")],
    ),
    (
        "user",
        &[(
            "Permissions and roles",
            "concepts/access.md#permissions-and-roles",
        )],
    ),
    (
        "locks",
        &[
            (
                "Shared and exclusive paths",
                "concepts/shared-and-exclusive.md",
            ),
            ("Lock events", "concepts/events.md#lock-events"),
        ],
    ),
    (
        "files",
        &[(
            "Shared and exclusive paths",
            "concepts/shared-and-exclusive.md",
        )],
    ),
    ("ls", &[("Browsing a repository", "concepts/browsing.md")]),
    (
        "summary",
        &[("Browsing a repository", "concepts/browsing.md")],
    ),
    (
        "lock",
        &[(
            "Shared and exclusive paths",
            "concepts/shared-and-exclusive.md",
        )],
    ),
    (
        "unlock",
        &[(
            "Shared and exclusive paths",
            "concepts/shared-and-exclusive.md",
        )],
    ),
    (
        "edit",
        &[(
            "Shared and exclusive paths",
            "concepts/shared-and-exclusive.md",
        )],
    ),
    ("add", &[("Staging", "concepts/workspace.md#staging")]),
    ("rm", &[("Staging", "concepts/workspace.md#staging")]),
    ("mv", &[("Staging", "concepts/workspace.md#staging")]),
    (
        "commit",
        &[("Commits, snapshots and diff", "concepts/commits.md")],
    ),
    (
        "get",
        &[("Commits, snapshots and diff", "concepts/commits.md")],
    ),
    ("policy", &[("pyn.toml", "concepts/pyn-toml.md")]),
    (
        "restore",
        &[("Commits, snapshots and diff", "concepts/commits.md")],
    ),
    (
        "activity",
        &[(
            "Recent activity",
            "concepts/repositories.md#recent-activity",
        )],
    ),
    (
        "audit",
        &[("Tamper-evident history", "concepts/integrity.md")],
    ),
    (
        "log",
        &[
            ("Commits, snapshots and diff", "concepts/commits.md"),
            ("Log, show and status", "concepts/git/log-and-status.md"),
        ],
    ),
    (
        "verify",
        &[("Tamper-evident history", "concepts/integrity.md")],
    ),
    ("token", &[("Tokens", "concepts/access.md#tokens")]),
    ("setup", &[("Deployment and backups", "deployment.md")]),
    (
        "admin",
        &[
            (
                "Administrator access sessions",
                "concepts/access.md#administrator-access-sessions",
            ),
            ("Configuration", "configuration.md"),
        ],
    ),
    (
        "watch",
        &[("Watching", "concepts/repositories.md#watching")],
    ),
    (
        "unwatch",
        &[("Watching", "concepts/repositories.md#watching")],
    ),
    (
        "watching",
        &[("Watching", "concepts/repositories.md#watching")],
    ),
    ("usage", &[("Limits and usage", "concepts/limits.md")]),
    (
        "member",
        &[(
            "Permissions and roles",
            "concepts/access.md#permissions-and-roles",
        )],
    ),
    (
        "role",
        &[(
            "Permissions and roles",
            "concepts/access.md#permissions-and-roles",
        )],
    ),
];

const EXIT_CODES: &str = "\
| Code | Meaning |
| --- | --- |
| `0` | Success, including when the reader of standard output goes away early (`pyn log \\| head -1`). |
| `1` | An unknown command, a git command pyn does not support yet, or a refusal such as a git repository refusing a pyn-server-only command. `diff --exit-code` and `diff --quiet` also exit `1` when there are differences, as in git. |
| `128` | A failure; the message starts with `fatal: `. |
| `129` | A usage error: an unknown flag, a missing argument, or `--json` on a command that does not take it. |
";

pub fn pages() -> BTreeMap<String, String> {
    let mut root = Cli::command();
    root.build();
    let mut pages = BTreeMap::new();
    let mut index = Vec::new();
    for sub in root.get_subcommands_mut() {
        if !documented(sub) {
            continue;
        }
        let name = sub.get_name().to_string();
        index.push((name.clone(), about(sub)));
        pages.insert(format!("{name}.md"), command_page(sub));
    }
    pages.insert("README.md".into(), index_page(&root, &index));
    pages
}

fn documented(cmd: &Command) -> bool {
    !cmd.is_hide_set() && cmd.get_name() != "help"
}

fn index_page(root: &Command, commands: &[(String, String)]) -> String {
    let mut out = front_matter(
        "CLI commands",
        "Every `pyn` command with its arguments, options and environment variables, and the exit codes they share.",
    );
    out.push_str(
        "# CLI commands\n\n\
         One page per `pyn` command, generated from the command's own help by `make cli-docs`; `make check` fails when a \
         page is stale. `pyn <command> --help` prints the same text. Where pyn follows or departs from git, \
         [Git compatibility](../concepts/git-compatibility.md) has the details per area.\n\n",
    );
    out.push_str("## Options for every command\n\n");
    out.push_str(
        "These go before the command (`pyn --server https://pyn.example.com lock a.umap`); `--repo` and `--json` also \
         go after it. `--json` turns the output of the commands that support it into one JSON document: see \
         [CLI JSON output](../cli-json.md).\n\n",
    );
    for arg in root.get_arguments().filter(|a| shown(a)) {
        out.push_str(&arg_item(arg));
    }
    out.push_str("\n## Exit codes\n\n");
    out.push_str(
        "Every command shares these, following git (see the [conventions](../concepts/git-compatibility.md#conventions)); \
         a command whose page lists its own exit status adds to them.\n\n",
    );
    out.push_str(EXIT_CODES);
    out.push_str("\n## Commands\n\nIn the order `pyn --help` lists them.\n\n| Command | Description |\n| --- | --- |\n");
    for (name, about) in commands {
        let _ = writeln!(
            out,
            "| [`{name}`]({name}.md) | {} |",
            cell(&sentence(about))
        );
    }
    out
}

fn command_page(cmd: &mut Command) -> String {
    let name = cmd.get_name().to_string();
    let mut out = front_matter(&format!("pyn {name}"), &sentence(&about(cmd)));
    let _ = writeln!(out, "# pyn {name}\n");
    let long = long_about(cmd);
    if !long.is_empty() {
        let _ = writeln!(out, "{}\n", prose(&long));
    }
    let aliases: Vec<_> = cmd
        .get_visible_aliases()
        .map(|a| format!("`{a}`"))
        .collect();
    if !aliases.is_empty() {
        let _ = writeln!(out, "Also available as {}.\n", aliases.join(", "));
    }
    if let Some((_, anchor)) = JSON.iter().find(|(n, _)| *n == name) {
        let _ = writeln!(
            out,
            "Takes `--json`: see [CLI JSON output](../cli-json.md#{anchor}) for the document it prints.\n"
        );
    }
    if let Some((_, links)) = SEE_ALSO.iter().find(|(n, _)| *n == name) {
        let links: Vec<_> = links
            .iter()
            .map(|(title, path)| format!("[{title}](../{path})"))
            .collect();
        let _ = writeln!(out, "See also: {}.\n", links.join(", "));
    }
    body(cmd, &mut out, "##");
    let subs = subcommands(cmd);
    if !subs.is_empty() {
        out.push_str("## Subcommands\n\n");
        for path in &subs {
            let title = path.join(" ");
            let _ = writeln!(out, "- [`pyn {title}`](#{})", slug(&format!("pyn {title}")));
        }
        out.push('\n');
        for path in subs {
            let mut sub = &mut *cmd;
            for part in &path[1..] {
                sub = sub.find_subcommand_mut(part).expect("listed subcommand");
            }
            let _ = writeln!(out, "## pyn {}\n", path.join(" "));
            let long = long_about(sub);
            if !long.is_empty() {
                let _ = writeln!(out, "{}\n", prose(&long));
            }
            let aliases: Vec<_> = sub
                .get_visible_aliases()
                .map(|a| format!("`{a}`"))
                .collect();
            if !aliases.is_empty() {
                let _ = writeln!(out, "Also available as {}.\n", aliases.join(", "));
            }
            body(sub, &mut out, "###");
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

/// Every documented subcommand below `cmd`, depth first, as name paths starting at `cmd`.
fn subcommands(cmd: &Command) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for sub in cmd.get_subcommands().filter(|s| documented(s)) {
        let path = vec![cmd.get_name().to_string(), sub.get_name().to_string()];
        out.push(path.clone());
        for rest in subcommands(sub) {
            let mut p = path.clone();
            p.extend(rest.into_iter().skip(1));
            out.push(p);
        }
    }
    out
}

fn body(cmd: &mut Command, out: &mut String, level: &str) {
    let usage = cmd.render_usage().to_string();
    let usage = usage.trim().trim_start_matches("Usage:").trim();
    let _ = writeln!(out, "{level} Usage\n\n```text\n{usage}\n```\n");
    let positionals: Vec<_> = cmd
        .get_arguments()
        .filter(|a| shown(a) && a.is_positional())
        .collect();
    if !positionals.is_empty() {
        let _ = writeln!(out, "{level} Arguments\n");
        for arg in positionals {
            out.push_str(&arg_item(arg));
        }
        out.push('\n');
    }
    let options: Vec<_> = cmd
        .get_arguments()
        .filter(|a| shown(a) && !a.is_positional() && !a.is_global_set())
        .collect();
    if !options.is_empty() {
        let _ = writeln!(out, "{level} Options\n");
        for arg in options {
            out.push_str(&arg_item(arg));
        }
        out.push('\n');
    }
    if let Some(after) = cmd.get_after_long_help().or(cmd.get_after_help()) {
        let _ = writeln!(out, "```text\n{}\n```\n", after.to_string().trim_end());
    }
}

fn shown(arg: &Arg) -> bool {
    !arg.is_hide_set()
        && !matches!(
            arg.get_action(),
            ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
        )
}

fn arg_item(arg: &Arg) -> String {
    let mut item = format!("- `{}`", arg_spec(arg));
    let help = arg
        .get_long_help()
        .or(arg.get_help())
        .map(|h| h.to_string())
        .unwrap_or_default();
    let mut notes = Vec::new();
    let aliases: Vec<_> = arg
        .get_visible_short_aliases()
        .into_iter()
        .flatten()
        .map(|c| format!("`-{c}`"))
        .chain(
            arg.get_visible_aliases()
                .into_iter()
                .flatten()
                .map(|a| format!("`--{a}`")),
        )
        .collect();
    if !aliases.is_empty() {
        notes.push(format!("Also {}.", aliases.join(", ")));
    }
    let values: Vec<_> = arg
        .get_possible_values()
        .into_iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| format!("`{}`", v.get_name()))
        .collect();
    if arg.get_action().takes_values() && !values.is_empty() {
        notes.push(format!("Values: {}.", values.join(", ")));
    }
    let defaults: Vec<_> = arg
        .get_default_values()
        .iter()
        .map(|v| format!("`{}`", v.to_string_lossy()))
        .collect();
    if arg.get_action().takes_values() && !arg.is_hide_default_value_set() && !defaults.is_empty() {
        notes.push(format!("Default: {}.", defaults.join(", ")));
    }
    if let Some(env) = arg.get_env() {
        notes.push(format!("Environment: `{}`.", env.to_string_lossy()));
    }
    let text = [prose(&sentence(help.trim()))]
        .into_iter()
        .chain(notes)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !text.is_empty() {
        item.push_str(": ");
        item.push_str(&text.replace("\n\n", "\n\n  ").replace("\n", "\n  "));
    }
    item.push('\n');
    item
}

fn arg_spec(arg: &Arg) -> String {
    let names: Vec<String> = match arg.get_value_names() {
        Some(names) => names.iter().map(|n| n.to_string()).collect(),
        None => vec![arg.get_id().as_str().to_uppercase()],
    };
    let range = arg.get_num_args();
    let many = range.is_some_and(|r| r.max_values() > names.len());
    let mut value = names
        .iter()
        .map(|n| format!("<{n}>"))
        .collect::<Vec<_>>()
        .join(" ");
    if many {
        value.push_str("...");
    }
    if arg.is_positional() {
        return if arg.is_required_set() {
            value
        } else {
            format!("[{value}]")
        };
    }
    let mut flags = Vec::new();
    if let Some(s) = arg.get_short() {
        flags.push(format!("-{s}"));
    }
    if let Some(l) = arg.get_long() {
        flags.push(format!("--{l}"));
    }
    let mut spec = flags.join(", ");
    if arg.get_action().takes_values() {
        let optional = range.is_some_and(|r| r.min_values() == 0);
        let sep = if arg.is_require_equals_set() {
            "="
        } else {
            " "
        };
        if optional {
            let _ = write!(spec, "[{sep}{value}]");
        } else {
            let _ = write!(spec, "{sep}{value}");
        }
    }
    spec
}

fn about(cmd: &Command) -> String {
    cmd.get_about()
        .map(|a| a.to_string())
        .unwrap_or_default()
        .split("\n\n")
        .next()
        .unwrap_or_default()
        .replace('\n', " ")
        .trim()
        .to_string()
}

fn long_about(cmd: &Command) -> String {
    let text = cmd.get_long_about().or(cmd.get_about());
    sentence(text.map(|a| a.to_string()).unwrap_or_default().trim())
}

/// Clap drops the closing period of a one-sentence doc comment; prose wants it back.
fn sentence(text: &str) -> String {
    match text.chars().last() {
        Some(c) if c.is_alphanumeric() || matches!(c, ')' | '>' | '`' | '"' | '\'') => {
            format!("{text}.")
        }
        _ => text.to_string(),
    }
}

fn front_matter(title: &str, description: &str) -> String {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "---\ntitle: \"{}\"\ndescription: \"{}\"\naudience: user\n---\n\n",
        quote(title),
        quote(description)
    )
}

/// Help text as Markdown: angle brackets and asterisks outside code spans are escaped so they print as written.
fn prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut code = false;
    for c in text.chars() {
        match c {
            '`' => {
                code = !code;
                out.push(c);
            }
            '<' if !code => out.push_str("&lt;"),
            '>' if !code => out.push_str("&gt;"),
            '*' if !code => out.push_str("\\*"),
            _ => out.push(c),
        }
    }
    out
}

fn cell(text: &str) -> String {
    prose(text).replace('|', "\\|")
}

fn slug(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == ' ')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/cli")
}

/// Fails when `docs/cli/` is stale; `PYN_UPDATE_CLI_DOCS=1` rewrites it.
#[test]
fn cli_reference_is_current() {
    let pages = pages();
    let dir = dir();
    let on_disk: BTreeMap<String, String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".md")
                .then(|| (name, std::fs::read_to_string(e.path()).unwrap_or_default()))
        })
        .collect();
    if std::env::var_os("PYN_UPDATE_CLI_DOCS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        for name in on_disk.keys().filter(|n| !pages.contains_key(*n)) {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        for (name, text) in &pages {
            if on_disk.get(name) != Some(text) {
                std::fs::write(dir.join(name), text).unwrap();
            }
        }
        return;
    }
    let stale: Vec<_> = pages
        .keys()
        .chain(on_disk.keys())
        .filter(|n| pages.get(*n) != on_disk.get(*n))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        stale.is_empty(),
        "docs/cli/ is stale ({stale:?}): run `make cli-docs` and commit the result"
    );
}

#[test]
fn reference_tables_name_real_commands() {
    let root = Cli::command();
    let names: Vec<_> = root.get_subcommands().map(|c| c.get_name()).collect();
    let unknown: Vec<_> = JSON
        .iter()
        .map(|(n, _)| *n)
        .chain(SEE_ALSO.iter().map(|(n, _)| *n))
        .filter(|n| !names.contains(n))
        .collect();
    assert!(unknown.is_empty(), "no such command: {unknown:?}");
}
