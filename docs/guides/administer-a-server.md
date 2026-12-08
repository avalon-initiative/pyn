---
title: "What a server administrator can see and override"
description: "For server administrators: the server audit log, access to repositories, access sessions, freezing, restrictions and limits."
audience: operator
---

# What a server administrator can see and override

Goal: know what the administrator flag does and does not give, and use the controls that leave a record.

## No automatic role in repositories

Being a server administrator runs the server; it gives no role in anyone's repository. A role comes only from a grant, a
team, a base role or owning the organization, the same as for everyone else, so an administrator sees a private repository
only with one of those, or through an access session.

The flag does give control over accounts and the server, including approving, disabling and deleting accounts, granting the
flag, resetting a non-administrator's two-factor, listing and removing any account's SSH keys, and the controls below.
Whoever can reach the host, the database or the content storage is outside all of these rules, so limit that access too.

## Read the server audit log

Administrators only, signed in on the web or with `pyn login`; fine-grained tokens and service credentials cannot read it.
In the web app: **Admin**, then **Audit log**. The API route is `GET /v1/admin/audit` (`?before=` for older entries,
`?limit=` up to 500). There is no `pyn` command for it.

It holds server-wide events, such as:

- first-run setup, the server access mode, the registration mode, server invitations and announcements;
- accounts added, approved, disabled, enabled, renamed or deleted, and administrator flags granted or revoked;
- changes to email addresses, two-factor factors, passkeys and linked external identities;
- organizations created or deleted through server administration (`pyn admin org`);
- limits, freezes and repository restrictions;
- webhook subscriptions, service credentials and refused uses of them;
- access sessions.

It is not a copy of the repository or organization logs.

## Control who can create accounts

```bash
pyn admin registration            # show the mode and sign-up protections
pyn admin registration invite     # open, invite or closed
```

The change needs a full-scope administrator sign-in, and a fresh second-factor check if the account has a second factor. See
[changing the registration mode](../concepts/access/joining.md#changing-the-registration-mode).

## Access sessions

An access session lets an administrator act as another account for one hour, for a stated reason, to see what that account
sees. It is not covert: the account is told, and the web app shows it a banner while a session is active. The start, the
end and what was reached are written to the server log and to the account's security log, and anything changed carries
`acting_admin` with the administrator's name. A session cannot manage the account's credentials, decide who may reach a
repository, or administer the server.

How sessions work and what they reach:
[administrator access sessions](../concepts/access/tokens.md#administrator-access-sessions). Any administrator can see and
end sessions:

```bash
pyn admin access-session list
pyn admin access-session end <id>
```

## Freeze an owner or restrict a repository

Neither deletes anything, and the reason you give is shown to those affected.

```bash
pyn admin freeze acme --reason "abuse report under review"   # every write under the owner is refused
pyn admin frozen acme
pyn admin unfreeze acme

pyn admin repo read-only alice/game --reason "copyright notice"
pyn admin repo disable alice/game --reason "policy report"   # reads are refused too
pyn admin repo enable alice/game
```

Locks can still be released and force-unlocked while an owner is frozen or a repository is read-only. See
[freezing an owner](../concepts/limits.md#freezing-an-owner) and
[restricting a repository](../concepts/access/roles.md#restricting-a-repository).

## Set limits

Limits on repositories, organization members, owned organizations and stored content are off unless set.

```bash
pyn admin limits list
pyn admin limits show alice
pyn admin limits set alice --repos 20 --storage 5G
```

See [limits and usage](../concepts/limits.md).

## Related

- [Security model](../security.md), [audit and integrity](audit-and-integrity.md).
- [Requiring two-factor authentication](../concepts/access/sign-in.md#requiring-two-factor-authentication) of every account.
