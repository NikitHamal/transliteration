#!/usr/bin/env sh
# Installs TransliterationLM for the current user and starts it at login.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$HOME/.local/bin"
if [ "$(uname)" = "Darwin" ]; then SHARE="$HOME/Library/Application Support/TransliterationLM"; else SHARE="$HOME/.local/share/tlm"; fi
mkdir -p "$BIN" "$SHARE"
cp "$HERE/tlm-desktop" "$HERE/tlm" "$BIN/"
cp "$HERE"/data/* "$SHARE/"
"$BIN/tlm-desktop" --install
echo "Installed to $BIN. Start now with: tlm-desktop &"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "Add $BIN to your PATH to use the tlm command." ;; esac
