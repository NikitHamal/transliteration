#!/usr/bin/env bash
# Builds a release archive for one target: package.sh <target-triple> <version> [out-dir]
set -euo pipefail
TARGET="$1"; VERSION="$2"; OUT="${3:-dist}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/$TARGET/release"
[ -d "$BIN" ] || BIN="$ROOT/target/release"
NAME="transliterationlm-desktop-$VERSION-$TARGET"
STAGE="$(mktemp -d)/$NAME"
mkdir -p "$STAGE/data" "$OUT"
EXT=""; case "$TARGET" in *windows*) EXT=".exe";; esac
cp "$BIN/tlm-desktop$EXT" "$BIN/tlm$EXT" "$STAGE/"
if [[ "$TARGET" == *linux* ]] && [ -f "$BIN/tlm-ibus" ]; then
  cp "$BIN/tlm-ibus" "$STAGE/"
  sed "s|<version>[^<]*</version>|<version>$VERSION</version>|" "$ROOT/packaging/transliterationlm.xml" > "$STAGE/transliterationlm.xml"
fi
if [ ! -f "$ROOT/data/freq_ne.bin" ] || [ ! -s "$ROOT/data/freq_ne.bin" ]; then
  echo "error: required model file missing or empty: $ROOT/data/freq_ne.bin" >&2
  exit 1
fi
cp "$ROOT"/data/{lex_ne.tsv,direct_ne.tsv,model.meta,s2s.tlmw,freq_ne.bin} "$STAGE/data/"
if [ -f "$ROOT/data/subword_lm.tsv" ]; then
  cp "$ROOT/data/subword_lm.tsv" "$STAGE/data/"
fi
cp "$ROOT/README.md" "$STAGE/README.md"
case "$TARGET" in
  *windows*)
    cp "$ROOT/packaging/install.ps1" "$STAGE/"
    ABS_OUT="$(cd "$OUT" && pwd)"
    PY=python3; command -v python3 >/dev/null 2>&1 || PY=python
    (cd "$(dirname "$STAGE")" && "$PY" -m zipfile -c "$ABS_OUT/$NAME.zip" "$NAME")
    echo "$OUT/$NAME.zip" ;;
  *)
    cp "$ROOT/packaging/install.sh" "$STAGE/"
    chmod +x "$STAGE/install.sh"
    tar -C "$(dirname "$STAGE")" -czf "$OUT/$NAME.tar.gz" "$NAME"
    echo "$OUT/$NAME.tar.gz" ;;
esac
