---
title: "pyn clean"
description: "Remove untracked files from the work tree (a git repository only)."
audience: user
---

# pyn clean

Remove untracked files from the work tree (a git repository only).

See also: [Ignored files, attributes and pathspecs](../concepts/git/files.md).

## Usage

```text
pyn clean [OPTIONS] [PATHS]...
```

## Arguments

- `[<PATHS>...]`: Limit the clean to these files and folders; a name with `*`, `?` or `[` is a glob.

## Options

- `-n, --dry-run`: Show what would be removed without removing it.
- `-f, --force`: Required unless `-n` is given (`clean.requireForce`); twice also removes nested repositories.
- `-d`: Remove untracked folders too.
- `-x`: Remove ignored files too.
- `-X`: Remove only ignored files.
- `-i, --interactive`: Choose what to remove from a menu.
- `-q, --quiet`
- `-e, --exclude <PATTERN>`: Treat the pattern as an ignore rule for this run.
