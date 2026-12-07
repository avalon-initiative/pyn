---
title: "Audit logs and integrity"
description: "The repository, organization, server and account security logs, who reads each, token permissions and how tampering is detected."
audience: user
---

# Audit logs and integrity

Goal: find the log that holds an event, read it with the right credential and check that history is intact.

## The four logs

| Log | Holds | Who reads it | How | Token permission |
| --- | --- | --- | --- | --- |
| Repository | locks, check-ins, restores, forced unlocks, policy, members, roles, invitations, tokens limited to it, branches and tags, the repository itself | `view_audit` in the repository (`maintainer` and up by default) | `pyn audit`; web: repository **Settings**, **Audit log** | `audit:read` |
| Organization | the organization, its members, invitations, teams, creation policy and settings | organization owners | `pyn org audit <org>`; web: organization **Settings**, **Audit log** | `org_audit:read`, on a token the organization owns |
| Server | account and server-wide actions, service credentials, access sessions | server administrators | web: **Admin**, **Audit log**; `GET /v1/admin/audit` | none: no fine-grained token or service credential can read it |
| Account security | access sessions on one account | that account | `GET /v1/me/access-sessions`, which lists the sessions and what they reached (no route returns the log entries themselves) | none: needs a web or `pyn login` sign-in |

A web sign-in or `pyn login` reaches whatever the person may read; a fine-grained token also needs the permission in the
last column, and never exceeds its creator's role. Token secrets and sign-ins are not recorded. Details:
[audit logs](../concepts/access/audit.md), [tokens](../concepts/access/tokens.md#tokens).

## How tampering shows

Each audit entry carries a hash of its own fields and of the entry before it in the same log, and each file revision is
chained the same way. Altering or removing something in the past breaks the chain.

- The server checks each repository, organization and server entry against its hash when it is read.
- To check a repository's whole history, including the links between entries, run:

  ```bash
  pyn verify -v
  ```

  It exits 1 and prints a line per break. The repository's audit log is included when you have `view_audit` and name no
  path; without it only the files and commits are checked.
- `pyn verify` covers repositories only. The other chains are checked through the API:
  `GET /v1/orgs/{org}/audit/verify` (as for reading that log), `GET /v1/admin/audit/verify` (server administrators) and
  `GET /v1/me/audit/verify` (your own account security log, with a web or `pyn login` sign-in).
  Add `paged=true` for a long log and follow `next_cursor`; a step that already holds about a thousand breaks ends early and
  continues through `next_cursor`. Each account may make 30 steps a minute and gets `too_many_attempts` with `Retry-After` past that.

A chain proves that what is there is consistent, not that nothing was cut off the end, and someone who can write to the
database can recompute it. To detect either, keep a copy of a recent head hash somewhere else, and keep [backups](../deployment/backups.md). The encoding and every check are in
[tamper-evident history](../concepts/integrity.md).
