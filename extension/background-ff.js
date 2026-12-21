// Firefox (MV3 event page) variant: no offscreen API, so the engine runs directly in the background page.
import * as ort from './vendor/ort.wasm.min.mjs';
import { createTransliterator, createTextTools } from './engine/index.js';
ort.env.wasm.wasmPaths = chrome.runtime.getURL('vendor/'); ort.env.wasm.numThreads = 1; ort.env.wasm.proxy = false;
let T = null, err = null, tools = null;
const ready = createTransliterator({ profile: 'pro', ort, base: chrome.runtime.getURL('model/'), sessionOptions: { executionProviders: ['wasm'] } })
  .then(async (t) => { T = t; await t.candidates('namaste', { n: 3 }); }).catch((e) => { err = String(e && e.message || e); });
chrome.runtime.onMessage.addListener((m, _s, send) => {
  if (!m || typeof m.t !== 'string') return;
  if (m.t === 'bg:badge') { chrome.action.setBadgeText({ text: m.enabled ? '' : 'off' }); return; }
  if (m.t === 'bg:restart') { send({ ok: true }); return; }
  if (!m.t.startsWith('tlm:')) return;
  (async () => {
    await ready; if (!T) return send({ error: 'engine: ' + err });
    try {
      if (m.t === 'tlm:ping') return send({ ready: true });
      if (m.t === 'tlm:cands') return send({ word: m.word, cands: await T.candidates(m.word, { lang: m.lang || 'ne', n: m.n || 5 }) });
      if (m.t === 'tlm:texttool') {
        tools ||= await createTextTools({ base: chrome.runtime.getURL('model/'), transliterator: T });
        return send({ out: tools.run(m.tool, m.text) });
      }
      if (m.t === 'tlm:convert') return send({ out: await T.transliterate(m.text, { lang: m.lang || 'ne', mode: 'byakaran' }) });
      send({ error: 'unknown ' + m.t });
    } catch (e) { send({ error: String(e && e.message || e) }); }
  })();
  return true;
});
chrome.commands.onCommand.addListener(async (c) => { if (c === 'toggle-keyboard') { const { enabled = true } = await chrome.storage.local.get('enabled'); await chrome.storage.local.set({ enabled: !enabled }); chrome.action.setBadgeText({ text: enabled ? 'off' : '' }); } });
