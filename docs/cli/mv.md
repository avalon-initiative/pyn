---
title: "pyn mv"
description: "Rename or move files and folders; on a pyn server the move is staged as a deletion and an addition."
audience: user
---

# pyn mv

Rename or move files and folders; on a pyn server the move is staged as a deletion and an addition.

See also: [Staging](../concepts/workspace.md#staging).

## Usage

```text
pyn mv [OPTIONS] <PATHS> <PATHS>...
```

## Arguments

- `<PATHS>...`: One or more sources, then the destination: a new name, or an existing folder to move them into.

## Options

- `-f, --force`: Overwrite a file that is in the way.
- `-n, --dry-run`: Show what would be renamed without renaming it.
- `-k`: Skip a source or destination that cannot be moved instead of stopping.
- `-v, --verbose`
