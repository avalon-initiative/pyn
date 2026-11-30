---
title: "pyn show-ref"
description: "List the refs and the ids they point at (a git repository only)."
audience: user
---

# pyn show-ref

List the refs and the ids they point at (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn show-ref [OPTIONS] [PATTERNS]...
```

## Arguments

- `[<PATTERNS>...]`: Show only refs whose name ends with one of these, on a `/` boundary.

## Options

- `--head`: Show `HEAD` too, if it resolves.
- `--tags`: Show only refs under `refs/tags/`.
- `--heads`: Show only refs under `refs/heads/`.
- `-d, --dereference`: Also show what an annotated tag points at, as `<ref>^{}`.
- `-s, --hash[=<HASH>]`: Show only the ids, abbreviated to at least this many digits when one is given.
- `--abbrev[=<ABBREV>]`: Abbreviate the ids to at least this many digits (7 if omitted).
- `--verify`: Require the exact, full ref names given, and fail if one is missing.
- `--exists`: Exit with 0 if the one ref given exists, 2 if not.
- `-q, --quiet`: Print nothing; the exit status tells whether a ref matched.
