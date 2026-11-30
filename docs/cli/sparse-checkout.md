---
title: "pyn sparse-checkout"
description: "Choose which tracked files the work tree holds (a git repository only)."
audience: user
---

# pyn sparse-checkout

Choose which tracked files the work tree holds (a git repository only).

See also: [Work trees and submodules](../concepts/git/work-trees.md).

## Usage

```text
pyn sparse-checkout [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn sparse-checkout init`](#pyn-sparse-checkout-init)
- [`pyn sparse-checkout set`](#pyn-sparse-checkout-set)
- [`pyn sparse-checkout add`](#pyn-sparse-checkout-add)
- [`pyn sparse-checkout list`](#pyn-sparse-checkout-list)
- [`pyn sparse-checkout reapply`](#pyn-sparse-checkout-reapply)
- [`pyn sparse-checkout disable`](#pyn-sparse-checkout-disable)
- [`pyn sparse-checkout check-rules`](#pyn-sparse-checkout-check-rules)

## pyn sparse-checkout init

Turn sparse checkout on, keeping the patterns if there are any (the root files only otherwise).

### Usage

```text
pyn sparse-checkout init [OPTIONS]
```

### Options

- `--cone`: Use directory lists (the default).
- `--no-cone`: Use gitignore-style patterns.
- `--sparse-index`: Not supported: pyn keeps the full index.
- `--no-sparse-index`: Keep the full index (the only form pyn has).

## pyn sparse-checkout set

Replace the patterns.

### Usage

```text
pyn sparse-checkout set [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`: Directories (cone mode) or patterns.

### Options

- `--cone`: Use directory lists (the default).
- `--no-cone`: Use gitignore-style patterns.
- `--sparse-index`: Not supported: pyn keeps the full index.
- `--no-sparse-index`: Keep the full index (the only form pyn has).
- `--stdin`: Take the directories or patterns from standard input, one per line.
- `--skip-checks`: Accept patterns and paths that are not directories.

## pyn sparse-checkout add

Add to the patterns.

### Usage

```text
pyn sparse-checkout add [OPTIONS] [PATHS]...
```

### Arguments

- `[<PATHS>...]`: Directories (cone mode) or patterns.

### Options

- `--cone`: Use directory lists (the default).
- `--no-cone`: Use gitignore-style patterns.
- `--sparse-index`: Not supported: pyn keeps the full index.
- `--no-sparse-index`: Keep the full index (the only form pyn has).
- `--stdin`: Take the directories or patterns from standard input, one per line.
- `--skip-checks`: Accept patterns and paths that are not directories.

## pyn sparse-checkout list

Show the directories (cone mode) or patterns.

### Usage

```text
pyn sparse-checkout list [OPTIONS]
```

## pyn sparse-checkout reapply

Apply the patterns again to the index and work tree.

### Usage

```text
pyn sparse-checkout reapply [OPTIONS]
```

### Options

- `--cone`: Use directory lists (the default).
- `--no-cone`: Use gitignore-style patterns.
- `--sparse-index`: Not supported: pyn keeps the full index.
- `--no-sparse-index`: Keep the full index (the only form pyn has).

## pyn sparse-checkout disable

Turn sparse checkout off and restore every file.

### Usage

```text
pyn sparse-checkout disable [OPTIONS]
```

## pyn sparse-checkout check-rules

Print the paths read from standard input that the patterns include.

### Usage

```text
pyn sparse-checkout check-rules [OPTIONS]
```

### Options

- `--cone`: Use directory lists (the default).
- `--no-cone`: Use gitignore-style patterns.
- `--sparse-index`: Not supported: pyn keeps the full index.
- `--no-sparse-index`: Keep the full index (the only form pyn has).
- `-z`: Read the paths NUL-separated and print them unquoted.
- `--rules-file <FILE>`: Test against the rules in this file instead of the current ones.
