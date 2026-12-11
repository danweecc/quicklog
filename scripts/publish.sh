#!/bin/bash
# Copy the committed tree (HEAD) into a separate publish repository, leaving out private
# working notes, and refuse if anything private turns up. This repository's own history is
# never published: the publish repository gets one new commit per run.
#
#   scripts/publish.sh <publish-repo-dir>
#
# Patterns that must never be published are read from .git/info/private-patterns (one
# extended regex per line). That file stays in .git, so it is never committed or pushed.
set -euo pipefail
cd "$(dirname "$0")/.."
DEST=${1:?usage: scripts/publish.sh <publish-repo-dir>}
PATTERNS=.git/info/private-patterns
EXCLUDE=(
  docs/01-log4om-findings.md
  docs/02-proposed-architecture.md
  docs/cw-language-neural-handoff.md
)

[ -f "$PATTERNS" ] || { echo "missing $PATTERNS"; exit 1; }
PAT="$PWD/$PATTERNS"
mkdir -p "$DEST"
if [ ! -d "$DEST/.git" ]; then
  git -C "$DEST" init -q -b main
fi
# Replace the publish tree (keep its .git).
find "$DEST" -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
git archive HEAD | tar -x -C "$DEST"
for f in "${EXCLUDE[@]}"; do rm -f "$DEST/$f"; done

# Privacy scan: text and binary files, names included.
hits=$( (cd "$DEST" && grep -r -n -a -i -E -f "$PAT" --exclude-dir=.git . 2>/dev/null || true) )
[ -z "$hits" ] || { echo "PRIVATE DATA FOUND, nothing committed:"; echo "$hits" | cut -c1-200; exit 1; }
names=$( (cd "$DEST" && find . -path ./.git -prune -o -print | grep -i -E -f "$PAT" || true) )
[ -z "$names" ] || { echo "PRIVATE FILE NAMES FOUND:"; echo "$names"; exit 1; }

src=$(git rev-parse --short=8 HEAD)
git -C "$DEST" add -A
if git -C "$DEST" diff --cached --quiet; then
  echo "Nothing new to publish."
  exit 0
fi
git -C "$DEST" -c user.name="danweecc" -c user.email="danweecc@users.noreply.github.com" \
  commit -q -m "${MESSAGE:-QuickLog update ($src)}"
git -C "$DEST" log --oneline -1
