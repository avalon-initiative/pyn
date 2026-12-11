#!/usr/bin/env bash
# Prints the release body: the `## TLDR` section of the release pull request of $GITHUB_SHA (when non-empty), special thanks (when
# there is anyone to thank), then GitHub's generated notes. Needs GITHUB_REPOSITORY, GITHUB_SHA and gh.
set -euo pipefail

tag="${1:?usage: $0 <tag>}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
sha="${GITHUB_SHA:?GITHUB_SHA is not set}"

# A failed lookup only loses the TLDR.
pr_body=$(gh api "repos/$repo/commits/$sha/pulls" --jq '.[0].body // ""' 2>/dev/null || true)
tldr=$(awk '
  { sub(/\r$/, "") }
  /^##[ \t]+TLDR[ \t]*$/ { on = 1; next }
  on && /^##[ \t]/ { exit }
  on { if (text == "" && $0 ~ /^[ \t]*$/) next; text = text $0 "\n"; if ($0 !~ /^[ \t]*$/) keep = length(text) }
  END { printf "%s", substr(text, 1, keep) }
' <<<"$pr_body")

notes=$(gh api "repos/$repo/releases/generate-notes" -f tag_name="$tag" --jq .body)
if ! head -n 1 <<<"$notes" | grep -qiE "^##[[:space:]]+what's changed"; then
  notes=$'## What\'s changed\n\n'"$notes"
fi

# Outside authors from the generated notes, plus the pull request's `## Thanks` section.
authors=$(grep -oE ' by @[A-Za-z0-9-]+(\[bot\])? in ' <<<"$notes" | awk '{print $2}' |
  grep -viE '^@(LunarVagabond|dependabot|github-actions)$|\[bot\]' | sort -fu | paste -sd' ' - || true)
extra=$(awk '
  { sub(/\r$/, "") }
  /^##[ \t]+Thanks[ \t]*$/ { on = 1; next }
  on && /^##[ \t]/ { exit }
  on && !/^[ \t]*$/ { print }
' <<<"$pr_body")
thanks=""
if [ -n "$authors$extra" ]; then
  thanks=$'## Special thanks\n\n'
  if [ -n "$authors" ]; then thanks+="Thank you for contributing to this release: ${authors// /, }"$'\n'; fi
  if [ -n "$extra" ]; then thanks+="$extra"$'\n'; fi
fi
if [ -n "$tldr" ]; then printf '%s\n\n' "$tldr"; fi
if [ -n "$thanks" ]; then printf '%s\n' "$thanks"; fi
printf '%s\n' "$notes"
