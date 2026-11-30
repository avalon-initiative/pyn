---
title: "pyn bisect"
description: "Find the commit that introduced a change by binary search, as `git bisect` (a git repository only)."
audience: user
---

# pyn bisect

Find the commit that introduced a change by binary search, as `git bisect` (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn bisect [OPTIONS] [ARGS]...
```

## Arguments

- `[<ARGS>...]`: A subcommand and its arguments, as for `git bisect`.

```text
Subcommands (a git repository only; output, state under .git and exit status are git bisect's):
  start [--term-(bad|new)=<t> --term-(good|old)=<t>] [--no-checkout] [--first-parent]
        [<bad> [<good>...]] [--] [<pathspec>...]
  bad|new [<rev>]   good|old [<rev>...]   skip [(<rev>|<range>)...]   next
  reset [<commit>]  log  replay <logfile>  run <cmd> [<arg>...]  terms
Not built (usage error 129): visualize, view.
```
