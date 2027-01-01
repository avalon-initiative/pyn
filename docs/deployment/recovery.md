---
title: "Recovering a server"
description: "Recover a lost administrator, secret key, database password or .env file."
audience: operator
---

# Recovering a server

Part of [Deployment](../deployment.md). The way back when an administrator, the secret key, the database password or `.env` is lost.

## Recovery

Recovery needs control of the host, the same trust level as the one-time setup token. No HTTP route recovers an
administrator or the secret key, so there is no remote back door; whoever can run commands on the server host (or in its
container) can recover it.

### Lost administrator

Locked out by two-step verification (lost authenticator app, passkey and recovery codes) is the same case: `recover-admin`
removes the administrator's factors, so the password signs in again. Save the ten recovery codes when the first factor is
enrolled; they are shown once.

The server never removes or disables its last active administrator, so if that person leaves or loses their credentials,
nobody can administer it through the API. On the host, run `recover-admin` with the same database settings the server
uses (`PYN_DATABASE_URL`; with Compose the container already has them):

```bash
docker compose exec server pyn-server recover-admin alice
echo 'a long new password' | docker compose exec -T server pyn-server recover-admin alice --password-stdin
```

Natively, run `pyn-server recover-admin alice` as the `pyn` user with the variables from `/etc/pyn/pyn.env` loaded. The
container has `pyn-server` but no `pyn` command; sign in afterwards from any computer that has it, or on the web.

The command creates `alice` as an administrator, or, if the account exists, enables it, completes its sign-up, grants the
administrator flag and sets a new password. Without `--password-stdin` it generates a strong password and prints it once on
standard output (messages go to standard error). The account's sessions and tokens end, and so do its [two-factor](../concepts/access/sign-in.md#two-factor-authentication) factors and recovery codes, so a lost authenticator cannot keep the administrator out (another account's factors are reset through the API by an administrator, see [requiring two-factor authentication](../concepts/access/sign-in.md#requiring-two-factor-authentication)); its SSH keys and linked external
identities are left as they are. Other accounts are not touched. When the administrator who left may still hold credentials, recover into a new account name instead of reusing theirs, then disable the old account once you can sign in: recovery does not touch an account's SSH keys or linked identities. It refuses an organization name, the in-memory store (no
`PYN_DATABASE_URL`), and a server that has not run [first-run setup](../concepts/access/joining.md#first-run-setup) yet.

After a recovery, review what could still act or listen on the old administrator's behalf: webhooks
(`pyn admin webhook list`, and `pyn admin webhook show <id>` for who created one) and service credentials (`pyn admin service-credential list`).
Recovery changes neither. Disabling the account that created a server webhook disables it
([webhooks](../concepts/webhooks.md)); organization and repository webhooks stay on and are reviewed by those who manage
them. A service credential is revoked with `pyn admin service-credential revoke <name>`.

Each recovery is written to the server audit log (`GET /v1/admin/audit`) as `admin_granted`, plus `account_enabled` when
it lifted a disable, with the actor `@host-recovery`, and to the server log as a `host recovery` warning.

#### Signing in during a password guessing attack

Recovery sets a new password, which revokes every [device proof](../concepts/access/sign-in.md#known-devices) of the
account, so the administrator's own devices count as unfamiliar. While someone is guessing at that name, they can find the
shared cap used up and get `429 too_many_attempts` with the right password. Either:

- Recover into a new account name, which the attacker is not guessing at, then manage the old account from it.
- Or turn the cap off for one sign-in: set `PYN_RATE_SIGN_IN_UNFAMILIAR=0` in `.env` (or `/etc/pyn/pyn.env`), restart the
  server (`docker compose up --detach --wait`), sign in from each device that should be known, then remove the setting and
  restart. Those devices hold a proof and stay outside the cap. While it is off, guesses across addresses are only delayed.

The per-address limits still apply; if the address is refused, wait 15 minutes or use another one.

The server warns once at start when exactly one active administrator exists. Add a second one (`pyn admin grant <user>`) so a single lost account does
not need this; the installer and `pyn setup` suggest it, and `GET /v1/admin/settings` reports `administrators.single` for a client to warn.

### Lost secret key

`PYN_SECRET_KEY` encrypts two things at rest in the database: the signing secrets of [webhooks](../concepts/webhooks.md#encryption-at-rest) and the seeds of [two-factor](../concepts/access/sign-in.md#two-factor-authentication) authenticator apps. Losing it loses only those; accounts, passwords, tokens, history and files do not depend on it. Without
the key the server still starts, but deliveries to webhooks whose secrets were encrypted fail until they are replaced, and an account whose authenticator seed was encrypted cannot sign in with an app code (its recovery codes still work, and `recover-admin` clears an administrator's factors). To
recover the webhooks: set a new `PYN_SECRET_KEY` (`openssl rand -hex 32`), then for each webhook run `pyn admin webhook rotate <id>`
(or use the web app), which stores a new secret under the new key; hand it to the receiver and retire the unreadable one
(`pyn admin webhook retire`). Deleting and re-creating the webhook works too.

To change the key while you still have it, stop the server and run, with the current key in `PYN_SECRET_KEY` and the new
one in `PYN_NEW_SECRET_KEY`:

```bash
docker compose stop server
new=$(openssl rand -hex 32)
docker compose run --rm -e PYN_NEW_SECRET_KEY="$new" server rotate-secret-key &&
sed -i "s/^PYN_SECRET_KEY=.*/PYN_SECRET_KEY=$new/" .env && docker compose up --detach --wait
```

`.env` is changed only when the rotation succeeds. Store the new key in your secret store as well. The command
re-encrypts every stored webhook secret and two-factor seed, retired ones and plaintext ones included, in one database
transaction: either all are rewritten or, if any seed or active webhook secret cannot be decrypted with the current key,
none, and it says so; a wrong current key therefore changes nothing. A retired webhook secret that cannot be decrypted (one
sealed under a key you lost) is left as it is, and the command says how many. Run it once; afterwards the old key no
longer opens anything.

### After a suspected compromise

If the secret key, the database or a copy of either may have reached someone else, cut off every credential first, then
replace what was exposed.

1. End every session. On the host, with the server running or stopped:

   ```bash
   docker compose run --rm server revoke-all-sessions --include-tokens
   ```

   A server administrator can do the same over the API with `POST /v1/admin/revoke-all-sessions`
   (`{"include_tokens": true}`), after a fresh second-factor check if the account has one; their own session ends with the
   rest. Leave out `--include-tokens` (or `include_tokens`) to keep automation running when only sign-ins are in doubt.
2. Change the database password and, if the key was exposed, [the secret key](#lost-secret-key) with `rotate-secret-key`.
   Re-encrypting does not help against a copy already taken: also rotate each webhook secret (`pyn admin webhook rotate`)
   and have users replace their authenticator enrolments.
3. Have people change their passwords: password hashes in a copied database can be guessed offline.
4. Review accounts, administrators, repository, team and organization memberships, second factors, passkeys, SSH keys, external identities, webhooks and the audit log
   for anything you do not recognise.

What `revoke-all-sessions` does with each kind of credential:

| Kind | Effect |
| --- | --- |
| Web sessions | Ended, the caller's included |
| Sign-in tokens (`pyn login`) | Revoked |
| Fine-grained tokens | Revoked only with `--include-tokens` |
| Service credentials | Revoked only with `--include-tokens` |
| Administrator [access sessions](../concepts/access/tokens.md#administrator-access-sessions) | Ended, each recorded as usual |
| Known-device proofs for the sign-in cap | Every device is unfamiliar again |
| Fresh second-factor checks, passkey ceremonies, external sign-ins in progress | Dropped |
| Email verification links | Dropped; ask for a new one |
| Unused repository and server invitation codes, and those used by a sign-up still [verifying its address](../concepts/access/joining.md#invite-only-sign-up-and-addresses) | Revoked; invite again (such a sign-up is refused, or on an open server activates without the role) |
| Pending organization invitations | Deleted; invite again |
| Passwords, second factors, recovery codes, passkeys, SSH keys, linked identities, webhook secrets | Not changed |

Every user account gets a `sessions_revoked` [notice](../concepts/access/sign-in.md#requiring-two-factor-authentication),
shown in the web app until dismissed, and the server audit log records `all_sessions_revoked` with the counts. A token or service
credential being created with a credential that the command ends is refused. A sign-in that is under way while the command
runs can survive it, and so can an invitation, key or second factor being added at that moment: run the command again
after changing passwords, then check the token, service credential, invitation and membership lists.

Restoring a database dump taken before the command ran brings the revoked credentials back; run it again after any such
restore.

### Lost database password

The password is in the host's `.env` (`POSTGRES_PASSWORD`, and inside `PYN_DATABASE_URL` for a native install) and in the
running container's environment: `docker compose exec server printenv PYN_DATABASE_URL`. If you only need to set a new one,
`docker compose exec db psql --username pyn -c "ALTER USER pyn PASSWORD '...'"` (the Compose database trusts local
connections inside its container) and update `.env`, then run `docker compose up --detach --wait` (`docker compose
restart` does not read `.env` again).

### Lost `.env`

Rebuildable: `PYN_PUBLIC_URL`, the image tags (`PYN_SERVER_VERSION` and `PYN_WEB_VERSION`, or `PYN_IMAGE`) and every tuning setting (see [configuration](../configuration.md)), and the database
password, which can be reset as above while the database volume survives. Not rebuildable: `PYN_SECRET_KEY`. Recover it from
your secret store; if it is gone, follow [Lost secret key](#lost-secret-key). Accounts and history live in the database and
the object store, so a lost `.env` alone loses neither.
