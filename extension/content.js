// Content script: Romanized -> Devanagari typing in any <input>, <textarea> or contenteditable, on every site.
// Flow: type roman letters -> candidate bar under the caret (top choice pre-selected) ->
//       Space / Enter / Tab / punctuation commits the selected candidate; 1-5 pick; Left/Right/Up/Down move; Backspace right after a commit reverts to Roman; Esc / 0 / the typed-word Esc chip keep the English word as typed (Esc is swallowed so apps like WhatsApp Web do not close the chat).
(() => {
  // Re-injection (extension reloaded / installed while the tab was open): a live instance wins, an orphaned one is disposed.
  const aliveNow = () => { try { return !!chrome.runtime.id; } catch { return false; } };
  if (window.__tlmKeyboard) { if (window.__tlmKeyboard.alive()) return; try { window.__tlmKeyboard.dispose(); } catch { /* orphaned */ } }
  const offs = [];
  const on = (t, f) => { addEventListener(t, f, true); offs.push(() => removeEventListener(t, f, true)); };
  window.__tlmKeyboard = {
    alive: aliveNow,
    dispose: () => {
      offs.forEach((f) => f());
      cancelSoft();
      if (renderRaf) { cancelAnimationFrame(renderRaf); renderRaf = 0; }
      if (scrollRaf) { cancelAnimationFrame(scrollRaf); scrollRaf = 0; }
      endVkbDrag();
      try { host && host.remove(); toastHost && toastHost.remove(); vkbHost && vkbHost.remove(); mirrorDiv && mirrorDiv.remove(); } catch { /* gone */ }
      vkbHost = vkbRoot = vkbPanel = vkbPill = lastEditable = null;
      vkbMinimized = false;
      vkbTargetFrameId = null;
      mirrorDiv = mirrorSpan = mirrorText = mirrorEl = null;
      window.__tlmKeyboard = null;
    },
  };

  const S = { enabled: true, lang: 'ne', danda: true, bar: true, vkb: false, digits: true, autojoin: true, learn: true, ctx: true, off: [], pref: {}, en: {} };   // pref: on-device learned picks, en: words the user keeps in English
  const THEME_CSS = ':host{--p:#185bbb;--onp:#fff;--pc:#d8e2ff;--sc:#dbe2f9;--onsc:#141b2c;--s:#f5f3f7;--s2:#e9e7ec;--on:#1b1b1f;--onv:#44474f;--ol:#75777f;--olv:#c4c6d0;--inv:#303034;--oninv:#f2f0f4}@media (prefers-color-scheme:dark){:host{--p:#aec6ff;--onp:#002e6a;--pc:#004395;--sc:#3f4759;--onsc:#dbe2f9;--s:#1f1f23;--s2:#292a2d;--on:#e3e2e6;--onv:#c4c6d0;--ol:#8e9099;--olv:#44474f;--inv:#e3e2e6;--oninv:#303034}}';
  let toastHost = null, toastTimer = 0;
  function toast(msg, bad, ms) {
    if (window !== window.top) {
      try { chrome.runtime.sendMessage({ t: 'bg:toast', msg: String(msg || ''), bad: !!bad }, () => { void chrome.runtime.lastError; }); } catch { /* orphaned */ }
      return;
    }
    if (!toastHost) {
      toastHost = document.createElement('div'); toastHost.style.cssText = 'all:initial;position:fixed;z-index:2147483647;left:50%;bottom:24px;transform:translateX(-50%);pointer-events:none';
      const r = toastHost.attachShadow({ mode: 'closed' });
      r.innerHTML = `<style>${THEME_CSS}.t{font:400 14px/20px Roboto,system-ui,sans-serif;letter-spacing:.25px;padding:14px 16px;min-width:200px;border-radius:6px;color:var(--oninv);background:var(--inv);box-shadow:0 3px 5px -1px rgba(0,0,0,.2),0 6px 10px rgba(0,0,0,.14),0 1px 18px rgba(0,0,0,.12);opacity:0;transform:translateY(12px);transition:opacity .15s,transform .2s cubic-bezier(.2,0,0,1)}.t.on{opacity:1;transform:none}.t.bad{background:#93000a;color:#ffdad6}</style><div class="t" role="status" aria-live="polite"></div>`;
      toastHost.__t = r.querySelector('.t'); (document.documentElement || document).appendChild(toastHost);
    }
    const t = toastHost.__t; t.textContent = msg; t.classList.toggle('bad', !!bad); t.classList.add('on');
    clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.remove('on'), ms || (bad ? 4000 : 1800));
  }
  const toggleMsg = () => S.lang === 'hi'
    ? (S.enabled ? 'हिन्दी ON' : 'Hinglish typing OFF')
    : (S.enabled ? 'नेपाली ON' : 'Nepali typing OFF');
  let first = true;
  const load = () => chrome.storage.local.get(['enabled', 'lang', 'danda', 'bar', 'vkb', 'vkbTab', 'vkbPos', 'digits', 'autojoin', 'learn', 'ctx', 'disabledHosts', 'pref', 'enWords']).then((v) => {
    const was = S.enabled;
    const prevLang = S.lang;
    const prevCtx = S.ctx;
    const prevTab = vkbTab;
    S.enabled = v.enabled !== false; S.lang = v.lang || 'ne'; S.danda = v.danda !== false; S.bar = v.bar !== false; S.vkb = !!v.vkb;
    S.digits = v.digits !== false; S.autojoin = v.autojoin !== false; S.learn = v.learn !== false; S.ctx = v.ctx !== false;
    S.off = v.disabledHosts || []; S.pref = v.pref || {}; S.en = v.enWords || {};
    if (prevCtx !== S.ctx || prevLang !== S.lang) { cache.clear(); ctxCache.clear(); }
    if (isValidVkbTab(v.vkbTab)) vkbTab = v.vkbTab;
    if (!vkbDragOff && isValidVkbPos(v.vkbPos)) vkbPos = { x: v.vkbPos.x, y: v.vkbPos.y };
    if (!first && was !== S.enabled && document.hasFocus()) toast(toggleMsg());
    first = false; if (!active()) { st.last = null; clear(); }
    if (vkbRoot && (prevLang !== S.lang || prevTab !== vkbTab)) renderVkb();
    syncVkb();
  }).catch(() => {});
  load(); chrome.storage.onChanged.addListener(load);
  let errShown = false;
  let docsNoticeShown = false;
  function workspaceAppFromPath(hostname, pathname) {
    if (hostname !== 'docs.google.com') return null;
    const p = pathname || '';
    if (p === '/document' || p.startsWith('/document/')) return 'Google Docs';
    if (p === '/spreadsheets' || p.startsWith('/spreadsheets/')) return 'Google Sheets';
    if (p === '/presentation' || p.startsWith('/presentation/')) return 'Google Slides';
    if (p === '/drawings' || p.startsWith('/drawings/')) return 'Google Drawings';
    return null;
  }
  function topWorkspaceApp() {
    try {
      if (window.top && window.top.location && window.top.location.hostname === 'docs.google.com') {
        return { known: true, app: workspaceAppFromPath(window.top.location.hostname, window.top.location.pathname) };
      }
    } catch { /* cross-origin or unavailable */ }
    return { known: false, app: null };
  }
  function isWorkspaceIframe() {
    try {
      if (window === window.top) return false;
      const isBlank = location.href === 'about:blank' || location.protocol === 'about:' || !location.hostname;
      if (!isBlank) return false;
      const ao = location.ancestorOrigins;
      if (!ao || !ao.length) return false;
      let hasDocsOrigin = false;
      for (let i = 0; i < ao.length; i++) {
        if (ao[i] === 'https://docs.google.com') { hasDocsOrigin = true; break; }
      }
      if (!hasDocsOrigin) return false;
      const top = topWorkspaceApp();
      if (top.known && !top.app) return false;
      return true;
    } catch {
      return false;
    }
  }
  function currentWorkspaceCanvasApp() {
    try {
      const direct = workspaceAppFromPath(location.hostname, location.pathname);
      if (direct) return direct;
      if (isWorkspaceIframe()) {
        const top = topWorkspaceApp();
        return top.app || 'Google Workspace';
      }
      return null;
    } catch {
      return null;
    }
  }
  function workspaceCanvasMsg(app) {
    return `${app || 'Google Workspace'} canvas isn’t supported — use the extension popup scratchpad to type & copy`;
  }
  const siteOff = () => S.off.includes(location.hostname) || (isWorkspaceIframe() && S.off.includes('docs.google.com'));
  function isGoogleDocsCanvasTarget(t) {
    if (isWorkspaceIframe()) return true;
    if (!t || !(t instanceof Element)) return true;
    if (t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement) return false;
    const tag = (t.tagName || '').toUpperCase();
    return tag !== 'BUTTON' && tag !== 'A' && tag !== 'SELECT';
  }

  const WORD_RE = /[A-Za-z][A-Za-z0-9']*$/;
  const SKIP_TYPES = new Set(['password', 'email', 'url', 'number', 'tel', 'date', 'time', 'color', 'range', 'file', 'checkbox', 'radio', 'hidden']);
  const SKIP_INPUT_MODES = new Set(['numeric', 'decimal', 'tel', 'email', 'url']);
  const SKIP_AUTOCOMPLETE = new Set(['one-time-code', 'cc-number', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-csc', 'tel', 'tel-national', 'tel-country-code', 'postal-code', 'email', 'username', 'current-password', 'new-password']);
  const CODE_ED = '.monaco-editor,.cm-editor,.CodeMirror,.ace_editor,.jp-CodeCell,[data-language]';
  const DELIMS = new Set([' ', 'Enter', 'Tab', ',', '.', '!', '?', ';', ':', ')', '(', '"', '-']);
  const DEV_DIGITS = '०१२३४५६७८९';
  const {
    spanBefore = () => '',
    isGuardedSpan = () => false,
    isSchemePrefix = () => false,
    isWwwPrefix = () => false,
    shouldSkipNumeralConversion = () => false,
  } = globalThis.__tlmGuard || {};
  const VKB_DATA = globalThis.__tlmKeyboardData || null;
  const {
    DEVA_RE = /[\u0900-\u097F]/,
    contextWordsBefore = () => [],
    mergeContextCandidates = () => null,
    shouldAutoJoin = () => false,
  } = globalThis.__tlmComposeContext || {};
  const {
    romanizeWord = (w) => w,
  } = globalThis.__tlmTools || {};

  const DEVA_WORD_CHAR_RE = /[\u0900-\u0963\u0970-\u097F\u200c\u200d]/;
  const DEVA_LETTER_RE = /[\u0900-\u0963\u0970-\u097F]/;
  const HISTORY_MAX = 200;
  const RECONV_MAX_CANDS = 7;

  const st = { el: null, word: '', cands: [], sel: 0, selMoved: false, seq: 0, skip: '', converted: false, loading: false, pending: null, last: null, reconv: null };
  const cache = new Map();           // `${lang}|${word}` -> cands
  const ctxCache = new Map();        // `${lang}|${context}|${word}` -> cands
  const commitHistory = new Map();   // per-tab in-memory ring buffer: devWord -> typed Roman (never persisted)

  function recordCommitHistory(devWord, roman) {
    if (!devWord || !roman || devWord === roman || !DEVA_RE.test(devWord)) return;
    commitHistory.delete(devWord);
    commitHistory.set(devWord, roman);
    if (commitHistory.size > HISTORY_MAX) commitHistory.delete(commitHistory.keys().next().value);
  }
  function romanOf(word) {
    if (!word) return '';
    if (commitHistory.has(word)) return commitHistory.get(word);
    if (S.learn && S.pref) {
      const prefix = S.lang + '|';
      for (const [k, v] of Object.entries(S.pref)) {
        if (k.startsWith(prefix) && v === word) return k.slice(prefix.length);
      }
    }
    return romanizeWord(word);
  }

  // ---------------------------------------------------------------- editable helpers
  function composedTarget(e) {
    if (!e) return null;
    const path = typeof e.composedPath === 'function' ? e.composedPath() : null;
    if (path && path.length) {
      for (const n of path) {
        if (n instanceof Element) return n;
        if (n && n.nodeType === 3 && n.parentElement instanceof Element) return n.parentElement;
      }
    }
    const t = e.target;
    if (t instanceof Element) return t;
    if (t && t.nodeType === 3 && t.parentElement instanceof Element) return t.parentElement;
    return t || null;
  }
  function selectionFor(el) {
    if (el && typeof el.getRootNode === 'function') {
      const r = el.getRootNode();
      if (r && typeof r.getSelection === 'function') {
        const sel = r.getSelection();
        if (sel) return sel;
      }
    }
    return typeof getSelection === 'function' ? getSelection() : null;
  }
  function deepActiveElement(rootDoc = document) {
    let cur = rootDoc && rootDoc.activeElement;
    const seen = new Set();
    while (cur && cur.shadowRoot && cur.shadowRoot.activeElement && !seen.has(cur)) {
      seen.add(cur);
      cur = cur.shadowRoot.activeElement;
    }
    return cur || null;
  }
  function inputModeOf(el) {
    const raw = (el && (el.inputMode || (typeof el.getAttribute === 'function' && el.getAttribute('inputmode')))) || '';
    return String(raw).trim().toLowerCase();
  }
  function hasSkippedAutocomplete(el) {
    const raw = (el && (el.autocomplete || (typeof el.getAttribute === 'function' && el.getAttribute('autocomplete')))) || '';
    const s = String(raw).trim().toLowerCase();
    if (!s) return false;
    for (const tok of s.split(/\s+/)) {
      if (SKIP_AUTOCOMPLETE.has(tok)) return true;
    }
    return false;
  }
  function editableOf(t) {
    if (isWorkspaceIframe()) return null;
    if (!(t instanceof Element)) return null;
    if (t instanceof HTMLTextAreaElement) return t.readOnly || t.disabled || SKIP_INPUT_MODES.has(inputModeOf(t)) ? null : t;
    if (t instanceof HTMLInputElement) {
      if (t.readOnly || t.disabled || SKIP_TYPES.has((t.type || 'text').toLowerCase()) || SKIP_INPUT_MODES.has(inputModeOf(t)) || hasSkippedAutocomplete(t)) return null;
      return t;
    }
    const ce = t.isContentEditable ? (t.closest('[contenteditable]:not([contenteditable="false"])') || t) : null;
    if (ce && (ce.closest(CODE_ED) || SKIP_INPUT_MODES.has(inputModeOf(ce)) || (t !== ce && SKIP_INPUT_MODES.has(inputModeOf(t))))) return null;
    return ce;
  }
  // Caret position as (text node, offset). Rich editors often park the caret on an element boundary, so resolve it to text.
  function caretPos(el) {
    const sel = selectionFor(el); if (!sel || !sel.rangeCount || !sel.isCollapsed) return null;
    let n = sel.anchorNode, o = sel.anchorOffset;
    if (!n || !el.contains(n)) return null;
    if (n.nodeType !== 3) {
      let c = o > 0 ? n.childNodes[o - 1] : null;
      while (c && c.nodeType !== 3) c = c.lastChild;
      if (!c) return null;
      n = c; o = c.data.length;
    }
    return { node: n, offset: o };
  }
  function textBeforeCaret(el) {
    if ('value' in el) { const a = el.selectionStart, b = el.selectionEnd; return a === b && a !== null ? el.value.slice(0, a) : null; }
    const p = caretPos(el); return p ? p.node.data.slice(0, p.offset) : null;
  }
  function textBeforeSelectionStart(el) {
    if ('value' in el) { const a = el.selectionStart; return typeof a === 'number' ? el.value.slice(0, a) : null; }
    const sel = selectionFor(el); if (!sel || !sel.rangeCount) return null;
    const range = typeof sel.getRangeAt === 'function' ? sel.getRangeAt(0) : null;
    let n = range ? range.startContainer : sel.anchorNode;
    let o = range ? range.startOffset : sel.anchorOffset;
    if (!n || !el.contains(n)) return null;
    if (n.nodeType !== 3) {
      let c = o > 0 ? n.childNodes[o - 1] : null;
      while (c && c.nodeType !== 3) c = c.lastChild;
      if (!c) return '';
      n = c; o = c.data.length;
    }
    return n.data.slice(0, o);
  }
  function devaWordAtCaret(el) {
    if (!el || !editableOf(el)) return null;
    if (isVal(el)) {
      const a = el.selectionStart, b = el.selectionEnd;
      if (a === null || a !== b) return null;
      const v = el.value;
      let s = a, e = a;
      while (s > 0 && DEVA_WORD_CHAR_RE.test(v[s - 1])) s--;
      while (e < v.length && DEVA_WORD_CHAR_RE.test(v[e])) e++;
      const word = v.slice(s, e);
      if (!word || !DEVA_LETTER_RE.test(word)) return null;
      return { el, word, start: s, end: e, beforeWord: v.slice(0, s), node: null };
    }
    let p = caretPos(el);
    if (!p) {
      const sel = selectionFor(el);
      if (sel && sel.rangeCount && sel.isCollapsed && sel.anchorNode && el.contains(sel.anchorNode) && sel.anchorNode.nodeType !== 3) {
        let c = sel.anchorNode.childNodes[sel.anchorOffset] || null;
        while (c && c.nodeType !== 3) c = c.firstChild;
        if (c && c.nodeType === 3) p = { node: c, offset: 0 };
      }
    }
    if (!p) return null;
    const v = p.node.data;
    let s = p.offset, e = p.offset;
    while (s > 0 && DEVA_WORD_CHAR_RE.test(v[s - 1])) s--;
    while (e < v.length && DEVA_WORD_CHAR_RE.test(v[e])) e++;
    const word = v.slice(s, e);
    if (!word || !DEVA_LETTER_RE.test(word)) return null;
    let beforeWord = v.slice(0, s);
    if (!beforeWord.trim() && typeof document.createRange === 'function') {
      try {
        const r = document.createRange();
        r.setStart(el, 0); r.setEnd(p.node, s);
        const fullBefore = r.toString();
        if (fullBefore) beforeWord = fullBefore;
      } catch { /* fallback to local text node prefix */ }
    }
    return { el, word, start: s, end: e, beforeWord, node: p.node };
  }
  function moveCaretTo(el, node, offset) {
    if (isVal(el)) { el.setSelectionRange(offset, offset); return true; }
    const sel = selectionFor(el);
    if (!sel || !node || !node.isConnected) return false;
    const nr = document.createRange();
    nr.setStart(node, offset); nr.setEnd(node, offset);
    sel.removeAllRanges(); sel.addRange(nr);
    return true;
  }
  // ---- text insertion. Rich editors (WhatsApp Web = Lexical, ProseMirror, Slate, Draft) read their own model on a
  // *selectionchange* event, so after we move the DOM selection we must let that event land before inserting;
  // plain <input>/<textarea> are synchronous. Both paths end in execCommand('insertText') so undo + framework events work.
  const isVal = (el) => 'value' in el;
  const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));
  function execInsert(text) { try { return document.execCommand('insertText', false, text); } catch { return false; } }
  function selectBack(el, n) {
    if (isVal(el)) { const p = el.selectionStart; el.setSelectionRange(p - n, p); return; }
    const p = caretPos(el), sel = selectionFor(el);
    if (!p || !sel) return;
    const nr = document.createRange();
    nr.setStart(p.node, p.offset - n); nr.setEnd(p.node, p.offset); sel.removeAllRanges(); sel.addRange(nr);
  }
  function settle() {
    return new Promise((res) => {
      let done = false; const f = () => { if (done) return; done = true; document.removeEventListener('selectionchange', f); setTimeout(res, 0); };
      document.addEventListener('selectionchange', f); setTimeout(f, 40);
    });
  }
  const isDraft = (el) => !!(el.closest && el.closest('.DraftEditor-root,.public-DraftEditor-content,[data-contents="true"]'));
  function pasteInsert(el, text) {
    try { const dt = new DataTransfer(); dt.setData('text/plain', text); return !el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true })); } catch { return false; }
  }
  function valueFallback(el, text) {
    const p = el.selectionStart; el.setRangeText(text, p, el.selectionEnd, 'end');
    el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text }));
  }
  function replaceSync(el, n, text) {            // inputs / textareas only
    if (n > 0) selectBack(el, n);
    if (!execInsert(text)) valueFallback(el, text);
  }
  async function replaceAsync(el, n, text, roman) {   // any editable (the only safe path for rich editors)
    if (n > 0) { selectBack(el, n); if (!isVal(el)) await settle(); }
    if (!isVal(el) && isDraft(el) && pasteInsert(el, text)) { await tick(12); return; }   // Draft.js (X, Facebook) keeps its own model: a synthetic paste is the one edit it always applies cleanly
    let ok = execInsert(text);
    if (isVal(el)) { if (!ok) valueFallback(el, text); return; }
    await tick(12);
    if (ok && roman) { const b = textBeforeCaret(el); if (b !== null && b.endsWith(roman) && !text.endsWith(roman) && !/[\u0900-\u097F]/.test(b.slice(-text.length))) ok = false; }   // editor swallowed it
    if (!ok) pasteInsert(el, text);
  }
  async function pressEnter(el) {
    const ev = new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true });
    ev.__tlmReplay = true;
    const notPrevented = el.dispatchEvent(ev);      // lets chat apps (WhatsApp, Slack) send; a page that ignores synthetic keys falls through
    if (notPrevented) {
      if (el instanceof HTMLTextAreaElement || !isVal(el)) { if (!document.execCommand('insertParagraph')) execInsert('\n'); }
      else if (el.form && el.form.requestSubmit) { try { el.form.requestSubmit(); } catch { /* ignore */ } }
    }
  }

  // ---------------------------------------------------------------- engine access
  function ask(msg) {
    return new Promise((res) => {
      try { chrome.runtime.sendMessage(msg, (r) => res(chrome.runtime.lastError ? { error: chrome.runtime.lastError.message } : r || {})); }
      catch (e) { res({ error: String(e) }); }
    });
  }
  const ENGINE_ERR_MSG = 'Keyboard engine unavailable — open the extension popup and click Restart engine';
  async function candidatesFor(word, n = 5) {
    const key = n === 5 ? S.lang + '|' + word : S.lang + '|' + n + '|' + word;
    if (cache.has(key)) return cache.get(key);
    const r = await ask({ t: 'tlm:cands', word, lang: S.lang, n });
    if (r && r.error && !errShown && /engine|timeout|Extension context/i.test(r.error)) { errShown = true; toast(ENGINE_ERR_MSG, true); }
    if (r && r.cands && r.cands.length) { errShown = false; cache.set(key, r.cands); if (cache.size > 800) cache.delete(cache.keys().next().value); return r.cands; }
    return null;
  }
  async function contextCandidatesFor(word, context, plain, n = 5) {
    if (!S.ctx || S.lang !== 'ne' || !context || !word) return null;
    const key = n === 5 ? S.lang + '|' + context + '|' + word : S.lang + '|' + n + '|' + context + '|' + word;
    if (ctxCache.has(key)) return ctxCache.get(key);
    const r = await ask({ t: 'tlm:ctxcands', context, word, lang: S.lang, n });
    if (r && Array.isArray(r.cands) && r.cands.length) {
      const merged = mergeContextCandidates(r.cands, plain, n);
      if (merged && merged.length) {
        ctxCache.set(key, merged);
        if (ctxCache.size > 800) ctxCache.delete(ctxCache.keys().next().value);
        return merged;
      }
    }
    return null;
  }

  // ---------------------------------------------------------------- on-device learning (never leaves the browser)
  const lw = (w) => w.toLowerCase();
  let saveT = 0;
  const persist = () => { clearTimeout(saveT); saveT = setTimeout(() => { try { chrome.storage.local.set({ pref: S.pref, enWords: S.en }); } catch { /* orphaned */ } }, 400); };
  const trim = (o, max) => { const k = Object.keys(o); for (let i = 0; i < k.length - max; i++) delete o[k[i]]; };
  function learnEn(w) {                      // the user keeps this word in English -> it stays English next time (Latin chip pre-selected)
    if (!S.learn || !w || w.length < 2 || S.en[lw(w)]) return;
    S.en[lw(w)] = 1; delete S.pref[S.lang + '|' + w]; trim(S.en, 3000); persist();
  }
  function learnPick(w, c, sel) {            // an explicit non-default choice is remembered and ranked first from now on
    if (!S.learn || !w || !c) return; let ch = false;
    if (S.en[lw(w)]) { delete S.en[lw(w)]; ch = true; }
    const k = S.lang + '|' + w;
    if (sel > 0 && S.pref[k] !== c) { delete S.pref[k]; S.pref[k] = c; trim(S.pref, 5000); ch = true; }
    if (ch) persist();
  }
  function rank(w, c) {
    if (!S.learn) return c;
    const p = S.pref[S.lang + '|' + w]; if (!p) return c;
    const i = c.indexOf(p); if (i === 0) return c;
    const r = c.slice(); if (i > 0) r.splice(i, 1); else r.pop(); r.unshift(p); return r;
  }

  // ---------------------------------------------------------------- candidate bar (closed shadow root)
  let host = null, root = null, barEl = null;
  const MIRROR_PROPS = ['fontFamily', 'fontSize', 'fontWeight', 'fontStyle', 'letterSpacing', 'textTransform', 'wordSpacing', 'textIndent', 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'borderTopWidth', 'borderRightWidth', 'borderBottomWidth', 'borderLeftWidth', 'boxSizing', 'lineHeight', 'tabSize'];
  let mirrorDiv = null, mirrorText = null, mirrorSpan = null;
  let mirrorEl = null, mirrorWidth = -1, mirrorLineHeight = 20, mirrorStyleDirty = true;
  let scrollRaf = 0, renderRaf = 0, softT = 0;
  const cancelSoft = () => { if (softT) { clearTimeout(softT); softT = 0; } };
  function ensureMirror() {
    if (!mirrorDiv) {
      mirrorDiv = document.createElement('div');
      mirrorDiv.style.cssText = 'position:fixed;visibility:hidden;pointer-events:none;word-wrap:break-word;overflow:hidden;left:-9999px;top:0';
      mirrorText = document.createTextNode('');
      mirrorSpan = document.createElement('span');
      mirrorSpan.textContent = '\u200b';
      mirrorDiv.appendChild(mirrorText);
      mirrorDiv.appendChild(mirrorSpan);
    }
    const parent = document.body || document.documentElement;
    if (!mirrorDiv.isConnected && parent) {
      parent.appendChild(mirrorDiv);
      mirrorStyleDirty = true;
    }
    return mirrorDiv;
  }
  function invalidateMirrorStyle() {
    mirrorStyleDirty = true;
  }
  function ensureBar() {
    if (host) return;
    host = document.createElement('div'); host.style.cssText = 'all:initial;position:fixed;z-index:2147483647;left:0;top:0;pointer-events:none';
    root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = `<style>
      ${THEME_CSS}
      .bar{pointer-events:auto;display:none;align-items:center;gap:2px;padding:4px;border-radius:16px;position:fixed;max-width:94vw;flex-wrap:wrap;
        font:400 20px/24px 'Noto Sans Devanagari','Nirmala UI','Mangal','Kohinoor Devanagari','Roboto',system-ui,sans-serif;
        background:var(--s);color:var(--on);box-shadow:0 1px 2px rgba(0,0,0,.3),0 2px 6px 2px rgba(0,0,0,.15);-webkit-font-smoothing:antialiased}
      .c{position:relative;display:flex;gap:8px;align-items:center;min-height:40px;padding:0 12px;border-radius:12px;cursor:pointer;user-select:none;white-space:nowrap;overflow:hidden}
      .c:hover:before{content:'';position:absolute;inset:0;background:var(--on);opacity:.08}
      .c i{font:500 11px/16px Roboto,system-ui,sans-serif;letter-spacing:.5px;font-style:normal;color:var(--onv);min-width:8px;text-align:center}
      .c.s{background:var(--sc);color:var(--onsc)}.c.s i{color:var(--onsc)}
      .c.en{font:400 15px/20px Roboto,system-ui,sans-serif;letter-spacing:.1px;gap:8px;margin-left:2px}
      .c.en i{border:1px solid var(--ol);border-radius:4px;padding:0 5px;min-width:0;font-size:10px;line-height:16px}
      .c.en.s i{border-color:var(--onsc)}
      .c.cue{min-height:28px;padding:0 10px;font:500 13px/18px 'Noto Sans Devanagari',Roboto,system-ui,sans-serif;gap:6px;border-radius:10px}
      .c.cue i{border:1px solid var(--olv);border-radius:4px;padding:0 4px;font-size:10px;line-height:15px}
      .dv{width:1px;height:24px;background:var(--olv);margin:0 4px;flex:none}
      .hint{padding:8px 12px;color:var(--onv);font:400 13px/20px Roboto,system-ui,sans-serif}
    </style><div class="bar" part="bar"></div>`;
    barEl = root.querySelector('.bar');
    barEl.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const c = e.target.closest('.c');
      if (c) {
        barClick = true; clearTimeout(barClickT); barClickT = setTimeout(() => { barClick = false; }, 400);
        if (c.dataset.cue) openReconversion();
        else pick(+c.dataset.i);
      }
    });
    (document.documentElement || document).appendChild(host);
  }
  function caretRect(el) {
    if (!('value' in el)) { const sel = selectionFor(el); if (sel && sel.rangeCount) { const r = sel.getRangeAt(0).cloneRange(); r.collapse(false); const b = r.getClientRects()[0] || r.getBoundingClientRect(); if (b && (b.width || b.height || b.top)) return b; } return el.getBoundingClientRect(); }
    // cached mirror technique for input/textarea
    const m = ensureMirror();
    const cw = el.clientWidth;
    if (mirrorStyleDirty || mirrorEl !== el || mirrorWidth !== cw) {
      const cs = getComputedStyle(el);
      for (const p of MIRROR_PROPS) m.style[p] = cs[p];
      const ta = el instanceof HTMLTextAreaElement;
      m.style.whiteSpace = ta ? 'pre-wrap' : 'pre';
      m.style.width = (cw + parseFloat(cs.borderLeftWidth) + parseFloat(cs.borderRightWidth)) + 'px';
      mirrorLineHeight = parseFloat(cs.lineHeight) || 20;
      mirrorEl = el;
      mirrorWidth = cw;
      mirrorStyleDirty = false;
    }
    const prefix = el.value.slice(0, el.selectionStart);
    if (mirrorText.data !== prefix) mirrorText.data = prefix;
    const er = el.getBoundingClientRect();
    const x = er.left + mirrorSpan.offsetLeft - el.scrollLeft, y = er.top + mirrorSpan.offsetTop - el.scrollTop, h = mirrorSpan.offsetHeight || mirrorLineHeight;
    return { left: x, top: y, bottom: y + h, right: x, width: 0, height: h };
  }
  function positionBar(rect) {
    if (!st.el || (!st.word && !st.reconv) || !barOpen()) return;
    const r = rect || caretRect(st.el), bw = barEl.offsetWidth, bh = barEl.offsetHeight;
    let x = Math.max(4, Math.min(r.left, innerWidth - bw - 4)), y = r.bottom + 6;
    if (y + bh > innerHeight - 4) y = Math.max(4, r.top - bh - 6);
    barEl.style.left = x + 'px'; barEl.style.top = y + 'px';
  }
  function schedulePosition() {
    if (scrollRaf || renderRaf || (!st.word && !st.reconv) || !barOpen()) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      positionBar();
    });
  }
  const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  function renderNow() {
    const isReconvOpen = !!(st.reconv && st.reconv.mode === 'open');
    if ((!S.bar && !isReconvOpen) || !st.el || (!st.word && !st.reconv)) return hideBar();
    if (!st.reconv && !st.cands.length && !st.loading) return hideBar();
    if (scrollRaf) { cancelAnimationFrame(scrollRaf); scrollRaf = 0; }
    const rect = caretRect(st.el);
    ensureBar();
    if (st.reconv) {
      if (st.reconv.mode === 'cue') {
        barEl.innerHTML = `<div class="c cue" data-cue="1" title="Show Nepali alternatives (Alt+↓)"><span>अ↔</span><i>Alt+↓</i></div>`;
      } else if (!st.cands.length) {
        if (!st.loading) return hideBar();
        barEl.innerHTML = `<div class="hint">loading…</div>`;
      } else {
        st.sel = Math.min(st.sel, st.cands.length);
        const n = st.cands.length;
        barEl.innerHTML = st.cands.map((c, i) => `<div class="c${i === st.sel ? ' s' : ''}" data-i="${i}"><i>${i + 1}</i>${esc(c)}</div>`).join('')
          + `<span class="dv"></span><div class="c en rom${st.sel === n ? ' s' : ''}" data-i="${n}" data-act="roman" title="Edit in Roman"><span>${esc(st.reconv.roman)}</span><i>Edit in Roman</i></div>`;
      }
      barEl.style.display = 'flex';
      positionBar(rect);
      return;
    }
    if (!st.cands.length) {
      barEl.innerHTML = `<div class="hint">${st.loading ? 'loading model…' : ''}</div>`;
    } else {
      st.sel = Math.min(st.sel, st.cands.length);
      const n = st.cands.length;
      barEl.innerHTML = st.cands.map((c, i) => `<div class="c${i === st.sel ? ' s' : ''}" data-i="${i}"><i>${i + 1}</i>${esc(c)}</div>`).join('')
        + `<span class="dv"></span><div class="c en${st.sel === n ? ' s' : ''}" data-i="${n}" title="Keep exactly as typed (English)"><span>${esc(st.word)}</span><i>Esc</i></div>`;
    }
    barEl.style.display = 'flex';
    positionBar(rect);
  }
  const render = renderNow;
  function scheduleRender() {
    const isReconvOpen = !!(st.reconv && st.reconv.mode === 'open');
    if ((!S.bar && !isReconvOpen) || !st.el || (!st.word && !st.reconv) || (!st.reconv && !st.cands.length && !st.loading)) return hideBar();
    if (renderRaf) return;
    let ran = false;
    const id = requestAnimationFrame(() => {
      ran = true;
      renderRaf = 0;
      renderNow();
    });
    if (!ran) renderRaf = id;
  }
  function updateSelection() {
    const isReconvOpen = !!(st.reconv && st.reconv.mode === 'open');
    if ((!S.bar && !isReconvOpen) || !st.el || (!st.word && !st.reconv)) return hideBar();
    if (renderRaf) return;
    if (!barEl || typeof barEl.querySelectorAll !== 'function') { scheduleRender(); return; }
    const chips = barEl.querySelectorAll('.c');
    if (chips.length !== st.cands.length + 1) { scheduleRender(); return; }
    for (let i = 0; i < chips.length; i++) chips[i].classList.toggle('s', i === st.sel);
  }
  function hideBar() {
    if (renderRaf) { cancelAnimationFrame(renderRaf); renderRaf = 0; }
    if (scrollRaf) { cancelAnimationFrame(scrollRaf); scrollRaf = 0; }
    if (barEl) barEl.style.display = 'none';
  }
  const barOpen = () => !!((barEl && barEl.style.display === 'flex') || (renderRaf && (S.bar || (st.reconv && st.reconv.mode === 'open')) && st.el && (st.word || st.reconv)));

  // ---------------------------------------------------------------- floating virtual keyboard (closed shadow root)
  let vkbHost = null, vkbRoot = null, vkbPanel = null, vkbPill = null, lastEditable = null;
  let vkbTab = 'traditional', vkbShift = false, vkbPos = null, vkbDragOff = null, vkbMinimized = false;
  let vkbTargetFrameId = null;
  const VKB_NO_TARGET_MSG = 'Click a text field first to type with the virtual keyboard';
  const VKB_TAB_IDS = new Set(['traditional', 'phonetic', 'symbols']);
  const isValidVkbTab = (tab) => typeof tab === 'string' && (VKB_DATA && Array.isArray(VKB_DATA.VKB_TABS) ? VKB_DATA.VKB_TABS.some((t) => t.id === tab) : VKB_TAB_IDS.has(tab));
  const isValidVkbPos = (pos) => !!(pos && typeof pos === 'object' && typeof pos.x === 'number' && typeof pos.y === 'number' && Number.isFinite(pos.x) && Number.isFinite(pos.y));
  const vkbGripText = () => (S.lang === 'hi' ? '⋮⋮ हिन्दी' : '⋮⋮ नेपाली');
  const vkbPillText = () => (S.lang === 'hi' ? '⌨ हिन्दी' : '⌨ नेपाली');
  const vkbSupported = () => window === window.top && location.protocol !== 'chrome-extension:' && !!VKB_DATA;
  function endVkbDrag() {
    if (vkbDragOff) { vkbDragOff(); vkbDragOff = null; }
  }
  function clampVkbPos(left, top) {
    if (!vkbPanel) return { x: left, y: top };
    const w = vkbPanel.offsetWidth || 456, h = vkbPanel.offsetHeight || 220;
    const maxX = Math.max(8, innerWidth - w - 8);
    const maxY = Math.max(8, innerHeight - h - 8);
    return { x: Math.max(8, Math.min(left, maxX)), y: Math.max(8, Math.min(top, maxY)) };
  }
  function applyVkbPos() {
    if (!vkbPanel || !vkbPos) return;
    vkbPos = clampVkbPos(vkbPos.x, vkbPos.y);
    vkbPanel.style.left = vkbPos.x + 'px';
    vkbPanel.style.top = vkbPos.y + 'px';
    vkbPanel.style.right = 'auto';
    vkbPanel.style.bottom = 'auto';
  }
  function vkbTarget() {
    const activeEl = editableOf(deepActiveElement());
    if (activeEl) return activeEl;
    if (lastEditable && lastEditable.isConnected && editableOf(lastEditable)) return lastEditable;
    return null;
  }
  function vkbInsertTextLocal(el, ch) {
    if (deepActiveElement() !== el && el.focus) el.focus({ preventScroll: true });
    const hasPending = !!(st.word && st.el === el && st.cands.length);
    if (hasPending) {
      if (isVal(el)) { commitSync(el, '', false); replaceSync(el, 0, ch); return; }
      busy = true;
      commitAsync(el, '').then(() => (el.isConnected ? replaceAsync(el, 0, ch) : null)).finally(() => { busy = false; });
      return;
    }
    st.last = null; clear();
    if (isVal(el)) { replaceSync(el, 0, ch); return; }
    busy = true;
    replaceAsync(el, 0, ch).finally(() => { busy = false; });
  }
  function vkbSpaceLocal(el) {
    if (deepActiveElement() !== el && el.focus) el.focus({ preventScroll: true });
    if (st.word && st.el === el && st.cands.length) {
      if (isVal(el)) { commitSync(el, ' ', true); return; }
      busy = true; commitAsync(el, ' ').finally(() => { busy = false; }); return;
    }
    st.last = null; clear();
    if (isVal(el)) { replaceSync(el, 0, ' '); return; }
    busy = true; replaceAsync(el, 0, ' ').finally(() => { busy = false; });
  }
  function vkbEnterLocal(el) {
    if (deepActiveElement() !== el && el.focus) el.focus({ preventScroll: true });
    if (st.word && st.el === el && st.cands.length) {
      if (isVal(el)) { commitSync(el, '', false); pressEnter(el); return; }
      busy = true; commitAsync(el, '').then(() => (el.isConnected ? pressEnter(el) : null)).finally(() => { busy = false; }); return;
    }
    st.last = null; clear(); pressEnter(el);
  }
  function vkbBackspaceLocal(el) {
    if (deepActiveElement() !== el && el.focus) el.focus({ preventScroll: true });
    if (canRevert(el)) { revert(el); return; }
    st.last = null; clear();
    if (isVal(el)) {
      const a = el.selectionStart, b = el.selectionEnd;
      if (a !== b) { replaceSync(el, 0, ''); return; }
      if (a > 0) {
        const chars = [...el.value.slice(0, a)];
        const delLen = chars.length ? chars[chars.length - 1].length : 1;
        replaceSync(el, delLen, '');
      }
      return;
    }
    const sel = selectionFor(el);
    if (sel && !sel.isCollapsed) {
      busy = true; replaceAsync(el, 0, '').finally(() => { busy = false; });
      return;
    }
    const p = caretPos(el);
    if (p && p.offset > 0) {
      const chars = [...p.node.data.slice(0, p.offset)];
      const delLen = chars.length ? chars[chars.length - 1].length : 1;
      busy = true; replaceAsync(el, delLen, '').finally(() => { busy = false; });
    } else {
      try { document.execCommand('delete'); } catch { /* ignore */ }
    }
  }
  function execVkbActionLocal(action, text) {
    if (siteOff()) return false;
    const el = vkbTarget();
    if (!el) return false;
    if (busy) return true;
    if (action === 'insert') {
      if (typeof text !== 'string' || !text) return false;
      vkbInsertTextLocal(el, text);
      return true;
    }
    if (action === 'space') { vkbSpaceLocal(el); return true; }
    if (action === 'enter') { vkbEnterLocal(el); return true; }
    if (action === 'backspace') { vkbBackspaceLocal(el); return true; }
    return false;
  }
  function dispatchVkbAction(action, text) {
    if (siteOff()) return;
    if (editableOf(deepActiveElement())) {
      vkbTargetFrameId = null;
      execVkbActionLocal(action, text);
      return;
    }
    if (typeof vkbTargetFrameId === 'number' && vkbTargetFrameId > 0) {
      const targetFrame = vkbTargetFrameId;
      ask({ t: 'bg:vkbAction', frameId: targetFrame, action, text }).then((r) => {
        if (!r || !r.ok || r.error) {
          if (vkbTargetFrameId === targetFrame) vkbTargetFrameId = null;
          toast(VKB_NO_TARGET_MSG);
        }
      });
      return;
    }
    if (!execVkbActionLocal(action, text)) toast(VKB_NO_TARGET_MSG);
  }
  function vkbInsertText(ch) { dispatchVkbAction('insert', ch); }
  function vkbSpace() { dispatchVkbAction('space'); }
  function vkbEnter() { dispatchVkbAction('enter'); }
  function vkbBackspace() { dispatchVkbAction('backspace'); }
  function ensureVkb() {
    if (vkbHost || !vkbSupported()) return;
    vkbHost = document.createElement('div');
    vkbHost.style.cssText = 'all:initial;position:fixed;z-index:2147483647;left:0;top:0;pointer-events:none';
    vkbRoot = vkbHost.attachShadow({ mode: 'closed' });
    vkbRoot.innerHTML = `<style>
      ${THEME_CSS}
      *{box-sizing:border-box}
      .vkb{pointer-events:auto;position:fixed;right:16px;bottom:16px;width:456px;max-width:calc(100vw - 16px);border-radius:14px;padding:8px 10px 10px;display:none;flex-direction:column;gap:6px;user-select:none;
        background:var(--s);color:var(--on);border:1px solid var(--olv);box-shadow:0 8px 28px rgba(0,0,0,.22),0 2px 6px rgba(0,0,0,.12);
        font:400 13px/1 Roboto,'Noto Sans Devanagari',system-ui,sans-serif;-webkit-font-smoothing:antialiased}
      .vkb.show{display:flex}
      .hdr{display:flex;align-items:center;gap:6px;cursor:grab;padding-bottom:2px;touch-action:none}
      .hdr.drag{cursor:grabbing}
      .grip{font:600 12px/1 'Noto Sans Devanagari',Roboto,sans-serif;color:var(--onv);padding:0 4px;white-space:nowrap}
      .tabs{display:inline-flex;gap:2px;padding:2px;border-radius:8px;background:var(--s2);overflow-x:auto;scrollbar-width:none;flex:1;min-width:0}
      .tabs::-webkit-scrollbar{display:none}
      .tab{border:0;background:transparent;color:var(--onv);font:500 11px/1 Roboto,system-ui,sans-serif;height:24px;padding:0 8px;border-radius:6px;cursor:pointer;white-space:nowrap}
      .tab.on{background:var(--pc);color:var(--on);font-weight:600}
      .min,.x{border:0;background:transparent;color:var(--onv);width:24px;height:24px;border-radius:6px;font:500 16px/1 Roboto,sans-serif;cursor:pointer;display:grid;place-items:center;flex:none}
      .min:hover,.x:hover{background:var(--s2);color:var(--on)}
      .pill{pointer-events:auto;position:fixed;right:16px;bottom:16px;display:none;align-items:center;gap:6px;height:32px;padding:0 12px;border-radius:999px;border:1px solid var(--olv);background:var(--s);color:var(--on);box-shadow:0 4px 14px rgba(0,0,0,.2);font:600 12px/1 'Noto Sans Devanagari',Roboto,system-ui,sans-serif;cursor:pointer;user-select:none}
      .pill:hover{border-color:var(--p);background:var(--s2)}
      .pill.show{display:inline-flex}
      .matras{display:grid;grid-template-columns:repeat(13,minmax(0,1fr));gap:3px}
      .m{border:1px solid var(--olv);background:var(--s2);color:var(--on);height:26px;min-width:0;border-radius:6px;font:500 13px/1 'Noto Sans Devanagari',sans-serif;cursor:pointer;display:grid;place-items:center;padding:0}
      .m:hover{border-color:var(--p)}
      .rows{display:flex;flex-direction:column;gap:4px}
      .row{display:grid;grid-template-columns:repeat(var(--cols,9),minmax(0,1fr));gap:4px}
      .row.narrow{padding:0 18px}
      .k{position:relative;border:1px solid var(--olv);background:var(--s2);color:var(--on);height:32px;min-width:0;border-radius:7px;cursor:pointer;display:flex;align-items:center;justify-content:center;padding:0}
      .k:hover{border-color:var(--p)}
      .k:active,.m:active,.a:active{transform:translateY(1px)}
      .d{font:500 14px/1 'Noto Sans Devanagari',sans-serif}
      .h{position:absolute;top:2px;right:3px;font:400 8px/1 Roboto,sans-serif;color:var(--onv);opacity:.75;pointer-events:none}
      .acts{display:flex;gap:4px;padding-top:2px}
      .a{border:1px solid var(--olv);background:var(--s2);color:var(--on);height:28px;padding:0 10px;border-radius:7px;font:500 11px/1 Roboto,system-ui,sans-serif;cursor:pointer;white-space:nowrap}
      .a:hover{border-color:var(--p)}
      .a.on,.a.ent{background:var(--sc);color:var(--onsc);border-color:var(--p);font-weight:600}
      .a.sp{flex:1;color:var(--onv)}
      [hidden]{display:none!important}
    </style>
    <div class="vkb" role="region" aria-label="Devanagari virtual keyboard">
      <div class="hdr"><span class="grip">${vkbGripText()}</span><div class="tabs" role="tablist" aria-label="Keyboard layout"></div><button type="button" class="min" tabindex="-1" aria-label="Minimize virtual keyboard" title="Minimize on this tab">−</button><button type="button" class="x" tabindex="-1" aria-label="Close virtual keyboard" title="Turn off virtual keyboard everywhere">×</button></div>
      <div class="matras" role="group" aria-label="Matras and marks"></div>
      <div class="rows" role="tabpanel"></div>
      <div class="acts">
        <button type="button" class="a sh" tabindex="-1" data-act="shift" aria-pressed="false">Shift</button>
        <button type="button" class="a sp" tabindex="-1" data-act="space">Space</button>
        <button type="button" class="a" tabindex="-1" data-act="bksp" aria-label="Backspace">Backspace</button>
        <button type="button" class="a ent" tabindex="-1" data-act="enter">Enter</button>
      </div>
    </div>
    <button type="button" class="pill" tabindex="-1" aria-label="Restore virtual keyboard" title="Show virtual keyboard">${vkbPillText()}</button>`;
    vkbPanel = vkbRoot.querySelector('.vkb');
    vkbPill = vkbRoot.querySelector('.pill');
    const hdr = vkbRoot.querySelector('.hdr');
    const tabsEl = vkbRoot.querySelector('.tabs');
    const matrasEl = vkbRoot.querySelector('.matras');
    const minBtn = vkbRoot.querySelector('.min');
    const closeBtn = vkbRoot.querySelector('.x');

    for (const t of VKB_DATA.VKB_TABS) {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'tab'; b.dataset.tab = t.id; b.textContent = t.label;
      b.setAttribute('role', 'tab');
      b.tabIndex = -1;
      b.setAttribute('aria-selected', String(t.id === vkbTab));
      tabsEl.appendChild(b);
    }
    for (const m of VKB_DATA.MATRA_STRIP) {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'm'; b.dataset.dev = m.dev; b.title = m.label; b.textContent = m.dev;
      b.tabIndex = -1;
      b.setAttribute('aria-label', m.label);
      matrasEl.appendChild(b);
    }

    vkbPanel.addEventListener('mousedown', (e) => { e.preventDefault(); });
    vkbPill.addEventListener('mousedown', (e) => { e.preventDefault(); });
    vkbPill.addEventListener('pointerdown', (e) => { e.preventDefault(); });
    vkbPill.addEventListener('click', () => { vkbMinimized = false; syncVkb(); });

    vkbPanel.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      if (e.pointerType === 'mouse' && typeof e.button === 'number' && e.button !== 0) return;
      if (hdr.contains(e.target) && !e.target.closest('button')) {
        endVkbDrag();
        const r = vkbPanel.getBoundingClientRect();
        const startX = e.clientX, startY = e.clientY, origL = r.left, origT = r.top;
        const pointerId = e.pointerId;
        let moved = false;
        hdr.classList.add('drag');
        try { if (typeof hdr.setPointerCapture === 'function' && pointerId !== undefined) hdr.setPointerCapture(pointerId); } catch { /* ignore */ }
        const onMove = (ev) => {
          if (pointerId !== undefined && ev.pointerId !== undefined && ev.pointerId !== pointerId) return;
          moved = true;
          vkbPos = clampVkbPos(origL + (ev.clientX - startX), origT + (ev.clientY - startY));
          applyVkbPos();
        };
        const onEnd = (ev) => {
          if (ev && pointerId !== undefined && ev.pointerId !== undefined && ev.pointerId !== pointerId) return;
          endVkbDrag();
          if (moved && vkbPos) {
            vkbPos = clampVkbPos(vkbPos.x, vkbPos.y);
            applyVkbPos();
            try { chrome.storage.local.set({ vkbPos }); } catch { /* orphaned */ }
          }
        };
        addEventListener('pointermove', onMove, true);
        addEventListener('pointerup', onEnd, true);
        addEventListener('pointercancel', onEnd, true);
        hdr.addEventListener('lostpointercapture', onEnd);
        vkbDragOff = () => {
          hdr.classList.remove('drag');
          removeEventListener('pointermove', onMove, true);
          removeEventListener('pointerup', onEnd, true);
          removeEventListener('pointercancel', onEnd, true);
          hdr.removeEventListener('lostpointercapture', onEnd);
          try {
            if (typeof hdr.releasePointerCapture === 'function' && pointerId !== undefined && (!hdr.hasPointerCapture || hdr.hasPointerCapture(pointerId))) {
              hdr.releasePointerCapture(pointerId);
            }
          } catch { /* ignore */ }
        };
      }
    });

    vkbPanel.addEventListener('click', (e) => {
      const btn = e.target.closest('button');
      if (!btn) return;
      if (btn === minBtn) {
        vkbMinimized = true;
        syncVkb();
        return;
      }
      if (btn === closeBtn) {
        vkbMinimized = false;
        S.vkb = false; syncVkb();
        try { chrome.storage.local.set({ vkb: false }); } catch { /* orphaned */ }
        return;
      }
      if (btn.dataset.tab) {
        vkbTab = btn.dataset.tab;
        renderVkb();
        try { chrome.storage.local.set({ vkbTab }); } catch { /* orphaned */ }
        return;
      }
      if (btn.dataset.dev) { vkbInsertText(btn.dataset.dev); return; }
      const act = btn.dataset.act;
      if (act === 'shift') { vkbShift = !vkbShift; renderVkb(); }
      else if (act === 'space') vkbSpace();
      else if (act === 'bksp') vkbBackspace();
      else if (act === 'enter') vkbEnter();
    });

    (document.documentElement || document).appendChild(vkbHost);
    renderVkb();
  }
  function renderVkb() {
    if (!vkbRoot || !VKB_DATA) return;
    const grip = vkbRoot.querySelector('.grip');
    if (grip) grip.textContent = vkbGripText();
    if (vkbPill) vkbPill.textContent = vkbPillText();
    const isTrad = vkbTab === 'traditional';
    vkbRoot.querySelectorAll('.tab').forEach((b) => {
      const on = b.dataset.tab === vkbTab;
      b.classList.toggle('on', on);
      b.setAttribute('aria-selected', String(on));
    });
    vkbRoot.querySelector('.matras').hidden = vkbTab === 'symbols';
    const sh = vkbRoot.querySelector('.sh');
    sh.hidden = !isTrad;
    sh.classList.toggle('on', isTrad && vkbShift);
    sh.setAttribute('aria-pressed', String(isTrad && vkbShift));

    const rows = isTrad
      ? (vkbShift ? VKB_DATA.TRADITIONAL_LAYOUT.shift : VKB_DATA.TRADITIONAL_LAYOUT.base)
      : (vkbTab === 'phonetic' ? VKB_DATA.PHONETIC_LAYOUT : VKB_DATA.SYMBOLS_LAYOUT);
    const rowsEl = vkbRoot.querySelector('.rows');
    rowsEl.textContent = '';
    for (const row of rows) {
      const rEl = document.createElement('div');
      rEl.className = 'row' + (isTrad && row.length === 7 ? ' narrow' : '');
      rEl.style.setProperty('--cols', String(row.length));
      for (const k of row) {
        const b = document.createElement('button');
        b.type = 'button'; b.className = 'k'; b.dataset.dev = k.dev; b.tabIndex = -1;
        if (k.hint) b.title = `${k.dev} (${k.hint})`;
        const d = document.createElement('span'); d.className = 'd'; d.textContent = k.dev;
        b.appendChild(d);
        if (k.hint) { const h = document.createElement('span'); h.className = 'h'; h.textContent = k.hint; b.appendChild(h); }
        rEl.appendChild(b);
      }
      rowsEl.appendChild(rEl);
    }
    if (vkbPos && vkbPanel && vkbPanel.classList.contains('show')) applyVkbPos();
  }
  function syncVkb() {
    if (!vkbSupported()) return;
    const wsApp = currentWorkspaceCanvasApp();
    if (S.vkb && !siteOff() && wsApp) {
      if (vkbPanel) { vkbPanel.classList.remove('show'); endVkbDrag(); }
      if (vkbPill) vkbPill.classList.remove('show');
      if (!docsNoticeShown) {
        docsNoticeShown = true;
        toast(workspaceCanvasMsg(wsApp), false, 4500);
      }
      return;
    }
    const show = !!(S.vkb && !siteOff());
    if (show) {
      ensureVkb();
      if (vkbMinimized) {
        if (vkbPanel) { vkbPanel.classList.remove('show'); endVkbDrag(); }
        if (vkbPill) vkbPill.classList.add('show');
      } else {
        if (vkbPill) vkbPill.classList.remove('show');
        if (vkbPanel) { vkbPanel.classList.add('show'); if (vkbPos) applyVkbPos(); }
      }
    } else {
      vkbMinimized = false;
      if (vkbPanel) { vkbPanel.classList.remove('show'); endVkbDrag(); }
      if (vkbPill) vkbPill.classList.remove('show');
    }
  }

  // ---------------------------------------------------------------- core logic
  let busy = false; const kq = [];                  // keys typed while an async commit is in flight are replayed in order
  let barClick = false, barClickT = 0;
  const race = (p, ms) => Promise.race([p, new Promise((r) => setTimeout(() => r(null), ms))]);
  function clear() { cancelSoft(); st.word = ''; st.cands = []; st.sel = 0; st.selMoved = false; st.reconv = null; st.seq++; hideBar(); }
  function active() { return S.enabled && !siteOff(); }

  function buildReconvCands(targetWord, roman, rawList) {
    const ranked = rank(roman, rawList || []);
    return [targetWord, ...ranked.filter((x) => x && x !== targetWord)].slice(0, RECONV_MAX_CANDS);
  }
  function showReconvCue(el) {
    if (!active() || !S.bar || st.word || busy || !el || canRevert(el)) {
      if (st.reconv) clear();
      return;
    }
    const hit = devaWordAtCaret(el);
    if (!hit) { if (st.reconv) clear(); return; }
    st.el = el;
    st.reconv = { ...hit, roman: romanOf(hit.word), mode: 'cue' };
    st.cands = [];
    st.sel = 0;
    st.selMoved = false;
    st.loading = false;
    render();
  }
  async function openReconversion(hitOrEl) {
    if (!active() || busy) return false;
    let hit = null;
    if (hitOrEl && typeof hitOrEl.word === 'string' && hitOrEl.el) hit = hitOrEl;
    else if (hitOrEl instanceof Element) hit = devaWordAtCaret(hitOrEl);
    else if (st.reconv && st.reconv.el) hit = devaWordAtCaret(st.reconv.el) || st.reconv;
    if (!hit || !hit.el || !editableOf(hit.el)) return false;
    const roman = romanOf(hit.word);
    if (!roman) return false;
    const el = hit.el, lang = S.lang, seq = ++st.seq;
    st.el = el;
    st.word = '';
    st.reconv = { el, word: hit.word, roman, start: hit.start, end: hit.end, beforeWord: hit.beforeWord, node: hit.node || null, mode: 'open' };
    st.cands = [hit.word];
    st.sel = 0;
    st.selMoved = false;
    st.loading = true;
    render();
    const ctxWords = (S.ctx && lang === 'ne') ? contextWordsBefore(hit.beforeWord, 6) : [];
    const ctxKey = ctxWords.length ? ctxWords.join(' ') : '';
    const plain = await candidatesFor(roman, RECONV_MAX_CANDS);
    if (seq !== st.seq || lang !== S.lang || !st.reconv || st.reconv.mode !== 'open') return true;
    st.loading = false;
    st.cands = buildReconvCands(hit.word, roman, plain || []);
    st.sel = Math.min(st.sel, st.cands.length);
    render();
    if (!plain || !plain.length || !ctxKey) return true;
    const better = await contextCandidatesFor(roman, ctxKey, plain, RECONV_MAX_CANDS);
    if (seq !== st.seq || lang !== S.lang || !st.reconv || st.reconv.mode !== 'open' || !better || !better.length || st.selMoved) return true;
    const next = buildReconvCands(hit.word, roman, better);
    if (next.join('|') === st.cands.join('|')) return true;
    st.cands = next;
    st.sel = Math.min(st.sel, st.cands.length);
    render();
    return true;
  }
  function reconvRangeStillMatches(rec) {
    if (!rec || !rec.el || !rec.el.isConnected) return false;
    if (isVal(rec.el)) return rec.el.value.slice(rec.start, rec.end) === rec.word;
    return !!(rec.node && rec.node.isConnected && rec.node.data.slice(rec.start, rec.end) === rec.word);
  }
  function applyReconversion(i) {
    const rec = st.reconv;
    if (!rec || rec.mode !== 'open' || busy) return;
    const el = rec.el;
    if (!reconvRangeStillMatches(rec)) { clear(); return; }
    if (i === st.cands.length) {
      const roman = rec.roman;
      clear();
      st.last = null; st.skip = ''; st.converted = false;
      el.focus && el.focus({ preventScroll: true });
      if (!moveCaretTo(el, rec.node, rec.end)) return;
      const len = rec.end - rec.start;
      if (isVal(el)) {
        replaceSync(el, len, roman);
        refresh(el);
        return;
      }
      busy = true;
      replaceAsync(el, len, roman).then(() => { if (el.isConnected) return refresh(el); }).finally(() => { busy = false; });
      return;
    }
    const chosen = st.cands[i];
    if (!chosen) return;
    if (chosen === rec.word) { clear(); el.focus && el.focus({ preventScroll: true }); return; }
    learnPick(rec.roman, chosen, i > 0 ? i : 1);
    recordCommitHistory(chosen, rec.roman);
    clear();
    st.last = null; st.skip = '';
    el.focus && el.focus({ preventScroll: true });
    if (!moveCaretTo(el, rec.node, rec.end)) return;
    const len = rec.end - rec.start;
    if (isVal(el)) {
      replaceSync(el, len, chosen);
      return;
    }
    busy = true;
    replaceAsync(el, len, chosen).finally(() => { busy = false; });
  }

  async function refresh(el) {
    if (!active()) { st.last = null; return clear(); }
    const before = textBeforeCaret(el);
    if (isGuardedSpan(spanBefore(before))) { st.skip = ''; st.converted = false; st.last = null; return clear(); }
    const m = before && before.match(WORD_RE);
    if (!m) { st.skip = ''; return clear(); }
    if (st.skip && m[0].startsWith(st.skip)) return clear();      // Esc / English chip: this word stays Latin until a delimiter
    st.skip = ''; st.last = null; st.reconv = null;
    st.el = el; const word = m[0], lang = S.lang, seq = ++st.seq;
    const beforeWord = before.slice(0, before.length - word.length);
    const ctxWords = (S.ctx && lang === 'ne') ? contextWordsBefore(beforeWord, 6) : [];
    const ctxKey = ctxWords.length ? ctxWords.join(' ') : '';
    const fullCtxKey = ctxKey ? lang + '|' + ctxKey + '|' + word : '';
    const hit = cache.get(lang + '|' + word);
    const ctxHit = fullCtxKey ? ctxCache.get(fullCtxKey) : null;
    if (word !== st.word) { st.sel = (S.learn && S.en[lw(word)]) ? 99 : 0; st.selMoved = false; if (!hit && !ctxHit) st.cands = []; }
    st.word = word; st.loading = true;
    if (ctxHit) {
      const next = rank(word, ctxHit);
      const englishSelected = st.cands.length > 0 && st.sel >= st.cands.length;
      st.cands = next; st.sel = englishSelected ? next.length : Math.min(st.sel, next.length); st.loading = false;
      scheduleRender();
      return;
    }
    let plain = hit || null;
    if (hit) {
      st.cands = rank(word, hit); st.sel = Math.min(st.sel, st.cands.length); st.loading = false;
      scheduleRender();
    } else {
      if (S.bar) scheduleRender();
      const pend = candidatesFor(word); st.pending = pend;
      const c = await pend;
      if (seq !== st.seq || lang !== S.lang) return;                 // a newer keystroke superseded this request
      st.loading = false;
      if (c) { plain = c; st.cands = rank(word, c); st.sel = Math.min(st.sel, st.cands.length); } else { st.cands = []; }
      scheduleRender();
    }
    if (!plain || !plain.length || !ctxKey) return;
    const better = await contextCandidatesFor(word, ctxKey, plain);
    if (seq !== st.seq || lang !== S.lang || !better || !better.length) return;
    if (st.selMoved) return;
    const next = rank(word, better);
    if (next.join('|') === st.cands.join('|')) return;
    const englishSelected = st.cands.length > 0 && st.sel >= st.cands.length;
    st.cands = next;
    st.sel = englishSelected ? next.length : Math.min(st.sel, next.length);
    scheduleRender();
  }

  function canJoinBefore(el, beforeWord, w, c) {
    if (!S.autojoin || !shouldAutoJoin(beforeWord, c, S.lang)) return false;
    if (!isVal(el)) {
      const p = caretPos(el);
      if (!p || p.offset < w.length + 1) return false;
    }
    return true;
  }
  function commitSync(el, delim = '', insertDelim = false) {      // inputs: replace the roman word before the browser inserts the delimiter
    const w = st.word, c = st.cands[st.sel];
    if (!w || !c) return false;
    const before = textBeforeCaret(el); if (!before || !before.endsWith(w)) return false;
    const beforeWord = before.slice(0, before.length - w.length);
    const join = canJoinBefore(el, beforeWord, w, c);
    const restore = (join ? beforeWord.slice(-1) : '') + w;
    const replaceLen = join ? w.length + 1 : w.length;
    learnPick(w, c, st.sel); recordCommitHistory(c, w); replaceSync(el, replaceLen, insertDelim ? c + delim : c);
    st.converted = true; clear();
    st.last = { el, text: c, delim, out: c + delim, word: w, restore };
    return true;
  }
  async function commitAsync(el, tail = '') {   // `tail` (a delimiter) is inserted in the same edit so the caret can never jump in between
    const w = st.word, c = st.cands[st.sel];
    if (!w || !c) return false;
    const before = textBeforeCaret(el); if (!before || !before.endsWith(w)) return false;
    const beforeWord = before.slice(0, before.length - w.length);
    const join = canJoinBefore(el, beforeWord, w, c);
    const restore = (join ? beforeWord.slice(-1) : '') + w;
    const replaceLen = join ? w.length + 1 : w.length;
    learnPick(w, c, st.sel); recordCommitHistory(c, w); clear(); await replaceAsync(el, replaceLen, c + tail, w);
    st.converted = true;
    st.last = { el, text: c, delim: tail, out: c + tail, word: w, restore };
    return true;
  }
  const matchOut = (el, before, out) => !!before && before.length >= out.length
    && (before.endsWith(out) || (!isVal(el) && before.slice(-out.length).replace(/\u00a0/g, ' ') === out));
  function canRevert(el) {
    const l = st.last;
    if (!l || l.el !== el || !l.out || !l.word) return false;
    const before = textBeforeCaret(el);
    if (!matchOut(el, before, l.out)) return false;
    if (!isVal(el)) {
      const p = caretPos(el);
      if (!p || p.offset < l.out.length) return false;
    }
    return true;
  }
  function revert(el) {
    const l = st.last;
    if (!l || !canRevert(el)) { st.last = null; return; }
    st.last = null; st.skip = ''; st.converted = false;
    const restore = l.restore || l.word;
    if (isVal(el)) {
      replaceSync(el, l.out.length, restore);
      refresh(el);
      return;
    }
    busy = true;
    replaceAsync(el, l.out.length, restore).then(() => {
      if (el.isConnected) return refresh(el);
    }).finally(() => {
      if (kq.length && el.isConnected) drain(el);
      else busy = false;
    });
  }
  async function feed(el, k) {   // replay one held key, strictly in order
    if (!el.isConnected) return;
    if (DELIMS.has(k)) {
      const before = textBeforeCaret(el), span = spanBefore(before);
      if (isGuardedSpan(span) || (k === ':' && isSchemePrefix(span)) || (k === '.' && isWwwPrefix(span))) {
        st.converted = false; st.last = null; clear();
        if (k === 'Enter') { await pressEnter(el); return; }
        if (k === 'Tab') return;
        await replaceAsync(el, 0, k); return;
      }
      if (st.word && !st.cands.length && st.pending) await race(st.pending, 3000);
      const had = !!(st.word && st.cands[st.sel]);
      const delim = (k === 'Enter' || k === 'Tab') ? '' : (k === '.' && S.danda && (had || st.converted) ? '।' : k);
      const conv = await commitAsync(el, delim);
      if (k === 'Enter') { await pressEnter(el); st.converted = false; st.last = null; return; }
      if (k === 'Tab') {
        if (!conv || !had) {
          if (st.word && st.cands.length && st.sel === st.cands.length) learnEn(st.word);
          st.converted = false; st.last = null; clear();
        }
        return;
      }
      if (!conv || !had) {
        st.last = null;
        const b = textBeforeCaret(el);
        const danda = k === '.' && S.danda && st.converted && b && !isGuardedSpan(spanBefore(b)) && /[\u0900-\u097F]$/.test(b);
        await replaceAsync(el, 0, danda ? '।' : k);
      }
      st.converted = k === '.' ? false : conv;
    } else {
      st.last = null;
      let out = k;
      if (S.digits && S.lang === 'ne' && (!st.word || st.el !== el) && /^[0-9]$/.test(k)) {
        const before = textBeforeSelectionStart(el);
        if (before !== null && !shouldSkipNumeralConversion(spanBefore(before))) out = DEV_DIGITS[+k];
      }
      await replaceAsync(el, 0, out);
      await refresh(el);
    }
  }
  async function drain(el) {
    busy = true;
    try { while (kq.length) await feed(el, kq.shift()); } catch (e) { kq.length = 0; console.warn('tlm', e); } finally { busy = false; }
  }
  function pick(i) {
    if (st.reconv && st.reconv.mode === 'open') { applyReconversion(i); return; }
    const el = st.el; if (!el || busy) return;
    if (i === st.cands.length) { learnEn(st.word); st.skip = st.word; st.converted = false; st.last = null; el.focus && el.focus(); clear(); return; }   // English: leave the text exactly as typed
    if (!st.cands[i]) return;
    st.sel = i; el.focus && el.focus();
    if (isVal(el)) { commitSync(el); st.skip = ''; return; }
    busy = true; commitAsync(el).finally(() => { busy = false; st.skip = ''; });
  }

  on('keydown', (e) => {
    if (e.__tlmReplay) return;
    if (!active() || e.isComposing) return;
    const isReconvShortcut = (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key === 'ArrowDown')
      || (e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && (e.key === 'R' || e.key === 'r' || e.code === 'KeyR'));
    if (isReconvShortcut) {
      const el = editableOf(composedTarget(e));
      if (el && !busy) {
        const hit = devaWordAtCaret(el);
        if (hit) { e.preventDefault(); e.stopImmediatePropagation(); openReconversion(hit); return; }
      }
      return;
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const target = composedTarget(e);
    const el = editableOf(target);
    if (!el) {
      const wsApp = currentWorkspaceCanvasApp();
      if (!docsNoticeShown && wsApp && /^[A-Za-z]$/.test(e.key || '') && isGoogleDocsCanvasTarget(target)) {
        docsNoticeShown = true;
        toast(workspaceCanvasMsg(wsApp), false, 4500);
      }
      return;
    }
    const k = e.key;
    if (busy) { if (k === 'Escape' && (st.word || st.reconv)) { e.preventDefault(); e.stopImmediatePropagation(); escHeld = true; return; } if (k.length === 1 || k === 'Enter') { e.preventDefault(); e.stopImmediatePropagation(); kq.push(k); } return; }
    if (st.reconv && st.reconv.el === el) {
      if (st.reconv.mode === 'open') {
        if (k === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); escHeld = true; clear(); return; }
        if (barOpen()) {
          if (k >= '1' && k <= '7' && st.cands[+k - 1]) { e.preventDefault(); e.stopImmediatePropagation(); pick(+k - 1); return; }
          if (k === '0') { e.preventDefault(); e.stopImmediatePropagation(); pick(st.cands.length); return; }
          if (k === 'ArrowDown' || k === 'ArrowUp' || k === 'ArrowRight' || k === 'ArrowLeft') {
            e.preventDefault(); e.stopImmediatePropagation();
            const next = k === 'ArrowDown' || k === 'ArrowRight';
            st.sel = (st.sel + (next ? 1 : st.cands.length)) % (st.cands.length + 1);
            st.selMoved = true;
            render(); return;
          }
          if (k === 'Enter' || k === ' ') { e.preventDefault(); e.stopImmediatePropagation(); pick(st.sel); return; }
        }
        clear();
      } else if (k === 'Escape' && barOpen()) {
        e.preventDefault(); e.stopImmediatePropagation(); escHeld = true; clear(); return;
      }
    }
    if (!st.word || st.el !== el) {
      if (k === 'Backspace' && !e.shiftKey && canRevert(el)) {
        e.preventDefault(); e.stopImmediatePropagation();
        revert(el);
        return;
      }
      if (S.digits && S.lang === 'ne' && /^[0-9]$/.test(k)) {
        const before = textBeforeSelectionStart(el);
        if (before !== null && !shouldSkipNumeralConversion(spanBefore(before))) {
          e.preventDefault(); e.stopImmediatePropagation();
          st.last = null;
          if (isVal(el)) replaceSync(el, 0, DEV_DIGITS[+k]);
          else { kq.push(k); drain(el); }
          return;
        }
      }
      if (k === '.' && S.danda && st.converted) {   // Nepali full stop after a converted word
        const b = textBeforeCaret(el); if (b && !isGuardedSpan(spanBefore(b)) && /[\u0900-\u097F]$/.test(b)) { e.preventDefault(); e.stopImmediatePropagation(); st.last = null; replaceAsync(el, 0, '।'); st.converted = false; }
      } else if (k === ' ' || k === 'Enter') { st.converted = false; st.last = null; }
      else if (k === 'Backspace' || k === 'Delete' || k === 'Tab' || k === 'Home' || k === 'End' || k === 'PageUp' || k === 'PageDown' || k.startsWith('Arrow')) { st.last = null; }
      return;
    }
    const before = textBeforeCaret(el), span = spanBefore(before);
    if (isGuardedSpan(span) || (k === ':' && isSchemePrefix(span)) || (k === '.' && isWwwPrefix(span)) || k === '/') {
      st.converted = false; st.last = null; clear(); return;
    }
    const ready = st.cands.length > 0;
    if (ready && k >= '1' && k <= '5' && st.cands[+k - 1] && /^[A-Za-z']+$/.test(st.word) && barOpen()) {
      e.preventDefault(); e.stopImmediatePropagation(); pick(+k - 1); return;
    }
    if (ready && barOpen() && (k === 'ArrowDown' || k === 'ArrowUp' || k === 'ArrowRight' || k === 'ArrowLeft')) {
      e.preventDefault(); e.stopImmediatePropagation();
      const next = k === 'ArrowDown' || k === 'ArrowRight';
      st.sel = (st.sel + (next ? 1 : st.cands.length)) % (st.cands.length + 1);
      st.selMoved = true;
      if (st.sel === st.cands.length) st.converted = false;
      updateSelection(); return;
    }
    if (ready && k === '0' && barOpen()) { e.preventDefault(); e.stopImmediatePropagation(); pick(st.cands.length); return; }
    if (k === 'Escape') {            // keep what was typed (English). Swallowed so chat apps (WhatsApp Web: Esc = close chat) never see it.
      e.preventDefault(); e.stopImmediatePropagation(); escHeld = true;
      learnEn(st.word); st.skip = st.word; st.converted = false; st.last = null; clear(); return;
    }
    if (!DELIMS.has(k)) return;
    if (!ready && !st.loading) { st.converted = false; clear(); return; }
    if (ready && st.sel === st.cands.length) learnEn(st.word);     // chose the English chip, then Space: remember it
    if (ready && isVal(el)) {                     // fast synchronous path for plain inputs
      if (k === 'Tab') {
        if (st.sel === st.cands.length) { st.converted = false; st.last = null; clear(); return; }
        commitSync(el, ''); return;
      }
      if (k === '.' && S.danda) { if (commitSync(el, '।', true)) { e.preventDefault(); e.stopImmediatePropagation(); st.converted = false; } return; }
      commitSync(el, k === 'Enter' ? (el instanceof HTMLTextAreaElement ? '\n' : '') : k); return;   // the browser then inserts the delimiter / the app handles Enter itself
    }
    e.preventDefault(); e.stopImmediatePropagation(); kq.push(k); drain(el);   // rich editors / model still loading
  }, true);

  const NAV_KEYS = new Set(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'Backspace', 'Delete']);
  let lastInputEl = null, lastInputPrefix = null;
  on('input', (e) => {
    const el = editableOf(composedTarget(e));
    if (el && !e.isComposing && !busy) {
      cancelSoft();
      const before = textBeforeCaret(el);
      if (st.last && (st.last.el !== el || !matchOut(el, before, st.last.out))) st.last = null;
      lastInputEl = el;
      lastInputPrefix = before;
      refresh(el);
    }
  }, true);
  let escHeld = false;
  const soft = (el) => { cancelSoft(); softT = setTimeout(() => { softT = 0; if (!busy && el.isConnected) refresh(el); }, 16); };
  on('beforeinput', (e) => { if (e.isComposing || busy) return; const el = editableOf(composedTarget(e)); if (el && !isVal(el)) soft(el); }, true);
  on('compositionend', (e) => { const el = editableOf(composedTarget(e)); if (el && !busy) soft(el); }, true);
  on('keyup', (e) => { if (e.key === 'Escape' && escHeld) { escHeld = false; e.preventDefault(); e.stopImmediatePropagation(); } }, true);
  on('keyup', (e) => {
    if (st.reconv && st.reconv.mode === 'open') return;
    if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && st.word && st.cands.length && barOpen()) return;
    const isNav = NAV_KEYS.has(e.key);
    if ((isNav || (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey)) && !busy) {
      const el = editableOf(composedTarget(e));
      if (!el) return;
      if (!isNav && lastInputEl === el && textBeforeCaret(el) === lastInputPrefix) {
        lastInputEl = null; lastInputPrefix = null;
        return;
      }
      lastInputEl = null; lastInputPrefix = null;
      refresh(el);
      if (isNav && !st.word) showReconvCue(el);
    }
  }, true);
  on('click', (e) => {
    if (barClick) {
      barClick = false; clearTimeout(barClickT);
      if (!e.target || e.target === host) return;
    }
    st.last = null;
    const target = composedTarget(e);
    if (target && target.closest && target.closest('a,button')) { clear(); return; }
    const el = editableOf(target);
    if (!el) { if (st.word || st.reconv) clear(); return; }
    if (st.word) refresh(el);
    if (!st.word) showReconvCue(el);
  }, true);
  on('focusin', (e) => {
    const ed = editableOf(composedTarget(e));
    if (ed) {
      lastEditable = ed;
      if (window === window.top) vkbTargetFrameId = null;
      else {
        try { chrome.runtime.sendMessage({ t: 'bg:vkbFocus' }, () => { void chrome.runtime.lastError; }); } catch { /* orphaned */ }
      }
    }
    if (st.last && ed !== st.last.el) st.last = null;
  }, true);
  on('blur', () => {
    invalidateMirrorStyle(); mirrorEl = null; mirrorWidth = -1; lastInputEl = null; lastInputPrefix = null;
    if (!busy) {
      if (active() && st.word && st.el && st.el.isConnected && isVal(st.el)) {
        const before = textBeforeCaret(st.el);
        if (!isGuardedSpan(spanBefore(before)) && st.cands.length > 0) {
          if (st.sel < st.cands.length) commitSync(st.el, '');
          else if (st.sel === st.cands.length) learnEn(st.word);
        }
      }
      st.last = null; clear();
    }
  }, true);
  on('resize', () => { invalidateMirrorStyle(); if ((st.word || st.reconv) && barOpen()) schedulePosition(); if (vkbPos && vkbPanel && vkbPanel.classList.contains('show')) applyVkbPos(); }, true);
  on('scroll', () => { if ((st.word || st.reconv) && barOpen()) schedulePosition(); }, true);

  // ---------------------------------------------------------------- relayed toasts + context menu actions
  const TOOL_LABELS = { fix: 'Fix spelling & spacing', formal: 'Make formal', summary: 'Summarize' };
  const toolLabel = (tool) => TOOL_LABELS[tool] || 'Writing tool';
  function selectedTextIn(el) {
    if (isVal(el)) return el.value.slice(el.selectionStart, el.selectionEnd);
    const sel = selectionFor(el);
    if (!sel || !sel.rangeCount || sel.isCollapsed) return '';
    const range = sel.getRangeAt(0);
    const ancestor = range.commonAncestorContainer || range.startContainer;
    if (!ancestor || !el.contains(ancestor)) return '';
    return sel.toString();
  }
  async function selectAllContentEditable(el) {
    const sel = selectionFor(el);
    if (!sel) return '';
    const range = document.createRange();
    range.selectNodeContents(el);
    sel.removeAllRanges();
    sel.addRange(range);
    await settle();
    return sel.toString();
  }

  chrome.runtime.onMessage.addListener((m, _s, send) => {
    if (!m || m.t !== 'content:toast') return;
    if (window === window.top && m.msg) toast(m.msg, !!m.bad);
    if (send) send({ ok: true });
  });

  chrome.runtime.onMessage.addListener((m, _s, send) => {
    if (!m || m.t !== 'content:vkbTargetFrame') return;
    if (window === window.top && typeof m.frameId === 'number' && m.frameId > 0) {
      vkbTargetFrameId = m.frameId;
      lastEditable = null;
    }
    if (send) send({ ok: true });
  });

  chrome.runtime.onMessage.addListener((m, _s, send) => {
    if (!m || m.t !== 'content:vkbAction') return;
    const ok = execVkbActionLocal(m.action, m.text);
    if (send) send({ ok });
  });

  // ---------------------------------------------------------------- "convert selection" (context menu)
  chrome.runtime.onMessage.addListener((m, _s, send) => {
    if (!m || m.t !== 'content:convertSelection') return;
    if (send) send({ ok: true });
    const el = editableOf(deepActiveElement());
    if (!el) { toast('This field does not support Devanagari conversion', true); return; }
    const text = selectedTextIn(el);
    if (!text.trim()) { toast('Select text to convert to Devanagari'); return; }
    st.last = null;
    ask({ t: 'tlm:convert', text, lang: S.lang, devanagariDigits: S.digits }).then((r) => {
      if (!r || r.error || typeof r.out !== 'string') { toast(ENGINE_ERR_MSG, true); return; }
      if (r.out === text) { toast('No changes were needed'); return; }
      if (el.isConnected) replaceAsync(el, 0, r.out);
    });
  });

  // ---------------------------------------------------------------- writing tools (context menu): selection, or the whole field
  chrome.runtime.onMessage.addListener((m, _s, send) => {
    if (!m || m.t !== 'content:textTool') return;
    if (send) send({ ok: true });
    (async () => {
      const el = editableOf(deepActiveElement());
      if (!el) { toast('This field does not support Nepali writing tools', true); return; }
      let text = selectedTextIn(el);
      if (!text.trim()) {
        if (isVal(el)) { el.select(); text = el.value; }
        else { text = await selectAllContentEditable(el); }
      }
      if (!text.trim()) { toast(`${toolLabel(m.tool)}: field is empty`); return; }
      st.last = null;
      const r = await ask({ t: 'tlm:texttool', tool: m.tool, text });
      if (!r || r.error || typeof r.out !== 'string') { toast(ENGINE_ERR_MSG, true); return; }
      if (r.out === text) { toast(`${toolLabel(m.tool)}: no changes were needed`); return; }
      if (el.isConnected) await replaceAsync(el, 0, r.out);
    })();
  });
})();
