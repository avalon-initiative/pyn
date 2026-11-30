---
title: "pyn am"
description: "Apply patch emails from a mailbox and commit them (a git repository only)."
audience: user
---

# pyn am

Apply patch emails from a mailbox and commit them (a git repository only).

See also: [Patches and hooks](../concepts/git/patches-and-hooks.md).

## Usage

```text
pyn am [OPTIONS] [MBOX]...
```

## Arguments

- `[<MBOX>...]`: Mailbox files, standard input if none.

## Options

- `-r, --continue`: Carry on after resolving a stopped patch and staging the result.
- `--skip`: Leave the current patch out and carry on with the next.
- `--abort`: Stop, restoring the branch to where it was before the session.
- `--quit`: Stop, keeping `HEAD` and the index as they are.
- `--show-current-patch[=<FORMAT>]`: Print the patch being applied (`raw`, the whole email, is the default; `diff` is the patch only).
- `-s, --signoff`: Add a `Signed-off-by` trailer for the committer.
- `-3, --3way`: Fall back on a three-way merge when a patch does not apply.
- `--no-3way`: Do not fall back on a three-way merge.
- `-q, --quiet`: Print less.
- `-n, --no-verify`: Skip the `applypatch-msg` and `pre-applypatch` hooks.
- `--whitespace <ACTION>`: Whitespace errors in added lines: `warn` (the default) or `nowarn`.
- `-S, --gpg-sign[=<KEYID>]`: Sign the commits with `user.signingkey` or the given key id (git repository only).
- `--no-gpg-sign`: Do not sign, whatever `commit.gpgsign` says (git repository only).
