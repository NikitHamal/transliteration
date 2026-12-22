import { Transliterator, UniTLM } from '../tlm.js';
import { createTextToolsFrom } from '../texttools.js';

const ORT_URL = 'https://cdn.jsdelivr.net/npm/onnxruntime-web@1.20.1/dist/';
// Model files are immutable per release. Bump MODEL_VERSION when they change.
const MODEL_VERSION = 'models-v1.1';
const MODEL_CACHE = `tlm-${MODEL_VERSION}`;

let ortPromise = null;
let engine = null;
let baseUrlLoaded = null;
let tools = null;
let toolsFor = null;
let loadGen = 0;

function taggedError(code, message, detail) {
  const err = new Error(message);
  err.code = code;
  if (detail) err.detail = detail;
  return err;
}

const isOffline = () => typeof navigator !== 'undefined' && navigator.onLine === false;

async function getOrt() {
  if (!ortPromise) {
    ortPromise = import(ORT_URL + 'ort.wasm.min.mjs').then((m) => {
      const ort = m.default && m.default.InferenceSession ? m.default : m;
      ort.env.wasm.wasmPaths = ORT_URL;
      ort.env.wasm.numThreads = 1;
      return ort;
    }).catch((e) => {
      ortPromise = null;
      const raw = String(e && e.message || e);
      throw taggedError(isOffline() ? 'offline' : 'cdn', raw, `CDN import failed (${ORT_URL}ort.wasm.min.mjs): ${raw}`);
    });
  }
  return ortPromise;
}

let cachePromise = null;
function openCache() {
  if (!cachePromise) {
    cachePromise = ('caches' in self ? caches.open(MODEL_CACHE) : Promise.resolve(null)).catch(() => null);
    caches.keys().then((ks) => ks.filter((k) => k.startsWith('tlm-') && k !== MODEL_CACHE).forEach((k) => caches.delete(k))).catch(() => {});
  }
  return cachePromise;
}

let fromNetwork = 0;
async function fetchOne(baseUrl, name) {
  const url = new URL(name, 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/').href;
  const bin = name.endsWith('.onnx');
  const read = async (r) => (bin ? new Uint8Array(await r.arrayBuffer()) : await r.text());
  const cache = await openCache();
  if (cache) {
    try {
      const hit = await cache.match(url);
      if (hit) return read(hit);
    } catch { /* fall through to network */ }
  }
  let r;
  try {
    r = await fetch(url);
  } catch (e) {
    const raw = String(e && e.message || e);
    throw taggedError(isOffline() ? 'offline' : 'http', `Network error ${name}: ${raw}`, `GET ${url} failed: ${raw}`);
  }
  if (!r.ok) throw taggedError('http', `HTTP ${r.status} ${name}`, `GET ${url} returned HTTP ${r.status}`);
  fromNetwork++;
  if (cache) {
    try { await cache.put(url, r.clone()); } catch { /* quota or blocked */ }
  }
  return read(r);
}

async function loadProfile(baseUrl, profile, gen) {
  const postProg = (stage, done = 0, total = 0) => {
    if (gen === loadGen) self.postMessage({ type: 'progress', stage, done, total });
  };
  postProg('Loading', 0, 1);

  const [ort, cfgRaw] = await Promise.all([getOrt(), fetchOne(baseUrl, 'config.json')]);
  if (gen !== loadGen) return null;
  const baseCfg = JSON.parse(cfgRaw);

  // Download every required asset in parallel before parsing 146k lexicon / compiling ONNX
  const files = new Set(['lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv']);
  const singleSub = profile === 'v6_pro' ? 'v6_pro' : profile === 'v5_pro' ? 'v5_pro' : profile === 'v5_tiny' ? 'v5_tiny' : profile === 'tiny' ? 'a4kd' : null;
  const wantCtx = profile === 'v6_pro' || profile === 'v5_pro' || profile === 'v5_tiny' || profile === 'full';
  let subCfgObj = null;

  if (singleSub) {
    files.add(`${singleSub}/encoder.int8.onnx`);
    files.add(`${singleSub}/decoder.int8.onnx`);
    files.add(`${singleSub}/vocab.json`);
    files.add(`${singleSub}/config.json`);
    if (wantCtx && baseCfg.ctx) {
      files.add('ctx.int8.onnx');
      files.add('ctx_vocab.txt');
    }
  } else if (baseCfg.arch === 'unitlm_v2') {
    files.clear();
    files.add('encoder.int8.onnx');
    files.add('decoder.int8.onnx');
    files.add('vocab.json');
  } else {
    files.add('encoder.int8.onnx');
    files.add('decoder.int8.onnx');
    files.add('vocab.json');
    for (const sub of baseCfg.ensemble || []) {
      files.add(`${sub}/encoder.int8.onnx`);
      files.add(`${sub}/decoder.int8.onnx`);
      files.add(`${sub}/vocab.json`);
      files.add(`${sub}/config.json`);
    }
    if (baseCfg.ctx) {
      files.add('ctx.int8.onnx');
      files.add('ctx_vocab.txt');
    }
    if (baseCfg.lm_file) files.add(baseCfg.lm_file);
    if (baseCfg.rerank) files.add('rerank.json');
  }

  const fileList = [...files];
  const mem = new Map([['config.json', cfgRaw]]);
  let done = 0;
  const total = fileList.length;
  postProg('Loading', 0, total);

  await Promise.all(fileList.map(async (name) => {
    const data = await fetchOne(baseUrl, name);
    mem.set(name, data);
    done++;
    postProg(fromNetwork ? 'Downloading' : 'Loading', done, total);
  }));
  if (gen !== loadGen) return null;

  postProg('Starting', total, total);
  const memLoader = async (name) => {
    if (singleSub) {
      if (name === 'encoder.int8.onnx' || name === 'decoder.int8.onnx' || name === 'vocab.json') {
        return mem.get(`${singleSub}/${name}`);
      }
      if (name === 'config.json') {
        subCfgObj = subCfgObj || JSON.parse(mem.get(`${singleSub}/config.json`));
        const merged = { ...baseCfg, ...subCfgObj };
        delete merged.ensemble;
        delete merged.rerank;
        if (!wantCtx) {
          delete merged.lm_file;
          merged.ctx = false;
        } else {
          merged.ctx = !!baseCfg.ctx;
          if (baseCfg.lm_file) merged.lm_file = baseCfg.lm_file;
        }
        return JSON.stringify(merged);
      }
    }
    if (mem.has(name)) return mem.get(name);
    return fetchOne(baseUrl, name);
  };

  let T;
  try {
    if (!singleSub && baseCfg.arch === 'unitlm_v2') {
      T = await UniTLM.create({ ort, base: './model', loader: memLoader });
    } else {
      T = await Transliterator.create({ ort, base: './model', loader: memLoader, useCtx: wantCtx });
    }
  } catch (e) {
    if (e && e.code) throw e;
    const raw = String(e && e.message || e);
    throw taggedError('wasm', raw, `ONNX/WASM initialization failed (${profile}): ${raw}`);
  }
  if (gen !== loadGen) return null;
  return T;
}

// Writing tools (Fix, Formal, Summary) share the engine's Nepali lexicon; built on first use.
async function getTools() {
  if (tools && toolsFor === engine) return tools;
  const r = await fetch(new URL('texttools.json', baseUrlLoaded).href);
  if (!r.ok) throw new Error(`HTTP ${r.status} texttools.json`);
  const rules = await r.json();
  tools = await createTextToolsFrom({ rules, transliterator: engine, loadLexicon: () => fetchOne(baseUrlLoaded, 'lex_ne.tsv') });
  toolsFor = engine;
  return tools;
}

// Serialized execution queue with latest-only coalescing per channel so rapid typing never piles up.
export function createJobQueue({ runJob, postMessage }) {
  const queue = [];
  const latestByChannel = new Map();
  let draining = false;

  async function drain() {
    if (draining) return;
    draining = true;
    while (queue.length) {
      const job = queue.shift();
      if (job.channel && latestByChannel.get(job.channel) !== job.id) {
        postMessage({ type: 'res', id: job.id, canceled: true });
        continue;
      }
      try {
        await runJob(job);
      } catch (e) {
        postMessage({
          type: 'res',
          id: job.id,
          error: String(e && e.message || e),
          code: (e && e.code) || null,
          detail: (e && e.detail) || String(e && e.message || e),
        });
      }
    }
    draining = false;
  }

  function enqueue(m) {
    if (m.channel) {
      latestByChannel.set(m.channel, m.id);
      for (let i = 0; i < queue.length; ) {
        if (queue[i].channel === m.channel) {
          const [stale] = queue.splice(i, 1);
          postMessage({ type: 'res', id: stale.id, canceled: true });
        } else {
          i++;
        }
      }
    }
    queue.push(m);
    drain();
  }

  return { enqueue, queue, latestByChannel };
}

const scheduler = createJobQueue({
  postMessage: (msg) => self.postMessage(msg),
  runJob: async (job) => {
    if (job.op === 'init') {
      const t0 = performance.now();
      const myGen = ++loadGen;
      const T = await loadProfile(job.baseUrl, job.profile, myGen);
      if (myGen !== loadGen || !T) {
        self.postMessage({ type: 'res', id: job.id, canceled: true });
        return;
      }
      engine = T;
      baseUrlLoaded = job.baseUrl;
      self.postMessage({ type: 'res', id: job.id, result: { loadMs: performance.now() - t0, profile: job.profile } });
    } else if (!engine) {
      self.postMessage({ type: 'res', id: job.id, error: 'Model not loaded' });
    } else if (job.op === 'candidates') {
      const opts = job.opts || {};
      const res = (!opts.force && engine.isWord && !engine.isWord(job.word)) ? [] : await engine.candidates(job.word, opts);
      self.postMessage({ type: 'res', id: job.id, result: res });
    } else if (job.op === 'analyze') {
      const res = await engine.analyze(job.text, job.opts || {});
      self.postMessage({ type: 'res', id: job.id, result: res });
    } else if (job.op === 'texttool') {
      const T = await getTools();
      self.postMessage({ type: 'res', id: job.id, result: T.run(job.tool, job.text) });
    } else if (job.op === 'transliterate') {
      const res = await engine.transliterate(job.text, job.opts || {});
      self.postMessage({ type: 'res', id: job.id, result: res });
    }
  },
});

if (typeof self !== 'undefined') {
  self.onmessage = (e) => {
    const m = e.data;
    if (m.op === 'init') loadGen++;
    scheduler.enqueue(m);
  };
}
