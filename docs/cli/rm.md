---
title: "pyn rm"
description: "Remove files from the work tree and stage the removal (`--cached` keeps the files). Exclusive paths need your lock."
audience: user
---

# pyn rm

Remove files from the work tree and stage the removal (`--cached` keeps the files). Exclusive paths need your lock.

See also: [Staging](../concepts/workspace.md#staging).

## Usage

```text
pyn rm [OPTIONS] [PATHS]...
```

## Arguments

- `[<PATHS>...]`

## Options

- `-n, --dry-run`: Show what would be removed without removing it.
- `-q, --quiet`
- `--cached`: Stage the removal and leave the files on disk.
- `-f, --force`: Remove files that have local or staged changes.
- `-r`: Allow a folder to be removed with what is in it.
- `--ignore-unmatch`: Succeed when a path matches nothing.
- `--pathspec-from-file <FILE>`: Read the pathspecs from this file (`-` for standard input) instead of the command line, one per line.
- `--pathspec-file-nul`: Separate the pathspecs in that file with NUL and read them as written, without quoting.
