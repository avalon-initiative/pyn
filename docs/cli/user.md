---
title: "pyn user"
description: "Add accounts to the current repository (needs manage_users)."
audience: user
---

# pyn user

Add accounts to the current repository (needs manage_users).

See also: [Permissions and roles](../concepts/access/roles.md#permissions-and-roles).

## Usage

```text
pyn user [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn user add`](#pyn-user-add)

## pyn user add

Add an account with an initial password and a role.

### Usage

```text
pyn user add [OPTIONS] <USERNAME>
```

### Arguments

- `<USERNAME>`

### Options

- `--role <ROLE>`: `reader`, `writer`, `maintainer` or `admin`. Default: `reader`.
- `--password-stdin`
