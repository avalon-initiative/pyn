---
title: "pyn pr"
description: "Propose, discuss and merge changes between branches as pull requests."
audience: user
---

# pyn pr

Propose, discuss and merge changes between branches as pull requests.

See also: [Pull requests](../concepts/pull-requests.md).

## Usage

```text
pyn pr [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn pr create`](#pyn-pr-create)
- [`pyn pr list`](#pyn-pr-list)
- [`pyn pr show`](#pyn-pr-show)
- [`pyn pr merge`](#pyn-pr-merge)
- [`pyn pr ready`](#pyn-pr-ready)
- [`pyn pr edit`](#pyn-pr-edit)
- [`pyn pr close`](#pyn-pr-close)
- [`pyn pr reopen`](#pyn-pr-reopen)
- [`pyn pr comment`](#pyn-pr-comment)
- [`pyn pr review`](#pyn-pr-review)
- [`pyn pr reviews`](#pyn-pr-reviews)
- [`pyn pr dismiss`](#pyn-pr-dismiss)
- [`pyn pr threads`](#pyn-pr-threads)
- [`pyn pr resolve`](#pyn-pr-resolve)
- [`pyn pr reviewers`](#pyn-pr-reviewers)
- [`pyn pr candidates`](#pyn-pr-candidates)
- [`pyn pr rule`](#pyn-pr-rule)

## pyn pr create

Propose merging a branch into another; the current branch into the default branch unless told otherwise.

### Usage

```text
pyn pr create [OPTIONS] --title <TITLE>
```

### Options

- `-t, --title <TITLE>`
- `-b, --body <BODY>`: The description.
- `-F, --body-file <BODY_FILE>`: Read the description from a file (`-` for standard input).
- `--draft`: Open it as a draft, which cannot be merged until `pyn pr ready` marks it ready.
- `--base <BASE>`: The branch to merge into; the default branch if omitted.
- `--head <HEAD>`: The branch to propose; the workspace's branch if omitted.
- `-a, --assignee <ASSIGNEES>`: People to assign, comma-separated or repeated; `@me` for yourself.

## pyn pr list

List pull requests, newest first.

### Usage

```text
pyn pr list [OPTIONS]
```

### Options

- `--state <STATE>`: `open` (the default), `merged`, `closed` or `all`. Default: `open`.
- `--author <AUTHOR>`
- `-a, --assignee <ASSIGNEE>`: Only pull requests assigned to this account; `@me` for yours.
- `--base <BASE>`
- `--head <HEAD>`
- `--limit <LIMIT>`: Default: `30`.

## pyn pr show

Show a pull request: its state, mergeability, changes, locks, description and discussion.

### Usage

```text
pyn pr show [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `--commits`: Also list its commits.

## pyn pr merge

Merge a pull request into its base branch.

### Usage

```text
pyn pr merge [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `--no-ff`: Always make a merge commit.
- `--ff-only`: Refuse unless the base can fast-forward.
- `-m, --message <MESSAGE>`: The merge commit's message.

## pyn pr ready

Mark a draft ready for review, or turn a pull request back into a draft with `--undo`.

### Usage

```text
pyn pr ready [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `--undo`

## pyn pr edit

Change a pull request's title, description or assignees.

### Usage

```text
pyn pr edit [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `-t, --title <TITLE>`
- `-b, --body <BODY>`: The new description.
- `-F, --body-file <BODY_FILE>`: Read the new description from a file (`-` for standard input).
- `--add-assignee <ADD_ASSIGNEES>`: People to assign; `@me` for yourself.
- `--remove-assignee <REMOVE_ASSIGNEES>`: People to unassign.

## pyn pr close

Close a pull request without merging.

### Usage

```text
pyn pr close [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

## pyn pr reopen

Reopen a closed pull request.

### Usage

```text
pyn pr reopen [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

## pyn pr comment

Add a comment to a pull request, to one line of its diff (`--path` and `--line`), or to a thread (`--reply`).

### Usage

```text
pyn pr comment [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `-b, --body <BODY>`
- `-F, --body-file <BODY_FILE>`: Read the comment from a file (`-` for standard input).
- `--path <PATH>`: The changed file to comment on.
- `--line <LINE>`: The line, counted in the file on `--side`.
- `--side <SIDE>`: `right` (the head's file, the default) or `left` (the merge base's). Default: `right`.
- `--reply <REPLY>`: Reply to this thread.

## pyn pr review

Review a pull request: approve, request changes or comment.

### Usage

```text
pyn pr review [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `--approve`
- `--request-changes`
- `--comment`
- `-b, --body <BODY>`
- `-F, --body-file <BODY_FILE>`: Read the review from a file (`-` for standard input).

## pyn pr reviews

List a pull request's reviews.

### Usage

```text
pyn pr reviews [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

## pyn pr dismiss

Dismiss an approval or a request for changes.

### Usage

```text
pyn pr dismiss [OPTIONS] --message <MESSAGE> <NUMBER> <REVIEW>
```

### Arguments

- `<NUMBER>`
- `<REVIEW>`

### Options

- `-m, --message <MESSAGE>`

## pyn pr threads

List a pull request's line comment threads.

### Usage

```text
pyn pr threads [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

## pyn pr resolve

Resolve a line comment thread, or reopen it with `--undo`.

### Usage

```text
pyn pr resolve [OPTIONS] <NUMBER> <THREAD>
```

### Arguments

- `<NUMBER>`
- `<THREAD>`

### Options

- `--undo`

## pyn pr reviewers

Ask people to review a pull request, or withdraw the request with `--remove`.

### Usage

```text
pyn pr reviewers [OPTIONS] <NUMBER> <USERS>...
```

### Arguments

- `<NUMBER>`
- `<USERS>...`

### Options

- `--remove`

## pyn pr candidates

List who can be asked to review a pull request; needs to be its author or have the checkin permission.

### Usage

```text
pyn pr candidates [OPTIONS] <NUMBER>
```

### Arguments

- `<NUMBER>`

### Options

- `--search <SEARCH>`: Keep people and teams whose name or display name contains this text.
- `--team <TEAM>`: Keep the members of this team (a slug from the teams listed).

## pyn pr rule

Show the repository's review rule, or change it.

### Usage

```text
pyn pr rule [OPTIONS]
```

### Options

- `--approvals <APPROVALS>`: Approvals a pull request needs to merge, 0 to 10.
- `--dismiss-stale <DISMISS_STALE>`: Count only approvals given on the current head commit: `on` or `off`.
- `--block-on-changes <BLOCK_ON_CHANGES>`: Refuse the merge while changes are requested: `on` or `off`.
