#!/usr/bin/env sh
# Installs TransliterationLM for the current user and starts it at login.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$HOME/.local/bin"
if [ "$(uname)" = "Darwin" ]; then SHARE="$HOME/Library/Application Support/TransliterationLM"; else SHARE="$HOME/.local/share/tlm"; fi
mkdir -p "$BIN" "$SHARE"
cp "$HERE/tlm-desktop" "$HERE/tlm" "$BIN/"
if [ -f "$HERE/tlm-ibus" ]; then
  cp "$HERE/tlm-ibus" "$BIN/"
fi
cp "$HERE"/data/* "$SHARE/"
if [ "$(uname)" = "Linux" ] && [ -f "$HERE/transliterationlm.xml" ]; then
  IBUS_DIR="$HOME/.local/share/ibus/component"
  mkdir -p "$IBUS_DIR"
  sed "s|/usr/bin/tlm-ibus|$BIN/tlm-ibus|g" "$HERE/transliterationlm.xml" > "$IBUS_DIR/transliterationlm.xml"
  echo "Installed IBus component descriptor to $IBUS_DIR/transliterationlm.xml (run 'ibus restart' and enable TransliterationLM in Input Sources)."
fi
"$BIN/tlm-desktop" --install
echo "Installed to $BIN. Start now with: tlm-desktop &"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "Add $BIN to your PATH to use the tlm command." ;; esac
