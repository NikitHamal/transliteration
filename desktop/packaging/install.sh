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
if [ "$(uname)" = "Linux" ]; then
  if [ -f "$HERE/transliterationlm.xml" ]; then
    SYS_IBUS_DIR="/usr/share/ibus/component"
    if [ -d "$SYS_IBUS_DIR" ] && [ -w "$SYS_IBUS_DIR" ]; then
      sed "s|/usr/bin/tlm-ibus|$BIN/tlm-ibus|g" "$HERE/transliterationlm.xml" > "$SYS_IBUS_DIR/transliterationlm.xml"
      if command -v ibus >/dev/null 2>&1; then
        ibus write-cache --system >/dev/null 2>&1 || ibus write-cache >/dev/null 2>&1 || true
      fi
      echo "Installed IBus component to $SYS_IBUS_DIR/transliterationlm.xml."
    else
      IBUS_DIR="$HOME/.local/share/ibus/component"
      ENV_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/environment.d"
      mkdir -p "$IBUS_DIR" "$ENV_DIR"
      sed "s|/usr/bin/tlm-ibus|$BIN/tlm-ibus|g" "$HERE/transliterationlm.xml" > "$IBUS_DIR/transliterationlm.xml"
      cat > "$ENV_DIR/tlm-ibus.conf" <<EOF
IBUS_COMPONENT_PATH=/usr/share/ibus/component:$IBUS_DIR
EOF
      if command -v ibus >/dev/null 2>&1; then
        IBUS_COMPONENT_PATH="/usr/share/ibus/component:$IBUS_DIR" ibus write-cache >/dev/null 2>&1 || true
      fi
      echo "Installed IBus component to $IBUS_DIR/transliterationlm.xml and configured $ENV_DIR/tlm-ibus.conf."
    fi
    echo "To activate Nepali typing: log out and log back in (or run 'ibus restart'), then add TransliterationLM (Nepali) in your desktop Input Sources / Keyboard settings."
  fi
  echo "Installed binaries to $BIN (tlm-desktop is not autostarted on Linux; use the native Nepali Input Source)."
else
  "$BIN/tlm-desktop" --install
  echo "Installed to $BIN. Start now with: tlm-desktop &"
fi
case ":$PATH:" in *":$BIN:"*) ;; *) echo "Add $BIN to your PATH to use the tlm command." ;; esac
