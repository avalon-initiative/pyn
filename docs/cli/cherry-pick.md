---
title: "pyn cherry-pick"
description: "Apply the changes of existing commits as new commits on the current branch."
audience: user
---

# pyn cherry-pick

Apply the changes of existing commits as new commits on the current branch.

See also: [Cherry-pick, revert and rebase](../concepts/git/rebase.md).

## Usage

```text
pyn cherry-pick [OPTIONS] [COMMITS]...
```

## Arguments

- `[<COMMITS>...]`: Commits, or ranges `<a>..<b>` (the commits after `a` up to `b`), applied oldest first. A workspace names them by hash, `HEAD~N` or branch.

## Options

- `-n, --no-commit`: Git repository: apply the changes to the index and work tree without committing.
- `-x`: Add a line `(cherry picked from commit <id>)` to the message.
- `-s, --signoff`: Git repository: add a `Signed-off-by:` line for the committer.
- `-m, --mainline <PARENT>`: Git repository: the parent (1, 2, ...) a merge commit is picked relative to.
- `--no-edit`: Keep the message and do not open the editor.
- `--strategy <STRATEGY>`: Git repository: the merge strategy, `ort` or `recursive`.
- `-X, --strategy-option <OPTION>`: Git repository: an option for the merge, such as `ours` or `theirs`.
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
- `--continue`: Commit what was resolved and go on with the remaining commits.
- `--abort`: Give up and put everything back as it was before the first commit.
- `--skip`: Drop the commit that stopped on conflicts and go on with the rest.
- `--quit`: Git repository: forget the operation in progress, keeping the files as they are.
- `--allow-empty`: Keep a commit that was empty to begin with, instead of stopping at it.
- `--keep-redundant-commits`: Keep a commit that changes nothing here, and one that was empty to begin with.
- `--empty <MODE>`: What to do with a commit that changes nothing here: `stop` (the default), `drop`, or `keep`. Values: `drop`, `keep`, `stop`.
