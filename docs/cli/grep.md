---
title: "pyn grep"
description: "Search the work tree, the index (--cached) or revisions for a pattern, as `git grep` (a git repository only)."
audience: user
---

# pyn grep

Search the work tree, the index (--cached) or revisions for a pattern, as `git grep` (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn grep [OPTIONS] [ARGS]...
```

## Arguments

- `[<ARGS>...]`: Options, the pattern, revisions and paths, as for `git grep`.

```text
Options (a git repository only; output, order and exit status are git grep's):
  -e <pattern>          match <pattern>; repeat it, or join patterns with --and, --or, --not and ( )
  -G, -E, -F            basic (default), extended or fixed-string patterns
  -i  -w  -v            ignore case, match whole words, show non-matching lines
  -n  -h  -H            show line numbers, hide or show file names
  -l  -c  -q            only file names, only counts, nothing but the exit status
  -a  -I                treat binary files as text, skip binary files
  --cached              search the index instead of the work tree
  --full-name           show paths from the top of the repository
Paths after the revisions (or after --) limit the search; with revisions the files of each commit are searched.
Exit status: 0 when something matched, 1 when nothing did.
```
