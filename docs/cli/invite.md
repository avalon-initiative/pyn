---
title: "pyn invite"
description: "Create, list and revoke invitation codes for a personal repository (needs manage_users)."
audience: user
---

# pyn invite

Create, list and revoke invitation codes for a personal repository (needs manage_users).

See also: [Joining a server](../concepts/access/joining.md#joining-a-server).

## Usage

```text
pyn invite [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn invite create`](#pyn-invite-create)
- [`pyn invite list`](#pyn-invite-list)
- [`pyn invite revoke`](#pyn-invite-revoke)

## pyn invite create

Create a one-time invitation code. It is shown once.

### Usage

```text
pyn invite create [OPTIONS]
```

### Options

- `--role <ROLE>`: `reader`, `writer`, `maintainer` or `admin`. Default: `reader`.
- `--hours <HOURS>`: How long the invitation can be used, in hours: 1 to 8760. Default: `48`.

## pyn invite list

### Usage

```text
pyn invite list [OPTIONS]
```

## pyn invite revoke

### Usage

```text
pyn invite revoke [OPTIONS] <ID>
```

### Arguments

- `<ID>`
