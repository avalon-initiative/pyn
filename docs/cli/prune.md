---
title: "pyn prune"
description: "Remove unreachable loose objects (a git repository only)."
audience: user
---

# pyn prune

Remove unreachable loose objects (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn prune [OPTIONS] [HEADS]...
```

## Arguments

- `[<HEADS>...]`: Also keep what these objects reach.

## Options

- `-n, --dry-run`: List what would be removed and remove nothing.
- `-v, --verbose`: List what is removed.
- `--expire <EXPIRE>`: Only remove objects older than this (`now`, `never`, a date, `2.weeks.ago`).
- `--progress`: Accepted; progress is never shown.
