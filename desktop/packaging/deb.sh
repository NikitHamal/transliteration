#!/usr/bin/env bash
# Builds a .deb from a release build: deb.sh <version> [out-dir]
set -euo pipefail
VERSION="$1"; OUT="${2:-dist}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH="$(dpkg --print-architecture)"
P="$(mktemp -d)/pkg"
mkdir -p "$P/DEBIAN" "$P/usr/bin" "$P/usr/share/tlm" "$P/etc/xdg/autostart" "$OUT"
install -m755 "$ROOT/target/release/tlm-desktop" "$ROOT/target/release/tlm" "$P/usr/bin/"
install -m644 "$ROOT"/data/{lex_ne.tsv,direct_ne.tsv,model.meta,s2s.tlmw} "$P/usr/share/tlm/"
cat > "$P/etc/xdg/autostart/tlm-desktop.desktop" <<D
[Desktop Entry]
Type=Application
Name=TransliterationLM
Comment=Roman to Devanagari typing
Exec=/usr/bin/tlm-desktop
Terminal=false
D
cat > "$P/DEBIAN/control" <<C
Package: transliterationlm
Version: $VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Depends: libc6, libx11-6, libxtst6, libxi6, libxdo3, libgtk-3-0, libayatana-appindicator3-1
Maintainer: Nikit Hamal <iamnikithamal@gmail.com>
Description: Type Nepali in Roman letters, anywhere
 System-wide Roman to Devanagari typing with an on-device model.
 Starts at login. Needs an X11 or XWayland session.
C
dpkg-deb --build --root-owner-group "$P" "$OUT/transliterationlm_${VERSION}_${ARCH}.deb" >/dev/null
echo "$OUT/transliterationlm_${VERSION}_${ARCH}.deb"
