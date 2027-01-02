---
title: "Boards"
description: "Organization boards, their statuses, sprints and issues: who may read and change them, and what the history keeps."
audience: user
---

# Boards

An organization has **boards**, each with its own list of **statuses** that its team defines, and its own
**sprints**. A board belongs to the organization or to one of its [teams](repositories.md#teams).

Provisional: boards hold issues only, not pull requests. Boards shared between teams and the web pages are not built. Boards
are reached from the [command line](#command-line) and the HTTP API (the Boards routes of the
[API reference](../generated/openapi.json)).

## Who may

| Who | May |
| --- | --- |
| organization member | read every board of the organization |
| organization owner | create, edit and delete any board, and its statuses and sprints |
| lead of the board's team | the same for their team's boards |

To anyone else the board list answers `org_not_found` and a board `board_not_found`. A change by a member who does not manage
the board is `not_org_owner`. Deleting a team leaves its boards in place, managed by organization owners only; they stay team
boards and do not become organization boards.

## Statuses

A new board has no statuses: none are built in and there are no categories. Statuses are added, renamed, reordered and removed
by whoever manages the board. Each has an `id` that renaming and reordering keep, and a name of 1 to 64 characters that is
unique on the board in any letter case.

Removing a status always says where its items go: `move_to` is the id of another status of the board, or `none`.

## Closing statuses

A status may carry a close reason, `closes_as`: `completed`, `not_planned` or `duplicate`. None does until whoever manages
the board sets it, when adding the status or later.

- Moving an issue into such a status, or adding it there, closes the issue with that reason. Moving it between two of them
  updates the reason.
- Moving it from such a status to another, or to none, reopens the issue.
- Reopening an issue, from the board or anywhere else, returns each of its items in a closing status to the status it had
  before, on every board; to none if it had none, or that status was removed or closes too.
- Closing an issue anywhere else leaves its items where they are.
- Changing `closes_as`, or removing a status, closes and reopens nothing. Neither does taking an issue off a board.

Closing and reopening from a board are the same as on the issue: they need the `checkin` permission, which moving an item
already needs, appear in the issue's history, and a reopen takes off the assignees that no longer have a role or access, as
[for any reopen](issues.md#who-may-do-what).

Both automations are on for every organization. An owner turns either off with `PUT /v1/orgs/{org}/board-settings`; members
read them with `GET`:

| Setting | When false |
| --- | --- |
| `move_changes_state` | moving an item neither closes nor reopens its issue |
| `reopen_restores_status` | reopening an issue leaves its items where they are |

## Sprints

A board lasts and holds many sprints. Each has a number on its board, never given twice, a title of 1 to 256 characters and
planned first and last days (`starts_on`, `ends_on`, both included). The planned days of two sprints of one board may not
overlap. A board keeps at most 1000 sprints.

Sprints are started and completed by hand; the dates are the plan and trigger nothing. One sprint runs on a board at a time,
and a completed sprint cannot be started again. The title and dates can be changed, and a sprint deleted, in any state.

### Issues in a sprint

An issue is in at most one planned or running sprint, across all boards. Putting it in a sprint also puts it on the board,
with no status. From another sprint of the same board it moves; while it is in a sprint of another board, the request is
`issue_in_sprint`. Adding and removing need what [changing a board's issues](#issues-on-a-board) needs: managing the board or
the sprint is not needed. Taking an issue off the board takes it out of the sprint. A completed sprint takes no changes
(`sprint_completed`).

Completing a sprint, or deleting one that is not completed, requires `move_to`: another planned or running sprint of the
board, or `backlog`. It is required even when nothing is open, so that the answer does not tell whether the sprint holds open
issues the caller cannot read; without it the answer is `invalid_request` and nothing changes. All open issues move,
including those whoever ends the sprint cannot read, which stay unnamed. Closed issues are not moved anywhere.

A completed sprint keeps what it held: its issues as they were then, closed or carried over. Listing it with
`items?sprint=` says which were carried over (`carried_over`), with each issue's current state and status. Deleting a
completed sprint removes it from the board; the history of what it held is kept.

### Sprint totals

Each sprint says in `issues` how many of the issues the caller can read are `open` and `closed`; for a completed sprint, as
they were when it was completed. On an organization board `hidden` is the number of its issues the caller cannot read, a bare
number, so that everyone reads the same total. On a team's board it is null.

## Command line

[`pyn sprint`](../cli/sprint.md) lists, plans, starts, completes and deletes sprints, shows one and puts issues of the
repository in it or takes them out. [`pyn board`](../cli/board.md) lists boards, shows them and moves an issue to a status.
[`pyn issue list --sprint current`](../cli/issue.md) lists the issues of a sprint. All take `--json`
([documents](../cli-json.md)).

```bash
pyn sprint view --assignee @me          # your issues in the running sprints, by status
pyn issue list --sprint current         # the repository's issues in the running sprints
pyn sprint add 12                       # put issue 12 of this repository in the running sprint
pyn board move 12 "In Progress"
pyn sprint complete --move-to backlog
```

- `--sprint` takes `current` (the running one), `open` (planned or running), a sprint's number or its name in any letter case.
  A name that is all digits is read as a number. `sprint view`, `add` and `complete` use `current` when it is left out, and
  `remove` uses `open`.
- `--org`, `--board` (number or title) and `--repo` narrow what is listed. With none of them, everything you can read is
  listed, with `OWNER`, `BOARD` and `REPO` columns when it spans more than one, and a line on standard error says how to
  narrow it. `sprint` and `board` read `--repo` only when it is typed, not the repository you are in.
- `pyn issue list --sprint` defaults to the repository you are in; `--org` or `--repo` changes that. It does not combine
  with `--author`, `--label`, `--type`, `--milestone`, `--org-milestone` or `--search`.
- A command that changes something does not choose between several boards or sprints: it lists them and stops. `add`,
  `remove` and `move` act on the repository you are in, or `--repo`. When a board already holds the issue, `move` chooses
  only among the boards that do, and fails if none of them has the status.
- `sprint create`, `start`, `complete` and `delete` look only at the boards of the owner of the repository you are in,
  unless `--org` or `--repo` says otherwise; `--board` does not, as numbers and titles repeat across organizations. Outside
  a repository they need `--org` or `--repo`.
- `complete`, and `delete` of a sprint that is not completed, need `--move-to` (`backlog` or a sprint of the board).

## Issues on a board

Issues of the organization's repositories are added by hand, and one issue can be on several boards. On each it has one of
that board's statuses or none; an issue on no board has no status. Adding, moving or removing one needs read on the board and
the `checkin` permission on the issue's repository; managing the board is not needed, and does not replace it. An archived or
otherwise read-only repository takes no changes.

Lists and counts include only the issues the caller can read: repositories they cannot, and internal issues they may not see,
are left out, as for [organization milestones](issues.md#organization-milestones). An issue they cannot read answers
`repo_not_found` or `issue_not_found`.

Removing an issue from a board drops its status there. Deleting a board, a repository or the organization removes the items.

## Routes

All but the last two start with `/v1/orgs/{org}/boards`.

| Route | Does |
| --- | --- |
| `GET`, `POST` | list the boards; create one (`title`, `description`, `team`) |
| `GET`, `PATCH`, `DELETE /{number}` | read, edit or delete a board |
| `POST /{number}/statuses` | add a status, last (`name`, `closes_as`) |
| `PATCH /{number}/statuses/{id}` | rename it or change `closes_as` (`null` clears it) |
| `DELETE /{number}/statuses/{id}?move_to=` | remove it |
| `PUT /{number}/statuses/order` | reorder: every status id once |
| `GET`, `POST /{number}/sprints` | list the sprints; plan one (`title`, `starts_on`, `ends_on`) |
| `GET`, `PATCH`, `DELETE /{number}/sprints/{sprint}` | read, edit or delete a sprint; delete takes `?move_to=` |
| `POST /{number}/sprints/{sprint}/start`, `/complete` | start or complete it; complete takes `?move_to=` |
| `PUT`, `DELETE /{number}/sprints/{sprint}/items/{repo}/{issue}` | put an issue in the sprint; take it out |
| `GET /{number}/items?status=&sprint=` | the issues on it, newest first, with `counts` per status; `status` is an id or `none`, `sprint` a number, `current` (the running one) or `none` |
| `PUT /{number}/items/{repo}/{issue}` | put an issue on it or move it (`status`; none if null or omitted) |
| `DELETE /{number}/items/{repo}/{issue}` | take it off |
| `GET /v1/repos/{owner}/{name}/issues/{number}/boards` | the boards an issue is on; empty to anyone who may not read them |
| `GET`, `PUT /v1/orgs/{org}/board-settings` | read or change the organization's automations |

A refused sprint change answers `sprint_dates_overlap`, `sprint_running`, `sprint_already_started`, `sprint_not_started`,
`sprint_completed`, `sprint_has_open_issues` or `issue_in_sprint`.

Each board answer says in `can_manage` whether the caller may change it. An organization keeps at most 100 boards and a board
50 statuses. Writes count against the [hourly write limit](issues.md#limits) of the account.

A token needs the `issues` resource, `read` or `write`, and must belong to the organization and cover all its repositories; a
sign-in token has it. Its person's role still decides what they may do. Changing items, in sprints too, needs `issues` `write`. Changing the
board settings instead needs `org_administration` `write`, and agent tokens may not.

### Across organizations

Two routes list your own organizations' boards at once. Each shows only what the routes above would show the same
credential: boards of organizations you belong to and whose boards it may read, and issues you can read.

| Route | Does |
| --- | --- |
| `GET /v1/me/boards?org=&repo=&board=&sprint=&sprints=&after=&limit=` | boards with their sprints, a page at a time; with `sprint`, only boards that have it. `sprints=false` leaves sprints and counts out. `repo` (`owner/name`) takes the owner's boards and counts that repository's issues, with `hidden` null |
| `GET /v1/me/sprint-items?org=&repo=&board=&sprint=&assignee=&state=&after=&limit=` | the issues of those sprints, by organization, board and sprint, then newest first |

## History and audit

Every change to a board and its statuses is recorded with the ids and names of that time, who made it and when. So is every
issue added, moved or removed, including those a removed status moves, and every issue put in or taken out of a sprint, or
finished or carried over when one ends. The history is kept apart from issue history and
survives deleting a status, a sprint, a board or a repository. A sprint being created, renamed,
rescheduled, started, completed or deleted is recorded too. Each change to a board, its statuses and its sprints is also
written to the organization's [audit log](access/audit.md) as `board_changed`, as are changes to the board settings. Deleting the organization removes its boards and their history.
