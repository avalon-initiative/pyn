---
title: "pyn unlock"
description: "Give up your locks without committing; with --force, remove someone else's (needs force_unlock and a reason)."
audience: user
---

# pyn unlock

Give up your locks without committing; with --force, remove someone else's (needs force_unlock and a reason).

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Shared and exclusive paths](../concepts/shared-and-exclusive.md).

## Usage

```text
pyn unlock [OPTIONS] <PATHS>...
```

## Arguments

- `<PATHS>...`

## Options

- `--force`: Remove another user's lock instead of giving up your own.
- `--reason <REASON>`: Why the lock is removed; recorded in the audit log.
