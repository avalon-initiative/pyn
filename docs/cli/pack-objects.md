---
title: "pyn pack-objects"
description: "Write a pack of the listed objects (a git repository only)."
audience: user
---

# pyn pack-objects

Write a pack of the listed objects (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn pack-objects [OPTIONS] [BASE_NAME]
```

## Arguments

- `[<BASE_NAME>]`: Where to write `<base-name>-<hash>.pack` and `.idx` (omit with `--stdout`).

## Options

- `--stdout`: Write the pack to standard output.
- `--revs`: Read revisions from standard input and pack what they reach.
- `--all`: With `--revs`, start from every ref.
- `--incremental`: Leave out objects that are already packed.
- `--local`: Leave out objects borrowed from alternates.
- `-q, --quiet`
- `--thin`: Accepted; the pack holds whole objects or offset deltas only.
- `--delta-base-offset`
- `--no-reuse-delta`
- `--no-reuse-object`
- `--window <WINDOW>`
- `--depth <DEPTH>`
