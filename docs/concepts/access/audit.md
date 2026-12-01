---
title: "Audit logs"
description: "What the repository, organization and server audit logs record."
audience: user
---

# Audit logs

Part of [Access](../access.md). What is recorded where: the repository, organization and server audit logs.

## Audit

Organization events (created, deleted, members added, removed or changed, teams and their members, repository-creation policy changes) are kept in a separate [organization log](../repositories.md#organizations) for its
owners (`pyn org audit <org>`). Adding a member (by an admin, by registration or as the creator of a repository), changing a member's role, changing what a
role grants, giving a team a role or taking it away, creating or revoking a token or an invitation (never its code), and creating, changing or deleting the repository itself are recorded in that
repository's audit log with the actor and what changed, and are visible to `view_audit`. Server-wide account actions and service credential changes go to
the [server audit log](joining.md#protecting-open-registration), and so do [administrator access sessions](tokens.md#administrator-access-sessions), which are also written to a security log of the affected account. A token's events go to the log of
each repository it is limited to. Token secrets are never recorded, and neither are sign-in sessions.

An entry's `detail` says what happened in words. Times it names are not written into the text but carried in `times`, a map
from name to an RFC 3339 time that clients format for the reader (`pyn audit` shows them after the detail in local time);
it is absent when there are none. The names: `expires_at` (a lock's lease on `checkout`, a token, a service credential,
an invitation of any kind, an administrator access session), `purge_at` (`account_deletion_scheduled`) and `written_at` (the
stranded revision of `version_stranded`). `times` is covered by the entry's [hash](../integrity.md). Entries written before the
field existed keep their times in `detail` (for example `until 2026-11-26 02:53:07.796343 UTC`) and are never rewritten.
