---
title: "pyn shortlog"
description: "Summarize the history by author (a git repository only)."
audience: user
---

# pyn shortlog

Summarize the history by author (a git repository only).

See also: [Log, show and status](../concepts/git/log-and-status.md).

## Usage

```text
pyn shortlog [OPTIONS] [REVS]... [-- <PATHS>...]
```

## Arguments

- `[<REVS>...]`: Revisions to walk (`HEAD` if none; the log on standard input if that is not a terminal): `<rev>`, `^<rev>`, `<a>..<b>`, `<a>...<b>`.
- `[<PATHS>...]`: Count only commits that change these paths.

## Options

- `-n, --numbered`: Sort by the number of commits, most first, instead of by name.
- `-s, --summary`: Show only the number of commits per author.
- `-e, --email`: Show each author's email address too.
- `-c, --committer`: Group by committer instead of author.
