---
title: "pyn unpack-objects"
description: "Unpack a pack read from standard input into loose objects (a git repository only)."
audience: user
---

# pyn unpack-objects

Unpack a pack read from standard input into loose objects (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn unpack-objects [OPTIONS]
```

## Options

- `-n`: Check the pack but write nothing.
- `-q, --quiet`
- `--strict`: Accepted; objects are checked as they are read.
- `-r`: Accepted; a damaged pack is an error.
