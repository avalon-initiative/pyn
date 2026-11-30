---
title: "pyn rebase"
description: "Reapply the current branch's commits on top of another base (a git repository only)."
audience: user
---

# pyn rebase

Reapply the current branch's commits on top of another base (a git repository only).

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
- `--no-autosquash`
- `--no-rebase-merges`
- `--no-update-refs`
- `-i, --interactive`: Edit the list of commits (`pick`, `reword`, `edit`, `squash`, `fixup`, `drop`, `exec`, `label`, `reset`, `merge`, `update-ref`) before replaying them.
- `-r, --rebase-merges[=<MODE>]`: Recreate merge commits instead of flattening them; `=rebase-cousins` also rebases branches that do not start at the upstream.
- `--root`: Replay every commit down to the root; the first positional argument is then the branch.
- `-x, --exec <CMD>`: Run this command after every commit that is made (repeatable).
- `-s, --strategy <STRATEGY>`: The merge strategy for the replayed commits (a git repository only): `ort` or `recursive`.
- `-X, --strategy-option <OPTION>`: An option for the merge, such as `ours` or `theirs` (a git repository only).
- `--autosquash`: With `-i`, move `fixup!` and `squash!` commits under the commit they name.
- `--fork-point`: Take the commits to replay from where the upstream was in its reflog (the default without an upstream argument).
- `--update-refs`: Move the other branches that point into the replayed commits.
- `--no-verify`: Do not run the `pre-rebase` hook.
- `--verify`
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
