---
title: "Repository change events"
description: "The payloads of revision.created, policy.changed, member.changed and the test ping event."
audience: operator
---

# Repository change events

Part of [Events](../events.md). Repository events other than [locks](locks.md): a branch moved, the policy changed, access
changed. They go to the [webhooks of the repository](../webhooks.md#repository-webhooks) and to no server subscription.
Every payload names the repository by `owner` and `repo` (its name) with `owner_id` and `repo_id`, and the `actor`.

## `revision.created`

A branch moved to a new head. `kind` is `checkin` (including a bulk changeset), `restore`, `push`, `merge` or `fast_forward`;
`branch` is the branch, `head` its new commit and `previous` its head before, null when it had none. One event per move:
a push of several commits, or a merge that brings many, raises one, and a move that changes nothing raises none. It is
queued in the same transaction as the move, so a refused or rolled-back change raises nothing and a crash loses nothing. A
check-in or push that consumes a lock raises `lock.released` as well; the order between the two events is not promised.
A push by `pyn push` raises it like any push. Creating a branch, deleting one, or tagging moves no
head and raises nothing.

## `policy.changed`

A policy revision (`.pyn/pyn.toml` on the default branch) was recorded and applied, by a check-in, a push or a merge.
`revision` is the file's revision number and `commit` the commit that holds it. A policy change that releases locks also
raises `lock.forced` for each. This event is queued after the policy is applied, in its own transaction: a crash between
the two loses it.

## `member.changed`

Who may do what in the repository changed. Provisional: `change` is the kind and `detail` the audit log's text for it, not a
structured record. `change` is `member_added`, `role_changed`, `role_permissions_changed`, `team_access_set`,
`team_access_removed` or `base_role_changed`. Like `policy.changed`, it is queued right after the change is stored. It names
people, so accounts [watching](../repositories.md#watching) the repository never receive it; `revision.created`,
`policy.changed` and the lock events reach watchers whose level wants them (`all`, or `locks` for the lock events only).

## `ping`

A test delivery sent by `POST /v1/repos/{owner}/{name}/webhooks/{id}/ping` to that webhook alone. `data` holds `owner`,
`owner_id`, `repo`, `repo_id`, `webhook_id` and `actor`. A webhook cannot list it.

## Not raised yet

Branch and pull-request events (a branch created or deleted, a pull request opened, reviewed or merged) do not exist. A
pull request merge raises `revision.created` with `kind` `merge` or `fast_forward` like any other merge.
