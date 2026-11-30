---
title: "pyn check-attr"
description: "Show the attributes that apply to paths (a git repository only)."
audience: user
---

# pyn check-attr

Show the attributes that apply to paths (a git repository only).

See also: [Ignored files, attributes and pathspecs](../concepts/git/files.md).

## Usage

```text
pyn check-attr [OPTIONS] [ATTR]... [-- <PATH>...]
```

## Arguments

- `[<ATTR>...]`: Attribute names, then (after `--`) paths; without `--` the first is the attribute, the rest paths.
- `[<PATH>...]`

## Options

- `-a, --all`: Report every attribute that is set on each path.
- `--cached`: Read `.gitattributes` from the index, not the work tree.
- `--stdin`: Read the paths from standard input.
- `-z`: End each input and output record with a NUL and do not quote names.
- `--source <TREE-ISH>`: Read `.gitattributes` from this tree-ish, not the work tree.
