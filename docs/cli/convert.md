---
title: "pyn convert"
description: "Adopt an existing git repository (hide `.pyn/` from git), or move it between homes keeping its history: `--home git` from a pyn server workspace, `--home pyn` from a git repository."
audience: user
---

# pyn convert

Adopt an existing git repository (hide `.pyn/` from git), or move it between homes keeping its history: `--home git` from a pyn server workspace, `--home pyn` from a git repository.

See also: [On a git home](../concepts/git/git-home.md).

## Usage

```text
pyn convert [OPTIONS]
```

## Options

- `--home <HOME>`: Move the repository to this home, keeping its history: `git` from a pyn server workspace, `pyn` from a git repository to the server named by `--server` and `--repo`. Values: `git`, `pyn`.
- `-y, --yes`: Do not ask for confirmation before `--home git` or `--home pyn` converts.
- `--exclusive <GLOB>`: With `--home pyn`: make paths matching this glob exclusive in the starter policy (repeatable).
- `--default-branch <BRANCH>`: With `--home pyn`: the repository's default branch, a local one or one fetched from the remote. Asked for on a terminal when omitted, and required without one.
- `--default-from <BRANCH>`: With `--default-branch`: rename this local branch to it, making a default branch that does not exist yet.
- `--remove-git`: With `--home pyn`: delete `.git` once everything it holds has been read back from the server; asks first.
