---
title: "pyn lfs"
description: "Track paths with Git LFS, and fetch, pull, push, list and prune its objects (a git repository only)."
audience: user
---

# pyn lfs

Track paths with Git LFS, and fetch, pull, push, list and prune its objects (a git repository only).

See also: [Git LFS](../concepts/git/lfs.md).

## Usage

```text
pyn lfs [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn lfs track`](#pyn-lfs-track)
- [`pyn lfs untrack`](#pyn-lfs-untrack)
- [`pyn lfs ls-files`](#pyn-lfs-ls-files)
- [`pyn lfs fetch`](#pyn-lfs-fetch)
- [`pyn lfs pull`](#pyn-lfs-pull)
- [`pyn lfs push`](#pyn-lfs-push)
- [`pyn lfs status`](#pyn-lfs-status)
- [`pyn lfs prune`](#pyn-lfs-prune)

## pyn lfs track

Send new paths through Git LFS by adding them to the root `.gitattributes`; without patterns, list the tracked ones.

### Usage

```text
pyn lfs track [OPTIONS] [PATTERNS]...
```

### Arguments

- `[<PATTERNS>...]`

## pyn lfs untrack

Stop sending patterns through Git LFS by removing them from the root `.gitattributes`.

### Usage

```text
pyn lfs untrack [OPTIONS] <PATTERNS>...
```

### Arguments

- `<PATTERNS>...`

## pyn lfs ls-files

List the Git LFS pointers in the index; `*` marks an object in the local store and `-` one that is not.

### Usage

```text
pyn lfs ls-files [OPTIONS]
```

### Options

- `-l, --long`: Show the whole object id.
- `-n, --name-only`: Show only the paths.

## pyn lfs fetch

Download the objects a revision (default `HEAD`) needs and the local store lacks.

### Usage

```text
pyn lfs fetch [OPTIONS] [REMOTE] [REVS]...
```

### Arguments

- `[<REMOTE>]`: The remote (default `origin`, else the only remote).
- `[<REVS>...]`: The revisions to use (default `HEAD`).

## pyn lfs pull

Fetch the objects `HEAD` needs, then replace the pointer files in the work tree with them.

### Usage

```text
pyn lfs pull [OPTIONS] [REMOTE]
```

### Arguments

- `[<REMOTE>]`: The remote to download from (default `origin`, else the only remote).

## pyn lfs push

Offer the objects of every commit reachable from the revisions (default `HEAD`) and upload those the server lacks.

### Usage

```text
pyn lfs push [OPTIONS] [REMOTE] [REVS]...
```

### Arguments

- `[<REMOTE>]`: The remote (default `origin`, else the only remote).
- `[<REVS>...]`: The revisions to use (default `HEAD`).

## pyn lfs status

List the Git LFS paths staged for commit and those changed in the work tree but not staged.

### Usage

```text
pyn lfs status [OPTIONS]
```

## pyn lfs prune

Delete local objects that no recent or unpushed commit, `HEAD` or the index needs.

### Usage

```text
pyn lfs prune [OPTIONS]
```

### Options

- `-n, --dry-run`: List what would be deleted and delete nothing.
- `-v, --verbose`: List each object deleted.
- `--days <DAYS>`: Keep what commits from the last this many days need. Default: `7`.
