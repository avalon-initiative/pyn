---
title: "pyn sprint"
description: "Plan, run and complete the sprints of organization boards."
audience: user
---

# pyn sprint

Plan, run and complete the sprints of organization boards.

## Usage

```text
pyn sprint [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn sprint list`](#pyn-sprint-list)
- [`pyn sprint view`](#pyn-sprint-view)
- [`pyn sprint create`](#pyn-sprint-create)
- [`pyn sprint start`](#pyn-sprint-start)
- [`pyn sprint complete`](#pyn-sprint-complete)
- [`pyn sprint delete`](#pyn-sprint-delete)
- [`pyn sprint add`](#pyn-sprint-add)
- [`pyn sprint remove`](#pyn-sprint-remove)

## pyn sprint list

List sprints.

### Usage

```text
pyn sprint list [OPTIONS]
```

## pyn sprint view

Show a sprint's issues by status; the running one unless `--sprint` names another.

Also available as `show`.

### Usage

```text
pyn sprint view [OPTIONS]
```

### Options

- `-a, --assignee <ASSIGNEE>`: Only issues assigned to this account; `@me` for yours.

## pyn sprint create

Plan a sprint on a board.

### Usage

```text
pyn sprint create [OPTIONS] --starts <DATE> --ends <DATE> <TITLE>
```

### Arguments

- `<TITLE>`

### Options

- `--starts <DATE>`: The first planned day, as `YYYY-MM-DD`.
- `--ends <DATE>`: The last planned day, as `YYYY-MM-DD`.

## pyn sprint start

Start a planned sprint.

### Usage

```text
pyn sprint start [OPTIONS]
```

## pyn sprint complete

Complete the running sprint, or the one `--sprint` names.

### Usage

```text
pyn sprint complete [OPTIONS]
```

### Options

- `--move-to <SPRINT>`: Where its open issues go: `backlog`, or another sprint's number or name.
- `--new-sprint <TITLE>`: Plan a sprint with this title and move the open issues into it.
- `--starts <DATE>`: The new sprint's first planned day, as `YYYY-MM-DD`.
- `--ends <DATE>`: The new sprint's last planned day, as `YYYY-MM-DD`.

## pyn sprint delete

Delete the sprint `--sprint` names; its issues stay on the board.

### Usage

```text
pyn sprint delete [OPTIONS]
```

### Options

- `--move-to <SPRINT>`: Where its open issues go, needed unless it is completed: `backlog`, or another sprint's number or name.
- `--yes`: Do not ask first.

## pyn sprint add

Put an issue of the repository into a sprint, the running one unless `--sprint` names another.

### Usage

```text
pyn sprint add [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

## pyn sprint remove

Take an issue of the repository out of its sprint.

### Usage

```text
pyn sprint remove [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`
