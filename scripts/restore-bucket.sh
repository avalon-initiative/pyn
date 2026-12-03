#!/usr/bin/env bash
# Restore a backup made by scripts/backup-bucket.sh: the objects into the store PYN_S3_* names, then the database
# PYN_DATABASE_URL names, then check that the store holds every object the database names. Stop the server first.
# Both must be empty unless --replace, which empties the database's public schema and adds to the store.
# Usage: scripts/restore-bucket.sh [--replace] <backup-dir>/pyn-<timestamp>   (SERVER_BIN, PSQL, PG_RESTORE)
set -euo pipefail
umask 077

usage() {
	echo "usage: $0 [--replace] <backup-dir>/pyn-<timestamp>   (--replace restores over a database and store in use)" >&2
	exit 2
}

replace=0
if [ "${1:-}" = "--replace" ]; then
	replace=1
	shift
fi
[ "$#" -eq 1 ] && [ -n "$1" ] || usage
src="${1%/}"
read -ra server <<<"${SERVER_BIN:-pyn-server}"
read -ra psql <<<"${PSQL:-psql}"
read -ra pg_restore <<<"${PG_RESTORE:-pg_restore}"
: "${PYN_DATABASE_URL:?set PYN_DATABASE_URL to the database to restore into}"

(cd "$src" && sha256sum --check --quiet SHA256SUMS)
sealed=""
[ ! -f "$src/db.dump.gpg" ] || sealed=.gpg
unseal() {
	if [ -n "$sealed" ]; then gpg --batch --quiet --decrypt "$1"; else cat "$1"; fi
}
[ -z "$sealed" ] || unseal "$src/db.dump.gpg" >/dev/null
read -r kind where <"$src/OBJECTS"
case "$kind" in
directory) from=(--from-dir "$src/$where") ;;
bucket)
	if [ "${PYN_BACKUP_S3_BUCKET:-}" != "$where" ]; then
		echo "the objects of this backup are in bucket $where; set PYN_BACKUP_S3_* to reach it" >&2
		exit 2
	fi
	from=(--from-backup-s3)
	;;
*)
	echo "$src/OBJECTS names no object copy" >&2
	exit 2
	;;
esac

query=(--dbname "$PYN_DATABASE_URL" --no-psqlrc --quiet --set ON_ERROR_STOP=1)
tables=$("${psql[@]}" "${query[@]}" --tuples-only --no-align --command \
	"SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname NOT IN ('pg_catalog', 'information_schema')")
into=()
if [ "$replace" = 1 ]; then
	into=(--into-non-empty)
elif [ "$tables" != 0 ]; then
	echo "the database already holds $tables table(s); restore into an empty one, or pass --replace to empty it first" >&2
	exit 1
fi

# Objects before rows: an interrupted restore leaves objects nothing names, never rows without their content.
"${server[@]}" restore-objects "${from[@]}" "${into[@]}"
if [ "$replace" = 1 ]; then
	"${psql[@]}" "${query[@]}" --command 'DROP SCHEMA public CASCADE; CREATE SCHEMA public;'
fi
unseal "$src/db.dump$sealed" | "${pg_restore[@]}" --dbname "$PYN_DATABASE_URL" --no-owner --exit-on-error --single-transaction
"${server[@]}" check-objects
echo "restored from $src; start the server, then run pyn verify on each repository"
