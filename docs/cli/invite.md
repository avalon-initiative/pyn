---
title: "pyn invite"
description: "Create, list and revoke invitations."
audience: user
---

# pyn invite

Create, list and revoke invitations.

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
- `--hours <HOURS>`: How long the invitation can be used. Default: `48`.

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
