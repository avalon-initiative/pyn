---
title: "Access: roles, permissions and tokens"
description: "Roles, permissions, accounts, sign-in, sessions, two-factor authentication and access tokens."
audience: user
---

# Access: roles, permissions and tokens

Every request is checked against a permission. Health, the OpenAPI document, setup, registration and sign-in are open, and on a
`public` [server](access/joining.md#server-access-mode) so is reading public content such as a
[public repository](repositories.md#visibility); everything else needs credentials. Accounts belong to the server, but roles, permissions, tokens' reach and invitations are per
[repository](repositories.md): being an `admin` of `alice/game` says nothing about `bob/tools`.

## Pages

| Page | Covers |
| --- | --- |
| [Roles and permissions](access/roles.md) | Permissions and roles, the lock rule for exclusive paths, the effective role and base role, and restricting a repository. |
| [Accounts](access/accounts.md) | Accounts and signing in, deleting an account, email addresses, the commit email and changing a username. |
| [Sessions, two-factor and SSH keys](access/sign-in.md) | Web sessions, two-factor authentication (codes, passkeys and security keys, requiring it) and SSH keys. |
| [Server access and joining](access/joining.md) | The server access mode, joining a server, server invitations, instance announcements, protecting open registration and first-run setup. |
| [Tokens and credentials](access/tokens.md) | Tokens, full-scope credentials, administrator access sessions and service credentials. |
| [Route reach and errors](access/route-reach.md) | Error responses and the reach of every route for each credential kind. |
| [Audit logs](access/audit.md) | What the repository, organization and server audit logs record. |

## Where sections moved

Each section of this page moved to a per-task page under the same heading, so its anchor is unchanged there.

| Former section | Now |
| --- | --- |
| Permissions and roles, Exclusive paths and the lock, Effective role, Base role, Restricting a repository | [roles.md](access/roles.md) |
| Accounts and signing in, Deleting an account, Your email addresses, Your commit email, Changing your username | [accounts.md](access/accounts.md) |
| Web sessions, Two-factor authentication, Passkeys and security keys, Requiring two-factor authentication, SSH keys | [sign-in.md](access/sign-in.md) |
| Server access mode, Joining a server, Server invitations and adding an account, Instance announcements, Protecting open registration, Contract for clients, First-run setup | [joining.md](access/joining.md) |
| Tokens, Full-scope credentials, Administrator access sessions, Service credentials, and their subsections | [tokens.md](access/tokens.md) |
| Error responses, Route reach, and its subsections | [route-reach.md](access/route-reach.md) |
| Audit | [audit.md](access/audit.md) |
