---
title: "pyn locks"
description: "List live locks in the repository, or with --mine yours in every repository."
audience: user
---

# pyn locks

List live locks in the repository, or with --mine yours in every repository.

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Shared and exclusive paths](../concepts/shared-and-exclusive.md), [Lock events](../concepts/events.md#lock-events).

## Usage

```text
pyn locks [OPTIONS]
```

## Options

- `--mine`
- `--watch`: Keep running and print a line per lock change (with --json, one document per line).
- `--after <CURSOR>`: With --watch, resume after this cursor (a `cursor` from an earlier line) instead of starting now.
- `--interval <SECONDS>`: With --watch, seconds between polls when the server has no change stream. Default: `2`.
