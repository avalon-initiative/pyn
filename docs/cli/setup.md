---
title: "pyn setup"
description: "Run first-run setup on a new server: creates the first administrator and records the essentials."
audience: user
---

# pyn setup

Run first-run setup on a new server: creates the first administrator and records the essentials.

See also: [Deployment and backups](../deployment.md).

## Usage

```text
pyn setup [OPTIONS] <USERNAME>
```

## Arguments

- `<USERNAME>`: The first administrator's user name.

## Options

- `--setup-token <SETUP_TOKEN>`: The one-time setup token from the server's log or its PYN_SETUP_TOKEN setting. A value on the command line is visible in the process list: prefer the environment variable. Environment: `PYN_SETUP_TOKEN`.
- `--email <EMAIL>`
- `--server-name <SERVER_NAME>`
- `--public-url <PUBLIC_URL>`: The address people reach the web app at; verification links use it.
- `--registration <REGISTRATION>`: `open`, `invite` or `closed`; the server's configured default if omitted.
- `--password-stdin`: Read the password from standard input instead of prompting.
