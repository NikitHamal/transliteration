// tlm-nepali — Romanized Nepali -> Devanagari, fully on-device (ONNX int8 + lexicon).
// Works in Node >= 18, browsers, extension pages, web workers.
//
//   import { createTransliterator } from 'tlm-nepali';
//   const t = await createTransliterator();
//   await t.transliterate('ma ghar jaanchhu');          // -> "म घर जान्छु"
//   await t.candidates('namaste', { n: 5 });            // -> ["नमस्ते", ...]
//
// profile:
//   'pro' (default) - v6 Pro seq2seq + context scorer + lexicon  (best accuracy, ~16 MB)
//   'lite' - v6 Pro seq2seq + lexicon only                        (smallest/fastest, ~12 MB)
//   'full' - base + 2 ensemble members + context scorer + subword LM  (best accuracy, ~21 MB)
//   'balanced' - base + context scorer + subword LM (no ensemble)      (~14 MB)
//   'legacy' - the previous base seq2seq + lexicon                     (~7 MB)
// Bring your own runtime with { ort }, your own file loader with { loader }.
//
// Writing tools for Devanagari text (no neural model needed, only the lexicon):
//   const tools = await createTextTools();               // or createTextTools({ transliterator: t }) to share its lexicon
//   tools.fix('नेपाल को राजधानी काठमाडौं हो |');      // -> "नेपालको राजधानी काठमाडौं हो।"
//   tools.formal('तिमी कहाँ जान्छौ?');                   // -> "तपाईं कहाँ जानुहुन्छ?"
//   tools.summary(longParagraph);                       // -> the sentences that carry the main words
import { Transliterator, UniTLM, UnigramTokenizer, SubwordCtxScorer, BlendedSubwordCtxScorer } from './tlm.js';
import { TextTools } from './texttools.js';

export { Transliterator, UniTLM, UnigramTokenizer, SubwordCtxScorer, BlendedSubwordCtxScorer, TextTools };

const isNode = typeof process !== 'undefined' && !!process.versions?.node && typeof window === 'undefined' && typeof importScripts === 'undefined';

const LITE_FILES = ['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json', 'lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv'];

const PRO_FILES = ['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json'];

export const PROFILES = {
  pro: { useCtx: true, strip: false, sub: 'v6_pro' },
  lite: { useCtx: false, strip: true, sub: 'v6_pro' },
  full: { useCtx: true, strip: false },
  balanced: { useCtx: true, strip: 'ensemble' },   // base model + context scorer + subword LM, no ensemble members
  legacy: { useCtx: false, strip: true },
};

const DEFAULT_SUBWORD_CTX_FILES = [
  'subword_ctx/subword_ctx_v1.int8.onnx',
  'subword_ctx/subword_ctx_v2.int8.onnx',
  'subword_ctx/sp_ne_8k.tsv',
];

function subwordCtxFiles(cfg) {
  if (!cfg) return DEFAULT_SUBWORD_CTX_FILES.slice();
  if (!cfg.subword_ctx) return [];
  const out = [];
  if (Array.isArray(cfg.subword_ctx)) {
    for (const entry of cfg.subword_ctx) {
      const m = typeof entry === 'string' ? entry : (Array.isArray(entry) ? entry[0] : (entry && (entry.model || entry.path)));
      if (m) out.push(m);
    }
  } else if (typeof cfg.subword_ctx === 'string') {
    out.push(cfg.subword_ctx);
  } else {
    out.push('subword_ctx/subword_ctx.int8.onnx');
  }
  out.push(cfg.subword_ctx_vocab || 'subword_ctx/sp_ne_8k.tsv');
  return out;
}

/** Files a profile needs (for pre-caching / service-worker precache lists). */
export function profileFiles(profile = 'pro', cfg = null) {
  const sub = PROFILES[profile]?.sub;
  if (sub) {
    const f = LITE_FILES.map((n) => (PRO_FILES.includes(n) ? `${sub}/${n}` : n));
    if (!PROFILES[profile].useCtx) return f;
    const extra = ['ctx.int8.onnx', 'ctx_vocab.txt'];
    if (cfg) {
      if (cfg.lm_file) extra.push(cfg.lm_file);
      extra.push(...subwordCtxFiles(cfg));
    } else {
      extra.push('subword_lm.tsv', ...DEFAULT_SUBWORD_CTX_FILES);
    }
    return f.concat(extra);
  }
  if (profile === 'legacy') return LITE_FILES.slice();
  const f = LITE_FILES.concat(['ctx.int8.onnx', 'ctx_vocab.txt', 'subword_lm.tsv']);
  if (profile === 'balanced') return f;
  for (const m of (cfg && cfg.ensemble) || ['m2', 'a4kd']) for (const n of ['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json']) f.push(`${m}/${n}`);
  return f;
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
    return async (n) => { const b = await fs.readFile(path.join(dir, n)); return n.endsWith('.onnx') ? new Uint8Array(b) : b.toString('utf8'); };
  }
  const root = base.endsWith('/') ? base : base + '/';
  return async (n) => { const r = await fetch(root + n); if (!r.ok) throw new Error(`tlm-nepali: cannot load ${n} (${r.status})`); return n.endsWith('.onnx') ? new Uint8Array(await r.arrayBuffer()) : r.text(); };
}

export async function createTransliterator({ profile = 'pro', ort, base, loader, sessionOptions, onProgress, instant = false, lazyCtx = false, onNeuralReady = null, onCtxReady = null } = {}) {
  const P = PROFILES[profile];
  if (!P) throw new Error(`tlm-nepali: unknown profile "${profile}" (use ${Object.keys(PROFILES).join(' | ')})`);
  ort = ort || (await defaultOrt());
  base = base || new URL('../model/', import.meta.url).href;
  const rawBase = loader || (await defaultLoader(base));
  const raw = P.sub ? (n) => rawBase(PRO_FILES.includes(n) ? `${P.sub}/${n}` : n) : rawBase;
  let done = 0; const total = profileFiles(profile).length;
  const L = async (n) => {
    if (P.strip && n === 'config.json') {   // lite: single seq2seq member, no ctx scorer, no subword LM; balanced: drop ensemble only
      const c = JSON.parse(await toText(await raw(n))); delete c.ensemble;
      if (P.strip === true) { delete c.lm_file; c.ctx = false; delete c.rerank; delete c.subword_ctx; delete c.subword_ctx_vocab; }
      return JSON.stringify(c);
    }
    const r = await raw(n); if (onProgress) onProgress(++done, total, n); return r;
  };
  const so = sessionOptions || { executionProviders: [isNode && ort.InferenceSession && !ort.env?.wasm?.wasmPaths ? 'cpu' : 'wasm'], graphOptimizationLevel: 'all' };
  const opts = { ort, base, loader: L, sessionOptions: so, useCtx: P.useCtx, lazyCtx, onNeuralReady, onCtxReady };
  const t = instant ? await Transliterator.createInstant(opts) : await Transliterator.create(opts);
  t.profile = profile;
  return t;
}

/** Fix, Formal and Summary for Devanagari text. Reads texttools.json and lex_ne.tsv (or reuses a transliterator's lexicon). */
export async function createTextTools({ base, loader, transliterator } = {}) {
  base = base || new URL('../model/', import.meta.url).href;
  const L = loader || (await defaultLoader(base));
  const rules = JSON.parse(await toText(await L('texttools.json')));
  let freq = transliterator && transliterator.lex && transliterator.lex.ne && transliterator.lex.ne.freq;
  if (!freq) {
    freq = new Map();
    for (const l of (await toText(await L('lex_ne.tsv'))).split('\n')) { const p = l.split('\t'); if (p.length >= 2) freq.set(p[0], parseInt(p[1], 10)); }
  }
  return new TextTools(rules, freq);
}

async function toText(x) { return typeof x === 'string' ? x : new TextDecoder().decode(x); }
