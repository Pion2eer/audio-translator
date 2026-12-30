#!/usr/bin/env bash
# Publishes what tools/release.sh put into dist/ as a GitHub release. The commit it was built from must be pushed first.
# Usage: tools/publish.sh notes.md
set -euo pipefail
cd "$(dirname "$0")/.."
notes=$1
test -z "$(git status --porcelain)" || { echo "commit your changes first"; exit 1; }
git fetch -q origin main
test "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" || { echo "push main first"; exit 1; }
index=$(mktemp -u); export GIT_INDEX_FILE=$index
add() { git update-index --add --cacheinfo "100644,$(git hash-object -w --no-filters "$1"),$2"; }
for f in dist/*; do add "$f" "files/$(basename "$f")"; done
add "$notes" notes.md
add .github/workflows/release.yml .github/workflows/release.yml
src=$(mktemp); git rev-parse HEAD > "$src"; add "$src" source; rm "$src"
commit=$(git commit-tree "$(git write-tree)" -m "Release files")
rm -f "$index"
# one commit without history: old installers don't pile up in the repository
git push -f origin "$commit:refs/heads/release"
