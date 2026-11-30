---
title: "pyn verify"
description: "Check that history is intact: every revision's hash and its link to the one before, and the audit log's chain."
audience: user
---

# pyn verify

Check that history is intact: every revision's hash and its link to the one before, and the audit log's chain.

Prints one line per break and exits 1 if there is any, like `git fsck`. The audit log is checked when you have the view_audit permission and no path is given.

See also: [Tamper-evident history](../concepts/integrity.md).

## Usage

```text
pyn verify [OPTIONS] [PATH]
```

## Arguments

- `[<PATH>]`: Check only this path.

## Options

- `-v, --verbose`: Also print what was checked.
