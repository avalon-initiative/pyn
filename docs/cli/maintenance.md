---
title: "pyn maintenance"
description: "Run housekeeping tasks and register the repository for them (a git repository only)."
audience: user
---

# pyn maintenance

Run housekeeping tasks and register the repository for them (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn maintenance [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn maintenance run`](#pyn-maintenance-run)
- [`pyn maintenance register`](#pyn-maintenance-register)
- [`pyn maintenance unregister`](#pyn-maintenance-unregister)

## pyn maintenance run

Run the tasks.

### Usage

```text
pyn maintenance run [OPTIONS]
```

### Options

- `--auto`: Run a task only when the repository needs it.
- `--quiet`
- `--no-quiet`
- `--task <TASKS>`: A task to run (repeatable): `gc`, `loose-objects` or `pack-refs`.

## pyn maintenance register

Add this repository to the list `maintenance.repo` keeps in the user's config.

### Usage

```text
pyn maintenance register [OPTIONS]
```

## pyn maintenance unregister

Remove this repository from that list.

### Usage

```text
pyn maintenance unregister [OPTIONS]
```

### Options

- `--force`: Do not fail when it is not listed.
