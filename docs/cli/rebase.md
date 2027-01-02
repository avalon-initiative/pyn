---
title: "pyn rebase"
description: "Reapply the current branch's commits on top of another base."
audience: user
---

# pyn rebase

Reapply the current branch's commits on top of another base.

On a pyn server only unpublished local commits are rewritten, so published history never changes. A workspace cloned with `--no-local-store` has none to rebase.

See also: [Cherry-pick, revert and rebase](../concepts/git/rebase.md).

## Usage

```text
pyn rebase [OPTIONS] [UPSTREAM] [BRANCH]
```

## Arguments

- `[<UPSTREAM>]`: The commit the current branch is compared with: the commits after it are replayed. Default: the branch's upstream.
- `[<BRANCH>]`: Switch to this branch first, then rebase it.

## Options

- `--onto <NEWBASE>`: Replay onto this commit instead of the upstream.
- `--continue`: Commit what was resolved and go on with the remaining commits.
- `--edit-todo`: Edit the instruction sheet of the rebase in progress.
- `--abort`: Give up and put the branch and the files back as they were before the rebase.
- `--skip`: Drop the commit that stopped on conflicts and go on with the rest.
- `--quit`: Forget the rebase in progress, leaving `HEAD` and the files as they are.
- `--autostash`: Stash local changes before the rebase and apply them after it.
- `--no-autostash`
- `-f, --no-ff`: Replay every commit, even those that would fast-forward. Also `--force-rebase`.
- `--ff`: Also `--no-force-rebase`.
- `-q, --quiet`
- `--no-fork-point`
- `--no-keep-empty`: Leave out the commits that were empty to begin with.
- `--no-autosquash`
- `--no-rebase-merges`
- `--no-update-refs`
- `-i, --interactive`: Edit the list of commits (`pick`, `reword`, `edit`, `squash`, `fixup`, `drop`, `exec`, `label`, `reset`, `merge`, `update-ref`) before replaying them. A pyn server workspace also takes `break`, and not `label`, `reset`, `merge` or `update-ref`.
- `-r, --rebase-merges[=<MODE>]`: Recreate merge commits instead of flattening them; `=rebase-cousins` also rebases branches that do not start at the upstream (a git repository only).
- `--root`: Replay every commit down to the root; the first positional argument is then the branch (a git repository only).
- `-x, --exec <CMD>`: Run this command after every commit that is made (repeatable).
- `-s, --strategy <STRATEGY>`: The merge strategy for the replayed commits (a git repository only): `ort` or `recursive`.
- `-X, --strategy-option <OPTION>`: An option for the merge, such as `ours` or `theirs` (a git repository only).
- `--autosquash`: With `-i`, move `fixup!` and `squash!` commits under the commit they name.
- `--fork-point`: Take the commits to replay from where the upstream was in its reflog (the default without an upstream argument; a git repository only).
- `--update-refs`: Move the other branches that point into the replayed commits (a git repository only).
- `--no-verify`: Do not run the `pre-rebase` hook.
- `--verify`
- `--empty <MODE>`: What to do with a commit that becomes empty: `drop`, `keep`, or `stop`. The default is `stop` with `-i`, `keep` with `--exec`, else `drop`.
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
