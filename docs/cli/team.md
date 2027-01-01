---
title: "pyn team"
description: "Create and manage an organization's teams, and grant them roles on its repositories."
audience: user
---

# pyn team

Create and manage an organization's teams, and grant them roles on its repositories.

See also: [Organizations](../concepts/repositories.md#organizations), [Access](../concepts/access.md).

## Usage

```text
pyn team [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn team create`](#pyn-team-create)
- [`pyn team list`](#pyn-team-list)
- [`pyn team show`](#pyn-team-show)
- [`pyn team delete`](#pyn-team-delete)
- [`pyn team member`](#pyn-team-member)
- [`pyn team member add`](#pyn-team-member-add)
- [`pyn team member role`](#pyn-team-member-role)
- [`pyn team member remove`](#pyn-team-member-remove)
- [`pyn team grant`](#pyn-team-grant)
- [`pyn team revoke`](#pyn-team-revoke)
- [`pyn team access`](#pyn-team-access)

## pyn team create

Create a team (organization owners only).

### Usage

```text
pyn team create [OPTIONS] <ORG> <NAME>
```

### Arguments

- `<ORG>`
- `<NAME>`: Display name; the slug is derived from it unless `--slug` is given.

### Options

- `--slug <SLUG>`: 1 to 39 lowercase letters, digits, `-` or `_`, starting with a letter or digit.
- `--description <DESCRIPTION>`

## pyn team list

List an organization's teams.

### Usage

```text
pyn team list [OPTIONS] <ORG>
```

### Arguments

- `<ORG>`

## pyn team show

Show a team with its members and the repositories it holds roles in.

### Usage

```text
pyn team show [OPTIONS] <TEAM>
```

### Arguments

- `<TEAM>`: `org/team`.

## pyn team delete

Delete a team, its memberships and its roles on repositories (owners only).

### Usage

```text
pyn team delete [OPTIONS] <TEAM>
```

### Arguments

- `<TEAM>`: `org/team`.

### Options

- `--yes`: Skip the typed confirmation.

## pyn team member

Add or remove team members and set their roles.

### Usage

```text
pyn team member [OPTIONS] <COMMAND>
```

## pyn team member add

Add an organization member to a team (owners only).

### Usage

```text
pyn team member add [OPTIONS] <TEAM> <USER>
```

### Arguments

- `<TEAM>`: `org/team`.
- `<USER>`

## pyn team member role

Make a team member a `lead` or a plain `member` (owners only). Leads may rename and describe the team.

### Usage

```text
pyn team member role [OPTIONS] <TEAM> <USER> <ROLE>
```

### Arguments

- `<TEAM>`: `org/team`.
- `<USER>`
- `<ROLE>`: `lead` or `member`.

## pyn team member remove

Remove a user from a team (owners only).

### Usage

```text
pyn team member remove [OPTIONS] <TEAM> <USER>
```

### Arguments

- `<TEAM>`: `org/team`.
- `<USER>`

## pyn team grant

Give a team a role on one of the organization's repositories.

### Usage

```text
pyn team grant [OPTIONS] --role <ROLE> <TEAM> <REPO>
```

### Arguments

- `<TEAM>`: `org/team`.
- `<REPO>`: `owner/name` of a repository the organization owns.

### Options

- `--role <ROLE>`: `reader`, `writer`, `maintainer` or `admin`.

## pyn team revoke

Take a team's role on a repository away.

### Usage

```text
pyn team revoke [OPTIONS] <TEAM> <REPO>
```

### Arguments

- `<TEAM>`: `org/team`.
- `<REPO>`

## pyn team access

List the teams that hold a role in a repository.

### Usage

```text
pyn team access [OPTIONS] [REPO]
```

### Arguments

- `[<REPO>]`: `owner/name`; the current repository if omitted.
