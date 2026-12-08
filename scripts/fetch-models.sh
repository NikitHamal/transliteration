#!/usr/bin/env bash
# Downloads the model files from the models release into docs/model.
# Release assets are flat, so "v6_pro-encoder.int8.onnx" goes to docs/model/v6_pro/encoder.int8.onnx.
set -euo pipefail

TAG="${MODELS_TAG:-models-v1}"
REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/docs/model"
TMP="$(mktemp -d)"

if command -v gh >/dev/null 2>&1; then
  gh release download "$TAG" --repo "$REPO" --dir "$TMP" --clobber
else
  for name in $(curl -fsSL "https://api.github.com/repos/$REPO/releases/tags/$TAG" | grep -o '"name": *"[^"]*"' | cut -d'"' -f4 | grep -E '\.(onnx|json|tsv|txt)$'); do
    curl -fsSL -o "$TMP/$name" "https://github.com/$REPO/releases/download/$TAG/$name"
  done
fi

mkdir -p "$OUT"
for f in "$TMP"/*; do
  name="$(basename "$f")"
  case "$name" in
    *-*) dir="${name%%-*}"; file="${name#*-}"; mkdir -p "$OUT/$dir"; mv "$f" "$OUT/$dir/$file" ;;
    *) mv "$f" "$OUT/$name" ;;
  esac
done
rm -rf "$TMP"
echo "models ready in $OUT"
