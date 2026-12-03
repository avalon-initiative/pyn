---
title: "Backups and restore"
description: "Back up and restore the database and the object store, on a volume or on a bucket."
audience: operator
---

# Backups and restore

Part of [Deployment](../deployment.md). Backing up and restoring a deployment, on a volume or on a bucket.

## Backups

State is the PostgreSQL database plus the object store directory (which holds its [layout marker](../concepts/storage.md#layout-marker) and
one folder per owner and repository), and `PYN_SECRET_KEY`. Back up all three; the database
alone is not enough, since file content lives only in the object store. Keep the `.env` file (or `/etc/pyn/pyn.env` on a
native install) too, in a secret store: it holds the secret key and the database password, and `scripts/backup.sh` never
copies it, on purpose, so it does not sit next to the dump. See [Recovery](recovery.md#recovery) for what each loss costs.

[`scripts/backup.sh`](https://github.com/avalon-initiative/pyn/blob/main/scripts/backup.sh) writes `pyn-<UTC timestamp>/` containing `db.dump` (`pg_dump --format custom`),
`objects.tar` and `SHA256SUMS`, then removes backups older than `RETENTION_DAYS` (default 14).

Neither the installer nor the Compose downloads put the backup scripts in a deployment. Download `scripts/backup.sh` and
`scripts/restore.sh` from the server's release into a `scripts/` folder next to `docker-compose.yml`, as the
[backup guide](../guides/back-up-and-restore.md#get-the-scripts) shows: the scripts use the Compose file one folder above
their own (`scripts/../docker-compose.yml`) unless `COMPOSE_FILE` names another. The commands below run in the folder that
holds `docker-compose.yml`.

```bash
scripts/backup.sh /srv/pyn-backups           # or BACKUP_DIR=... RETENTION_DAYS=30 scripts/backup.sh
```

It works on a running server. The dump is taken first and the objects after: content is uploaded before the revision that
names it, and objects are never changed once written, so the object copy always holds everything the dump refers to (it
may hold a few unreferenced uploads, which nothing removes yet: the server sweeps only temporary files and lapsed upload
sessions, and general cleanup is [garbage collection](https://github.com/avalon-initiative/pyn/issues/207)). Taking them in
the other order could leave a revision without its content.

Schedule it (for example a daily cron entry or systemd timer), copy the backup directory off the host, and keep
`PYN_SECRET_KEY` and the `.env` file in a password manager or secret store, never next to the dump. A backup that has not been restored is not
a backup: restore into a throwaway deployment now and then.

### Permissions and encryption

The scripts run with `umask 077`: a backup is readable only by the account that made it. `pyn-server backup-objects`
sets the same itself (directories 0700, files 0600), so a containerised `SERVER_BIN` or a run by hand is covered too.
Backups made by earlier releases, and directories that already exist, keep their old modes; tighten them with `chmod -R go= /srv/pyn-backups`.

To encrypt, import a GnuPG public key on the backup host and name it in `BACKUP_RECIPIENT`:

```bash
gpg --import ops-public.asc
BACKUP_RECIPIENT=ops@example.org scripts/backup.sh /srv/pyn-backups   # db.dump.gpg and objects.tar.gpg
```

Keep the private key off the backup host. Restoring needs it in the restoring account's keyring, with an agent able to
unlock it; both restore scripts open the backup before replacing anything. For a [bucket deployment](#a-deployment-on-a-bucket)
only the database dump is encrypted: the object copy is not, so protect it with the bucket's or disk's own encryption.

### Restore

[`scripts/restore.sh`](https://github.com/avalon-initiative/pyn/blob/main/scripts/restore.sh) replaces the database and objects of the Compose deployment with a backup:

```bash
scripts/restore.sh --yes /srv/pyn-backups/pyn-20260101T040000Z
```

It verifies `SHA256SUMS`, stops the server, recreates the database from `db.dump`, empties and refills `/data` from
`objects.tar`, and starts the server. On a new host, first create `.env` with the original `PYN_SECRET_KEY` and a new
`POSTGRES_PASSWORD`, run `docker compose up --detach --wait db`, then run the script. Afterwards run `pyn verify` against
a repository to check history integrity ([integrity](../concepts/integrity.md)).

The scripts target the Compose deployment; for another setup the same two parts apply: `pg_dump --format custom` of the
database and an archive of `PYN_DATA_DIR`, dump first. A deployment whose content is in a bucket has scripts of its own,
below.

### A deployment on a bucket

A deployment that keeps file content in an S3 bucket (`PYN_S3_*`, see [several copies on a bucket](several-copies.md#several-copies-on-a-bucket))
and its metadata in any PostgreSQL, Compose or external, is backed up with
[`scripts/backup-bucket.sh`](https://github.com/avalon-initiative/pyn/blob/main/scripts/backup-bucket.sh) and restored with
[`scripts/restore-bucket.sh`](https://github.com/avalon-initiative/pyn/blob/main/scripts/restore-bucket.sh). Provisional:
the commands they run are tested against an in-process S3 server, not yet against RustFS or Spaces.

Objects are stored per owner and repository (`<owner>/<repo>/chunks/<hash>` and the other
[keys](../concepts/storage.md#layout)), and the copy keeps that layout, so one repository's objects are one folder of it.
The commands read and write only stores of this layout and refuse a flat store of an earlier release
(`flat-layout store from an earlier release; use a new bucket or data directory`); a backup of such a store, a dump with
its `objects` copy or an `objects.tar` from before this layout, cannot be restored into a server of this release. A restore
target that is empty gets the marker; a target that already holds objects is refused as before.

A backup directory holds one dump per run and one copy of the objects that every dump shares:

```text
/srv/pyn-backups/
  objects/                  the object copy, in the data directory layout (absent with --to-bucket), with its own layout marker
  pyn-20260101T040000Z/
    db.dump                 pg_dump --format custom
    OBJECTS                 where this dump's objects went: "directory ../objects" or "bucket <name>"
    SHA256SUMS
```

```bash
set -a; . /etc/pyn/pyn.env; set +a                     # PYN_DATABASE_URL and PYN_S3_*, as the server has them
scripts/backup-bucket.sh /srv/pyn-backups              # objects into /srv/pyn-backups/objects
scripts/backup-bucket.sh --to-bucket /srv/pyn-backups  # objects into the bucket named by PYN_BACKUP_S3_*
```

It runs on a live server. Each run dumps the database, then copies only the objects the copy lacks: an object already
there at the same size is skipped without being read, since its key is the hash of its content. Dumps older than
`RETENTION_DAYS` (default 14) are removed; the object copy is never pruned, because any kept dump may name what is in it
(removing what no kept dump names needs the reachability walk of garbage collection, below). With `--to-bucket` the dumps
still land in the backup directory: copy them off the host. The scripts need `pyn-server` from the server's release
(`SERVER_BIN`, which may be a command such as `docker run --rm --env-file ... <image>` with the backup directory mounted) and
the PostgreSQL client tools of the server's major version or newer (`PG_DUMP`, `PG_RESTORE`, `PSQL`). `pg_dump` and `psql`
receive `PYN_DATABASE_URL` on their command line; on a host other users can inspect, keep the password in a `~/.pgpass`
file instead of the URL.

On the bucket side the commands use only listing, `GET`, `HEAD` and `PUT` (multipart above the multipart threshold, as the
server writes), plus the start-up check the server also runs on a bucket it writes to (write, read back and delete a marker
object). No versioning, replication, lifecycle or batch feature is involved, so RustFS, Spaces and other S3-compatible
services behave the same.

**Consistency rule: the dump first, then the objects.** Content reaches the store before the row that names it is
committed, and an object is never changed once written (its key is its hash), so every object the dump names exists before
the copy starts and the copy, taken after, includes it. The copy may also include objects written after the dump; nothing in
that dump names them. An object that disappears from the bucket during the copy is counted as `vanished` and is not an
error: today only an upload that nothing recorded is ever deleted (it is rolled back), and the dump does not name it.

**Garbage collection must keep that true.** Once garbage collection (#207) deletes unreferenced objects, an object that a
running backup's dump still names could become unreferenced after the dump and be collected before the copy reaches it,
leaving that backup without it. The rule for collection: an object may be deleted only when it was already unreferenced
before the dump of every backup still running started. In practice a grace period longer than the longest backup run (dump
plus copy), counted from the moment the object stopped being referenced, or never collecting while a backup runs. The
backup itself never deletes, so an object collected later stays in every copy that holds it.

#### Restore a bucket backup

Stop every copy of the server, then point `PYN_DATABASE_URL` at an empty database and `PYN_S3_*` at an empty bucket (or a
new `PYN_S3_PREFIX`), with `PYN_BACKUP_S3_*` set if the objects went to a backup bucket:

```bash
scripts/restore-bucket.sh /srv/pyn-backups/pyn-20260101T040000Z
```

It checks `SHA256SUMS`, refuses a database that holds tables or a store that holds objects (`--replace` drops and recreates
the database's `public` schema and adds to the store, removing nothing there), copies the objects first, restores the dump
in one transaction, and runs `pyn-server check-objects`. Objects go first so that an interrupted restore leaves objects
nothing names rather than rows without their content. Then start the server and run `pyn verify` on each repository
([integrity](../concepts/integrity.md)): `check-objects` proves the content is there, `pyn verify` that the history is intact. A
restore drill is the same run into a throwaway database and bucket.

#### The commands

```text
pyn-server backup-objects (--to-dir PATH | --to-backup-s3) [--verify] [--jobs N]
pyn-server restore-objects (--from-dir PATH | --from-backup-s3) [--into-non-empty] [--verify] [--jobs N] [--force]
pyn-server check-objects [--jobs N]
```

- The live store is the one the server uses: the bucket of `PYN_S3_*`, or `PYN_DATA_DIR`. The copy is a directory or the
  bucket of `PYN_BACKUP_S3_*` ([configuration](../configuration.md#s3-compatible-object-store)); the same bucket and prefix as
  the live one, or a directory inside the data directory, is refused.
- `backup-objects` runs beside a live server and never deletes. It creates directories 0700 and files 0600. `--verify` re-reads each object it copied from the copy
  and compares hashes; `--jobs N` (1 to 64, default 4) is the number of objects handled at once.
- `restore-objects` refuses while a server answers on `PYN_ADDR` (`--force` runs anyway) and refuses a store that already
  holds objects unless `--into-non-empty`. It compares an object already there by size and hash before skipping it, and
  never overwrites one that differs.
- No copy command overwrites a [chunk manifest](../concepts/storage.md#moving-between-stores) either. One is written only
  where there is none, after the chunks it names are at the destination and hash to its key; otherwise it is listed under
  `failed`. A differing manifest already there is counted as `kept` when it is intact, and is a failure when it is not:
  remove that file or key there and run again.
- `check-objects` reads `PYN_DATABASE_URL` (and applies pending migrations, as a server start would) and lists every object
  the database names: revision content, recorded uploads, LFS objects, repository icons and account and organization
  avatars. It checks that the store has each one in the repository's (or owner's) own prefix, and every chunk its manifest
  names, with `HEAD` and the manifest `GET` only, without reading content. An object that only another repository holds
  counts as missing. A missing object is listed as `<owner id>/<repository id> content <id>` (or `lfs`, or `<owner id> avatar <id>`). The summary on standard output is `checked: N objects, M chunks` and `missing: K`, followed
  by the first 20 missing ids; the exit status is 1 when anything is missing.
- The copy commands print progress on standard error and `copied`, `skipped`, `vanished` (when any), `verified` (with
  `--verify`), `kept` (when any) and `failed` on standard output, exiting 1 when anything failed; a re-run continues where one stopped.
