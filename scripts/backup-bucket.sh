#!/usr/bin/env bash
# Back up a deployment whose file content is in an S3 bucket (PYN_S3_*) and whose database is any PostgreSQL:
# a pg_dump, then a copy of the bucket's objects into a directory every backup shares, or into a second bucket. After
# expired dumps are removed, content deleted before the oldest kept dump leaves that copy. SERVER_BIN gets the same
# PYN_S3_*, or the same PYN_DATA_DIR when there is no bucket: a container image sets its own PYN_DATA_DIR. It also needs
# PYN_DATABASE_URL (and any PYN_DATABASE_ALLOW_*), a network route to that database and an access rule there.
# Reads PYN_DATABASE_URL and PYN_S3_* (and PYN_BACKUP_S3_* with --to-bucket) from the environment, never copies them.
# Usage: scripts/backup-bucket.sh [--to-bucket] [backup-dir]   (BACKUP_DIR, RETENTION_DAYS=14, SERVER_BIN, PG_DUMP,
# BACKUP_RECIPIENT, which encrypts the dump only (encrypt the disk or bucket for the object copy), BACKUP_SIGNING_KEY)
set -Eeuo pipefail
umask 077

to_bucket=0
if [ "${1:-}" = "--to-bucket" ]; then
	to_bucket=1
	shift
fi
dir="${1:-${BACKUP_DIR:-./backups}}"
keep="${RETENTION_DAYS:-14}"
read -ra server <<<"${SERVER_BIN:-pyn-server}"
read -ra pg_dump <<<"${PG_DUMP:-pg_dump}"
: "${PYN_DATABASE_URL:?set PYN_DATABASE_URL to the database the server uses}"

# With BACKUP_RECIPIENT, what holds data is encrypted to that GnuPG public key.
sealed=""
[ -z "${BACKUP_RECIPIENT:-}" ] || sealed=.gpg
seal() {
	if [ -n "$sealed" ]; then gpg --batch --trust-model always --encrypt --recipient "$BACKUP_RECIPIENT"; else cat; fi
}

# With BACKUP_SIGNING_KEY, SHA256SUMS is signed with that GnuPG secret key, so a restore can tell who made the backup.
sign() {
	[ -z "${BACKUP_SIGNING_KEY:-}" ] ||
		gpg --batch --local-user "$BACKUP_SIGNING_KEY" --output "$1/SHA256SUMS.sig" --detach-sign "$1/SHA256SUMS"
}

stamp="$(date -u +%Y%m%dT%H%M%SZ)"
out="$dir/pyn-$stamp"
mkdir -p "$out"
chmod 700 "$out"
trap 'rm -rf "$out"' ERR

# Database first: objects are written before the rows that name them and are never changed, so a copy taken after
# the dump holds everything the dump refers to. The reverse order could leave a revision without its content.
"${pg_dump[@]}" --format custom --dbname "$PYN_DATABASE_URL" | seal >"$out/db.dump$sealed"
if [ "$to_bucket" = 1 ]; then
	"${server[@]}" backup-objects --to-backup-s3
	echo "bucket ${PYN_BACKUP_S3_BUCKET:-}" >"$out/OBJECTS"
else
	"${server[@]}" backup-objects --to-dir "$dir/objects"
	echo "directory ../objects" >"$out/OBJECTS"
fi

(cd "$out" && sha256sum "db.dump$sealed" OBJECTS >SHA256SUMS)
sign "$out"
trap - ERR
echo "backup written to $out"
echo "not included: the environment file and PYN_SECRET_KEY; without the key, webhook secrets and two-factor seeds in this dump cannot be read" >&2

find "$dir" -maxdepth 1 -type d -name 'pyn-????????T??????Z' -mtime "+$keep" -exec rm -rf {} +

# The copy loses only what its owner deleted, and only once every dump kept here was taken after the deletion.
oldest="$(find "$dir" -maxdepth 1 -type d -name 'pyn-????????T??????Z' | sed 's|.*/pyn-||' | sort | sed -n 1p)"
if [ "$to_bucket" = 1 ]; then
	copy=(--in-backup-s3)
else
	copy=(--in-dir "$dir/objects")
fi
"${server[@]}" prune-backup-objects "${copy[@]}" --oldest-dump "$oldest" || {
	echo "the backup in $out is complete, but deleted content was not pruned from the object copy (see above)" >&2
	echo "pruning reads the database: SERVER_BIN needs PYN_DATABASE_URL and access to that database" >&2
	exit 1
}
