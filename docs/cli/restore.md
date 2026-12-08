---
title: "pyn restore"
description: "Make an older revision the new head (needs the lock and the restore permission, asks for confirmation), or with --staged take paths out of the staged changes."
audience: user
---

# pyn restore

Make an older revision the new head (needs the lock and the restore permission, asks for confirmation), or with --staged take paths out of the staged changes.

On a pyn server only an exclusive file can be restored to an older revision; for a shared file, `pyn checkout <commit> -- <path>` brings the old content back to commit again. In a git repository this follows `git restore`.

See also: [Commits, snapshots and diff](../concepts/commits.md).

## Usage

```text
pyn restore [OPTIONS] [ARGS]...
```

## Arguments

- `[<ARGS>...]`: A path and its older revision (or use --source), or with --staged the paths to unstage.

## Options

- `--pathspec-from-file <FILE>`: Read the pathspecs from this file (`-` for standard input) instead of the command line, one per line.
- `--pathspec-file-nul`: Separate the pathspecs in that file with NUL and read them as written, without quoting.
- `-s, --source <SOURCE>`: The older revision to restore from, as in `git restore --source`; with --staged on a git repository, a commit.
- `-S, --staged`: Unstage the paths instead: put the staged changes back to the last commit.
- `-W, --worktree`: Restore the work tree files (with --staged, both); a git repository only.
- `--ours`: Take the current branch's version of unmerged paths (a git repository only).
- `--theirs`: Take the merged-in version of unmerged paths (a git repository only).
- `--merge`: Recreate the conflicted merge of unmerged paths (a git repository only).
- `--ignore-skip-worktree-bits`: Restore paths outside the sparse-checkout patterns too (a git repository only).
- `-p, --patch`: Choose the hunks to restore, one at a time (a git repository only).
- `-m, --message <MESSAGE>`
- `--yes`: Skip the typed confirmation.
