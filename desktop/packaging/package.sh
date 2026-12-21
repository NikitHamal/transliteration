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
cp "$ROOT"/data/{lex_ne.tsv,direct_ne.tsv,model.meta,s2s.tlmw,ctx.tlmw,ctx_vocab.txt} "$STAGE/data/"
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
