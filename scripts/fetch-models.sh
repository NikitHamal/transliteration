#!/usr/bin/env bash
# Downloads the Standard and Lite model profiles (GGUF + ONNX + freq_ne.bin) from Hugging Face into docs/model.
set -euo pipefail

HF_REPO="${HF_REPO:-NikitHamal/transliteration-lm}"
HF_REV="${HF_REV:-main}"
BASE_URL="https://huggingface.co/${HF_REPO}/resolve/${HF_REV}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/docs/model"

ROOT_FILES=(
  config.json ctx.int8.onnx ctx.q8_0.gguf ctx_vocab.txt direct_ne.tsv
  freq_ne.bin lex_hi.tsv lex_ne.tsv subword_lm.tsv
)

SUB_FILES=(
  standard/config.json standard/decoder.int8.onnx standard/encoder.int8.onnx standard/model.q8_0.gguf standard/vocab.json
  lite/config.json lite/decoder.int8.onnx lite/encoder.int8.onnx lite/model.q8_0.gguf lite/vocab.json
)

mkdir -p "$OUT" "$OUT/standard" "$OUT/lite"

for rel in "${ROOT_FILES[@]}" "${SUB_FILES[@]}"; do
  curl -fsSL -o "$OUT/$rel" "${BASE_URL}/${rel}"
done

echo "models ready in $OUT (from ${HF_REPO}@${HF_REV})"
