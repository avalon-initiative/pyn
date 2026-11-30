---
title: "pyn verify-tag"
description: "Check the signature of tags (a git repository only)."
audience: user
---

# pyn verify-tag

Check the signature of tags (a git repository only).

See also: [Tags and signing](../concepts/git/tags-and-signing.md).

## Usage

```text
pyn verify-tag [OPTIONS] <TAG>...
```

## Arguments

- `<TAG>...`: The tags to verify.

## Options

- `-v, --verbose`: Print the tag contents.
- `--raw`: Print the raw status output of the program.
