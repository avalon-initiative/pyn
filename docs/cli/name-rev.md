---
title: "pyn name-rev"
description: "Name a commit relative to the refs that reach it (a git repository only)."
audience: user
---

# pyn name-rev

Name a commit relative to the refs that reach it (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn name-rev [OPTIONS] [COMMITS]...
```

## Arguments

- `[<COMMITS>...]`: Commits to name.

## Options

- `--tags`: Use only tags to name commits.
- `--name-only`: Print only the name.
- `--no-undefined`: Fail when a commit has no name.
- `--always`: Print an abbreviated commit id for a commit that has no name.
