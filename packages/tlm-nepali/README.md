# tlm-nepali

On-device Romanized Nepali to Devanagari. Compact int8 GGUF/ONNX seq2seq models, spelling frequency table, and 147k word lexicon. No server, no network at inference.

```js
import { createTransliterator } from 'tlm-nepali';   // Node 18+, browsers and workers (GGUF WASM SIMD128 by default, optional ONNX fallback)
const t = await createTransliterator();               // profile 'standard' (alias 'pro')
await t.transliterate('ma ghar jaanchhu');            // "म घर जान्छु"
await t.candidates('namaste', { n: 5 });              // ["नमस्ते", ...]
```

| profile | what | download |
|---|---|---|
| `standard` (default, alias `pro`) | Standard seq2seq, lexicon, frequency table and context scorer for sentences | about 17 MB |
| `lite` | Lite seq2seq, lexicon and frequency table (fastest & lightest) | about 10 MB |

On held-out evaluation `standard` gets 70.45% top-1 / 89.95% top-5 (87.6% on human Nepali, 6.6% long-sentence WER).

## Writing tools

Fix, formal and summary for Devanagari text. They need only the word list, not the neural model, and run in well under a millisecond per sentence.

```js
import { createTextTools } from 'tlm-nepali';
const tools = await createTextTools();                // or createTextTools({ transliterator: t }) to reuse its word list
tools.fix('नेपाल को राजधानी काठमाडौं हो |');         // "नेपालको राजधानी काठमाडौं हो।"
tools.formal('तिमी कहाँ जान्छौ?');                    // "तपाईं कहाँ जानुहुन्छ?"
tools.summary(paragraph);                             // the sentences that carry the main words
```

`fix` corrects common misspellings (हरु → हरू, लागी → लागि), short and long vowel mix-ups judged by word frequency, split postpositions and honorific verbs, danda and punctuation spacing. `formal` moves casual and plain-polite speech to the तपाईं register. `summary` keeps whole sentences unchanged.

Options: `{ profile, ort, base, loader, sessionOptions, onProgress }`. Bring your own runtime, model URL or directory, or a file loader (for example Cache Storage or IndexedDB).

Build from the repo: `node scripts/build_package.mjs` copies `docs/tlm.js` and `docs/model` into this package.

Rust projects can use the `tlm-core` and `tlm-byakaran` (`v0.1`) crates from `desktop/`, which have no C/C++ or ONNX Runtime dependencies. For on-demand browser/Node fetching of **Byakaran `v0.1`** neural grammar weights from Hugging Face, `tlm-nepali` also exports `BYAKARAN_ASSETS` (without bundling `.byk4` binaries into the npm tarball).
