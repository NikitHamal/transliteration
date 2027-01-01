import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {
  CompactLM,
  buildCompactLMSnapshot,
  loadOrBuildCompactLM,
  Transliterator,
} from '../docs/tlm.js';
import { fetchModelAsset, loadModelProfile } from '../docs/js/model-loader.js';

const SAMPLE_TSV = [
  '#H\t83326492\t15191726\t0.75',
  '#S\tहरूबाटै\t-1338',
  '#S\tहरूबाट\t-974',
  '#S\tहरूलाई\t-751',
  '#S\tहरूको\t-686',
  '#S\tहरूले\t-703',
  '#S\tहरूमा\t-776',
  '#S\tहरूसँग\t-947',
  '#S\tहरूदेखि\t-1282',
  '#S\tहरूका\t-871',
  '#S\tहरूकी\t-1433',
  '#S\tबाटै\t-859',
  '#S\tसँगै\t-747',
  '#S\tलाई\t-419',
  '#S\tबाट\t-514',
  '#S\tदेखि\t-640',
  '#S\tमाथि\t-754',
  '#S\tभित्र\t-760',
  '#S\tसँग\t-621',
  '#S\tहरू\t-586',
  '#S\tमा\t-294',
  '#S\tले\t-326',
  '#S\tको\t-243',
  '#S\tका\t-328',
  '#S\tकी\t-569',
  '#S\tमै\t-676',
  '#S\tनै\t-599',
  '#U',
  'यो\t384487\t28824\t22285',
  'हो\t482059\t11555\t20890',
  'नेपाल\t261238\t10968\t16288',
  'मा\t100000\t5000\t4000',
  'राम्रो\t150000\t8000\t7000',
  'छ\t1414970\t16775\t26435',
  '#B',
  'यो\tहो\t34156',
  'राम्रो\tछ\t18000',
  'नेपाल\tमा\t25000',
].join('\n');

test('CompactLM CLM1 decodes zero buckets on construction and matches TSV bit-for-bit across all 26 suffixes', () => {
  const tsvLm = new CompactLM(SAMPLE_TSV);
  const snap = buildCompactLMSnapshot(tsvLm);
  const clm1Lm = new CompactLM(snap);

  assert.equal(clm1Lm.u._loaded.size, 0);
  assert.equal(clm1Lm.b._loaded.size, 0);
  assert.equal(clm1Lm.N, tsvLm.N);
  assert.equal(clm1Lm.NB, tsvLm.NB);
  assert.equal(clm1Lm.d, tsvLm.d);
  assert.deepEqual(clm1Lm.suf, tsvLm.suf);

  const pairs = [
    [null, 'नेपाल'],
    [null, 'अज्ञातशब्द'],
    ['यो', 'हो'],
    ['राम्रो', 'छ'],
    ['नेपाल', 'मा'],
    ['अज्ञातपूर्व', 'नेपाल'],
    ['नेपाल', 'अज्ञातशब्द'],
  ];
  for (const [p, c] of pairs) {
    assert.equal(clm1Lm.lp(p, c), tsvLm.lp(p, c), `lp mismatch for ${p}|${c}`);
  }
  assert.ok(clm1Lm.u._loaded.size > 0);
  assert.ok(clm1Lm.b._loaded.size > 0);

  assert.equal(tsvLm.suf.length, 26);
  for (const [suf] of tsvLm.suf) {
    const cand = 'नेपाल' + suf;
    for (const prev of [null, 'यो', 'अज्ञातपूर्व']) {
      assert.equal(clm1Lm.lp(prev, cand), tsvLm.lp(prev, cand), `suffix ${suf} mismatch`);
    }
  }
});

test('CompactLM CLM1 rejects bad magic and truncated payloads, and loadOrBuildCompactLM evicts corrupt cache entries', async () => {
  const tsvLm = new CompactLM(SAMPLE_TSV);
  const snap = buildCompactLMSnapshot(tsvLm);

  assert.throws(() => new CompactLM(new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])), /Invalid CLM1 magic/);
  assert.throws(() => new CompactLM(snap.subarray(0, 40)), /Corrupt|Truncated/);
  assert.throws(() => new CompactLM(snap.subarray(0, snap.byteLength - 10)), /Truncated/);

  const store = new Map();
  let deleted = null;
  let stored = null;
  const origCaches = globalThis.caches;
  globalThis.caches = {
    async open() {
      return {
        async match(k) { return store.get(k); },
        async put(k, resp) { stored = k; store.set(k, resp); },
        async delete(k) { deleted = k; return store.delete(k); },
      };
    },
  };
  try {
    const key = 'https://tlm.local/clm1/v1/test/subword_lm.tsv/1';
    const bad = snap.subarray(0, 40);
    store.set(key, { async arrayBuffer() { return bad.buffer.slice(0, bad.byteLength); } });
    const lm = await loadOrBuildCompactLM(SAMPLE_TSV, { cacheKey: key, cache: true });
    assert.equal(deleted, key);
    assert.equal(lm.lp('यो', 'हो'), tsvLm.lp('यो', 'हो'));
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(stored, key);
  } finally {
    globalThis.caches = origCaches;
  }
});

test('fetchModelAsset treats .clm1 as binary Uint8Array and loadModelProfile prefers lm_clm1 with 404 fallback to lm_file', async () => {
  const tsvLm = new CompactLM(SAMPLE_TSV);
  const snap = buildCompactLMSnapshot(tsvLm);

  // 1. fetchModelAsset returns Uint8Array for .clm1
  const binRes = await fetchModelAsset('subword_lm.clm1', {
    baseUrl: 'https://example.test/model/',
    cachePromise: Promise.resolve(null),
    fetchImpl: async () => new Response(snap, { status: 200 }),
  });
  assert.ok(binRes instanceof Uint8Array);
  assert.equal(binRes.byteLength, snap.byteLength);

  // 2. loadModelProfile prefers lm_clm1 when present, falls back to subword_lm.tsv on 404
  const dummyOrt = {
    InferenceSession: { create: async () => ({ inputNames: [], outputNames: [] }) },
    Tensor: class {},
  };
  const makeProfileAssets = ({ includeClm1 }) => {
    const baseCfg = {
      keep: [], max_src: 34, d: 32, ctx: false,
      lm_file: 'subword_lm.tsv', lm_clm1: 'subword_lm.clm1',
      hybrid: { lm_mu: 0.3 },
    };
    const subCfg = { max_src: 34, d: 32 };
    const vocab = { src: ['<pad>', '<ne>', 'a'], tgt: ['<pad>', '<bos>', '<eos>', 'अ'] };
    const map = new Map([
      ['config.json', JSON.stringify(baseCfg)],
      ['standard/config.json', JSON.stringify(subCfg)],
      ['standard/vocab.json', JSON.stringify(vocab)],
      ['standard/encoder.int8.onnx', new Uint8Array([1, 2, 3, 4])],
      ['standard/decoder.int8.onnx', new Uint8Array([1, 2, 3, 4])],
      ['lex_ne.tsv', 'नमस्ते\t1000\n'],
      ['lex_hi.tsv', 'नमस्ते\t1000\n'],
      ['direct_ne.tsv', 'namaste\tनमस्ते\n'],
      ['subword_lm.tsv', SAMPLE_TSV],
    ]);
    if (includeClm1) map.set('subword_lm.clm1', snap);
    return map;
  };

  // 2a. With pre-built subword_lm.clm1 present: never fetches subword_lm.tsv, zero buckets decoded on load
  {
    const assets = makeProfileAssets({ includeClm1: true });
    const fetched = [];
    const T = await loadModelProfile({
      profile: 'standard',
      singleSub: 'standard',
      baseUrl: 'https://example.test/model/',
      useGguf: false,
      getOrtFn: async () => dummyOrt,
      cacheStorage: null,
      fetchImpl: async (url) => {
        const name = url.replace('https://example.test/model/', '');
        fetched.push(name);
        if (!assets.has(name)) return new Response('not found', { status: 404 });
        return new Response(assets.get(name), { status: 200 });
      },
      Transliterator,
    });
    assert.ok(T.lm);
    assert.equal(T.lm.u._loaded.size, 0);
    assert.equal(T.lm.b._loaded.size, 0);
    assert.ok(fetched.includes('subword_lm.clm1'));
    assert.equal(fetched.includes('subword_lm.tsv'), false);
    assert.equal(T.lm.lp('यो', 'हो'), tsvLm.lp('यो', 'हो'));
  }

  // 2b. When subword_lm.clm1 returns 404: falls back cleanly to subword_lm.tsv
  {
    const assets = makeProfileAssets({ includeClm1: false });
    const fetched = [];
    const T = await loadModelProfile({
      profile: 'standard',
      singleSub: 'standard',
      baseUrl: 'https://example.test/model/',
      useGguf: false,
      getOrtFn: async () => dummyOrt,
      cacheStorage: null,
      fetchImpl: async (url) => {
        const name = url.replace('https://example.test/model/', '');
        fetched.push(name);
        if (!assets.has(name)) return new Response('not found', { status: 404 });
        return new Response(assets.get(name), { status: 200 });
      },
      Transliterator,
    });
    assert.ok(T.lm);
    assert.ok(fetched.includes('subword_lm.clm1'));
    assert.ok(fetched.includes('subword_lm.tsv'));
    assert.equal(T.lm.lp('यो', 'हो'), tsvLm.lp('यो', 'हो'));
  }
});
