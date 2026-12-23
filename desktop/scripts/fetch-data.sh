#!/usr/bin/env bash
# Downloads the v8 lexicon, compact bigram LM, and packed seq2seq model into desktop/data.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/data"
mkdir -p "$OUT"

if [ -n "${DATA_TAG:-}" ]; then
  REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
  for f in lex_ne.tsv direct_ne.tsv model.meta s2s.tlmw; do
    curl -fsSL -o "$OUT/$f" "https://github.com/$REPO/releases/download/$DATA_TAG/$f"
  done
  curl -fsSL -o "$OUT/subword_lm.tsv" "https://github.com/$REPO/releases/download/$DATA_TAG/subword_lm.tsv" || : > "$OUT/subword_lm.tsv"
  echo "data ready in $OUT (from release $DATA_TAG)"
  exit 0
fi

HF_REPO="${HF_REPO:-NikitHamal/transliteration-lm}"
HF_REV="${HF_REV:-main}"
MODEL_VARIANT="${MODEL_VARIANT:-v8_compact}"
BASE_URL="https://huggingface.co/${HF_REPO}/resolve/${HF_REV}"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/v8_compact"
if [ "$MODEL_VARIANT" != "v8_compact" ]; then
  mkdir -p "$TMP/$MODEL_VARIANT"
fi

for f in lex_ne.tsv direct_ne.tsv subword_lm.tsv \
         v8_compact/config.json v8_compact/vocab.json \
         v8_compact/encoder.int8.onnx v8_compact/decoder.int8.onnx; do
  curl -fsSL -o "$TMP/$f" "${BASE_URL}/${f}"
done

if [ "$MODEL_VARIANT" = "v8_pro" ]; then
  curl -fsSL -o "$TMP/v8_pro/config.json" "${BASE_URL}/v8_pro/config.json"
fi

PY=python3
command -v python3 >/dev/null 2>&1 || PY=python
"$PY" "$ROOT/tools/pack_model.py" "$TMP/$MODEL_VARIANT" "$OUT"
echo "v8 data ($MODEL_VARIANT) ready in $OUT"
