#!/usr/bin/env bash
# Downloads the model files from the models release tag specified in scripts/models-manifest.json into docs/model.
# Release assets are flat, so "v8_compact-encoder.int8.onnx" goes to docs/model/v8_compact/encoder.int8.onnx.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MANIFEST="$ROOT/scripts/models-manifest.json"
MANIFEST_TAG=""

if [ -f "$MANIFEST" ]; then
  if command -v node >/dev/null 2>&1; then
    MANIFEST_TAG="$(node -e "const m=JSON.parse(require('fs').readFileSync(process.argv[1],'utf8')); console.log(m.models_tag||'')" "$MANIFEST")"
  elif command -v python3 >/dev/null 2>&1; then
    MANIFEST_TAG="$(python3 -c "import json,sys; print(json.load(open(sys.argv[1])).get('models_tag',''))" "$MANIFEST")"
  else
    MANIFEST_TAG="$(grep -o '"models_tag": *"[^"]*"' "$MANIFEST" | head -n 1 | cut -d'"' -f4 || true)"
  fi
fi

TAG="${MODELS_TAG:-${MANIFEST_TAG:-models-v1}}"
REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
OUT="$ROOT/docs/model"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if command -v gh >/dev/null 2>&1; then
  gh release download "$TAG" --repo "$REPO" \
    --pattern '*.onnx' --pattern '*.json' --pattern '*.tsv' --pattern '*.txt' \
    --dir "$TMP" --clobber
else
  for name in $(curl -fsSL "https://api.github.com/repos/$REPO/releases/tags/$TAG" | grep -o '"name": *"[^"]*"' | cut -d'"' -f4 | grep -E '\.(onnx|json|tsv|txt)$'); do
    curl -fsSL -o "$TMP/$name" "https://github.com/$REPO/releases/download/$TAG/$name"
  done
fi

mkdir -p "$OUT"
shopt -s nullglob
for f in "$TMP"/*; do
  name="$(basename "$f")"
  if [ "$name" = "models-manifest.json" ]; then
    continue
  fi
  case "$name" in
    *-*) dir="${name%%-*}"; file="${name#*-}"; mkdir -p "$OUT/$dir"; mv "$f" "$OUT/$dir/$file" ;;
    *) mv "$f" "$OUT/$name" ;;
  esac
done
echo "models ready in $OUT (tag: $TAG)"
