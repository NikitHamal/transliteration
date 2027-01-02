// tlm-nepali — Romanized Nepali -> Devanagari, fully on-device (GGUF WASM SIMD128 / ONNX int8 + lexicon).
// Works in Node >= 18, browsers, extension pages, web workers.
//
//   import { createTransliterator } from 'tlm-nepali';
//   const t = await createTransliterator();
//   await t.transliterate('ma ghar jaanchhu');          // -> "म घर जान्छु"
//   await t.candidates('namaste', { n: 5 });            // -> ["नमस्ते", ...]
//
// profile:
//   'standard' / 'pro' (default) - Standard seq2seq + context scorer + freq table + lexicon  (best accuracy, ~17 MB)
//   'lite' - Lite seq2seq + freq table + lexicon only                                         (smallest/fastest, ~10 MB)
// Bring your own runtime with { ort } or { gguf }, your own file loader with { loader }.
//
// Writing tools for Devanagari text (no neural model needed, only the lexicon):
//   const tools = await createTextTools();               // or createTextTools({ transliterator: t }) to share its lexicon
//   tools.fix('नेपाल को राजधानी काठमाडौं हो |');      // -> "नेपालको राजधानी काठमाडौं हो।"
import {
  Transliterator,
  UniTLM,
  rerankCandidates,
  serializeCtx1,
  Ctx1Table,
  NextWordPredictor,
  isValidNextWord,
  DEFAULT_QWERTY_KEYS,
  QwertyLayout,
  DEFAULT_LAYOUT,
  spatialKeyHypotheses,
  devaToRoman,
  resamplePolyline,
  normalizeShape,
  detectCorners,
  elasticKeyAlign,
  GlideIndex,
} from './tlm.js';
import { TextTools, createTextToolsFrom } from './texttools.js';

export {
  Transliterator,
  UniTLM,
  TextTools,
  rerankCandidates,
  serializeCtx1,
  Ctx1Table,
  NextWordPredictor,
  isValidNextWord,
  DEFAULT_QWERTY_KEYS,
  QwertyLayout,
  DEFAULT_LAYOUT,
  spatialKeyHypotheses,
  devaToRoman,
  resamplePolyline,
  normalizeShape,
  detectCorners,
  elasticKeyAlign,
  GlideIndex,
};

/** Public Hugging Face asset descriptors for opt-in Byakaran v0.1 neural grammar correction (fetched on demand). */
export const BYAKARAN_ASSETS = Object.freeze({
  version: 'v0.1',
  baseUrl: 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/',
  modelFile: 'byakaran_v0.1_q4_b128_embq8.byk4',
  tokenizerFile: 'tokenizer.json',
  manifestFile: 'manifest.json',
  modelSha256: '491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c',
  tokenizerSha256: 'c07180056992c20d81be7fcc8485a347dced4497bd808d83211e1389a5f94703',
  sizeBytes: 44315456,
  presets: Object.freeze(['balanced', 'max_recall', 'high_prec_95', 'ultra_safe_97']),
});

const isNode = typeof process !== 'undefined' && !!process.versions?.node && typeof window === 'undefined' && typeof importScripts === 'undefined';

const LITE_FILES = ['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json', 'lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv'];
const LITE_FILES_GGUF = ['model.q8_0.gguf', 'vocab.json', 'config.json', 'lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv'];

const PRO_FILES = ['encoder.int8.onnx', 'decoder.int8.onnx', 'model.q8_0.gguf', 'vocab.json', 'config.json'];

export const PROFILES = {
  standard: { useCtx: true, strip: false, sub: 'standard' },
  pro: { useCtx: true, strip: false, sub: 'standard' },
  lite: { useCtx: false, strip: true, sub: 'lite' },
};

/** Files a profile needs (for pre-caching / service-worker precache lists). */
export function profileFiles(profile = 'standard', _cfg = null, { backend = 'auto' } = {}) {
  const useGguf = backend !== 'onnx';
  const baseLite = useGguf ? LITE_FILES_GGUF : LITE_FILES;
  const ctxModel = useGguf ? 'ctx.q8_0.gguf' : 'ctx.int8.onnx';
  const P = PROFILES[profile] || PROFILES.standard;
  const f = baseLite.map((n) => (PRO_FILES.includes(n) ? `${P.sub}/${n}` : n));
  f.push('freq_ne.bin');
  return P.useCtx ? f.concat([ctxModel, 'ctx_vocab.txt']) : f;
}

async function defaultOrt() {
  if (isNode) { try { return await import('onnxruntime-node'); } catch { /* fall through to wasm */ } }
  const mod = await import('onnxruntime-web');
  return mod.default && mod.default.InferenceSession ? mod.default : mod;
}

async function defaultLoader(base) {
  if (isNode) {
    const fs = await import('node:fs/promises');
    const path = await import('node:path');
    const { fileURLToPath } = await import('node:url');
    const dir = base.startsWith('file:') ? fileURLToPath(base) : base;
    return async (n) => { const b = await fs.readFile(path.join(dir, n)); return /\.(onnx|bin|gguf)$/.test(n) ? new Uint8Array(b) : b.toString('utf8'); };
  }
  const root = base.endsWith('/') ? base : base + '/';
  return async (n) => { const r = await fetch(root + n); if (!r.ok) throw new Error(`tlm-nepali: cannot load ${n} (${r.status})`); return /\.(onnx|bin|gguf)$/.test(n) ? new Uint8Array(await r.arrayBuffer()) : r.text(); };
}

export async function createTransliterator({ profile = 'pro', ort, gguf, backend = 'auto', wasmOpts, base, loader, sessionOptions, onProgress, chatKeep = true } = {}) {
  const P = PROFILES[profile];
  if (!P) throw new Error(`tlm-nepali: unknown profile "${profile}" (use ${Object.keys(PROFILES).join(' | ')})`);
  const wantOnnxOnly = backend === 'onnx' || (backend === 'auto' && Boolean(ort) && !gguf);
  const ortArg = wantOnnxOnly ? (ort || (await defaultOrt())) : (ort || (() => defaultOrt()));
  const ggufArg = wantOnnxOnly ? null : (gguf || (() => import('./gguf-session.js')));
  base = base || new URL('../model/', import.meta.url).href;
  const rawBase = loader || (await defaultLoader(base));
  const raw = P.sub ? (n) => rawBase(PRO_FILES.includes(n) ? `${P.sub}/${n}` : n) : rawBase;
  let done = 0; const total = profileFiles(profile, null, { backend: wantOnnxOnly ? 'onnx' : backend }).length;
  const L = async (n) => {
    if (P.strip && n === 'config.json') {   // lite: single seq2seq member, no ctx scorer, no subword LM; balanced: drop ensemble only
      const c = JSON.parse(await toText(await raw(n))); delete c.ensemble;
      if (P.strip === true) { delete c.lm_file; c.ctx = false; delete c.rerank; }
      return JSON.stringify(c);
    }
    const r = await raw(n); if (onProgress) onProgress(++done, total, n); return r;
  };
  const resolvedOrtForOpts = typeof ortArg === 'function' ? null : ortArg;
  const so = sessionOptions || { executionProviders: [isNode && resolvedOrtForOpts?.InferenceSession && !resolvedOrtForOpts.env?.wasm?.wasmPaths ? 'cpu' : 'wasm'], graphOptimizationLevel: 'all' };
  const t = await Transliterator.create({ ort: ortArg, gguf: ggufArg, backend, wasmOpts, base, loader: L, sessionOptions: so, useCtx: P.useCtx, chatKeep });
  t.profile = profile;
  return t;
}

/** Fix, Formal and Summary for Devanagari text. Reads texttools.json and lex_ne.tsv (or reuses a transliterator's lexicon). */
export async function createTextTools({ base, loader, transliterator } = {}) {
  base = base || new URL('../model/', import.meta.url).href;
  const L = loader || (await defaultLoader(base));
  const rules = JSON.parse(await toText(await L('texttools.json')));
  return createTextToolsFrom({ rules, transliterator, loadLexicon: async () => toText(await L('lex_ne.tsv')) });
}

async function toText(x) { return typeof x === 'string' ? x : new TextDecoder().decode(x); }
