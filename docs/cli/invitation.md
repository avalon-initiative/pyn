---
title: "pyn invitation"
description: "List, accept and decline your invitations to organizations."
audience: user
---

# pyn invitation

List, accept and decline your invitations to organizations.

See also: [Organizations](../concepts/repositories.md#organizations).

## Usage

```text
pyn invitation [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn invitation list`](#pyn-invitation-list)
- [`pyn invitation accept`](#pyn-invitation-accept)
- [`pyn invitation decline`](#pyn-invitation-decline)

## pyn invitation list

List the organization invitations waiting for you.

### Usage

```text
pyn invitation list [OPTIONS]
```

## pyn invitation accept

Accept an invitation and join the organization with the offered role.

### Usage

```text
pyn invitation accept [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn invitation decline

Decline an invitation.

### Usage

```text
pyn invitation decline [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`
