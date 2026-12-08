---
title: "pyn role"
description: "List or change what each role grants."
audience: user
---

# pyn role

List or change what each role grants.

See also: [Permissions and roles](../concepts/access/roles.md#permissions-and-roles).

## Usage

```text
pyn role [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn role list`](#pyn-role-list)
- [`pyn role set`](#pyn-role-set)

## pyn role list

### Usage

```text
pyn role list [OPTIONS]
```

## pyn role set

Replace what a role grants.

### Usage

```text
pyn role set [OPTIONS] --permissions <PERMISSIONS> <ROLE>
```

### Arguments

- `<ROLE>`: `reader`, `writer`, `maintainer` or `admin`.

### Options

- `--permissions <PERMISSIONS>`: Comma-separated permissions: `read`, `lock`, `checkin`, `restore`, `force_unlock`, `edit_policy`, `manage_users`, `manage_roles`, `view_audit`.
