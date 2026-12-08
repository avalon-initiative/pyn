---
title: "Owner limit events"
description: "The payloads of the owner.* events: limits changed or reached, frozen and unfrozen."
audience: operator
---

# Owner limit events

Part of [Events](../events.md). The `owner.*` events and their payloads.

## `owner.limits_changed`

An administrator or service credential set an owner's own [limits](../limits.md).

`data`: `owner`, `owner_id`, `kind` (`user` or `org`), `limits` (the owner's own values after the change; null means the server default applies), `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "owner.limits_changed",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "kind": "org",
    "limits": {
      "repositories": 10,
      "members": null,
      "owned_orgs": null,
      "storage_bytes": 1073741824
    },
    "actor": "root"
  }
}
```

## `owner.frozen`

An administrator or service credential froze an owner: every write under it is refused until it is unfrozen
([freezing an owner](../limits.md#freezing-an-owner)). Freezing an owner that is already frozen raises it again with the new reason.

`data`: `owner`, `owner_id`, `kind` (`user` or `org`), `reason`, `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "owner.frozen",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "kind": "org",
    "reason": "plan lapsed",
    "actor": "billing"
  }
}
```

## `owner.unfrozen`

A freeze was lifted. Unfreezing an owner that is not frozen raises nothing.

`data`: `owner`, `owner_id`, `kind`, `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "owner.unfrozen",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "kind": "org",
    "actor": "billing"
  }
}
```

## `owner.limit_reached`

An operation was refused because the owner is at one of its limits. Recorded in the webhook outbox on repository, member, storage and lock limit refusals; a storage refusal is a
check-in, push, merge or changeset that would add content past the owner's storage limit, while an upload past a repository's unreferenced-upload ceiling raises no event. Each owner and limit
is admitted at most once per hour, measured from its last recorded event using the store's clock. Admission and
outbox fan-out are atomic, including across service instances sharing Postgres. The refusal error is unchanged
if event recording fails. Repository-scoped limits name the repository owner, including when a different user hits a lock limit. For locks the `value` is the
repository's lock cap, not an owner limit, and the admission hour is shared across the owner's repositories.

When the store uses the caller's clock, a replica running behind is suppressed until it catches up to the admission window;
a replica running ahead can push `last_event_at` into the future. Postgres uses the database clock by default.

`data`: `owner`, `owner_id`, `limit` (`repositories`, `members`, `storage_bytes` or `locks`), `value` (the limit in force; for locks, the repository's lock cap). It names no actor: the refused caller is not part of the event.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "owner.limit_reached",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "limit": "repositories",
    "value": 10
  }
}
```
