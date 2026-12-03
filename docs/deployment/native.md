---
title: "Native install with systemd"
description: "Run the release pyn-server binary as a hardened systemd service with PostgreSQL."
audience: operator
---

# Native install with systemd

Part of [Deployment](../deployment.md). The release binary as a systemd service, without Docker.

## Native install (systemd)

`scripts/install.sh --method native --shape server` (see [Getting started](../getting-started.md#the-installer-script)) runs
the release `pyn-server` binary without Docker. To do it by hand, on a Linux host with systemd and PostgreSQL 16:

1. Download `pyn-server-<tag>-linux-x86_64.tar.gz` (or `linux-arm64`) and `SHA256SUMS` from the release, run
   `sha256sum --check --ignore-missing SHA256SUMS`, unpack it and `install -m 0755 pyn-server /usr/local/bin/`.
2. Create the user and state directory: `useradd --system --user-group --home-dir /var/lib/pyn --no-create-home --shell /usr/sbin/nologin pyn`,
   `install -d -m 0750 -o pyn -g pyn /var/lib/pyn`.
3. Create a role and database in PostgreSQL (`create role pyn login password '...'; create database pyn owner pyn;`).
4. Write `/etc/pyn/pyn.env`, mode `600`, with `PYN_ADDR` (`0.0.0.0:7878`, or `127.0.0.1:7878` behind a proxy),
   `PYN_DATABASE_URL`, `PYN_SECRET_KEY` (`openssl rand -hex 32`), `PYN_PUBLIC_URL` and `PYN_DATA_DIR=/var/lib/pyn`; add
   anything else from [configuration](../configuration.md), such as `PYN_TRUSTED_PROXY_ADDRESSES=127.0.0.1` behind a proxy on the same host.
5. Install the unit below as `/etc/systemd/system/pyn.service`, then `systemctl daemon-reload && systemctl enable --now pyn`.

```ini
[Unit]
Description=pyn server
After=network-online.target postgresql.service
Wants=network-online.target

[Service]
User=pyn
Group=pyn
EnvironmentFile=/etc/pyn/pyn.env
ExecStart=/usr/local/bin/pyn-server
Restart=on-failure
RestartSec=2
StateDirectory=pyn
StateDirectoryMode=0750
UMask=0077
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
CapabilityBoundingSet=
AmbientCapabilities=
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=true
RestrictSUIDSGID=true
LockPersonality=true
SystemCallArchitectures=native

[Install]
WantedBy=multi-user.target
```

This mirrors the Compose service: a non-root user, no capabilities, a read-only system and one writable directory. The
setup token is in the journal at first start (`journalctl -u pyn | grep -A3 "one-time setup token"`) and
`curl -fsS http://127.0.0.1:7878/healthz` checks the server. To upgrade, back up, replace the binary with the new
release's (checksum verified), and `systemctl restart pyn`; the installer does exactly that when re-run. The installer can also point the unit at an existing env file (`--env-file`), referenced in place through `EnvironmentFile=`; keep it mode `600`. The web app is
Docker-only: its proxy configuration ships in the image. Provisional: not yet run against a release on a real host.
