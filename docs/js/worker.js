import { Transliterator, UniTLM } from '../tlm.js';
import { TextTools } from '../texttools.js';

const ORT_URL = 'https://cdn.jsdelivr.net/npm/onnxruntime-web@1.20.1/dist/';
// Model files are immutable per release. Bump MODEL_VERSION when they change.
const MODEL_VERSION = 'models-v1.2';
const MODEL_CACHE = `tlm-${MODEL_VERSION}`;

let ortPromise = null;
let engine = null;
let baseUrlLoaded = null;
let lexCache = null; // { baseUrl, snapMin, lex }
let ctxCache = null; // { baseUrl, quant, cx }
let tools = null;
let toolsFor = null;
let loadGen = 0;

function releaseSession(sess) {
  if (sess && typeof sess.release === 'function') {
    Promise.resolve(sess.release()).catch(() => {});
  }
}

function releaseEngineSessions(prev) {
  if (!prev) return;
  const releaseMembers = (eng) => {
    if (Array.isArray(eng.members)) {
      for (const m of eng.members) {
        releaseSession(m?.enc);
        releaseSession(m?.dec);
      }
    } else {
      releaseSession(eng.enc);
      releaseSession(eng.dec);
    }
    if (eng.sw_cx?.sess) releaseSession(eng.sw_cx.sess);
    if (eng.cx?.sess && eng.cx.sess !== ctxCache?.cx?.sess) {
      releaseSession(eng.cx.sess);
    }
  };
  if (prev.whenNeuralReady && !prev.neuralReady) {
    prev.whenNeuralReady.then(() => releaseMembers(prev)).catch(() => {});
  } else {
    releaseMembers(prev);
  }
}

async function getOrt() {
  if (!ortPromise) {
    ortPromise = import(ORT_URL + 'ort.wasm.min.mjs').then((m) => {
      const ort = m.default && m.default.InferenceSession ? m.default : m;
      ort.env.wasm.wasmPaths = ORT_URL;
      ort.env.wasm.numThreads = 1;
      return ort;
    }).catch((e) => {
      ortPromise = null;
      throw e;
    });
  }
  return ortPromise;
}

let cachePromise = null;
async function openCache() {
  const storage = self.caches;
  if (!storage) return null;
  const cache = await storage.open(MODEL_CACHE);
  // The service worker owns the app shell and ONNX runtime caches.
  storage.keys().then(keys => Promise.all(keys
    .filter(key => key.startsWith('tlm-models-') && key !== MODEL_CACHE)
    .map(key => storage.delete(key)))).catch(() => {});
  return cache;
}

let fromNetwork = 0;
async function fetchOne(baseUrl, name) {
  const url = new URL(`model/${name}`, baseUrl).href;
  const bin = name.endsWith('.onnx');
  const read = async (r) => (bin ? new Uint8Array(await r.arrayBuffer()) : await r.text());
  if (!cachePromise) cachePromise = openCache().catch(() => null);
  const cache = await cachePromise;
  if (cache) {
    try {
      const hit = await cache.match(url);
      if (hit) return await read(hit);
    } catch { /* fall through to network */ }
  }
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status} ${name}`);
  fromNetwork++;
  if (cache) {
    try { await cache.put(url, r.clone()); } catch { /* quota or blocked */ }
  }
  return read(r);
}

async function loadProfile(baseUrl, profile, gen) {
  fromNetwork = 0;
  const postProg = (stage, done = 0, total = 0) => {
    if (gen === loadGen) self.postMessage({ type: 'progress', stage, done, total });
  };
  postProg('Loading', 0, 1);

  const cfgRaw = await fetchOne(baseUrl, 'config.json');
  if (gen !== loadGen) return null;
  const baseCfg = JSON.parse(cfgRaw);

  const isV8Pro = profile === 'v8_pro';
  const singleSub = isV8Pro ? 'v8_compact' : profile === 'v8_compact' ? 'v8_compact' : profile === 'v7_ultra_tiny' ? 'v7_ultra_tiny' : profile === 'v6_pro' ? 'v6_pro' : profile === 'v5_pro' ? 'v5_pro' : profile === 'v5_tiny' ? 'v5_tiny' : profile === 'tiny' ? 'a4kd' : null;
  const wantCtx = isV8Pro || profile === 'v8_compact' || profile === 'v7_ultra_tiny' || profile === 'v6_pro' || profile === 'v5_pro' || profile === 'v5_tiny' || profile === 'full';
  const isUniTLM = !singleSub && baseCfg.arch === 'unitlm_v2';
  const hasCachedCtx = !!(wantCtx && baseCfg.ctx && ctxCache && ctxCache.baseUrl === baseUrl && ctxCache.quant === 'int8');
  let subCfgObj = null;

  // Pre-fetch only Tier-0 assets for Transliterator profiles; keep upfront ONNX load for unitlm_v2.
  const hasCachedLexForBase = !!(lexCache && lexCache.baseUrl === baseUrl);
  const files = new Set();
  if (isUniTLM) {
    files.add('encoder.int8.onnx');
    files.add('decoder.int8.onnx');
    files.add('vocab.json');
  } else {
    files.add('direct_ne.tsv');
    if (!hasCachedLexForBase) {
      files.add('lex_ne.tsv');
      files.add('lex_hi.tsv');
    }
    if (singleSub) {
      files.add(`${singleSub}/config.json`);
    }
  }

  const fileList = [...files];
  const mem = new Map([['config.json', cfgRaw]]);
  let done = 0;
  const total = fileList.length;
  postProg('Loading', 0, total);

  const fetchFilesPromise = Promise.all(fileList.map(async (name) => {
    const data = await fetchOne(baseUrl, name);
    mem.set(name, data);
    done++;
    postProg(fromNetwork ? 'Downloading' : 'Loading', done, total);
  }));

  let ort = null;
  if (isUniTLM) {
    [ort] = await Promise.all([getOrt(), fetchFilesPromise]);
  } else {
    await fetchFilesPromise;
  }
  if (gen !== loadGen) return null;

  postProg('Starting', total, total);
  const memLoader = async (name) => {
    if (singleSub) {
      if (name === 'encoder.int8.onnx' || name === 'decoder.int8.onnx' || name === 'vocab.json') {
        const subName = `${singleSub}/${name}`;
        return mem.has(subName) ? mem.get(subName) : fetchOne(baseUrl, subName);
      }
      if (name === 'config.json') {
        subCfgObj = subCfgObj || JSON.parse(mem.get(`${singleSub}/config.json`));
        const merged = { ...baseCfg, ...subCfgObj };
        if (isV8Pro) {
          merged.ensemble = ['v6_pro'];
          merged.ensemble_weights = [0.45, 0.55];
        } else {
          delete merged.ensemble;
          delete merged.ensemble_weights;
        }
        delete merged.rerank;
        if (!subCfgObj.lm_file) delete merged.lm_file;
        if (!wantCtx) {
          delete merged.lm_file;
          delete merged.subword_ctx;
          delete merged.subword_ctx_vocab;
          merged.ctx = false;
        } else {
          merged.ctx = !!baseCfg.ctx;
        }
        return JSON.stringify(merged);
      }
    }
    if (mem.has(name)) return mem.get(name);
    return fetchOne(baseUrl, name);
  };

  let T;
  if (isUniTLM) {
    T = await UniTLM.create({ ort, base: './model', loader: memLoader });
  } else {
    if (singleSub) subCfgObj = subCfgObj || JSON.parse(mem.get(`${singleSub}/config.json`));
    const effHybrid = singleSub && subCfgObj.hybrid !== undefined ? subCfgObj.hybrid : baseCfg.hybrid;
    const snapMin = effHybrid?.snap_min ?? 30;
    const reuseLex = lexCache && lexCache.baseUrl === baseUrl && lexCache.snapMin === snapMin ? lexCache.lex : null;
    const reuseCtx = hasCachedCtx ? ctxCache.cx : null;
    T = await Transliterator.createInstant({
      ort: getOrt, base: './model', loader: memLoader, useCtx: wantCtx, lex: reuseLex, ctx: reuseCtx,
      onNeuralReady: () => postProg('neural_ready', 1, 1),
      onCtxReady: (t) => {
        if (gen === loadGen) {
          if (t.cx) ctxCache = { baseUrl, quant: 'int8', cx: t.cx };
          postProg('ready', 1, 1);
        } else if (t.cx?.sess && t.cx.sess !== ctxCache?.cx?.sess) {
          releaseSession(t.cx.sess);
        }
      },
    });
    T.whenReady.catch((e) => {
      console.error('Background model upgrade failed; staying on Tier-0:', e);
    });
    if (gen === loadGen) {
      lexCache = { baseUrl, snapMin, lex: T.lex };
      if (T.cx) ctxCache = { baseUrl, quant: 'int8', cx: T.cx };
    }
  }
  if (gen !== loadGen) {
    releaseEngineSessions(T);
    return null;
  }
  return T;
}

// Writing tools (Fix, Formal, Summary) share the engine's Nepali lexicon; built on first use.
async function getTools() {
  if (tools && toolsFor === engine) return tools;
  const r = await fetch(new URL('texttools.json', baseUrlLoaded).href);
  if (!r.ok) throw new Error(`HTTP ${r.status} texttools.json`);
  const rules = await r.json();
  let freq = engine && engine.lex && engine.lex.ne && engine.lex.ne.freq;
  if (!freq) {
    freq = new Map();
    for (const l of (await fetchOne(baseUrlLoaded, 'lex_ne.tsv')).split('\n')) { const p = l.split('\t'); if (p.length >= 2) freq.set(p[0], parseInt(p[1], 10)); }
  }
  tools = new TextTools(rules, freq);
  toolsFor = engine;
  return tools;
}

// Serialized execution queue with latest-only coalescing per channel so rapid typing never piles up.
const queue = [];
const latestByChannel = new Map();
let draining = false;

async function drain() {
  if (draining) return;
  draining = true;
  while (queue.length) {
    const job = queue.shift();
    if (job.channel && latestByChannel.get(job.channel) !== job.id) {
      self.postMessage({ type: 'res', id: job.id, canceled: true });
      continue;
    }
    try {
      if (job.op === 'init') {
        const t0 = performance.now();
        const myGen = ++loadGen;
        const T = await loadProfile(job.baseUrl, job.profile, myGen);
        if (myGen !== loadGen || !T) {
          if (T) releaseEngineSessions(T);
          self.postMessage({ type: 'res', id: job.id, canceled: true });
          continue;
        }
        const prevEngine = engine;
        engine = T;
        baseUrlLoaded = job.baseUrl;
        if (prevEngine && prevEngine !== T) releaseEngineSessions(prevEngine);
        self.postMessage({ type: 'res', id: job.id, result: { loadMs: performance.now() - t0, profile: job.profile } });
      } else if (!engine) {
        self.postMessage({ type: 'res', id: job.id, error: 'Model not loaded' });
      } else if (job.op === 'candidates') {
        const res = await engine.candidates(job.word, job.opts || {});
        if (job.channel && latestByChannel.get(job.channel) !== job.id) {
          self.postMessage({ type: 'res', id: job.id, canceled: true });
          continue;
        }
        self.postMessage({ type: 'res', id: job.id, result: res });
      } else if (job.op === 'analyze') {
        const res = await engine.analyze(job.text, job.opts || {});
        if (job.channel && latestByChannel.get(job.channel) !== job.id) {
          self.postMessage({ type: 'res', id: job.id, canceled: true });
          continue;
        }
        self.postMessage({ type: 'res', id: job.id, result: res });
      } else if (job.op === 'texttool') {
        const T = await getTools();
        self.postMessage({ type: 'res', id: job.id, result: T.run(job.tool, job.text) });
      } else if (job.op === 'transliterate') {
        const res = await engine.transliterate(job.text, job.opts || {});
        self.postMessage({ type: 'res', id: job.id, result: res });
      }
    } catch (e) {
      self.postMessage({ type: 'res', id: job.id, error: String(e && e.message || e) });
    }
  }
  draining = false;
}

self.onmessage = (e) => {
  const m = e.data;
  if (m.op === 'init') {
    loadGen++;
    for (const queued of queue.splice(0)) {
      self.postMessage({ type: 'res', id: queued.id, canceled: true });
    }
  }
  if (m.channel) latestByChannel.set(m.channel, m.id);
  queue.push(m);
  drain();
};
