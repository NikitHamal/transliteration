# transliteration

Type Nepali the way you speak it. Write `namaste`, get नमस्ते. Everything runs in your browser, nothing is sent anywhere.

Live site: https://nikithamal.github.io/transliteration/

## What is in the site

- **Write**: a Nepali editor with live suggestions while you type. Space or punctuation commits the best word, numbers pick alternatives.
- **Convert**: paste a whole Romanized paragraph and get Devanagari back, with Byakaran (grammar) fixes. Works in both directions.
- **Check**: run your own test cases and see which words the model gets right.
- A personal dictionary, so the words you correct once stay corrected.

## How it works

Each word goes through a small pipeline: a lexicon lookup, phonetic skeletons for unseen words, and a tiny int8 seq2seq model that re-scores the candidates. The default model is v6 Pro (6 MB). It runs in a Web Worker through ONNX Runtime Web, so typing never blocks the page.

Models are not stored in git. They live in the [models release](https://github.com/NikitHamal/transliteration/releases/tag/models-v1), and the deploy workflow pulls them in when the site is built. The browser downloads each file once and keeps it in Cache Storage.

## Desktop

`desktop/` holds native apps for Linux, macOS and Windows written in Rust. They type Devanagari in any app, use the same engine and model as the site, and need no runtime. See [desktop/README.md](desktop/README.md). Builds are attached to the releases.

## Run it locally

```sh
./scripts/fetch-models.sh
python3 -m http.server -d docs 8080
```

Open http://localhost:8080. Any static file server works, the site has no build step.

## Layout

```
docs/            the site (served by GitHub Pages)
  app.js         entry, model loading, shell
  tlm.js         transliteration engine
  sw.js          app shell cache
  js/            views and UI primitives
  js/worker.js   model worker
scripts/         model fetch script
desktop/         Rust engine, command line tool and system-wide typing app
```

## Licence

MIT. See [LICENSE](LICENSE).
