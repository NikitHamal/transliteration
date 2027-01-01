#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/docs/wasm}"
MANIFEST_PATH="$ROOT_DIR/desktop/Cargo.toml"
WASM_IN="$ROOT_DIR/desktop/target/wasm32-unknown-unknown/release/tlm_byakaran.wasm"

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "error: wasm-bindgen CLI not found on PATH (install with: cargo install wasm-bindgen-cli)" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"

echo "Building tlm-byakaran (wasm32-unknown-unknown, --release --features wasm)..."
cargo build \
  --manifest-path "$MANIFEST_PATH" \
  -p tlm-byakaran \
  --target wasm32-unknown-unknown \
  --features wasm \
  --release

echo "Running wasm-bindgen (--target web) -> $OUT_DIR"
wasm-bindgen \
  "$WASM_IN" \
  --target web \
  --no-typescript \
  --out-dir "$OUT_DIR" \
  --out-name tlm_byakaran

if command -v wasm-opt >/dev/null 2>&1; then
  echo "Optimizing WASM with wasm-opt -Oz..."
  wasm-opt -Oz \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-mutable-globals \
    "$OUT_DIR/tlm_byakaran_bg.wasm" \
    -o "$OUT_DIR/tlm_byakaran_bg.wasm"
fi

ls -lh "$OUT_DIR/tlm_byakaran.js" "$OUT_DIR/tlm_byakaran_bg.wasm"
