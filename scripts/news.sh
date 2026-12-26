#!/bin/sh
# Writes the notes of a release: scripts/news.sh [tag of the release before]
# The news are the lines that NEWS.md has got since then.
set -eu
cd "$(dirname "$0")/.."
if [ -n "${1:-}" ]; then
  changes="$(git diff --unified=0 "$1" HEAD -- NEWS.md)"
  news="$(printf '%s\n' "$changes" | sed -n 's/^+\(- .*\)/\1/p')"
  if [ -n "$news" ]; then printf 'What is new:\n%s\n\n' "$news"; fi
fi
echo "For 64-bit Zorin OS 17, Ubuntu 22.04, Debian 12 and newer. Download the .deb and open it."
