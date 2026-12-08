---
title: "Deployment and backups"
description: "Docker Compose, a native systemd install, TLS, upgrades, backup and restore."
audience: operator
---

# Deployment and backups

New here? [Getting started](getting-started.md) leads with an installer script (`scripts/install.sh`) and keeps the step-by-step version, with image-only Compose files in
[`deploy/`](https://github.com/avalon-initiative/pyn/blob/main/deploy/docker-compose.yml). This page covers running a server you keep: one node with Docker Compose, TLS in front, upgrades, several copies, and backups with a
tested restore. A smoke test starts the default image-only Compose file in `deploy/` from each release's published images and completes setup. Provisional: the server-only and web-only files are not part of that test.

## What runs

- `pyn-server`: the HTTP API, one static-config process. State lives in two places only: PostgreSQL (accounts, history,
  locks, sessions, policy) and the object store (file content): the directory `PYN_DATA_DIR` or an S3 bucket.
- PostgreSQL 16.
- The `pyn` CLI is a client; install it from the release archives ([install the CLI](install-cli.md)).

The server image is `ghcr.io/avalon-initiative/pyn-core`, tagged with the plain version (`v1.0.0`, also for a release titled `v1.0.0-first-stable`). A `latest` tag moves to the newest version; pin a version for a server you keep.
The [`Dockerfile`](https://github.com/avalon-initiative/pyn/blob/main/Dockerfile) builds it with `--locked` from pinned base images (tag and digest); it runs as the
non-root user `pyn` (uid 10001) and works with a read-only root filesystem: it writes only to `/data` (a volume) and
`/tmp`. It has a `HEALTHCHECK` on `GET /healthz`. `make docker-build` builds `pyn-core:local` from a checkout for anyone
with Docker; a deployment normally pulls a release instead.

## Pages

| Page | Covers |
| --- | --- |
| [Docker Compose](deployment/compose.md) | One node with Compose: deployment shapes, first run, production settings, checking the configuration and `.env`, email, the web app and compatibility. |
| [HTTPS and certificates](deployment/https.md) | Choosing a recipe, the installer's Caddy option, ports, passkeys and host names, the internal root, public and client addresses, certificate persistence, renewal and watching. |
| [Running and upgrading](deployment/operations.md) | Request body limits, health and monitoring, stopping and restarting, shipping logs and upgrading. |
| [Native install with systemd](deployment/native.md) | The release binary as a hardened systemd service with PostgreSQL. |
| [Kubernetes with Helm](deployment/kubernetes.md) | The Helm chart: install, external PostgreSQL and bucket, secrets by reference, ingress, scale-out, blue/green slots, upgrade. |
| [Running several copies](deployment/several-copies.md) | Several server copies, on a bucket, and moving the object store. |
| [Backups and restore](deployment/backups.md) | Backups, restore, and a deployment on a bucket. |
| [Recovering a server](deployment/recovery.md) | A lost administrator, secret key, database password or `.env`. |

## Where sections moved

Each section of this page moved to a per-task page under the same heading, so its anchor is unchanged there. The
sections that were under Single node with Compose and are now on their own pages are one level higher.

| Former section | Now |
| --- | --- |
| Single node with Compose, Deployment shapes, First run, Production settings, Checking the configuration, Checking your .env before an upgrade, Email, The web app, Compatibility | [compose.md](deployment/compose.md) |
| HTTPS, and its subsections | [https.md](deployment/https.md) |
| Request body limits, Health and monitoring, Stopping and restarting, Shipping logs, Upgrading | [operations.md](deployment/operations.md) |
| Native install (systemd) | [native.md](deployment/native.md) |
| Several server copies, Several copies on a bucket, Moving the object store | [several-copies.md](deployment/several-copies.md) |
| Backups, Restore, A deployment on a bucket, and its subsections | [backups.md](deployment/backups.md) |
| Recovery, Lost administrator, Lost secret key, Lost database password, Lost `.env` | [recovery.md](deployment/recovery.md) |
