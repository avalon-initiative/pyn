//! A three-way merge of whole trees: each path is taken from the side that changed it, merged line by line when both
//! did (`pyn-merge`), or left as a conflict. With renames on (`treerename`) an edit follows a rename on the other side.
//! A file against a folder is moved aside as git does when asked to.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use pyn_gitwork::{Entry, Pathspec};
use pyn_merge::{Favor, Outcome as Text, merge_text_with, render_union};
use pyn_object::{FileMode, Kind, ObjectId};

use super::GitHome;
use super::conflict_style::Style;
use super::convert;
use super::mergedrv::{self, Driver};
use super::stage::write_leaves;
use super::strategy::{MergedAttrs, Settings};

pub(super) struct Labels<'a> {
    pub ours: &'a str,
    pub theirs: &'a str,
    pub base: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Conflicting {
    Content,
    Binary,
    AddAdd,
    /// `ours_deleted`: the path is gone on our side and was changed on theirs.
    ModifyDelete {
        ours_deleted: bool,
    },
    /// A file moved aside because a folder took its path.
    FileDirectory,
    /// A rename conflict whose report is in `Conflict::notes`.
    Renamed,
}

pub(super) enum Worktree {
    /// What is in the work tree stays.
    Keep,
    /// The path is not in the work tree (a file there is removed).
    Absent,
    Write {
        mode: FileMode,
        bytes: Vec<u8>,
    },
}

pub(super) struct Conflict {
    pub base: Option<Entry>,
    pub ours: Option<Entry>,
    pub theirs: Option<Entry>,
    pub worktree: Worktree,
    pub kind: Conflicting,
    /// The path a file was moved from because a folder took it.
    pub moved_from: Option<Vec<u8>>,
    /// Report lines printed before the conflict's own.
    pub notes: Vec<String>,
}

pub(super) enum Resolved {
    /// The path ends as this entry, or is gone.
    Take(Option<Entry>),
    Conflict(Conflict),
}

pub(super) struct Merge {
    pub paths: BTreeMap<Vec<u8>, Resolved>,
    /// Paths both sides changed, which needed a line merge (`Auto-merging` lines).
    pub line_merged: BTreeSet<Vec<u8>>,
    /// Report lines for paths that merged cleanly after a move (`Path updated`).
    pub updates: BTreeMap<Vec<u8>, Vec<String>>,
    /// Every path is taken whole from one side, which read-tree's plain three-way merge also resolves.
    pub trivial: bool,
}

fn mode_of(b: Option<&Entry>, o: &Entry, t: &Entry) -> Option<FileMode> {
    if o.mode == t.mode {
        return Some(o.mode);
    }
    match b {
        Some(b) if o.mode == b.mode => Some(t.mode),
        Some(b) if t.mode == b.mode => Some(o.mode),
        _ => None,
    }
}

pub(super) fn regular(mode: FileMode) -> bool {
    matches!(mode, FileMode::Regular | FileMode::Executable)
}

pub(super) struct Both<'a> {
    pub path: &'a [u8],
    pub labels: &'a Labels<'a>,
    pub settings: &'a Settings,
}

pub(super) fn both_present(
    git: &GitHome,
    b: Option<&Entry>,
    o: &Entry,
    t: &Entry,
    at: &Both,
    line_merged: &mut bool,
) -> Result<Resolved> {
    let (labels, settings) = (at.labels, at.settings);
    let conflict = |kind, worktree| {
        Ok(Resolved::Conflict(Conflict {
            base: b.copied(),
            ours: Some(*o),
            theirs: Some(*t),
            worktree,
            kind,
            moved_from: None,
            notes: Vec::new(),
        }))
    };
    let kind = if b.is_none() {
        Conflicting::AddAdd
    } else {
        Conflicting::Content
    };
    let Some(mode) = mode_of(b, o, t) else {
        return conflict(kind, Worktree::Keep);
    };
    if o.mode == FileMode::Symlink
        && t.mode == FileMode::Symlink
        && let Some(favor) = settings.text.favor
    {
        let chosen = if favor == Favor::Ours { o } else { t };
        return Ok(Resolved::Take(Some(*chosen)));
    }
    if !regular(o.mode) || !regular(t.mode) || b.is_some_and(|b| !regular(b.mode)) {
        return conflict(kind, Worktree::Keep);
    }
    if o.id == t.id {
        return Ok(Resolved::Take(Some(Entry { mode, id: o.id })));
    }
    *line_merged = true;
    let base = match b {
        Some(b) => git.repo.blob(&b.id)?,
        None => Vec::new(),
    };
    let (ours, theirs) = (git.repo.blob(&o.id)?, git.repo.blob(&t.id)?);
    let (base, ours, theirs) = if settings.renormalize {
        let norm = |bytes: &[u8]| convert::renormalize(git, settings, at.path, bytes);
        (norm(&base)?, norm(&ours)?, norm(&theirs)?)
    } else {
        (base, ours, theirs)
    };
    let binary = || match settings.text.favor {
        Some(favor) => {
            let chosen = if favor == Favor::Ours { o } else { t };
            Ok(Resolved::Take(Some(Entry {
                mode,
                id: chosen.id,
            })))
        }
        None => conflict(Conflicting::Binary, Worktree::Keep),
    };
    let size = pyn_merge::MARKER_SIZE + settings.marker_extra;
    let mut text = settings.text;
    match mergedrv::find(git, at.path) {
        Driver::Binary => return binary(),
        Driver::External(cmd) => {
            let call = mergedrv::Call {
                path: at.path,
                labels,
                marker_size: size,
            };
            let (bytes, clean) = mergedrv::run_external(git, &cmd, [&base, &ours, &theirs], &call)?;
            if clean {
                let id = git.repo.objects().write(Kind::Blob, &bytes)?;
                return Ok(Resolved::Take(Some(Entry { mode, id })));
            }
            return conflict(kind, Worktree::Write { mode, bytes });
        }
        Driver::Union => {
            text.favor = None;
            return match merge_text_with(&base, &ours, &theirs, text) {
                Text::Clean(bytes) => take_blob(git, mode, &bytes),
                Text::Conflicted(chunks) => take_blob(git, mode, &render_union(&chunks)),
                Text::BinaryConflict => binary(),
            };
        }
        Driver::Text => {}
    }
    match merge_text_with(&base, &ours, &theirs, text) {
        Text::Clean(bytes) => take_blob(git, mode, &bytes),
        Text::Conflicted(chunks) => {
            let style = Style::of(git.repo.config());
            let bytes = style.render(chunks, size, (labels.ours, labels.base, labels.theirs));
            conflict(kind, Worktree::Write { mode, bytes })
        }
        Text::BinaryConflict => binary(),
    }
}

/// The attributes of the merged result, which `ort` converts by instead of the work tree's: each `.gitattributes` merged, and for
/// a conflicted one the base's (ours when it was added on both sides).
fn merged_attributes(git: &GitHome, [b, o, t]: [&Leaves; 3]) -> Result<MergedAttrs> {
    let is_attr = |p: &&Vec<u8>| p.rsplit(|c| *c == b'/').next() == Some(b".gitattributes");
    let paths: BTreeSet<&Vec<u8>> = b
        .keys()
        .chain(o.keys())
        .chain(t.keys())
        .filter(is_attr)
        .collect();
    let mut files = std::collections::HashMap::new();
    for path in paths {
        let (pb, po, pt) = (b.get(path), o.get(path), t.get(path));
        let decided = if po == pt || pt == pb {
            Some(po)
        } else if po == pb {
            Some(pt)
        } else {
            None
        };
        let bytes = match (decided, po.zip(pt)) {
            (Some(Some(e)), _) => Some(git.repo.blob(&e.id)?),
            (Some(None), _) => None,
            (None, Some((eo, et))) => {
                let base = pb.map_or(Ok(Vec::new()), |e| git.repo.blob(&e.id))?;
                let (ours, theirs) = (git.repo.blob(&eo.id)?, git.repo.blob(&et.id)?);
                match merge_text_with(&base, &ours, &theirs, Default::default()) {
                    Text::Clean(bytes) => Some(bytes),
                    _ if pb.is_some() => Some(base),
                    _ => Some(ours),
                }
            }
            (None, None) => match pb.or(po).or(pt) {
                Some(e) => Some(git.repo.blob(&e.id)?),
                None => None,
            },
        };
        let Some(bytes) = bytes else { continue };
        let dir = path
            .strip_suffix(b".gitattributes")
            .and_then(|d| d.strip_suffix(b"/"));
        files.insert(dir.unwrap_or_default().to_vec(), bytes);
    }
    Ok(MergedAttrs(std::sync::Arc::new(
        git.repo.attributes_from_files(files)?,
    )))
}

/// Whether `side` equals `base` once `-X renormalize` converts both, so a deletion on the other side wins.
fn unchanged(
    git: &GitHome,
    settings: &Settings,
    path: &[u8],
    base: Option<&Entry>,
    side: &Entry,
) -> Result<bool> {
    let Some(base) = base.filter(|b| b.mode == side.mode) else {
        return Ok(false);
    };
    if !settings.renormalize {
        return Ok(false);
    }
    let norm = |e: &Entry| convert::renormalize(git, settings, path, &git.repo.blob(&e.id)?);
    Ok(base.id == side.id || norm(base)? == norm(side)?)
}

fn take_blob(git: &GitHome, mode: FileMode, bytes: &[u8]) -> Result<Resolved> {
    let id = git.repo.objects().write(Kind::Blob, bytes)?;
    Ok(Resolved::Take(Some(Entry { mode, id })))
}

/// Merges `theirs` into `ours`, both derived from `base`; nothing is written except the merged blobs.
pub(super) fn merge_trees(
    git: &GitHome,
    base: Option<&ObjectId>,
    ours: Option<&ObjectId>,
    theirs: Option<&ObjectId>,
    labels: &Labels,
    settings: &Settings,
) -> Result<Merge> {
    merge_trees_with(git, [base, ours, theirs], labels, settings, false)
}

/// As `merge_trees`; with `move_files` a file meeting a folder is moved aside as `ort` does instead of refused.
pub(super) fn merge_trees_with(
    git: &GitHome,
    trees: [Option<&ObjectId>; 3],
    labels: &Labels,
    settings: &Settings,
    move_files: bool,
) -> Result<Merge> {
    let clash = if move_files {
        Clash::MoveAside
    } else {
        Clash::Refuse
    };
    merge_core(git, trees, labels, settings, clash)
}

/// One step of an octopus merge: a file meeting a folder is left as git's merge-one-file leaves it.
pub(super) fn merge_trees_octopus(
    git: &GitHome,
    trees: [Option<&ObjectId>; 3],
    labels: &Labels,
    settings: &Settings,
) -> Result<Merge> {
    merge_core(git, trees, labels, settings, Clash::Octopus)
}

#[derive(Clone, Copy)]
enum Clash {
    Refuse,
    MoveAside,
    Octopus,
}

fn merge_core(
    git: &GitHome,
    [base, ours, theirs]: [Option<&ObjectId>; 3],
    labels: &Labels,
    settings: &Settings,
    clash: Clash,
) -> Result<Merge> {
    let spec = Pathspec::default();
    let (b, o, t) = (
        git.repo.flatten(base, &spec)?,
        git.repo.flatten(ours, &spec)?,
        git.repo.flatten(theirs, &spec)?,
    );
    let with_attrs;
    let settings = if settings.renormalize {
        with_attrs = Settings {
            attrs: Some(merged_attributes(git, [&b, &o, &t])?),
            ..settings.clone()
        };
        &with_attrs
    } else {
        settings
    };
    let paths: BTreeSet<&Vec<u8>> = b.keys().chain(o.keys()).chain(t.keys()).collect();
    let mut out = Merge {
        paths: BTreeMap::new(),
        line_merged: BTreeSet::new(),
        updates: BTreeMap::new(),
        trivial: true,
    };
    if let Some(cfg) = &settings.renames {
        let plan = super::treerename::plan(git, [&b, &o, &t], labels, settings, cfg)?;
        if !plan.paths.is_empty() {
            out.trivial = false;
        }
        out.paths = plan.paths;
        out.line_merged = plan.line_merged;
        out.updates = plan.updates;
    }
    for path in paths {
        if out.paths.contains_key(path) {
            continue;
        }
        let (pb, po, pt) = (b.get(path), o.get(path), t.get(path));
        out.trivial &=
            (po == pt && po.is_some()) || (po == pb && pt.is_some()) || (pt == pb && po.is_some());
        let resolved = if po == pt {
            Resolved::Take(po.copied())
        } else if po == pb {
            Resolved::Take(pt.copied())
        } else if pt == pb {
            Resolved::Take(po.copied())
        } else {
            match (po, pt) {
                (Some(o), Some(t)) => {
                    let mut merged = false;
                    let at = Both {
                        path,
                        labels,
                        settings,
                    };
                    let r = both_present(git, pb, o, t, &at, &mut merged)?;
                    if merged {
                        out.line_merged.insert(path.clone());
                    }
                    r
                }
                (Some(o), None) if unchanged(git, settings, path, pb, o)? => Resolved::Take(None),
                (None, Some(t)) if unchanged(git, settings, path, pb, t)? => Resolved::Take(None),
                (Some(o), None) => Resolved::Conflict(Conflict {
                    base: pb.copied(),
                    ours: Some(*o),
                    theirs: None,
                    worktree: Worktree::Keep,
                    kind: Conflicting::ModifyDelete {
                        ours_deleted: false,
                    },
                    moved_from: None,
                    notes: Vec::new(),
                }),
                (None, Some(t)) => Resolved::Conflict(Conflict {
                    base: pb.copied(),
                    ours: None,
                    theirs: Some(*t),
                    worktree: Worktree::Write {
                        mode: t.mode,
                        bytes: git.repo.blob(&t.id)?,
                    },
                    kind: Conflicting::ModifyDelete { ours_deleted: true },
                    moved_from: None,
                    notes: Vec::new(),
                }),
                (None, None) => Resolved::Take(None),
            }
        };
        out.paths.insert(path.clone(), resolved);
    }
    match clash {
        Clash::MoveAside => move_files_aside(git, &mut out, [&b, &o, &t], labels)?,
        Clash::Refuse => refuse_file_folder_clashes(&out)?,
        Clash::Octopus => leave_clashes(&mut out, [&b, &o, &t])?,
    }
    Ok(out)
}

/// The tree `AUTO_MERGE` records: the merge as written to the work tree, conflict markers included.
pub(super) fn result_tree(git: &GitHome, merge: &Merge) -> Result<ObjectId> {
    let mut leaves = BTreeMap::new();
    for (path, resolved) in &merge.paths {
        let entry = match resolved {
            Resolved::Take(e) => *e,
            Resolved::Conflict(c) => match &c.worktree {
                Worktree::Write { mode, bytes } => Some(Entry {
                    mode: *mode,
                    id: git.repo.objects().write(Kind::Blob, bytes)?,
                }),
                Worktree::Keep => c.ours.or(c.theirs),
                Worktree::Absent => None,
            },
        };
        if let Some(e) = entry {
            leaves.insert(path.clone(), e);
        }
    }
    write_leaves(git, &leaves)
}

fn kept(r: &Resolved) -> bool {
    match r {
        Resolved::Take(e) => e.is_some(),
        Resolved::Conflict(_) => true,
    }
}

/// A path that ends as a file while another ends below it as a folder cannot be written; git resolves those with
/// renames, which pyn does not do yet.
fn refuse_file_folder_clashes(merge: &Merge) -> Result<()> {
    let live: BTreeSet<&[u8]> = merge
        .paths
        .iter()
        .filter(|(_, r)| kept(r))
        .map(|(p, _)| p.as_slice())
        .collect();
    for path in &live {
        let folders = path
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == b'/')
            .filter_map(|(i, _)| path.get(..i));
        for folder in folders {
            if live.contains(folder) {
                bail!(
                    "'{}' is a file on one side and a folder on the other; pyn cannot merge that yet, and nothing was changed",
                    String::from_utf8_lossy(folder)
                );
            }
        }
    }
    Ok(())
}

pub(super) type Leaves = BTreeMap<Vec<u8>, Entry>;

fn below(path: &[u8], folder: &[u8]) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.first() == Some(&b'/'))
}

/// A file that one side added where the other added a folder: the file stays, the folder's paths are left unmerged
/// (stage 3 when theirs has the folder, stage 2 when ours has it) and out of the work tree.
fn leave_clashes(out: &mut Merge, [b, o, t]: [&Leaves; 3]) -> Result<()> {
    let live: Vec<Vec<u8>> = out
        .paths
        .iter()
        .filter(|(_, r)| kept(r))
        .map(|(p, _)| p.clone())
        .collect();
    let files: BTreeSet<&Vec<u8>> = live
        .iter()
        .filter(|f| live.iter().any(|p| below(p, f)))
        .collect();
    for file in files {
        let has_folder = |m: &Leaves| m.keys().any(|k| below(k, file));
        let ours_file = o.contains_key(file) && !t.contains_key(file) && has_folder(t);
        let theirs_file = t.contains_key(file) && !o.contains_key(file) && has_folder(o);
        let fresh = !b.contains_key(file) && !has_folder(b);
        if !fresh || !(ours_file ^ theirs_file) || has_folder(if ours_file { o } else { t }) {
            bail!(
                "'{}' is a file on one side and a folder on the other; pyn cannot merge that yet, and nothing was changed",
                String::from_utf8_lossy(file)
            );
        }
        let (folder_side, ours_has) = if ours_file { (t, false) } else { (o, true) };
        for path in live.iter().filter(|p| below(p, file)) {
            let entry = folder_side.get(path).copied();
            out.paths.insert(
                path.clone(),
                Resolved::Conflict(Conflict {
                    base: None,
                    ours: entry.filter(|_| ours_has),
                    theirs: entry.filter(|_| !ours_has),
                    worktree: Worktree::Absent,
                    kind: Conflicting::FileDirectory,
                    moved_from: None,
                    notes: Vec::new(),
                }),
            );
        }
        out.trivial = false;
    }
    Ok(())
}

/// Moves each file that a folder shares its path with to `<path>~<side>` (`_<n>` while taken), as `ort` does.
fn move_files_aside(
    git: &GitHome,
    out: &mut Merge,
    [b, o, t]: [&Leaves; 3],
    labels: &Labels,
) -> Result<()> {
    let live: BTreeSet<Vec<u8>> = out
        .paths
        .iter()
        .filter(|(_, r)| kept(r))
        .map(|(p, _)| p.clone())
        .collect();
    let clashing: BTreeSet<&[u8]> = live
        .iter()
        .flat_map(|p| {
            let folders = p.iter().enumerate().filter(|(_, c)| **c == b'/');
            folders.filter_map(|(i, _)| p.get(..i)).collect::<Vec<_>>()
        })
        .filter(|f| live.contains(*f))
        .collect();
    let clashing: Vec<Vec<u8>> = clashing.into_iter().map(<[u8]>::to_vec).collect();
    let mut taken: BTreeSet<Vec<u8>> = b.keys().chain(o.keys()).chain(t.keys()).cloned().collect();
    for path in clashing {
        let (entry, label) = match (o.get(&path), t.get(&path)) {
            (Some(e), None) => (*e, labels.ours),
            (None, Some(e)) => (*e, labels.theirs),
            _ => bail!(
                "'{}' is a file and a folder in the merge; pyn cannot merge that yet, and nothing was changed",
                String::from_utf8_lossy(&path)
            ),
        };
        if entry.mode == FileMode::Gitlink {
            bail!(
                "'{}' is a submodule meeting a folder; pyn cannot merge that yet, and nothing was changed",
                String::from_utf8_lossy(&path)
            );
        }
        let moved = unique_name(&path, label, &taken);
        taken.insert(moved.clone());
        let ours_side = o.contains_key(&path);
        let kind = match out.paths.get(&path) {
            Some(Resolved::Conflict(c)) => c.kind,
            _ => Conflicting::FileDirectory,
        };
        let conflict = Conflict {
            base: b.get(&path).copied(),
            ours: ours_side.then_some(entry),
            theirs: (!ours_side).then_some(entry),
            worktree: Worktree::Write {
                mode: entry.mode,
                bytes: git.repo.blob(&entry.id)?,
            },
            kind,
            moved_from: Some(path.clone()),
            notes: Vec::new(),
        };
        out.paths.insert(path, Resolved::Take(None));
        out.paths.insert(moved, Resolved::Conflict(conflict));
        out.trivial = false;
    }
    Ok(())
}

fn unique_name(path: &[u8], label: &str, taken: &BTreeSet<Vec<u8>>) -> Vec<u8> {
    let mut base = path.to_vec();
    base.push(b'~');
    base.extend(label.bytes().map(|c| if c == b'/' { b'_' } else { c }));
    let used = |name: &[u8]| {
        taken.iter().any(|k| {
            k == name
                || k.strip_prefix(name)
                    .is_some_and(|r| r.first() == Some(&b'/'))
        })
    };
    let mut name = base.clone();
    let mut n = 0;
    while used(&name) {
        name = base.clone();
        name.extend(format!("_{n}").bytes());
        n += 1;
    }
    name
}
