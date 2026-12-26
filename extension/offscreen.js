// Hosts the on-device GGUF WASM transliteration engine and sentence-context scorer in an offscreen document; answers off:* messages.
import * as gguf from './engine/gguf-session.js';
import { createTransliterator, createTextTools } from './engine/index.js';

let T = null, err = null, tools = null;
const ready = (async () => {
  await gguf.initTlmWasm({ locateFile: (f) => chrome.runtime.getURL('wasm/' + f) });
  const t = await createTransliterator({ profile: 'pro', gguf, base: chrome.runtime.getURL('model/') });
  T = t;
  for (let i = 0; i < 3; i++) await t.candidates('namaste', { n: 5 });   // JIT warm-up
})().catch((e) => { err = String(e && e.message || e); console.error('tlm engine failed', e); });

chrome.runtime.onMessage.addListener((m, _s, send) => {
  if (!m || typeof m.t !== 'string' || !m.t.startsWith('off:')) return;
  (async () => {
    await ready;
    if (!T) return send({ error: 'engine: ' + err });
    try {
      if (m.t === 'off:ping') return send({ ready: true });
      if (m.t === 'off:setChatKeep') {
        T.setChatKeep(Boolean(m.enabled));
        return send({ ok: true, chatKeep: T.chatKeep });
      }
      if (m.t === 'off:cands') {
        const lang = m.lang || 'ne';
        const n = m.n || 5;
        if (T.isWord && !T.isWord(m.word)) return send({ word: m.word, cands: [] });
        let cands = await T.candidates(m.word, { lang, n });
        if (m.ctx !== false && lang === 'ne' && Array.isArray(m.prev) && m.prev.length && cands.length && typeof T.analyze === 'function') {
          try {
            const segs = await T.analyze(m.prev.slice(-6).join(' ') + ' ' + m.word, { lang, mode: 'byakaran' });
            const last = segs && segs.length ? segs[segs.length - 1] : null;
            if (last && last.word && last.src === m.word && Array.isArray(last.alts) && last.alts.length) {
              cands = [...new Set([last.out, ...last.alts, ...cands])].slice(0, n);
            }
          } catch { /* fall back to plain candidates */ }
        }
        return send({ word: m.word, cands });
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
