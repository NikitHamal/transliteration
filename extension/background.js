// Service worker: owns the offscreen document that hosts the ONNX engine, relays requests, toggles state.
const OFFSCREEN = 'offscreen.html';
let creating = null;
let engineReady = false;
let ensuring = null;
let engineGen = 0;

async function hasOffscreen() {
  const ctx = await chrome.runtime.getContexts({ contextTypes: ['OFFSCREEN_DOCUMENT'] });
  return ctx.length > 0;
}

async function ensureEngine() {
  if (engineReady) return;
  if (ensuring) return ensuring;
  const gen = engineGen;
  ensuring = (async () => {
    if (!(await hasOffscreen())) {
      if (!creating) {
        creating = chrome.offscreen.createDocument({ url: OFFSCREEN, reasons: ['WORKERS'], justification: 'Run the on-device ONNX transliteration model (WASM)' })
          .finally(() => { creating = null; });
      }
      await creating;
    }
    // wait until the engine finished loading the model
    const t0 = Date.now();
    for (;;) {
      try {
        const r = await chrome.runtime.sendMessage({ t: 'off:ping' });
        if (r && r.ready) { if (gen === engineGen) engineReady = true; return; }
        if (r && r.error) { engineReady = false; try { await chrome.offscreen.closeDocument(); } catch {} throw new Error(r.error); }
      } catch (e) { if (String(e.message || e).includes('engine')) throw e; }
      if (Date.now() - t0 > 40000) throw new Error('engine load timeout');
      await new Promise((r) => setTimeout(r, 120));
    }
  })().finally(() => { ensuring = null; });
  return ensuring;
}

async function forwardToOffscreen(offMsg) {
  if (!engineReady) await ensureEngine();
  try {
    const r = await chrome.runtime.sendMessage(offMsg);
    if (r === undefined || r === null) throw new Error('offscreen transport closed');
    return r;
  } catch {
    engineReady = false;
    await ensureEngine();
    const r = await chrome.runtime.sendMessage(offMsg);
    if (r === undefined || r === null) throw new Error('offscreen transport closed');
    return r;
  }
}

chrome.runtime.onMessage.addListener((m, _s, send) => {
  if (m && m.t === 'bg:restart') {
    engineGen++;
    engineReady = false;
    (async () => { try { await chrome.offscreen.closeDocument(); } catch { /* none open */ } engineReady = false; send({ ok: true }); })();
    return true;
  }
  if (m && m.t === 'bg:badge') { chrome.action.setBadgeText({ text: m.enabled ? '' : 'off' }); chrome.action.setBadgeBackgroundColor({ color: '#64748b' }); }
});
chrome.runtime.onMessage.addListener((m, sender, send) => {
  if (!m || typeof m.t !== 'string' || !m.t.startsWith('tlm:')) return;
  const channel = m.t === 'tlm:cands' && sender && sender.tab && sender.tab.id != null ? `${sender.tab.id}:${sender.frameId ?? 0}` : undefined;
  const offMsg = channel ? { ...m, t: 'off:' + m.t.slice(4), channel } : { ...m, t: 'off:' + m.t.slice(4) };
  (async () => {
    try {
      send(await forwardToOffscreen(offMsg));
    } catch (e) { send({ error: String(e.message || e) }); }
  })();
  return true;
});

async function setEnabled(v) {
  await chrome.storage.local.set({ enabled: v });
  await chrome.action.setBadgeText({ text: v ? '' : 'off' });
  await chrome.action.setBadgeBackgroundColor({ color: '#64748b' });
}

chrome.commands.onCommand.addListener(async (c) => {
  if (c !== 'toggle-keyboard') return;
  const { enabled = true } = await chrome.storage.local.get('enabled');
  await setEnabled(!enabled);
});

// Tabs that were already open when the extension was installed / reloaded never got the content script: inject it now.
async function injectAll() {
  const tabs = await chrome.tabs.query({ url: ['http://*/*', 'https://*/*', 'file:///*'] }).catch(() => []);
  for (const t of tabs) {
    chrome.scripting.executeScript({ target: { tabId: t.id, allFrames: true }, files: ['content.js'] }).catch(() => { /* restricted page (Web Store, chrome://) */ });
  }
}

chrome.runtime.onInstalled.addListener(() => {
  injectAll();
  chrome.contextMenus.create({ id: 'tlm-convert', title: 'Convert selection to Devanagari', contexts: ['selection', 'editable'] });
  chrome.contextMenus.create({ id: 'tlm-write', title: 'Nepali writing tools', contexts: ['selection', 'editable'] });
  for (const [id, title] of [['fix', 'Fix spelling and spacing'], ['formal', 'Make formal (तपाईं)'], ['summary', 'Summarize']]) {
    chrome.contextMenus.create({ id: 'tlm-tool-' + id, parentId: 'tlm-write', title, contexts: ['selection', 'editable'] });
  }
  chrome.storage.local.get(['enabled']).then(({ enabled }) => setEnabled(enabled !== false));
  ensureEngine().catch(() => {});   // warm the model so the first keystroke is instant
});
chrome.runtime.onStartup.addListener(() => { injectAll(); chrome.storage.local.get(['enabled']).then(({ enabled }) => setEnabled(enabled !== false)); ensureEngine().catch(() => {}); });

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === 'tlm-convert' && tab) chrome.tabs.sendMessage(tab.id, { t: 'content:convertSelection' }, { frameId: info.frameId }).catch(() => {});
  const id = String(info.menuItemId);
  if (id.startsWith('tlm-tool-') && tab) chrome.tabs.sendMessage(tab.id, { t: 'content:textTool', tool: id.slice(9) }, { frameId: info.frameId }).catch(() => {});
});
self.injectAll = injectAll;   // exposed for the e2e test
