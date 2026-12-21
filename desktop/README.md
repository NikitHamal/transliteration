# TransliterationLM desktop

Native Rust apps for Linux, macOS and Windows. Type Roman Nepali in any app and get Devanagari when you press Space or punctuation.

| crate | what it is |
|---|---|
| `tlm-core` | the engine: lexicon, phonetic keys, int8 transformer and spelling rules. No runtime dependencies. |
| `tlm-cli` | `tlm convert`, `tlm suggest`, `tlm eval` for quick checks and benchmarks; `tlm fix`, `tlm formal`, `tlm summary` for the writing tools |
| `tlm-desktop` | system-wide typing in the background |

## The engine

It is the same pipeline as the web app and the browser extension (v6 Pro): a 147k word lexicon and morphology propose candidates, the model scores them, a beam search handles unseen words, and orthography rules choose between spellings.

On the human Nepali test words (4,075 words) it gets 68.8% top-1 and 87.2% top-5. Against the ONNX Runtime reference the top-1 pick is identical for 99.3% of words. A word takes about 6 ms on one core.

The model is stored as int8 and used as int8, with hand written AVX2 and NEON dot products and a portable fallback, so there is no ONNX Runtime and no other dependency.

The sentence layer (word joining and the context model) lives in the web app and the extension. Here every word is ranked on its own, which is what typing needs.

## Using the app

- **Ctrl+Alt+Space** turns conversion on or off.
- **Ctrl+Alt+J** swaps the word you just typed for the next candidate. The choice is remembered.
- **Ctrl+Alt+Z** puts the word back as you typed it.
- Acronyms and common English words (`gmail`, `API`) are left alone.

Writing tools work on selected Nepali text in any app. The text is rewritten on your computer and pasted back over the selection; your clipboard is restored afterwards.

- **Ctrl+Alt+F** fixes spelling and spacing (हरु → हरू, राजनितिक → राजनीतिक, नेपाल को → नेपालको, `|` → `।`).
- **Ctrl+Alt+H** makes it formal: तिमी/तँ and ऊ/उनी become तपाईं/उहाँ, with the verbs to match.
- **Ctrl+Alt+S** replaces it with a short summary.

Settings are plain `key=value` lines in `~/.config/tlm/config` (`%APPDATA%\tlm\config` on Windows):

```
enabled=1     # start enabled
danda=1       # a full stop after a Devanagari word becomes ।
idle_secs=30  # release the model after this many idle seconds
```

### Memory

The model and lexicon are read from disk when you start typing and released after `idle_secs`. On Linux the process is about 25 MB while typing and about 5 MB idle.

## Install

Download the archive for your system from the releases page, then:

```sh
# Linux and macOS
tar xzf transliterationlm-desktop-*.tar.gz && cd transliterationlm-desktop-* && ./install.sh
# Debian and Ubuntu
sudo apt install ./transliterationlm_*.deb
```

On Windows unzip the archive and run `install.ps1` in PowerShell. The installer copies the files for the current user and starts the app at login. `tlm-desktop --uninstall` removes the autostart entry.

Platform notes:

- **macOS** asks for Accessibility and Input Monitoring permission on first run.
- **Linux** needs an X11 or XWayland session. Pure Wayland apps do not deliver key events to other programs.
- Key injection works by replacing the typed word, so very fast typing during the few milliseconds of a replacement can go wrong. Keys typed while the model is working are put back.

## Build

```sh
./scripts/fetch-data.sh    # lexicon and model, only needed when data/ is empty
cargo test -p tlm-core --release
cargo build --release
```

Linux needs `libx11-dev libxtst-dev libxi-dev libxdo-dev pkg-config libgtk-3-dev libayatana-appindicator3-dev`. The CLI embeds the model; the desktop app reads it from `data/` next to the binary, `/usr/share/tlm`, `~/.local/share/tlm` or the platform equivalents (override with `TLM_DATA`).

`tools/pack_model.py` converts an ONNX model into the packed `s2s.tlmw` and `model.meta`:

```sh
python3 tools/pack_model.py ../docs/model/v6_pro data
```

Check a change against a word list:

```sh
tlm eval words.tsv     # roman<TAB>expected
```
