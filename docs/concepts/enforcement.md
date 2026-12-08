---
title: "Write rules"
description: "The rules every write that moves a branch passes, whichever route it takes: review, locks, paths and policy."
audience: user
---

# Write rules

Every write that moves a branch passes one check on the server before it is stored, whichever route it arrives by. The
routes are the **write paths**:

| Write path | Routes (`/v1/repos/{owner}/{name}/...`) |
| --- | --- |
| check-in | `POST checkin` |
| changeset | `POST changesets` |
| restore | `POST restore` |
| push | `POST push`, `POST push/packed`: new commits, merge commits, and moves onto commits another branch already has |
| merge | `POST merge`: a merge commit or a fast-forward |
| pull request merge | `POST pulls/{number}/merge` |
| conversion | none: the revisions a policy commit makes when it turns paths exclusive ([changing policy](pyn-toml.md#changing-policy)) |

Every other write route moves no branch: locks, uploads, reviews, settings, tags, and creating, renaming or deleting a
branch (the default branch is never renamed or deleted). The server's tests hold each rule against each write path, and
fail when a route that moves a branch is not one of them.

## The rules

**Review.** Once the repository's [review rule](pull-requests.md#the-review-rule) requires approvals, the default branch
takes changes only through an approved pull request. A direct write to it (any write path but a pull request merge) is
refused with `409 review_required` unless the caller is a repository administrator (`manage_roles`). Other branches are not
covered. A pull request merge takes exactly the head commit its approvals were judged at: when the head branch moves on
while the merge is written, the newer commits are not merged. The rule, and a pull request's reviews, are compared again in
the transaction that records the write: a rule that starts requiring approvals, or a review or dismissal that lands in
between, refuses the write with `409 policy_changed`, to be sent again. Provisional: the rule names no branches yet and has no bypass
list beyond administrators.

**Locks.** No write moves an [exclusive](shared-and-exclusive.md) path while another account holds a live lock on it. A
check-in, changeset, restore or pushed commit already needs the writer's own lock for each exclusive path it changes; a
merge, a fast-forward, a pushed merge commit and a push that moves a branch onto existing commits are refused with
`409 lock_held` too, although they need no lock of their own when nobody else holds one. A pull request merge refuses the
same way, as `409 pull_locks_held` listing every holder, and as `409 lock_held` when a lock is taken while the merge is
written. No permission writes over a lock: an account with the `force_unlock` permission removes it first
(`pyn unlock --force`, which releases it and records it in the audit log), then writes. A rename
counts on both sides: renaming a file into an exclusive folder needs the lock on the new path, and renaming one out of it
needs the lock on the old path.

**Spellings.** A write may not add a path that is another spelling of one the branch has: different only in the case of
the extension or in Unicode form (`409 path_collision`). A lock covers every case and Unicode spelling of its path. See
[paths that name one file](pyn-toml.md#paths-that-name-one-file).

**Paths.** A write may not bring a path onto a branch that a client could not write into a work tree on every platform:
under `.pyn/` only `.pyn/pyn.toml` and `.pyn/ignore`, spelled exactly so (only the `.pyn` component is compared
ignoring case, so `.PYN/x` and `.pyn/PYN.toml` are refused too; its Windows short name `pyn~N` at the root is refused), no `.git` or `git~N` component, no Windows
device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0` to `COM9`, `LPT0` to `LPT9`, with any extension), no `:`, `<`, `>`, `"`,
`|`, `?` or `*`, no component ending in a dot or a space, and no drive prefix. Such a path is refused with
`400 invalid_path`, also when a merge or fast-forward would bring it from a branch an older server let it onto. Removing
one is always allowed, so a repository that has one can be cleaned up. The rules are the ones `pyn update`, `pull` and
`clone` apply before writing a file ([path rules for new writes](pyn-toml.md#path-rules-for-new-writes)).

**Policy.** A write is judged under the policy stored at the moment it is written, not the one a server process last read:
the server reads the policy file's revision on the default branch (and on the target branch) when it judges the write, and
the store compares it again in the same transaction that records the write. When a policy commit landed in between, on
this server or another one serving the same database, nothing is written and the answer is `409 policy_changed`; sending
the write again judges it under the new policy (a path that just became exclusive then needs its lock). A write that names
the branch head it builds on (a push, a merge, a fast-forward) is refused by that check first when the policy commit
moved the same branch (`not_fast_forward` or `merge_stale`). A conversion follows the policy commit that made it and is
not judged again. Each commit keeps the policy file's revision it holds, so the check reads a row rather than the history.

A refused write leaves nothing behind: no commit, revision or branch move, and no lock is released.
