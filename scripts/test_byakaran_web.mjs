import test from 'node:test';
import assert from 'node:assert/strict';
import { access, readFile } from 'node:fs/promises';
import { constants as fsConstants } from 'node:fs';
import {
  BYAKARAN_BASE_URL,
  BYAKARAN_CACHE,
  BYAKARAN_MODEL_FILE,
  BYAKARAN_TOKENIZER_FILE,
  BYAKARAN_VERSION,
  loadByakaranAssets,
  openByakaranCache,
} from '../docs/js/model-loader.js';
import {
  BYAKARAN_MODEL,
  BYAKARAN_PRESETS,
  resolveByakaranPreset,
} from '../docs/js/models.js';
import {
  ByakaranSession,
  correctWithFallback,
} from '../docs/js/byakaran-session.js';
import {
  BYAKARAN_SAMPLES,
  computeWordDiff,
} from '../docs/js/byakaran-page.js';

function createMockCacheStorage(initialKeys = []) {
  const stores = new Map(initialKeys.map((k) => [k, new Map()]));
  const deleted = [];
  return {
    stores,
    deleted,
    async open(name) {
      if (!stores.has(name)) stores.set(name, new Map());
      const map = stores.get(name);
      return {
        async match(url) {
          const entry = map.get(url);
          if (!entry) return undefined;
          return new Response(entry.bytes.slice(), { headers: entry.headers });
        },
        async put(url, response) {
          const buf = new Uint8Array(await response.arrayBuffer());
          map.set(url, { bytes: buf, headers: Object.fromEntries(response.headers.entries()) });
        },
        async delete(url) {
          return map.delete(typeof url === 'string' ? url : url?.url);
        },
      };
    },
    async keys() { return [...stores.keys()]; },
    async delete(name) { deleted.push(name); return stores.delete(name); },
  };
}

function createChunkedResponse(chunks, { headers = {}, status = 200 } = {}) {
  const body = new ReadableStream({
    async start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(chunk);
        await new Promise((r) => setTimeout(r, 2));
      }
      controller.close();
    },
  });
  return new Response(body, { status, headers });
}

test('Byakaran v0.1 constants point to public Hugging Face URLs and 4 calibrated presets', async () => {
  const expectedBase = 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/';
  assert.equal(BYAKARAN_VERSION, 'v0.1');
  assert.equal(BYAKARAN_CACHE, 'tlm-byakaran-v0.1-r2');
  assert.equal(BYAKARAN_BASE_URL, expectedBase);
  assert.equal(BYAKARAN_MODEL_FILE, 'byakaran_v0.1_q4_b128_embq8.byk4');
  assert.equal(BYAKARAN_TOKENIZER_FILE, 'tokenizer.json');
  assert.equal(BYAKARAN_MODEL.baseUrl, expectedBase);
  assert.equal(BYAKARAN_MODEL.sizeBytes, 44315456);
  assert.equal(BYAKARAN_MODEL.tokenizerSizeBytes, 2551655);
  assert.equal(BYAKARAN_MODEL.modelSha256, '491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c');
  assert.deepEqual(
    BYAKARAN_PRESETS.map((p) => p.id),
    ['balanced', 'high_prec_95', 'ultra_safe_97', 'max_recall'],
  );
  assert.equal(resolveByakaranPreset('high_prec_95'), 'high_prec_95');
  assert.equal(resolveByakaranPreset('max_recall'), 'max_recall');
  assert.equal(resolveByakaranPreset('strict_95'), 'high_prec_95');
  assert.equal(resolveByakaranPreset('high_prec_90'), 'high_prec_95');
  assert.equal(resolveByakaranPreset('max_safe_98'), 'ultra_safe_97');
  assert.equal(resolveByakaranPreset('unknown'), 'balanced');

  const npmIndexSrc = await readFile(new URL('../packages/tlm-nepali/src/index.js', import.meta.url), 'utf8');
  assert.match(npmIndexSrc, /export const BYAKARAN_ASSETS = Object\.freeze\(/);
  assert.ok(npmIndexSrc.includes(expectedBase));
  assert.ok(npmIndexSrc.includes('byakaran_v0.1_q4_b128_embq8.byk4'));
  assert.ok(npmIndexSrc.includes('491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c'));
});

test('loadByakaranAssets downloads .byk4 + tokenizer.json with progress, caches in Cache API, and serves cache hits offline', async () => {
  const storage = createMockCacheStorage([
    'tlm-shell-1.7.2',
    'tlm-models-v2.0',
    'tlm-byakaran-v0.0',
  ]);
  const modelChunkA = new Uint8Array(64 * 1024).fill(0x42);
  const modelChunkB = new Uint8Array(32 * 1024).fill(0x59);
  const tokStr = '{"model":{"type":"Unigram","vocab":[]}}';
  const tokBytes = new TextEncoder().encode(tokStr);

  let fetches = 0;
  const fetchImpl = async (url) => {
    fetches++;
    if (url === `${BYAKARAN_BASE_URL}${BYAKARAN_MODEL_FILE}`) {
      return createChunkedResponse([modelChunkA, modelChunkB], {
        headers: { 'content-length': String(modelChunkA.byteLength + modelChunkB.byteLength) },
      });
    }
    if (url === `${BYAKARAN_BASE_URL}${BYAKARAN_TOKENIZER_FILE}`) {
      return createChunkedResponse([tokBytes], {
        headers: { 'content-length': String(tokBytes.byteLength) },
      });
    }
    return new Response('Not Found', { status: 404 });
  };

  const events = [];
  const res1 = await loadByakaranAssets({
    fetchImpl,
    cacheStorage: storage,
    throttleMs: 0,
    throttleBytes: 16 * 1024,
    onProgress: (ev) => events.push(ev),
  });

  assert.equal(fetches, 2);
  assert.equal(res1.version, 'v0.1');
  assert.ok(res1.modelBytes instanceof Uint8Array);
  assert.equal(res1.modelBytes.byteLength, modelChunkA.byteLength + modelChunkB.byteLength);
  assert.equal(res1.tokenizerJson, tokStr);
  assert.ok(events.some((e) => e.stage === 'Downloading' && e.bytesLoaded > 0 && e.bytesTotal > 0));
  assert.equal(events[events.length - 1].stage, 'Starting');

  // Old tlm-byakaran-* cache pruned while tlm-shell-* and tlm-models-* remain untouched.
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(storage.deleted, ['tlm-byakaran-v0.0']);
  assert.equal(storage.stores.has('tlm-shell-1.7.2'), true);
  assert.equal(storage.stores.has('tlm-models-v2.0'), true);
  assert.equal(storage.stores.has(BYAKARAN_CACHE), true);

  // Second load works completely offline from Cache API without calling fetchImpl.
  const res2 = await loadByakaranAssets({
    fetchImpl: async () => { throw new Error('offline'); },
    cacheStorage: storage,
  });
  assert.equal(res2.modelBytes.byteLength, res1.modelBytes.byteLength);
  assert.equal(res2.tokenizerJson, tokStr);

  // openByakaranCache handles null storage gracefully.
  assert.equal(await openByakaranCache(null), null);
});

test('ByakaranSession.load wires WasmByakaran and correctWithFallback falls back cleanly to rule-based fix', async () => {
  const storage = createMockCacheStorage([]);
  const fakeByk4 = new Uint8Array([0x42, 0x59, 0x4b, 0x34, 1, 2, 3, 4]);
  const fakeTok = '{"model":{"type":"Unigram"}}';
  const calls = [];
  let freed = false;

  class MockWasmByakaran {
    constructor(bytes) {
      this.bytes = bytes;
      this.tok = null;
    }
    format_version() {
      return 2;
    }
    load_tokenizer_json(raw) {
      this.tok = raw;
    }
    presets_json() {
      return JSON.stringify(['balanced', 'max_recall', 'high_prec_95', 'ultra_safe_97']);
    }
    correct_text_json(text, preset, passes, applyGuard, verifyWordDiffs, minErr, minMargin, maxCopy, sentThresh, spanMargin) {
      calls.push({ text, preset, passes, applyGuard, verifyWordDiffs, sentThresh, spanMargin });
      return JSON.stringify({
        text: text.replace('फुल', 'फूल'),
        early_exit: false,
        passes_run: passes,
      });
    }
    free() {
      freed = true;
    }
  }

  const session = await ByakaranSession.load({
    cacheStorage: storage,
    wasmModule: { WasmByakaran: MockWasmByakaran },
    fetchImpl: async (url) => {
      if (url.endsWith('.byk4')) return new Response(fakeByk4, { status: 200 });
      return new Response(fakeTok, { status: 200 });
    },
  });

  assert.equal(session.formatVersion(), 2);
  assert.deepEqual(session.presets(), ['balanced', 'max_recall', 'high_prec_95', 'ultra_safe_97']);

  // Neural path when session is loaded (legacy strict_95 adapts cleanly to high_prec_95)
  const neural = await correctWithFallback({
    text: 'यो फुल धेरै राम्रो छ ।',
    session,
    preset: 'strict_95',
    sentThreshold: 0.4,
    spanMargin: 2.0,
    fallbackFix: () => 'fallback-should-not-run',
  });
  assert.equal(neural.engine, 'byakaran-v0.1');
  assert.equal(neural.text, 'यो फूल धेरै राम्रो छ ।');
  assert.equal(neural.changed, true);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].preset, 'high_prec_95');
  assert.equal(calls[0].sentThresh, 0.4);
  assert.equal(calls[0].spanMargin, 2.0);

  // Zero-downtime v1 compatibility: v2 UI preset high_prec_95 adapts to strict_95 on a v1 model
  const v1Calls = [];
  const v1Session = new ByakaranSession({
    format_version: () => 1,
    presets_json: () => JSON.stringify(['balanced', 'high_prec_90', 'strict_95', 'ultra_safe_97', 'max_safe_98']),
    correct_text_json: (text, preset) => {
      v1Calls.push(preset);
      return JSON.stringify({ text, early_exit: true, passes_run: 0 });
    },
  });
  assert.equal(v1Session.formatVersion(), 1);
  v1Session.correctText('म घर जान्छु ।', { preset: 'high_prec_95' });
  v1Session.correctText('म घर जान्छु ।', { preset: 'max_recall' });
  assert.deepEqual(v1Calls, ['strict_95', 'balanced']);

  // Graceful fallback when session is not loaded (e.g. offline / opt-in disabled)
  const fallback = await correctWithFallback({
    text: 'नेपाल को राजधानी |',
    session: null,
    fallbackFix: (s) => s.replace('नेपाल को', 'नेपालको').replace('|', '।'),
  });
  assert.equal(fallback.engine, 'rules');
  assert.equal(fallback.text, 'नेपालको राजधानी ।');
  assert.equal(fallback.changed, true);

  // Graceful fallback when neural session throws
  session.dispose();
  assert.equal(freed, true);
  const afterDispose = await correctWithFallback({
    text: 'नेपाल को राजधानी',
    session,
    fallbackFix: (s) => s.replace('नेपाल को', 'नेपालको'),
  });
  assert.equal(afterDispose.engine, 'rules');
  assert.equal(afterDispose.text, 'नेपालको राजधानी');
});

test('Standalone Byakaran v0.1 Try-It page provides homograph samples and word-level diff', async () => {
  const sampleTexts = BYAKARAN_SAMPLES.map((s) => s.text);
  assert.ok(sampleTexts.includes('कहाँ जना लाग्नुभएको हो?'));
  assert.ok(sampleTexts.includes('त्यहाँ पाँच जान मानिसहरू आएका थिए।'));
  assert.ok(sampleTexts.includes('आज धेरै पनि परिरहेको छ।'));
  assert.ok(sampleTexts.includes('म पानी बजार जान्छु।'));
  assert.ok(sampleTexts.includes('परीक्षाको परिमाण राम्रो आयो ।'));
  assert.ok(sampleTexts.includes('सरकार ले नया नीति लागु गरेको छन ।'));

  const diff = computeWordDiff('कहाँ जना लाग्नुभएको हो?', 'कहाँ जान लाग्नुभएको हो?');
  assert.deepEqual(diff, [
    { type: 'same', text: 'कहाँ' },
    { type: 'del', text: 'जना' },
    { type: 'ins', text: 'जान' },
    { type: 'same', text: 'लाग्नुभएको' },
    { type: 'same', text: 'हो?' },
  ]);

  const html = await readFile(new URL('../docs/byakaran.html', import.meta.url), 'utf8');
  assert.ok(html.includes('Byakaran v0.1'));
  assert.ok(html.includes('js/byakaran-page.js'));
});

test('Public hygiene: Byakaran v0.1 manifests, scripts, and web files contain zero private/internal or v0.2 references', async () => {
  const files = [
    'scripts/byakaran-v0.1-manifest.json',
    'scripts/build_byakaran_wasm.sh',
    'desktop/scripts/fetch-byakaran.sh',
    'docs/byakaran.html',
    'docs/js/byakaran-page.js',
    'docs/js/models.js',
    'docs/js/model-loader.js',
    'docs/js/byakaran-session.js',
    'docs/js/worker.js',
    'docs/sw.js',
    'packages/tlm-nepali/src/index.js',
  ];
  const forbidden = /modelscope|byakaran-lm-v2|stage-?[23]|model soup|soup_alpha|\blora\b|\bties\b|c100_t20_l40|--dev\b|\bv0\.2\b|\bv02\b/i;
  for (const rel of files) {
    const content = await readFile(new URL(`../${rel}`, import.meta.url), 'utf8');
    const match = content.match(forbidden);
    assert.equal(match, null, `${rel} must not contain private/internal reference: ${match?.[0]}`);
  }
});

test('Compiled docs/wasm/tlm_byakaran bundle initializes cleanly and is precached in docs/sw.js', async () => {
  const swSrc = await readFile(new URL('../docs/sw.js', import.meta.url), 'utf8');
  assert.ok(swSrc.includes("'byakaran.html'"), 'docs/sw.js must precache byakaran.html');
  assert.ok(swSrc.includes("'js/byakaran-page.js'"), 'docs/sw.js must precache js/byakaran-page.js');
  assert.ok(swSrc.includes("'wasm/tlm_byakaran.js'"), 'docs/sw.js must precache wasm/tlm_byakaran.js');
  assert.ok(swSrc.includes("'wasm/tlm_byakaran_bg.wasm'"), 'docs/sw.js must precache wasm/tlm_byakaran_bg.wasm');

  const wasmUrl = new URL('../docs/wasm/tlm_byakaran_bg.wasm', import.meta.url);
  const wasmBytes = await readFile(wasmUrl);
  assert.ok(wasmBytes.byteLength > 10_000, 'tlm_byakaran_bg.wasm must be a non-trivial compiled WASM binary');

  const mod = await import('../docs/wasm/tlm_byakaran.js');
  await mod.default({ module_or_path: wasmBytes });
  assert.equal(typeof mod.WasmByakaran, 'function');
  assert.equal(typeof mod.wasm_byakaran_guard, 'function');
  assert.equal(typeof mod.wasm_verify_word_diffs, 'function');

  // Verify pure-WASM helpers without model weights
  assert.equal(mod.wasm_byakaran_guard('यो फूल राम्रो छ ।'), 'यो फूल राम्रो छ ।');
  const diffReport = JSON.parse(mod.wasm_verify_word_diffs('यो फुल धेरै राम्रो छ ।', 'यो फूल धेरै राम्रो छ ।', null));
  assert.equal(diffReport.verified_text, 'यो फूल धेरै राम्रो छ ।');

  // End-to-end neural check when local model + tokenizer files are available
  const modelPath = process.env.BYAKARAN_MODEL_PATH || '/tmp/byakaran-e2e/byakaran_v0.1_q4_b128_embq8.byk4';
  const tokPath = process.env.BYAKARAN_TOKENIZER_PATH || '/tmp/byakaran-e2e/byakaran_v0.1_tokenizer.json';
  const hasModel = await access(modelPath, fsConstants.R_OK).then(() => true).catch(() => false);
  const hasTok = await access(tokPath, fsConstants.R_OK).then(() => true).catch(() => false);
  if (hasModel && hasTok) {
    const modelBytes = new Uint8Array(await readFile(modelPath));
    const tokJson = await readFile(tokPath, 'utf8');
    const storage = createMockCacheStorage([]);
    const session = await ByakaranSession.load({
      cacheStorage: storage,
      wasmModule: mod,
      fetchImpl: async (url) => {
        if (url.endsWith('.byk4')) return new Response(modelBytes, { status: 200 });
        return new Response(tokJson, { status: 200 });
      },
    });
    try {
      const fixed = await correctWithFallback({
        text: 'यो फुल धेरै राम्रो छ ।',
        session,
        preset: 'balanced',
      });
      assert.equal(fixed.engine, 'byakaran-v0.1');
      assert.equal(fixed.text, 'यो फूल धेरै राम्रो छ ।');
      assert.equal(fixed.changed, true);

      const clean = await correctWithFallback({
        text: 'यो फूल धेरै राम्रो छ ।',
        session,
        preset: 'balanced',
      });
      assert.equal(clean.engine, 'byakaran-v0.1');
      assert.equal(clean.text, 'यो फूल धेरै राम्रो छ ।');
      assert.equal(clean.changed, false);
    } finally {
      session.dispose();
    }
  }
});
