---
title: "pyn audit"
description: "Show the audit log, newest first (needs the view_audit permission)."
audience: user
---

# pyn audit

Show the audit log, newest first (needs the view_audit permission).

See also: [Tamper-evident history](../concepts/integrity.md).

## Usage

```text
pyn audit [OPTIONS]
```

## Options

- `--path <PATH>`
- `--actor <ACTOR>`
- `--action <ACTION>`: An action such as checkout (taking a lock), release, restore, force_unlock, member_added, role_changed, token_created or repo_updated.
- `--before <BEFORE>`: Show events older than this id.
- `--limit <LIMIT>`: Default: `50`.
- `--collisions`: Instead of the log, list the branch's paths that differ only by case or Unicode form (needs only read access; takes `--json`).
