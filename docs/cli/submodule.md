---
title: "pyn submodule"
description: "Initialize, update and inspect nested repositories recorded as gitlinks (a git repository only)."
audience: user
---

# pyn submodule

Initialize, update and inspect nested repositories recorded as gitlinks (a git repository only).

See also: [Work trees and submodules](../concepts/git/work-trees.md).

## Usage

```text
pyn submodule [OPTIONS] [COMMAND]
```

## Options

- `--cached`: With no command, show the recorded commits rather than the checked-out ones.

## Subcommands

- [`pyn submodule add`](#pyn-submodule-add)
- [`pyn submodule status`](#pyn-submodule-status)
- [`pyn submodule init`](#pyn-submodule-init)
- [`pyn submodule deinit`](#pyn-submodule-deinit)
- [`pyn submodule update`](#pyn-submodule-update)
- [`pyn submodule set-branch`](#pyn-submodule-set-branch)
- [`pyn submodule set-url`](#pyn-submodule-set-url)
- [`pyn submodule summary`](#pyn-submodule-summary)
- [`pyn submodule foreach`](#pyn-submodule-foreach)
- [`pyn submodule sync`](#pyn-submodule-sync)
- [`pyn submodule absorbgitdirs`](#pyn-submodule-absorbgitdirs)

## pyn submodule add

Add a repository as a submodule at &lt;path&gt;.

### Usage

```text
pyn submodule add [OPTIONS] <REPOSITORY> [PATH]
```

### Arguments

- `<REPOSITORY>`
- `[<PATH>]`

### Options

- `-b, --branch <BRANCH>`: Follow this branch of the submodule's repository.
- `-f, --force`: Add a path a `.gitignore` hides, and reuse a git directory kept from before.
- `--name <NAME>`: Name the submodule this instead of its path.
- `--depth <DEPTH>`: Make a clone with history truncated to this many commits.

## pyn submodule status

Show the state of each submodule.

### Usage

```text
pyn submodule status [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`

### Options

- `--cached`: Show the recorded commits rather than the checked-out ones.
- `--recursive`: Also show the submodules of submodules.

## pyn submodule init

Register submodules in the repository configuration.

### Usage

```text
pyn submodule init [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`

## pyn submodule deinit

Unregister submodules and empty their folders.

### Usage

```text
pyn submodule deinit [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`

### Options

- `-f, --force`: Discard local changes.
- `--all`: Deinitialize every submodule.

## pyn submodule update

Check out the commits the superproject records.

### Usage

```text
pyn submodule update [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`

### Options

- `--init`: Register submodules that are not yet.
- `--remote`: Take the commit from the submodule's remote branch instead of the recorded one.
- `--recursive`: Update the submodules of submodules too.
- `--checkout`: Check out the commit, detaching HEAD (the default).
- `--merge`: Merge the commit into the submodule's current branch.
- `--rebase`: Rebase the submodule's current branch onto the commit.
- `-f, --force`: Discard local changes when checking out.
- `-N, --no-fetch`: Do not fetch new objects from the remote.
- `--depth <DEPTH>`: Make fresh clones with history truncated to this many commits.

## pyn submodule set-branch

Set or clear the branch `update --remote` follows.

### Usage

```text
pyn submodule set-branch [OPTIONS] <PATH>
```

### Arguments

- `<PATH>`

### Options

- `-b, --branch <BRANCH>`: The branch to follow.
- `-d, --default`: Follow the remote's `HEAD` again.

## pyn submodule set-url

Change the url of a submodule in `.gitmodules` and synchronize it.

### Usage

```text
pyn submodule set-url [OPTIONS] <PATH> <URL>
```

### Arguments

- `<PATH>`
- `<URL>`

## pyn submodule summary

Show the commits between the recorded and the current commit of each submodule.

### Usage

```text
pyn submodule summary [OPTIONS] [REST]...
```

### Arguments

- `[<REST>...]`: A commit to compare with (default `HEAD`), then paths.

### Options

- `--cached`: Compare the commit with the index instead of the work tree.
- `--files`: Compare the index with the work tree.
- `-n, --summary-limit <SUMMARY_LIMIT>`: Show at most this many commits per submodule; 0 shows nothing, a negative number everything. Default: `-1`.

## pyn submodule foreach

Run a command in each checked-out submodule.

### Usage

```text
pyn submodule foreach [OPTIONS] <COMMAND>...
```

### Arguments

- `<COMMAND>...`: The shell command to run.

### Options

- `--recursive`: Also visit the submodules of submodules.

## pyn submodule sync

Copy the urls in `.gitmodules` to the configuration and the submodules' remotes.

### Usage

```text
pyn submodule sync [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`

### Options

- `--recursive`: Also synchronize the submodules of submodules.

## pyn submodule absorbgitdirs

Move the git directories of submodules under the superproject's `.git/modules`.

### Usage

```text
pyn submodule absorbgitdirs [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`
