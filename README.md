# transliteration

Type Nepali the way you speak it. Write `namaste`, get नमस्ते. Everything runs in your browser, nothing is sent anywhere.

Live site: https://nikithamal.github.io/transliteration/

## What is in the site

- **Write**: a Nepali editor with live suggestions while you type. Space or punctuation commits the best word, numbers pick alternatives.
- **Convert**: paste a whole Romanized paragraph and get Devanagari back, with Byakaran (grammar) fixes. Works in both directions.
- **Check**: run your own test cases and see which words the model gets right.
- A personal dictionary, so the words you correct once stay corrected.
- **Writing tools** for text that is already in Devanagari, on the selection or the whole document (Tools > Write):
  - Fix: spelling (हरु → हरू, राजनितिक → राजनीतिक), postpositions written apart (नेपाल को → नेपालको), `|` → `।` and spacing.
  - **Byakaran `v0.1`** (opt-in neural Nepali grammar & spelling correction): fetched on demand from [Hugging Face (`byakaran-v0.1/`)](https://huggingface.co/NikitHamal/transliteration-lm/tree/main/byakaran-v0.1) and cached locally in the browser, with 5 calibrated presets (`balanced`, `high_prec_90`, `strict_95`, `ultra_safe_97`, `max_safe_98`) and automatic fallback to rule-based Fix when offline or unloaded.

  The same tools are in the desktop app, the extension (right-click menu) and the npm package, and give the same output everywhere.

## How it works

Each word goes through a small pipeline: a lexicon lookup, phonetic skeletons for unseen words, a spelling frequency table (`freq_ne.bin`), and a tiny int8 seq2seq model that re-scores the candidates. Two presets are available: **Standard** (6.5 MB, best accuracy) and **Lite** (3.2 MB, fast & light). Everything runs in a Web Worker through a zero-dependency GGUF WASM SIMD128 runtime (falling back to ONNX Runtime Web if needed), so typing never blocks the page.

Models are not stored in git. They are hosted on [Hugging Face](https://huggingface.co/NikitHamal/transliteration-lm), and the web app downloads each file directly from Hugging Face once and keeps it in Cache Storage.

## Desktop

`desktop/` holds native apps for Linux, macOS and Windows written in Rust. They type Devanagari in any app, use the same engine and model as the site, and need no runtime. See [desktop/README.md](desktop/README.md).

## Browser extension

`extension/` is a Manifest V3 extension for Chrome, Edge and Brave. It converts as you type in any text field, including the rich editors on X, Facebook and WhatsApp Web. See [extension/README.md](extension/README.md).

## npm package

`packages/tlm-nepali` runs the same engine in Node, browsers and workers. See [packages/tlm-nepali/README.md](packages/tlm-nepali/README.md).

## Downloads

Desktop archives, the extension zip and the npm tarball are attached to each [release](https://github.com/NikitHamal/transliteration/releases). Model weights and lexicons live on [Hugging Face (`NikitHamal/transliteration-lm`)](https://huggingface.co/NikitHamal/transliteration-lm).

## Run it locally

```sh
python3 -m http.server -d docs 8080
```

Open http://localhost:8080. Models are fetched directly from Hugging Face and cached in your browser. To download models locally for building the extension or npm package, run `./scripts/fetch-models.sh`.

## Layout

```
docs/            the site (served by GitHub Pages)
  app.js         entry, model loading, shell
  tlm.js         transliteration engine
  texttools.js   writing tools (Fix); rules in texttools.json
  sw.js          app shell cache
  js/            views and UI primitives
  js/worker.js   model worker
scripts/         model fetch and build scripts
desktop/         Rust engine, command line tool and system-wide typing app
extension/       browser extension
packages/        npm package
```

## Licence

MIT. See [LICENSE](LICENSE).
