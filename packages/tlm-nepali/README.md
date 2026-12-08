# tlm-nepali

On-device Romanized Nepali to Devanagari. The v6 Pro int8 ONNX model and a 147k word lexicon. No server, no network at inference.

```js
import { createTransliterator } from 'tlm-nepali';   // Node 18+ (onnxruntime-node) or browsers and workers (onnxruntime-web)
const t = await createTransliterator();               // profile 'pro'
await t.transliterate('ma ghar jaanchhu');            // "म घर जान्छु"
await t.candidates('namaste', { n: 5 });              // ["नमस्ते", ...]
```

| profile | what | download |
|---|---|---|
| `pro` (default) | seq2seq, lexicon and the context scorer for sentences | about 16 MB |
| `lite` | seq2seq and lexicon, words are ranked one by one | about 12 MB |
| `legacy` | the previous, smaller base model | about 7 MB |

On 4,075 held-out human words `pro` gets 68.8% top-1 and 87.2% top-5.

Options: `{ profile, ort, base, loader, sessionOptions, onProgress }`. Bring your own runtime, model URL or directory, or a file loader (for example Cache Storage or IndexedDB).

Build from the repo: `node scripts/build_package.mjs` copies `docs/tlm.js` and `docs/model` into this package.

Rust projects can use the `tlm-core` crate from `desktop/`, which has no runtime dependencies.
