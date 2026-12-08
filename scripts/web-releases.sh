#!/usr/bin/env bash
# Prints the image tag (vX.Y.Z) of every released pyn-web version, oldest first. PYN_WEB_REPO overrides the repository.
set -euo pipefail
git ls-remote --tags --refs "${PYN_WEB_REPO:-https://github.com/avalon-initiative/pyn-web.git}" 'refs/tags/v*' |
  sed -n 's|.*refs/tags/\(v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)\(-.*\)\{0,1\}$|\1|p' | sort -Vu
