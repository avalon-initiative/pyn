#!/usr/bin/env bash
# Installs the chart into the current cluster (a kind cluster in CI) against a throwaway PostgreSQL and RustFS, waits for
# /readyz, then runs blue and green side by side, swaps the router between them and upgrades a slot, and finally
# upgrades from the chart of the latest earlier release when one exists. Last, it turns the canary on and off again on
# a running install with a real Argo Rollouts controller. Never run it against a cluster you keep.
set -Eeuo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
chart="$root/deploy/helm/pyn"
kind_dir="$chart/ci/kind"
ns=pyn-test
work=$(mktemp -d)
pf=()
cleanup() {
  for pid in "${pf[@]:-}"; do [ -z "$pid" ] || kill "$pid" 2>/dev/null || true; done
  rm -rf "$work"
}
trap cleanup EXIT
# What a failed or aborted release leaves behind: smoke pods, Service selectors and what the controller did.
canary_state() {
  kubectl get crd rollouts.argoproj.io >/dev/null 2>&1 || return 0
  echo "--- canary state"
  kubectl -n $ns get rs,pods --show-labels
  kubectl -n $ns get svc -o wide
  kubectl -n $ns get endpoints
  kubectl -n $ns describe pods -l app.kubernetes.io/component=smoke
  kubectl -n $ns logs -l app.kubernetes.io/component=smoke --tail=60 --prefix
  kubectl -n argo-rollouts logs deploy/argo-rollouts | grep -E 'pyn-server' | grep -E 'Switched|Scaled|adopting|delaying|Abort|abort' | tail -60
}

trap 'k logs -l app.kubernetes.io/component=tls-init --tail=60 --prefix >&2 || true; canary_state >&2 || true; echo "--- cluster state" >&2; kubectl -n $ns get pods,svc,endpoints >&2 || true; kubectl -n $ns logs -l app.kubernetes.io/component=server --tail=40 --all-containers --prefix >&2 || true' ERR

k() { kubectl -n "$ns" "$@"; }
hx() { helm --namespace "$ns" "$@"; }
rand() { openssl rand -hex "$1"; }

# Waits for a URL on a local port to answer 200 through a port-forward to a Service.
check_url() {
  local svc=$1 port=$2 path=$3 local_port=$4 pid=""
  for _ in $(seq 1 30); do
    # A forward is tied to one pod and exits when that pod goes, which may be one still being replaced.
    if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
      k port-forward "svc/$svc" "$local_port:$port" >/dev/null &
      pid=$!
      pf+=("$pid")
    fi
    if curl -fsS "http://127.0.0.1:$local_port$path" >/dev/null 2>&1; then
      kill "$pid" 2>/dev/null || true
      return 0
    fi
    sleep 1
  done
  echo "$path on $svc did not answer 200:" >&2
  curl -sS -i "http://127.0.0.1:$local_port$path" >&2 || true
  k logs -l app.kubernetes.io/component=web --tail=20 >&2 || true
  return 1
}

# An earlier chart has no extraVolumes, so its slots get the CA mount by patch; the upgrade then renders the same.
mount_ca() {
  k patch deploy "$1" --patch '{"spec":{"template":{"spec":{"volumes":[{"name":"s3-ca","configMap":{"name":"kind-ca","defaultMode":420}}],"containers":[{"name":"server","volumeMounts":[{"name":"s3-ca","mountPath":"/etc/pyn-ca","readOnly":true}]}]}}}}'
}

wait_rollout() { for d in "$@"; do k rollout status "deploy/$d" --timeout=240s; done; }

endpoint_pods() { k get endpoints "$1" -o jsonpath='{range .subsets[*].addresses[*]}{.targetRef.name}{"\n"}{end}' | sort; }
slot_pods() { k get pods -l "app.kubernetes.io/component=$2,pyn.io/slot=$1" --field-selector=status.phase=Running -o name | sed 's|pod/||' | sort; }
expect_active() {
  local slot=$1
  for _ in $(seq 1 30); do
    if [ "$(endpoint_pods pyn-server)" = "$(slot_pods "$slot" server)" ] && [ -n "$(endpoint_pods pyn-server)" ]; then return 0; fi
    sleep 1
  done
  echo "pyn-server does not select the $slot slot" >&2
  return 1
}

# Creates the bucket with a signed PUT through a port-forward.
create_bucket() {
  k port-forward svc/rustfs 19000:9000 >/dev/null &
  local pid=$! key secret
  pf+=("$pid")
  key=$(k get secret pyn-s3 -o jsonpath='{.data.access-key-id}' | base64 -d)
  secret=$(k get secret pyn-s3 -o jsonpath='{.data.secret-access-key}' | base64 -d)
  for _ in $(seq 1 30); do
    if curl -fsS -X PUT --aws-sigv4 "aws:amz:us-east-1:s3" --user "$key:$secret" --cacert "$work/ca.crt" \
      --connect-to rustfs:9000:127.0.0.1:19000 "https://rustfs:9000/pyn" >/dev/null 2>&1; then
      if curl -fsS -o /dev/null http://127.0.0.1:19000/health 2>/dev/null; then
        echo "rustfs still answers plain http" >&2
        return 1
      fi
      kill "$pid" 2>/dev/null || true
      return 0
    fi
    sleep 1
  done
  echo "could not create the bucket" >&2
  return 1
}

# The server's TLS port answers with TLS 1.3 under the Secret's authority, refuses TLS 1.2, and the plain port stays.
check_tls() {
  local svc=$1 secret=$2 local_port=$3 host ca pid
  host="$svc.$ns.svc.cluster.local"
  ca="$work/$secret.ca.crt"
  k get secret "$secret" -o jsonpath='{.data.ca\.crt}' | base64 -d >"$ca"
  k port-forward "svc/$svc" "$local_port:7879" >/dev/null &
  pid=$!
  pf+=("$pid")
  local ok=""
  for _ in $(seq 1 30); do
    if curl -fsS --tlsv1.3 --cacert "$ca" --connect-to "$host:7879:127.0.0.1:$local_port" "https://$host:7879/readyz" >/dev/null 2>&1; then ok=1; break; fi
    sleep 1
  done
  [ -n "$ok" ] || { echo "$svc did not answer TLS 1.3 on 7879" >&2; kill "$pid" 2>/dev/null || true; return 1; }
  if curl -fsS --tls-max 1.2 --cacert "$ca" --connect-to "$host:7879:127.0.0.1:$local_port" "https://$host:7879/readyz" >/dev/null 2>&1; then
    echo "$svc accepted TLS 1.2" >&2
    return 1
  fi
  kill "$pid" 2>/dev/null || true
}

kubectl create namespace "$ns" --dry-run=client -o yaml | kubectl apply -f -
k create secret generic kind-postgres --from-literal=password="$(rand 16)"
k create secret generic pyn-database --from-literal=url="postgres://pyn:$(k get secret kind-postgres -o jsonpath='{.data.password}' | base64 -d)@postgres:5432/pyn?sslmode=verify-full"
k create secret generic pyn-secret-key --from-literal=secret-key="$(rand 32)"
k create secret generic pyn-s3 --from-literal=access-key-id="pyn$(rand 4)" --from-literal=secret-access-key="$(rand 16)"
# A throwaway CA and certificates for the postgres and rustfs Services, as services outside the chart would have.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj '/CN=kind test CA' \
  -keyout "$work/ca.key" -out "$work/ca.crt"
issue() {
  openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj "/CN=$1" \
    -keyout "$work/$1.key" -out "$work/$1.csr"
  printf '%s\n' basicConstraints=critical,CA:FALSE extendedKeyUsage=serverAuth "subjectAltName=DNS:$1" >"$work/$1.ext"
  openssl x509 -req -in "$work/$1.csr" -CA "$work/ca.crt" -CAkey "$work/ca.key" -CAcreateserial -days 2 \
    -extfile "$work/$1.ext" -out "$work/$1.crt"
}
issue postgres
issue rustfs
k create secret tls pyn-db-tls --cert="$work/postgres.crt" --key="$work/postgres.key"
k create secret generic pyn-s3-tls --from-file=rustfs_cert.pem="$work/rustfs.crt" --from-file=rustfs_key.pem="$work/rustfs.key"
k create configmap kind-ca --from-file=ca.crt="$work/ca.crt"
k apply -f "$kind_dir/deps.yaml"
wait_rollout postgres rustfs
create_bucket

# sqlx reads the CA as inline PEM, so no volume is needed.
common=(-f "$kind_dir/values.yaml" --set-file server.env.PGSSLROOTCERT="$work/ca.crt")

# PYN_KIND_SERVER_IMAGE (repository:tag, already loaded into the cluster) is the server built from this tree. Otherwise
# a release pull request names an image that is only published after its tag: install the newest released one.
if [ -n "${PYN_KIND_SERVER_IMAGE:-}" ]; then
  echo "== using the server image $PYN_KIND_SERVER_IMAGE"
  common+=(--set "server.image.repository=${PYN_KIND_SERVER_IMAGE%:*}" --set "server.image.tag=${PYN_KIND_SERVER_IMAGE##*:}" --set server.image.pullPolicy=Never)
else
  app=$(sed -n 's/^appVersion: *//p' "$chart/Chart.yaml")
  if [ -z "$(git -C "$root" tag --list "$app" "$app-*")" ]; then
    released=$(git -C "$root" tag --list 'v*' --sort=-v:refname | sed -n '1{s/-.*//;p}')
    [ -n "$released" ] || { echo "no release tag to take a server image from" >&2; exit 1; }
    echo "== $app is not released yet: using the $released server image"
    common+=(--set "server.image.tag=$released")
  fi
fi
# Likewise for a release made together with pyn-web.
web=$(sed -n '/^web:/,/^[^ #]/ s/^    tag: *//p' "$chart/values.yaml")
web_released=$("$root/scripts/web-releases.sh")
if ! grep -qx "$web" <<<"$web_released"; then
  released=$(tail -n 1 <<<"$web_released")
  [ -n "$released" ] || { echo "no pyn-web release to take a web image from" >&2; exit 1; }
  echo "== pyn-web $web is not released yet: using the $released web image"
  common+=(--set "web.image.tag=$released")
fi

echo "== standalone"
hx install pyn "$chart" "${common[@]}" --wait --timeout 5m
check_url pyn-web 8080 /readyz 18081
check_url pyn-server 7878 /readyz 18082
echo "== internal TLS"
k get secret pyn-internal-tls >/dev/null
check_tls pyn-server pyn-internal-tls 18101
k get pod -l app.kubernetes.io/component=web -o jsonpath='{.items[0].spec.containers[0].env[?(@.name=="PYN_API_URL")].value}' | grep -q '^https://pyn-server\.pyn-test\.svc\.cluster\.local:7879$'
before=$(k get secret pyn-internal-tls -o jsonpath='{.data.tls\.crt}')
hx upgrade pyn "$chart" "${common[@]}" --wait --timeout 5m
[ "$(k get secret pyn-internal-tls -o jsonpath='{.data.tls\.crt}')" = "$before" ] || { echo "an upgrade replaced a current certificate" >&2; exit 1; }
hx uninstall pyn --wait

echo "== an existing Secret replaces the generated one"
k delete secret pyn-internal-tls
names=""
for n in pyn-server pyn-server.$ns pyn-server.$ns.svc pyn-server.$ns.svc.cluster.local pyn-web pyn-web.$ns pyn-web.$ns.svc pyn-web.$ns.svc.cluster.local; do names="$names,DNS:$n"; done
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj /CN=pyn-server \
  -keyout "$work/own.key" -out "$work/own.csr"
printf '%s\n' basicConstraints=critical,CA:FALSE extendedKeyUsage=serverAuth "subjectAltName=${names#,}" >"$work/own.ext"
openssl x509 -req -in "$work/own.csr" -CA "$work/ca.crt" -CAkey "$work/ca.key" -CAcreateserial -days 2 -extfile "$work/own.ext" -out "$work/own.crt"
k create secret generic pyn-own-tls --from-file=ca.crt="$work/ca.crt" --from-file=tls.crt="$work/own.crt" --from-file=tls.key="$work/own.key"
hx install pyn "$chart" "${common[@]}" --set internalTls.existingSecret=pyn-own-tls --wait --timeout 5m
check_url pyn-web 8080 /readyz 18102
check_tls pyn-server pyn-own-tls 18103
if k get secret pyn-internal-tls >/dev/null 2>&1; then echo "a generated Secret exists" >&2; exit 1; fi
hx uninstall pyn --wait
k delete secret pyn-own-tls

echo "== the opt-out keeps plain HTTP"
hx install pyn "$chart" "${common[@]}" --set internalTls.enabled=false --wait --timeout 5m
check_url pyn-web 8080 /readyz 18104
if k get secret pyn-internal-tls >/dev/null 2>&1; then echo "a generated Secret exists" >&2; exit 1; fi
hx uninstall pyn --wait

previous=""
while read -r tag; do
  if git -C "$root" cat-file -e "$tag:deploy/helm/pyn/Chart.yaml" 2>/dev/null; then previous=$tag; break; fi
done < <(git -C "$root" tag --list 'v*' --sort=-v:refname)

if [ -n "$previous" ]; then
  echo "== slots from the chart of $previous"
  mkdir "$work/previous"
  git -C "$root" archive "$previous" deploy/helm/pyn | tar -x -C "$work/previous"
  old="$work/previous/deploy/helm/pyn"
else
  echo "== no earlier release carries the chart: the upgrade from a previous release is skipped"
  old="$chart"
fi

for slot in blue green; do
  hx install "pyn-$slot" "$old" "${common[@]}" --set mode=slot --set "slot=$slot"
  mount_ca "pyn-$slot-server"
done
hx install pyn "$old" "${common[@]}" --set mode=router --set activeSlot=blue --set ingress.enabled=true --set ingress.host=pyn.test
wait_rollout pyn-blue-server pyn-green-server pyn-blue-web pyn-green-web
expect_active blue
check_url pyn-web 8080 /readyz 18083

echo "== upgrade both slots to this chart"
if [ -n "$previous" ]; then
  for slot in blue green; do
    hx upgrade "pyn-$slot" "$chart" --reset-then-reuse-values
  done
  hx upgrade pyn "$chart" --reset-then-reuse-values
  wait_rollout pyn-blue-server pyn-green-server pyn-blue-web pyn-green-web
fi

echo "== swap to green and back"
hx upgrade pyn "$chart" --reuse-values --set activeSlot=green
expect_active green
check_url pyn-web 8080 /readyz 18084
hx upgrade pyn "$chart" --reuse-values --set activeSlot=blue
expect_active blue

echo "== change one slot while the other serves"
hx upgrade pyn-green "$chart" --reuse-values --set server.env.PYN_WEBHOOKS_CONCURRENCY=4
wait_rollout pyn-green-server
expect_active blue
check_url pyn-green-server 7878 /readyz 18085
check_url pyn-web 8080 /readyz 18086

echo "== canary"
for r in pyn pyn-blue pyn-green; do hx uninstall "$r" --wait; done

# Downloads a pinned manifest and checks it before it reaches the cluster.
fetch() {
  curl -fsSL -o "$work/$1" "$2"
  echo "$3  $work/$1" | sha256sum --check --quiet
}
fetch rollouts.yaml https://github.com/argoproj/argo-rollouts/releases/download/v1.10.2/install.yaml \
  b8280994791eaee7eb91c8b84450efcc6e0292fca5aafc18c1b0ebc5d18dbefe
# CRDs only: the test reads the weights the controller writes, no Traefik routes them.
fetch traefik-crds.yaml https://raw.githubusercontent.com/traefik/traefik/v3.5.0/docs/content/reference/dynamic-configuration/kubernetes-crd-definition-v1.yml \
  77cb52154221904ceecaffd4af8f01ee2fa0f147b2ed5681a20a9bb718c16f9c
kubectl apply --server-side -f "$work/traefik-crds.yaml"
kubectl create namespace argo-rollouts
kubectl -n argo-rollouts apply --server-side -f "$work/rollouts.yaml"
kubectl -n argo-rollouts rollout status deploy/argo-rollouts --timeout=240s

# Waits until a jsonpath of an object has a value.
expect() {
  local object=$1 path=$2 want=$3
  for _ in $(seq 1 120); do
    [ "$(k get "$object" -o "jsonpath=$path" 2>/dev/null)" != "$want" ] || return 0
    sleep 2
  done
  echo "$object $path is not $want" >&2
  k get "$object" -o yaml >&2
  k get analysisruns,jobs,pods >&2
  return 1
}
weight() { echo "{.spec.weighted.services[?(@.name=='pyn-server-$1')].weight}"; }
patch_status() { k patch rollout pyn-server --subresource=status --type=merge -p "{\"status\":$1}"; }
keep() { k annotate "$1" pyn-server helm.sh/resource-policy=keep; }

# Client-side apply: the controller owns the selectors and weights it writes, which server-side apply would conflict on.
upgrade() { hx upgrade pyn "$chart" --server-side=false "$@"; }

hx install pyn "$chart" "${common[@]}" --set web.enabled=false --server-side=false --wait --timeout 5m
keep deploy
upgrade --reuse-values --set server.canary.enabled=true --set server.canary.scaleDownDelaySeconds=5 \
  --set-json 'server.canary.steps=[{"setWeight":50},{"smokeCheck":true},{"pause":{}}]'
expect rollout/pyn-server '{.status.phase}' Healthy
k get deploy pyn-server >/dev/null
# Foreground: the old pods match the Service too, so wait for them to go, not only for their owner.
k delete deploy pyn-server --cascade=foreground --wait
check_url pyn-server 7878 /readyz 18087
check_url pyn-server-stable 7878 /readyz 18088

echo "== a new revision passes the smoke check, waits, and is promoted"
upgrade --reuse-values --set server.env.PYN_WEBHOOKS_CONCURRENCY=4
expect rollout/pyn-server '{.status.phase}' Paused
expect rollout/pyn-server '{.status.currentStepIndex}' 2
expect traefikservice/pyn-server-weighted "$(weight canary)" 50
expect traefikservice/pyn-server-weighted "$(weight stable)" 50
check_url pyn-server-canary 7878 /readyz 18089
patch_status '{"promoteFull":true}'
expect rollout/pyn-server '{.status.phase}' Healthy
expect traefikservice/pyn-server-weighted "$(weight stable)" 100

echo "== an upgrade during a pause, then an abort"
upgrade --reuse-values --set server.env.PYN_WEBHOOKS_CONCURRENCY=5
expect rollout/pyn-server '{.status.phase}' Paused
upgrade --reuse-values
expect traefikservice/pyn-server-weighted "$(weight canary)" 50
patch_status '{"abort":true}'
expect rollout/pyn-server '{.status.phase}' Degraded
expect traefikservice/pyn-server-weighted "$(weight canary)" 0
expect service/pyn-server-canary '{.spec.selector.rollouts-pod-template-hash}' \
  "$(k get service pyn-server-stable -o 'jsonpath={.spec.selector.rollouts-pod-template-hash}')"
check_url pyn-server-canary 7878 /readyz 18092
check_url pyn-server-stable 7878 /readyz 18090
upgrade --reuse-values --set server.env.PYN_WEBHOOKS_CONCURRENCY=4
expect rollout/pyn-server '{.status.phase}' Healthy

echo "== canary off again"
keep rollout
upgrade --reuse-values --set server.canary.enabled=false
wait_rollout pyn-server
k delete rollout pyn-server --cascade=foreground --wait
check_url pyn-server 7878 /readyz 18091

echo "helm kind test passed (previous: ${previous:-none})"
