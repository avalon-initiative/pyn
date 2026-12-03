#!/usr/bin/env bash
# Installs the chart into the current cluster (a kind cluster in CI) against a throwaway PostgreSQL and RustFS, waits for
# /readyz, then runs blue and green side by side, swaps the router between them and upgrades a slot, and finally
# upgrades from the chart of the latest earlier release when one exists. Never run it against a cluster you keep.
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
trap 'echo "--- cluster state" >&2; kubectl -n $ns get pods,svc,endpoints >&2 || true; kubectl -n $ns logs -l app.kubernetes.io/component=server --tail=40 --all-containers --prefix >&2 || true' ERR

k() { kubectl -n "$ns" "$@"; }
hx() { helm --namespace "$ns" "$@"; }
rand() { openssl rand -hex "$1"; }

# Waits for a URL on a local port to answer 200 through a port-forward to a Service.
check_url() {
  local svc=$1 port=$2 path=$3 local_port=$4
  k port-forward "svc/$svc" "$local_port:$port" >/dev/null &
  local pid=$!
  pf+=("$pid")
  for _ in $(seq 1 30); do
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
    if curl -fsS -X PUT --aws-sigv4 "aws:amz:us-east-1:s3" --user "$key:$secret" "http://127.0.0.1:19000/pyn" >/dev/null 2>&1; then
      kill "$pid" 2>/dev/null || true
      return 0
    fi
    sleep 1
  done
  echo "could not create the bucket" >&2
  return 1
}

kubectl create namespace "$ns" --dry-run=client -o yaml | kubectl apply -f -
k create secret generic kind-postgres --from-literal=password="$(rand 16)"
k create secret generic pyn-database --from-literal=url="postgres://pyn:$(k get secret kind-postgres -o jsonpath='{.data.password}' | base64 -d)@postgres:5432/pyn"
k create secret generic pyn-secret-key --from-literal=secret-key="$(rand 32)"
k create secret generic pyn-s3 --from-literal=access-key-id="pyn$(rand 4)" --from-literal=secret-access-key="$(rand 16)"
k apply -f "$kind_dir/deps.yaml"
wait_rollout postgres rustfs
create_bucket

common=(-f "$kind_dir/values.yaml")

# A release pull request names an image that is only published after its tag: install the newest released one.
app=$(sed -n 's/^appVersion: *//p' "$chart/Chart.yaml")
if [ -z "$(git -C "$root" tag --list "$app" "$app-*")" ]; then
  released=$(git -C "$root" tag --list 'v*' --sort=-v:refname | sed -n '1s/-.*//p')
  [ -n "$released" ] || { echo "no release tag to take a server image from" >&2; exit 1; }
  echo "== $app is not released yet: using the $released server image"
  common+=(--set "server.image.tag=$released")
fi

echo "== standalone"
hx install pyn "$chart" "${common[@]}" --wait --timeout 5m
check_url pyn-web 8080 /readyz 18081
check_url pyn-server 7878 /readyz 18082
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

echo "helm kind test passed (previous: ${previous:-none})"
