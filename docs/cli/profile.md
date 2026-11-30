---
title: "pyn profile"
description: "Show profiles, and edit your own display name, bio, links and avatar."
audience: user
---

# pyn profile

Show profiles, and edit your own display name, bio, links and avatar.

See also: [Profiles](../concepts/profiles.md).

## Usage

```text
pyn profile [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn profile show`](#pyn-profile-show)
- [`pyn profile set`](#pyn-profile-set)
- [`pyn profile avatar`](#pyn-profile-avatar)
- [`pyn profile avatar set`](#pyn-profile-avatar-set)
- [`pyn profile avatar remove`](#pyn-profile-avatar-remove)

## pyn profile show

Show a user's profile and the repositories and organizations you may see; yours when no user is named.

### Usage

```text
pyn profile show [OPTIONS] [USER]
```

### Arguments

- `[<USER>]`

## pyn profile set

Change your profile; fields you leave out stay as they are, and an empty value clears one.

### Usage

```text
pyn profile set [OPTIONS]
```

### Options

- `--name <NAME>`: Display name, at most 64 characters.
- `--bio <BIO>`: A short bio, at most 160 characters.
- `--location <LOCATION>`
- `--company <COMPANY>`
- `--link <LINKS>`: An http(s) link; repeat for up to 5. Giving any replaces the list, and `--link ""` alone clears it.

## pyn profile avatar

Set or remove your avatar.

### Usage

```text
pyn profile avatar [OPTIONS] <COMMAND>
```

## pyn profile avatar set

Upload a png, jpeg or webp image of at most 1 MiB.

### Usage

```text
pyn profile avatar set [OPTIONS] <FILE>
```

### Arguments

- `<FILE>`

## pyn profile avatar remove

Remove your avatar.

### Usage

```text
pyn profile avatar remove [OPTIONS]
```
