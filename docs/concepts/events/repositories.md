---
title: "Organization and repository events"
description: "The payloads of the organization.* and repository.* events."
audience: operator
---

# Organization and repository events

Part of [Events](../events.md). The `organization.*` and `repository.*` events and their payloads.

## `organization.created`

An organization was created, by a user or on behalf of one by an administrator or service credential.

`data`: `name`, `org_id`; `owner`, its first owner, and `owner_id`; `actor`, who made the request.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "organization.created",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "name": "studio",
    "org_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "owner": "alice",
    "owner_id": "u3f9c1a7e5b2d4086a1c7e902",
    "actor": "root"
  }
}
```

## `organization.deleted`

An empty organization was deleted.

`data`: `name`, `org_id` (never issued again), `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "organization.deleted",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "name": "studio",
    "org_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "actor": "alice"
  }
}
```

## `repository.created`

A repository was created.

`data`: `repo_id`, `owner`, `owner_id`, `name`, `visibility` (`public` or `private`), `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "repository.created",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "repo_id": "r5e8a0c3f1b7d92460a4c8e15",
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "name": "game",
    "visibility": "private",
    "actor": "alice"
  }
}
```

## `repository.renamed`

A repository's name changed (it never moves to another owner). Raised only for a name change, not for other setting changes;
an [account rename](../access/accounts.md#changing-your-username) raises `account.renamed` and no event per repository.

`data`: `repo_id` (unchanged), `owner`, `owner_id`, the new `name`, `previous_name`, `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "repository.renamed",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "repo_id": "r5e8a0c3f1b7d92460a4c8e15",
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "name": "game-2",
    "previous_name": "game",
    "actor": "alice"
  }
}
```

## `repository.deleted`

A repository was deleted.

`data`: `repo_id` (never issued again), `owner`, `owner_id`, `name`, `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "repository.deleted",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "repo_id": "r5e8a0c3f1b7d92460a4c8e15",
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "name": "game-2",
    "actor": "alice"
  }
}
```

## `repository.storage_cap_changed`

The owner, an administrator or a `manage_limits` service credential set or removed a repository's own [storage cap](../limits.md#per-repository-storage-cap).

`data`: `repo_id`, `owner`, `owner_id`, `name`, `storage_cap` (bytes; `null` when the repository has no cap of its own), `actor`.

```json
{
  "id": "0f8e6c1a-4b2d-4e7a-9c35-1d6f8a2b7e40",
  "type": "repository.storage_cap_changed",
  "created_at": "2026-03-04T05:06:07Z",
  "server": "https://pyn.example.com",
  "version": 1,
  "data": {
    "repo_id": "r5e8a0c3f1b7d92460a4c8e15",
    "owner": "studio",
    "owner_id": "o7d2e41b90c3a58f6e1d4b7a3",
    "name": "game",
    "storage_cap": 107374182400,
    "actor": "alice"
  }
}
```
