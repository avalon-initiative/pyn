//! Tags between a pyn server and the local store: what `push` publishes and deletes, and what `fetch` brings down.

use anyhow::{Result, bail};
use pyn_git::Expect;
use pyn_object::{Kind, ObjectId, Signature, Tag};
use pyn_proto as api;

use crate::branch;
use crate::client::{Api, ApiError};
use crate::git_home::{self, ServerPush};
use crate::local_store::{ALGORITHM, LocalStore, parse_id};
use crate::local_sync::{Rejected, is_code};
use crate::local_tags::resolve_target;
use crate::snapshot::short;
use crate::transport::Method;

const TAGS: &str = "refs/tags/";

/// One tag to publish.
pub(crate) struct Publish {
    from: String,
    to: String,
    object: ObjectId,
    force: bool,
}

/// The refspecs of a push by what they write on the server.
pub(crate) struct Sorted {
    /// Source and server branch; a tag source is its full ref name.
    pub branches: Vec<(String, String)>,
    pub tags: Vec<Publish>,
    pub deletes: Vec<String>,
}

/// Folds git's `tag <name>` pair into the ref's full name.
fn joined(specs: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut specs = specs.iter();
    while let Some(spec) = specs.next() {
        if spec == "tag" {
            let Some(name) = specs.next() else {
                bail!("tag shorthand without <tag>");
            };
            out.push(format!("{TAGS}{name}"));
        } else {
            out.push(spec.clone());
        }
    }
    Ok(out)
}

/// The tag name of a full or `tags/` ref name.
fn as_tag(name: &str) -> Option<&str> {
    name.strip_prefix(TAGS)
        .or_else(|| name.strip_prefix("tags/"))
}

/// The local tag `name` leads to, if the store has one.
fn local_tag(store: &LocalStore, name: &str) -> Result<Option<ObjectId>> {
    match git_home::check_name(name) {
        Ok(full) => Ok(store.repo().refs().resolve(&full)?),
        Err(_) => Ok(None),
    }
}

fn as_head(name: &str) -> Option<&str> {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("heads/"))
}

pub(crate) fn sort(
    api: &Api,
    store: &LocalStore,
    current: &str,
    req: &ServerPush,
) -> Result<Sorted> {
    let mut sorted = Sorted {
        branches: Vec::new(),
        tags: Vec::new(),
        deletes: Vec::new(),
    };
    let missing = |name: &str| Rejected(format!("error: src refspec {name} does not match any"));
    let mut listed: Option<Vec<api::Tag>> = None;
    for spec in joined(&req.refspecs)? {
        if spec.starts_with(':') {
            sorted.deletes.push(spec);
            continue;
        }
        let (forced, plain) = match spec.strip_prefix('+') {
            Some(plain) => (true, plain),
            None => (false, spec.as_str()),
        };
        let (src, dst) = match plain.split_once(':') {
            Some((src, dst)) => (src, Some(dst)),
            None => (plain, None),
        };
        let head = as_head(src);
        let named = match as_tag(src) {
            Some(name) => Some((name, local_tag(store, name)?.ok_or_else(|| missing(src))?)),
            None if head.is_some() => None,
            None => local_tag(store, src)?.map(|id| (src, id)),
        };
        if named.is_some() && as_tag(src).is_none() && store.tip(src)?.is_some() {
            return Err(Rejected(format!("error: src refspec {src} matches more than one")).into());
        }
        // As git: a bare destination is what the server has under that name, else the source's kind.
        let (to, to_tag) = match dst {
            None => (named.map_or(head.unwrap_or(src), |n| n.0), named.is_some()),
            Some(dst) => match (as_tag(dst), as_head(dst)) {
                (Some(name), _) => (name, true),
                (_, Some(name)) => (name, false),
                _ if dst.starts_with("refs/") => (dst, false),
                _ => {
                    if listed.is_none() {
                        listed = Some(server_tags(api)?);
                    }
                    let is_tag = listed.iter().flatten().any(|t| t.name == dst);
                    match (branch::find(api, dst)?.is_some(), is_tag) {
                        (true, true) => {
                            return Err(Rejected(format!(
                                "error: dst refspec {dst} matches more than one"
                            ))
                            .into());
                        }
                        (false, false) => (dst, named.is_some()),
                        (_, is_tag) => (dst, is_tag),
                    }
                }
            },
        };
        if !to_tag {
            if forced {
                bail!("a forced push is not available on a pyn server");
            }
            let from = match named {
                Some((name, _)) => format!("{TAGS}{name}"),
                None => head.unwrap_or(src).to_string(),
            };
            sorted.branches.push((from, to.to_string()));
            continue;
        }
        let (from, object) = match named {
            Some((name, id)) => (name, id),
            // Not every source is a branch name, such as `HEAD~1`.
            None => match store.tip(head.unwrap_or(src)).ok().flatten() {
                Some(tip) => (src, tip),
                None => (
                    src,
                    resolve_target(store, current, src).map_err(|_| missing(src))?,
                ),
            },
        };
        sorted.tags.push(Publish {
            from: from.to_string(),
            to: to.to_string(),
            object,
            force: forced || req.force,
        });
    }
    if req.tags {
        for (full, object) in store.repo().refs().list(TAGS)? {
            let Some(name) = full.strip_prefix(TAGS) else {
                continue;
            };
            if !sorted.tags.iter().any(|t| t.to == name) {
                sorted.tags.push(Publish {
                    from: name.to_string(),
                    to: name.to_string(),
                    object,
                    force: req.force,
                });
            }
        }
    }
    Ok(sorted)
}

fn server_tags(api: &Api) -> Result<Vec<api::Tag>> {
    api.send(api.get(&api.repo_route("/tags")?))?.json()
}

/// What a server tag can hold of `object`: the commit it leads to and an annotated tag's message.
fn carried(store: &LocalStore, object: ObjectId) -> Result<Option<(ObjectId, Option<String>)>> {
    let objects = store.repo().objects();
    let (mut at, mut message) = (object, None);
    loop {
        let found = objects.read(&at)?;
        match found.kind {
            Kind::Commit => return Ok(Some((at, message))),
            Kind::Tag => {
                let tag = Tag::parse(ALGORITHM, &found.data)?;
                message.get_or_insert_with(|| {
                    String::from_utf8_lossy(&tag.message).trim_end().to_string()
                });
                at = tag.object;
            }
            _ => return Ok(None),
        }
    }
}

/// Publishes each tag on its own, as git does; true if the server changed.
pub(crate) fn publish(api: &Api, store: &LocalStore, tags: &[Publish]) -> Result<bool> {
    let server = server_tags(api)?;
    let url = format!("{}/{}", api.base, api.repo.as_deref().unwrap_or_default());
    let (mut changed, mut refused, mut hints) = (false, Vec::new(), Vec::new());
    let mut header = false;
    let mut say = |line: String| {
        if !std::mem::replace(&mut header, true) {
            println!("To {url}");
        }
        println!("{line}");
    };
    for tag in tags {
        let (from, to) = (&tag.from, &tag.to);
        let mut reject = |why: &str, hint: &str| {
            refused.push(format!(" ! [rejected]        {from} -> {to} ({why})"));
            if !hint.is_empty() && !hints.iter().any(|h| h == hint) {
                hints.push(hint.to_string());
            }
        };
        let Some((commit, message)) = carried(store, tag.object)? else {
            reject("not a commit", "A tag on a pyn server points at a commit.");
            continue;
        };
        let commit = commit.to_hex();
        let old = server.iter().find(|t| &t.name == to);
        if let Some(old) = old {
            let same_message = message.as_deref().is_none_or(|m| {
                old.message
                    .as_deref()
                    .is_some_and(|held| held.trim_end() == m)
            });
            if old.commit == commit && same_message {
                continue;
            }
            if !tag.force {
                reject(
                    "already exists",
                    "Updates were rejected because the tag already exists in the remote.",
                );
                continue;
            }
        }
        let body = api::CreateTagRequest {
            name: to.clone(),
            target: Some(commit.clone()),
            message,
            force: old.is_some(),
        };
        let sent = api.send(
            api.request(Method::POST, &api.repo_route("/tags")?)
                .json(&body),
        );
        match sent {
            Ok(_) => {
                changed = true;
                say(match old {
                    Some(old) => format!(
                        " + {}...{} {from} -> {to} (forced update)",
                        short(&old.commit),
                        short(&commit)
                    ),
                    None => format!(" * [new tag]         {from} -> {to}"),
                });
            }
            Err(e) if is_code(&e, "commit_not_found") => reject(
                "the server does not have its commit",
                "A tag carries no commits to a pyn server; push a branch that holds the commit first, \
                 with `pyn push origin <branch>`.",
            ),
            Err(e) if is_code(&e, "tag_exists") => reject("already exists", &e.to_string()),
            Err(e) if e.is::<ApiError>() => reject(&e.to_string(), ""),
            // The server was not reached, so no later tag would be.
            Err(e) => {
                reject(&format!("{e:#}"), "");
                break;
            }
        }
    }
    if refused.is_empty() {
        return Ok(changed);
    }
    let mut out = refused;
    out.push(format!("error: failed to push some refs to '{url}'"));
    out.extend(hints.into_iter().map(|h| format!("hint: {h}")));
    Err(Rejected(out.join("\n")).into())
}

pub(crate) enum Doomed {
    Branch(String),
    Tag(String),
}

/// What each `--delete` or `:<name>` refspec removes; every one is matched before anything goes, as git does.
pub(crate) fn doomed(api: &Api, specs: &[String]) -> Result<Vec<Doomed>> {
    let tags = server_tags(api)?;
    let mut out = Vec::new();
    for spec in joined(specs)? {
        let typed = spec.strip_prefix(':').unwrap_or(&spec);
        let head = as_head(typed);
        let tag = as_tag(typed);
        let name = tag.or(head).unwrap_or(typed);
        let is_tag = head.is_none() && tags.iter().any(|t| t.name == name);
        // Asked live: a branch made since the last fetch still makes the name ambiguous.
        let is_branch = tag.is_none() && branch::find(api, name)?.is_some();
        out.push(match (is_branch, is_tag) {
            (true, true) => bail!("dst refspec {typed} matches more than one"),
            (true, false) => Doomed::Branch(name.to_string()),
            (false, true) => Doomed::Tag(name.to_string()),
            (false, false) => bail!("error: unable to delete '{name}': remote ref does not exist"),
        });
    }
    Ok(out)
}

/// Makes a local tag for each server tag that is missing here and whose commit is, as `git fetch` follows tags.
/// A tag that exists here is left alone. Returns the new names.
pub(crate) fn follow(api: &Api, store: &LocalStore) -> Result<Vec<String>> {
    let (repo, mut made) = (store.repo(), Vec::new());
    for tag in server_tags(api)? {
        let Ok(full) = git_home::check_name(&tag.name) else {
            continue;
        };
        let commit = parse_id(&tag.commit)?;
        if matches!(repo.refs().resolve(&full), Ok(Some(_))) || !store.has(&commit)? {
            continue;
        }
        let id = match &tag.message {
            None => commit,
            // The server keeps no tagger: who made the tag and when stand for it.
            Some(message) => {
                let annotated = Tag {
                    object: commit,
                    kind: Kind::Commit,
                    name: tag.name.as_bytes().to_vec(),
                    tagger: Some(Signature {
                        name: tag.created_by.as_bytes().to_vec(),
                        email: format!("{}@pyn.invalid", tag.created_by).into_bytes(),
                        time: tag.created_at.timestamp(),
                        offset_minutes: 0,
                    }),
                    message: format!("{}\n", message.trim_end()).into_bytes(),
                };
                repo.objects()
                    .write(Kind::Tag, &annotated.encode(ALGORITHM)?)?
            }
        };
        match repo.refs().update_checked(&full, Expect::Absent, &id) {
            Ok(()) => made.push(tag.name),
            Err(e) => eprintln!("warning: tag '{}' was not made: {e}", tag.name),
        }
    }
    Ok(made)
}
