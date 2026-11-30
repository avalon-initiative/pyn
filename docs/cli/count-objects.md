---
title: "pyn count-objects"
description: "Count loose objects and packs and the space they take (a git repository only)."
audience: user
---

# pyn count-objects

Count loose objects and packs and the space they take (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn count-objects [OPTIONS]
```

## Options

- `-v, --verbose`: Also report packs, the loose objects a pack already holds, garbage and alternates.
- `-H, --human-readable`: Print sizes in KiB, MiB and GiB.
