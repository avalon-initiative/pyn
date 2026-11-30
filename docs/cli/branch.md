---
title: "pyn branch"
description: "List, create, rename or delete branches."
audience: user
---

# pyn branch

List, create, rename or delete branches.

Takes `--json`: see [CLI JSON output](../cli-json.md#branch) for the document it prints.

See also: [Branches](../concepts/branches.md).

## Usage

```text
pyn branch [OPTIONS] [NAMES]...
```

## Arguments

- `[<NAMES>...]`: `<name> [<start>]` creates a branch; with -d or -D the branches to delete; with -m `[<old>] <new>`.

## Options

- `-d, --delete`: Delete a branch whose commits are all on the default branch.
- `-D`: Delete a branch even when it has commits the default branch lacks.
- `-m, --move`: Rename a branch (the current one if only the new name is given).
- `-M`: Rename a branch even if the new name exists (needs the local store).
- `-c, --copy`: Copy a branch, its reflog and its `branch.<name>.*` settings (a git repository only).
- `-C`: Copy a branch even if the new name exists (a git repository only).
- `-f, --force`: Create or reset a branch even if it exists (a git repository only).
- `-u, --set-upstream-to <UPSTREAM>`: Make the branch track an upstream branch (a git repository only).
- `--unset-upstream`: Remove the branch's upstream information (a git repository only).
- `-l, --list`: List branches (the default with no arguments).
- `-v, --verbose`: With the list, show each branch's commit and message; twice, the upstream and checked-out work tree too.
- `--show-current`: Print the current branch's name.
- `-a, --all`: List local and remote-tracking branches (a pyn server only).
- `-r, --remotes`: List remote-tracking branches (a pyn server only).
- `-q, --quiet`: Suppress informational messages (a git repository only).
- `-t, --track[=<direct|inherit>]`: Set the new branch's upstream to its start point, or with `=inherit` to the start point's own upstream. Values: `direct`, `inherit`.
- `--no-track`: Do not set an upstream, whatever `branch.autoSetupMerge` says.
