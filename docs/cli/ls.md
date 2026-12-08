---
title: "pyn ls"
description: "List a folder of the repository (the root by default) with each entry's mode, last change and lock."
audience: user
---

# pyn ls

List a folder of the repository (the root by default) with each entry's mode, last change and lock.

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Browsing a repository](../concepts/browsing.md).

## Usage

```text
pyn ls [OPTIONS] [PATH]
```

## Arguments

- `[<PATH>]`

## Options

- `--ref <REF>`: List it at a branch, tag or commit id (tried in that order) instead of the workspace's branch (a pyn server only).
