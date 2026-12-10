---
title: "pyn unlock"
description: "Give up your locks without committing; with --force, remove someone else's (needs force_unlock, and on a pyn server a reason). With --force --all, remove the locks the filters select across an owner's repositories, after confirming."
audience: user
---

# pyn unlock

Give up your locks without committing; with --force, remove someone else's (needs force_unlock, and on a pyn server a reason). With --force --all, remove the locks the filters select across an owner's repositories, after confirming.

In a git repository this removes a Git LFS lock; `--repo` or `PYN_REPO` unlocks on a pyn server instead.

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Shared and exclusive paths](../concepts/shared-and-exclusive.md).

## Usage

```text
pyn unlock [OPTIONS] [PATHS]...
```

## Arguments

- `[<PATHS>...]`

## Options

- `--force`: Remove another user's lock instead of giving up your own.
- `--reason <REASON>`: Why the lock is removed; recorded in the audit log. A pyn server needs it with --force.
- `--all`: Every repository of a user or organization where you hold force_unlock; --repo then takes a name.
- `--owner <OWNER>`: The user or organization; by default the current repository's owner, or you.
- `--holder <HOLDER>`: Only locks this account holds.
- `--expiring[ <WITHIN>]`: Only leases ending within this long (30m, 4h, 2d, 1w); alone, within the server's expiry warning lead.
- `--older-than <AGE>`: Only locks held at least this long (30m, 4h, 2d, 1w).
- `--yes`: With --all, remove without asking.
