#!/usr/bin/env bash
# Downloads the v11 lexicon, frequency table, compact bigram LM, and packed seq2seq model into desktop/data.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/data"
mkdir -p "$OUT"

DATA_TAG="${DATA_TAG:-desktop-data-v11}"
if [ "$DATA_TAG" != "pack" ] && [ -n "$DATA_TAG" ]; then
  REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
  for f in lex_ne.tsv direct_ne.tsv model.meta s2s.tlmw; do
    curl -fsSL -o "$OUT/$f" "https://github.com/$REPO/releases/download/$DATA_TAG/$f"
  done
  curl -fsSL -o "$OUT/subword_lm.tsv" "https://github.com/$REPO/releases/download/$DATA_TAG/subword_lm.tsv" || : > "$OUT/subword_lm.tsv"
  curl -fsSL -o "$OUT/freq_ne.bin" "https://github.com/$REPO/releases/download/$DATA_TAG/freq_ne.bin" || : > "$OUT/freq_ne.bin"
  echo "data ready in $OUT (from release $DATA_TAG)"
  exit 0
fi

HF_REPO="${HF_REPO:-NikitHamal/transliteration-lm}"
HF_REV="${HF_REV:-main}"
MODEL_VARIANT="${MODEL_VARIANT:-v11_tiny}"
BASE_URL="https://huggingface.co/${HF_REPO}/resolve/${HF_REV}"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/$MODEL_VARIANT"

for f in config.json lex_ne.tsv direct_ne.tsv subword_lm.tsv freq_ne.bin \
         "$MODEL_VARIANT/config.json" "$MODEL_VARIANT/vocab.json" \
         "$MODEL_VARIANT/encoder.int8.onnx" "$MODEL_VARIANT/decoder.int8.onnx"; do
  curl -fsSL -o "$TMP/$f" "${BASE_URL}/${f}"
done

PY=python3
command -v python3 >/dev/null 2>&1 || PY=python
"$PY" "$ROOT/tools/pack_model.py" "$TMP/$MODEL_VARIANT" "$OUT"
echo "v11 data ($MODEL_VARIANT) ready in $OUT"
