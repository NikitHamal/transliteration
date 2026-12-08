#!/usr/bin/env bash
# Downloads the lexicon and packed model into desktop/data from the desktop-data release.
set -euo pipefail
TAG="${DATA_TAG:-desktop-data-v1}"
REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/data"
mkdir -p "$OUT"
for f in lex_ne.tsv direct_ne.tsv model.meta s2s.tlmw; do
  curl -fsSL -o "$OUT/$f" "https://github.com/$REPO/releases/download/$TAG/$f"
done
echo "data ready in $OUT"
