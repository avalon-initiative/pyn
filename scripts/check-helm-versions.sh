#!/usr/bin/env bash
# Checks that the Helm chart's version and appVersion follow the workspace version in Cargo.toml.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
chart="$root/deploy/helm/pyn/Chart.yaml"
want=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml")
version=$(sed -n 's/^version: *//p' "$chart" | tr -d "\"'")
app=$(sed -n 's/^appVersion: *//p' "$chart" | tr -d "\"'")

fail=0
if [ "$version" != "$want" ]; then
  echo "chart version $version is not the workspace version $want" >&2
  fail=1
fi
if [ "$app" != "v$want" ]; then
  echo "chart appVersion $app is not the server image tag v$want" >&2
  fail=1
fi
[ "$fail" -eq 0 ] || exit 1
echo "chart $version, appVersion $app match the workspace version $want"
