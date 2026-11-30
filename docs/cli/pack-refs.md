---
title: "pyn pack-refs"
description: "Pack loose refs into one file (a git repository only)."
audience: user
---

# pyn pack-refs

Pack loose refs into one file (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn pack-refs [OPTIONS]
```

## Options

- `--all`: Pack every ref, not only tags and refs that are already packed.
- `--no-prune`: Pack the refs but keep the loose files.
- `--prune`: Remove loose files after packing (the default).
- `--include <INCLUDE>`: Pack the refs matching this pattern too (repeatable); replaces the default of tags.
- `--exclude <EXCLUDE>`: Leave the refs matching this pattern loose (repeatable).
