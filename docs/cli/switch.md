---
title: "pyn switch"
description: "Switch the workspace to another branch."
audience: user
---

# pyn switch

Switch the workspace to another branch.

On a pyn server, `-C`, `--orphan`, `-q`, `-t`, `--no-track` and `--recurse-submodules` are refused.

See also: [Branches](../concepts/branches.md).

## Usage

```text
pyn switch [OPTIONS] [START]
```

## Arguments

- `[<START>]`: The branch to switch to; with -c, where the new branch starts.

## Options

- `-c, --create <CREATE>`: Create the branch and switch to it.
- `-C, --force-create <FORCE_CREATE>`: Create the branch, or reset it if it exists, and switch to it (a git repository only).
- `--orphan <ORPHAN>`: Switch to a new branch with no commits (a git repository only).
- `-f, --force`: Discard local changes that the switch would overwrite.
- `-d, --detach`: Check out a commit with a detached HEAD (needs the local store).
- `--recurse-submodules`: Update the checked-out submodules to the commits the result records (a git repository only).
- `--no-recurse-submodules`
- `--guess`: Create a branch tracking the one remote-tracking branch of that name when the branch is missing (the default).
- `--no-guess`
- `-q, --quiet`: Suppress informational messages (a git repository only).
- `-t, --track[=<direct|inherit>]`: Set the new branch's upstream to its start point, or with `=inherit` to the start point's own upstream. Values: `direct`, `inherit`.
- `--no-track`: Do not set an upstream, whatever `branch.autoSetupMerge` says.
