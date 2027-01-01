#!/usr/bin/env bash
# Downloads the TransliterationLM v11 / v11_tiny model files (GGUF + ONNX + freq_ne.bin) into docs/model.
set -euo pipefail

REPO="${GITHUB_REPOSITORY:-NikitHamal/transliteration}"
MODEL_TAG="${MODEL_TAG:-models-v11}"
BASE_URL="https://github.com/${REPO}/releases/download/${MODEL_TAG}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/docs/model"

ROOT_FILES=(
  config.json ctx.int8.onnx ctx.q8_0.gguf ctx_vocab.txt decoder.int8.onnx direct_ne.tsv
  encoder.int8.onnx freq_ne.bin lex_hi.tsv lex_ne.tsv subword_lm.tsv vocab.json
)

SUB_FILES=(
  v11/config.json v11/decoder.int8.onnx v11/encoder.int8.onnx v11/model.q8_0.gguf v11/vocab.json
  v11_tiny/config.json v11_tiny/decoder.int8.onnx v11_tiny/encoder.int8.onnx v11_tiny/model.q8_0.gguf v11_tiny/vocab.json
)

mkdir -p "$OUT" "$OUT/v11" "$OUT/v11_tiny"

for rel in "${ROOT_FILES[@]}"; do
  curl -fsSL -o "$OUT/$rel" "${BASE_URL}/${rel}"
done

for rel in "${SUB_FILES[@]}"; do
  asset="${rel/\//-}"
  curl -fsSL -o "$OUT/$rel" "${BASE_URL}/${asset}"
done

echo "models ready in $OUT (from release ${MODEL_TAG} in ${REPO})"
