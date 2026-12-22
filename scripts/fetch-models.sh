#!/usr/bin/env bash
# Downloads the Transliteration LM model files (including v8_compact, v8_pro, v7_ultra_tiny) from Hugging Face into docs/model.
set -euo pipefail

HF_REPO="${HF_REPO:-NikitHamal/transliteration-lm}"
HF_REV="${HF_REV:-main}"
BASE_URL="https://huggingface.co/${HF_REPO}/resolve/${HF_REV}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/docs/model"

FILES=(
  config.json ctx.int8.onnx ctx_vocab.txt decoder.int8.onnx direct_ne.tsv
  encoder.int8.onnx lex_hi.tsv lex_ne.tsv subword_lm.tsv vocab.json
  v8_compact/config.json v8_compact/decoder.int8.onnx v8_compact/encoder.int8.onnx v8_compact/vocab.json
  v8_pro/config.json
  v7_ultra_tiny/config.json v7_ultra_tiny/decoder.int8.onnx v7_ultra_tiny/encoder.int8.onnx v7_ultra_tiny/vocab.json
  v6_pro/config.json v6_pro/decoder.int8.onnx v6_pro/encoder.int8.onnx v6_pro/vocab.json
  v5_pro/config.json v5_pro/decoder.int8.onnx v5_pro/encoder.int8.onnx v5_pro/vocab.json
  v5_tiny/config.json v5_tiny/decoder.int8.onnx v5_tiny/encoder.int8.onnx v5_tiny/vocab.json
  a4kd/config.json a4kd/decoder.int8.onnx a4kd/encoder.int8.onnx a4kd/vocab.json
  m2/config.json m2/decoder.int8.onnx m2/encoder.int8.onnx m2/vocab.json
)

for rel in "${FILES[@]}"; do
  mkdir -p "$OUT/$(dirname "$rel")"
  curl -fsSL -o "$OUT/$rel" "${BASE_URL}/${rel}"
done

echo "models ready in $OUT (from https://huggingface.co/${HF_REPO})"
