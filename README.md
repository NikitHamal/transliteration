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
  - Formal: तिमी/तँ and ऊ/उनी become तपाईं/उहाँ, with the verbs to match (तिमी कहाँ जान्छौ? → तपाईं कहाँ जानुहुन्छ?).
  - Summary: keeps the sentences that carry the main words.

  The same tools are in the desktop app, the extension (right-click menu) and the npm package, and give the same output everywhere.

## How it works

Each word goes through a small pipeline: a lexicon lookup, phonetic skeletons for unseen words, and a tiny int8 seq2seq model that re-scores the candidates with sentence context. The default web model is **v8 Compact** (6.6 MB), with **v8 Pro** (12.6 MB ensemble) and **v7 Tiny** (3.2 MB) selectable in Settings. It runs in a Web Worker through ONNX Runtime Web with automatic timeout recovery, so typing never blocks the page.

Models are not stored in git. They live in versioned [model releases](https://github.com/NikitHamal/transliteration/releases) pinned by `scripts/models-manifest.json`, and the deploy workflows fetch and verify them automatically when the site and native clients are built. The browser downloads each file once and keeps it in Cache Storage.

## Desktop

`desktop/` holds native apps for Linux, macOS and Windows written in Rust. They type Devanagari in any app using a 5-word rolling context window (`suggest_with_context`), share the same engine and models as the site, and need no runtime. See [desktop/README.md](desktop/README.md).

## Android keyboard

`android/keyboard/` is an offline Nepali (Devanagari) keyboard for Android (API 26+) built with Kotlin and Jetpack Compose. It runs TinyLM on a pure-Kotlin int8 transformer core (~8 MB universal APK), declares no permissions (no internet, storage, or telemetry), and supports Romanized Nepali, Devanagari direct, and English QWERTY layouts. See [android/keyboard/README.md](android/keyboard/README.md).

## Browser extension

`extension/` is a Manifest V3 extension for Chrome, Edge and Brave. It converts as you type in any text field — including the rich editors on X, Facebook and WhatsApp Web — with instant startup and per-channel request coalescing. See [extension/README.md](extension/README.md).

## npm package

`packages/tlm-nepali` runs the same engine in Node, browsers and workers. See [packages/tlm-nepali/README.md](packages/tlm-nepali/README.md).

## Downloads

Every tagged release on the [Releases page](https://github.com/NikitHamal/transliteration/releases/latest) publishes matching artifacts for all platforms:

- **Web**: Live at https://nikithamal.github.io/transliteration/ (auto-deployed on release)
- **Android keyboard**: `nepali-keyboard-<version>.apk` from the [latest release](https://github.com/NikitHamal/transliteration/releases/latest)
- **Desktop (Linux, macOS, Windows)**: `transliterationlm-desktop-<version>-<target>.{tar.gz,zip}` and `.deb` from the [latest release](https://github.com/NikitHamal/transliteration/releases/latest)
- **Browser extension**: `tlm-keyboard-extension.zip` from the [latest release](https://github.com/NikitHamal/transliteration/releases/latest)
- **npm package**: `tlm-nepali-<version>.tgz` from the [latest release](https://github.com/NikitHamal/transliteration/releases/latest)

Model weights are fetched automatically from the release tags recorded in `scripts/models-manifest.json`.

## Run it locally

```sh
./scripts/fetch-models.sh
python3 -m http.server -d docs 8080
```

Open http://localhost:8080. Any static file server works, the site has no build step.

## Layout

```
docs/            the site (served by GitHub Pages)
  app.js         entry, model loading (v8 Compact default), shell
  tlm.js         transliteration engine
  texttools.js   writing tools (Fix, Formal, Summary); rules in texttools.json
  sw.js          app shell cache
  js/            views, UI primitives, EngineClient timeout recovery, worker
scripts/         model manifest, parity check, fetch and build scripts
desktop/         Rust engine, command line tool and system-wide typing app
android/keyboard/ offline Kotlin/Jetpack Compose Android IME
extension/       browser extension
packages/        npm package
```

## Licence

MIT. See [LICENSE](LICENSE).
