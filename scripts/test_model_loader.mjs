import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import {
  LEX_INDEX_CACHE,
  MODEL_BASE_URL,
  MODEL_CACHE,
  MODEL_VERSION,
  fetchModelAsset,
  loadModelProfile,
  openCache,
  resetGgufUnavailable,
} from '../docs/js/model-loader.js';
import { openCache as workerOpenCache } from '../docs/js/worker.js';

function createMockCacheStorage(initialKeys = [], { putError = null } = {}) {
  const stores = new Map();
  for (const key of initialKeys) {
    stores.set(key, new Map());
  }
  const deleted = [];
  const deletedUrls = [];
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
      async delete(url) {
        const key = typeof url === 'string' ? url : url?.url;
        deletedUrls.push({ name, url: key });
        return map.delete(key);
      },
      async keys() {
        return [...map.keys()].map((url) => ({ url }));
      },
    };
  }

  return {
    stores,
    deleted,
    deletedUrls,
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

test('openCache deletes older tlm-models-* and tlm-lex-index-* caches while keeping tlm-shell-* and tlm-ort-* intact', async () => {
  const storage = createMockCacheStorage([
    'tlm-shell-1.5.1',
    'tlm-ort-1.20.1',
    'tlm-models-v1.0',
    'tlm-models-v0.9',
    'tlm-lex-index-v1',
    'tlm-lex-index-models-v1.1',
    MODEL_CACHE,
    LEX_INDEX_CACHE,
    'other-app-cache',
  ]);

  const cache = await workerOpenCache(storage);
  assert.ok(cache);
  // Allow background cleanup microtasks to settle
  await new Promise((r) => setTimeout(r, 10));

  assert.deepEqual(
    storage.deleted.sort(),
    ['tlm-lex-index-models-v1.1', 'tlm-lex-index-v1', 'tlm-models-v0.9', 'tlm-models-v1.0'],
  );
  assert.equal(storage.stores.has('tlm-shell-1.5.1'), true);
  assert.equal(storage.stores.has('tlm-ort-1.20.1'), true);
  assert.equal(storage.stores.has(MODEL_CACHE), true);
  assert.equal(storage.stores.has(LEX_INDEX_CACHE), true);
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

  const data = await fetchModelAsset('standard/encoder.int8.onnx', {
    cacheStorage: storage,
    fetchImpl: async (url) => {
      assert.equal(url, `${MODEL_BASE_URL}standard/encoder.int8.onnx`);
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

  const binData = await fetchModelAsset('standard/decoder.int8.onnx', {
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

  const textData = await fetchModelAsset('standard/vocab.json', {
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
    ['standard/config.json', { chunks: [new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))], binary: false }],
    ['standard/vocab.json', { chunks: [new TextEncoder().encode('{"a":1}')], binary: false }],
    ['standard/encoder.int8.onnx', { chunks: [encoderChunk, encoderChunk, encoderChunk], binary: true }],
    ['standard/decoder.int8.onnx', { chunks: [decoderChunk, decoderChunk], binary: true }],
  ]);

  let networkFetches = 0;
  const requestedAssets = [];
  const fetchImpl = async (url) => {
    networkFetches++;
    const name = url.slice(MODEL_BASE_URL.length);
    requestedAssets.push(name);
    const entry = assets.get(name);
    assert.ok(entry, `Unexpected asset requested: ${url}`);
    const total = entry.chunks.reduce((sum, c) => sum + c.byteLength, 0);
    return createChunkedResponse(entry.chunks, {
      headers: { 'content-length': String(total) },
    });
  };

  let receivedOpts = null;
  const fakeTransliterator = {
    async create(opts) {
      receivedOpts = opts;
      const { loader } = opts;
      const cfg = JSON.parse(await loader('config.json'));
      const enc = await loader('encoder.int8.onnx');
      const dec = await loader('decoder.int8.onnx');
      assert.equal(cfg.arch, 'seq2seq');
      assert.equal(enc.byteLength, encoderChunk.byteLength * 3);
      assert.equal(dec.byteLength, decoderChunk.byteLength * 2);
      return { ready: true, loader };
    },
  };

  // 1. Cold-start load from network
  const coldEvents = [];
  const t1 = await loadModelProfile({
    profile: 'standard',
    preferGguf: false,
    Transliterator: fakeTransliterator,
    getOrtFn: async () => ({ env: { wasm: {} } }),
    fetchImpl,
    cacheStorage: storage,
    throttleMs: 0,
    throttleBytes: 64 * 1024,
    onProgress: (ev) => coldEvents.push(ev),
  });
  assert.equal(t1.ready, true);
  assert.equal(networkFetches, 7, 'cold startup should fetch 7 assets (skipping lex_hi.tsv)');
  assert.equal(requestedAssets.includes('lex_hi.tsv'), false, 'startup must not fetch lex_hi.tsv');
  assert.equal(receivedOpts.lexCacheVersion, MODEL_VERSION);
  assert.equal(receivedOpts.lexCacheName, LEX_INDEX_CACHE);
  assert.equal(receivedOpts.cacheStorage, storage);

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
    profile: 'standard',
    preferGguf: false,
    Transliterator: fakeTransliterator,
    getOrtFn: async () => ({ env: { wasm: {} } }),
    fetchImpl,
    cacheStorage: storage,
    onProgress: (ev) => cachedEvents.push(ev),
  });
  assert.equal(t2.ready, true);
  assert.equal(networkFetches, fetchesBeforeCached, 'cached reload should not hit network');
  assert.equal(
    cachedEvents.some((e) => e.stage === 'Downloading'),
    false,
    `cached switch must never emit Downloading, got: ${JSON.stringify(cachedEvents)}`,
  );
  assert.equal(cachedEvents[cachedEvents.length - 1].stage, 'Starting');

  // 3. Lazy lex_hi.tsv fetch through memLoader works on demand and caches for subsequent calls
  const lhi = await t2.loader('lex_hi.tsv');
  assert.equal(lhi, 'namaste\tनमस्ते\n');
  assert.equal(networkFetches, fetchesBeforeCached + 1);
  assert.equal(requestedAssets.includes('lex_hi.tsv'), true);
});

test('loadModelProfile reports bytesTotal: 0 when Content-Length is omitted on all responses', async () => {
  const storage = createMockCacheStorage([]);
  const payload = new Uint8Array(100 * 1024).fill(3);

  const assets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lite/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
    ['lite/vocab.json', new TextEncoder().encode('{}')],
    ['lite/encoder.int8.onnx', payload],
    ['lite/decoder.int8.onnx', payload],
  ]);

  const events = [];
  await loadModelProfile({
    profile: 'lite',
    preferGguf: false,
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
    ['lite/config.json', [new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))]],
    ['lite/vocab.json', [new TextEncoder().encode('{}')]],
    ['lite/encoder.int8.onnx', [onnxChunk, onnxChunk]],
    ['lite/decoder.int8.onnx', [onnxChunk]],
  ]);

  const events = [];
  await loadModelProfile({
    profile: 'lite',
    preferGguf: false,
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
      'standard/config.json',
      new TextEncoder().encode(JSON.stringify({
        arch: 'seq2seq',
        keep: staleSubKeep,
        keep_tiers: { chat: staleSubChat, custom: ['subonly'] },
        hybrid: { snap_min: 15 },
      })),
    ],
    ['standard/vocab.json', new TextEncoder().encode('{}')],
    ['standard/encoder.int8.onnx', payload],
    ['standard/decoder.int8.onnx', payload],
  ]);

  let mergedCfg = null;
  await loadModelProfile({
    profile: 'standard',
    preferGguf: false,
    Transliterator: {
      async create({ loader }) {
        mergedCfg = JSON.parse(await loader('config.json'));
        return { ok: true };
      },
    },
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
      'lite/config.json',
      new TextEncoder().encode(JSON.stringify({
        arch: 'seq2seq',
        keep: subKeep,
        keep_tiers: { chat: subChat },
      })),
    ],
    ['lite/vocab.json', new TextEncoder().encode('{}')],
    ['lite/encoder.int8.onnx', payload],
    ['lite/decoder.int8.onnx', payload],
  ]);

  let mergedCfg = null;
  await loadModelProfile({
    profile: 'lite',
    preferGguf: false,
    Transliterator: {
      async create({ loader }) {
        mergedCfg = JSON.parse(await loader('config.json'));
        return { ok: true };
      },
    },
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

test('fetchModelAsset attaches asset and HTTP status metadata on network and HTTP errors', async () => {
  const storage = createMockCacheStorage([]);

  await assert.rejects(
    () => fetchModelAsset('standard/model.q8_0.gguf', {
      cacheStorage: storage,
      fetchImpl: async () => new Response('Not Found', { status: 404 }),
    }),
    (err) => {
      assert.equal(err.code, 'http');
      assert.equal(err.status, 404);
      assert.equal(err.asset, 'standard/model.q8_0.gguf');
      return true;
    },
  );

  await assert.rejects(
    () => fetchModelAsset('ctx.q8_0.gguf', {
      cacheStorage: storage,
      fetchImpl: async () => { throw new TypeError('Failed to fetch'); },
    }),
    (err) => {
      assert.equal(err.asset, 'ctx.q8_0.gguf');
      assert.equal(err.status, null);
      assert.equal(err.networkError, true);
      return true;
    },
  );
});

test('offline, network, and transient 5xx GGUF errors rethrow without blacklisting GGUF or calling getOrtFn', async () => {
  resetGgufUnavailable();
  const baseUrl = 'https://example.test/transient/';
  const ggufPayload = new Uint8Array(64 * 1024).fill(1);

  const baseAssets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['standard/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
    ['standard/vocab.json', new TextEncoder().encode('{}')],
    ['standard/model.q8_0.gguf', ggufPayload],
  ]);

  let ortCalls = 0;
  let ggufCalls = 0;
  let failureMode = 'network';

  const fetchImpl = async (url) => {
    const name = url.slice(baseUrl.length);
    if (name === 'standard/model.q8_0.gguf') {
      if (failureMode === 'network') throw new TypeError('Failed to fetch');
      if (failureMode === '503') return new Response('Service Unavailable', { status: 503 });
      if (failureMode === '502') return new Response('Bad Gateway', { status: 502 });
    }
    const bytes = baseAssets.get(name);
    if (!bytes) return new Response('Not Found', { status: 404 });
    return createChunkedResponse([bytes], { headers: { 'content-length': String(bytes.byteLength) } });
  };

  const runLoad = () => loadModelProfile({
    profile: 'standard',
    baseUrl,
    cacheStorage: createMockCacheStorage([]),
    getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
    getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
    Transliterator: { create: async ({ gguf, ort }) => ({ backend: gguf ? 'gguf' : (ort ? 'onnx' : 'none') }) },
    fetchImpl,
  });

  // 1. Network error during GGUF fetch
  await assert.rejects(runLoad, (err) => err.asset === 'standard/model.q8_0.gguf' && err.networkError === true);
  assert.equal(ortCalls, 0, 'network error must not call getOrtFn');

  // 2. Transient HTTP 503 during GGUF fetch
  failureMode = '503';
  await assert.rejects(runLoad, (err) => err.status === 503 && err.asset === 'standard/model.q8_0.gguf');
  assert.equal(ortCalls, 0, 'HTTP 503 must not call getOrtFn');

  // 3. Transient HTTP 502 during GGUF fetch
  failureMode = '502';
  await assert.rejects(runLoad, (err) => err.status === 502 && err.asset === 'standard/model.q8_0.gguf');
  assert.equal(ortCalls, 0, 'HTTP 502 must not call getOrtFn');

  // 4. Reconnect and retry: must still use GGUF and never call getOrtFn
  failureMode = 'ok';
  const res = await runLoad();
  assert.deepEqual(res, { backend: 'gguf' });
  assert.equal(ortCalls, 0, 'reconnected retry must stay on GGUF without calling getOrtFn');
  assert.equal(ggufCalls, 4);
});

test('HTTP 404 and 410 on .gguf assets fall back to ONNX, reset progress byte counters, and can be cleared by resetGgufUnavailable', async () => {
  for (const missingStatus of [404, 410]) {
    resetGgufUnavailable();
    const baseUrl = `https://example.test/missing-${missingStatus}/`;
    const storage = createMockCacheStorage([]);
    const lexBytes = new Uint8Array(200 * 1024).fill(1);
    const encBytes = new Uint8Array(120 * 1024).fill(2);
    const decBytes = new Uint8Array(80 * 1024).fill(3);

    const assets = new Map([
      ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
      ['lex_ne.tsv', lexBytes],
      ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
      ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
      ['standard/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
      ['standard/vocab.json', new TextEncoder().encode('{}')],
      ['standard/encoder.int8.onnx', encBytes],
      ['standard/decoder.int8.onnx', decBytes],
    ]);

    let ortCalls = 0;
    let ggufCalls = 0;
    let ggufAvailable = false;
    const events = [];

    const fetchImpl = async (url) => {
      const name = url.slice(baseUrl.length);
      if (name.endsWith('.gguf')) {
        if (!ggufAvailable) {
          // Delay slightly so sibling assets (e.g. lex_ne.tsv) download and dirty progress counters first.
          await new Promise((r) => setTimeout(r, 25));
          return new Response('Gone/Not Found', { status: missingStatus });
        }
        const ggufBytes = new Uint8Array(50 * 1024).fill(4);
        return createChunkedResponse([ggufBytes], { headers: { 'content-length': String(ggufBytes.byteLength) } });
      }
      const bytes = assets.get(name);
      if (!bytes) return new Response('Not Found', { status: 404 });
      return createChunkedResponse([bytes], { headers: { 'content-length': String(bytes.byteLength) } });
    };

    const res1 = await loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: storage,
      throttleMs: 0,
      throttleBytes: 1,
      getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator: { create: async ({ gguf, ort }) => ({ backend: gguf ? 'gguf' : (ort ? 'onnx' : 'none') }) },
      fetchImpl,
      onProgress: (ev) => events.push(ev),
    });

    assert.deepEqual(res1, { backend: 'onnx' });
    assert.equal(ortCalls, 1);
    assert.equal(ggufCalls, 1);

    // Verify byte counters were reset before ONNX fallback download started
    const resetIdx = events.findIndex((ev, idx) => idx > 0 && ev.stage === 'Loading' && ev.done === 0 && ev.bytesLoaded === 0 && ev.bytesTotal === 0);
    assert.ok(resetIdx > 0, `expected progress reset event on ONNX fallback (${missingStatus}), got: ${JSON.stringify(events)}`);

    const postResetDl = events.slice(resetIdx + 1).filter((ev) => ev.stage === 'Downloading');
    assert.ok(postResetDl.length > 0, 'expected Downloading events during ONNX fallback');
    const finalOnnxDl = postResetDl[postResetDl.length - 1];
    assert.equal(
      finalOnnxDl.bytesTotal,
      encBytes.byteLength + decBytes.byteLength,
      'ONNX fallback bytesTotal must not include pre-fallback GGUF/lex bytes',
    );
    assert.equal(
      finalOnnxDl.bytesLoaded,
      encBytes.byteLength + decBytes.byteLength,
      'ONNX fallback bytesLoaded must match ONNX files downloaded after reset',
    );

    // Without resetGgufUnavailable(), session blacklist skips GGUF even if GGUF becomes available
    ggufAvailable = true;
    const res2 = await loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: createMockCacheStorage([]),
      getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator: { create: async ({ gguf, ort }) => ({ backend: gguf ? 'gguf' : (ort ? 'onnx' : 'none') }) },
      fetchImpl,
    });
    assert.deepEqual(res2, { backend: 'onnx' });
    assert.equal(ggufCalls, 1, 'ggufUnavailable should skip getGgufFn until reset');

    // After resetGgufUnavailable() (e.g. clicking Retry), GGUF is attempted again and succeeds
    resetGgufUnavailable();
    const res3 = await loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: createMockCacheStorage([]),
      getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator: { create: async ({ gguf, ort }) => ({ backend: gguf ? 'gguf' : (ort ? 'onnx' : 'none') }) },
      fetchImpl,
    });
    assert.deepEqual(res3, { backend: 'gguf' });
    assert.equal(ggufCalls, 2);
  }
});

test('getGgufFn runtime incompatibility falls back to ONNX while network errors rethrow without calling getOrtFn', async () => {
  resetGgufUnavailable();
  const baseUrl = 'https://example.test/runtime-check/';
  const assets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['standard/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
    ['standard/vocab.json', new TextEncoder().encode('{}')],
    ['standard/encoder.int8.onnx', new Uint8Array([1, 2, 3])],
    ['standard/decoder.int8.onnx', new Uint8Array([4, 5, 6])],
  ]);

  const fetchImpl = async (url) => {
    const name = url.slice(baseUrl.length);
    const bytes = assets.get(name);
    if (!bytes) return new Response('Not Found', { status: 404 });
    return createChunkedResponse([bytes], { headers: { 'content-length': String(bytes.byteLength) } });
  };

  let ortCalls = 0;

  // 1. Network error inside getGgufFn must rethrow without calling getOrtFn
  await assert.rejects(
    () => loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: createMockCacheStorage([]),
      getGgufFn: async () => { throw new TypeError('Failed to fetch dynamically imported module'); },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator: { create: async () => ({ backend: 'onnx' }) },
      fetchImpl,
    }),
    /Failed to fetch/,
  );
  assert.equal(ortCalls, 0);

  // 2. Runtime incompatibility (WebAssembly.CompileError) falls back to ONNX
  const res = await loadModelProfile({
    profile: 'standard',
    baseUrl,
    cacheStorage: createMockCacheStorage([]),
    getGgufFn: async () => { throw new WebAssembly.CompileError('SIMD128 invalid opcode 0xfd'); },
    getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
    Transliterator: { create: async ({ gguf, ort }) => ({ backend: gguf ? 'gguf' : (ort ? 'onnx' : 'none') }) },
    fetchImpl,
  });
  assert.deepEqual(res, { backend: 'onnx' });
  assert.equal(ortCalls, 1);
  resetGgufUnavailable();
});

test('app.js Retry resets fallback state, error copy avoids ONNX/WebAssembly jargon, and Check view uses Model Size', async () => {
  const [appSrc, workerSrc, htmlSrc] = await Promise.all([
    readFile(new URL('../docs/app.js', import.meta.url), 'utf8'),
    readFile(new URL('../docs/js/worker.js', import.meta.url), 'utf8'),
    readFile(new URL('../docs/index.html', import.meta.url), 'utf8'),
  ]);

  assert.match(appSrc, /resetGgufUnavailable/);
  assert.match(appSrc, /retry:\s*\(\)\s*=>\s*loadModel\(undefined,\s*\{\s*resetFallback:\s*true\s*\}\)/);
  assert.match(workerSrc, /if\s*\(job\.resetFallback\)\s*resetGgufUnavailable\(\)/);

  const copyMatch = appSrc.match(/const copy = \{([\s\S]*?)\}\[category\];/);
  assert.ok(copyMatch, 'classifyLoadError copy block should exist');
  const copyStrings = [...copyMatch[1].matchAll(/(?:pill|title|cause):\s*'([^']*)'/g)].map((m) => m[1]);
  assert.equal(copyStrings.length, 12, 'expected pill/title/cause for all 4 error categories');
  for (const text of copyStrings) {
    assert.equal(/ONNX|CDN|WebAssembly|WASM/i.test(text), false, `user-facing error copy must not expose jargon: ${text}`);
  }

  assert.equal(htmlSrc.includes('ONNX INT8 WASM'), false, 'Check view subtitle must not mention ONNX INT8 WASM');
  assert.equal(htmlSrc.includes('<th>ONNX Size</th>'), false, 'Check view table must not label column ONNX Size');
  assert.match(htmlSrc, /<th>Model Size<\/th>/);
  assert.match(htmlSrc, /All models run 100% locally in your browser/);
});

test('Transliterator.create GGUF OOM or parse failure evicts cached .gguf assets, marks ggufUnavailable, and falls back to ONNX', async () => {
  const failureCases = [
    new Error('WASM OOM allocating GGUF buffer'),
    new Error('GGUF Seq2Seq load failed: corrupt header'),
    new Error('GGUF CtxScorer load failed: invalid magic'),
  ];

  for (let i = 0; i < failureCases.length; i++) {
    resetGgufUnavailable();
    const failureErr = failureCases[i];
    const baseUrl = `https://example.test/gguf-oom-${i}/`;
    const storage = createMockCacheStorage([]);
    const ggufModelBytes = new Uint8Array(16 * 1024).fill(1);
    const ggufCtxBytes = new Uint8Array(8 * 1024).fill(2);
    const encBytes = new Uint8Array(24 * 1024).fill(3);
    const decBytes = new Uint8Array(20 * 1024).fill(4);
    const ctxOnnxBytes = new Uint8Array(12 * 1024).fill(5);

    const assets = new Map([
      ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: true }))],
      ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
      ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
      ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
      ['ctx_vocab.txt', new TextEncoder().encode('म\nनेपाल\n')],
      ['ctx.q8_0.gguf', ggufCtxBytes],
      ['ctx.int8.onnx', ctxOnnxBytes],
      ['standard/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
      ['standard/vocab.json', new TextEncoder().encode('{}')],
      ['standard/model.q8_0.gguf', ggufModelBytes],
      ['standard/encoder.int8.onnx', encBytes],
      ['standard/decoder.int8.onnx', decBytes],
    ]);

    let ggufCalls = 0;
    let ortCalls = 0;
    const createCalls = [];

    const fetchImpl = async (url) => {
      const name = url.slice(baseUrl.length);
      const bytes = assets.get(name);
      if (!bytes) return new Response('Not Found', { status: 404 });
      return createChunkedResponse([bytes], { headers: { 'content-length': String(bytes.byteLength) } });
    };

    const Transliterator = {
      async create({ ort, gguf, loader }) {
        createCalls.push({ hasGguf: Boolean(gguf), hasOrt: Boolean(ort) });
        if (gguf) {
          await loader('model.q8_0.gguf');
          await loader('ctx.q8_0.gguf');
          throw failureErr;
        }
        const enc = await loader('encoder.int8.onnx');
        const dec = await loader('decoder.int8.onnx');
        const ctx = await loader('ctx.int8.onnx');
        assert.equal(enc.byteLength, encBytes.byteLength);
        assert.equal(dec.byteLength, decBytes.byteLength);
        assert.equal(ctx.byteLength, ctxOnnxBytes.byteLength);
        return { backend: 'onnx' };
      },
    };

    const res = await loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: storage,
      getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator,
      fetchImpl,
    });

    assert.deepEqual(res, { backend: 'onnx' });
    assert.equal(ggufCalls, 1);
    assert.equal(ortCalls, 1);
    assert.deepEqual(createCalls, [
      { hasGguf: true, hasOrt: false },
      { hasGguf: false, hasOrt: true },
    ]);

    // Both cached .gguf entries must be evicted from MODEL_CACHE while non-GGUF assets remain cached
    const modelCacheMap = storage.stores.get(MODEL_CACHE);
    assert.equal(modelCacheMap.has(`${baseUrl}standard/model.q8_0.gguf`), false, 'model.q8_0.gguf must be evicted from cache');
    assert.equal(modelCacheMap.has(`${baseUrl}ctx.q8_0.gguf`), false, 'ctx.q8_0.gguf must be evicted from cache');
    assert.equal(modelCacheMap.has(`${baseUrl}standard/encoder.int8.onnx`), true, 'ONNX encoder should be cached');
    assert.equal(modelCacheMap.has(`${baseUrl}lex_ne.tsv`), true, 'lexicon should remain cached');

    // Subsequent load skips GGUF because ggufUnavailable was marked
    const res2 = await loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: storage,
      getGgufFn: async () => { ggufCalls++; return { runtime: 'gguf' }; },
      getOrtFn: async () => { ortCalls++; return { runtime: 'ort' }; },
      Transliterator,
      fetchImpl,
    });
    assert.deepEqual(res2, { backend: 'onnx' });
    assert.equal(ggufCalls, 1, 'ggufUnavailable must prevent retrying GGUF until reset');
  }
  resetGgufUnavailable();
});

test('Transliterator.create throws tagged wasm error when both GGUF and ONNX fallback fail', async () => {
  resetGgufUnavailable();
  const baseUrl = 'https://example.test/both-fail/';
  const storage = createMockCacheStorage([]);
  const assets = new Map([
    ['config.json', new TextEncoder().encode(JSON.stringify({ ctx: false }))],
    ['lex_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['lex_hi.tsv', new TextEncoder().encode('a\tअ\n')],
    ['direct_ne.tsv', new TextEncoder().encode('a\tअ\n')],
    ['standard/config.json', new TextEncoder().encode(JSON.stringify({ arch: 'seq2seq' }))],
    ['standard/vocab.json', new TextEncoder().encode('{}')],
    ['standard/model.q8_0.gguf', new Uint8Array([1, 2, 3])],
    ['standard/encoder.int8.onnx', new Uint8Array([4, 5, 6])],
    ['standard/decoder.int8.onnx', new Uint8Array([7, 8, 9])],
  ]);

  await assert.rejects(
    () => loadModelProfile({
      profile: 'standard',
      baseUrl,
      cacheStorage: storage,
      getGgufFn: async () => ({ runtime: 'gguf' }),
      getOrtFn: async () => ({ runtime: 'ort' }),
      Transliterator: {
        async create({ gguf }) {
          throw new Error(gguf ? 'WASM OOM allocating GGUF buffer' : 'ONNX session init failed');
        },
      },
      fetchImpl: async (url) => {
        const bytes = assets.get(url.slice(baseUrl.length));
        return createChunkedResponse([bytes], { headers: { 'content-length': String(bytes.byteLength) } });
      },
    }),
    (err) => err.code === 'wasm' && /ONNX session init failed/.test(err.message),
  );
  resetGgufUnavailable();
});

test('MODEL_BASE_URL points to Hugging Face and models.js resolves standard/lite and legacy aliases', async () => {
  assert.equal(MODEL_BASE_URL, 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/');
  const { DEFAULT_ENGINE, getModel, resolveEngine } = await import('../docs/js/models.js');
  assert.equal(DEFAULT_ENGINE, 'standard');
  assert.equal(getModel('standard').id, 'standard');
  assert.equal(getModel('lite').id, 'lite');
  assert.equal(getModel('v11').id, 'standard');
  assert.equal(getModel('v11_tiny').id, 'lite');
  assert.equal(resolveEngine('v11'), 'standard');
  assert.equal(resolveEngine('v11_tiny'), 'lite');
  assert.equal(resolveEngine('unknown'), 'standard');
});
