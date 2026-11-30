---
title: "pyn ls-tree"
description: "List the contents of a tree object (a git repository only)."
audience: user
---

# pyn ls-tree

List the contents of a tree object (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn ls-tree [OPTIONS] <TREE_ISH> [PATHS]...
```

## Arguments

- `<TREE_ISH>`: A commit, tag, tree or `<rev>:<path>`.
- `[<PATHS>...]`: Paths to limit the listing to; a trailing `/` lists a folder's contents.

## Options

- `-d`: Show only the tree entries, not the files in them.
- `-r`: Go into subtrees.
- `-t`: Show tree entries even when going into them.
- `-l, --long`: Show the size of each file.
- `-z`: End each line with a NUL and do not quote names.
- `--name-only`: Show only the names.
- `--object-only`: Show only the object ids.
- `--full-name`: Show paths from the repository root, not from the current folder.
- `--full-tree`: List from the repository root whatever the current folder, and take paths from the root.
- `--abbrev[=<ABBREV>]`: Abbreviate object ids to at least this many digits (7 if omitted).
