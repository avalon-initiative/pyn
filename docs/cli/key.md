---
title: "pyn key"
description: "Link SSH public keys to your account."
audience: user
---

# pyn key

Link SSH public keys to your account.

See also: [SSH keys](../concepts/access/sign-in.md#ssh-keys).

## Usage

```text
pyn key [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn key add`](#pyn-key-add)
- [`pyn key list`](#pyn-key-list)
- [`pyn key remove`](#pyn-key-remove)

## pyn key add

Add a public key. Without a file, uses ~/.ssh/id_ed25519.pub, id_ecdsa.pub or id_rsa.pub, whichever exists first.

### Usage

```text
pyn key add [OPTIONS] [FILE]
```

### Arguments

- `[<FILE>]`: A public key file (a `.pub` file).

### Options

- `--title <TITLE>`: A name for the key; defaults to the comment in the key.

## pyn key list

List your keys, or another user's with --for (needs manage_users in a repository they belong to).

### Usage

```text
pyn key list [OPTIONS]
```

### Options

- `--for <FOR_USER>`

## pyn key remove

Remove a key by id.

### Usage

```text
pyn key remove [OPTIONS] <ID>
```

### Arguments

- `<ID>`

### Options

- `--for <FOR_USER>`
