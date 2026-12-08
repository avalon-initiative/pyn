---
title: "pyn fetch"
description: "Download objects and refs from a git remote, or the server's new commits into the local store."
audience: user
---

# pyn fetch

Download objects and refs from a git remote, or the server's new commits into the local store.

On a pyn server it takes no arguments or options.

See also: [Pull, clone and push](../concepts/git/pull-clone-push.md).

## Usage

```text
pyn fetch [OPTIONS] [REPOSITORY] [REFSPECS]...
```

## Arguments

- `[<REPOSITORY>]`: A remote name or a URL; the default is the current branch's remote, else `origin`.
- `[<REFSPECS>...]`: What to fetch, as `[+]<src>[:<dst>]`; replaces the remote's configured refspecs.

## Options

- `--all`: Fetch every remote, except those with `remote.<name>.skipFetchAll`.
- `--multiple`: Treat every argument as a remote name or group.
- `-a, --append`: Append to `FETCH_HEAD` instead of overwriting it.
- `-p, --prune`: Delete remote-tracking refs the remote no longer has.
- `--no-prune`
- `-P, --prune-tags`: With --prune, also delete local tags the remote no longer has.
- `--no-prune-tags`
- `-t, --tags`: Fetch every tag.
- `-n, --no-tags`: Fetch no tags, not even those that point into the fetched history.
- `-f, --force`: Update refs even when that is not a fast-forward; the same as a `+` on every refspec.
- `-u, --update-head-ok`: Allow fetching into the checked-out branch.
- `--dry-run`: Show what would be done and change no ref, `FETCH_HEAD` or reflog.
- `-v, --verbose`
- `-q, --quiet`
- `--progress`: Show the server's progress even when standard error is not a terminal.
- `--no-progress`
- `-j, --jobs <N>`: Accepted; remotes are fetched one after the other.
- `--no-recurse-submodules`: Do not fetch in submodules.
- `--depth <DEPTH>`: Keep only this many commits from each branch tip.
- `--shallow-since <DATE>`: Keep only commits newer than this date.
- `--shallow-exclude <REV>`: Keep only commits not reachable from this revision (repeatable).
- `--deepen <N>`: Deepen history by this many commits from the current boundary.
- `--unshallow`: Fetch the full history and drop the shallow boundary.
- `--update-shallow`: Accept refs that need new shallow roots from a shallow remote.
- `--filter <SPEC>`: Leave out objects the remote can supply later: `blob:none`, `blob:limit=<n>`, `tree:<depth>`, or `combine:<a>+<b>`.
- `--no-filter`: Fetch without a filter, even in a partial clone.
- `--refetch`: Fetch everything again as a fresh clone would, applying the filter in effect.
- `--recurse-submodules[=<MODE>]`: Fetch in the checked-out submodules: `yes`, `on-demand` (the default) or `no`.
