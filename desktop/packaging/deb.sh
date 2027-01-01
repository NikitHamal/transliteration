#!/usr/bin/env bash
# Builds a .deb from a release build: deb.sh <version> [out-dir]
set -euo pipefail
VERSION="$1"; OUT="${2:-dist}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH="$(dpkg --print-architecture)"
P="$(mktemp -d)/pkg"
mkdir -p "$P/DEBIAN" "$P/usr/bin" "$P/usr/share/tlm" "$P/usr/share/ibus/component" "$OUT"
install -m755 "$ROOT/target/release/tlm-desktop" "$ROOT/target/release/tlm" "$P/usr/bin/"
if [ -f "$ROOT/target/release/tlm-ibus" ]; then
  install -m755 "$ROOT/target/release/tlm-ibus" "$P/usr/bin/"
fi
if [ ! -f "$ROOT/data/freq_ne.bin" ] || [ ! -s "$ROOT/data/freq_ne.bin" ]; then
  echo "error: required model file missing or empty: $ROOT/data/freq_ne.bin" >&2
  exit 1
fi
install -m644 "$ROOT"/data/{lex_ne.tsv,direct_ne.tsv,model.meta,s2s.tlmw,freq_ne.bin} "$P/usr/share/tlm/"
if [ -f "$ROOT/data/subword_lm.tsv" ]; then
  install -m644 "$ROOT/data/subword_lm.tsv" "$P/usr/share/tlm/"
fi
sed "s|<version>[^<]*</version>|<version>$VERSION</version>|" "$ROOT/packaging/transliterationlm.xml" > "$P/usr/share/ibus/component/transliterationlm.xml"
chmod 644 "$P/usr/share/ibus/component/transliterationlm.xml"
cat > "$P/DEBIAN/postinst" <<'P'
#!/bin/sh
set -e
if command -v ibus >/dev/null 2>&1; then
  ibus write-cache --system >/dev/null 2>&1 || true
fi
P
cat > "$P/DEBIAN/postrm" <<'P'
#!/bin/sh
set -e
if command -v ibus >/dev/null 2>&1; then
  ibus write-cache --system >/dev/null 2>&1 || true
fi
P
chmod 755 "$P/DEBIAN/postinst" "$P/DEBIAN/postrm"
cat > "$P/DEBIAN/control" <<C
Package: transliterationlm
Version: $VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Depends: libc6, libx11-6, libxtst6, libxi6, libxdo3, libgtk-3-0, libayatana-appindicator3-1
Recommends: ibus
Maintainer: Nikit Hamal <iamnikithamal@gmail.com>
Description: Type Nepali in Roman letters, anywhere
 Offline Roman to Devanagari typing with the v11 model and frequency table (freq_ne.bin).
 Includes the native IBus engine (tlm-ibus) for pure Wayland and X11 sessions
 as well as the tlm-desktop tray app and tlm CLI.
C
dpkg-deb --build --root-owner-group "$P" "$OUT/transliterationlm_${VERSION}_${ARCH}.deb" >/dev/null
echo "$OUT/transliterationlm_${VERSION}_${ARCH}.deb"
