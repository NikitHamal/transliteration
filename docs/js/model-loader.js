export const ORT_URL = 'https://cdn.jsdelivr.net/npm/onnxruntime-web@1.20.1/dist/';
export const MODEL_BASE_URL = 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/';
export const BYAKARAN_BASE_URL = 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/';
export const BYAKARAN_MODEL_FILE = 'byakaran_v0.1_q4_b128_embq8.byk4';
export const BYAKARAN_TOKENIZER_FILE = 'tokenizer.json';
// Model files are immutable per release. Bump MODEL_VERSION when they change.
export const MODEL_VERSION = 'models-v2.0';
export const MODEL_CACHE = `tlm-${MODEL_VERSION}`;
export const LEX_INDEX_CACHE = `tlm-lex-index-${MODEL_VERSION}`;
export const BYAKARAN_VERSION = 'v0.1';
export const BYAKARAN_CACHE = `tlm-byakaran-${BYAKARAN_VERSION}-r2`;

const DEFAULT_THROTTLE_MS = 100;
const DEFAULT_THROTTLE_BYTES = 64 * 1024;

let ortPromise = null;
let cachePromise = null;
let byakaranCachePromise = null;

export function taggedError(code, message, detail, meta) {
  const err = new Error(message);
  err.code = code;
  if (detail) err.detail = detail;
  if (meta && typeof meta === 'object') Object.assign(err, meta);
  return err;
}

export const isOffline = () => typeof navigator !== 'undefined' && navigator.onLine === false;

export async function getOrt() {
  if (!ortPromise) {
    ortPromise = import(ORT_URL + 'ort.wasm.min.mjs').then((m) => {
      const ort = m.default && m.default.InferenceSession ? m.default : m;
      ort.env.wasm.wasmPaths = ORT_URL;
      ort.env.wasm.numThreads = 1;
      return ort;
    }).catch((e) => {
      ortPromise = null;
      const raw = String((e && e.message) || e);
      throw taggedError(isOffline() ? 'offline' : 'cdn', raw, `CDN import failed (${ORT_URL}ort.wasm.min.mjs): ${raw}`);
    });
  }
  return ortPromise;
}

let ggufPromise = null;
const ggufUnavailable = new Set();

export function resetGgufUnavailable() {
  ggufUnavailable.clear();
}

function isMissingGgufAssetError(err) {
  if (!err || typeof err !== 'object') return false;
  const status = err.status;
  const asset = typeof err.asset === 'string' ? err.asset : '';
  return (status === 404 || status === 410) && asset.endsWith('.gguf');
}

function isNetworkOrTransientError(err) {
  if (isOffline()) return true;
  if (!err) return false;
  if (err.code === 'offline' || err.networkError) return true;
  if (typeof err.status === 'number' && err.status >= 500) return true;
  const raw = String((err && err.message) || err);
  return /failed to fetch|networkerror|network error|load failed|err_internet_disconnected|fetch failed|econnrefused|enotfound|etimedout|timeout|timed out|dynamically imported module|http\s+5\d\d/i.test(raw);
}

function isGgufRuntimeIncompatibleError(err) {
  if (!err || isNetworkOrTransientError(err)) return false;
  if (
    typeof WebAssembly !== 'undefined' && (
      err instanceof WebAssembly.CompileError
      || err instanceof WebAssembly.LinkError
      || err instanceof WebAssembly.RuntimeError
    )
  ) {
    return true;
  }
  const code = err.code;
  if (code === 'wasm' || code === 'unsupported' || code === 'incompatible') return true;
  const name = String(err.name || '');
  if (name === 'CompileError' || name === 'LinkError' || name === 'RuntimeError') return true;
  const raw = String((err && err.message) || err);
  return /webassembly|wasm|simd|unsupported|not supported|incompatible|magic word|invalid opcode|compile/i.test(raw);
}

export async function getGguf() {
  if (!ggufPromise) {
    ggufPromise = import('./gguf-session.js').then(async (m) => {
      await m.initTlmWasm();
      return m;
    }).catch((e) => {
      ggufPromise = null;
      throw e;
    });
  }
  return ggufPromise;
}

function pruneOldModelCaches(storage) {
  return storage.keys()
    .then((ks) => Promise.all(
      ks
        .filter((k) => (k.startsWith('tlm-models-') && k !== MODEL_CACHE)
          || (k.startsWith('tlm-lex-index-') && k !== LEX_INDEX_CACHE))
        .map((k) => storage.delete(k)),
    ))
    .catch(() => {});
}

async function evictCachedGgufAssets(cachePromise, ggufFiles, baseUrl) {
  try {
    const cache = await cachePromise;
    if (!cache || typeof cache.delete !== 'function') return;
    const urls = new Set(ggufFiles.map((name) => new URL(name, baseUrl).href));
    if (typeof cache.keys === 'function') {
      const reqs = await cache.keys().catch(() => []);
      for (const req of reqs) {
        const reqUrl = typeof req === 'string' ? req : req?.url;
        if (reqUrl && reqUrl.endsWith('.gguf')) urls.add(reqUrl);
      }
    }
    await Promise.all([...urls].map((u) => cache.delete(u).catch(() => false)));
  } catch { /* ignore cache eviction errors */ }
}

export function openCache(cacheStorage) {
  if (cacheStorage !== undefined) {
    if (!cacheStorage) return Promise.resolve(null);
    const opened = cacheStorage.open(MODEL_CACHE).catch(() => null);
    pruneOldModelCaches(cacheStorage);
    return opened;
  }
  if (!cachePromise) {
    const storage = typeof caches !== 'undefined' ? caches : null;
    if (!storage) {
      cachePromise = Promise.resolve(null);
    } else {
      cachePromise = storage.open(MODEL_CACHE).catch(() => null);
      pruneOldModelCaches(storage);
    }
  }
  return cachePromise;
}

export async function fetchModelAsset(name, {
  baseUrl = MODEL_BASE_URL,
  cachePromise: customCachePromise,
  cacheStorage,
  fetchImpl = fetch,
  onNetworkStart,
  onChunk,
} = {}) {
  const url = new URL(name, baseUrl).href;
  const bin = name.endsWith('.onnx') || name.endsWith('.gguf') || name.endsWith('.bin') || name.endsWith('.clm1') || name.endsWith('.byk4');
  const read = async (r) => (bin ? new Uint8Array(await r.arrayBuffer()) : await r.text());

  const cache = customCachePromise !== undefined
    ? await customCachePromise
    : await openCache(cacheStorage);

  if (cache) {
    try {
      const hit = await cache.match(url);
      if (hit) return read(hit);
    } catch { /* fall through to network */ }
  }

  let r;
  try {
    r = await fetchImpl(url);
  } catch (e) {
    const raw = String((e && e.message) || e);
    throw taggedError(
      isOffline() ? 'offline' : 'http',
      `Network error ${name}: ${raw}`,
      `GET ${url} failed: ${raw}`,
      { asset: name, status: null, networkError: true },
    );
  }
  if (!r.ok) {
    throw taggedError(
      'http',
      `HTTP ${r.status} ${name}`,
      `GET ${url} returned HTTP ${r.status}`,
      { asset: name, status: r.status },
    );
  }

  let cachePutPromise = null;
  if (cache && typeof r.clone === 'function') {
    try {
      const cloned = r.clone();
      cachePutPromise = Promise.resolve()
        .then(() => cache.put(url, cloned))
        .catch(() => { /* quota or blocked */ });
    } catch { /* clone unsupported or blocked */ }
  }

  const contentLengthHeader = r.headers && typeof r.headers.get === 'function'
    ? r.headers.get('content-length')
    : null;
  const contentEncoding = r.headers && typeof r.headers.get === 'function'
    ? r.headers.get('content-encoding')
    : null;
  const isEncoded = Boolean(contentEncoding && contentEncoding.toLowerCase() !== 'identity');
  const parsedLength = contentLengthHeader ? Number(contentLengthHeader) : 0;
  const contentLength = (!isEncoded && Number.isFinite(parsedLength) && parsedLength > 0) ? parsedLength : 0;

  if (onNetworkStart) onNetworkStart(contentLength);

  let data;
  if (r.body && typeof r.body.getReader === 'function') {
    const reader = r.body.getReader();
    const chunks = [];
    let received = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value && value.byteLength) {
          const chunk = value instanceof Uint8Array
            ? value
            : new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
          chunks.push(chunk);
          received += chunk.byteLength;
          if (onChunk) onChunk(chunk.byteLength);
        }
      }
    } finally {
      if (typeof reader.releaseLock === 'function') {
        try { reader.releaseLock(); } catch { /* ignore */ }
      }
    }
    const merged = new Uint8Array(received);
    let offset = 0;
    for (const chunk of chunks) {
      merged.set(chunk, offset);
      offset += chunk.byteLength;
    }
    data = bin ? merged : new TextDecoder().decode(merged);
  } else {
    data = await read(r);
    const byteLength = bin ? data.byteLength : new TextEncoder().encode(data).byteLength;
    if (onChunk && byteLength > 0) onChunk(byteLength);
  }

  if (cachePutPromise) await cachePutPromise;
  return data;
}

export async function loadModelProfile({
  profile,
  Transliterator,
  chatKeep = true,
  isCanceled = () => false,
  onProgress,
  getOrtFn = getOrt,
  getGgufFn = getGguf,
  preferGguf = true,
  fetchImpl = fetch,
  cacheStorage,
  baseUrl = MODEL_BASE_URL,
  throttleMs = DEFAULT_THROTTLE_MS,
  throttleBytes = DEFAULT_THROTTLE_BYTES,
  nowFn = () => (typeof performance !== 'undefined' ? performance.now() : Date.now()),
} = {}) {
  const sharedCachePromise = openCache(cacheStorage);
  const progress = {
    fromNetwork: 0,
    done: 0,
    total: 1,
    bytesLoaded: 0,
    knownBytesTotal: 0,
    unknownBytesLoaded: 0,
    lastEmitAt: -Infinity,
    lastEmitBytes: 0,
  };

  const emitProgress = (stage, force = false) => {
    if (!onProgress || isCanceled()) return;
    const now = nowFn();
    if (
      !force
      && (now - progress.lastEmitAt < throttleMs)
      && (progress.bytesLoaded - progress.lastEmitBytes < throttleBytes)
    ) {
      return;
    }
    progress.lastEmitAt = now;
    progress.lastEmitBytes = progress.bytesLoaded;
    const bytesTotal = progress.knownBytesTotal > 0
      ? progress.knownBytesTotal + progress.unknownBytesLoaded
      : 0;
    onProgress({
      stage,
      done: progress.done,
      total: progress.total,
      bytesLoaded: progress.bytesLoaded,
      bytesTotal,
    });
  };

  let progressPhase = 0;
  const resetProgress = (total) => {
    progressPhase++;
    progress.fromNetwork = 0;
    progress.done = 0;
    progress.total = total;
    progress.bytesLoaded = 0;
    progress.knownBytesTotal = 0;
    progress.unknownBytesLoaded = 0;
    progress.lastEmitAt = -Infinity;
    progress.lastEmitBytes = 0;
  };

  const fetchTracked = (name) => {
    const phase = progressPhase;
    let hasKnownLength = false;
    return fetchModelAsset(name, {
      baseUrl,
      cachePromise: sharedCachePromise,
      fetchImpl,
      onNetworkStart: (contentLength) => {
        if (phase !== progressPhase) return;
        progress.fromNetwork++;
        if (contentLength > 0) {
          hasKnownLength = true;
          progress.knownBytesTotal += contentLength;
        }
        emitProgress('Downloading', false);
      },
      onChunk: (byteLength) => {
        if (phase !== progressPhase) return;
        progress.bytesLoaded += byteLength;
        if (!hasKnownLength) {
          progress.unknownBytesLoaded += byteLength;
        }
        emitProgress('Downloading', false);
      },
    });
  };

  emitProgress('Loading', true);

  const singleSub = (profile === 'lite' || profile === 'v11_tiny') ? 'lite' : 'standard';
  let subCfgObj = null;

  // Try GGUF v3 WASM SIMD128 first (skips 11.28 MB ORT Web download); fall back cleanly to ONNX if unavailable.
  let gguf = null;
  let ort = null;
  let cfgRaw = null;
  const mem = new Map();

  const ggufKey = `${baseUrl}|${singleSub}`;
  if (preferGguf && getGgufFn && !ggufUnavailable.has(ggufKey)) {
    const [ggufRes, cfgRes] = await Promise.allSettled([
      getGgufFn(),
      fetchTracked('config.json'),
    ]);
    if (cfgRes.status === 'rejected') {
      throw cfgRes.reason;
    }
    cfgRaw = cfgRes.value;
    if (ggufRes.status === 'fulfilled') {
      gguf = ggufRes.value;
    } else if (isGgufRuntimeIncompatibleError(ggufRes.reason)) {
      ggufUnavailable.add(ggufKey);
      gguf = null;
      ort = await getOrtFn();
    } else {
      throw ggufRes.reason;
    }
  } else {
    [ort, cfgRaw] = await Promise.all([getOrtFn(), fetchTracked('config.json')]);
  }
  if (isCanceled()) return null;
  const baseCfg = JSON.parse(cfgRaw);
  mem.set('config.json', cfgRaw);

  let useClm1 = Boolean(baseCfg.lm_clm1);
  const buildFileList = (useGguf) => {
    const files = new Set(['lex_ne.tsv', 'direct_ne.tsv']);
    if (useGguf) {
      files.add(`${singleSub}/model.q8_0.gguf`);
    } else {
      files.add(`${singleSub}/encoder.int8.onnx`);
      files.add(`${singleSub}/decoder.int8.onnx`);
    }
    files.add(`${singleSub}/vocab.json`);
    files.add(`${singleSub}/config.json`);
    if (baseCfg.ctx) {
      files.add(useGguf ? 'ctx.q8_0.gguf' : 'ctx.int8.onnx');
      files.add('ctx_vocab.txt');
    }
    if (useClm1 && baseCfg.lm_clm1) files.add(baseCfg.lm_clm1);
    else if (baseCfg.lm_file) files.add(baseCfg.lm_file);
    if (baseCfg.hybrid && baseCfg.hybrid.freq_tab) files.add(baseCfg.hybrid.freq_tab);
    return [...files];
  };

  const fetchFileList = async (list) => {
    await Promise.all(list.map(async (name) => {
      if (mem.has(name)) { progress.done++; return; }
      const data = await fetchTracked(name);
      mem.set(name, data);
      progress.done++;
      emitProgress(progress.fromNetwork ? 'Downloading' : 'Loading', true);
    }));
  };

  const switchToOnnx = async ({ evictGguf = false } = {}) => {
    const ggufFiles = fileList.filter((name) => name.endsWith('.gguf'));
    ggufUnavailable.add(ggufKey);
    gguf = null;
    for (const name of ggufFiles) mem.delete(name);
    if (evictGguf) {
      await evictCachedGgufAssets(sharedCachePromise, ggufFiles, baseUrl);
    }
    if (!ort) ort = await getOrtFn();
    if (isCanceled()) return false;
    fileList = buildFileList(false);
    resetProgress(fileList.length);
    emitProgress(progress.fromNetwork ? 'Downloading' : 'Loading', true);
    await fetchFileList(fileList);
    return !isCanceled();
  };

  let fileList = buildFileList(Boolean(gguf));
  progress.done = 0;
  progress.total = fileList.length;
  emitProgress(progress.fromNetwork ? 'Downloading' : 'Loading', true);

  try {
    await fetchFileList(fileList);
  } catch (e) {
    const isMissingClm1 = Boolean(
      useClm1
      && baseCfg.lm_clm1
      && baseCfg.lm_file
      && e
      && (e.status === 404 || e.status === 410)
      && e.asset === baseCfg.lm_clm1,
    );
    if (isMissingClm1) {
      useClm1 = false;
      mem.delete(baseCfg.lm_clm1);
      fileList = buildFileList(Boolean(gguf));
      resetProgress(fileList.length);
      emitProgress(progress.fromNetwork ? 'Downloading' : 'Loading', true);
      try {
        await fetchFileList(fileList);
      } catch (e2) {
        if (!gguf || !isMissingGgufAssetError(e2)) throw e2;
        if (!(await switchToOnnx())) return null;
      }
    } else if (gguf && isMissingGgufAssetError(e)) {
      // GGUF asset missing (HTTP 404 or 410): fall back cleanly to ONNX
      if (!(await switchToOnnx())) return null;
    } else {
      throw e;
    }
  }
  if (isCanceled()) return null;

  emitProgress('Starting', true);
  const memLoader = async (name) => {
    if (name === 'model.q8_0.gguf' || name === 'encoder.int8.onnx' || name === 'decoder.int8.onnx' || name === 'vocab.json') {
      return mem.get(`${singleSub}/${name}`);
    }
    if (name === 'config.json') {
      subCfgObj = subCfgObj || JSON.parse(mem.get(`${singleSub}/config.json`));
      const merged = { ...baseCfg, ...subCfgObj };
      if (Array.isArray(baseCfg.keep)) {
        merged.keep = baseCfg.keep;
      }
      if (baseCfg.keep_tiers && typeof baseCfg.keep_tiers === 'object') {
        merged.keep_tiers = {
          ...(subCfgObj.keep_tiers && typeof subCfgObj.keep_tiers === 'object' ? subCfgObj.keep_tiers : {}),
          ...baseCfg.keep_tiers,
        };
      }
      delete merged.ensemble;
      delete merged.rerank;
      merged.ctx = !!baseCfg.ctx;
      if (baseCfg.lm_file) merged.lm_file = baseCfg.lm_file;
      if (useClm1 && baseCfg.lm_clm1) merged.lm_clm1 = baseCfg.lm_clm1;
      else delete merged.lm_clm1;
      return JSON.stringify(merged);
    }
    if (mem.has(name)) return mem.get(name);
    return fetchModelAsset(name, { baseUrl, cachePromise: sharedCachePromise, fetchImpl });
  };

  let T;
  try {
    T = await Transliterator.create({
      ort,
      gguf,
      base: './model',
      loader: memLoader,
      useCtx: true,
      chatKeep,
      lexCacheVersion: MODEL_VERSION,
      lexCacheName: LEX_INDEX_CACHE,
      cacheStorage,
    });
  } catch (e) {
    if (isCanceled()) return null;
    const isFetchError = Boolean(e && (e.networkError || e.code === 'offline' || e.code === 'http'));
    if (gguf && !isFetchError) {
      if (!(await switchToOnnx({ evictGguf: true }))) return null;
      emitProgress('Starting', true);
      try {
        T = await Transliterator.create({
          ort,
          gguf: null,
          base: './model',
          loader: memLoader,
          useCtx: true,
          chatKeep,
          lexCacheVersion: MODEL_VERSION,
          lexCacheName: LEX_INDEX_CACHE,
          cacheStorage,
        });
      } catch (e2) {
        if (isCanceled()) return null;
        if (e2 && e2.code) throw e2;
        const raw = String((e2 && e2.message) || e2);
        throw taggedError('wasm', raw, `ONNX/WASM initialization failed (${profile}): ${raw}`);
      }
    } else {
      if (e && e.code) throw e;
      const raw = String((e && e.message) || e);
      throw taggedError('wasm', raw, `ONNX/WASM initialization failed (${profile}): ${raw}`);
    }
  }
  if (isCanceled()) return null;
  return T;
}

function pruneOldByakaranCaches(storage) {
  return storage.keys()
    .then((ks) => Promise.all(
      ks
        .filter((k) => k.startsWith('tlm-byakaran-') && k !== BYAKARAN_CACHE)
        .map((k) => storage.delete(k)),
    ))
    .catch(() => {});
}

export function openByakaranCache(cacheStorage) {
  if (cacheStorage !== undefined) {
    if (!cacheStorage) return Promise.resolve(null);
    const opened = cacheStorage.open(BYAKARAN_CACHE).catch(() => null);
    pruneOldByakaranCaches(cacheStorage);
    return opened;
  }
  if (!byakaranCachePromise) {
    const storage = typeof caches !== 'undefined' ? caches : null;
    if (!storage) {
      byakaranCachePromise = Promise.resolve(null);
    } else {
      byakaranCachePromise = storage.open(BYAKARAN_CACHE).catch(() => null);
      pruneOldByakaranCaches(storage);
    }
  }
  return byakaranCachePromise;
}

export async function loadByakaranAssets({
  baseUrl = BYAKARAN_BASE_URL,
  modelFile = BYAKARAN_MODEL_FILE,
  tokenizerFile = BYAKARAN_TOKENIZER_FILE,
  fetchImpl = fetch,
  cacheStorage,
  isCanceled = () => false,
  onProgress,
  throttleMs = DEFAULT_THROTTLE_MS,
  throttleBytes = DEFAULT_THROTTLE_BYTES,
  nowFn = () => (typeof performance !== 'undefined' ? performance.now() : Date.now()),
} = {}) {
  const sharedCachePromise = openByakaranCache(cacheStorage);
  const files = [modelFile, tokenizerFile];
  const progress = {
    fromNetwork: 0,
    done: 0,
    total: files.length,
    bytesLoaded: 0,
    knownBytesTotal: 0,
    unknownBytesLoaded: 0,
    lastEmitAt: -Infinity,
    lastEmitBytes: 0,
  };

  const emitProgress = (stage, force = false) => {
    if (!onProgress || isCanceled()) return;
    const now = nowFn();
    if (
      !force
      && (now - progress.lastEmitAt < throttleMs)
      && (progress.bytesLoaded - progress.lastEmitBytes < throttleBytes)
    ) {
      return;
    }
    progress.lastEmitAt = now;
    progress.lastEmitBytes = progress.bytesLoaded;
    const bytesTotal = progress.knownBytesTotal > 0
      ? progress.knownBytesTotal + progress.unknownBytesLoaded
      : 0;
    onProgress({
      stage,
      done: progress.done,
      total: progress.total,
      bytesLoaded: progress.bytesLoaded,
      bytesTotal,
    });
  };

  const fetchTracked = (name) => {
    let hasKnownLength = false;
    return fetchModelAsset(name, {
      baseUrl,
      cachePromise: sharedCachePromise,
      fetchImpl,
      onNetworkStart: (contentLength) => {
        progress.fromNetwork++;
        if (contentLength > 0) {
          hasKnownLength = true;
          progress.knownBytesTotal += contentLength;
        }
        emitProgress('Downloading', false);
      },
      onChunk: (byteLength) => {
        progress.bytesLoaded += byteLength;
        if (!hasKnownLength) {
          progress.unknownBytesLoaded += byteLength;
        }
        emitProgress('Downloading', false);
      },
    });
  };

  emitProgress('Loading', true);

  const [modelBytes, tokenizerJson] = await Promise.all(files.map(async (name) => {
    const data = await fetchTracked(name);
    progress.done++;
    emitProgress(progress.fromNetwork ? 'Downloading' : 'Loading', true);
    return data;
  }));

  if (isCanceled()) return null;
  emitProgress('Starting', true);
  return { modelBytes, tokenizerJson, version: BYAKARAN_VERSION };
}
