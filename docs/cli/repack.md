---
title: "pyn repack"
description: "Pack objects into packs and drop what they replace (a git repository only)."
audience: user
---

# pyn repack

Pack objects into packs and drop what they replace (a git repository only).

See also: [Storage maintenance and packs](../concepts/git/storage.md).

## Usage

```text
pyn repack [OPTIONS]
```

## Options

- `-a`: Pack everything reachable into one pack.
- `-A`: Like -a, but unreachable objects in packs that go away become loose.
- `-d`: Remove packs the new pack replaces, and loose objects that are now packed.
- `-l, --local`: Leave out objects borrowed from alternates.
- `-f`: Compute every delta afresh instead of reusing the ones packs already hold.
- `-F`: Like -f, and also store every object afresh.
- `--cruft`: With -a or -A, write the unreachable objects into a cruft pack.
- `--no-cruft`
- `--cruft-expiration <CRUFT_EXPIRATION>`: Drop cruft objects older than this (`now`, a date, `2.weeks.ago`).
- `-k, --keep-unreachable`: With -a, keep unreachable objects of the packs that go away, in the new pack.
- `-q, --quiet`
- `-n`: Accepted; there is no server info to update.
- `--window <WINDOW>`: How many objects to try as a delta base.
- `--depth <DEPTH>`: How long a chain of deltas may be.
- `--threads <THREADS>`: Accepted; packing is single threaded.
- `--unpack-unreachable <UNPACK_UNREACHABLE>`: With -A, only loosen unreachable objects from packs newer than this.
- `--keep-pack <KEEP_PACK>`: Treat the named pack as kept.
