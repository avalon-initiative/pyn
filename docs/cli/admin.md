---
title: "pyn admin"
description: "Server administration (server administrators and service credentials only)."
audience: user
---

# pyn admin

Server administration (server administrators and service credentials only).

Takes `--json`: see [CLI JSON output](../cli-json.md#success) for the document it prints.

See also: [Administrator access sessions](../concepts/access/tokens.md#administrator-access-sessions), [Configuration](../configuration.md).

## Usage

```text
pyn admin [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn admin user`](#pyn-admin-user)
- [`pyn admin user list`](#pyn-admin-user-list)
- [`pyn admin user add`](#pyn-admin-user-add)
- [`pyn admin user resend-confirmation`](#pyn-admin-user-resend-confirmation)
- [`pyn admin user approve`](#pyn-admin-user-approve)
- [`pyn admin user disable`](#pyn-admin-user-disable)
- [`pyn admin user enable`](#pyn-admin-user-enable)
- [`pyn admin user delete`](#pyn-admin-user-delete)
- [`pyn admin access-session`](#pyn-admin-access-session)
- [`pyn admin access-session start`](#pyn-admin-access-session-start)
- [`pyn admin access-session end`](#pyn-admin-access-session-end)
- [`pyn admin access-session list`](#pyn-admin-access-session-list)
- [`pyn admin grant`](#pyn-admin-grant)
- [`pyn admin revoke`](#pyn-admin-revoke)
- [`pyn admin service-credential`](#pyn-admin-service-credential)
- [`pyn admin service-credential create`](#pyn-admin-service-credential-create)
- [`pyn admin service-credential list`](#pyn-admin-service-credential-list)
- [`pyn admin service-credential revoke`](#pyn-admin-service-credential-revoke)
- [`pyn admin org`](#pyn-admin-org)
- [`pyn admin org create`](#pyn-admin-org-create)
- [`pyn admin org delete`](#pyn-admin-org-delete)
- [`pyn admin freeze`](#pyn-admin-freeze)
- [`pyn admin unfreeze`](#pyn-admin-unfreeze)
- [`pyn admin frozen`](#pyn-admin-frozen)
- [`pyn admin repo`](#pyn-admin-repo)
- [`pyn admin repo disable`](#pyn-admin-repo-disable)
- [`pyn admin repo read-only`](#pyn-admin-repo-read-only)
- [`pyn admin repo enable`](#pyn-admin-repo-enable)
- [`pyn admin repo restriction`](#pyn-admin-repo-restriction)
- [`pyn admin limits`](#pyn-admin-limits)
- [`pyn admin limits list`](#pyn-admin-limits-list)
- [`pyn admin limits show`](#pyn-admin-limits-show)
- [`pyn admin limits set`](#pyn-admin-limits-set)
- [`pyn admin webhook`](#pyn-admin-webhook)
- [`pyn admin webhook create`](#pyn-admin-webhook-create)
- [`pyn admin webhook list`](#pyn-admin-webhook-list)
- [`pyn admin webhook show`](#pyn-admin-webhook-show)
- [`pyn admin webhook update`](#pyn-admin-webhook-update)
- [`pyn admin webhook delete`](#pyn-admin-webhook-delete)
- [`pyn admin webhook rotate`](#pyn-admin-webhook-rotate)
- [`pyn admin webhook retire`](#pyn-admin-webhook-retire)
- [`pyn admin webhook deliveries`](#pyn-admin-webhook-deliveries)
- [`pyn admin webhook redeliver`](#pyn-admin-webhook-redeliver)
- [`pyn admin invite`](#pyn-admin-invite)
- [`pyn admin invite create`](#pyn-admin-invite-create)
- [`pyn admin invite list`](#pyn-admin-invite-list)
- [`pyn admin invite revoke`](#pyn-admin-invite-revoke)
- [`pyn admin announcement`](#pyn-admin-announcement)
- [`pyn admin announcement add`](#pyn-admin-announcement-add)
- [`pyn admin announcement update`](#pyn-admin-announcement-update)
- [`pyn admin announcement show`](#pyn-admin-announcement-show)
- [`pyn admin announcement list`](#pyn-admin-announcement-list)
- [`pyn admin announcement remove`](#pyn-admin-announcement-remove)

## pyn admin user

List and review accounts.

### Usage

```text
pyn admin user [OPTIONS] <COMMAND>
```

## pyn admin user list

List accounts, oldest first.

### Usage

```text
pyn admin user list [OPTIONS]
```

### Options

- `--status <STATUS>`: Only this state: pending_verification, pending_approval, active or disabled.
- `--limit <LIMIT>`: Default: `100`.

## pyn admin user add

Add an account with a one-time password the person must change at first sign-in.

### Usage

```text
pyn admin user add [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--password-stdin`: Read the password from one line of standard input instead of prompting.

## pyn admin user resend-confirmation

Send a fresh confirmation link to an account still waiting on its email address.

### Usage

```text
pyn admin user resend-confirmation [OPTIONS] <USER>
```

### Arguments

- `<USER>`

## pyn admin user approve

Approve an account that waits for approval.

### Usage

```text
pyn admin user approve [OPTIONS] <USER>
```

### Arguments

- `<USER>`

## pyn admin user disable

Disable an account: it cannot sign in and its tokens and keys stop working.

### Usage

```text
pyn admin user disable [OPTIONS] <USER>
```

### Arguments

- `<USER>`

### Options

- `--reason <REASON>`: Shown to administrators, not to the account holder.

## pyn admin user enable

Enable a disabled account.

### Usage

```text
pyn admin user enable [OPTIONS] <USER>
```

### Arguments

- `<USER>`

## pyn admin user delete

Delete a disabled account after the recovery window, or with --now at once. The reason goes in the audit log.

### Usage

```text
pyn admin user delete [OPTIONS] --reason <REASON> <USER>
```

### Arguments

- `<USER>`

### Options

- `--now`: Delete at once instead of after the recovery window.
- `--reason <REASON>`

## pyn admin access-session

Act as an account for at most an hour, for a stated reason; the account is told and it is audited.

### Usage

```text
pyn admin access-session [OPTIONS] <COMMAND>
```

## pyn admin access-session start

Start a session as an account. The secret is printed once and works as a bearer token (`PYN_TOKEN`); the session ends by itself after an hour and the account is told.

### Usage

```text
pyn admin access-session start [OPTIONS] --reason <REASON> <USER>
```

### Arguments

- `<USER>`

### Options

- `--reason <REASON>`: One of abuse_report, security_incident, support_request, legal_request, other.
- `--notes <NOTES>`: Required for `other`; the account sees them.

## pyn admin access-session end

End a session now.

### Usage

```text
pyn admin access-session end [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin access-session list

List sessions, newest first, with the routes each called.

### Usage

```text
pyn admin access-session list [OPTIONS]
```

### Options

- `--user <USER>`: Only sessions on this account.
- `--limit <LIMIT>`: Default: `50`.

## pyn admin grant

Make an active account a server administrator.

### Usage

```text
pyn admin grant [OPTIONS] <USER>
```

### Arguments

- `<USER>`

## pyn admin revoke

Take the administrator flag away; the last active administrator cannot be revoked.

### Usage

```text
pyn admin revoke [OPTIONS] <USER>
```

### Arguments

- `<USER>`

## pyn admin service-credential

Create, list and revoke service credentials for automation.

### Usage

```text
pyn admin service-credential [OPTIONS] <COMMAND>
```

## pyn admin service-credential create

Create a credential. Its secret is shown once.

### Usage

```text
pyn admin service-credential create [OPTIONS] --scopes <SCOPES> <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--scopes <SCOPES>`: Comma-separated scopes: manage_accounts, manage_organizations, manage_limits, manage_webhooks, manage_freeze, delete_accounts.
- `--expires-at <EXPIRES_AT>`: Refuse the credential from this instant on (RFC 3339, for example 2027-01-01T00:00:00Z).
- `--allow-from <ALLOW_FROM>`: Comma-separated addresses or CIDR blocks the credential may be used from; default any.
- `--rate-limit <RATE_LIMIT>`: Requests per minute this credential may make; default the server's limit.

## pyn admin service-credential list

List credentials, revoked ones included.

### Usage

```text
pyn admin service-credential list [OPTIONS]
```

## pyn admin service-credential revoke

Revoke a credential by name; its name is never reused.

### Usage

```text
pyn admin service-credential revoke [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

## pyn admin org

Create and delete organizations on behalf of an owner.

### Usage

```text
pyn admin org [OPTIONS] <COMMAND>
```

## pyn admin org create

Create an organization whose first owner is an existing active user.

### Usage

```text
pyn admin org create [OPTIONS] --owner <OWNER> <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--owner <OWNER>`

## pyn admin org delete

Delete an organization that owns no repositories. Its audit log is kept.

### Usage

```text
pyn admin org delete [OPTIONS] <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--yes`: Skip the typed confirmation.

## pyn admin freeze

Freeze a user or organization: it keeps every byte and stays readable, but every write under it is refused.

### Usage

```text
pyn admin freeze [OPTIONS] --reason <REASON> <OWNER>
```

### Arguments

- `<OWNER>`

### Options

- `--reason <REASON>`: Shown to the owner's members.

## pyn admin unfreeze

Lift a freeze.

### Usage

```text
pyn admin unfreeze [OPTIONS] <OWNER>
```

### Arguments

- `<OWNER>`

## pyn admin frozen

Show whether a user or organization is frozen.

### Usage

```text
pyn admin frozen [OPTIONS] <OWNER>
```

### Arguments

- `<OWNER>`

## pyn admin repo

Disable one repository or make it read-only, with a reason its readers see; undo it the same way.

### Usage

```text
pyn admin repo [OPTIONS] <COMMAND>
```

## pyn admin repo disable

Refuse every read and write of the repository; it keeps every byte.

### Usage

```text
pyn admin repo disable [OPTIONS] --reason <REASON> <REPO>
```

### Arguments

- `<REPO>`: owner/name.

### Options

- `--reason <REASON>`: Shown to everyone who can see the repository.

## pyn admin repo read-only

Refuse every write of the repository; reads and releasing locks continue.

### Usage

```text
pyn admin repo read-only [OPTIONS] --reason <REASON> <REPO>
```

### Arguments

- `<REPO>`: owner/name.

### Options

- `--reason <REASON>`: Shown to everyone who can see the repository.

## pyn admin repo enable

Lift a restriction.

### Usage

```text
pyn admin repo enable [OPTIONS] <REPO>
```

### Arguments

- `<REPO>`: owner/name.

## pyn admin repo restriction

Show whether the repository is restricted.

### Usage

```text
pyn admin repo restriction [OPTIONS] <REPO>
```

### Arguments

- `<REPO>`: owner/name.

## pyn admin limits

Optional per-owner limits on repositories, members and stored content.

### Usage

```text
pyn admin limits [OPTIONS] <COMMAND>
```

## pyn admin limits list

List the owners that have limits of their own, and the server default when one is set.

### Usage

```text
pyn admin limits list [OPTIONS]
```

## pyn admin limits show

Show one owner's limits and where each comes from.

### Usage

```text
pyn admin limits show [OPTIONS] <OWNER>
```

### Arguments

- `<OWNER>`

## pyn admin limits set

Change an owner's own limits; fields you leave out stay as they are.

### Usage

```text
pyn admin limits set [OPTIONS] <OWNER>
```

### Arguments

- `<OWNER>`

### Options

- `--repos <REPOS>`: Repositories the owner may have: a number, or `default` to follow the server default.
- `--members <MEMBERS>`: Members an organization may have; organizations only.
- `--owned-orgs <OWNED_ORGS>`: Organizations a user may own; users only.
- `--storage <STORAGE>`: Stored content: bytes, or a number with a K, M, G or T suffix (1024-based).

## pyn admin webhook

Webhook subscriptions for lifecycle events, and their signing secrets.

### Usage

```text
pyn admin webhook [OPTIONS] <COMMAND>
```

## pyn admin webhook create

Create a subscription. Its signing secret is printed once on stdout.

### Usage

```text
pyn admin webhook create [OPTIONS] --url <URL> <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--url <URL>`: Where deliveries are sent: https only, no user name or password.
- `--event <EVENTS>`: Event types to deliver, comma-separated or repeated; every type when left out.
- `--disabled`: Create it turned off.

## pyn admin webhook list

List subscriptions.

### Usage

```text
pyn admin webhook list [OPTIONS]
```

## pyn admin webhook show

Show one subscription and its active secrets (never their values).

### Usage

```text
pyn admin webhook show [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin webhook update

Change a subscription; fields you leave out stay as they are.

### Usage

```text
pyn admin webhook update [OPTIONS] <ID>
```

### Arguments

- `<ID>`

### Options

- `--name <NAME>`
- `--url <URL>`
- `--event <EVENTS>`: Replace the event types, comma-separated or repeated.
- `--all-events`: Deliver every event type.
- `--enable`
- `--disable`

## pyn admin webhook delete

Delete a subscription with its secrets and deliveries.

### Usage

```text
pyn admin webhook delete [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin webhook rotate

Add a second active secret, printed once on stdout. The old one keeps signing until you retire it.

### Usage

```text
pyn admin webhook rotate [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin webhook retire

Stop signing with one active secret, once receivers use the new one.

### Usage

```text
pyn admin webhook retire [OPTIONS] <ID> <SECRET_ID>
```

### Arguments

- `<ID>`
- `<SECRET_ID>`

## pyn admin webhook deliveries

List a subscription's deliveries, newest event first.

### Usage

```text
pyn admin webhook deliveries [OPTIONS] <ID>
```

### Arguments

- `<ID>`

### Options

- `--status <STATUS>`: Only this status: pending, delivered or failed.
- `--limit <LIMIT>`: Page size (server default 50, at most 200).
- `--before <BEFORE>`: Continue after a page: the event id printed at its end.

## pyn admin webhook redeliver

Queue a delivery again now. It keeps its delivery id, so receivers can dedupe.

### Usage

```text
pyn admin webhook redeliver [OPTIONS] <ID> <DELIVERY_ID>
```

### Arguments

- `<ID>`
- `<DELIVERY_ID>`

## pyn admin invite

Invitations to the server itself: a one-time code, optionally emailed, with an optional role.

### Usage

```text
pyn admin invite [OPTIONS] <COMMAND>
```

## pyn admin invite create

Create an invitation; its code is shown once.

### Usage

```text
pyn admin invite create [OPTIONS]
```

### Options

- `--email <EMAIL>`: Send the code to this address when the server has a mailer.
- `--days <DAYS>`: Days the code works, 1 to 90; the server's default is 7.
- `--repo <REPO>`: Also give a role in this personal repository, written owner/name (with --role).
- `--org <ORG>`: Also make the person a member of this organization with --role (owner or member).
- `--role <ROLE>`: The role in the repository or organization.

## pyn admin invite list

List invitations, newest first; never their codes.

### Usage

```text
pyn admin invite list [OPTIONS]
```

## pyn admin invite revoke

Revoke an unused invitation by its id.

### Usage

```text
pyn admin invite revoke [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin announcement

Short announcements every signed-in user sees, newest first.

### Usage

```text
pyn admin announcement [OPTIONS] <COMMAND>
```

## pyn admin announcement add

Publish an announcement; it expires in 7 days unless told otherwise.

### Usage

```text
pyn admin announcement add [OPTIONS] <TITLE>
```

### Arguments

- `<TITLE>`: 1 to 200 characters.

### Options

- `--link <LINK>`: An http or https address to read more.
- `-b, --body <BODY>`: A Markdown body, shown on the announcement's own page.
- `-F, --body-file <BODY_FILE>`: Read the body from a file (`-` for standard input).
- `--expires-in <EXPIRES_IN>`: Expire this long from now: hours or days, such as `12h` or `3d`.
- `--no-expiry`: Keep it until it is removed.

## pyn admin announcement update

Edit an announcement; options left out stay as they are.

### Usage

```text
pyn admin announcement update [OPTIONS] <ID>
```

### Arguments

- `<ID>`

### Options

- `--title <TITLE>`
- `--link <LINK>`: An http or https address; blank removes it.
- `-b, --body <BODY>`: A Markdown body; blank removes it.
- `-F, --body-file <BODY_FILE>`: Read the body from a file (`-` for standard input).
- `--expires-in <EXPIRES_IN>`: Expire this long from now, which extends or revives it: hours or days, such as `12h` or `3d`.
- `--no-expiry`: Keep it until it is removed.

## pyn admin announcement show

Show one announcement with its whole body.

### Usage

```text
pyn admin announcement show [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn admin announcement list

List announcements that have not expired, newest first.

### Usage

```text
pyn admin announcement list [OPTIONS]
```

### Options

- `--limit <LIMIT>`: Default: `20`.
- `--all`: Include expired announcements (server administrators).

## pyn admin announcement remove

Remove an announcement by its id.

### Usage

```text
pyn admin announcement remove [OPTIONS] <ID>
```

### Arguments

- `<ID>`
