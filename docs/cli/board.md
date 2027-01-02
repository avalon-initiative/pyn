---
title: "pyn board"
description: "List organization boards and move issues on them."
audience: user
---

# pyn board

List organization boards and move issues on them.

## Usage

```text
pyn board [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn board list`](#pyn-board-list)
- [`pyn board view`](#pyn-board-view)
- [`pyn board move`](#pyn-board-move)

## pyn board list

List boards.

### Usage

```text
pyn board list [OPTIONS]
```

## pyn board view

Show the issues on boards by status.

Also available as `show`.

### Usage

```text
pyn board view [OPTIONS]
```

## pyn board move

Move an issue of the repository to a status, putting it on the board if it is not there.

### Usage

```text
pyn board move [OPTIONS] <NUMBER> <STATUS>
```

### Arguments

- `<NUMBER>`
- `<STATUS>`: The status's name, or `none`.
