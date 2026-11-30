---
title: "pyn cat-file"
description: "Show an object's type, size or content (a git repository only)."
audience: user
---

# pyn cat-file

Show an object's type, size or content (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn cat-file [OPTIONS] [ARG]...
```

## Arguments

- `[<ARG>...]`: `<object>` with one of the options, or `<type> <object>` to show the raw content as that type.

## Options

- `-t`: Show the object's type.
- `-s`: Show the object's size in bytes.
- `-p`: Show the object's content prettily: a tree as a listing.
- `-e`: Exit with 0 if the object exists and 1 if not, printing nothing.
- `--batch`: Read object names from standard input and show `<id> <type> <size>` and the content of each.
- `--batch-check`: Read object names from standard input and show `<id> <type> <size>` for each.
