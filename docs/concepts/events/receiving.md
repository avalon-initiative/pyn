---
title: "Delivery and receiving"
description: "When events are written, how a receiver verifies and deduplicates them, versioning and stable ids."
audience: operator
---

# Delivery and receiving

Part of [Events](../events.md). When events are written and what a receiver does with each one: verification, replay window, deduplication, versioning and stable ids.

## When events are written

Account, organization, repository, lock, `revision.created`, `repository.storage_cap_changed`, `owner.limits_changed`, `owner.frozen` and `owner.unfrozen` events go into the webhook outbox in the same database
transaction as the change, so a crash never loses one and a refused or rolled-back change leaves none. Each is queued
once per subscription of the right [scope](../webhooks.md#scopes) whose filter matches: a repository's lock events for the repository's webhooks, the others for the server's. `owner.limit_reached` is the exception: it is recorded after the refusal and
throttled (see [`owner.limit_reached`](owners.md#ownerlimit_reached)). Events are queued only when the change really happens: a duplicate name, a missing target or a
refused request raises nothing.

Lock events, `revision.created`, `policy.changed` and the events of one repository (`repository.created`, `repository.renamed`, `repository.deleted`, `repository.storage_cap_changed`) are also queued for the accounts [watching](../repositories.md#watching) it. `member.changed` is not: it names people.

[`policy.changed` and `member.changed`](changes.md) are queued once the change is stored, not in its transaction; every other event here is.

Organization membership changes (adds, invitations and their answers) are audit-log entries in the organization's log, not
webhook events; see [organizations](../repositories.md#organizations).

An account created by open sign-up with email verification raises `account.created` when the address is verified, not
when the unverified name is reserved, so abandoned sign-ups never reach receivers. A repository whose creation is undone
before it finishes (for example, the creator is no longer an organization member) raises `repository.deleted` after its
`repository.created`. Ensuring that a user record exists for a development identity or a token is not an account creation.

## Receiving events

A receiver does four things with every request, in this order. [Delivery](../webhooks.md#delivery) lists the headers.

1. **Verify the signature** on the raw body, before parsing it. Read `t` and every `v1` from `Pyn-Signature`, compute the
   HMAC-SHA256 of `<t>.<raw body>` keyed with your secret text (`whsec_...`) and compare it with each `v1` in constant
   time; one match is enough. During a [rotation](../webhooks.md#secrets) there are two `v1` values, so a receiver that
   knows either secret verifies. Answer `401` and do not process the event when nothing matches.
2. **Apply the replay window.** Reject a request whose `t` is more than 5 minutes from your clock, in either direction,
   so a captured request cannot be replayed later. Every retry is signed again with a fresh `t`, so a late retry still
   passes. Keep your clock synchronised (NTP).
3. **Deduplicate on the delivery id.** Delivery is at least once: a retry after a timeout, a lost answer, or a manual
   [redeliver](../webhooks.md#deliveries-and-redelivery) sends the same event again with the same `Pyn-Delivery` value.
   Store the ids you have processed and acknowledge a repeat without acting on it. The delivery id is per subscription;
   the envelope `id` is per event and identical across subscriptions.
4. **Acknowledge quickly.** Answer any `2xx` within a few seconds and do the work afterwards; the sender gives up on a
   request after 10 seconds and counts it as a failed attempt. Acknowledge types you do not know (see below).

Order is not guaranteed: a retried event can arrive after a newer one. Use `created_at` to order what matters.

```python
import hashlib, hmac, time

def verify(header: str, body: bytes, secrets: list[str], window: int = 300) -> bool:
    parts = dict(p.split("=", 1) for p in header.split(",") if "=" in p and not p.startswith("v1="))
    tags = [p[3:] for p in header.split(",") if p.startswith("v1=")]
    if abs(time.time() - int(parts["t"])) > window:
        return False
    for secret in secrets:
        expected = hmac.new(secret.encode(), f"{parts['t']}.".encode() + body, hashlib.sha256).hexdigest()
        if any(hmac.compare_digest(expected, tag) for tag in tags):
            return True
    return False
```

## Open types and versioning

A subscription chooses from the closed [set of types](../events.md#event-types), but the set grows, so a receiver must ignore a type it does not know (acknowledge it and do nothing) instead of
failing, so new types can be added without breaking anyone. In the same way, new optional
fields may appear in `data`; receivers ignore fields they do not know.

`version` changes only for a breaking change to the envelope or to an existing payload (a field removed, renamed or
changed in meaning). Adding a type or a field does not change it. An event carries the version it was written with.

Payloads name accounts, organizations and repositories by the names the API already shows, and never carry secrets,
password data, tokens or email addresses.

## Stable ids

Names are addresses: a repository can be renamed, and a deleted organization's name can be taken again by someone else.
A receiver that keeps its own data about a tenant must therefore key it by id, never by name. Every payload that names a
user, organization or repository also carries its id, in a field named after the name field with `_id` added
(`user`/`user_id`, `owner`/`owner_id`, `org_id`, `repo_id`).

- A repository id is `r` and 24 lowercase hex digits (96 random bits); a user id is `u` and an organization id is `o`, each
  followed by 24 hex digits. The id of a repository created before ids were exposed is the one it already had, so one
  legacy repository may carry the id `default`. Treat ids as opaque strings.
- The server generates an id when the thing is created and stores it. It is never derived from the name, never changes (a
  rename keeps it), and is never issued again after a delete, so an organization or repository recreated under a deleted name has a new
  id. `repository.renamed` carries the unchanged `repo_id` so a consumer re-keys by name only; `repository.deleted` and
  `organization.deleted` carry the id of what is gone, so a consumer can drop its data.
- The same ids appear in the API: `id` on `RepoInfo`, `OrgInfo`, `AccountInfo`, `TeamInfo` and `GET /v1/me`, `team_id` on a repository's team grants, `owner_id` on `RepoInfo`,
  the limits routes and the usage routes, `repo_id` on repository usage, and `user_id` on the repository `me` route.
- Actors (`actor`) and lock holders (`holder`) are still named only by name: an actor can be a service credential, which
  has no account.
