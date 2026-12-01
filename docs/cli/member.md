---
title: "pyn member"
description: "List or change who has which role."
audience: user
---

# pyn member

List or change who has which role.

See also: [Permissions and roles](../concepts/access/roles.md#permissions-and-roles).

## Usage

```text
pyn member [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn member list`](#pyn-member-list)
- [`pyn member set`](#pyn-member-set)

## pyn member list

### Usage

```text
pyn member list [OPTIONS]
```

## pyn member set

Give an existing account a role; register new people with `pyn user add` or an invitation.

### Usage

```text
pyn member set [OPTIONS] <USER> <ROLE>
```

### Arguments

- `<USER>`
- `<ROLE>`: `reader`, `writer`, `maintainer` or `admin`.
