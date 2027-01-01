#!/usr/bin/env bash
# Fetches Byakaran v0.1 (.byk4) model weights (and optional tokenizer) from Hugging Face
# using scripts/byakaran-v0.1-manifest.json with SHA256 verification.
#
# Usage:
#   ./desktop/scripts/fetch-byakaran.sh [--out <dir>] [--with-tokenizer]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
MANIFEST="$ROOT/scripts/byakaran-v0.1-manifest.json"
OUT="$ROOT/desktop/data"
WITH_TOKENIZER=0

usage() {
  cat <<'EOF'
Usage: fetch-byakaran.sh [OPTIONS]

Downloads Byakaran v0.1 .byk4 model weights from Hugging Face and verifies SHA256.

Options:
  --out <dir>        Destination directory (default: desktop/data)
  --with-tokenizer   Also download tokenizer.json alongside the model
  -h, --help         Show this help message
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --out)
      OUT="${2:?--out requires a directory path}"
      shift 2
      ;;
    --with-tokenizer)
      WITH_TOKENIZER=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

BASE_URL="https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/"
REMOTE_PATH="byakaran_v0.1_q4_b128_embq8.byk4"
LOCAL_FILENAME="byakaran_v0.1_q4_b128_embq8.byk4"
EXPECTED_SHA256="1a1e99f51dd9dd9082eb9fe731a9ebdf2e1998e059a24885b192815cb502c39b"
TOK_REMOTE="tokenizer.json"
TOK_LOCAL="byakaran_v0.1_tokenizer.json"
TOK_SHA256="c07180056992c20d81be7fcc8485a347dced4497bd808d83211e1389a5f94703"

if [ -f "$MANIFEST" ] && command -v python3 >/dev/null 2>&1; then
  read -r MANIFEST_BASE REMOTE_PATH LOCAL_FILENAME EXPECTED_SHA256 TOK_REMOTE TOK_LOCAL TOK_SHA256 < <(
    python3 - "$MANIFEST" <<'PY'
import json, sys
with open(sys.argv[1], "r", encoding="utf-8") as f:
    m = json.load(f)
hf = m.get("huggingface", {})
t = m["targets"]["v0.1"]
tok = m.get("tokenizer", {})
print(
    hf.get("base_url", "https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/"),
    t["remote_path"],
    t["local_filename"],
    t.get("sha256") or "-",
    tok.get("remote_path", "tokenizer.json"),
    tok.get("local_filename", "byakaran_v0.1_tokenizer.json"),
    tok.get("sha256") or "-",
)
PY
  )
  BASE_URL="${BYAKARAN_BASE_URL:-$MANIFEST_BASE}"
  [ "$EXPECTED_SHA256" = "-" ] && EXPECTED_SHA256=""
  [ "$TOK_SHA256" = "-" ] && TOK_SHA256=""
else
  BASE_URL="${BYAKARAN_BASE_URL:-$BASE_URL}"
fi

BASE_URL="${BASE_URL%/}/"
mkdir -p "$OUT"
DEST="$OUT/$LOCAL_FILENAME"

download_file() {
  local remote_path="$1"
  local dest_path="$2"
  local url="${BASE_URL}${remote_path}"
  echo "  source: $url"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --progress-bar -o "${dest_path}.part" "$url"
    mv "${dest_path}.part" "$dest_path"
  elif command -v wget >/dev/null 2>&1; then
    wget -O "${dest_path}.part" "$url"
    mv "${dest_path}.part" "$dest_path"
  else
    echo "Error: curl or wget is required to download Byakaran v0.1 assets." >&2
    exit 1
  fi
}

verify_sha256() {
  local file_path="$1"
  local expected="$2"
  if [ -z "$expected" ]; then
    return 0
  fi
  local actual=""
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file_path" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file_path" | awk '{print $1}')"
  else
    echo "Warning: neither sha256sum nor shasum found; skipping SHA256 verification." >&2
    return 0
  fi
  if [ "$actual" != "$expected" ]; then
    echo "Error: SHA256 mismatch for $file_path" >&2
    echo "  expected: $expected" >&2
    echo "  actual:   $actual" >&2
    exit 1
  fi
  echo "SHA256 verified: $actual"
}

echo "Fetching Byakaran v0.1 -> $DEST"
download_file "$REMOTE_PATH" "$DEST"
verify_sha256 "$DEST" "$EXPECTED_SHA256"

if [ "$WITH_TOKENIZER" -eq 1 ]; then
  TOK_DEST="$OUT/$TOK_LOCAL"
  echo "Fetching Byakaran v0.1 tokenizer -> $TOK_DEST"
  download_file "$TOK_REMOTE" "$TOK_DEST"
  verify_sha256 "$TOK_DEST" "$TOK_SHA256"
fi

echo "Byakaran v0.1 ready: $DEST"
