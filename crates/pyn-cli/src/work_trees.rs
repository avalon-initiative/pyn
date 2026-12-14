//! `pyn worktree` in a pyn repository with the local store: linked work trees share the store, and each keeps its own
//! branch, `HEAD`, record of files, staging and merge state. The registry is `store/worktrees/<name>/` in the main
//! workspace, with git's files (`HEAD`, `commondir`, `gitdir`, `locked`); a linked folder's `.pyn/local_only/worktree`
//! points back to it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use pyn_git::{Expect, Ref, RefStore};
use pyn_gitwork::{DETACHED_REF, Pathspec};
use pyn_object::ObjectId;

use crate::backend::Backend;
use crate::branch;
use crate::git_home::worktrees::{
    Action, AddArgs, HeadState, Layout, ListArgs, Tree, WorktreeArgs, absolute, check_add_options,
    linked_trees, list_expire, lock_tree, move_tree_in, new_admin_dir, print_list, prune_in,
    reason_text, remove_in, repair_in, unlock_tree,
};
use crate::local_branches::{DETACHED, same_branch};
use crate::local_refs::Reason;
use crate::local_store::LocalStore;
use crate::local_switch::{bring_to, entries_at, resolve, subject};
use crate::staging::Index;
use crate::workspace::{DIR, LINK, LOCAL_ONLY, Workspace};
use crate::{local_sync, merging};

const BRANCHES: &str = "refs/heads/";
const ALGORITHM: pyn_object::Algorithm = pyn_object::Algorithm::Sha256;

fn pointer() -> PathBuf {
    Path::new(DIR).join(LOCAL_ONLY).join(LINK)
}

/// The main workspace and every linked work tree whose registry entry is readable, the main one first.
fn workspaces(ws: &Workspace) -> Vec<Workspace> {
    let store = ws.store_path();
    let local = ws.shared_local();
    let Some(dir) = local.parent().map(Path::to_path_buf) else {
        return Vec::new();
    };
    let Some(root) = dir.parent().map(Path::to_path_buf) else {
        return Vec::new();
    };
    let mut all = vec![Workspace { root, dir }];
    for (_, admin) in crate::git_home::worktrees::admin_dirs(&store) {
        let Some(target) = crate::git_home::worktrees::read_trimmed(&admin.join("gitdir")) else {
            continue;
        };
        let mut dir = Path::new(&target);
        for _ in 0..2 {
            dir = dir.parent().unwrap_or(dir);
        }
        if let Some(root) = dir.parent() {
            all.push(Workspace {
                root: root.to_path_buf(),
                dir: dir.to_path_buf(),
            });
        }
    }
    all
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// The other work trees that have the branch `name` checked out; any number can be detached, so none hold that.
pub fn holders(ws: &Workspace, name: &str) -> Vec<Workspace> {
    if name == DETACHED || !ws.store_path().join("worktrees").is_dir() {
        return Vec::new();
    }
    let folds = ws.case_insensitive().unwrap_or(false);
    workspaces(ws)
        .into_iter()
        .filter(|other| !same_folder(&other.dir, &ws.dir))
        .filter(|other| branch::current(Some(other)).is_some_and(|b| same_branch(&b, name, folds)))
        .collect()
}

/// The folder of another work tree that has `name` checked out, if one has.
pub fn holder(ws: &Workspace, name: &str) -> Option<PathBuf> {
    holders(ws, name).into_iter().next().map(|other| other.root)
}

/// Refuses to rename a branch that one of `trees` is rebasing, as git does, and takes the locks of those trees so that
/// none of them is running a command meanwhile.
pub fn lock_for_rename(
    name: &str,
    trees: &[Workspace],
) -> Result<Vec<crate::workspace_lock::OtherHeld>> {
    for tree in trees {
        if merging::rebasing_at(&merging::state_path(tree)) {
            bail!(
                "cannot rename branch '{name}': it is being rebased at '{}'",
                tree.root.display()
            );
        }
    }
    trees
        .iter()
        .map(crate::workspace_lock::take_other)
        .collect()
}

/// Puts the work trees in `trees` that are on the branch just renamed, or put back, on `to`: their `HEAD`, record of
/// the branch and merge in progress. A tree already on `to` is left alone.
pub fn follow_rename(trees: &[Workspace], to: &str, at: &ObjectId) -> Result<()> {
    for tree in trees {
        let Some(from) = branch::current(Some(tree)).filter(|b| b != to) else {
            continue;
        };
        if let Some(store) = LocalStore::open(tree) {
            store.rename_head_of_tree(&from, to, at)?;
        }
        if let Some(mut state) = merging::load(tree)?
            && state.branch == from
        {
            state.branch = to.to_string();
            merging::save(tree, &state)?;
        }
        branch::record(tree, to)?;
    }
    Ok(())
}

/// Refuses an action on a branch that another work tree has checked out, as git does; `what` starts the message.
pub fn refuse_if_used(ws: &Workspace, name: &str, what: &str) -> Result<()> {
    match holder(ws, name) {
        Some(at) => bail!("{what} '{name}' used by worktree at '{}'", at.display()),
        None => Ok(()),
    }
}

/// Refuses to check out a branch that another work tree has.
pub fn refuse_switch(ws: &Workspace, name: &str) -> Result<()> {
    match holder(ws, name) {
        Some(at) => bail!("'{name}' is already used by worktree at '{}'", at.display()),
        None => Ok(()),
    }
}

/// Whether the repository has linked work trees besides this one.
pub fn has_linked(ws: &Workspace) -> bool {
    !crate::git_home::worktrees::admin_dirs(&ws.store_path()).is_empty()
}

/// The workspace lock files of the other work trees, for whoever must know that none of them is running.
pub fn other_lock_files(ws: &Workspace) -> Vec<PathBuf> {
    if !ws.store_path().join("worktrees").is_dir() {
        return Vec::new();
    }
    workspaces(ws)
        .into_iter()
        .filter(|other| !same_folder(&other.dir, &ws.dir))
        .map(|other| other.state_dir().join("workspace.lock"))
        .collect()
}

fn head_of(refs: &RefStore, w: &Workspace) -> Result<HeadState> {
    let name = branch::current(Some(w)).or_else(|| match refs.head().ok()? {
        Ref::Symbolic(target) => target.strip_prefix(BRANCHES).map(str::to_owned),
        Ref::Direct(_) => None,
    });
    let name = name.unwrap_or_else(|| branch::DEFAULT_BRANCH.to_string());
    if name == DETACHED {
        let id = refs
            .resolve(DETACHED_REF)?
            .unwrap_or_else(|| ObjectId::zero(ALGORITHM));
        return Ok(HeadState::Detached(id));
    }
    let full = format!("{BRANCHES}{name}");
    let id = refs.resolve(&full)?;
    Ok(HeadState::Branch(full, id))
}

fn trees(ws: &Workspace, expire: i64) -> Result<Vec<Tree>> {
    let store = ws.store_path();
    let all = workspaces(ws);
    let Some(main) = all.first() else {
        bail!("the repository's main workspace cannot be found");
    };
    let refs = |git_dir: PathBuf| RefStore::new(git_dir, store.clone(), ALGORITHM);
    let mut out = vec![Tree {
        path: main.root.clone(),
        name: None,
        git_dir: store.clone(),
        head: head_of(&refs(store.clone()), main)?,
        locked: None,
        prunable: None,
        bare: false,
    }];
    let pointer = pointer();
    let layout = Layout {
        common: &store,
        pointer: &pointer,
    };
    out.extend(linked_trees(&layout, expire, |admin| {
        let target =
            crate::git_home::worktrees::read_trimmed(&admin.join("gitdir")).unwrap_or_default();
        let mut dir = Path::new(&target);
        for _ in 0..2 {
            dir = dir.parent().unwrap_or(dir);
        }
        let w = Workspace {
            root: dir.parent().unwrap_or(dir).to_path_buf(),
            dir: dir.to_path_buf(),
        };
        head_of(&refs(admin.to_path_buf()), &w)
    })?);
    Ok(out)
}

pub fn run(backend: &dyn Backend, ws: &Workspace, cwd: &Path, args: WorktreeArgs) -> Result<()> {
    let Some(store) = LocalStore::open(ws) else {
        bail!(
            "`pyn worktree` needs the local store, which this workspace does not keep; turn it on with `pyn migrate`"
        );
    };
    let common = ws.store_path();
    let pointer = pointer();
    let layout = Layout {
        common: &common,
        pointer: &pointer,
    };
    match args.action {
        Action::Add(a) => add(backend, ws, &store, cwd, a),
        Action::List(a) => list(ws, &store, &a),
        Action::Lock(a) => lock_tree(&trees(ws, i64::MAX)?, cwd, a),
        Action::Unlock(a) => unlock_tree(&trees(ws, i64::MAX)?, cwd, a),
        Action::Move(a) => move_tree_in(&layout, &trees(ws, i64::MAX)?, cwd, a, |_| Ok(())),
        Action::Prune(a) => prune_in(&common, &a),
        Action::Remove(a) => remove_in(&layout, &trees(ws, i64::MAX)?, cwd, a, changed),
        Action::Repair(a) => repair_in(&layout, cwd, ws.link().map(|_| ws.root.as_path()), a),
    }
}

fn list(ws: &Workspace, store: &LocalStore, args: &ListArgs) -> Result<()> {
    let all = trees(ws, list_expire(args)?)?;
    let repo = store.repo();
    print_list(
        &all,
        args,
        ObjectId::zero(ALGORITHM),
        repo.abbreviation_len(None)?,
        &|id| Ok(repo.abbreviate(id)?),
    )
}

/// Whether the work tree holds work that removing it would lose: a merge or rebase under way, staged or edited or
/// deleted tracked files, or files that no commit has.
fn changed(tree: &Tree) -> Result<bool> {
    let w = Workspace {
        root: tree.path.clone(),
        dir: tree.path.join(DIR),
    };
    if merging::in_progress(&w) || !Index::load(&w)?.entries.is_empty() {
        return Ok(true);
    }
    if !local_sync::dirty_paths(&w)?.is_empty() {
        return Ok(true);
    }
    let state = w.load_state()?;
    if state.keys().any(|path| !w.has(path)) {
        return Ok(true);
    }
    Ok(w.scan()?.iter().any(|path| !state.contains_key(path)))
}

/// What the new work tree starts on.
enum Start {
    Branch {
        name: String,
        at: Option<ObjectId>,
        /// `Some(old)`: an existing branch to reset; `None`: a new one when `at` is set and the branch has no tip.
        reset: Option<ObjectId>,
    },
    Detached(ObjectId),
}

fn add(
    backend: &dyn Backend,
    ws: &Workspace,
    store: &LocalStore,
    cwd: &Path,
    args: AddArgs,
) -> Result<()> {
    check_add_options(&args)?;
    let path = absolute(cwd, &args.path);
    let base = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .with_context(|| format!("'{}' is not a usable path", args.path))?;
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("'{}' is a symbolic link; name a folder", path.display());
    }
    if path.exists() && (!path.is_dir() || std::fs::read_dir(&path)?.next().is_some()) {
        bail!("'{}' already exists", path.display());
    }
    for other in workspaces(ws) {
        if path.starts_with(&other.dir) {
            bail!(
                "'{}' is inside pyn's own folder {}; name another place",
                path.display(),
                other.dir.display()
            );
        }
    }
    let force = args.force > 0;
    let here = branch::name(Some(ws));
    let (start, note, label) = decide(ws, store, &args, &base, force, &here)?;
    if let Start::Branch { at: None, name, .. } = &start
        && !args.orphan
    {
        bail!("invalid reference: {name}");
    }
    if !args.quiet {
        eprintln!("Preparing worktree ({note})");
    }
    let common = ws.store_path();
    let admin = new_admin_dir(&common, &base)?;
    let made_path = !path.exists();
    let pointer_file = path.join(pointer());
    let rollback = |created: &Option<String>| {
        let _ = std::fs::remove_dir_all(&admin);
        if made_path {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_dir_all(path.join(DIR));
        }
        let _ = std::fs::remove_dir(common.join("worktrees"));
        if let Some(name) = created {
            let _ = store.delete_branch(name);
        }
    };
    let mut created = None;
    let built = populate(
        backend,
        store,
        &args,
        (&start, &label),
        (&admin, &path, &pointer_file),
        &mut created,
    );
    if let Err(e) = built {
        rollback(&created);
        return Err(e);
    }
    if args.lock {
        std::fs::write(admin.join("locked"), reason_text(args.reason.as_deref()))?;
    }
    if !args.quiet
        && !args.no_checkout
        && !args.orphan
        && let Some(id) = commit_of(&start)
    {
        eprintln!(
            "HEAD is now at {} {}",
            store.repo().abbreviate(&id)?,
            subject(store, &id)?
        );
    }
    Ok(())
}

fn commit_of(start: &Start) -> Option<ObjectId> {
    match start {
        Start::Branch { at, .. } => *at,
        Start::Detached(id) => Some(*id),
    }
}

/// Settles which branch or commit the work tree is on, the note for `Preparing worktree` and what to call the start
/// point in the branch's log.
fn decide(
    ws: &Workspace,
    store: &LocalStore,
    args: &AddArgs,
    base: &str,
    force: bool,
    here: &str,
) -> Result<(Start, String, String)> {
    let spec = args.commit_ish.clone();
    let new_name = args.new_branch.as_ref().or(args.reset_branch.as_ref());
    if let Some(name) = new_name {
        store.check_name(name)?;
        let existing = store.exact_tip(name)?;
        let is_reset = args.reset_branch.is_some();
        if existing.is_some() && !is_reset {
            bail!("a branch named '{name}' already exists");
        }
        if let Some(elsewhere) =
            holder(ws, name).or_else(|| (here == name).then(|| ws.root.clone()))
            && is_reset
            && !force
        {
            bail!(
                "'{name}' is already used by worktree at '{}'",
                elsewhere.display()
            );
        }
        let from = spec.clone().unwrap_or_else(|| "HEAD".into());
        let at = match args.orphan {
            true => None,
            false => Some(
                resolve(store, ws, &from)
                    .map_err(|_| anyhow::anyhow!("invalid reference: {from}"))?,
            ),
        };
        let note = match existing {
            Some(old) => format!(
                "resetting branch '{name}'; was at {}",
                store.repo().abbreviate(&old)?
            ),
            None => format!("new branch '{name}'"),
        };
        return Ok((
            Start::Branch {
                name: name.clone(),
                at,
                reset: existing,
            },
            note,
            from,
        ));
    }
    if args.orphan {
        store.check_name(base)?;
        if store.exact_tip(base)?.is_some() {
            bail!("a branch named '{base}' already exists");
        }
        if !store.unborn(here)? && !store.standalone() {
            bail!(
                "`--orphan` needs a repository with no server: a branch there is born with its first commit"
            );
        }
        let start = Start::Branch {
            name: base.to_string(),
            at: None,
            reset: None,
        };
        return Ok((start, format!("new branch '{base}'"), String::new()));
    }
    let named = spec
        .as_deref()
        .filter(|s| !args.detach && store.exact_tip(s).ok().flatten().is_some());
    if args.detach || (spec.is_some() && named.is_none()) {
        let from = spec.unwrap_or_else(|| "HEAD".into());
        let id =
            resolve(store, ws, &from).map_err(|_| anyhow::anyhow!("invalid reference: {from}"))?;
        let note = format!("detached HEAD {}", store.repo().abbreviate(&id)?);
        return Ok((Start::Detached(id), note, from));
    }
    let name = named.map_or_else(|| base.to_string(), str::to_string);
    match store.exact_tip(&name)? {
        Some(tip) => {
            if let Some(elsewhere) =
                holder(ws, &name).or_else(|| (here == name).then(|| ws.root.clone()))
                && !force
            {
                bail!(
                    "'{name}' is already used by worktree at '{}'",
                    elsewhere.display()
                );
            }
            Ok((
                Start::Branch {
                    name: name.clone(),
                    at: Some(tip),
                    reset: Some(tip),
                },
                format!("checking out '{name}'"),
                name,
            ))
        }
        None => {
            store.check_name(&name)?;
            let at = store
                .tip(here)?
                .ok_or_else(|| anyhow::anyhow!("invalid reference: HEAD"))?;
            Ok((
                Start::Branch {
                    name: name.clone(),
                    at: Some(at),
                    reset: None,
                },
                format!("new branch '{name}'"),
                "HEAD".into(),
            ))
        }
    }
}

fn tree_store(linked: &Workspace) -> Result<LocalStore> {
    LocalStore::open(linked).context("the new work tree cannot reach the repository's store")
}

/// Builds the admin folder and the work tree's own files, fills it, then makes or resets the branch. `created` names
/// what the failure has to take back.
fn populate(
    backend: &dyn Backend,
    store: &LocalStore,
    args: &AddArgs,
    (start, label): (&Start, &str),
    (admin, path, pointer_file): (&Path, &Path, &Path),
    created: &mut Option<String>,
) -> Result<()> {
    let name = match start {
        Start::Branch { name, .. } => name.clone(),
        Start::Detached(_) => DETACHED.to_string(),
    };
    std::fs::create_dir(admin)?;
    std::fs::create_dir_all(path)?;
    std::fs::write(admin.join("commondir"), "../..\n")?;
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", pointer_file.display()),
    )?;
    let target = match start {
        Start::Branch { name, .. } => format!("{BRANCHES}{name}"),
        Start::Detached(_) => DETACHED_REF.to_string(),
    };
    std::fs::write(admin.join("HEAD"), format!("ref: {target}\n"))?;
    let local = path.join(DIR).join(LOCAL_ONLY);
    std::fs::create_dir_all(&local)?;
    std::fs::write(local.join(LINK), format!("gitdir: {}\n", admin.display()))?;
    let linked = Workspace {
        root: path.to_path_buf(),
        dir: path.join(DIR),
    };
    branch::record(&linked, &name)?;
    if let Some(tip) = commit_of(start) {
        if args.no_checkout {
            let snap = entries_at(backend, store, &tip)?;
            let state = snap
                .iter()
                .map(|e| (e.path.clone(), branch::state_of(e)))
                .collect();
            linked.save_state(&state)?;
        } else {
            let incoming = store
                .repo()
                .flatten(store.tree_of(Some(tip))?.as_ref(), &Pathspec::default())?;
            pyn_gitwork::check_paths(incoming.keys().map(Vec::as_slice))?;
            linked.check_collisions(incoming.keys())?;
            bring_to(backend, &linked, store, &tip)?;
        }
    } else {
        linked.save_state(&std::collections::BTreeMap::new())?;
    }
    match start {
        Start::Branch {
            name,
            at: Some(at),
            reset,
        } => match reset {
            None => {
                store.create_branch(name, at, label)?;
                *created = Some(name.clone());
            }
            Some(old) if old != at => {
                let reason = Reason::new(at, &format!("branch: Reset to {label}"));
                store.move_branch((name, "resetting"), Expect::Id(*old), at, reason)?;
            }
            Some(_) => {}
        },
        Start::Branch { at: None, .. } => {}
        Start::Detached(id) => {
            let own = tree_store(&linked)?;
            own.put_quietly(DETACHED_REF, Expect::Any, id)?;
        }
    }
    if let Some(tip) = commit_of(start) {
        let attached = matches!(start, Start::Branch { .. });
        tree_store(&linked)?.start_head_log(&tip, attached && !args.no_checkout)?;
    }
    Ok(())
}
