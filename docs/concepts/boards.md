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
board, or `backlog`. Completing can also take `new`, with the `title`, `starts_on` and `ends_on` of a sprint to plan: it is
created under the rules above and receives the open issues, both or neither. `move_to` is required even when nothing is
open, so that the answer does not tell whether the sprint holds open issues the caller cannot read; without it the answer is
`invalid_request` and nothing changes. All open issues move, including those whoever ends the sprint cannot read, which stay
unnamed. Closed issues are not moved anywhere.

A completed sprint shows what happened in it. Completing it records each issue's state (with the close reason) and status,
and listing it later shows those, whatever has happened to the issue since: `issue.state`, `issue.state_reason` and `status`
as they were, `status_name` with the name the status had then, even if it was renamed or removed, and `carried_over` for
those that were open. `is:`, `status:`, the `status` parameter, and grouping and counting by status use the same record.
Titles, assignees, labels and milestones are the current ones, and an issue the caller can no longer read is left out.

This holds for `items?sprint=`, the [sprint items across organizations](#across-organizations) and the command line, and for
a filter without `sprint=` whose `sprint:` parts name one completed sprint, such as `sprint:@previous`. A filter that spans
several sprints, such as `sprint:1,2`, shows the board's issues as they are now.

"Closed" means the issue, not the column: an issue in a status such as "Done" that has no `closes_as` is still open, so
completing the sprint carries it over.

Deleting a completed sprint removes it from the board; the history of what it held is kept.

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
pyn sprint complete --new-sprint "Sprint 4" --starts 2027-02-01 --ends 2027-02-14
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
  `complete` takes `--new-sprint TITLE` with `--starts` and `--ends` instead, to plan the next sprint and move into it.

## Issues on a board

Issues of the organization's repositories are added by hand, and one issue can be on several boards. On each it has one of
that board's statuses or none; an issue on no board has no status. Adding, moving or removing one needs read on the board and
the `checkin` permission on the issue's repository; managing the board is not needed, and does not replace it. An archived or
otherwise read-only repository takes no changes.

Lists and counts include only the issues the caller can read: repositories they cannot, and internal issues they may not see,
are left out, as for [organization milestones](issues.md#organization-milestones). An issue they cannot read answers
`repo_not_found` or `issue_not_found`.

Removing an issue from a board drops its status there. Deleting a board, a repository or the organization removes the items.

Each listed item says in `can_edit` whether the caller may change it: move it, set its status or remove it.

## Order

A board has one manual order of its items, and a new item goes last. `POST /{number}/items/{repo}/{issue}/move` places one
behind another (`after`: `{"repo": "game", "issue": 3}`), or at the start when `after` is left out, and sets `status` in the same
step if given (`null` for none; left out, the status stays). It needs what changing a status needs. Items the caller cannot read
keep their order. The order is read from the list only; no position number is given.

## Filtering, sorting and grouping

`GET /{number}/items?q=` takes a filter. Every part separated by a space must hold.

| Write | Takes |
| --- | --- |
| `status:Todo` | items with that status |
| `status:"In Progress",Done` | any of the values after the comma; quotes hold spaces and commas |
| `-status:Done` | items without it |
| `label:bug`, `milestone:"v1"`, `type:bug` | by label, milestone or type |
| `assignee:alice`, `assignee:@me`, `assignee:@acme/art` | by person, yourself, or team |
| `repo:game` | by repository (`owner/name` works too) |
| `sprint:@current` | the running sprint |
| `sprint:@next`, `sprint:@previous` | the earliest planned after the running one; the last completed |
| `sprint:open`, `sprint:3`, `sprint:"Sprint 3"` | planned or running; by number or title |
| `is:open`, `is:closed` | by issue state |
| `no:assignee`, `has:label` | without or with a `status`, `label`, `assignee`, `sprint` or `milestone` |
| `login`, `"log in"` | title or body holds the text, in any letter case; comments are not searched |
| `14`, `#14` | issue number 14; without `#`, also the text |

- Keys, names and values match in any letter case. `@current`, `@next`, `@previous` and `@me` are worked out each time, so a
  filter that is kept stays current. `current` without `@` means the same, as for `--sprint` on the command line; `next` and
  `previous` do too unless a sprint has that title.
- A value that names nothing the caller can read, and an unknown key, match nothing; excluded with `-`, they exclude nothing.
  Text with a colon is a key unless quoted.
- `status`, `label`, `assignee`, `repo`, `sprint`, `milestone`, `type`, `is`, `no`, `has` and `date` are reserved keys. `date`
  matches nothing yet.
- Team assignees match only for a caller who [may see them](issues.md#who-may-do-what).
- A filter is at most 1024 bytes, 32 parts and 64 comma separated values; a value repeated in a part counts once.

In a [completed sprint](#issues-in-a-sprint)'s list, `status:` takes the names recorded then, and a status removed since
sorts with no status.

`sort` is `manual` (the default), `number`, `title`, `status` (the board's order), `type`, `repo`, `sprint`, `milestone`,
`assignee`, `created` or `updated`, with `-` in front for descending. Items without the value come last; ties keep the manual
order.

`group` is `status`, `assignee`, `label`, `repo`, `sprint`, `milestone` or `type`. The answer then has `groups`, each with a
`value` (null for none) and the `count` of matching items across every page. An item with several labels or assignees counts
in each.

`GET /{number}/filter-values?key=label` lists what may follow `label:`, from the items the caller can read, for suggestions.

`next_after` is an opaque cursor: it keeps the place of the page's last item in the order, so paging goes on if that item is
edited, moved or removed. It is for the same board and `sort`; with any other it is `invalid_request`. An item that changes its
place while pages are read may be listed twice or not at all.

## Saved views

A board keeps up to 50 named **views**, shared by everyone who reads it. A new board has none. Whoever manages the board
creates, changes, duplicates, reorders and deletes them; anyone who reads the board reads them.

| Property | Holds |
| --- | --- |
| `name` | 1 to 64 characters on one line |
| `layout` | `table`, `board` or `roadmap` |
| `filter` | a [filter](#filtering-sorting-and-grouping), as written: `@current`, `@next`, `@previous` and `@me` keep following |
| `sort`, `group` | as for the items list; null for the board's order and no grouping |
| `slice` | a `group` key, or null |
| `hidden_fields`, `column_order` | some of `number`, `title`, `status`, `type`, `assignee`, `label`, `repo`, `sprint`, `milestone`, `created` and `updated`, each once |

`POST /{number}/views` adds a view last; with `from` (a view's id) it starts as that view and only what is sent differs.
Each view has a `version` that goes up when it changes. `PATCH` sends the `version` it was read at and is refused with
`board_view_stale` if the view has changed since; what is omitted stays.

A view does not tell a reader names they cannot read. A repository, label, milestone or team in `filter` that the reader
may not see shows as `@hidden`, which matches nothing; a name that does not exist shows the same way. The stored filter is
unchanged: sending `filter` back exactly as it was shown, or copying the view with `from`, keeps the names. Any other
filter that holds `@hidden` is `invalid_request`. Replacing a filter that shows `@hidden` always counts as a change, even
when the new one equals the stored one, so a guess at a hidden name is not confirmed. The view's name and the free text of
a filter are shown as written.

View changes go to the [audit log](access/audit.md), not to the board's history.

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
| `POST /{number}/sprints/{sprint}/start`, `/complete` | start or complete it; complete takes `?move_to=`, and with `move_to=new` also `title`, `starts_on` and `ends_on`, answering the new sprint as `created` |
| `PUT`, `DELETE /{number}/sprints/{sprint}/items/{repo}/{issue}` | put an issue in the sprint; take it out |
| `GET /{number}/items?q=&status=&sprint=&sort=&group=` | the issues on it, with `counts` per status; `status` is an id or `none`, `sprint` a number, `current` (the running one) or `none`; see [filtering](#filtering-sorting-and-grouping) |
| `GET /{number}/filter-values?key=` | the values a filter key offers |
| `GET`, `POST /{number}/views` | list the [saved views](#saved-views); add one (`name`, `from` and the view's properties) |
| `PATCH`, `DELETE /{number}/views/{id}` | save changes (`version`); delete it |
| `PUT /{number}/views/order` | reorder: every view id once (`views`) |
| `POST /{number}/items/{repo}/{issue}/move` | move it in the [order](#order) (`after`, `status`) |
| `PUT /{number}/items/{repo}/{issue}` | put an issue on it or move it (`status`; none if null or omitted) |
| `DELETE /{number}/items/{repo}/{issue}` | take it off |
| `GET /v1/repos/{owner}/{name}/issues/{number}/boards` | the boards an issue is on; empty to anyone who may not read them |
| `GET`, `PUT /v1/orgs/{org}/board-settings` | read or change the organization's automations |

A refused sprint change answers `sprint_dates_overlap`, `sprint_running`, `sprint_already_started`, `sprint_not_started`,
`sprint_completed`, `sprint_has_open_issues` or `issue_in_sprint`. A refused view change answers `board_view_not_found` or
`board_view_stale`.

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
