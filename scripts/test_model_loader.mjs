import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import {
  MODEL_BASE_URL,
  MODEL_CACHE,
  fetchModelAsset,
  loadModelProfile,
  openCache,
} from '../docs/js/model-loader.js';
import { openCache as workerOpenCache } from '../docs/js/worker.js';

function createMockCacheStorage(initialKeys = [], { putError = null } = {}) {
  const stores = new Map();
  for (const key of initialKeys) {
    stores.set(key, new Map());
  }
  const deleted = [];
  const putCalls = [];

  function makeCache(name) {
    if (!stores.has(name)) stores.set(name, new Map());
    const map = stores.get(name);
    return {
      async match(url) {
        const entry = map.get(url);
        if (!entry) return undefined;
        return new Response(entry.bytes.slice(), { headers: entry.headers });
      },
      async put(url, response) {
        putCalls.push({ name, url, bodyUsed: response.bodyUsed });
        if (putError) throw putError;
        const buf = new Uint8Array(await response.arrayBuffer());
        map.set(url, { bytes: buf, headers: Object.fromEntries(response.headers.entries()) });
      },
    };
  }

  return {
    stores,
    deleted,
    putCalls,
    async open(name) {
      return makeCache(name);
    },
    async keys() {
      return [...stores.keys()];
    },
    async delete(name) {
      deleted.push(name);
      return stores.delete(name);
    },
  };
}

function createChunkedResponse(chunks, { headers = {}, status = 200 } = {}) {
  const body = new ReadableStream({
    async start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(chunk);
        await new Promise((r) => setTimeout(r, 5));
      }
      controller.close();
    },
  });
  return new Response(body, { status, headers });
}

test('openCache deletes older tlm-models-* caches while keeping tlm-shell-* and tlm-ort-* intact', async () => {
  const storage = createMockCacheStorage([
    'tlm-shell-1.5.1',
    'tlm-ort-1.20.1',
    'tlm-models-v1.0',
    'tlm-models-v0.9',
    MODEL_CACHE,
    'other-app-cache',
  ]);

  const cache = await workerOpenCache(storage);
  assert.ok(cache);
  // Allow background cleanup microtasks to settle
  await new Promise((r) => setTimeout(r, 10));

  assert.deepEqual(storage.deleted.sort(), ['tlm-models-v0.9', 'tlm-models-v1.0']);
  assert.equal(storage.stores.has('tlm-shell-1.5.1'), true);
  assert.equal(storage.stores.has('tlm-ort-1.20.1'), true);
  assert.equal(storage.stores.has(MODEL_CACHE), true);
  assert.equal(storage.stores.has('other-app-cache'), true);
});

test('fetchModelAsset streams chunks, clones before reading for cache.put, and survives quota errors', async () => {
  const quotaErr = new Error('QuotaExceededError');
  const storage = createMockCacheStorage([], { putError: quotaErr });

  const chunkA = new Uint8Array(32 * 1024).fill(1);
  const chunkB = new Uint8Array(48 * 1024).fill(2);
  const totalBytes = chunkA.byteLength + chunkB.byteLength;

  const seenLengths = [];
  const seenChunks = [];

  const data = await fetchModelAsset('v8_compact/encoder.int8.onnx', {
    cacheStorage: storage,
    fetchImpl: async (url) => {
      assert.equal(url, `${MODEL_BASE_URL}v8_compact/encoder.int8.onnx`);
      return createChunkedResponse([chunkA, chunkB], {
        headers: { 'content-length': String(totalBytes) },
      });
    },
    onNetworkStart: (len) => seenLengths.push(len),
    onChunk: (n) => seenChunks.push(n),
  });

  assert.ok(data instanceof Uint8Array);
  assert.equal(data.byteLength, totalBytes);
  assert.equal(data[0], 1);
  assert.equal(data[chunkA.byteLength], 2);
  assert.deepEqual(seenLengths, [totalBytes]);
  assert.deepEqual(seenChunks, [chunkA.byteLength, chunkB.byteLength]);
  assert.equal(storage.putCalls.length, 1);
  assert.equal(storage.putCalls[0].bodyUsed, false);
});

test('fetchModelAsset falls back to arrayBuffer/text when body.getReader is unavailable', async () => {
  const storage = createMockCacheStorage([]);
  const payload = new Uint8Array([10, 20, 30, 40]);
  const seenChunks = [];

  const binData = await fetchModelAsset('v8_compact/decoder.int8.onnx', {
    cacheStorage: storage,
    fetchImpl: async () => ({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-length': String(payload.byteLength) }),
      body: null,
      arrayBuffer: async () => payload.buffer.slice(0),
      text: async () => '',
    }),
    onChunk: (n) => seenChunks.push(n),
  });

  assert.deepEqual([...binData], [10, 20, 30, 40]);
  assert.deepEqual(seenChunks, [4]);

  const textData = await fetchModelAsset('v8_compact/vocab.json', {
    cacheStorage: storage,
    fetchImpl: async () => ({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-length': '11' }),
      body: null,
      arrayBuffer: async () => new ArrayBuffer(0),
      text: async () => '{"ok":true}',
    }),
  });
  assert.equal(textData, '{"ok":true}');
});

test('loadModelProfile streams throttled byte progress and resets per-load state on cached switches', async () => {
  const storage = createMockCacheStorage([]);
  const encoderChunk = new Uint8Array(80 * 1024).fill(7);
  const decoderChunk = new Uint8Array(80 * 1024).fill(9);

  const assets = new Map([
    ['config.json', { chunks: [new TextEncoder().encode(JSON.stringify({ ctx: false }))], binary: false }],
    ['lex_ne.tsv', { chunks: [new TextEncoder().encode('namaste\tनमस्ते\n')], binary: false }],
    ['lex_hi.tsv', { chunks: [new TextEncoder().encode('namaste\tनमस्ते\n')], binary: false }],
    ['direct_ne.tsv', { chunks: [new TextEncoder().encode('nepal\tनेपाल\n')], binary: false }],
    ['v8_compact/config.json', { chunks: [new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))], binary: false }],
    ['v8_compact/vocab.json', { chunks: [new TextEncoder().encode('{"a":1}')], binary: false }],
    ['v8_compact/encoder.int8.onnx', { chunks: [encoderChunk, encoderChunk, encoderChunk], binary: true }],
    ['v8_compact/decoder.int8.onnx', { chunks: [decoderChunk, decoderChunk], binary: true }],
  ]);

  let networkFetches = 0;
  const fetchImpl = async (url) => {
    networkFetches++;
    const name = url.slice(MODEL_BASE_URL.length);
    const entry = assets.get(name);
    assert.ok(entry, `Unexpected asset requested: ${url}`);
    const total = entry.chunks.reduce((sum, c) => sum + c.byteLength, 0);
    return createChunkedResponse(entry.chunks, {
      headers: { 'content-length': String(total) },
    });
  };

  const fakeTransliterator = {
    async create({ loader }) {
      const cfg = JSON.parse(await loader('config.json'));
      const enc = await loader('encoder.int8.onnx');
      const dec = await loader('decoder.int8.onnx');
      assert.equal(cfg.arch, 'seq2seq');
      assert.equal(enc.byteLength, encoderChunk.byteLength * 3);
      assert.equal(dec.byteLength, decoderChunk.byteLength * 2);
      return { ready: true };
    },
  };

  // 1. Cold-start load from network
  const coldEvents = [];
  const t1 = await loadModelProfile({
    profile: 'v8_compact',
    Transliterator: fakeTransliterator,
    getOrtFn: async () => ({ env: { wasm: {} } }),
    fetchImpl,
    cacheStorage: storage,
    throttleMs: 0,
    throttleBytes: 64 * 1024,
    onProgress: (ev) => coldEvents.push(ev),
  });
  assert.deepEqual(t1, { ready: true });
  assert.ok(networkFetches >= 8);

  const dlEvents = coldEvents.filter((e) => e.stage === 'Downloading');
  assert.ok(dlEvents.length >= 4, `expected incremental Downloading updates, got ${dlEvents.length}`);
  assert.ok(
    dlEvents.some((e) => e.bytesLoaded > 0 && e.bytesTotal > 0 && e.done < e.total),
    'expected byte progress updates before all files finish',
  );
  assert.equal(coldEvents[coldEvents.length - 1].stage, 'Starting');

  // 2. Cached reload of the same profile: must NEVER emit Downloading or hit network
  const fetchesBeforeCached = networkFetches;
  const cachedEvents = [];
  const t2 = await loadModelProfile({
    profile: 'v8_compact',
    Transliterator: fakeTransliterator,
    getOrtFn: async () => ({ env: { wasm: {} } }),
    fetchImpl,
    cacheStorage: storage,
    onProgress: (ev) => cachedEvents.push(ev),
  });
  assert.deepEqual(t2, { ready: true });
  assert.equal(networkFetches, fetchesBeforeCached, 'cached reload should not hit network');
  assert.equal(
    cachedEvents.some((e) => e.stage === 'Downloading'),
    false,
    `cached switch must never emit Downloading, got: ${JSON.stringify(cachedEvents)}`,
  );
  assert.equal(cachedEvents[cachedEvents.length - 1].stage, 'Starting');
});

test('loadModelProfile reports bytesTotal: 0 when Content-Length is omitted on all responses', async () => {
  const storage = createMockCacheStorage([]);
  const payload = new Uint8Array(100 * 1024).fill(3);

  const assets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['v7_ultra_tiny/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
    ['v7_ultra_tiny/vocab.json', new TextEncoder().encode('{}')],
    ['v7_ultra_tiny/encoder.int8.onnx', payload],
    ['v7_ultra_tiny/decoder.int8.onnx', payload],
  ]);

  const events = [];
  await loadModelProfile({
    profile: 'v7_ultra_tiny',
    Transliterator: { create: async () => ({ ok: true }) },
    getOrtFn: async () => ({ env: { wasm: {} } }),
    cacheStorage: storage,
    fetchImpl: async (url) => {
      const name = url.slice(MODEL_BASE_URL.length);
      const bytes = assets.get(name);
      return createChunkedResponse([bytes], { headers: {} });
    },
    onProgress: (ev) => events.push(ev),
  });

  const lastDownload = [...events].reverse().find((e) => e.stage === 'Downloading');
  assert.ok(lastDownload);
  assert.equal(lastDownload.bytesTotal, 0);
  assert.equal(lastDownload.done, lastDownload.total);
});

test('loadModelProfile preserves byte progress when ONNX files have Content-Length and text files are chunked', async () => {
  const storage = createMockCacheStorage([]);
  const onnxChunk = new Uint8Array(100 * 1024).fill(5);

  const assets = new Map([
    ['config.json', [new TextEncoder().encode(JSON.stringify({ ctx: false }))]],
    ['lex_ne.tsv', [new TextEncoder().encode('a\tअ\n')]],
    ['lex_hi.tsv', [new TextEncoder().encode('a\tअ\n')]],
    ['direct_ne.tsv', [new TextEncoder().encode('a\tअ\n')]],
    ['v7_ultra_tiny/config.json', [new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))]],
    ['v7_ultra_tiny/vocab.json', [new TextEncoder().encode('{}')]],
    ['v7_ultra_tiny/encoder.int8.onnx', [onnxChunk, onnxChunk]],
    ['v7_ultra_tiny/decoder.int8.onnx', [onnxChunk]],
  ]);

  const events = [];
  await loadModelProfile({
    profile: 'v7_ultra_tiny',
    Transliterator: { create: async () => ({ ok: true }) },
    getOrtFn: async () => ({ env: { wasm: {} } }),
    cacheStorage: storage,
    throttleMs: 0,
    throttleBytes: 64 * 1024,
    fetchImpl: async (url) => {
      const name = url.slice(MODEL_BASE_URL.length);
      const chunks = assets.get(name);
      const total = chunks.reduce((s, c) => s + c.byteLength, 0);
      const headers = name.endsWith('.onnx') ? { 'content-length': String(total) } : { 'content-encoding': 'br' };
      return createChunkedResponse(chunks, { headers });
    },
    onProgress: (ev) => events.push(ev),
  });

  const dlWithBytes = events.filter((e) => e.stage === 'Downloading' && e.bytesTotal > 0);
  assert.ok(dlWithBytes.length >= 2);
  const lastDl = dlWithBytes[dlWithBytes.length - 1];
  assert.ok(lastDl.bytesLoaded <= lastDl.bytesTotal);
  assert.ok(lastDl.bytesTotal >= 300 * 1024);
});

test('sw.js removes stale /model/ bypass and precaches model-loader.js; app.js no-worker fallback avoids ./model', async () => {
  const swSrc = await readFile(new URL('../docs/sw.js', import.meta.url), 'utf8');
  const appSrc = await readFile(new URL('../docs/app.js', import.meta.url), 'utf8');

  assert.equal(swSrc.includes('/model/'), false, 'sw.js should not contain stale /model/ bypass');
  assert.match(swSrc, /'js\/model-loader\.js'/);
  assert.equal(appSrc.includes("base: './model'"), false, 'app.js no-worker fallback must not request ./model');
  assert.match(appSrc, /loadModelProfile\(/);
});

test('loadModelProfile preserves root keep and keep_tiers.chat over stale sub-model config', async () => {
  const storage = createMockCacheStorage([]);
  const payload = new Uint8Array([1, 2, 3, 4]);

  const rootKeep = ['api', "can't", "don't", 'worldlink'];
  const rootChat = ['bro', 'cant', 'dont', 'bruh', 'khalti'];
  const staleSubKeep = ['api'];
  const staleSubChat = ['bro'];

  const assets = new Map([
    [
      'config.json',
      new TextEncoder().encode(JSON.stringify({
        ctx: false,
        keep: rootKeep,
        keep_tiers: { chat: rootChat },
        hybrid: { snap_min: 30 },
      })),
    ],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    [
      'v8_compact/config.json',
      new TextEncoder().encode(JSON.stringify({
        arch: 'seq2seq',
        keep: staleSubKeep,
        keep_tiers: { chat: staleSubChat, custom: ['subonly'] },
        hybrid: { snap_min: 15 },
      })),
    ],
    ['v8_compact/vocab.json', new TextEncoder().encode('{}')],
    ['v8_compact/encoder.int8.onnx', payload],
    ['v8_compact/decoder.int8.onnx', payload],
  ]);

  let mergedCfg = null;
  await loadModelProfile({
    profile: 'v8_compact',
    Transliterator: {
      async create({ loader }) {
        mergedCfg = JSON.parse(await loader('config.json'));
        return { ok: true };
      },
    },
    UniTLM: { create: async () => ({ ok: true }) },
    getOrtFn: async () => ({ env: { wasm: {} } }),
    cacheStorage: storage,
    fetchImpl: async (url) => {
      const name = url.slice(MODEL_BASE_URL.length);
      const bytes = assets.get(name);
      assert.ok(bytes, `Unexpected asset requested: ${url}`);
      return createChunkedResponse([bytes], { headers: {} });
    },
  });

  assert.ok(mergedCfg, 'expected merged config.json to be loaded');
  assert.deepEqual(mergedCfg.keep, rootKeep);
  assert.deepEqual(mergedCfg.keep_tiers.chat, rootChat);
  assert.deepEqual(mergedCfg.keep_tiers.custom, ['subonly']);
  assert.equal(mergedCfg.arch, 'seq2seq');
  assert.deepEqual(mergedCfg.hybrid, { snap_min: 15 });
  for (const tok of ["can't", "don't"]) {
    assert.ok(mergedCfg.keep.includes(tok), `expected root keep token ${tok}`);
  }
  for (const tok of ['cant', 'dont', 'bruh']) {
    assert.ok(mergedCfg.keep_tiers.chat.includes(tok), `expected root keep_tiers.chat token ${tok}`);
  }
});

test('loadModelProfile falls back to sub-model keep and keep_tiers when root config omits them', async () => {
  const storage = createMockCacheStorage([]);
  const payload = new Uint8Array([1, 2, 3, 4]);

  const subKeep = ['api', 'preeti'];
  const subChat = ['bro', 'lol'];

  const assets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    [
      'v7_ultra_tiny/config.json',
      new TextEncoder().encode(JSON.stringify({
        arch: 'seq2seq',
        keep: subKeep,
        keep_tiers: { chat: subChat },
      })),
    ],
    ['v7_ultra_tiny/vocab.json', new TextEncoder().encode('{}')],
    ['v7_ultra_tiny/encoder.int8.onnx', payload],
    ['v7_ultra_tiny/decoder.int8.onnx', payload],
  ]);

  let mergedCfg = null;
  await loadModelProfile({
    profile: 'v7_ultra_tiny',
    Transliterator: {
      async create({ loader }) {
        mergedCfg = JSON.parse(await loader('config.json'));
        return { ok: true };
      },
    },
    UniTLM: { create: async () => ({ ok: true }) },
    getOrtFn: async () => ({ env: { wasm: {} } }),
    cacheStorage: storage,
    fetchImpl: async (url) => {
      const name = url.slice(MODEL_BASE_URL.length);
      const bytes = assets.get(name);
      assert.ok(bytes, `Unexpected asset requested: ${url}`);
      return createChunkedResponse([bytes], { headers: {} });
    },
  });

  assert.ok(mergedCfg, 'expected merged config.json to be loaded');
  assert.deepEqual(mergedCfg.keep, subKeep);
  assert.deepEqual(mergedCfg.keep_tiers, { chat: subChat });
});
