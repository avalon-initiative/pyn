#!/usr/bin/env bash
# Back up a compose deployment: a pg_dump and a tar of the object store, then prune old backups.
# It does not copy .env: keep that file, with PYN_SECRET_KEY, in a secret store apart from the backups.
# Usage: scripts/backup.sh [backup-dir]   (BACKUP_DIR, RETENTION_DAYS=14, COMPOSE_FILE, BACKUP_RECIPIENT, BACKUP_SIGNING_KEY)
set -Eeuo pipefail
umask 077

dir="${1:-${BACKUP_DIR:-./backups}}"
keep="${RETENTION_DAYS:-14}"
compose=(docker compose)
[ -n "${COMPOSE_FILE:-}" ] || compose+=(-f "$(dirname "$0")/../docker-compose.yml")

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

# Database first: objects are written before the revisions that name them, so the later
# object copy is a superset of what the dump references.
"${compose[@]}" exec -T db pg_dump --username pyn --format custom pyn | seal >"$out/db.dump$sealed"
# tar exits 1 when a file changed while it was read (a staging file of a running upload); that is expected.
archive() {
	local rc=0
	"${compose[@]}" exec -T server tar --create --directory /data \
		--exclude=./.pyn-restore --exclude=./.pyn-previous --exclude=./.pyn-moved . || rc=$?
	[ "$rc" -le 1 ]
}
archive | seal >"$out/objects.tar$sealed"

( cd "$out" && sha256sum "db.dump$sealed" "objects.tar$sealed" >SHA256SUMS )
sign "$out"
trap - ERR
echo "backup written to $out"
echo "not included: .env and PYN_SECRET_KEY; without the key, webhook secrets and two-factor seeds in this dump cannot be read" >&2

find "$dir" -maxdepth 1 -type d -name 'pyn-????????T??????Z' -mtime "+$keep" -exec rm -rf {} +
