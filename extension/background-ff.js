// Firefox (MV3 event page) variant: no offscreen API, so the engine runs directly in the background page.
import * as ort from './vendor/ort.wasm.min.mjs';
import { createTransliterator, createTextTools } from './engine/index.js';
ort.env.wasm.wasmPaths = chrome.runtime.getURL('vendor/'); ort.env.wasm.numThreads = 1; ort.env.wasm.proxy = false;
let T = null, err = null, tools = null;
const ready = createTransliterator({
  profile: 'pro', ort, base: chrome.runtime.getURL('model/'),
  sessionOptions: { executionProviders: ['wasm'] },
  instant: true,
  onNeuralReady: (t) => { t.candidates('namaste', { n: 3 }).catch(() => {}); },
})
  .then((t) => { T = t; }).catch((e) => { err = String(e && e.message || e); });
// Serialized execution queue with latest-only coalescing per channel so rapid typing never piles up.
const queue = [];
const latestByChannel = new Map();
let draining = false;
let nextJobId = 0;

function channelOf(m, sender) {
  if (m && m.channel) return String(m.channel);
  if (sender && sender.tab && sender.tab.id != null) return `${sender.tab.id}:${sender.frameId ?? 0}`;
  return null;
}

async function drain() {
  if (draining) return;
  draining = true;
  try {
    while (queue.length) {
      const job = queue.shift();
      if (job.channel && latestByChannel.get(job.channel) !== job.id) {
        job.send({ canceled: true });
        continue;
      }
      await ready;
      if (job.channel && latestByChannel.get(job.channel) !== job.id) {
        job.send({ canceled: true });
        continue;
      }
      if (!T) {
        if (job.channel && latestByChannel.get(job.channel) === job.id) latestByChannel.delete(job.channel);
        job.send({ error: 'engine: ' + err });
        continue;
      }
      try {
        const m = job.msg;
        if (m.t === 'tlm:cands') {
          const cands = await T.candidates(m.word, { lang: m.lang || 'ne', n: m.n || 5 });
          if (job.channel && latestByChannel.get(job.channel) !== job.id) {
            job.send({ canceled: true });
            continue;
          }
          if (job.channel) latestByChannel.delete(job.channel);
          job.send({ word: m.word, cands });
        } else if (m.t === 'tlm:texttool') {
          tools ||= await createTextTools({ base: chrome.runtime.getURL('model/'), transliterator: T });
          job.send({ out: tools.run(m.tool, m.text) });
        } else if (m.t === 'tlm:convert') {
          job.send({ out: await T.transliterate(m.text, { lang: m.lang || 'ne', mode: 'byakaran' }) });
        } else {
          job.send({ error: 'unknown ' + m.t });
        }
      } catch (e) {
        if (job.channel && latestByChannel.get(job.channel) === job.id) latestByChannel.delete(job.channel);
        job.send({ error: String(e && e.message || e) });
      }
    }
  } finally {
    draining = false;
    if (queue.length) drain();
  }
}

chrome.runtime.onMessage.addListener((m, sender, send) => {
  if (!m || typeof m.t !== 'string') return;
  if (m.t === 'bg:badge') { chrome.action.setBadgeText({ text: m.enabled ? '' : 'off' }); return; }
  if (m.t === 'bg:restart') { send({ ok: true }); return; }
  if (!m.t.startsWith('tlm:')) return;
  const id = ++nextJobId;
  const channel = m.t === 'tlm:cands' ? channelOf(m, sender) : null;
  if (channel) latestByChannel.set(channel, id);
  queue.push({ id, channel, msg: m, send });
  drain();
  return true;
});
chrome.commands.onCommand.addListener(async (c) => { if (c === 'toggle-keyboard') { const { enabled = true } = await chrome.storage.local.get('enabled'); await chrome.storage.local.set({ enabled: !enabled }); chrome.action.setBadgeText({ text: enabled ? 'off' : '' }); } });
