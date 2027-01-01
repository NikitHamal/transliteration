# TransliterationLM desktop

Native Rust apps for Linux, macOS and Windows. Type Roman Nepali in any app and get Devanagari when you press Space or punctuation.

| crate | what it is |
|---|---|
| `tlm-core` | the engine: lexicon, phonetic keys, int8 transformer, frequency table (`freq_ne.bin`), compact bigram LM, and spelling rules. No runtime dependencies. |
| `tlm-byakaran` | pure-Rust `.byk4` inference runtime for **Byakaran `v0.1`** Nepali neural grammar & spelling correction (native + optional WASM). |
| `tlm-cli` | `tlm convert`, `tlm suggest`, `tlm eval` for quick checks and benchmarks; `tlm fix` for spelling & spacing; `tlm byakaran` for Byakaran `v0.1` neural grammar correction |
| `tlm-desktop` | system-wide typing with a non-focus-stealing floating candidate popup (Windows, macOS, and X11 Linux) |
| `tlm-ibus` | native Linux IBus engine for pure Wayland and X11 sessions |

## The engine

It uses the hybrid pipeline (`lite` / `standard`): a 147k word lexicon and morphology propose candidates, the int8 transformer scores them, the binary frequency table (`freq_ne.bin`) ranks Nepali spelling frequencies, a beam search handles unseen words, orthography rules choose between spellings, and an optional compact stem-bigram LM (`subword_lm.tsv`) provides previous-word context scoring.

The model is stored as int8 and used as int8, with hand written AVX2 and NEON dot products and a portable fallback, so there is no ONNX Runtime and no other dependency.

## Using the app

- Type a Romanized Nepali word to see up to 5 ranked Devanagari candidates in a floating popup near the caret.
- **Space** commits the highlighted candidate (`#1` by default).
- **1**–**5** commits that candidate immediately and remembers the choice in `learned.tsv`.
- **Up / Down arrows** move the selection in the popup.
- **Escape** dismisses the popup and keeps the raw Roman text.
- **Ctrl+Alt+Space** turns conversion on or off.
- **Ctrl+Alt+J** swaps the word you just typed for the next candidate. The choice is remembered.
- **Ctrl+Alt+Z** puts the word back as you typed it.
- Acronyms and common English words (`gmail`, `API`) are left alone.

Writing tool on selected Nepali text in any app (rewritten offline and pasted back; clipboard is restored afterwards):

- **Ctrl+Alt+F** fixes spelling and spacing (हरु → हरू, राजनितिक → राजनीतिक, नेपाल को → नेपालको, `|` → `।`).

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

- **macOS** asks for Accessibility and Input Monitoring permission on first run (used for global typing and caret-anchored popup positioning).
- **Linux** ships `tlm-ibus`, a native IBus engine that works on both pure Wayland (GNOME, KDE, etc.) and X11 sessions without XWayland. Enable **TransliterationLM (Nepali)** in your system Input Sources after installing. (`tlm-desktop` remains available for X11 sessions.)
- **Windows** queries the active caret via `GetGUIThreadInfo` with window/pointer fallback to anchor the non-focus-stealing candidate popup.

## Build

```sh
./scripts/fetch-data.sh    # lexicon and model, only needed when data/ is empty
cargo test -p tlm-core --release
cargo build --release
```

Linux needs `libx11-dev libxtst-dev libxi-dev libxdo-dev pkg-config libgtk-3-dev libayatana-appindicator3-dev`. The CLI embeds the model; the desktop app reads it from `data/` next to the binary, `/usr/share/tlm`, `~/.local/share/tlm` or the platform equivalents (override with `TLM_DATA`).

`tools/pack_model.py` converts an ONNX model into the packed `s2s.tlmw` and `model.meta`:

```sh
python3 tools/pack_model.py ../docs/model/lite data
```

Check a change against a word list:

```sh
tlm eval words.tsv     # roman<TAB>expected
```

## Byakaran `v0.1` (Neural Nepali Grammar & Spelling)

Download the public Byakaran `v0.1` `.byk4` model and tokenizer from Hugging Face (with SHA256 verification) and run it from `tlm`:

```sh
./scripts/fetch-byakaran.sh --with-tokenizer
tlm byakaran \
  --model data/byakaran_v0.1_q4_b128_embq8.byk4 \
  --tokenizer data/byakaran_v0.1_tokenizer.json \
  --preset balanced \
  "यो फुल धेरै राम्रो छ ।"
```

Available presets: `balanced` (default), `high_prec_90`, `strict_95`, `ultra_safe_97`, `max_safe_98`. Pass `--json` for structured output (including word-level diff verification) or `--bench` for latency statistics.
