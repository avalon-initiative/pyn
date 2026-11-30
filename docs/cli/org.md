---
title: "pyn org"
description: "Create, inspect and delete organizations, and manage who belongs to them."
audience: user
---

# pyn org

Create, inspect and delete organizations, and manage who belongs to them.

See also: [Organizations](../concepts/repositories.md#organizations).

## Usage

```text
pyn org [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn org create`](#pyn-org-create)
- [`pyn org list`](#pyn-org-list)
- [`pyn org show`](#pyn-org-show)
- [`pyn org delete`](#pyn-org-delete)
- [`pyn org audit`](#pyn-org-audit)
- [`pyn org member`](#pyn-org-member)
- [`pyn org member list`](#pyn-org-member-list)
- [`pyn org member add`](#pyn-org-member-add)
- [`pyn org member set`](#pyn-org-member-set)
- [`pyn org member remove`](#pyn-org-member-remove)
- [`pyn org invitation`](#pyn-org-invitation)
- [`pyn org invitation list`](#pyn-org-invitation-list)
- [`pyn org invitation cancel`](#pyn-org-invitation-cancel)
- [`pyn org policy`](#pyn-org-policy)
- [`pyn org policy show`](#pyn-org-policy-show)
- [`pyn org policy set`](#pyn-org-policy-set)
- [`pyn org policy allow`](#pyn-org-policy-allow)
- [`pyn org policy deny`](#pyn-org-policy-deny)
- [`pyn org policy remove`](#pyn-org-policy-remove)
- [`pyn org settings`](#pyn-org-settings)
- [`pyn org settings show`](#pyn-org-settings-show)
- [`pyn org settings set`](#pyn-org-settings-set)

## pyn org create

Create an organization; you become its first owner.

### Usage

```text
pyn org create [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

## pyn org list

List the organizations you belong to.

### Usage

```text
pyn org list [OPTIONS]
```

## pyn org show

Show an organization, and its members if you belong to it.

### Usage

```text
pyn org show [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

## pyn org delete

Delete an organization that owns no repositories. Its audit log is kept.

### Usage

```text
pyn org delete [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--yes`: Skip the typed confirmation.

## pyn org audit

Show an organization's audit log, newest first (owners only).

### Usage

```text
pyn org audit [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--before <BEFORE>`: Only entries older than this id.
- `--limit <LIMIT>`: Default: `50`.

## pyn org member

List and change an organization's members.

### Usage

```text
pyn org member [OPTIONS] <COMMAND>
```

## pyn org member list

List an organization's members.

### Usage

```text
pyn org member list [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn org member add

Invite an existing account to an organization (owners only); a server administrator may be able to add directly.

### Usage

```text
pyn org member add [OPTIONS] <ORG> <USER>
```

### Arguments

- `<ORG>`
- `<USER>`

### Options

- `--role <ROLE>`: `owner` or `member`; member by default.

## pyn org member set

Change a member's role to `owner` or `member` (owners only).

### Usage

```text
pyn org member set [OPTIONS] <ORG> <USER> <ROLE>
```

### Arguments

- `<ORG>`
- `<USER>`
- `<ROLE>`

## pyn org member remove

Remove a member, or leave by naming yourself. Drops their direct roles on the organization's repositories.

### Usage

```text
pyn org member remove [OPTIONS] <ORG> <USER>
```

### Arguments

- `<ORG>`
- `<USER>`

## pyn org invitation

List and cancel an organization's pending invitations.

### Usage

```text
pyn org invitation [OPTIONS] <COMMAND>
```

## pyn org invitation list

List an organization's pending invitations (owners only).

### Usage

```text
pyn org invitation list [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn org invitation cancel

Withdraw a pending invitation (owners only).

### Usage

```text
pyn org invitation cancel [OPTIONS] <ORG> <USER>
```

### Arguments

- `<ORG>`
- `<USER>`

## pyn org policy

Show and change who may create repositories in an organization (owners only).

### Usage

```text
pyn org policy [OPTIONS] <COMMAND>
```

## pyn org policy show

Show the base setting for members and the rules.

### Usage

```text
pyn org policy show [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn org policy set

Set what members may create when no rule applies.

### Usage

```text
pyn org policy set [OPTIONS] --members <MEMBERS> <ORG>
```

### Arguments

- `<ORG>`

### Options

- `--members <MEMBERS>`: `none`, `private` or `both`.

## pyn org policy allow

Let a team, user or role create repositories.

### Usage

```text
pyn org policy allow [OPTIONS] <ORG> <KIND> <SUBJECT>
```

### Arguments

- `<ORG>`
- `<KIND>`: `team`, `user` or `role`.
- `<SUBJECT>`: A team slug, a user name, or `owner` or `member` for a role.

### Options

- `--scope <SCOPE>`: `public`, `private` or `both`. Default: `both`.

## pyn org policy deny

Stop a team, user or role from creating repositories; beats any allow.

### Usage

```text
pyn org policy deny [OPTIONS] <ORG> <KIND> <SUBJECT>
```

### Arguments

- `<ORG>`
- `<KIND>`
- `<SUBJECT>`

### Options

- `--scope <SCOPE>`: Default: `both`.

## pyn org policy remove

Remove an allow or deny rule.

### Usage

```text
pyn org policy remove [OPTIONS] <ORG> <EFFECT> <KIND> <SUBJECT>
```

### Arguments

- `<ORG>`
- `<EFFECT>`: `allow` or `deny`.
- `<KIND>`
- `<SUBJECT>`

## pyn org settings

Show and change an organization's repository defaults (owners only).

### Usage

```text
pyn org settings [OPTIONS] <COMMAND>
```

## pyn org settings show

Show the settings.

### Usage

```text
pyn org settings show [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn org settings set

Change the settings; one left out is cleared.

### Usage

```text
pyn org settings set [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

### Options

- `--exclusive-read-only <EXCLUSIVE_READ_ONLY>`: Whether exclusive files are read-only until their lock is held, for repositories whose `.pyn/pyn.toml` does not say. `unset` follows the built-in default (on). Values: `on`, `off`, `unset`.
- `--base-role <BASE_ROLE>`: The base role new repositories start with: `reader`, `writer`, `maintainer` or `admin`; `none` for none. Existing repositories keep theirs.
