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

kubeconform -strict -summary -ignore-missing-schemas -kubernetes-version 1.30.0 "$out"/*.yaml
