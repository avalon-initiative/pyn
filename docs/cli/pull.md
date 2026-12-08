---
title: "pyn pull"
description: "Fetch, then merge the result into the current branch."
audience: user
---

# pyn pull

Fetch, then merge the result into the current branch.

On a pyn server it takes no repository or refspec, and of the options only `--rebase`, `--no-rebase`, `--abort`, `--continue` and `--skip`. A workspace cloned with `--no-local-store` only updates its files.

See also: [Pull, clone and push](../concepts/git/pull-clone-push.md).

## Usage

```text
pyn pull [OPTIONS] [REPOSITORY] [REFSPECS]...
```

## Arguments

- `[<REPOSITORY>]`: A remote name or a URL; the default is the current branch's remote, else `origin`.
- `[<REFSPECS>...]`: What to fetch, as `pyn fetch` takes it; the merged refs are the ones fetched for merging.

## Options

- `-v, --verbose`
- `-q, --quiet`
- `--progress`
- `--no-progress`
- `--dry-run`: Fetch only; the merge is not run.
- `-a, --append`
- `-p, --prune`
- `--no-prune`
- `-t, --tags`
- `--no-tags`
- `-f, --force`
- `--ff`: Fast-forward when possible, else merge.
- `--no-ff`: Always make a merge commit.
- `--ff-only`: Fail unless the branch can fast-forward.
- `--commit`
- `--no-commit`: Merge but stop before committing.
- `--no-edit`: Take the merge message without opening the editor.
- `--edit`
- `-r, --rebase[=<false|true|merges|interactive>]`
- `--no-rebase`: Merge instead of rebasing, whatever the configuration says.
- `--all`
- `--abort`: Give up a pull that stopped on conflicts.
- `--continue`: Conclude a pull that stopped on conflicts, as `pyn commit` does.
- `--skip`: Drop the commit a rebase stopped on.
- `--squash`: Merge the result into the index and work tree without a commit.
- `--no-squash`
- `-s, --strategy <STRATEGY>`: The merge strategy: ort, recursive, resolve, octopus, ours or subtree.
- `--no-strategy`: Accepted; git keeps the strategies named before it.
- `-X, --strategy-option <OPTION>`: An option for the merge strategy, such as `ours` or `theirs`.
- `--no-strategy-option`
- `--autostash`: Stash local changes before the merge or rebase and apply them after.
- `--no-autostash`
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
- `--signoff`: Add a `Signed-off-by` trailer to the merge commit.
- `--no-signoff`
- `--log[=<N>]`: Add at most N shortlog entries of the merged commits to the message.
- `--no-log`
- `--cleanup <MODE>`: How the message is cleaned up: strip, whitespace, verbatim, scissors or default.
- `--no-cleanup`
- `--verify-signatures`: Require a valid signature on the merged commit.
- `--no-verify-signatures`
- `--no-verify`: Skip the `pre-merge-commit` and `commit-msg` hooks of the merge.
- `--verify`
- `--stat`
- `-n, --no-stat`
- `--recurse-submodules[=<MODE>]`: Fetch in the checked-out submodules (`yes`, `on-demand` or `no`), and with `yes` update them to the merged result.
- `--no-recurse-submodules`
- `--allow-unrelated-histories`: Merge histories that share no commit.
- `--no-allow-unrelated-histories`
