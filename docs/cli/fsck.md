---
title: "pyn fsck"
description: "Check the connectivity and validity of the objects (a git repository only)."
audience: user
---

# pyn fsck

Check the connectivity and validity of the objects (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn fsck [OPTIONS] [OBJECTS]...
```

## Arguments

- `[<OBJECTS>...]`: Start from these objects instead of the refs.

## Options

- `--unreachable`: Report objects no ref reaches.
- `--dangling`: Print objects nothing refers to (the default).
- `--no-dangling`
- `--root`: Report root commits.
- `--tags`: Report tags.
- `--no-reflogs`: Do not treat reflog entries as roots.
- `--cache`: Treat objects in the index as roots (the default).
- `--full`: Check packs too (the default).
- `--no-full`
- `--connectivity-only`: Check only connectivity, not object contents.
- `--strict`: Report bad file modes in trees too.
- `--lost-found`: Write dangling objects to `.git/lost-found`.
- `--name-objects`: Name objects after the ref, path or ancestry that reaches them.
- `--no-name-objects`
- `-v, --verbose`: Say what is being checked.
- `--progress`: Show progress (the default on a terminal).
- `--no-progress`
