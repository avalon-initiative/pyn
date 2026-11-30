---
title: "pyn policy"
description: "Inspect policy changes before committing them."
audience: user
---

# pyn policy

Inspect policy changes before committing them.

See also: [pyn.toml](../concepts/pyn-toml.md).

## Usage

```text
pyn policy [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn policy preview`](#pyn-policy-preview)
- [`pyn policy lint`](#pyn-policy-lint)

## pyn policy preview

Show which paths would change mode, and which locks would be released, if this policy file were committed.

### Usage

```text
pyn policy preview [OPTIONS] <FILE>
```

### Arguments

- `<FILE>`: A proposed `pyn.toml`.

## pyn policy lint

List tracked paths where `lockable` in `.gitattributes` and `exclusive` in `.pyn/pyn.toml` disagree (git repositories).

### Usage

```text
pyn policy lint [OPTIONS]
```

### Options

- `--policy <POLICY>`: The policy to check against; the work tree's `.pyn/pyn.toml` by default.
