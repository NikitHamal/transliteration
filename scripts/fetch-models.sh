#!/usr/bin/env bash
# Downloads the Transliteration LM model files (including v11, v11_tiny, and freq_ne.bin) from Hugging Face into docs/model.
set -euo pipefail

HF_REPO="${HF_REPO:-NikitHamal/transliteration-lm}"
HF_REV="${HF_REV:-main}"
BASE_URL="https://huggingface.co/${HF_REPO}/resolve/${HF_REV}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/docs/model"

FILES=(
  config.json ctx.int8.onnx ctx.q8_0.gguf ctx_vocab.txt decoder.int8.onnx direct_ne.tsv
  encoder.int8.onnx freq_ne.bin lex_hi.tsv lex_ne.tsv subword_lm.tsv vocab.json
  v11/config.json v11/decoder.int8.onnx v11/encoder.int8.onnx v11/vocab.json
  v11_tiny/config.json v11_tiny/decoder.int8.onnx v11_tiny/encoder.int8.onnx v11_tiny/vocab.json
)

for rel in "${FILES[@]}"; do
  mkdir -p "$OUT/$(dirname "$rel")"
  curl -fsSL -o "$OUT/$rel" "${BASE_URL}/${rel}"
done

echo "models ready in $OUT (from https://huggingface.co/${HF_REPO})"
