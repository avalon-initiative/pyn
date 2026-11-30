---
title: "pyn gc"
description: "Clean up and optimize the repository's storage (a git repository only)."
audience: user
---

# pyn gc

Clean up and optimize the repository's storage (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn gc [OPTIONS]
```

## Options

- `--aggressive`: Repack more thoroughly, with a bigger delta window.
- `--auto`: Do nothing unless the repository has enough loose objects or packs to be worth it.
- `-q, --quiet`
- `--prune[=<PRUNE>]`: Prune loose objects older than this (default `gc.pruneExpire`, 2 weeks).
- `--no-prune`: Do not prune loose objects.
- `--force`: Run even when `gc.pid` names a running `gc`.
- `--keep-largest-pack`: Leave the largest pack alone.
- `--detach`: Accepted; `gc` runs in the foreground.
- `--no-detach`
- `--cruft`: Write unreachable objects into a cruft pack (the default, `gc.cruftPacks`).
- `--no-cruft`
