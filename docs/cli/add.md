---
title: "pyn add"
description: "Stage changes for the next commit: paths, folders or `.`. An exclusive path needs your lock only to publish."
audience: user
---

# pyn add

Stage changes for the next commit: paths, folders or `.`. An exclusive path needs your lock only to publish.

See also: [Staging](../concepts/workspace.md#staging).

## Usage

```text
pyn add [OPTIONS] [PATHS]...
```

## Arguments

- `[<PATHS>...]`

## Options

- `--pathspec-from-file <FILE>`: Read the pathspecs from this file (`-` for standard input) instead of the command line, one per line.
- `--pathspec-file-nul`: Separate the pathspecs in that file with NUL and read them as written, without quoting.
- `-u, --update`: Stage changes to files that are already tracked, not new files.
- `-A, --all`: Stage new, changed and deleted files; with no path, in the whole repository.
- `-n, --dry-run`: Show what would be staged without staging it.
- `-v, --verbose`
- `-f, --force`: Stage files that ignore rules hide.
- `-p, --patch`: Choose the hunks to stage, one at a time (a git repository only).
- `-i, --interactive`: Choose what to stage from a menu (a git repository only).
- `-N, --intent-to-add`: Record new files as to be added later, with empty content in the index (a git repository only).
- `--renormalize`: Stage every tracked file again through the clean conversion; implies --update (a git repository only).
