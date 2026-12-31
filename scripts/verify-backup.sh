#!/usr/bin/env bash
# Check that a backup of backup.sh or backup-bucket.sh restores: into a scratch database and store, then check-objects
# and verify-history, with the time each step took. The live deployment is not touched.
# The database is a throwaway container beside the server image PYN_IMAGE. PYN_SCRATCH_DATABASE_URL names an empty
# database instead and runs pyn-server on this host; SERVER_BIN is then one program, never a container command.
# Usage: scripts/verify-backup.sh <backup-dir>/pyn-<timestamp>
#   (PYN_IMAGE, POSTGRES_VERSION; PYN_SCRATCH_DATABASE_URL, SERVER_BIN, PSQL, PG_RESTORE; TMPDIR, BACKUP_VERIFY_KEY)
set -euo pipefail
umask 077

if [ "$#" -ne 1 ] || [ -z "$1" ]; then
	echo "usage: $0 <backup-dir>/pyn-<timestamp>" >&2
	exit 2
fi
src=$(cd "$1" && pwd)

# With BACKUP_VERIFY_KEY (a full key fingerprint), SHA256SUMS must carry a good signature made by that key.
signed_by_trusted_key() {
	local want status
	want="$(printf '%s' "$BACKUP_VERIFY_KEY" | tr -d ' ' | tr 'a-f' 'A-F')"
	status="$(gpg --batch --status-fd 1 --verify "$src/SHA256SUMS.sig" "$src/SHA256SUMS" 2>/dev/null)" || return 1
	# Exactly one signature, and a plain good one: an expired or revoked key reports another keyword.
	[ "$(grep -cE '^\[GNUPG:\] (GOODSIG|BADSIG|EXPSIG|EXPKEYSIG|REVKEYSIG|ERRSIG) ' <<<"$status")" = 1 ] &&
		grep -q '^\[GNUPG:\] GOODSIG ' <<<"$status" &&
		awk -v key="$want" '$2 == "VALIDSIG" && ($3 == key || $NF == key) { found = 1 } END { exit !found }' <<<"$status"
}

now() { date +%s.%N; }
since() { awk -v a="$1" -v b="$(now)" 'BEGIN { printf "%.1f", b - a }'; }
timings=()
failed=0
began=$(now)
timed() { # timed <name> <command...>: a failure ends the run
	local name=$1 at
	shift
	at=$(now)
	"$@" || {
		echo "verify-backup: FAILED at: $name" >&2
		exit 1
	}
	timings+=("$name: $(since "$at") s")
}
checked() { # checked <name> <command...>: a failure is reported after the other checks ran
	local name=$1 at status=0
	shift
	at=$(now)
	"$@" || status=$?
	# check-objects exits 2 for faults in the object record only: every object is there.
	if [ "$status" = 2 ] && [ "$name" = check-objects ]; then
		echo "warning: check-objects reports faults in the object record; report them" >&2
	elif [ "$status" != 0 ]; then
		failed=1
		name="$name FAILED"
	fi
	timings+=("$name: $(since "$at") s")
}

if [ -n "${BACKUP_VERIFY_KEY:-}" ]; then
	signed_by_trusted_key || {
		echo "$src is not signed by $BACKUP_VERIFY_KEY" >&2
		exit 1
	}
elif [ -f "$src/SHA256SUMS.sig" ]; then
	echo "warning: this backup is signed but the signature is not checked; set BACKUP_VERIFY_KEY" >&2
fi
sealed=""
[ ! -f "$src/db.dump.gpg" ] || sealed=.gpg
second=OBJECTS
[ ! -f "$src/objects.tar$sealed" ] || second="objects.tar$sealed"
for file in "db.dump$sealed" "$second"; do
	awk -v file="$file" '$2 == file { found = 1 } END { exit !found }' "$src/SHA256SUMS" || {
		echo "$src/SHA256SUMS does not cover $file" >&2
		exit 1
	}
done
sums() { (cd "$src" && sha256sum --check --quiet SHA256SUMS); }
timed checksums sums
unseal() {
	if [ -n "$sealed" ]; then gpg --batch --quiet --decrypt "$1"; else cat "$1"; fi
}

work=$(mktemp -d)
network=""
database=""
cleanup() {
	[ -z "$database" ] || docker rm --force --volumes "$database" >/dev/null 2>&1 || true
	[ -z "$network" ] || docker network rm "$network" >/dev/null 2>&1 || true
	rm -rf "$work"
}
trap cleanup EXIT

# Where the objects of this backup are.
copy=""
if [ "$second" = OBJECTS ]; then
	read -r kind where <"$src/OBJECTS"
	case "$kind" in
	directory) copy=$(cd "$src/$where" && pwd) ;;
	bucket)
		if [ "${PYN_BACKUP_S3_BUCKET:-}" != "$where" ]; then
			echo "the objects of this backup are in bucket $where; set PYN_BACKUP_S3_* to reach it" >&2
			exit 2
		fi
		;;
	*)
		echo "$src/OBJECTS names no object copy" >&2
		exit 2
		;;
	esac
else
	mkdir "$work/copy"
	extract() { unseal "$src/$second" | tar --extract --no-same-owner --directory "$work/copy"; }
	timed "extract objects" extract
	copy="$work/copy"
fi

# The live store's settings must not reach the scratch restore.
unset "${!PYN_S3_@}"
if [ -n "${PYN_SCRATCH_DATABASE_URL:-}" ]; then
	read -ra server <<<"${SERVER_BIN:-pyn-server}"
	read -ra psql <<<"${PSQL:-psql}"
	read -ra pg_restore <<<"${PG_RESTORE:-pg_restore}"
	# A command such as docker compose run brings its own settings, which can name the live store.
	[ "${#server[@]}" = 1 ] || {
		echo "with PYN_SCRATCH_DATABASE_URL, SERVER_BIN must be a pyn-server of this host, not a command; use PYN_IMAGE to run a container" >&2
		exit 2
	}
	export PYN_DATABASE_URL="$PYN_SCRATCH_DATABASE_URL" PYN_DATA_DIR="$work/store"
	mkdir "$work/store"
	tables=$("${psql[@]}" --dbname "$PYN_DATABASE_URL" --no-psqlrc --quiet --set ON_ERROR_STOP=1 --tuples-only --no-align \
		--command "SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname NOT IN ('pg_catalog', 'information_schema')")
	[ "$tables" = 0 ] || {
		echo "PYN_SCRATCH_DATABASE_URL holds $tables table(s); name an empty database" >&2
		exit 1
	}
	from=$copy
	load() {
		unseal "$src/db.dump$sealed" |
			"${pg_restore[@]}" --dbname "$PYN_DATABASE_URL" --no-owner --exit-on-error --single-transaction
	}
	# Read-only proof, before any object is written, that SERVER_BIN uses the settings above: it cannot check the
	# empty database, and once that is loaded it names the data directory it is given.
	refuse() {
		printf '%s\n' "$1" >&2
		echo "verify-backup: SERVER_BIN does not use the scratch database and store; nothing was restored into a store" >&2
		exit 1
	}
	empty_database_seen() {
		local out
		if out=$("${server[@]}" verify-history 2>&1) || grep -q '^checked:' <<<"$out"; then refuse "$out"; fi
	}
	scratch_store_seen() {
		local out
		out=$(PYN_DATA_DIR="$work/probe" "${server[@]}" check-objects 2>&1) || true
		grep -qF "directory $work/probe" <<<"$out" || refuse "$out"
	}
else
	: "${PYN_IMAGE:?set PYN_IMAGE to the server image of the backup, or PYN_SCRATCH_DATABASE_URL to an empty database}"
	network="pyn-verify-$$-$RANDOM"
	docker network create "$network" >/dev/null
	password=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
	database="$network-db"
	POSTGRES_PASSWORD="$password" docker run --detach --name "$database" --network "$network" \
		--env POSTGRES_USER=pyn --env POSTGRES_PASSWORD --env POSTGRES_DB=pyn "postgres:${POSTGRES_VERSION:-16}" >/dev/null
	ready() {
		for _ in $(seq 60); do
			# Over TCP: the server that only initialises the folder listens on the socket alone.
			docker exec "$database" pg_isready --quiet --host 127.0.0.1 --username pyn && return
			sleep 1
		done
		return 1
	}
	timed "start scratch database" ready
	mkdir "$work/store"
	run=(docker run --rm --network "$network" --user "$(id -u):$(id -g)" --volume "$work:/work"
		--env "PYN_DATABASE_URL=postgres://pyn:$password@$database:5432/pyn?sslmode=disable"
		--env PYN_DATABASE_ALLOW_PLAINTEXT=true --env PYN_DATA_DIR=/work/store)
	for name in "${!PYN_BACKUP_S3_@}"; do
		if [[ "$name" != *_FILE || -z "${!name}" ]]; then
			run+=(--env "$name")
			continue
		fi
		# A credentials file is mounted at its own path, read-only.
		[ -f "${!name}" ] || {
			echo "$name names no file: ${!name}" >&2
			exit 2
		}
		file="$(cd "$(dirname "${!name}")" && pwd)/$(basename "${!name}")"
		run+=(--volume "$file:$file:ro" --env "$name=$file")
	done
	from=""
	if [ "$copy" = "$work/copy" ]; then
		from=/work/copy
	elif [ -n "$copy" ]; then
		run+=(--volume "$copy:/copy:ro")
		from=/copy
	fi
	server=("${run[@]}" "$PYN_IMAGE")
	load() {
		unseal "$src/db.dump$sealed" | docker exec --interactive "$database" \
			pg_restore --username pyn --dbname pyn --no-owner --exit-on-error --single-transaction
	}
fi

if [ -n "$from" ]; then from=(--from-dir "$from"); else from=(--from-backup-s3); fi
[ -z "${PYN_SCRATCH_DATABASE_URL:-}" ] || empty_database_seen
timed "restore database" load
[ -z "${PYN_SCRATCH_DATABASE_URL:-}" ] || scratch_store_seen
# --verify reads every object back and compares its hash. --force: no server can be using the new store.
timed "restore objects" "${server[@]}" restore-objects "${from[@]}" --verify --force
checked check-objects "${server[@]}" check-objects
checked verify-history "${server[@]}" verify-history

echo "verify-backup: $src"
printf '  %s\n' "${timings[@]}" "total: $(since "$began") s"
if [ "$failed" != 0 ]; then
	echo "verify-backup: FAILED" >&2
	exit 1
fi
echo "verify-backup: passed"
