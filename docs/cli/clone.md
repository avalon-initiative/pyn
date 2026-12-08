---
title: "pyn clone"
description: "Download a repository into a new folder: from a pyn server, or from a git URL into a git repository."
audience: user
---

# pyn clone

Download a repository into a new folder: from a pyn server, or from a git URL into a git repository.

`--revision`, `--local-store` and `--no-local-store` are for a pyn server; the other options are for a git source.

See also: [Pull, clone and push](../concepts/git/pull-clone-push.md), [The .pyn/ folder](../concepts/workspace.md).

## Usage

```text
pyn clone [OPTIONS] <SOURCE> [DIR]
```

## Arguments

- `<SOURCE>`: `<server>/owner/name` or `owner/name` for a pyn server; for git, an `https://`, `ssh://` or `file://` URL, `user@host:path`, or the path of a repository on this machine (`./name`, `/srv/name`).
- `[<DIR>]`: Where to put it; defaults to a folder named after the repository.

## Options

- `--revision <REVISION>`: Check out the repository as of this commit (`HEAD~N`, a commit hash) instead of the newest (a pyn server only).
- `--local-store`: Keep local commits in a store under `.pyn/local_only/store/` (the default on a pyn server; accepted for scripts).
- `--no-local-store`: Commit straight to the server, as before local commits (a pyn server only).
- `-b, --branch <NAME>`: Check out this branch (or detach at this tag) instead of the remote's `HEAD`.
- `-o, --origin <NAME>`: Name the remote this instead of `origin`.
- `-n, --no-checkout`: Leave the work tree and index empty.
- `--bare`: Make a bare repository: no work tree, branches copied to `refs/heads`.
- `-q, --quiet`: Print nothing but errors.
- `-v, --verbose`
- `--progress`: Show the server's progress even when standard error is not a terminal.
- `--no-progress`
- `--single-branch`: Fetch only the branch being cloned.
- `--no-single-branch`
- `--no-tags`: Fetch no tags, and keep fetching none (`remote.<name>.tagOpt`).
- `--tags`
- `-c, --config <KEY=VALUE>`: Set a configuration variable in the new repository before the fetch.
- `-j, --jobs <N>`: Accepted; submodules are cloned one after the other.
- `--mirror`: Make a bare repository that mirrors every ref, fetched with `+refs/*:refs/*`.
- `--depth <DEPTH>`: Keep only this many commits from each branch tip.
- `--shallow-since <DATE>`: Keep only commits newer than this date.
- `--shallow-exclude <REV>`: Keep only commits not reachable from this revision (repeatable).
- `--separate-git-dir <DIR>`: Keep the git directory here and leave a `.git` file pointing at it in the work tree.
- `--filter <SPEC>`: Leave out objects the remote can supply later: `blob:none`, `blob:limit=<n>`, `tree:<depth>`, or `combine:<a>+<b>`.
- `--recurse-submodules[=<PATHSPEC>]`: Clone the submodules too, or those matching the pathspec.
- `--shallow-submodules`: Clone submodules with a history truncated to depth 1.
- `--no-shallow-submodules`
- `--sparse`: Check out only the files in the root, as `sparse-checkout init --cone` does.
