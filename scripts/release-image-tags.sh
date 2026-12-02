#!/usr/bin/env bash
# Prints the image references a release publishes, one per line: the version tag, then `latest` when the release is the newest
# by version (a backport leaves it where it is). The title slug is ignored. Needs GITHUB_REPOSITORY and gh authentication.
# Usage: scripts/release-image-tags.sh v1.0.0[-title] <image>
set -euo pipefail

tag="${1:?usage: $0 <tag> <image>}"
image="${2:?usage: $0 <tag> <image>}"
[[ "$tag" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-.*)?$ ]] || {
  echo "release-image-tags: '$tag' is not v<MAJOR>.<MINOR>.<PATCH>[-title]" >&2
  exit 1
}
version="${BASH_REMATCH[1]}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
flag="$("$here/release-latest.sh" "$tag")"

echo "${image}:v${version}"
if [ "$flag" = --latest ]; then echo "${image}:latest"; fi
