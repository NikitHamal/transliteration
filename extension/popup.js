import { VOWELS, CONSONANTS, SPECIALS } from './engine/cheatsheet-data.js';

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};
function syncCopyBtn() {
  const copyBtn = $('copyTry');
  const clearBtn = $('clearTry');
  const input = $('try');
  if (copyBtn && input) copyBtn.disabled = !String(input.value || '').trim();
  if (clearBtn && input) clearBtn.disabled = !input.value;
}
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
  syncCopyBtn();
}
function renderGuide() {
  const vGrid = el('div', 'g-grid');
  for (const v of VOWELS) {
    const cell = el('div', 'g-cell-split');
    const glyph = el('div', 'g-glyph');
    const baseBtn = el('button', 'g-char g-dev', v.dev);
    baseBtn.type = 'button';
    baseBtn.title = `Insert ${v.dev}`;
    baseBtn.setAttribute('aria-label', `Insert vowel ${v.dev} (${v.rom})`);
    baseBtn.addEventListener('mousedown', (e) => e.preventDefault());
    baseBtn.addEventListener('click', () => insertIntoTry(v.dev));
    glyph.append(baseBtn);
    if (v.matra) {
      const mBtn = el('button', 'g-char g-matra', v.matra);
      mBtn.type = 'button';
      mBtn.title = `Insert matra ${v.matra}`;
      mBtn.setAttribute('aria-label', `Insert matra ${v.matra} (${v.rom})`);
      mBtn.addEventListener('mousedown', (e) => e.preventDefault());
      mBtn.addEventListener('click', () => insertIntoTry(v.matra));
      glyph.append(mBtn);
    }
    const rom = el('span', 'g-rom', v.rom);
    rom.setAttribute('aria-hidden', 'true');
    cell.append(glyph, rom);
    vGrid.append(cell);
  }
  $('g-vowels').replaceChildren(vGrid);

  const cGrid = el('div', 'g-grid');
  for (const c of CONSONANTS) {
    const cell = el('button', 'g-cell');
    cell.type = 'button';
    cell.title = `Insert ${c.dev}`;
    cell.setAttribute('aria-label', `Insert consonant ${c.dev} (${c.rom})`);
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
    row.setAttribute('aria-label', `Insert ${s.label} ${s.dev}`);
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
const guideTabBtns = [...document.querySelectorAll('#guide-tabs button')];
const guidePanels = [...document.querySelectorAll('.g-panel')];
function selectGuideTab(tab, focus = false) {
  let activeBtn = null;
  guideTabBtns.forEach((b) => {
    const on = b.dataset.tab === tab;
    b.classList.toggle('on', on);
    b.setAttribute('aria-selected', String(on));
    b.setAttribute('tabindex', on ? '0' : '-1');
    if (on) activeBtn = b;
  });
  guidePanels.forEach((p) => {
    const on = p.id === 'g-' + tab;
    p.classList.toggle('on', on);
    p.hidden = !on;
  });
  if (focus && activeBtn) activeBtn.focus();
}
guideTabBtns.forEach((btn, idx) => {
  btn.addEventListener('click', () => selectGuideTab(btn.dataset.tab, false));
  btn.addEventListener('keydown', (e) => {
    let next = -1;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') next = (idx + 1) % guideTabBtns.length;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') next = (idx - 1 + guideTabBtns.length) % guideTabBtns.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = guideTabBtns.length - 1;
    if (next >= 0) {
      e.preventDefault();
      selectGuideTab(guideTabBtns[next].dataset.tab, true);
    }
  });
});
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
const SHORTCUTS_URL = 'chrome://extensions/shortcuts';
const CANVAS_BANNER_ACTIVE_BODY = 'Direct typing in the document body isn’t supported. Type in the scratchpad below and copy, or open Web Writer.';
const CANVAS_BANNER_PAUSED_BODY = 'Direct typing in the document body isn’t supported. Resume typing to use the scratchpad below, or open Web Writer.';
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
  const v = await chrome.storage.local.get(['enabled', 'lang', 'danda', 'bar', 'vkb', 'chatKeep', 'digits', 'autojoin', 'learn', 'ctx', 'disabledHosts', 'pref', 'enWords', SCRATCHPAD_STORAGE_KEY]);
  const paintLearned = (p, e) => {
    const prefCount = Object.keys(p || {}).length;
    const enCount = Object.keys(e || {}).length;
    $('learned').textContent = prefCount + ' choices · ' + enCount + ' English words';
    $('forget').disabled = prefCount + enCount === 0;
  };
  paintLearned(v.pref, v.enWords);
  const manageBtn = $('manage');
  if (manageBtn) {
    manageBtn.addEventListener('click', () => {
      if (chrome.runtime && typeof chrome.runtime.openOptionsPage === 'function') {
        chrome.runtime.openOptionsPage();
      } else if (chrome.tabs && typeof chrome.tabs.create === 'function' && chrome.runtime && typeof chrome.runtime.getURL === 'function') {
        chrome.tabs.create({ url: chrome.runtime.getURL('options.html') });
      }
    });
  }
  if (chrome.storage && chrome.storage.onChanged && typeof chrome.storage.onChanged.addListener === 'function') {
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area && area !== 'local') return;
      if (changes && ('pref' in changes || 'enWords' in changes)) {
        chrome.storage.local.get(['pref', 'enWords']).then((cur) => {
          paintLearned(cur.pref, cur.enWords);
          if ($('undo') && !$('undo').hidden) {
            $('undo').hidden = true;
            $('forget').hidden = false;
          }
        }).catch(() => {});
      }
    });
  }
  let undoSnap = null;
  $('forget').addEventListener('click', async () => {
    const cur = await chrome.storage.local.get(['pref', 'enWords']);
    const pref = { ...(cur.pref || {}) };
    const enWords = { ...(cur.enWords || {}) };
    if (Object.keys(pref).length + Object.keys(enWords).length === 0) {
      paintLearned(pref, enWords);
      return;
    }
    undoSnap = { pref, enWords };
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
  $('enabled').checked = v.enabled !== false;
  $('danda').checked = v.danda !== false;
  $('bar').checked = v.bar !== false;
  if ($('vkb')) $('vkb').checked = !!v.vkb;
  if ($('chatKeep')) $('chatKeep').checked = v.chatKeep !== false;
  if ($('digits')) $('digits').checked = v.digits !== false;
  if ($('autojoin')) $('autojoin').checked = v.autojoin !== false;
  if ($('learn')) $('learn').checked = v.learn !== false;
  if ($('ctx')) $('ctx').checked = v.ctx !== false;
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
  const langBtns = [...document.querySelectorAll('#lang button')];
  const paintLang = () => {
    const activeIdx = Math.max(0, langBtns.findIndex((b) => b.dataset.v === lang));
    langBtns.forEach((b, idx) => {
      const on = b.dataset.v === lang;
      b.classList.toggle('on', on);
      b.setAttribute('aria-checked', String(on));
      b.setAttribute('tabindex', idx === activeIdx ? '0' : '-1');
    });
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
  let engineState = 'starting';
  let engineError = '';
  const paintStatus = () => {
    const paused = !$('enabled').checked;
    const pausedNotice = $('scratchpadPaused');
    if (pausedNotice) pausedNotice.hidden = !paused;
    const bannerBody = $('canvasBannerBody');
    if (bannerBody && workspaceApp) {
      bannerBody.textContent = paused ? CANVAS_BANNER_PAUSED_BODY : CANVAS_BANNER_ACTIVE_BODY;
    }
    if (engineState === 'starting') {
      $('dot').className = 'dot';
      $('stat').textContent = 'Starting model…';
      $('diag').classList.remove('on');
      return;
    }
    if (engineState === 'error') {
      $('dot').className = 'dot bad';
      $('stat').textContent = 'Model not running';
      $('why').textContent = engineError;
      $('diag').classList.add('on');
      return;
    }
    $('diag').classList.remove('on');
    if (pageStatus.restricted) {
      $('dot').className = 'dot warn';
      $('stat').textContent = 'Unavailable on this page';
    } else if (!$('enabled').checked) {
      $('dot').className = 'dot warn';
      $('stat').textContent = 'Paused · Keyboard off';
    } else if ($('siteoff').checked) {
      $('dot').className = 'dot warn';
      $('stat').textContent = host ? `Paused on ${host}` : 'Paused on this site';
    } else if (workspaceApp) {
      $('dot').className = 'dot warn';
      $('stat').textContent = `Limited on ${workspaceApp}`;
    } else {
      $('dot').className = 'dot ok';
      $('stat').textContent = 'Ready';
    }
  };
  const save = async () => {
    if (host) { $('siteoff').checked ? off.add(host) : off.delete(host); }
    const patch = {
      enabled: $('enabled').checked,
      lang,
      danda: $('danda').checked,
      bar: $('bar').checked,
      disabledHosts: [...off],
    };
    if ($('vkb')) patch.vkb = $('vkb').checked;
    if ($('chatKeep')) patch.chatKeep = $('chatKeep').checked;
    if ($('digits')) patch.digits = $('digits').checked;
    if ($('autojoin')) patch.autojoin = $('autojoin').checked;
    if ($('learn')) patch.learn = $('learn').checked;
    if ($('ctx')) patch.ctx = $('ctx').checked;
    await chrome.storage.local.set(patch);
    call({ t: 'bg:badge', enabled: $('enabled').checked });
    paintStatus();
  };
  for (const id of ['enabled', 'bar', 'vkb', 'danda', 'digits', 'autojoin', 'learn', 'ctx', 'siteoff']) {
    const ctrl = $(id);
    if (ctrl) ctrl.addEventListener('change', save);
  }
  const chatKeepEl = $('chatKeep');
  if (chatKeepEl) {
    chatKeepEl.addEventListener('change', async () => {
      await save();
      await call({ t: 'tlm:setChatKeep', enabled: chatKeepEl.checked });
    });
  }
  langBtns.forEach((b, idx) => {
    b.addEventListener('click', () => { lang = b.dataset.v; paintLang(); save(); });
    b.addEventListener('keydown', (e) => {
      let next = -1;
      if (e.key === 'ArrowRight' || e.key === 'ArrowDown') next = (idx + 1) % langBtns.length;
      else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') next = (idx - 1 + langBtns.length) % langBtns.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = langBtns.length - 1;
      if (next >= 0) {
        e.preventDefault();
        lang = langBtns[next].dataset.v;
        paintLang();
        save();
        langBtns[next].focus();
      }
    });
  });
  let copyTimer = 0;
  let draftTimer = 0;
  let draftDirty = false;
  const tryEl = $('try');
  const copyBtn = $('copyTry');
  const clearBtn = $('clearTry');
  const draftStatus = $('draftStatus');
  const syncScratchpadActions = () => {
    const hasValue = !!(tryEl && tryEl.value);
    const hasNonWhitespace = !!(tryEl && String(tryEl.value || '').trim());
    if (copyBtn) copyBtn.disabled = !hasNonWhitespace;
    if (clearBtn) clearBtn.disabled = !hasValue;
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
  const openShortcutsBtn = $('openShortcuts');
  if (openShortcutsBtn) {
    openShortcutsBtn.addEventListener('click', () => {
      if (chrome.tabs && typeof chrome.tabs.create === 'function') chrome.tabs.create({ url: SHORTCUTS_URL });
    });
  }
  const resumeBtn = $('resumeTyping');
  if (resumeBtn) {
    resumeBtn.addEventListener('click', async () => {
      $('enabled').checked = true;
      await save();
      if (tryEl) tryEl.focus({ preventScroll: true });
    });
  }


  async function health() {   // lightweight readiness ping through service worker -> engine -> back
    engineState = 'starting';
    engineError = '';
    paintStatus();
    const r = await call({ t: 'tlm:ping' });
    if (r && r.ready) {
      engineState = 'ready';
    } else {
      engineState = 'error';
      engineError = String((r && r.error) || 'unknown error').slice(0, 160);
    }
    paintStatus();
  }
  $('retry').addEventListener('click', async () => { await call({ t: 'bg:restart' }); health(); });
  health();
})();
