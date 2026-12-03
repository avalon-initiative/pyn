#!/usr/bin/env bash
# Lints the chart and renders it with every values file in deploy/helm/pyn/ci, then validates the manifests against the
# Kubernetes schemas with kubeconform. Needs helm and kubeconform on PATH.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
chart="$root/deploy/helm/pyn"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

"$root/scripts/check-helm-versions.sh"
helm lint "$chart" --strict

for values in "$chart"/ci/*.yaml; do
  name=$(basename "$values" .yaml)
  helm lint "$chart" --strict -f "$values" >/dev/null
  helm template "$name" "$chart" -f "$values" --namespace pyn >"$out/$name.yaml"
  echo "rendered $name"
done

# The blue and green releases must not share an object, and the router must own the stable ones.
helm template pyn-blue "$chart" -f "$chart/ci/slot-blue.yaml" >"$out/own-blue.yaml"
helm template pyn-green "$chart" -f "$chart/ci/slot-green.yaml" >"$out/own-green.yaml"
helm template pyn "$chart" -f "$chart/ci/router.yaml" >"$out/own-router.yaml"
names() { grep -E '^(kind|  name):' "$1" | paste - - | sort; }
for pair in "blue green" "blue router" "green router"; do
  set -- $pair
  shared=$(comm -12 <(names "$out/own-$1.yaml") <(names "$out/own-$2.yaml"))
  [ -z "$shared" ] || { echo "releases $1 and $2 render the same object:" >&2; echo "$shared" >&2; exit 1; }
done
grep -q '^kind: Ingress' "$out/own-router.yaml" || { echo "the router release renders no Ingress" >&2; exit 1; }
if grep -q '^kind: Ingress' "$out/own-blue.yaml" "$out/own-green.yaml"; then
  echo "a slot release renders an Ingress" >&2
  exit 1
fi

# An ingress needs the trusted proxy list; [] counts, and without an ingress none is set.
for mode in standalone router slot; do
  args=(--set ingress.enabled=true --set ingress.host=pyn.example.com --set "mode=$mode")
  [ "$mode" != slot ] || args+=(--set slot=blue)
  if helm template pyn "$chart" "${args[@]}" >/dev/null 2>"$out/err"; then
    echo "mode $mode renders an ingress install without config.trustedProxyAddresses" >&2
    exit 1
  fi
  grep -q 'config.trustedProxyAddresses is required' "$out/err" || { cat "$out/err" >&2; exit 1; }
done
if grep -q PYN_TRUSTED_PROXY_ADDRESSES "$out/defaults.yaml" "$out/no-proxy.yaml"; then
  echo "an unset or empty trusted proxy list renders PYN_TRUSTED_PROXY_ADDRESSES" >&2
  exit 1
fi
grep -A1 'name: PYN_TRUSTED_PROXY_ADDRESSES' "$out/external-state.yaml" | grep -q '10.42.0.0/16' || {
  echo "the trusted proxy list does not reach the server" >&2
  exit 1
}

kubeconform -strict -summary -ignore-missing-schemas -kubernetes-version 1.30.0 "$out"/*.yaml
