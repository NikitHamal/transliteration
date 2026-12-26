import { Transliterator } from '../tlm.js';
import { createTextToolsFrom } from '../texttools.js';
import { fetchModelAsset, loadModelProfile, openCache, resetGgufUnavailable } from './model-loader.js';

export { openCache };

let engine = null;
let baseUrlLoaded = null;
let tools = null;
let toolsFor = null;
let loadGen = 0;

async function loadProfile(baseUrl, profile, gen, chatKeep = true) {
  return loadModelProfile({
    profile,
    Transliterator,
    chatKeep,
    isCanceled: () => gen !== loadGen,
    onProgress: (progress) => {
      if (gen === loadGen) {
        self.postMessage({ type: 'progress', ...progress });
      }
    },
  });
}

// Writing tools (Fix, Formal, Summary) share the engine's Nepali lexicon; built on first use.
async function getTools() {
  if (tools && toolsFor === engine) return tools;
  const r = await fetch(new URL('texttools.json', baseUrlLoaded).href);
  if (!r.ok) throw new Error(`HTTP ${r.status} texttools.json`);
  const rules = await r.json();
  tools = await createTextToolsFrom({ rules, transliterator: engine, loadLexicon: () => fetchModelAsset('lex_ne.tsv') });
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
      if (job.resetFallback) resetGgufUnavailable();
      const t0 = performance.now();
      const myGen = ++loadGen;
      const T = await loadProfile(job.baseUrl, job.profile, myGen, job.chatKeep !== false);
      if (myGen !== loadGen || !T) {
        self.postMessage({ type: 'res', id: job.id, canceled: true });
        return;
      }
      engine = T;
      baseUrlLoaded = job.baseUrl;
      self.postMessage({ type: 'res', id: job.id, result: { loadMs: performance.now() - t0, profile: job.profile } });
    } else if (!engine) {
      self.postMessage({ type: 'res', id: job.id, error: 'Model not loaded' });
    } else if (job.op === 'setChatKeep') {
      engine.setChatKeep(Boolean(job.enabled));
      self.postMessage({ type: 'res', id: job.id, result: engine.chatKeep });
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
