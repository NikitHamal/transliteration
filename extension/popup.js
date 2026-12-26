import { VOWELS, CONSONANTS, SPECIALS } from './engine/cheatsheet-data.js';

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};
function insertIntoTry(text) {
  const input = $('try');
  if (!input || !text) return;
  input.focus({ preventScroll: true });
  let ok = false;
  try { ok = document.execCommand('insertText', false, text); } catch { /* fallback */ }
  if (!ok) {
    const start = input.selectionStart ?? input.value.length;
    const end = input.selectionEnd ?? input.value.length;
    input.setRangeText(text, start, end, 'end');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
}
function renderGuide() {
  const vGrid = el('div', 'g-grid');
  for (const v of VOWELS) {
    const cell = el('button', 'g-cell');
    cell.type = 'button';
    cell.title = `Insert ${v.dev}`;
    cell.addEventListener('mousedown', (e) => e.preventDefault());
    cell.addEventListener('click', () => insertIntoTry(v.dev));
    const glyph = el('div', 'g-glyph');
    glyph.append(el('span', 'g-dev', v.dev));
    if (v.matra) {
      const m = el('span', 'g-matra', v.matra);
      m.title = `Insert matra ${v.matra}`;
      m.addEventListener('click', (e) => { e.stopPropagation(); insertIntoTry(v.matra); });
      glyph.append(m);
    }
    cell.append(glyph, el('span', 'g-rom', v.rom));
    vGrid.append(cell);
  }
  $('g-vowels').replaceChildren(vGrid);

  const cGrid = el('div', 'g-grid');
  for (const c of CONSONANTS) {
    const cell = el('button', 'g-cell');
    cell.type = 'button';
    cell.title = `Insert ${c.dev}`;
    cell.addEventListener('mousedown', (e) => e.preventDefault());
    cell.addEventListener('click', () => insertIntoTry(c.dev));
    cell.append(el('span', 'g-dev', c.dev), el('span', 'g-rom', c.rom));
    cGrid.append(cell);
  }
  $('g-consonants').replaceChildren(cGrid);

  const sList = el('div', 'g-list');
  for (const s of SPECIALS) {
    const row = el('button', 'g-row');
    row.type = 'button';
    row.title = `Insert ${s.dev}`;
    row.addEventListener('mousedown', (e) => e.preventDefault());
    row.addEventListener('click', () => insertIntoTry(s.dev));
    const meta = el('div', 'g-meta');
    meta.append(el('div', 'g-label', s.label), el('div', 'g-ex', s.example));
    row.append(el('span', 'g-dev', s.dev), meta, el('kbd', '', s.rom));
    sList.append(row);
  }
  $('g-specials').replaceChildren(sList);
}
renderGuide();
document.querySelectorAll('#guide-tabs button').forEach((btn) => btn.addEventListener('click', () => {
  const tab = btn.dataset.tab;
  document.querySelectorAll('#guide-tabs button').forEach((b) => {
    const on = b.dataset.tab === tab;
    b.classList.toggle('on', on);
    b.setAttribute('aria-selected', String(on));
  });
  document.querySelectorAll('.g-panel').forEach((p) => p.classList.toggle('on', p.id === 'g-' + tab));
}));
const call = (m) => new Promise((res) => { try { chrome.runtime.sendMessage(m, (x) => res(chrome.runtime.lastError ? { error: chrome.runtime.lastError.message } : x || {})); } catch (e) { res({ error: String(e) }); } });
const getCommands = () => new Promise((res) => {
  try {
    if (!chrome.commands || !chrome.commands.getAll) return res([]);
    const p = chrome.commands.getAll((list) => res(Array.isArray(list) ? list : []));
    if (p && typeof p.then === 'function') p.then((list) => res(Array.isArray(list) ? list : []), () => res([]));
  } catch { res([]); }
});
const isAllowedFileAccess = () => new Promise((res) => {
  try {
    if (!chrome.extension || !chrome.extension.isAllowedFileSchemeAccess) return res(false);
    const p = chrome.extension.isAllowedFileSchemeAccess((ok) => res(!!ok));
    if (p && typeof p.then === 'function') p.then((ok) => res(!!ok), () => res(false));
  } catch { res(false); }
});
const RESTRICTED_SCHEMES = new Set([
  'chrome:',
  'edge:',
  'brave:',
  'about:',
  'chrome-extension:',
  'devtools:',
  'view-source:',
]);
const BROWSER_PAGE_SCHEMES = new Set(['chrome:', 'edge:', 'brave:']);
export function classifyTabUrl(url, { allowFileAccess = false } = {}) {
  const unavailable = (reason, detail) => ({
    restricted: true,
    host: '',
    reason,
    title: 'Unavailable on this page',
    detail,
  });
  if (!url || typeof url !== 'string') {
    return unavailable('restricted', 'Browser blocks extensions on this page. Open any website to type.');
  }
  let u;
  try {
    u = new URL(url);
  } catch {
    return unavailable('restricted', 'Browser blocks extensions on this page. Open any website to type.');
  }
  const protocol = u.protocol.toLowerCase();
  if (RESTRICTED_SCHEMES.has(protocol) || (protocol !== 'http:' && protocol !== 'https:' && protocol !== 'file:')) {
    if (BROWSER_PAGE_SCHEMES.has(protocol)) {
      return unavailable('scheme', `Browser blocks extensions on ${protocol}// pages. Open any website to type.`);
    }
    if (protocol === 'chrome-extension:') {
      return unavailable('scheme', 'Browser blocks extensions on extension pages. Open any website to type.');
    }
    return unavailable('scheme', 'Browser blocks extensions on this page. Open any website to type.');
  }
  const host = u.hostname.toLowerCase();
  if (host === 'chromewebstore.google.com' || (host === 'chrome.google.com' && /^\/webstore(?:\/|$)/i.test(u.pathname))) {
    return unavailable('webstore', 'Browser blocks extensions on the Chrome Web Store. Open any website to type.');
  }
  if (/\.pdf$/i.test(u.pathname)) {
    return unavailable('pdf', 'Browser blocks extensions in the PDF viewer. Open any website to type.');
  }
  if (protocol === 'file:') {
    if (!allowFileAccess) {
      return unavailable('file', 'Allow access to file URLs in extension settings to type on local files.');
    }
    return { restricted: false, host: '', reason: null, title: '', detail: '' };
  }
  return { restricted: false, host: u.hostname, reason: null, title: '', detail: '' };
}
function renderShortcut(el, shortcut) {
  el.textContent = '';
  if (!shortcut) {
    const s = document.createElement('span');
    s.textContent = 'Not set';
    el.appendChild(s);
    return;
  }
  const parts = shortcut.includes('+') ? shortcut.split('+') : [shortcut];
  parts.forEach((p, i) => {
    if (i > 0) el.appendChild(document.createTextNode('+'));
    const k = document.createElement('kbd');
    k.textContent = p;
    el.appendChild(k);
  });
}
const WEB_WRITER_URL = 'https://nikithamal.github.io/transliteration/';
const SCRATCHPAD_STORAGE_KEY = 'scratchpadDraft';
const DRAFT_SAVE_DEBOUNCE_MS = 200;

export function googleWorkspaceCanvasApp(url) {
  if (!url || typeof url !== 'string') return null;
  try {
    const u = new URL(url);
    if (u.hostname !== 'docs.google.com') return null;
    const p = u.pathname || '';
    if (p === '/document' || p.startsWith('/document/')) return 'Google Docs';
    if (p === '/spreadsheets' || p.startsWith('/spreadsheets/')) return 'Google Sheets';
    if (p === '/presentation' || p.startsWith('/presentation/')) return 'Google Slides';
    if (p === '/drawings' || p.startsWith('/drawings/')) return 'Google Drawings';
    return null;
  } catch {
    return null;
  }
}

export function isGoogleDocsCanvasUrl(url) {
  return googleWorkspaceCanvasApp(url) !== null;
}

const LANG_COPY = {
  ne: { mark: 'न', title: 'Nepali keyboard', tryLabel: 'Try it, type “ma ghar jaanchhu”', dandaHint: 'Press “.” after a Nepali word' },
  hi: { mark: 'ह', title: 'Hinglish keyboard', tryLabel: 'Try it, type “namaste kaise ho”', dandaHint: 'Press “.” after a Hindi word' },
};
(async () => {
  $('ver').textContent = 'v' + chrome.runtime.getManifest().version + ' · no network · no tracking';
  const v = await chrome.storage.local.get(['enabled', 'lang', 'danda', 'bar', 'vkb', 'chatKeep', 'disabledHosts', 'pref', 'enWords', SCRATCHPAD_STORAGE_KEY]);
  const paintLearned = (p, e) => { $('learned').textContent = Object.keys(p || {}).length + ' choices · ' + Object.keys(e || {}).length + ' English words'; };
  paintLearned(v.pref, v.enWords);
  let undoSnap = null;
  $('forget').addEventListener('click', async () => {
    const cur = await chrome.storage.local.get(['pref', 'enWords']);
    undoSnap = { pref: { ...(cur.pref || {}) }, enWords: { ...(cur.enWords || {}) } };
    await chrome.storage.local.set({ pref: {}, enWords: {} });
    $('learned').textContent = 'Cleared';
    $('forget').hidden = true;
    $('undo').hidden = false;
  });
  $('undo').addEventListener('click', async () => {
    if (!undoSnap) return;
    const snap = undoSnap;
    undoSnap = null;
    await chrome.storage.local.set({ pref: snap.pref, enWords: snap.enWords });
    paintLearned(snap.pref, snap.enWords);
    $('undo').hidden = true;
    $('forget').hidden = false;
  });
  let tabUrl = '';
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    tabUrl = (tab && typeof tab.url === 'string') ? tab.url : '';
  } catch { /* restricted or unavailable tab */ }
  const allowFileAccess = tabUrl.toLowerCase().startsWith('file:') ? await isAllowedFileAccess() : false;
  const pageStatus = classifyTabUrl(tabUrl, { allowFileAccess });
  const host = pageStatus.restricted ? '' : pageStatus.host;
  const workspaceApp = !pageStatus.restricted ? googleWorkspaceCanvasApp(tabUrl) : null;
  const canvasBanner = $('canvasBanner');
  if (canvasBanner) {
    canvasBanner.hidden = !workspaceApp;
    const bannerTitle = $('canvasBannerTitle');
    if (bannerTitle && workspaceApp) bannerTitle.textContent = `${workspaceApp} uses a canvas editor`;
  }
  const statusChip = $('statusChip');
  if (statusChip && statusChip.classList) statusChip.classList.toggle('warn', !!workspaceApp);
  const off = new Set(v.disabledHosts || []);
  let lang = v.lang || 'ne';
  $('enabled').checked = v.enabled !== false; $('danda').checked = v.danda !== false; $('bar').checked = v.bar !== false;
  if ($('vkb')) $('vkb').checked = !!v.vkb;
  if ($('chatKeep')) $('chatKeep').checked = v.chatKeep !== false;
  if (pageStatus.restricted) {
    $('siteRow').hidden = true;
    $('siteStatusRow').hidden = false;
    $('siteStatusTitle').textContent = pageStatus.title;
    $('siteStatusDetail').textContent = pageStatus.detail;
    $('siteoff').checked = false;
    $('siteoff').disabled = true;
  } else {
    $('siteRow').hidden = false;
    $('siteStatusRow').hidden = true;
    $('host').textContent = host || 'this site';
    $('siteoff').checked = off.has(host);
    $('siteoff').disabled = !host;
  }
  const paintLang = () => {
    document.querySelectorAll('#lang button').forEach((b) => b.classList.toggle('on', b.dataset.v === lang));
    const c = LANG_COPY[lang] || LANG_COPY.ne;
    document.title = c.title;
    $('mark').textContent = c.mark;
    $('title').textContent = c.title;
    $('tryLabel').textContent = workspaceApp ? 'Scratchpad · auto-saved' : c.tryLabel;
    $('dandaHint').textContent = c.dandaHint;
  };
  paintLang();
  getCommands().then((cmds) => {
    const cmd = cmds.find((c) => c && c.name === 'toggle-keyboard');
    if (cmd) renderShortcut($('toggleKey'), cmd.shortcut || '');
  });
  const save = async () => {
    if (host) { $('siteoff').checked ? off.add(host) : off.delete(host); }
    const vkbEl = $('vkb');
    const chatKeepEl = $('chatKeep');
    await chrome.storage.local.set({
      enabled: $('enabled').checked,
      lang,
      danda: $('danda').checked,
      bar: $('bar').checked,
      ...(vkbEl ? { vkb: vkbEl.checked } : {}),
      ...(chatKeepEl ? { chatKeep: chatKeepEl.checked } : {}),
      disabledHosts: [...off],
    });
    chrome.action.setBadgeText({ text: $('enabled').checked ? '' : 'off' });
  };
  for (const id of ['enabled', 'bar', 'vkb', 'danda', 'siteoff']) { const el = $(id); if (el) el.addEventListener('change', save); }
  const chatKeepEl = $('chatKeep');
  if (chatKeepEl) {
    chatKeepEl.addEventListener('change', async () => {
      await save();
      await call({ t: 'tlm:setChatKeep', enabled: chatKeepEl.checked });
    });
  }
  document.querySelectorAll('#lang button').forEach((b) => b.addEventListener('click', () => { lang = b.dataset.v; paintLang(); save(); }));
  let copyTimer = 0;
  let draftTimer = 0;
  let draftDirty = false;
  const tryEl = $('try');
  const copyBtn = $('copyTry');
  const clearBtn = $('clearTry');
  const draftStatus = $('draftStatus');
  const syncScratchpadActions = () => {
    const hasText = !!(tryEl && tryEl.value);
    if (copyBtn) copyBtn.disabled = !hasText;
    if (clearBtn) clearBtn.disabled = !hasText;
  };
  const saveDraftNow = async () => {
    if (!tryEl) return;
    draftDirty = false;
    const text = tryEl.value || '';
    try { await chrome.storage.local.set({ [SCRATCHPAD_STORAGE_KEY]: text }); } catch { /* ignore */ }
    if (draftStatus) draftStatus.textContent = text ? 'Draft saved locally' : '';
  };
  const flushDraft = () => {
    if (!draftDirty) return;
    clearTimeout(draftTimer);
    draftTimer = 0;
    saveDraftNow();
  };
  if (tryEl) {
    const restored = typeof v[SCRATCHPAD_STORAGE_KEY] === 'string' ? v[SCRATCHPAD_STORAGE_KEY] : '';
    tryEl.value = restored;
    syncScratchpadActions();
    if (draftStatus) draftStatus.textContent = restored ? 'Draft saved locally' : '';
    tryEl.addEventListener('input', () => {
      syncScratchpadActions();
      draftDirty = true;
      clearTimeout(draftTimer);
      draftTimer = setTimeout(() => {
        draftTimer = 0;
        saveDraftNow();
      }, DRAFT_SAVE_DEBOUNCE_MS);
    });
  }
  if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
    window.addEventListener('pagehide', flushDraft);
  }
  if (typeof document.addEventListener === 'function') {
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'hidden') flushDraft();
    });
  }
  if (clearBtn) {
    clearBtn.addEventListener('click', async () => {
      if (!tryEl) return;
      clearTimeout(draftTimer);
      draftTimer = 0;
      draftDirty = false;
      tryEl.value = '';
      syncScratchpadActions();
      try { await chrome.storage.local.set({ [SCRATCHPAD_STORAGE_KEY]: '' }); } catch { /* ignore */ }
      if (draftStatus) draftStatus.textContent = 'Draft cleared';
      tryEl.focus();
    });
  }
  if (copyBtn) {
    copyBtn.addEventListener('click', async () => {
      const text = tryEl ? tryEl.value : '';
      if (!text) return;
      try {
        await navigator.clipboard.writeText(text);
        copyBtn.textContent = 'Copied';
      } catch {
        copyBtn.textContent = 'Failed';
      }
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => { copyBtn.textContent = 'Copy'; }, 1500);
    });
  }
  const openBtn = $('openWebWriter');
  if (openBtn) {
    openBtn.addEventListener('click', () => {
      if (chrome.tabs && typeof chrome.tabs.create === 'function') chrome.tabs.create({ url: WEB_WRITER_URL });
      else window.open(WEB_WRITER_URL, '_blank', 'noopener');
    });
  }
  setTimeout(() => tryEl && tryEl.focus(), 60);

  async function health() {   // lightweight readiness ping through service worker -> engine -> back
    $('dot').className = 'dot'; $('stat').textContent = 'Starting model…'; $('diag').classList.remove('on');
    const r = await call({ t: 'tlm:ping' });
    if (r && r.ready) {
      if (workspaceApp) {
        $('dot').className = 'dot warn'; $('stat').textContent = `Limited on ${workspaceApp}`;
      } else {
        $('dot').className = 'dot ok'; $('stat').textContent = 'Ready';
      }
    } else {
      $('dot').className = 'dot bad'; $('stat').textContent = 'Model not running';
      $('why').textContent = String((r && r.error) || 'unknown error').slice(0, 160); $('diag').classList.add('on');
    }
  }
  $('retry').addEventListener('click', async () => { await call({ t: 'bg:restart' }); health(); });
  health();
})();
