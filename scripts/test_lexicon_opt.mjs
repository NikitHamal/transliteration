import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  dkey,
  hdkey,
  Lexicon,
  IndexedLexicon,
  buildLexSnapshot,
  loadOrBuildLexicon,
  Transliterator,
} from '../docs/tlm.js';
import { TextTools, createTextToolsFrom, fixkey } from '../docs/texttools.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const ttRules = JSON.parse(fs.readFileSync(path.join(ROOT, 'docs/texttools.json'), 'utf8'));

// Locate real lex_ne.tsv / lex_hi.tsv if present locally (docs/model or sibling transliterationlm repo)
const LEX_NE_CANDIDATES = [
  path.join(ROOT, 'docs/model/lex_ne.tsv'),
  path.resolve(ROOT, '../transliterationlm/docs/model/lex_ne.tsv'),
];
const LEX_HI_CANDIDATES = [
  path.join(ROOT, 'docs/model/lex_hi.tsv'),
  path.resolve(ROOT, '../transliterationlm/docs/model/lex_hi.tsv'),
];
const REAL_LEX_NE_PATH = LEX_NE_CANDIDATES.find((p) => fs.existsSync(p)) || null;
const REAL_LEX_HI_PATH = LEX_HI_CANDIDATES.find((p) => fs.existsSync(p)) || null;

// Reference (previous multi-pass) implementations for bit-exact verification
const REF_DC = { 'क': 'k', 'ख': 'K', 'ग': 'g', 'घ': 'G', 'ङ': 'n', 'च': 'C', 'छ': 'C', 'ज': 'j', 'झ': 'Z', 'ञ': 'n', 'ट': 't', 'ठ': 'T', 'ड': 'd', 'ढ': 'D', 'ण': 'n', 'त': 't', 'थ': 'T', 'द': 'd', 'ध': 'D', 'न': 'n', 'प': 'p', 'फ': 'P', 'ब': 'b', 'भ': 'B', 'म': 'm', 'य': 'y', 'र': 'r', 'ल': 'l', 'व': 'b', 'श': 's', 'ष': 's', 'स': 's', 'ह': 'h', 'ळ': 'l' };
const REF_DV = { 'अ': 'a', 'आ': 'a', 'इ': 'i', 'ई': 'i', 'उ': 'u', 'ऊ': 'u', 'ऋ': 'ri', 'ए': 'e', 'ऐ': 'ai', 'ओ': 'o', 'औ': 'au', 'ा': 'a', 'ि': 'i', 'ी': 'i', 'ु': 'u', 'ू': 'u', 'ृ': 'ri', 'े': 'e', 'ै': 'ai', 'ो': 'o', 'ौ': 'au', 'ॉ': 'o' };
const REF_LAB = new Set('पफबभम');
const REF_NUK = [['क़', 'क'], ['ख़', 'ख'], ['ग़', 'ग'], ['ज़', 'ज'], ['ड़', 'ड'], ['ढ़', 'ढ'], ['फ़', 'फ']];
const refFinish = (s) => (s.slice(0, 1) + s.slice(1).replaceAll('a', '')).replace(/(.)\1+/g, '$1');
const refNokey = (k) => k.replaceAll('n', '');

function refDkey(w) {
  w = w.normalize('NFC').replaceAll('क्ष', 'C').replaceAll('ज्ञ', 'J');
  for (const [a, b] of REF_NUK) w = w.replaceAll(a, b);
  const cs = Array.from(w); let out = '';
  for (let i = 0; i < cs.length; i++) {
    const ch = cs[i];
    if (REF_DC[ch]) out += REF_DC[ch]; else if (REF_DV[ch]) out += REF_DV[ch];
    else if (ch === 'ं' || ch === 'ँ') out += REF_LAB.has(cs[i + 1] || '') ? 'm' : 'n';
    else if (ch === 'ः') out += 'h'; else if (ch === 'C' || ch === 'J') out += ch;
  }
  return refFinish(out);
}

function refHdkey(w) {
  w = w.normalize('NFC');
  w = w.replaceAll('ी', 'ि').replaceAll('ू', 'ु').replaceAll('ई', 'इ').replaceAll('ऊ', 'उ').replaceAll('ँ', 'ं').replaceAll('श', 'स').replaceAll('ष', 'स');
  return w.replace(/[ङञणन]्/g, 'ं');
}

function buildRefLexicon(text) {
  const freq = new Map(), full = new Map(), nn = new Map(), snap = new Map();
  const rows = [];
  for (const l of text.split('\n')) {
    const p = l.split('\t');
    if (p.length < 2) continue;
    const c = parseInt(p[1], 10);
    freq.set(p[0], c);
    rows.push([p[0], c]);
  }
  rows.sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  const push = (m, k, w) => { const a = m.get(k); if (a) a.push(w); else m.set(k, [w]); };
  for (const [w] of rows) {
    const k = refDkey(w);
    push(full, k, w);
    push(nn, refNokey(k), w);
    const h = refHdkey(w);
    if (!snap.has(h)) snap.set(h, w);
  }
  return { freq, full, nn, snap };
}

function createMockCacheStorage({ putError = null } = {}) {
  const stores = new Map();
  const deletedUrls = [];
  const putCalls = [];
  return {
    stores,
    deletedUrls,
    putCalls,
    async open(name) {
      if (!stores.has(name)) stores.set(name, new Map());
      const map = stores.get(name);
      return {
        async match(k) {
          const entry = map.get(k);
          if (!entry) return undefined;
          return new Response(entry.slice(), { headers: { 'Content-Type': 'application/octet-stream' } });
        },
        async put(k, resp) {
          putCalls.push({ name, key: k });
          if (putError) throw putError;
          map.set(k, new Uint8Array(await resp.arrayBuffer()));
        },
        async delete(k) {
          deletedUrls.push({ name, key: k });
          return map.delete(k);
        },
      };
    },
  };
}

const SAMPLE_NE_TSV = [
  'नेपाल\t10000',
  'नमस्ते\t8000',
  'घर\t5000',
  'पानी\t500',
  'राजनीतिक\t500',
  'अमर\t50',
  'पानि\t35',
  'राजनितिक\t30',
  'कमल\t29',
  'दुर्लभ\t5',
  'सम्बन्ध\t200',
  'संबन्ध\t150',
  'क्षत्रिय\t120',
  'ज्ञान\t90',
  'क़लम\t40',
].join('\n') + '\n';

const SAMPLE_HI_TSV = 'नमस्ते\t9000\nभारत\t7000\nख़ुदा\t50\n';

test('single-pass dkey and hdkey match reference on edge cases and full lex_ne.tsv corpus', () => {
  const edgeCases = [
    '', ' ', 'abc', 'CJ', 'CCJJ', 'a',
    'क्ष', 'ज्ञ', 'क्षत्रिय', 'ज्ञान', 'ंक्ष', 'ंज्ञ',
    'क\u093C', '\u0958', 'ख\u093C', '\u0959', 'ग\u093C', '\u095A', 'ज\u093C', '\u095B',
    'ड\u093C', '\u095C', 'ढ\u093C', '\u095D', 'फ\u093C', '\u095E', 'य\u093C', '\u095F',
    'न\u093C', '\u0929', 'र\u093C', '\u0931', 'ळ\u093C', '\u0934',
    'क\u093C्\u0937', '\u0958्\u0937', 'ं\u095E', 'ंफ\u093C', 'ँप', 'ंक', 'ं', 'ँ', 'ः',
    'ऐ', 'औ', 'ऋ', 'कै', 'कौ', 'कृ', 'अऋ', 'रृ', 'ऐऐ', 'काका', 'अआा',
    'e\u0301', 'क\u0951\u094D', 'क\u0952\u094D', 'ङ्त', 'ञ्क', 'ण्ट', 'न्त', 'शीर्षक', 'ऊँचाई', '😀क',
  ];

  for (const w of edgeCases) {
    assert.equal(dkey(w), refDkey(w), `dkey mismatch on edge case ${JSON.stringify(w)}`);
    assert.equal(hdkey(w), refHdkey(w), `hdkey mismatch on edge case ${JSON.stringify(w)}`);
  }

  if (REAL_LEX_NE_PATH) {
    const rawNe = fs.readFileSync(REAL_LEX_NE_PATH, 'utf8');
    let count = 0;
    for (const ln of rawNe.split('\n')) {
      const tab = ln.indexOf('\t');
      if (tab > 0) {
        const w = ln.slice(0, tab);
        assert.equal(dkey(w), refDkey(w), `dkey mismatch on lex_ne word ${w}`);
        assert.equal(hdkey(w), refHdkey(w), `hdkey mismatch on lex_ne word ${w}`);
        count++;
      }
    }
    assert.equal(count, 147022, 'expected full 147,022-word lex_ne.tsv verification');
  }
});

test('Lexicon preserves nokey(k) parity, snapMin=30 filtering, sorted fast path, unsorted fallback, and index:false', () => {
  // Unsorted input
  const lexUnsorted = new Lexicon(SAMPLE_NE_TSV, { snapMin: 30 });
  const ref = buildRefLexicon(SAMPLE_NE_TSV);

  assert.equal(lexUnsorted.freq.size, ref.freq.size);
  for (const [k, v] of ref.freq) assert.equal(lexUnsorted.freq.get(k), v);
  for (const [k, v] of ref.full) assert.deepEqual(lexUnsorted.full.get(k), v);
  for (const [k, v] of ref.nn) assert.deepEqual(lexUnsorted.nn.get(k), v);

  // Verify snapMin=30 pruning
  assert.equal(lexUnsorted.snap.get(hdkey('पानि')), 'पानी');
  assert.equal(lexUnsorted.snap.get(hdkey('राजनितिक')), 'राजनीतिक');
  assert.equal(lexUnsorted.snap.has(hdkey('कमल')), false, 'freq=29 must be omitted from snap');
  assert.equal(lexUnsorted.snap.has(hdkey('दुर्लभ')), false, 'freq=5 must be omitted from snap');

  // Verify nokey(k) strips all 'n' (including from न), matching lexCands lookup
  assert.ok(lexUnsorted.nn.has(refNokey(dkey('नेपाल'))), 'nn must be keyed by nokey(dkey(w))');
  assert.ok(lexUnsorted.nn.get(refNokey(dkey('नेपाल'))).includes('नेपाल'));

  // Sorted fast path
  const sortedTsv = [
    'नेपाल\t10000',
    'अमर\t50',
    'पानि\t35',
    'कमल\t29',
  ].join('\n') + '\n';
  const lexSorted = new Lexicon(sortedTsv, { snapMin: 30 });
  assert.equal(lexSorted.freq[Symbol.for('tlm.sorted')], true);
  assert.equal(lexUnsorted.freq[Symbol.for('tlm.sorted')], undefined);

  // Unindexed mode ({ index: false }) for Hindi
  const lexHi = new Lexicon(SAMPLE_HI_TSV, { index: false });
  assert.equal(lexHi.freq.size, 3);
  assert.equal(lexHi.freq.get('नमस्ते'), 9000);
  assert.equal(lexHi.full.size, 0);
  assert.equal(lexHi.nn.size, 0);
  assert.equal(lexHi.snap.size, 0);
});

test('IndexedLexicon matches Lexicon across freq, full, nn, snap, and supports TextTools iteration', async () => {
  const raw = REAL_LEX_NE_PATH ? fs.readFileSync(REAL_LEX_NE_PATH, 'utf8') : SAMPLE_NE_TSV;
  const eager = new Lexicon(raw, { snapMin: 30 });
  const snapshot = buildLexSnapshot(eager, { snapMin: 30 });
  const idx = new IndexedLexicon(snapshot, { expectedSnapMin: 30 });

  const allWords = [...eager.freq.keys()];
  const step = Math.max(1, Math.floor(allWords.length / 500));
  for (let i = 0; i < allWords.length; i += step) {
    const w = allWords[i];
    assert.equal(idx.freq.get(w), eager.freq.get(w), `freq mismatch for ${w}`);
    assert.equal(idx.freq.has(w), true);
    const dk = dkey(w);
    assert.deepEqual(idx.full.get(dk), eager.full.get(dk), `full mismatch for ${w}`);
    const nk = refNokey(dk);
    assert.deepEqual(idx.nn.get(nk), eager.nn.get(nk), `nn mismatch for ${w}`);
    const hk = hdkey(w);
    assert.equal(idx.snap.get(hk), eager.snap.get(hk), `snap mismatch for ${w}`);
  }
  assert.equal(idx.freq.has('अज्ञातशब्द_xyz'), false);
  assert.equal(idx.freq.get('अज्ञातशब्द_xyz'), undefined);

  // TextTools compatibility via createTextToolsFrom with IndexedLexicon
  const toolsFromIdx = await createTextToolsFrom({
    rules: ttRules,
    transliterator: { lex: { ne: idx } },
    loadLexicon: () => { throw new Error('must not reload lex_ne.tsv when transliterator.lex.ne.freq is present'); },
  });
  const toolsFromEager = new TextTools(ttRules, eager.freq);
  assert.equal(toolsFromIdx.best.size, toolsFromEager.best.size);
  assert.equal(toolsFromIdx.fix('राजनितिक पानि'), toolsFromEager.fix('राजनितिक पानि'));
});

test('loadOrBuildLexicon caches TLX1 asynchronously, loads warm IndexedLexicon, evicts corrupt entries, and survives missing caches or quota errors', async () => {
  const storage = createMockCacheStorage();
  const cacheKey = 'https://tlm.local/lex-idx/v1/models-v1.2/30/123';
  const cacheName = 'tlm-lex-index-models-v1.2';

  // 1. Cold build returns Lexicon immediately and persists TLX1 in background
  const cold = await loadOrBuildLexicon(SAMPLE_NE_TSV, { snapMin: 30, cacheKey, cacheName, cacheStorage: storage });
  assert.ok(cold instanceof Lexicon);
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(storage.putCalls.length, 1);
  assert.equal(storage.putCalls[0].name, cacheName);
  assert.equal(storage.putCalls[0].key, cacheKey);

  // 2. Warm reload returns IndexedLexicon from cache
  const warm = await loadOrBuildLexicon(SAMPLE_NE_TSV, { snapMin: 30, cacheKey, cacheName, cacheStorage: storage });
  assert.ok(warm instanceof IndexedLexicon);
  assert.equal(warm.freq.get('नेपाल'), 10000);
  assert.deepEqual(warm.full.get(dkey('नेपाल')), cold.full.get(dkey('नेपाल')));

  // 3. Corrupt magic / truncated payload / snapMin mismatch trigger eviction and fallback
  const badBytesList = [
    new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
    storage.stores.get(cacheName).get(cacheKey).subarray(0, 64),
  ];
  for (const badBytes of badBytesList) {
    storage.stores.get(cacheName).set(cacheKey, badBytes);
    const delBefore = storage.deletedUrls.length;
    const recovered = await loadOrBuildLexicon(SAMPLE_NE_TSV, { snapMin: 30, cacheKey, cacheName, cacheStorage: storage });
    assert.ok(recovered instanceof Lexicon, 'corrupt snapshot must fall back to Lexicon');
    assert.equal(recovered.freq.get('नेपाल'), 10000);
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(storage.deletedUrls.length, delBefore + 1, 'corrupt snapshot must be evicted');
  }

  // 4. QuotaExceededError on put and null cacheStorage both fall back cleanly
  const quotaStorage = createMockCacheStorage({ putError: new Error('QuotaExceededError') });
  const qLex = await loadOrBuildLexicon(SAMPLE_NE_TSV, { snapMin: 30, cacheKey, cacheName, cacheStorage: quotaStorage });
  assert.ok(qLex instanceof Lexicon);
  await new Promise((r) => setTimeout(r, 10));

  const noCacheLex = await loadOrBuildLexicon(SAMPLE_NE_TSV, { snapMin: 30, cacheKey, cacheName, cacheStorage: null });
  assert.ok(noCacheLex instanceof Lexicon);
});

test('Transliterator.create skips lex_hi.tsv on startup and lazily loads unindexed Hindi lexicon once on first Hindi call', async () => {
  const fetched = [];
  const cfg = JSON.stringify({
    max_src: 32,
    d: 64,
    ctx: false,
    hybrid: { snap_min: 30 },
  });
  const vocab = JSON.stringify({
    src: ['<pad>', '<ne>', '<hi>', 'n', 'a', 'm', 's', 't', 'e'],
    tgt: ['<pad>', '<bos>', '<eos>', 'न', 'म', 'स', '्', 'त', 'े'],
  });

  const dummyOrt = {
    Tensor: class { constructor(t, d, dims) { this.type = t; this.data = d; this.dims = dims; } },
    InferenceSession: {
      create: async () => ({ inputNames: [], outputNames: [] }),
    },
  };

  const loader = async (name) => {
    fetched.push(name);
    if (name === 'config.json') return cfg;
    if (name === 'vocab.json') return vocab;
    if (name === 'lex_ne.tsv') return SAMPLE_NE_TSV;
    if (name === 'lex_hi.tsv') return SAMPLE_HI_TSV;
    if (name === 'direct_ne.tsv') return 'nepal\tनेपाल\n';
    return new Uint8Array(8);
  };

  const T = await Transliterator.create({
    ort: dummyOrt,
    backend: 'onnx',
    loader,
    useCtx: false,
    cache: false,
  });

  assert.equal(fetched.includes('lex_hi.tsv'), false, 'Transliterator.create must not fetch lex_hi.tsv');
  assert.equal(T.lex.hi, null, 'lex.hi must start as null');

  // Stub neural member so rankWord, _fastWord, and _analyzeUnit can run offline
  T.members = [{
    lower: false,
    async encode(word, lang) { return { word, lang }; },
    async score(_e, cands) { return cands.map(() => -0.5); },
    async beam(_e, _K) { return [['नमस्ते', -0.4], ['अज्ञात', -1.2]]; },
  }];

  // First Hindi call via rankWord lazily fetches lex_hi.tsv once
  const r1 = await T.rankWord('namaste', { lang: 'hi', topn: 5 });
  assert.equal(fetched.filter((n) => n === 'lex_hi.tsv').length, 1, 'lex_hi.tsv fetched exactly once');
  assert.ok(T.lex.hi instanceof Lexicon);
  assert.equal(T.lex.hi.full.size, 0, 'lazy Hindi lexicon must be unindexed (full.size === 0)');
  assert.equal(T.lex.hi.nn.size, 0);
  assert.equal(T.lex.hi.snap.size, 0);
  assert.equal(T.lex.hi.freq.get('नमस्ते'), 9000);

  // Compare _prior and analyze() low flag against eagerly indexed Hindi Lexicon
  const eagerHi = new Lexicon(SAMPLE_HI_TSV, { index: true });
  assert.equal(T._prior('नमस्ते', 'beam', 0, 'hi', -0.4), T._b(eagerHi.freq.get('नमस्ते')));
  assert.equal(T._prior('अज्ञात', 'beam', 0, 'hi', -1.2), T.P.oov);

  const segs = await T.analyze('namaste', { lang: 'hi' });
  assert.equal(segs.length, 1);
  assert.equal(segs[0].out, 'नमस्ते');
  assert.equal(segs[0].low, false, 'known Hindi word must have low=false');
  assert.equal(fetched.filter((n) => n === 'lex_hi.tsv').length, 1, 'subsequent Hindi calls must not re-fetch lex_hi.tsv');

  // Also verify _fastWord triggers ensureLexHi on a fresh Transliterator
  const fetched2 = [];
  const T2 = await Transliterator.create({
    ort: dummyOrt,
    backend: 'onnx',
    loader: async (n) => { fetched2.push(n); return loader(n); },
    useCtx: false,
    cache: false,
  });
  T2.members = T.members;
  assert.equal(T2.lex.hi, null);
  const fastOut = await T2._fastWord('namaste', 'hi');
  assert.equal(fastOut, 'नमस्ते');
  assert.equal(fetched2.filter((n) => n === 'lex_hi.tsv').length, 1);
  assert.equal(T2.lex.hi.full.size, 0);
  assert.ok(r1.length >= 1);
});
