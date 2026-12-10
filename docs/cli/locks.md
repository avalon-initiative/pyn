---
title: "pyn locks"
description: "List live locks in the repository, with --mine yours in every repository, or with --all those across an owner's repositories (--repo then takes a repository name to narrow to)."
audience: user
---

# pyn locks

List live locks in the repository, with --mine yours in every repository, or with --all those across an owner's repositories (--repo then takes a repository name to narrow to).

In a git repository this lists the Git LFS locks of the remote, with `--mine` only yours there; `--watch` needs a pyn server. `--repo` or `PYN_REPO` lists that repository on a pyn server instead.

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Shared and exclusive paths](../concepts/shared-and-exclusive.md), [Lock events](../concepts/events/locks.md#lock-events), [Git LFS](../concepts/git/lfs.md).

## Usage

```text
pyn locks [OPTIONS]
```

## Options

- `--mine`
- `--all`: Every repository of a user or organization that you can read.
- `--owner <OWNER>`: The user or organization; by default the current repository's owner, or you.
- `--holder <HOLDER>`: Only locks this account holds.
- `--expiring[ <WITHIN>]`: Only leases ending within this long (30m, 4h, 2d, 1w); alone, within the server's expiry warning lead.
- `--older-than <AGE>`: Only locks held at least this long (30m, 4h, 2d, 1w).
- `--watch`: Keep running and print a line per lock change (with --json, one document per line).
- `--after <CURSOR>`: With --watch, resume after this cursor (a `cursor` from an earlier line) instead of starting now.
- `--interval <SECONDS>`: With --watch, seconds between polls when the server has no change stream. Default: `2`.
