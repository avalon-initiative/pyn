---
title: "pyn account"
description: "Manage your own account: email addresses, username and deletion."
audience: user
---

# pyn account

Manage your own account: email addresses, username and deletion.

See also: [Accounts and signing in](../concepts/access/accounts.md#accounts-and-signing-in), [Deleting an account](../concepts/access/accounts.md#deleting-an-account).

## Usage

```text
pyn account [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn account delete`](#pyn-account-delete)
- [`pyn account restore`](#pyn-account-restore)
- [`pyn account status`](#pyn-account-status)
- [`pyn account email`](#pyn-account-email)
- [`pyn account email list`](#pyn-account-email-list)
- [`pyn account email add`](#pyn-account-email-add)
- [`pyn account email primary`](#pyn-account-email-primary)
- [`pyn account email remove`](#pyn-account-email-remove)
- [`pyn account email resend`](#pyn-account-email-resend)
- [`pyn account preferences`](#pyn-account-preferences)
- [`pyn account rename`](#pyn-account-rename)

## pyn account delete

Delete your account. It is disabled now and removed for good after the recovery window.

### Usage

```text
pyn account delete [OPTIONS]
```

### Options

- `--password-stdin`: Read the password from standard input instead of prompting.

## pyn account restore

Cancel a scheduled deletion and use the account again; sign in first with `pyn login`.

### Usage

```text
pyn account restore [OPTIONS]
```

## pyn account status

Show whether the account is scheduled for deletion and when it is removed.

### Usage

```text
pyn account status [OPTIONS]
```

## pyn account email

Add, list and choose your email addresses.

### Usage

```text
pyn account email [OPTIONS] <COMMAND>
```

## pyn account email list

List your addresses.

### Usage

```text
pyn account email list [OPTIONS]
```

## pyn account email add

Add an address; a link is mailed to it to verify it.

### Usage

```text
pyn account email add [OPTIONS] <ADDRESS>
```

### Arguments

- `<ADDRESS>`

## pyn account email primary

Make a verified address the one the server uses for your account.

### Usage

```text
pyn account email primary [OPTIONS] <ADDRESS>
```

### Arguments

- `<ADDRESS>`

## pyn account email remove

Remove an address.

### Usage

```text
pyn account email remove [OPTIONS] <ADDRESS>
```

### Arguments

- `<ADDRESS>`

## pyn account email resend

Mail the verification link again.

### Usage

```text
pyn account email resend [OPTIONS] <ADDRESS>
```

### Arguments

- `<ADDRESS>`

## pyn account preferences

Show your preferences, or change the ones given; they follow the account to every device.

### Usage

```text
pyn account preferences [OPTIONS]
```

### Options

- `--comment-order <COMMENT_ORDER>`: The order of comments on a pull request. Values: `oldest_first`, `newest_first`.

## pyn account rename

Change your username. The old name becomes free for anyone to take.

### Usage

```text
pyn account rename [OPTIONS] <NEW_NAME>
```

### Arguments

- `<NEW_NAME>`

### Options

- `--yes`: Skip the confirmation.
- `--password-stdin`: Read the password from standard input instead of prompting.
