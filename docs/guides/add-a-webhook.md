---
title: "Add a webhook"
description: "Send lifecycle events, such as lock changes, to an HTTPS receiver, and check they arrive."
audience: operator
---

# Add a webhook

Goal: the server POSTs signed events (here the lock events) to a receiver you run, such as a chat bot or a build trigger.

## Before you start

- A server administrator account signed in with `pyn login`, or a service credential with the `manage_webhooks` scope.
  Webhooks are server-wide: anyone else is refused with `server_admin_required`.
- A receiver reachable over `https` at a public address. The sender refuses loopback and private addresses; see
  [what the sender refuses](../concepts/webhooks.md#what-the-sender-refuses).
- `PYN_SECRET_KEY` set on the server, without which no webhook can be created; the signing secret is stored encrypted ([encryption at rest](../concepts/webhooks.md#encryption-at-rest)).

## Steps

1. Create the subscription:

   ```bash
   pyn admin webhook create chat-locks --url https://hooks.example.com/pyn \
     --event lock.acquired,lock.released,lock.expiring
   ```

   The signing secret (`whsec_...`) is printed alone on standard output, and standard error says it is shown only this once.
   Leave out `--event` to receive every type; the types are listed in [event types](../concepts/events.md#event-types).

2. Give the secret to the receiver. It verifies each request's `Pyn-Signature` with it, rejects old timestamps and drops
   repeated `Pyn-Delivery` ids; [receiving events](../concepts/events/receiving.md#receiving-events) has the steps and a sample.

3. Check the subscription:

   ```bash
   pyn admin webhook list
   ```

   You see `ID STATE SECRETS EVENTS NAME URL`, with `on` and one secret for the new subscription.

4. Make an event happen (lock and unlock a file in any repository), then look at the deliveries:

   ```bash
   pyn admin webhook deliveries <id>
   ```

   Each row shows the event, its `STATUS` (`pending`, `delivered` or `failed`), the attempts and the receiver's last status
   code or error. A failed attempt is retried with backoff for about 22 hours.

5. After fixing a receiver, send a delivery again:

   ```bash
   pyn admin webhook redeliver <id> <delivery id>
   ```

   It keeps its delivery id, so a receiver that deduplicates sees a repeat.

## Change the secret later

```bash
pyn admin webhook rotate <id>              # prints the new secret once; both now sign
pyn admin webhook retire <id> <secret id>  # once the receiver uses the new one
```

`pyn admin webhook show <id>` lists the active secrets' ids.

## Related

- [Webhooks](../concepts/webhooks.md): subscriptions, [URL rules](../concepts/webhooks.md#url-rules),
  [secrets](../concepts/webhooks.md#secrets) and [delivery](../concepts/webhooks.md#delivery).
- [Events](../concepts/events.md): the envelope and every event type, including the [lock events](../concepts/events/locks.md#lock-events).
- [Configuration](../configuration.md): the `PYN_WEBHOOKS_*` settings.
