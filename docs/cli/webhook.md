---
title: "pyn webhook"
description: "Manage the repository's webhooks: where its lock events are sent, with signing secrets and a delivery log."
audience: user
---

# pyn webhook

Manage the repository's webhooks: where its lock events are sent, with signing secrets and a delivery log.

## Usage

```text
pyn webhook [OPTIONS] <COMMAND>
```

## Subcommands

- [`pyn webhook create`](#pyn-webhook-create)
- [`pyn webhook list`](#pyn-webhook-list)
- [`pyn webhook show`](#pyn-webhook-show)
- [`pyn webhook update`](#pyn-webhook-update)
- [`pyn webhook delete`](#pyn-webhook-delete)
- [`pyn webhook rotate`](#pyn-webhook-rotate)
- [`pyn webhook retire`](#pyn-webhook-retire)
- [`pyn webhook deliveries`](#pyn-webhook-deliveries)
- [`pyn webhook redeliver`](#pyn-webhook-redeliver)
- [`pyn webhook ping`](#pyn-webhook-ping)

## pyn webhook create

Create a subscription. Its signing secret is printed once on stdout.

### Usage

```text
pyn webhook create [OPTIONS] --url <URL> <NAME>
```

### Arguments

- `<NAME>`

### Options

- `--url <URL>`: Where deliveries are sent: https only, no user name or password.
- `--event <EVENTS>`: Event types to deliver, comma-separated or repeated; every type when left out.
- `--disabled`: Create it turned off.

## pyn webhook list

List subscriptions.

### Usage

```text
pyn webhook list [OPTIONS]
```

## pyn webhook show

Show one subscription and its active secrets (never their values).

### Usage

```text
pyn webhook show [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn webhook update

Change a subscription; fields you leave out stay as they are.

### Usage

```text
pyn webhook update [OPTIONS] <ID>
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

## pyn webhook delete

Delete a subscription with its secrets and deliveries.

### Usage

```text
pyn webhook delete [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn webhook rotate

Add a second active secret, printed once on stdout. The old one keeps signing until you retire it.

### Usage

```text
pyn webhook rotate [OPTIONS] <ID>
```

### Arguments

- `<ID>`

## pyn webhook retire

Stop signing with one active secret, once receivers use the new one.

### Usage

```text
pyn webhook retire [OPTIONS] <ID> <SECRET_ID>
```

### Arguments

- `<ID>`
- `<SECRET_ID>`

## pyn webhook deliveries

List a subscription's deliveries, newest event first.

### Usage

```text
pyn webhook deliveries [OPTIONS] <ID>
```

### Arguments

- `<ID>`

### Options

- `--status <STATUS>`: Only this status: pending, delivered or failed.
- `--limit <LIMIT>`: Page size (server default 50, at most 200).
- `--before <BEFORE>`: Continue after a page: the event id printed at its end.

## pyn webhook redeliver

Queue a delivery again now. It keeps its delivery id, so receivers can dedupe.

### Usage

```text
pyn webhook redeliver [OPTIONS] <ID> <DELIVERY_ID>
```

### Arguments

- `<ID>`
- `<DELIVERY_ID>`

## pyn webhook ping

Send a test `ping` to a webhook, whatever event types it lists.

### Usage

```text
pyn webhook ping [OPTIONS] <ID>
```

### Arguments

- `<ID>`
