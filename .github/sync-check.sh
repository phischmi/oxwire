#!/usr/bin/env bash
# Compares the files shared with the sibling repository (see CLAUDE.md).
# Lines between "# >>> project-specific" and "# <<< project-specific" are
# ignored, everything else must be identical.
#
#   .github/sync-check.sh <owner/sibling> [branch]
#
# Compares with the sibling's branch of the same name if it exists, else with
# its main, so a change made on the same branch in both repos checks green.
set -euo pipefail

sibling=$1
branch=${2:-main}
files=(
  .github/workflows/ci.yml
  .github/dependabot.yml
  .github/sync-check.sh
  .dockerignore
  rustfmt.toml
  Dockerfile
  CLAUDE.md
)

if ! git ls-remote --exit-code --heads "https://github.com/$sibling" "$branch" >/dev/null; then
  branch=main
fi
echo "Comparing with $sibling@$branch"

strip() { sed '/>>> project-specific/,/<<< project-specific/{//!d}' "$1"; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail=0
for f in "${files[@]}"; do
  mkdir -p "$tmp/$(dirname "$f")"
  if ! curl -sfL "https://raw.githubusercontent.com/$sibling/$branch/$f" -o "$tmp/$f"; then
    echo "::error file=$f::missing in $sibling@$branch"; fail=1; continue
  fi
  if ! diff -u <(strip "$tmp/$f") <(strip "$f") >"$tmp/diff"; then
    echo "::error file=$f::differs from $sibling@$branch"
    cat "$tmp/diff"; fail=1
  fi
done
exit $fail
