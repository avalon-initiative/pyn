#!/usr/bin/env bash
# Runs deploy/docker-compose.yml's database and a server built from this tree with real docker, for a throwaway machine (CI):
# upgrade of a plaintext database volume, the server's TLS port, TLS 1.3 only, unencrypted TCP refused and its opt-out, certificate and name
# verification, key access, restart, backup and restore.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
work=$(mktemp -d)
unset COMPOSE_PROFILES PYN_DATABASE_URL
export COMPOSE_PROJECT_NAME="pyn-dbtls-$$"
export COMPOSE_FILE="$work/docker-compose.yml"
image=ghcr.io/avalon-initiative/pyn-core:v0.0.0-dbtls

cleanup() {
  local code=$?
  [ "$code" = 0 ] || docker compose logs --no-color --tail 100 >&2 || true
  docker compose down --volumes --remove-orphans >&2 || true
  docker image rm "$image" >/dev/null 2>&1 || true
  rm -rf "$work"
  exit "$code"
}
trap cleanup EXIT
fail() { echo "compose-tls: FAILED: $*" >&2; exit 1; }
step() { echo "compose-tls: $*"; }

password=$(openssl rand -hex 24)
printf 'PYN_SERVER_VERSION=v0.0.0-dbtls\nPYN_WEB_VERSION=v0.0.0\nPOSTGRES_PASSWORD=%s\nPYN_SECRET_KEY=%s\nPYN_NETWORK_PREFIX=10.213.121\n' \
  "$password" "$(openssl rand -hex 32)" >"$work/.env"

sql() { docker compose exec -T db psql --username pyn --dbname pyn --no-psqlrc -At -v ON_ERROR_STOP=1 -c "$1" </dev/null; }
in_db() { docker compose exec -T db sh -c "$1" </dev/null; }
up() { docker compose up --detach --wait --wait-timeout 180 db server; }
ready() { docker compose exec -T server curl --silent --fail --retry 30 --retry-delay 1 --retry-all-errors http://127.0.0.1:7878/readyz </dev/null >/dev/null; }
server_tls() {
  local got
  got=$(sql "SELECT DISTINCT coalesce(s.version, 'none') FROM pg_stat_activity a JOIN pg_stat_ssl s USING (pid) WHERE a.client_addr IS NOT NULL")
  [ "$got" = TLSv1.3 ] || fail "the server's connections should all be TLSv1.3, got: ${got:-no connection}"
}

step "building the server image"
docker build --target server -t "$image" "$root"

step "an existing install: a database volume written without TLS"
cat >"$work/docker-compose.yml" <<'OLD'
services:
  db:
    image: postgres:16
    environment: {POSTGRES_USER: pyn, POSTGRES_DB: pyn, POSTGRES_PASSWORD: "${POSTGRES_PASSWORD}"}
    volumes: [pyn-db:/var/lib/postgresql/data]
    healthcheck: {test: [CMD, pg_isready, -h, 127.0.0.1, -U, pyn], interval: 2s, retries: 30}
volumes:
  pyn-db:
OLD
docker compose up --detach --wait --wait-timeout 120 db
sql "CREATE TABLE upgrade_marker (v text); INSERT INTO upgrade_marker VALUES ('kept')" >/dev/null
docker compose down

step "upgrading to the shipped Compose file"
cp "$root/deploy/docker-compose.yml" "$work/docker-compose.yml"
up
ready || fail "the server is not ready"
[ "$(sql 'SELECT v FROM upgrade_marker')" = kept ] || fail "the existing data is gone"
server_tls

step "the server's TLS port answers TLS 1.3 under the internal CA, not TLS 1.2, and the plain port stays"
tls_curl() { docker compose exec -T server curl --silent --fail --cacert /run/pyn-tls/ca.crt --resolve server-api:7879:127.0.0.1 "$@" https://server-api:7879/readyz </dev/null; }
tls_curl --tlsv1.3 >/dev/null || fail "no verified TLS 1.3 answer on 7879"
if tls_curl --tls-max 1.2 >/dev/null 2>&1; then fail "TLS 1.2 was accepted on 7879"; fi
[ "$(docker compose exec -T server stat -c '%u %a' /run/pyn-tls/server.key </dev/null)" = "10001 400" ] || fail "unexpected owner or mode of the server key"
[ "$(docker compose exec -T server ls -A /run/pyn-tls </dev/null | sort | tr '\n' ' ')" = "ca.crt server.crt server.key web.crt web.key " ] || fail "unexpected files in the certificate volume"
ready || fail "the plain port stopped answering"

step "the database accepts TLS 1.3 and nothing older"
[ "$(sql 'SHOW ssl_min_protocol_version')" = TLSv1.3 ] || fail "ssl_min_protocol_version is not TLSv1.3"
s_client="openssl s_client -starttls postgres -connect 127.0.0.1:5432 -CAfile /run/pyn-db-ca/ca.crt -verify_return_error"
in_db "$s_client -tls1_3 -verify_hostname db </dev/null >/dev/null 2>&1" || fail "a verified TLS 1.3 handshake failed"
if in_db "$s_client -tls1_2 </dev/null >/dev/null 2>&1"; then fail "TLS 1.2 was accepted"; fi

step "unencrypted TCP is refused, with the right password too"
# tcp <host> <sslmode>: a password sign-in from inside the database container
tcp() { docker compose exec -T -e PGPASSWORD="$password" db psql "host=$1 user=pyn dbname=pyn sslmode=$2 connect_timeout=5" -At -c 'SELECT 1' </dev/null; }
refuses_plaintext() {
  local host out
  for host in db 127.0.0.1; do
    tcp "$host" require >/dev/null || fail "an encrypted connection to $host failed"
    if out=$(tcp "$host" disable 2>&1); then fail "an unencrypted connection to $host was accepted"; fi
    [[ $out == *"no encryption"* ]] || fail "unexpected refusal from $host: $out"
  done
}
refuses_plaintext
[ "$(sql 'SELECT count(*) FROM pg_hba_file_rules WHERE error IS NOT NULL')" = 0 ] || fail "the access rules have errors"

step "keys stay in the database container"
[ "$(in_db 'stat -c "%U %a" /etc/pyn-db-server/server.key')" = "postgres 600" ] || fail "unexpected owner or mode of the server key"
[ "$(in_db 'stat -c "%U %a" /var/lib/pyn-db-ca/ca.key')" = "root 600" ] || fail "unexpected owner or mode of the CA key"
[ "$(docker compose exec -T server ls -A /run/pyn-db-ca </dev/null)" = ca.crt ] || fail "the server should see the CA certificate only"

step "another name or another CA is refused"
url="postgres://pyn:$password@db:5432/pyn?sslmode=verify-full&sslrootcert=/run/pyn-db-ca/ca.crt"
connects() { docker compose run --rm --no-deps -T -e "PYN_DATABASE_URL=$1" server check-objects </dev/null; }
connects "$url" || fail "check-objects cannot reach the database"
db_ip=$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(docker compose ps -q db)")
if connects "${url/@db:/@$db_ip:}"; then fail "a name the certificate lacks was accepted"; fi
if connects "${url%&sslrootcert=*}"; then fail "an unknown CA was accepted"; fi
plain_connects() {
  docker compose run --rm --no-deps -T -e "PYN_DATABASE_URL=postgres://pyn:$password@db:5432/pyn?sslmode=disable" \
    -e PYN_DATABASE_ALLOW_PLAINTEXT=true server check-objects </dev/null
}
if plain_connects; then fail "the database accepted the server without TLS"; fi

step "a restart reissues the server certificate under the same CA, and the running server reconnects"
fingerprint() { in_db "openssl x509 -in $1 -noout -fingerprint -sha256"; }
ca=$(fingerprint /run/pyn-db-ca/ca.crt)
leaf=$(in_db 'cat /etc/pyn-db-server/server.crt')
docker compose restart db
docker compose up --detach --wait --wait-timeout 120 db
[ "$(fingerprint /run/pyn-db-ca/ca.crt)" = "$ca" ] || fail "the CA changed"
[ "$(in_db 'cat /etc/pyn-db-server/server.crt')" != "$leaf" ] || fail "the server certificate was not reissued"
ready || fail "the server did not reconnect"
server_tls
docker compose up --detach --force-recreate --wait --wait-timeout 180 db
[ "$(fingerprint /run/pyn-db-ca/ca.crt)" = "$ca" ] || fail "the CA did not survive a recreated container"
ready || fail "the server did not reconnect to a recreated database"

step "backup and restore"
"$root/scripts/backup.sh" "$work/backups"
sql "UPDATE upgrade_marker SET v = 'changed'" >/dev/null
"$root/scripts/restore.sh" --yes "$(find "$work/backups" -maxdepth 1 -type d -name 'pyn-*')"
[ "$(sql 'SELECT v FROM upgrade_marker')" = kept ] || fail "the restore did not bring the data back"
ready || fail "the server is not ready after the restore"
server_tls

step "an operator can allow unencrypted TCP again"
cat >"$work/optout.yml" <<'YML'
services:
  db:
    command: [postgres, -c, hba_file=/var/lib/postgresql/data/pg_hba.conf]
YML
COMPOSE_FILE="$work/docker-compose.yml:$work/optout.yml" docker compose up --detach --wait --wait-timeout 120 db
tcp db disable >/dev/null || fail "the opt-out did not allow an unencrypted connection"
plain_connects || fail "the server cannot connect without TLS after the opt-out"

step "PostgreSQL 15, whose access rules cannot include a file"
docker compose stop
export COMPOSE_PROJECT_NAME="$COMPOSE_PROJECT_NAME-15" POSTGRES_VERSION=15
docker compose up --detach --wait --wait-timeout 120 db
# A first start can report healthy on its temporary server, which has no TCP
for _ in $(seq 1 30); do tcp db require >/dev/null 2>&1 && break; sleep 1; done
refuses_plaintext
docker compose restart db
docker compose up --detach --wait --wait-timeout 120 db
refuses_plaintext
step "OK"
