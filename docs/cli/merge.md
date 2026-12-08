---
title: "pyn merge"
description: "Merge a branch into the current branch."
audience: user
---

# pyn merge

Merge a branch into the current branch.

On a pyn server, `-m`, `--no-ff`, `--ff-only`, `--no-commit`, `--preview`, `--abort` and `--continue` apply; the strategy, squash, signing, editor, diffstat and progress options, `--quit` and most others are refused there.

See also: [Merging](../concepts/merging.md), [Merging on a git home](../concepts/git/merge.md).

## Usage

```text
pyn merge [OPTIONS] [SOURCE] [MORE_SOURCES]...
```

## Arguments

- `[<SOURCE>]`: The branch, or commit, to merge into the current branch.
- `[<MORE_SOURCES>...]`: More branches or commits merged together with the first, as one octopus merge (a git repository only).

## Options

- `-m, --message <MESSAGE>`: The merge commit's message; repeat for more paragraphs.
- `--no-message`: Forget the `-m` and `-F` text given so far; with some given, the message is then empty and the merge stops.
- `--no-ff`: Make a merge commit even when the branch could fast-forward.
- `--ff-only`: Refuse to merge unless the branch can fast-forward.
- `--ff`: Fast-forward when possible, whatever `merge.ff` says (a git repository only).
- `--no-commit`: Perform the merge but stop before committing it.
- `--commit`: Commit the merge (the default; a git repository only).
- `--squash`: Put the merged changes in the index and work tree without a commit or a merge record (a git repository only).
- `--no-squash`: Make the usual merge (the default).
- `--abort`: Give up a merge in progress and put the files back.
- `--continue`: Conclude a merge in progress, as `pyn commit` does.
- `--preview`: Show what would merge and what would conflict, and change nothing (a pyn server only).
- `--stat`: Print the diffstat after the merge (git's default; `merge.stat` turns it off).
- `-n, --no-stat`: Print no diffstat after the merge.
- `-s, --strategy <STRATEGY>`: The merge strategy (a git repository only): ort, recursive, resolve, octopus, ours or subtree.
- `--no-strategy`: Accepted; git keeps the strategies named before it (a git repository only).
- `-X, --strategy-option <OPTION>`: An option for the strategy, such as `ours` or `theirs` (a git repository only).
- `--no-strategy-option`: Forget the strategy options given so far (a git repository only).
- `-e, --edit`: Edit the merge message in the editor (a git repository only); the default for an interactive merge without `-m`.
- `--no-edit`: Accept the merge message without opening the editor.
- `--no-verify`: Skip the `pre-merge-commit` and `commit-msg` hooks (a git repository only).
- `--verify`: Run those hooks (the default).
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
- `--signoff`: Add a `Signed-off-by` trailer to the merge commit (a git repository only).
- `--no-signoff`: Add no trailer (the default).
- `--log[=<N>]`: Add at most `<n>` shortlog entries of the merged commits to the message (a git repository only).
- `--no-log`: Add no shortlog.
- `-F, --file <FILE>`: Read the merge message from a file; repeatable, ordered with `-m` (a git repository only).
- `--cleanup <MODE>`: How the message is cleaned up: strip, whitespace, verbatim, scissors or default (a git repository only).
- `--no-cleanup`: Use the default cleanup again (a git repository only).
- `--rerere-autoupdate`: Accepted; pyn has no rerere, so nothing is staged for it (a git repository only).
- `--no-rerere-autoupdate`: Do not stage rerere resolutions (the default).
- `--overwrite-ignore`: Let a fast-forward overwrite an ignored file in its way (the default).
- `--no-overwrite-ignore`: Refuse a fast-forward that would overwrite an ignored file.
- `--into-name <NAME>`: Name the branch merged into in the message instead of the real one (a git repository only).
- `--no-into-name`: Name the real branch again (a git repository only).
- `--allow-unrelated-histories`: Merge histories that share no commit (a git repository only).
- `--no-allow-unrelated-histories`: Refuse unrelated histories (the default).
- `--autostash`: Stash local changes before the merge and apply them after (a git repository only).
- `--no-autostash`: Do not stash (the default, unless `merge.autoStash` says so).
- `--verify-signatures`: Require a valid signature on the merged commit (a git repository only).
- `--no-verify-signatures`: Do not check signatures (the default, unless `merge.verifySignatures` says so).
- `--quit`: Forget a merge in progress without touching the index or work tree (a git repository only).
- `-q, --quiet`: Print fewer messages (a git repository only).
- `-v, --verbose`: Print more messages; accepted, there are none more (a git repository only).
- `--progress`: Accepted for compatibility; pyn prints no progress meter.
- `--no-progress`: Accepted for compatibility.
