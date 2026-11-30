---
title: "pyn verify-commit"
description: "Check the signature of commits (a git repository only)."
audience: user
---

# pyn verify-commit

Check the signature of commits (a git repository only).

See also: [Tags and signing](../concepts/git/tags-and-signing.md).

## Usage

```text
pyn verify-commit [OPTIONS] <COMMIT>...
```

## Arguments

- `<COMMIT>...`: The commits to verify.

## Options

- `-v, --verbose`: Print the commit contents.
- `--raw`: Print the raw status output of the program.
