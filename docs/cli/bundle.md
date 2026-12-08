---
title: "pyn bundle"
description: "Create, verify and unpack git bundle files (`list-heads` works anywhere; the rest need a git repository)."
audience: user
---

# pyn bundle

Create, verify and unpack git bundle files (`list-heads` works anywhere; the rest need a git repository).

See also: [Transports and credentials](../concepts/git/transports.md).

## Usage

```text
pyn bundle [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn bundle create`](#pyn-bundle-create)
- [`pyn bundle verify`](#pyn-bundle-verify)
- [`pyn bundle list-heads`](#pyn-bundle-list-heads)
- [`pyn bundle unbundle`](#pyn-bundle-unbundle)

## pyn bundle create

Write a bundle of the commits and refs the revision arguments select.

### Usage

```text
pyn bundle create [OPTIONS] <FILE> [REVISIONS]...
```

### Arguments

- `<FILE>`: The bundle to write, or `-` for standard output.
- `[<REVISIONS>...]`: Refs and revisions: `--all`, `--branches`, `--tags`, `--remotes`, `^<rev>`, `--not`, `<a>..<b>`, ref names.

### Options

- `--version <VERSION>`: Bundle format version: 2, or 3 (the default for SHA-256 repositories).
- `-q, --quiet`: Accepted for compatibility; nothing is reported either way.

## pyn bundle verify

Check that a bundle is valid and that this repository has what it requires.

### Usage

```text
pyn bundle verify [OPTIONS] <FILE>
```

### Arguments

- `<FILE>`

### Options

- `-q, --quiet`: Accepted for compatibility.

## pyn bundle list-heads

List the refs a bundle holds.

### Usage

```text
pyn bundle list-heads [OPTIONS] <FILE> [REFNAMES]...
```

### Arguments

- `<FILE>`
- `[<REFNAMES>...]`: Only these refs.

## pyn bundle unbundle

Store a bundle's objects in this repository and list its refs.

### Usage

```text
pyn bundle unbundle [OPTIONS] <FILE> [REFNAMES]...
```

### Arguments

- `<FILE>`
- `[<REFNAMES>...]`: Only these refs are listed.
