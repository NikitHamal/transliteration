// Service worker: owns the offscreen document that hosts the GGUF engine, relays requests, toggles state.
const OFFSCREEN = 'offscreen.html';
const SUPPORTED_URLS = ['http://*/*', 'https://*/*', 'file:///*'];
const CONTENT_SCRIPTS = ['engine/guard.js', 'engine/keyboard-data.js', 'engine/keyboard-controller.js', 'engine/compose-context.js', 'engine/tools.js', 'content.js'];
const DEFAULT_ACTION_TITLE = 'Nepali keyboard';
const BADGE_NORMAL_COLOR = '#64748b';
const BADGE_ERROR_COLOR = '#b3261e';
const ERROR_BADGE_MS = 4000;
let creating = null;
let engineReady = false;
let ensuring = null;
let engineGen = 0;
let errorBadgeTimer = null;

function isMissingReceiverError(e) {
  const msg = String((e && e.message) || e || '');
  return /Receiving end does not exist|Could not establish connection|message port closed|missing receiver/i.test(msg);
}

async function hasOffscreen() {
  const ctx = await chrome.runtime.getContexts({ contextTypes: ['OFFSCREEN_DOCUMENT'] });
  return ctx.length > 0;
}

function ensureEngine() {
  if (ensuring) return ensuring;
  const gen = engineGen;
  const p = (async () => {
    if (!(await hasOffscreen())) {
      if (!creating) {
        creating = chrome.offscreen.createDocument({ url: OFFSCREEN, reasons: ['WORKERS'], justification: 'Run the on-device GGUF transliteration model (WASM)' })
          .finally(() => { creating = null; });
      }
      await creating;
    }
    // wait until the engine finished loading the model
    const t0 = Date.now();
    for (;;) {
      try {
        const r = await chrome.runtime.sendMessage({ t: 'off:ping' });
        if (r && r.ready) {
          if (gen === engineGen) {
            try {
              const st = await chrome.storage.local.get('chatKeep');
              await chrome.runtime.sendMessage({ t: 'off:setChatKeep', enabled: !st || st.chatKeep !== false });
            } catch {}
            if (gen === engineGen) engineReady = true;
          }
          return;
        }
        if (r && r.error) {
          engineReady = false;
          try { await chrome.offscreen.closeDocument(); } catch {}
          throw new Error(r.error);
        }
      } catch (e) {
        if (String(e.message || e).includes('engine')) throw e;
      }
      if (Date.now() - t0 > 40000) throw new Error('engine load timeout');
      await new Promise((r) => setTimeout(r, 120));
    }
  })().finally(() => { if (ensuring === p) ensuring = null; });
  ensuring = p;
  return p;
}

async function forwardToOffscreen(offMsg) {
  if (engineReady) {
    try {
      const r = await chrome.runtime.sendMessage(offMsg);
      if (r !== undefined) {
        if (r && typeof r.error === 'string' && r.error.startsWith('engine:')) {
          engineReady = false;
          try { await chrome.offscreen.closeDocument(); } catch {}
        }
        return r;
      }
      engineReady = false;
    } catch (e) {
      if (!isMissingReceiverError(e)) throw e;
      engineReady = false;
    }
  }
  await ensureEngine();
  const r = await chrome.runtime.sendMessage(offMsg);
  if (r && typeof r.error === 'string' && r.error.startsWith('engine:')) {
    engineReady = false;
    try { await chrome.offscreen.closeDocument(); } catch {}
  }
  return r;
}

async function restoreActionBadge(enabled) {
  if (enabled === undefined) {
    try {
      const res = await chrome.storage.local.get('enabled');
      enabled = res && res.enabled !== false;
    } catch {
      enabled = true;
    }
  }
  try { await chrome.action.setBadgeText({ text: enabled ? '' : 'off' }); } catch {}
  try { await chrome.action.setBadgeBackgroundColor({ color: BADGE_NORMAL_COLOR }); } catch {}
  try { if (chrome.action.setTitle) await chrome.action.setTitle({ title: DEFAULT_ACTION_TITLE }); } catch {}
}

function clearErrorBadgeTimer() {
  if (errorBadgeTimer !== null) {
    clearTimeout(errorBadgeTimer);
    errorBadgeTimer = null;
  }
}

async function flashActionError(message) {
  clearErrorBadgeTimer();
  const title = message ? `${DEFAULT_ACTION_TITLE} — ${message}` : `${DEFAULT_ACTION_TITLE} — Action unavailable on this page`;
  try { await chrome.action.setBadgeText({ text: '!' }); } catch {}
  try { await chrome.action.setBadgeBackgroundColor({ color: BADGE_ERROR_COLOR }); } catch {}
  try { if (chrome.action.setTitle) await chrome.action.setTitle({ title }); } catch {}
  errorBadgeTimer = setTimeout(() => {
    errorBadgeTimer = null;
    restoreActionBadge();
  }, ERROR_BADGE_MS);
}

async function deliverToFrame(tabId, frameId, msg, errorMessage) {
  const sendOpts = typeof frameId === 'number' ? { frameId } : undefined;
  const sendOnce = () => (sendOpts ? chrome.tabs.sendMessage(tabId, msg, sendOpts) : chrome.tabs.sendMessage(tabId, msg));
  try {
    await sendOnce();
    return true;
  } catch (e) {
    if (!isMissingReceiverError(e)) {
      await flashActionError(errorMessage);
      return false;
    }
  }
  const target = typeof frameId === 'number' ? { tabId, frameIds: [frameId] } : { tabId };
  try {
    await chrome.scripting.executeScript({ target, files: [...CONTENT_SCRIPTS] });
    await sendOnce();
    return true;
  } catch {
    await flashActionError(errorMessage);
    return false;
  }
}

chrome.runtime.onMessage.addListener((m, sender, send) => {
  if (m && m.t === 'bg:restart') {
    engineReady = false;
    engineGen++;
    ensuring = null;
    (async () => { try { await chrome.offscreen.closeDocument(); } catch { /* none open */ } send({ ok: true }); })();
    return true;
  }
  if (m && m.t === 'bg:badge') {
    clearErrorBadgeTimer();
    restoreActionBadge(!!m.enabled);
    if (send) send({ ok: true });
    return;
  }
  if (m && m.t === 'bg:toast') {
    const tabId = sender && sender.tab && sender.tab.id;
    const msg = typeof m.msg === 'string' ? m.msg : '';
    if (typeof tabId !== 'number' || !msg) {
      send({ ok: false });
      return;
    }
    (async () => {
      const ok = await deliverToFrame(tabId, 0, { t: 'content:toast', msg, bad: !!m.bad }, msg);
      send({ ok });
    })();
    return true;
  }
  if (m && m.t === 'bg:vkbFocus') {
    const tabId = sender && sender.tab && sender.tab.id;
    const frameId = sender && sender.frameId;
    if (typeof tabId !== 'number' || typeof frameId !== 'number' || frameId <= 0) {
      send({ ok: false });
      return;
    }
    (async () => {
      try {
        await chrome.tabs.sendMessage(tabId, { t: 'content:vkbTargetFrame', frameId }, { frameId: 0 });
        send({ ok: true });
      } catch {
        send({ ok: false });
      }
    })();
    return true;
  }
  if (m && m.t === 'bg:vkbAction') {
    const tabId = sender && sender.tab && sender.tab.id;
    const frameId = m.frameId;
    if (typeof tabId !== 'number' || typeof frameId !== 'number' || frameId <= 0 || typeof m.action !== 'string') {
      send({ ok: false });
      return;
    }
    (async () => {
      try {
        const r = await chrome.tabs.sendMessage(tabId, { t: 'content:vkbAction', action: m.action, text: m.text }, { frameId });
        send(r && typeof r === 'object' ? r : { ok: false });
      } catch {
        send({ ok: false, stale: true });
      }
    })();
    return true;
  }
});
chrome.runtime.onMessage.addListener((m, sender, send) => {
  if (!m || typeof m.t !== 'string' || !m.t.startsWith('tlm:')) return;
  const offMsg = { ...m, t: 'off:' + m.t.slice(4) };
  (async () => {
    try {
      send(await forwardToOffscreen(offMsg));
    } catch (e) { send({ error: String(e.message || e) }); }
  })();
  return true;
});

async function setEnabled(v) {
  clearErrorBadgeTimer();
  await chrome.storage.local.set({ enabled: v });
  await restoreActionBadge(v);
}

chrome.commands.onCommand.addListener(async (c) => {
  if (c !== 'toggle-keyboard') return;
  const { enabled = true } = await chrome.storage.local.get('enabled');
  await setEnabled(!enabled);
});

// Tabs that were already open when the extension was installed / reloaded never got the content script: inject it now.
async function injectAll() {
  const tabs = await chrome.tabs.query({ url: SUPPORTED_URLS }).catch(() => []);
  for (const t of tabs) {
    chrome.scripting.executeScript({ target: { tabId: t.id, allFrames: true }, files: [...CONTENT_SCRIPTS] }).catch(() => { /* restricted page (Web Store, chrome://) */ });
  }
}

async function registerMenus() {
  try { await chrome.contextMenus.removeAll(); } catch { /* ignore */ }
  const opts = { contexts: ['editable'], documentUrlPatterns: [...SUPPORTED_URLS] };
  chrome.contextMenus.create({ id: 'tlm-convert', title: 'Convert selection to Devanagari', ...opts });
  chrome.contextMenus.create({ id: 'tlm-write', title: 'Nepali writing tools', ...opts });
  for (const [id, title] of [['fix', 'Fix spelling and spacing'], ['formal', 'Make formal (तपाईं)'], ['summary', 'Summarize']]) {
    chrome.contextMenus.create({ id: 'tlm-tool-' + id, parentId: 'tlm-write', title, ...opts });
  }
}

chrome.runtime.onInstalled.addListener(() => {
  injectAll();
  registerMenus();
  chrome.storage.local.get(['enabled']).then(({ enabled }) => setEnabled(enabled !== false));
  ensureEngine().catch(() => {});   // warm the model so the first keystroke is instant
});
chrome.runtime.onStartup.addListener(() => { injectAll(); chrome.storage.local.get(['enabled']).then(({ enabled }) => setEnabled(enabled !== false)); ensureEngine().catch(() => {}); });

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab || typeof tab.id !== 'number') return;
  let msg = null;
  if (info.menuItemId === 'tlm-convert') msg = { t: 'content:convertSelection' };
  else if (String(info.menuItemId).startsWith('tlm-tool-')) msg = { t: 'content:textTool', tool: String(info.menuItemId).slice(9) };
  if (!msg) return;
  deliverToFrame(tab.id, info.frameId, msg, 'Cannot run on this page');
});
self.injectAll = injectAll;   // exposed for the e2e test
