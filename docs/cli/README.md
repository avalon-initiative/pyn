---
title: "CLI commands"
description: "Every `pyn` command with its arguments, options and environment variables, and the exit codes they share."
audience: user
---

# CLI commands

One page per `pyn` command, generated from the command's own help by `make cli-docs`; `make check` fails when a page is stale. `pyn <command> --help` prints the same text. Where pyn follows or departs from git, [Git compatibility](../concepts/git-compatibility.md) has the details per area.

## Options for every command

These go before the command (`pyn --server https://pyn.example.com lock a.umap`); `--repo` and `--json` also go after it. `--json` turns the output of the commands that support it into one JSON document: see [CLI JSON output](../cli-json.md).

- `--server <SERVER>`: The server to talk to; falls back to the workspace's setting, then your user setting, then localhost. Environment: `PYN_SERVER`.
- `--token <TOKEN>`: API token to sign in with; defaults to the sign-in saved by `pyn login`. A value on the command line is visible in the process list: pass `-` to read the token from standard input, or use the PYN_TOKEN environment variable. Environment: `PYN_TOKEN`.
- `--user <USER>`: Dev identity sent as X-Pyn-User; only works against a server running with PYN_DEV_AUTH. Environment: `PYN_USER`.
- `--repo <REPO>`: The repository as owner/name; falls back to the workspace's setting, then your user setting. Environment: `PYN_REPO`.
- `--json`: Machine-readable output for whoami, version --check, status, branch, log, locks, lock, unlock, files, ls, summary, activity and admin access-session; see docs/cli-json.md.

## Exit codes

Every command shares these, following git (see the [conventions](../concepts/git-compatibility.md#conventions)); a command whose page lists its own exit status adds to them.

| Code | Meaning |
| --- | --- |
| `0` | Success, including when the reader of standard output goes away early (`pyn log \| head -1`). |
| `1` | An unknown command, a git command pyn does not support yet, or a refusal such as a git repository refusing a pyn-server-only command. `diff --exit-code` and `diff --quiet` also exit `1` when there are differences, as in git. |
| `128` | A failure; the message starts with `fatal: `. |
| `129` | A usage error: an unknown flag, a missing argument, or `--json` on a command that does not take it. |

## Commands

In the order `pyn --help` lists them.

| Command | Description |
| --- | --- |
| [`login`](login.md) | Sign in with a user name and password and remember it for this server. |
| [`logout`](logout.md) | Forget the saved sign-in for this server and end that session. |
| [`register`](register.md) | Create an account. Invite-only servers need --invite; open servers that verify addresses need --email. |
| [`account`](account.md) | Manage your own account: email addresses, username and deletion. |
| [`password`](password.md) | Change your own password. |
| [`clone`](clone.md) | Download a repository into a new folder: from a pyn server, or from a git URL into a git repository. |
| [`repo`](repo.md) | Create, list and delete repositories. |
| [`org`](org.md) | Create, inspect and delete organizations, and manage who belongs to them. |
| [`invitation`](invitation.md) | List, accept and decline your invitations to organizations. |
| [`team`](team.md) | Create and manage an organization's teams, and grant them roles on its repositories. |
| [`branch`](branch.md) | List, create, rename or delete branches. |
| [`switch`](switch.md) | Switch the workspace to another branch. |
| [`checkout`](checkout.md) | Switch branches, or restore files from the workspace's revisions or from another commit (`pyn lock` takes a lock). |
| [`merge`](merge.md) | Merge a branch into the current branch. |
| [`pr`](pr.md) | Propose, discuss and merge changes between branches as pull requests. |
| [`tag`](tag.md) | Create, list and delete tags; on a pyn server they stay in the local store and are never pushed. |
| [`stash`](stash.md) | Save, list and restore local changes (a git repository only). |
| [`worktree`](worktree.md) | Manage linked work trees of a repository (a git repository only). |
| [`submodule`](submodule.md) | Initialize, update and inspect nested repositories recorded as gitlinks (a git repository only). |
| [`clean`](clean.md) | Remove untracked files from the work tree (a git repository only). |
| [`grep`](grep.md) | Search the work tree, the index (--cached) or revisions for a pattern, as `git grep` (a git repository only). |
| [`bisect`](bisect.md) | Find the commit that introduced a change by binary search, as `git bisect` (a git repository only). |
| [`blame`](blame.md) | Show what commit last changed each line of a file, as `git blame` (a git repository only). |
| [`annotate`](annotate.md) | Like `blame`, in `git annotate`'s layout (a git repository only). |
| [`reflog`](reflog.md) | Show, check and prune the reflog (a git repository only). |
| [`lfs`](lfs.md) | Track paths with Git LFS, and fetch, pull, push, list and prune its objects (a git repository only). |
| [`rebase`](rebase.md) | Reapply the current branch's commits on top of another base (a git repository only). |
| [`migrate`](migrate.md) | Convert a workspace made before local commits to one that keeps them (a pyn server only). |
| [`cherry-pick`](cherry-pick.md) | Apply the changes of existing commits as new commits on the current branch. |
| [`revert`](revert.md) | Undo the changes of existing commits with new commits on the current branch. |
| [`reset`](reset.md) | Drop unpublished local commits, keeping their changes staged (--soft) or in the files (default), or discarding them (--hard, asks for confirmation). |
| [`remote`](remote.md) | List and edit remotes; a pyn server has one, `origin`, set by `pyn config`. |
| [`fetch`](fetch.md) | Download objects and refs from a git remote, or the server's new commits into the local store. |
| [`pull`](pull.md) | Fetch, then merge the result into the current branch. |
| [`push`](push.md) | Upload commits and refs to a git remote, or publish local commits to the pyn server. |
| [`ls-remote`](ls-remote.md) | List the references in a remote git repository (ssh or smart HTTP; works anywhere). |
| [`bundle`](bundle.md) | Create, verify and unpack git bundle files (works anywhere; creating needs a git repository). |
| [`status`](status.md) | Show what differs between this workspace and the server. |
| [`init`](init.md) | Start a pyn repository in a folder that is not tracked yet (`pyn convert` adopts a git repository). |
| [`init-git`](init-git.md) | Start a new repository used like git: a real `.git` written by pyn, plus pyn's own folder. |
| [`convert`](convert.md) | Adopt an existing git repository (hide `.pyn/` from git), or move it between homes keeping its history: `--home git` from a pyn server workspace, `--home pyn` from a git repository. |
| [`update`](update.md) | Fetch new and newer files; files with local changes are left alone. |
| [`diff`](diff.md) | Show changes between the workspace and a commit, between two commits, or since the last update. |
| [`rev-parse`](rev-parse.md) | Print the object ids revisions name, and facts about the repository (a git repository only). |
| [`check-attr`](check-attr.md) | Show the attributes that apply to paths (a git repository only). |
| [`ls-files`](ls-files.md) | Show the files in the index and the work tree (a git repository only). |
| [`ls-tree`](ls-tree.md) | List the contents of a tree object (a git repository only). |
| [`cat-file`](cat-file.md) | Show an object's type, size or content (a git repository only). |
| [`verify-commit`](verify-commit.md) | Check the signature of commits (a git repository only). |
| [`verify-tag`](verify-tag.md) | Check the signature of tags (a git repository only). |
| [`show-ref`](show-ref.md) | List the refs and the ids they point at (a git repository only). |
| [`sparse-checkout`](sparse-checkout.md) | Choose which tracked files the work tree holds (a git repository only). |
| [`count-objects`](count-objects.md) | Count loose objects and packs and the space they take (a git repository only). |
| [`fsck`](fsck.md) | Check the connectivity and validity of the objects (a git repository only). |
| [`prune`](prune.md) | Remove unreachable loose objects (a git repository only). |
| [`gc`](gc.md) | Clean up and optimize the repository's storage (a git repository only). |
| [`pack-refs`](pack-refs.md) | Pack loose refs into one file (a git repository only). |
| [`prune-packed`](prune-packed.md) | Remove loose objects that a pack also holds (a git repository only). |
| [`pack-objects`](pack-objects.md) | Write a pack of the listed objects (a git repository only). |
| [`unpack-objects`](unpack-objects.md) | Unpack a pack read from standard input into loose objects (a git repository only). |
| [`maintenance`](maintenance.md) | Run housekeeping tasks and register the repository for them (a git repository only). |
| [`repack`](repack.md) | Pack objects into packs and drop what they replace (a git repository only). |
| [`shortlog`](shortlog.md) | Summarize the history by author (a git repository only). |
| [`check-mailmap`](check-mailmap.md) | Show the canonical name and email of contacts (a git repository only). |
| [`describe`](describe.md) | Name a commit after the nearest tag it descends from (a git repository only). |
| [`name-rev`](name-rev.md) | Name a commit relative to the refs that reach it (a git repository only). |
| [`format-patch`](format-patch.md) | Write commits as patch emails (a git repository only). |
| [`apply`](apply.md) | Apply a patch to the files and optionally the index (a git repository only). |
| [`am`](am.md) | Apply patch emails from a mailbox and commit them (a git repository only). |
| [`show`](show.md) | Show a commit: its message and what it changed (the newest commit if none is named). |
| [`config`](config.md) | Read and write settings, per workspace or for your user; on a git repository also git's `config` flag forms. |
| [`whoami`](whoami.md) | Show who you are signed in as and, in a repository, what you may do there. |
| [`version`](version.md) | Show the pyn version; with --check, ask the server you are signed in to whether a newer release exists. |
| [`profile`](profile.md) | Show profiles, and edit your own display name, bio, links and avatar. |
| [`key`](key.md) | Link SSH public keys to your account. |
| [`invite`](invite.md) | Create, list and revoke invitations. |
| [`user`](user.md) | Add accounts to the current repository (needs manage_users). |
| [`locks`](locks.md) | List live locks in the repository, with --mine yours in every repository, or with --all those across an owner's repositories (--repo then takes a repository name to narrow to). |
| [`files`](files.md) | List files with their mode, head revision and lock. |
| [`ls`](ls.md) | List a folder of the repository (the root by default) with each entry's mode, last change and lock. |
| [`summary`](summary.md) | Show the repository summary: counts, locks and recent activity. |
| [`lock`](lock.md) | Take the lock on exclusive files, each on its own; with --renew, extend the leases of locks you already hold. |
| [`unlock`](unlock.md) | Give up your locks without committing; with --force, remove someone else's (needs force_unlock and a reason). With --force --all, remove the locks the filters select across an owner's repositories, after confirming. |
| [`edit`](edit.md) | Make a read-only exclusive file writable for offline work, without the server and without taking a lock. |
| [`add`](add.md) | Stage changes for the next commit: paths, folders or `.`. An exclusive path needs your lock only to publish. |
| [`rm`](rm.md) | Remove files from the work tree and stage the removal (`--cached` keeps the files). Exclusive paths need your lock. |
| [`mv`](mv.md) | Rename or move files and folders; on a pyn server the move is staged as a deletion and an addition. |
| [`commit`](commit.md) | Commit the staged changes as one unit of work (or the named paths as they are). On a pyn server the commit is local until `pyn push`, except that the path form and a `--no-local-store` workspace publish at once; publishing releases their locks. |
| [`get`](get.md) | Fetch a file's content at a revision (the head if omitted). |
| [`policy`](policy.md) | Inspect policy changes before committing them. |
| [`restore`](restore.md) | Make an older revision the new head (needs the lock and the restore permission, asks for confirmation), or with --staged take paths out of the staged changes. |
| [`activity`](activity.md) | Show recent activity across the repositories you take part in or watch, newest first. |
| [`audit`](audit.md) | Show the audit log, newest first (needs the view_audit permission). |
| [`log`](log.md) | Show a path's revisions, or without a path the repository's, newest first. |
| [`verify`](verify.md) | Check that history is intact: every revision's hash and its link to the one before, and the audit log's chain. |
| [`token`](token.md) | Manage your API tokens. |
| [`setup`](setup.md) | Run first-run setup on a new server: creates the first administrator and records the essentials. |
| [`admin`](admin.md) | Server administration (server administrators and service credentials only). |
| [`watch`](watch.md) | Watch a repository you can read: hear about all its activity (the default), only its locks, or nothing. |
| [`unwatch`](unwatch.md) | Stop watching a repository. |
| [`watching`](watching.md) | List the repositories you watch, with your level in each. |
| [`usage`](usage.md) | Show what you or an organization you own use on the server, and any limits that apply. |
| [`member`](member.md) | List or change who has which role. |
| [`role`](role.md) | List or change what each role grants. |
