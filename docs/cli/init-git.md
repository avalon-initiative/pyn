---
title: "pyn init-git"
description: "Start a new repository used like git: a real `.git` written by pyn, plus pyn's own folder."
audience: user
---

# pyn init-git

Start a new repository used like git: a real `.git` written by pyn, plus pyn's own folder.

See also: [On a git home](../concepts/git/git-home.md).

## Usage

```text
pyn init-git [OPTIONS] [DIRECTORY]
```

## Arguments

- `[<DIRECTORY>]`: The folder to start the repository in; created if missing. The current folder if omitted.

## Options

- `-b, --initial-branch <NAME>`: Name the first branch this instead of `init.defaultBranch` (else `main`).
- `--object-format <FORMAT>`: Hash for object ids: sha1 or sha256. Values: `sha1`, `sha256`.
- `-q, --quiet`: Print nothing but errors.
- `--bare`: Make the folder the git directory itself, with no work tree.
- `--separate-git-dir <DIR>`: Keep the git directory here and leave a `.git` file pointing at it in the work tree.
