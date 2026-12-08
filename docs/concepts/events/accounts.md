---
title: "Account events"
description: "The payloads of the account.* events."
audience: operator
---

# Account events

Part of [Events](../events.md). The `account.*` events and their payloads.

## `account.created`

A new account exists: sign-up, first sign-in with an external provider, or an administrator creating it.

`data`: `user`, `user_id`; `pending_approval` is true when an administrator must approve it before it can sign in. No email or credential is ever included.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.created",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "pending_approval": true
  }
}
```

## `account.approved`

An administrator approved an account that was waiting.

`data`: `user`, `user_id`; `actor`, the administrator or service credential.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.approved",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "root"
  }
}
```

## `account.disabled`

An administrator disabled an account.

`data`: `user`, `user_id`, `actor`, and `reason` (null when none was given).

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.disabled",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "root",
    "reason": "spam"
  }
}
```

## `account.enabled`

An administrator lifted a disable.

`data`: `user`, `user_id`, `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.enabled",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "root"
  }
}
```

## `account.deletion_scheduled`

An account was disabled and scheduled for deletion: by its holder (`by_owner` true, who can restore it until `purge_at`) or by an administrator, who gives a reason.

`data`: `user`, `user_id`, `actor`, `by_owner`, `reason` (null for self-service) and `purge_at`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.deletion_scheduled",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "alice",
    "by_owner": true,
    "reason": null,
    "purge_at": "2026-04-03T05:06:07Z"
  }
}
```

## `account.deletion_restored`

The account holder cancelled a scheduled deletion; the account is enabled again.

`data`: `user`, `user_id`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.deletion_restored",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902"
  }
}
```

## `account.deleted`

An account was purged: its sessions, tokens, keys, linked identities, invitations and memberships are gone and its email address is free. The name stays reserved. `actor` is the administrator, or `@account-deletion` when the server's timers did it.

`data`: `user`, `user_id`, `actor`, `reason` (null for a timer).

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.deleted",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "user": "alice",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "root",
    "reason": "inactive for years"
  }
}
```

## `account.renamed`

An account changed its username ([renames](../access/accounts.md#changing-your-username)). The old name is free for anyone to take.

`data`: `old_name`, `new_name`, `user_id` (unchanged by the rename), `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "account.renamed",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "old_name": "alice",
    "new_name": "alice-w",
    "user_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "alice"
  }
}
```
