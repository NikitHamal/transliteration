// Hosts the engine (ORT-web WASM + v6 Pro model with the context scorer) in an extension page; answers off:* messages.
import * as ort from './vendor/ort.wasm.min.mjs';
import { createTransliterator, createTextTools } from './engine/index.js';

ort.env.wasm.wasmPaths = chrome.runtime.getURL('vendor/');
ort.env.wasm.numThreads = 1;     // 1 thread: works without cross-origin isolation, lowest memory on weak devices
ort.env.wasm.proxy = false;

let T = null, err = null, tools = null;
const ready = createTransliterator({ profile: 'pro', ort, base: chrome.runtime.getURL('model/'), sessionOptions: { executionProviders: ['wasm'], graphOptimizationLevel: 'all' } })
  .then(async (t) => { T = t; for (let i = 0; i < 3; i++) await t.candidates('namaste', { n: 5 }); })   // JIT warm-up
  .catch((e) => { err = String(e && e.message || e); console.error('tlm engine failed', e); });

chrome.runtime.onMessage.addListener((m, _s, send) => {
  if (!m || typeof m.t !== 'string' || !m.t.startsWith('off:')) return;
  (async () => {
    await ready;
    if (!T) return send({ error: 'engine: ' + err });
    try {
      if (m.t === 'off:ping') return send({ ready: true });
      if (m.t === 'off:cands') return send({ word: m.word, cands: T.isWord && !T.isWord(m.word) ? [] : await T.candidates(m.word, { lang: m.lang || 'ne', n: m.n || 5 }) });
      if (m.t === 'off:ctxcands') {
        const lang = m.lang || 'ne';
        const word = typeof m.word === 'string' ? m.word : '';
        const context = typeof m.context === 'string' ? m.context.trim() : '';
        if (!word || !context || lang !== 'ne' || (T.isWord && !T.isWord(word))) return send({ word, context, cands: [] });
        const segs = await T.analyze(context + ' ' + word, { lang, mode: 'byakaran' });
        const last = segs && segs.length ? segs[segs.length - 1] : null;
        const cands = last && last.word && last.src === word && Array.isArray(last.alts) && last.alts.length
          ? [...new Set([last.out, ...last.alts])].filter(Boolean).slice(0, m.n || 5)
          : [];
        return send({ word, context, cands });
      }
      if (m.t === 'off:texttool') {
        tools ||= await createTextTools({ base: chrome.runtime.getURL('model/'), transliterator: T });
        return send({ out: tools.run(m.tool, m.text) });
      }
      if (m.t === 'off:convert') return send({ out: await T.transliterate(m.text, { lang: m.lang || 'ne', mode: 'byakaran' }) });
      send({ error: 'unknown ' + m.t });
    } catch (e) { send({ error: String(e && e.message || e) }); }
  })();
  return true;
});
