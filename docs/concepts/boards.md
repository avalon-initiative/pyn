---
title: "Boards"
description: "Organization boards and the statuses their teams define: who reads and manages them, and what the history keeps."
audience: user
---

# Boards

An organization has **boards**, each with its own list of **statuses** that its team defines. A board belongs to the
organization or to one of its [teams](repositories.md#teams).

Provisional: boards hold no issues yet. Putting issues on a board, boards shared between teams, sprints, the command line and
the web pages are not built. Boards are reached through the HTTP API (the Boards routes of the
[API reference](../generated/openapi.json)).

## Who may

| Who | May |
| --- | --- |
| organization member | read every board of the organization |
| organization owner | create, edit and delete any board, and its statuses |
| lead of the board's team | the same for their team's boards |

To anyone else the board list answers `org_not_found` and a board `board_not_found`. A change by a member who does not manage
the board is `not_org_owner`. Deleting a team leaves its boards in place, managed by organization owners only; they stay team
boards and do not become organization boards.

## Statuses

A new board has no statuses: none are built in and there are no categories. Statuses are added, renamed, reordered and removed
by whoever manages the board. Each has an `id` that renaming and reordering keep, and a name of 1 to 64 characters that is
unique on the board in any letter case.

Removing a status always says where its items go: `move_to` is the id of another status of the board, or `none`.

## Routes

All start with `/v1/orgs/{org}/boards`.

| Route | Does |
| --- | --- |
| `GET`, `POST` | list the boards; create one (`title`, `description`, `team`) |
| `GET`, `PATCH`, `DELETE /{number}` | read, edit or delete a board |
| `POST /{number}/statuses` | add a status, last |
| `PATCH /{number}/statuses/{id}` | rename it |
| `DELETE /{number}/statuses/{id}?move_to=` | remove it |
| `PUT /{number}/statuses/order` | reorder: every status id once |

Each board answer says in `can_manage` whether the caller may change it. An organization keeps at most 100 boards and a board
50 statuses. Writes count against the [hourly write limit](issues.md#limits) of the account.

A token needs the `issues` resource, `read` or `write`, and must belong to the organization and cover all its repositories; a
sign-in token has it. Its person's role still decides what they may do.

## History and audit

Every change to a board and its statuses is recorded with the ids and names of that time, who made it and when. The history is
kept apart from issue history and survives deleting a status or a board. Each change is also written to the organization's
[audit log](access/audit.md) as `board_changed`. Deleting the organization removes its boards and their history.
