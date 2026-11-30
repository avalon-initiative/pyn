---
title: "Storage maintenance and packs"
description: "gc, repack, prune and the other storage commands on a git home, and the pack library behind them."
audience: user
---

# Storage maintenance and packs

Part of [Git compatibility](../git-compatibility.md). `gc`, `repack`, `prune` and the other storage commands on a git home, and the pack library behind them.

## Storage maintenance

`count-objects`, `fsck`, `prune`, `prune-packed`, `repack`, `gc`, `maintenance`, `pack-refs`, `pack-objects` and `unpack-objects` keep a git home's `.git` healthy, so a repository used only
through pyn does not accumulate loose objects. What they write is git's format: `git fsck --full --strict` and
`git verify-pack` read the packs and indexes without complaint, and `crates/pyn-cli/tests/git_storage.rs` compares every
command with the real git on a twin of the same repository (SHA-1 and SHA-256; git 2.43 and 2.55). Nothing here runs git
or links a git library. Options not listed are a usage error (`129`).

| Command | Supported |
| --- | --- |
| `count-objects` | `-v`, `-H`: the loose count and size (from disk blocks, as git), `in-pack`, `packs`, `size-pack`, `prune-packable`, `garbage` (with `warning: garbage found:` lines), `size-garbage`, and `alternate:` lines. Sizes in `-H` round as git's do. |
| `fsck` | Reads every loose and packed object (`--no-full` skips packs, `--connectivity-only` skips content checks) and walks from the refs, `HEAD`, the reflogs (`--no-reflogs` leaves them out), the index and its cache-tree, and linked work trees. Prints `dangling`, or with `--unreachable` `unreachable`, lines (`--no-dangling` hides them), `missing` and `broken link from` lines, `root` (`--root`), `tagged` (`--tags`), and writes `lost-found/` (`--lost-found`). Object findings use git's ids and wording (`treeNotSorted`, `duplicateEntries`, `zeroPaddedFilemode`, `hasDotgit`, `badFilemode`, `missingAuthor`, `badTimezone`, `missingTaggerEntry`, ...); `--strict` turns warnings into errors and reports `100664` modes. Exit status is git's bit set: `1` bad object, `2` missing or unreachable pointer, `4` bad pack (also a finding in a packed object), `8` bad cache-tree. `--name-objects` appends `(<name>)` to `broken link` and `missing` lines and to `-v`'s `Checking <id>` lines, naming an object after the ref, `HEAD`, `<ref>@{<time>}`, index path (`:path`), cache-tree (`:`) or ancestry (`main^`, `main~2`, `main^2:dir/file`) that first reaches it, in git's order of roots and traversal. `-v` prints `Checking object directory`, one `Checking <type> <id>` per object, the `HEAD` links, reflog lines, cache-tree nodes and `Checking connectivity (<n> objects)` with git's object-table size, on standard error. `--progress` (and a terminal on standard error, unless `--no-progress` or `-v`) prints the `Checking object directories` and, with packs, `Checking objects` lines, each finishing with `done.` but without git's intermediate percentages. Output order follows the sorted object ids, not git's hash-table order, so the `dangling` and `Checking` lines compare as sets, and from inside a linked work tree git names roots `main-worktree/...` and prints absolute index paths, which pyn does not. Several work trees also repeat reflog lines in git. A shallow boundary, SHA-256 repositories and packs of several hundred objects are covered by the tests; the commit-graph checks (`Verifying commits in commit graph`) are not done. A pack that fails its checksum or index check is reported as one error. |
| `prune` | `-n`, `-v`, `--expire <time>` (`now`, `never`, a date, `2.weeks.ago`; the default removes every unreachable loose object) and `<head>...` to keep more alive. Keeps whatever objects newer than `--expire` refer to. Also removes stale `tmp_obj_*` and `tmp_pack_*` files. Lists `<id> <type>` for `-n` and `-v`. |
| `repack` | Without `-a`/`-A`, packs the reachable loose objects that no pack holds. `-a` packs everything reachable into one pack (objects in `.keep` packs excluded); `-A` also turns unreachable objects of packs it deletes into loose objects (`--unpack-unreachable=<time>` limits that to recent ones, as `gc` uses it, honouring the per-object times of a cruft pack's `.mtimes`). `-d` removes packs the new one replaces and loose objects that are now packed; `-l` leaves out and ignores objects borrowed from alternates; `-f` and `-F` stop existing deltas being reused (the default reuses them, as git does); `-q`, `-n`, `--threads` are accepted; `--cruft` (with `-a` or `-A`) writes the unreachable objects younger than `--cruft-expiration` into a cruft pack with its `.mtimes`, and `-k` keeps them in the new pack instead; `--window` and `--depth` (default `pack.window` 10, `pack.depth` 50) set the delta search. Prints `Nothing new to pack.` as git does. |
| `gc` | `pack-refs --all --prune`, `reflog expire --all`, `repack -d -l` (`-A` with `--unpack-unreachable=<gc.pruneExpire>`, or `-a` for `--prune=now`), `prune --expire <gc.pruneExpire>` (default 2 weeks; `--prune=<date>`, `--no-prune`) and `worktree prune --expire <gc.worktreePruneExpire>` (default 3 months). `--aggressive` uses `gc.aggressiveWindow` (250) and `gc.aggressiveDepth` (50) and recomputes deltas (`-f`). Unreachable objects go into a cruft pack that keeps their ages (`gc.cruftPacks`, on by default; `--no-cruft`; not with `--prune=now`), and `prune` then removes loose ones past the expiry. `gc.packRefs=false` skips packing refs. `--keep-largest-pack` (and `gc.bigPackThreshold`) leave those packs out of the repack. `gc` takes `gc.pid` (`<pid> <host>`) and refuses to run beside a live `gc` of that machine, or one on another machine, unless `--force` (`fatal: gc is already running on machine ...`, `128`; a lock older than 12 hours is ignored). A failed `gc --auto` writes `gc.log`; the next `gc --auto` prints it and stops until it is removed or older than `gc.logExpiry` (1 day), and a successful `gc` removes it. `--quiet`, `--detach`, `--cruft` and their `--no-` forms are accepted. `gc --auto`: see [Auto gc](#auto-gc). |
| `pack-refs` | `--all` (otherwise tags and already packed refs), `--no-prune`. Writes `packed-refs` with git's `peeled fully-peeled sorted` header, byte for byte, and removes the loose files it packed. `--include <pattern>` and `--exclude <pattern>` (repeatable, `*` also matches `/`) choose the loose refs to pack: `--include` replaces the default of tags, `--all` is `--include refs/*`. A `packed-refs` file is written even when nothing was packed, as git does. |
| `prune-packed` | `-n` (lists `rm -f <path>`), `-q`. Removes the loose objects some pack holds. |
| `pack-objects` | `<base-name>` or `--stdout`, objects (or with `--revs` revisions, `^rev` and `--not`, plus `--all`) on standard input, `--incremental`, `--local`, `--window`, `--depth`, `-q`; `--thin`, `--delta-base-offset`, `--no-reuse-delta` and `--no-reuse-object` are accepted. A named pack is written with deltas and its hash printed; `--stdout` writes whole objects. `git index-pack`, `unpack-objects` and `verify-pack` read both. Not built: `--keep`, `--include-tag`, `--max-pack-size`, `--filter`, `--cruft`, `--stdin-packs` and bitmap output. |
| `unpack-objects` | A pack on standard input becomes loose objects (objects already present are skipped); `-n` only checks it, `-q`, `--strict` and `-r` are accepted. |
| `maintenance` | `run [--auto] [--quiet] [--task=<task>]...` with the tasks `gc`, `loose-objects` (`prune-packed`, then one `loose-<hash>` pack of the loose objects, `maintenance.loose-objects.batchSize`, `--auto` after `maintenance.loose-objects.auto` loose objects) and `pack-refs`; with no `--task` the tasks `maintenance.<task>.enabled` turns on, else `gc`. `register` records the repository in the user config's `maintenance.repo` and sets `maintenance.auto=false` and `maintenance.strategy=incremental` in its config; `unregister [--force]` removes it. `maintenance.auto=false` also stops the automatic `gc` after commands. The `prefetch`, `commit-graph` and `incremental-repack` tasks, `start` and `stop` (a scheduler) are not built. |

Packs are written with offset deltas: a delta an object already has in a pack is kept when its base is packed too (and the
chain stays within `depth`); the rest, trees and blobs of one kind ordered by size and path-name hash, are each tried
against the previous `window` objects (`pack.window`), so a repacked history is close to git's in size. Every pack gets a
`.rev` file, and a cruft pack a `.mtimes`; `git fsck`, `verify-pack` and `cat-file --batch-all-objects` read them.

### Auto gc

`gc --auto` does nothing unless `gc.auto` (default 6700; `0` turns it off) is exceeded, estimated as git does by counting the
loose objects in `objects/17` against `ceil(gc.auto / 256)`, or `gc.autoPackLimit` (default 50) is exceeded by the packs
without a `.keep`. Too many packs repacks everything (`-A`); too many loose objects packs only the loose ones. It runs in the
foreground and prints `Auto packing the repository for optimum performance.` unless `--quiet`. `pyn commit`, `pyn fetch`
(unless `--no-auto-gc` or `--dry-run`), `merge`, `pull`, `rebase` and `am` run it afterwards (not when `maintenance.auto` is `false`), and a failure is a warning, never the command's status.

Not built: commit-graph, multi-pack-index and bitmap files (git ignores their absence), `--geometric`, `--max-pack-size`
and `--max-cruft-size`.

## Packs (library)

`pyn-git` holds the pack plumbing the git transport uses (see [Transports and credentials](transports.md));
`pyn-gittransport` calls it; `pyn fetch` reads packs through it and `pyn push` sends packs it writes with `write_pack`.

- **Ingest.** `index_pack` reads a pack from any stream, checks the header, every entry's zlib data, the object count and the
  trailing checksum, resolves offset and reference deltas, and computes each object id with git's rules (SHA-1 with collision
  detection, or SHA-256). A thin pack is completed: bases found in the object database are appended to the stored pack, so the
  result is self-contained. The pack and its version 2 index are written to `objects/pack` through temporary files and renames,
  and nothing is left behind on error. Limits cover the object count, object size, delta chain depth and pack size.
- **Write.** `write_pack` writes the given objects as an undeltified version 2 pack and can produce the matching index.
  `PackWriter` takes one entry at a time, whole or as an offset delta; `ObjectDb::write_packfile` orders objects, searches
  for deltas in a window and installs the pack and index. `ObjectDb::loose_objects` and `pack_garbage` enumerate the store,
  and `RefStore::pack_refs` writes `packed-refs`.
- **Walk.** `reachable_objects` lists what `want` needs that `have` does not already imply (tags, commits newest first, then
  trees and blobs), as `git rev-list --objects --objects-edge-aggressive want ^have` does, with the boundary commits.
  A `have` this repository does not hold is ignored; any other missing object is an error. `commits_newest_first` and
  `existing` support negotiation.
