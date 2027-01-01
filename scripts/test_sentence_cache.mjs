import test from 'node:test';
import assert from 'node:assert/strict';
import { CtxScorer, Lexicon, Transliterator } from '../docs/tlm.js';
import { GgufCtxScorer } from '../docs/js/gguf-session.js';

function makeStubEngine({ chatKeep = true, withCtx = false } = {}) {
  const cfg = {
    keep: ['ok', 'preeti'],
    keep_tiers: { chat: ['bro', 'lol'] },
  };
  const lexNe = [
    'म\t50000',
    'मा\t45000',
    'घर\t30000',
    'जान्छु\t20000',
    'हामी\t40000',
    'जान्छौं\t15000',
    'जान्छौ\t15000',
    'पनि\t40000',
    'पानी\t25000',
    'खाना\t20000',
    'खान\t20000',
    'मन\t20000',
    'लाग्छ\t20000',
    'को\t40000',
    'हो\t40000',
    'तिमी\t30000',
    'पारा\t10000',
    'पर\t10000',
    'भागे\t10000',
    'भागेँ\t5000',
    'छ\t50000',
    'यहाँ\t20000',
    'राम\t20000',
    'नमस्ते\t20000',
    'कि\t30000',
    'की\t10000',
    'ब्रो\t1000',
    'लोल\t1000',
    'कलम\t8000',
    'काम\t25000',
    'कम\t12000',
  ].join('\n');
  const lex = { ne: new Lexicon(lexNe), hi: new Lexicon('नमस्ते\t10000\nघर\t10000\n') };
  const direct = new Map([
    ['ma', ['म', 'मा']],
    ['ghar', ['घर']],
    ['janchhu', ['जान्छु']],
    ['hami', ['हामी']],
    ['janchhau', ['जान्छौ', 'जान्छौं']],
    ['pani', ['पनि', 'पानी']],
    ['khana', ['खाना', 'खान']],
    ['man', ['मन']],
    ['lagchha', ['लाग्छ']],
    ['ko', ['को']],
    ['ho', ['हो']],
    ['timi', ['तिमी']],
    ['para', ['पर', 'पारा']],
    ['bhage', ['भागे']],
    ['chha', ['छ']],
    ['yaha', ['यहाँ']],
    ['ram', ['राम']],
    ['namaste', ['नमस्ते']],
    ['ki', ['की', 'कि']],
    ['bro', ['ब्रो']],
    ['lol', ['लोल']],
    ['kam', ['कम', 'काम']],
  ]);

  const T = new Transliterator(null, [], cfg, lex, direct, { chatKeep });
  T._encodeCalls = 0;
  T._beamCalls = 0;
  T._disposeCalls = 0;
  T._rankCalls = 0;

  T._encode = async (word, lang) => {
    T._encodeCalls++;
    return { word, lang };
  };
  T._disposeEnc = () => {
    T._disposeCalls++;
  };
  T._beam = async (es) => {
    T._beamCalls++;
    if (es.word === 'emptybeam') return [];
    const d = direct.get(es.word);
    if (d) return [[d[0], -0.1]];
    return [[`दे_${es.word}`, -0.5]];
  };
  T.rankWord = async (word, { lang = 'ne', sent = false } = {}) => {
    T._rankCalls++;
    const wl = word.toLowerCase();
    if (wl === 'latinout') return [['latinout', -0.1]];
    if (wl === 'kam') {
      return sent ? [['कम', -1.0], ['काम', -1.2]] : [['काम', -1.0], ['कम', -1.2]];
    }
    const d = direct.get(wl);
    if (d) return d.map((c, idx) => [c, -idx * 0.5]);
    return [[lang === 'hi' ? `हि_${wl}` : `ने_${wl}`, -1.0]];
  };

  if (withCtx) {
    const vocab = new Map([
      ['<pad>', 0], ['<unk>', 1], ['<mask>', 2], ['<bos>', 3],
      ['<num>', 4], ['<lat>', 5],
      ['।', 6], ['?', 7], ['!', 8], [',', 9],
      ['म', 10], ['घर', 11], ['कम', 12], ['काम', 13], ['राम', 14], ['छ', 15],
    ]);
    T.cx = {
      vocab,
      calls: 0,
      async score(_win, cid) {
        this.calls++;
        // Strongly prefer 'काम' (id 13) over 'कम' (id 12)
        return cid.map((id) => (id === 13 ? 5.0 : 0.0));
      },
    };
  }
  return T;
}

test('_fastWord caches greedy decodes, disposes encodings, preserves empty-beam casing, and caps at 4000 entries', async () => {
  const T = makeStubEngine();

  const r1 = await T.analyze('namaste ghar namaste', { mode: 'fast' });
  assert.deepEqual(r1.filter((s) => s.word).map((s) => s.out), ['नमस्ते', 'घर', 'नमस्ते']);
  assert.equal(T._encodeCalls, 2);
  assert.equal(T._beamCalls, 2);
  assert.equal(T._disposeCalls, 2);

  // Different casing hits fastCache for empty beam and preserves fallback casing
  const f1 = await T._fastWord('EmptyBeam', 'ne', 'EmptyBeam');
  const f2 = await T._fastWord('emptybeam', 'ne', 'emptybeam');
  assert.equal(f1, 'EmptyBeam');
  assert.equal(f2, 'emptybeam');
  assert.equal(T._encodeCalls, 3);
  assert.equal(T.fastCache.get('ne|emptybeam'), null);

  // Bounded at 4000 entries
  for (let i = 0; i < 4050; i++) {
    await T._fastWord(`w${i}a`, 'ne');
  }
  assert.equal(T.fastCache.size, 4000);
});

test('cached and incremental analyze() match uncached output token-for-token across URLs, emails, periods, and newline lookaheads', async () => {
  const cases = [
    'ma ghar janchhu. hami janchhau. timi ko ho?',
    'visit https://example.com/a.b or www.nepal.org/test.html and mail user.name@example.com today. ma ghar janchhu.',
    'namaste । . ma ghar janchhu.',
    'ok. ma ghar janchhu. 1. ram chha. #nepal. timi ho.',
    'latinout. hami janchhau.',
    'ram\nma ghar janchhu.',
    'ma\nho ram.',
    'timi ko\nho.',
    'khana\nman lagchha.',
    'yaha pani\nchha.',
    'para\nma chha.',
    'bhage\nma ghar.',
    'ki\nhami janchhau.',
    'hami janchhau. ram kam chha! timi ko ho?',
  ];

  const cached = makeStubEngine({ withCtx: true });
  const uncached = makeStubEngine({ withCtx: true });
  uncached.sentenceCache = null;

  for (const mode of ['byakaran', 'fast']) {
    for (const lang of ['ne', 'hi']) {
      for (const text of cases) {
        const wBeforeC = cached.stats.words;
        const wBeforeU = uncached.stats.words;
        const a = await cached.analyze(text, { lang, mode });
        const b = await uncached.analyze(text, { lang, mode });
        assert.deepEqual(a, b, `first pass mismatch (${mode}/${lang}): ${JSON.stringify(text)}`);
        assert.equal(cached.stats.words - wBeforeC, uncached.stats.words - wBeforeU, `stats.words mismatch on first pass (${mode}/${lang})`);

        // Second pass hits sentenceCache
        const wBeforeC2 = cached.stats.words;
        const a2 = await cached.analyze(text, { lang, mode });
        assert.deepEqual(a2, b, `cache-hit mismatch (${mode}/${lang}): ${JSON.stringify(text)}`);
        assert.equal(cached.stats.words - wBeforeC2, uncached.stats.words - wBeforeU, `stats.words mismatch on cache hit (${mode}/${lang})`);
      }
    }
  }

  // Incremental typing simulation: edit final sentence, earlier sentences reuse cache
  const base = 'ma ghar janchhu. hami janchhau. ram kam chha. ';
  const edits = ['timi', 'timi ko', 'timi ko ho', 'timi ko ho?'];
  for (const tail of edits) {
    const doc = base + tail;
    const cRes = await cached.analyze(doc, { lang: 'ne', mode: 'byakaran' });
    const uRes = await uncached.analyze(doc, { lang: 'ne', mode: 'byakaran' });
    assert.deepEqual(cRes, uRes, `incremental mismatch for tail=${JSON.stringify(tail)}`);
  }
});

test('setChatKeep invalidates sentenceCache and never serves stale segments', async () => {
  const T = makeStubEngine({ chatKeep: true });
  const text = 'bro namaste. lol ghar.';

  const kept = await T.analyze(text);
  assert.equal(kept.find((s) => s.src === 'bro').word, false);
  assert.equal(kept.find((s) => s.src === 'bro').out, 'bro');
  assert.equal(kept.find((s) => s.src === 'lol').out, 'lol');
  assert.ok(T.sentenceCache.size > 0);

  T.setChatKeep(false);
  assert.equal(T.sentenceCache.size, 0);

  const translit = await T.analyze(text);
  assert.equal(translit.find((s) => s.src === 'bro').word, true);
  assert.equal(translit.find((s) => s.src === 'bro').out, 'ब्रो');
  assert.equal(translit.find((s) => s.src === 'lol').out, 'लोल');

  T.setChatKeep(true);
  const keptAgain = await T.analyze(text);
  assert.equal(keptAgain.find((s) => s.src === 'bro').out, 'bro');
});

test('returned segment objects and alts arrays are shallow-cloned so caller mutations do not poison sentenceCache', async () => {
  const T = makeStubEngine();
  const text = 'ma ghar janchhu.';

  const first = await T.analyze(text);
  const wordSeg = first.find((s) => s.word);
  const origOut = wordSeg.out;
  const origAlts = [...wordSeg.alts];

  // Mutate returned segment (as convert.js applyPrefs() does)
  wordSeg.out = 'MUTATED';
  wordSeg.alts.push('MUTATED_ALT');

  const second = await T.analyze(text);
  const wordSeg2 = second.find((s) => s.word);
  assert.equal(wordSeg2.out, origOut);
  assert.deepEqual(wordSeg2.alts, origAlts);

  // Also mutate after a cache hit
  wordSeg2.out = 'MUTATED_AGAIN';
  wordSeg2.alts[0] = 'BAD';

  const third = await T.analyze(text);
  const wordSeg3 = third.find((s) => s.word);
  assert.equal(wordSeg3.out, origOut);
  assert.deepEqual(wordSeg3.alts, origAlts);
});

test('sentenceCache enforces 512-entry LRU bound', async () => {
  const T = makeStubEngine();
  for (let i = 0; i < 550; i++) {
    await T.analyze(`namaste ${i}.`);
  }
  assert.equal(T.sentenceCache.size, 512);

  // Touch oldest surviving entry (i = 38) so it moves to MRU, then insert one new entry
  const oldestKey = T.sentenceCache.keys().next().value;
  const oldestText = oldestKey.slice(oldestKey.lastIndexOf('\0') + 1);
  await T.analyze(oldestText);
  await T.analyze('namaste 9999.');
  assert.equal(T.sentenceCache.size, 512);
  assert.equal(T.sentenceCache.has(oldestKey), true, 'LRU-refreshed entry should not be evicted');
});

test('_ctxSentence scopes contextual rescoring to individual sentences', async () => {
  const T = makeStubEngine({ withCtx: true });
  T.sentenceCache = null;

  let joinCalls = 0;
  let maxJoinLen = 0;
  const origJoin = T._join.bind(T);
  T._join = (segs, track) => {
    if (track) {
      joinCalls++;
      if (segs.length > maxJoinLen) maxJoinLen = segs.length;
    }
    return origJoin(segs, track);
  };

  // Sentence 1 ('kam') and Sentence 2 ('janchhau') have ambiguous words; Sentence 3 has none
  const res = await T.analyze('ram kam chha. hami ghar janchhau. timi namaste.');
  assert.equal(res.find((s) => s.src === 'kam').out, 'काम');
  assert.equal(joinCalls, 2, '_ctxSentence should only join the two sentences containing ambiguous words');
  assert.ok(maxJoinLen < res.length, `expected sentence-scoped _join slice (${maxJoinLen}) < full doc (${res.length})`);
});

test('GgufCtxScorer caches 4096 (win, cand) entries with LRU eviction, defensive Float32Array copies, and dispose cleanup', async () => {
  const buf = new ArrayBuffer(4096);
  const heap32 = new Int32Array(buf);
  const heapF32 = new Float32Array(buf);
  let scoreCalls = 0;
  let freedHandle = 0;
  const mockWasm = {
    HEAP32: heap32,
    HEAPF32: heapF32,
    _malloc(bytes) { return bytes <= buf.byteLength ? 64 : 0; },
    _free() {},
    _tlm_ctx_free(h) { freedHandle = h; },
    _tlm_ctx_score(_ptr, winPtr, candPtr, k, outPtr) {
      scoreCalls++;
      const wb = winPtr >> 2;
      const cb = candPtr >> 2;
      const ob = outPtr >> 2;
      const w0 = heap32[wb];
      for (let i = 0; i < k; i++) {
        heapF32[ob + i] = w0 * 0.25 + heap32[cb + i] * 0.5;
      }
      return k;
    },
  };

  const scorer = new GgufCtxScorer(mockWasm, 42, ['<pad>', '<unk>']);
  const empty = await scorer.score([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], []);
  assert.ok(empty instanceof Float32Array && empty.length === 0);
  assert.equal(scoreCalls, 0);

  const win = [1, 2, 3, 4, 5, 2, 6, 7, 8, 9, 10];
  const cand = [10, 20];
  const r1 = await scorer.score(win, cand);
  const expected = Array.from(r1);
  r1[0] = -999;

  const r2 = await scorer.score(win, cand);
  assert.equal(scoreCalls, 1);
  assert.ok(r2 instanceof Float32Array);
  assert.deepEqual(Array.from(r2), expected);
  r2[1] = 999;

  const r3 = await scorer.score(win, cand);
  assert.equal(scoreCalls, 1);
  assert.deepEqual(Array.from(r3), expected);

  scorer.cache.clear();
  scoreCalls = 0;
  const makeWin = (id) => [id, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  for (let i = 0; i < 4096; i++) await scorer.score(makeWin(i), [1, 2]);
  assert.equal(scorer.cache.size, 4096);
  await scorer.score(makeWin(0), [1, 2]);
  assert.equal(scoreCalls, 4096);
  await scorer.score(makeWin(4096), [1, 2]);
  assert.equal(scoreCalls, 4097);
  assert.equal(scorer.cache.size, 4096);
  await scorer.score(makeWin(0), [1, 2]);
  assert.equal(scoreCalls, 4097);
  await scorer.score(makeWin(1), [1, 2]);
  assert.equal(scoreCalls, 4098);

  scorer.dispose();
  assert.equal(scorer.cache.size, 0);
  assert.equal(freedHandle, 42);
});

test('ONNX CtxScorer caches 4096 (win, cand) entries with LRU eviction and defensive array copies', async () => {
  let runCalls = 0;
  const mockOrt = {
    Tensor: class { constructor(type, data, dims) { this.type = type; this.data = data; this.dims = dims; } },
  };
  const mockSess = {
    async run(feeds) {
      runCalls++;
      const w0 = Number(feeds.ctx.data[0]);
      const k = feeds.cand.dims[1];
      const data = new Float32Array(k);
      for (let i = 0; i < k; i++) data[i] = w0 + i * 0.5;
      return { logits: { data } };
    },
  };

  const cx = new CtxScorer(mockOrt, mockSess, ['<pad>', '<unk>']);
  const makeWin = (id) => [id, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  const r1 = await cx.score(makeWin(0), [1, 2]);
  const expected = r1.slice();
  r1[0] = -123;
  const r2 = await cx.score(makeWin(0), [1, 2]);
  assert.equal(runCalls, 1);
  assert.deepEqual(r2, expected);

  for (let i = 1; i < 4096; i++) await cx.score(makeWin(i), [1, 2]);
  assert.equal(cx.cache.size, 4096);
  await cx.score(makeWin(0), [1, 2]);
  assert.equal(runCalls, 4096);
  await cx.score(makeWin(4096), [1, 2]);
  assert.equal(runCalls, 4097);
  assert.equal(cx.cache.size, 4096);
  await cx.score(makeWin(0), [1, 2]);
  assert.equal(runCalls, 4097);
  await cx.score(makeWin(1), [1, 2]);
  assert.equal(runCalls, 4098);
});

test('transliterate and analyze respect devanagariDigits for standalone numbers in all modes', async () => {
  const T = makeStubEngine();
  for (const mode of ['byakaran', 'standard', 'fast']) {
    const dev = await T.transliterate('namaste 2082 100.5 1,000', { lang: 'ne', mode, devanagariDigits: true });
    assert.equal(dev, 'नमस्ते २०८२ १००.५ १,०००', `mode=${mode} devanagariDigits=true`);

    const ascii = await T.transliterate('namaste 2082 100.5 1,000', { lang: 'ne', mode, devanagariDigits: false });
    assert.equal(ascii, 'नमस्ते 2082 100.5 1,000', `mode=${mode} devanagariDigits=false`);

    // Default remains devanagariDigits=true
    const def = await T.transliterate('namaste 2082', { lang: 'ne', mode });
    assert.equal(def, 'नमस्ते २०८२', `mode=${mode} default devanagariDigits`);
  }
});
