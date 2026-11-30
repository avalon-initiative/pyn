---
title: "pyn describe"
description: "Name a commit after the nearest tag it descends from (a git repository only)."
audience: user
---

# pyn describe

Name a commit after the nearest tag it descends from (a git repository only).

See also: [Tags and signing](../concepts/git/tags-and-signing.md).

## Usage

```text
pyn describe [OPTIONS] [COMMIT_ISH]...
```

## Arguments

- `[<COMMIT_ISH>...]`: Commits to describe (`HEAD` if none).

## Options

- `--tags`: Also use lightweight tags.
- `--all`: Use any ref, not only tags.
- `--always`: Show an abbreviated commit id when nothing describes the commit.
- `--long`: Show the long form (`<tag>-<n>-g<id>`) even when a tag names the commit exactly.
- `--abbrev[=<ABBREV>]`: Use this many digits of the commit id (7 or `core.abbrev` if omitted); 0 omits the suffix.
- `--dirty[=<DIRTY>]`: Append a mark (`-dirty` if omitted) when the work tree differs from HEAD.
- `--match <PATTERN>`: Only consider tags matching this glob; may be repeated.
- `--exclude <PATTERN>`: Do not consider tags matching this glob; may be repeated.
- `--exact-match`: Succeed only when a tag names the commit exactly.
- `--candidates <N>`: Consider this many tags before choosing the nearest (10 if omitted).
