---
title: "pyn apply"
description: "Apply a patch to the files and optionally the index (a git repository only)."
audience: user
---

# pyn apply

Apply a patch to the files and optionally the index (a git repository only).

See also: [Patches and hooks](../concepts/git/patches-and-hooks.md).

## Usage

```text
pyn apply [OPTIONS] [PATCHES]...
```

## Arguments

- `[<PATCHES>...]`: Patch files, `-` for standard input (standard input if omitted).

## Options

- `--stat`: Show a diffstat of the patch instead of applying it.
- `--numstat`: Show added and deleted line counts per file instead of applying.
- `--summary`: Show creations, deletions, renames and mode changes instead of applying.
- `--check`: Check that the patch applies and change nothing.
- `--apply`: Apply, also when `--stat`, `--numstat`, `--summary` or `--check` is given.
- `--index`: Apply to the index and the work tree, which must match the index.
- `--cached`: Apply to the index only.
- `-R, --reverse`: Apply the patch in reverse.
- `-p <N>`: Leading path components to remove from file names (1 if omitted).
- `-3, --3way`: Fall back on a three-way merge for files that do not apply.
- `--whitespace <ACTION>`: What to do about whitespace errors in added lines: `nowarn`, `warn` (the default), `fix` (or `strip`), `error` or `error-all`.
- `--allow-empty`: Do not fail when the input has no patch.
