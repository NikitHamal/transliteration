#!/usr/bin/env bash
# Downloads the lexicon, packed seq2seq/context models, and subword LM into desktop/data
# from the desktop-data release tag specified in scripts/models-manifest.json.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
MANIFEST="$ROOT/scripts/models-manifest.json"
MANIFEST_TAG=""
FILES=""

if [ -f "$MANIFEST" ]; then
  if command -v node >/dev/null 2>&1; then
    MANIFEST_TAG="$(node -e "const m=JSON.parse(require('fs').readFileSync(process.argv[1],'utf8')); console.log(m.desktop_data_tag||'')" "$MANIFEST")"
    FILES="$(node -e "const m=JSON.parse(require('fs').readFileSync(process.argv[1],'utf8')); console.log((m.desktop_files||[]).join(' '))" "$MANIFEST")"
  elif command -v python3 >/dev/null 2>&1; then
    MANIFEST_TAG="$(python3 -c "import json,sys; print(json.load(open(sys.argv[1])).get('desktop_data_tag',''))" "$MANIFEST")"
    FILES="$(python3 -c "import json,sys; print(' '.join(json.load(open(sys.argv[1])).get('desktop_files',[])))" "$MANIFEST")"
  else
    MANIFEST_TAG="$(grep -o '"desktop_data_tag": *"[^"]*"' "$MANIFEST" | head -n 1 | cut -d'"' -f4 || true)"
  fi
fi

TAG="${DATA_TAG:-${MANIFEST_TAG:-desktop-data-v1}}"
REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
OUT="$ROOT/desktop/data"
mkdir -p "$OUT"

if [ -z "$FILES" ]; then
  FILES="lex_ne.tsv direct_ne.tsv model.meta s2s.tlmw ctx.tlmw ctx_vocab.txt subword_lm.tsv"
fi

if command -v gh >/dev/null 2>&1 && [ -n "${GH_TOKEN:-}" ]; then
  for f in $FILES; do
    gh release download "$TAG" --repo "$REPO" --pattern "$f" --dir "$OUT" --clobber
  done
else
  for f in $FILES; do
    curl -fsSL -o "$OUT/$f" "https://github.com/$REPO/releases/download/$TAG/$f"
  done
fi

echo "data ready in $OUT (tag: $TAG)"
