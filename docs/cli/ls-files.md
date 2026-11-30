---
title: "pyn ls-files"
description: "Show the files in the index and the work tree (a git repository only)."
audience: user
---

# pyn ls-files

Show the files in the index and the work tree (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn ls-files [OPTIONS] [PATHS]...
```

## Arguments

- `[<PATHS>...]`: Files and folders to limit the listing to; `*` and `?` are patterns.

## Options

- `-c, --cached`: Show tracked files (the default).
- `-d, --deleted`: Show tracked files that are missing from the work tree.
- `-m, --modified`: Show tracked files that differ from the index, deleted ones included.
- `-o, --others`: Show files in the work tree that are not tracked.
- `-s, --stage`: Show mode, object id and stage number with each file.
- `-u, --unmerged`: Show only files with unresolved conflicts, with their stages.
- `-i, --ignored`: Show only the ignored files (needs --exclude-standard with -o or -c).
- `--exclude-standard`: Hide files the standard ignore rules hide (with -o), or select them (with -i).
- `-t`: Show a status letter with each file: H tracked, S skipped by sparse checkout, M unmerged, R deleted, C changed, ? other.
- `-v`: Like -t, with a lowercase letter for files marked assume-unchanged.
- `--sparse`: Accepted: pyn always has the full index.
- `--full-name`: Show paths from the repository root, not from the current folder.
- `--error-unmatch`: Exit with 1 if a path names no tracked file.
- `--eol`: Show the line endings of the index and work tree copy, and the text attributes, before each name.
- `-z`: End each line with a NUL and do not quote names.
