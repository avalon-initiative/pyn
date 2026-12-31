#!/usr/bin/env bash
# Bucket restore drill for a throwaway machine (CI): real PostgreSQL and RustFS containers, backup-bucket.sh of a
# populated server, then restore-bucket.sh into an empty target, which must not differ, verify-backup.sh, injected
# failures over data in use, and --replace.
# Usage: scripts/drill-restore-bucket.sh [<bin-dir>]   (pyn-server and pyn; needs docker, psql, pg_dump, aws, curl)
# DRILL_FILES: the number of 512 KiB files seeded (default 200), the sample the printed times are for.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
# Settings inherited from a real deployment or CLI setup must not apply.
unset PYN_CLI_CONFIG PYN_SERVER PYN_TOKEN PYN_REPO PYN_USER PSQL PG_DUMP PG_RESTORE PYN_S3_PREFIX "${!BACKUP_@}"
bin=$(cd "${1:-${CARGO_TARGET_DIR:-$root/target}/debug}" && pwd)
work=$(mktemp -d)
pg="pyn-drill-pg-$$"
s3="pyn-drill-s3-$$"
server_pid=
cleanup() {
	local code=$?
	[ "$code" = 0 ] || tail -n 50 "$work/server.log" >&2 || true
	[ -z "$server_pid" ] || kill "$server_pid" 2>/dev/null || true
	docker rm --force --volumes "$pg" "$s3" >/dev/null 2>&1 || true
	rm -rf "$work"
	exit "$code"
}
trap cleanup EXIT
fail() { echo "drill: FAILED: $*" >&2; exit 1; }
step() { echo "drill: $*"; }

key=drill
secret=$(openssl rand -hex 16)
docker run --detach --name "$pg" -p 127.0.0.1:55432:5432 -e POSTGRES_USER=pyn -e POSTGRES_PASSWORD=pyn \
	-e POSTGRES_DB=pyn postgres:16 >/dev/null
docker run --detach --name "$s3" -p 127.0.0.1:59000:9000 -e RUSTFS_ACCESS_KEY="$key" -e RUSTFS_SECRET_KEY="$secret" \
	rustfs/rustfs:1.0.7 /data >/dev/null

base=postgres://pyn:pyn@127.0.0.1:55432
export PYN_DATABASE_URL="$base/pyn"
export PYN_S3_BUCKET=pyn PYN_S3_ENDPOINT=http://127.0.0.1:59000 PYN_S3_PATH_STYLE=true
export PYN_S3_ACCESS_KEY_ID="$key" PYN_S3_SECRET_ACCESS_KEY="$secret"
export PYN_SECRET_KEY
PYN_SECRET_KEY=$(openssl rand -hex 32)
export PYN_ADDR=127.0.0.1:57878 SERVER_BIN="$bin/pyn-server"
aws_s3() {
	AWS_ACCESS_KEY_ID="$key" AWS_SECRET_ACCESS_KEY="$secret" AWS_DEFAULT_REGION=us-east-1 \
		aws --endpoint-url "$PYN_S3_ENDPOINT" s3 "$@"
}
for _ in $(seq 60); do
	pg_isready --quiet --host 127.0.0.1 --port 55432 && aws_s3 ls >/dev/null 2>&1 && break
	sleep 2
done
aws_s3 mb s3://pyn

sql() { psql --dbname "$PYN_DATABASE_URL" --no-psqlrc -At -v ON_ERROR_STOP=1 -c "$1"; }
mark() { sql "CREATE TABLE IF NOT EXISTS drill (v text); DELETE FROM drill; INSERT INTO drill VALUES ('$1')" >/dev/null; }
expect_state() { # expect_state <value>
	local v left
	v=$(sql 'SELECT v FROM drill')
	[ "$v" = "$1" ] || fail "expected $1, found $v"
	left=$(sql "SELECT nspname FROM pg_namespace WHERE nspname = 'pyn_before_restore'")
	[ -z "$left" ] || fail "the schema $left is left over"
}

step "seeding a repository through the server"
token=$(openssl rand -hex 16)
password=$(openssl rand -hex 16)
PYN_SETUP_TOKEN="$token" "$bin/pyn-server" >"$work/server.log" 2>&1 &
server_pid=$!
url="http://$PYN_ADDR"
curl --silent --fail --retry 60 --retry-delay 1 --retry-connrefused --output /dev/null "$url/healthz"
curl --silent --fail --output /dev/null --header 'Content-Type: application/json' \
	--data "{\"token\":\"$token\",\"username\":\"ana\",\"password\":\"$password\",\"registration\":\"closed\",\"public_url\":\"$url\"}" \
	"$url/v1/setup"
export PYN_CONFIG_DIR="$work/config"
"$bin/pyn" config set --global server "$url"
printf '%s\n' "$password" | "$bin/pyn" login ana --password-stdin
"$bin/pyn" repo create demo
"$bin/pyn" org create studio
"$bin/pyn" repo create studio/assets
files=${DRILL_FILES:-200}
(
	cd "$work"
	"$bin/pyn" clone ana/demo
	cd demo
	echo hello >README.md
	head -c 3000000 /dev/urandom >art.png
	mkdir assets
	for i in $(seq "$files"); do head -c 524288 /dev/urandom >"assets/$i.bin"; done
	"$bin/pyn" add .
	"$bin/pyn" lock art.png
	"$bin/pyn" commit -m seed
	"$bin/pyn" push
	"$bin/pyn" switch -c feature
	echo more >>README.md
	"$bin/pyn" add README.md
	"$bin/pyn" commit -m feature
	"$bin/pyn" push -u origin feature
	"$bin/pyn" switch main
	"$bin/pyn" tag v1
	"$bin/pyn" push origin v1
	# Left held, so the backup holds a live lock.
	"$bin/pyn" lock art.png
)
kill "$server_pid"
wait "$server_pid" || true
server_pid=

mark backed-up
step "backing up $(sql 'SELECT pg_size_pretty(pg_database_size(current_database()))') of database, $files files of 512 KiB"
started=$SECONDS
"$root/scripts/backup-bucket.sh" "$work/backups"
step "backup took $((SECONDS - started)) s"
backup=$(find "$work/backups" -maxdepth 1 -type d -name 'pyn-*')

step "restore into an empty database and an empty prefix"
psql --dbname "$base/pyn" -v ON_ERROR_STOP=1 -c 'CREATE DATABASE fresh' >/dev/null
started=$SECONDS
PYN_DATABASE_URL="$base/fresh" PYN_S3_PREFIX=fresh "$root/scripts/restore-bucket.sh" "$backup"
step "restore took $((SECONDS - started)) s"
PYN_DATABASE_URL="$base/fresh" expect_state backed-up

step "the restored server holds the same rows and objects"
# number_floor is the one table a restore writes: it records that revision numbers must skip ahead.
rows() { pg_dump --data-only --inserts --exclude-table-data=number_floor --dbname "$1" | grep -vE '^(--|\\(un)?restrict|$)' | LC_ALL=C sort; }
rows "$base/pyn" >"$work/rows.live"
rows "$base/fresh" >"$work/rows.restored"
[ -s "$work/rows.live" ] || fail "no rows to compare"
diff "$work/rows.live" "$work/rows.restored" >/dev/null || fail "the restored database differs from the backed up one"
aws_s3 sync --only-show-errors s3://pyn "$work/objects.live" --exclude 'fresh/*'
aws_s3 sync --only-show-errors s3://pyn/fresh "$work/objects.restored"
diff -r "$work/objects.live" "$work/objects.restored" || fail "the restored store differs from the backed up one"

step "verifying the backup in a scratch database"
scratch() { # scratch <name> <backup>
	sql "CREATE DATABASE $1" >/dev/null
	PYN_SCRATCH_DATABASE_URL="$base/$1" "$root/scripts/verify-backup.sh" "$2"
}
scratch scratch "$backup" 2>&1 | tee "$work/verify.log"
# A verification that looked at nothing proves nothing.
for want in '^verified: [1-9]' '^checked: [1-9][0-9]* objects' \
	'^checked: [1-9][0-9]* repositories, [1-9][0-9]* paths, [1-9][0-9]* revisions, [1-9][0-9]* commits'; do
	grep -qE "$want" "$work/verify.log" || fail "the verification checked nothing: no line matches $want"
done

step "a backup of altered history does not verify"
psql --dbname "$base/fresh" -v ON_ERROR_STOP=1 \
	-c "UPDATE audit_events SET detail = 'altered' WHERE id = (SELECT min(id) FROM audit_events)" >/dev/null
PYN_DATABASE_URL="$base/fresh" PYN_S3_PREFIX=fresh "$root/scripts/backup-bucket.sh" "$work/altered"
if scratch altered "$(find "$work/altered" -maxdepth 1 -type d -name 'pyn-*')" >"$work/altered.log" 2>&1; then
	fail "altered history verified"
fi
grep -q hash_mismatch "$work/altered.log" || fail "the break is not named: $(cat "$work/altered.log")"

step "a backup with a damaged object does not verify"
cp -r "$work/backups" "$work/damaged"
object=$(find "$work/damaged/objects" -path '*/chunks/*' -type f ! -name '*.zst' -print -quit)
[ -n "$object" ] || fail "no uncompressed chunk to damage"
printf damage >>"$object"
if scratch damaged "$work/damaged/$(basename "$backup")" >"$work/damaged.log" 2>&1; then fail "a damaged object verified"; fi
grep -q 'FAILED at: restore objects' "$work/damaged.log" || fail "the damage was not found: $(cat "$work/damaged.log")"

step "a session of another role is refused, for an unprivileged owner of the target too"
sql "CREATE ROLE restorer LOGIN PASSWORD 'drill'" >/dev/null
sql "CREATE ROLE monitoring LOGIN PASSWORD 'drill'" >/dev/null
sql 'CREATE DATABASE owned OWNER restorer' >/dev/null
restore_owned() {
	PYN_DATABASE_URL=postgres://restorer:drill@127.0.0.1:55432/owned PYN_S3_PREFIX=owned "$root/scripts/restore-bucket.sh" "$backup"
}
psql --dbname postgres://monitoring:drill@127.0.0.1:55432/owned --no-psqlrc -c 'SELECT pg_sleep(600)' >"$work/monitoring.log" 2>&1 &
holder=$!
held=
for _ in $(seq 60); do
	held=$(sql "SELECT count(*) FROM pg_stat_activity WHERE usename = 'monitoring' AND datname = 'owned' AND state = 'active'")
	[ "$held" = 0 ] || break
	sleep 0.5
done
[ "$held" = 1 ] || fail "the other role's session did not open: $(cat "$work/monitoring.log")"
if restore_owned 2>"$work/refused"; then fail "another role's session was not refused"; fi
grep -qF 'are open: 1 (monitoring);' "$work/refused" || fail "the refusal does not name the role: $(cat "$work/refused")"
# Its timeout makes it wait until the session is gone.
[ "$(sql "SELECT pg_terminate_backend(pid, 30000) FROM pg_stat_activity WHERE usename = 'monitoring'")" = t ] ||
	fail "the other role's session is still open"
wait "$holder" || true
# Without --replace this passes only if the refused run left the database and the prefix empty.
restore_owned
PYN_DATABASE_URL="$base/owned" expect_state backed-up

mark current
# The server binary with one subcommand failing, after recording the schemas present then.
cat >"$work/failing-server" <<SHIM
#!/usr/bin/env bash
if [ "\$1" = check-objects ]; then
	psql --dbname "$PYN_DATABASE_URL" -At -c 'SELECT nspname FROM pg_namespace' >"$work/seen"
	echo "drill: injected failure" >&2
	exit 1
fi
exec "$bin/pyn-server" "\$@"
SHIM
chmod +x "$work/failing-server"

step "failure after the dump is loaded puts the previous schema back"
if SERVER_BIN="$work/failing-server" "$root/scripts/restore-bucket.sh" --replace "$backup"; then
	fail "the restore succeeded although the check failed"
fi
grep -qx pyn_before_restore "$work/seen" || fail "the schema was not set aside before the failure"
expect_state current

step "a schema left aside is refused"
sql 'CREATE SCHEMA pyn_before_restore' >/dev/null
if "$root/scripts/restore-bucket.sh" --replace "$backup"; then fail "a leftover schema was not refused"; fi
[ "$(sql 'SELECT v FROM drill')" = current ] || fail "the live schema changed"
sql 'DROP SCHEMA pyn_before_restore' >/dev/null

step "a clean --replace restore"
"$root/scripts/restore-bucket.sh" --replace "$backup"
expect_state backed-up

step "pruning against the real store"
"$bin/pyn-server" prune-deleted-objects
"$bin/pyn-server" check-objects
step "OK"
