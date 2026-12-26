import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { VOWELS, CONSONANTS, SPECIALS } from '../docs/js/cheatsheet-data.js';
import * as guardMod from '../docs/js/guard.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
const popupJs = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
const contentJs = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
const extReadme = fs.readFileSync(path.join(ROOT, 'extension/README.md'), 'utf8');

/* ---------- Lightweight DOM helpers for popup.js & content.js ---------- */
function createClassList(el) {
  const set = new Set();
  const sync = () => { el._className = [...set].join(' '); };
  return {
    add(...cls) { for (const c of cls) if (c) set.add(c); sync(); },
    remove(...cls) { for (const c of cls) set.delete(c); sync(); },
    contains(c) { return set.has(c); },
    toggle(c, force) {
      const on = force === undefined ? !set.has(c) : !!force;
      if (on) set.add(c); else set.delete(c);
      sync();
      return on;
    },
    _setFromString(s) {
      set.clear();
      for (const c of String(s || '').trim().split(/\s+/)) if (c) set.add(c);
      sync();
    },
  };
}

class MockNode {
  constructor(nodeType) {
    this.nodeType = nodeType;
    this.parentNode = null;
    this.childNodes = [];
    this.isConnected = false;
  }
  _setConnected(val) {
    this.isConnected = val;
    for (const c of this.childNodes) c._setConnected(val);
  }
  appendChild(child) {
    if (child.parentNode) child.remove();
    child.parentNode = this;
    this.childNodes.push(child);
    child._setConnected(this.isConnected);
    return child;
  }
  append(...nodes) {
    for (const n of nodes) {
      if (n == null) continue;
      this.appendChild(typeof n === 'string' ? new MockText(n) : n);
    }
  }
  replaceChildren(...nodes) {
    for (const c of this.childNodes) { c.parentNode = null; c._setConnected(false); }
    this.childNodes.length = 0;
    this.append(...nodes);
  }
  remove() {
    if (!this.parentNode) return;
    const i = this.parentNode.childNodes.indexOf(this);
    if (i >= 0) this.parentNode.childNodes.splice(i, 1);
    this.parentNode = null;
    this._setConnected(false);
  }
  contains(node) {
    let cur = node;
    while (cur) { if (cur === this) return true; cur = cur.parentNode; }
    return false;
  }
  get parentElement() { return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null; }
  getRootNode() { let cur = this; while (cur.parentNode) cur = cur.parentNode; return cur; }
}

class MockText extends MockNode {
  constructor(data = '') { super(3); this.data = String(data); }
  get textContent() { return this.data; }
  set textContent(v) { this.data = String(v); }
}

class MockElement extends MockNode {
  constructor(tag) {
    super(1);
    this.tagName = String(tag).toUpperCase();
    this._attrs = new Map();
    this._listeners = new Map();
    this._className = '';
    this.classList = createClassList(this);
    this.dataset = {};
    this.style = { cssText: '' };
    this.hidden = false;
    this.disabled = false;
    this.readOnly = false;
    this.checked = false;
    this.isContentEditable = false;
    this.focused = false;
  }
  get className() { return this._className; }
  set className(v) { this.classList._setFromString(v); }
  get textContent() { return this.childNodes.map((c) => c.textContent).join(''); }
  set textContent(v) { const s = v == null ? '' : String(v); this.replaceChildren(s ? new MockText(s) : null); }
  setAttribute(k, v) { const s = String(v); this._attrs.set(k, s); if (k === 'class') this.className = s; if (k.startsWith('data-')) this.dataset[k.slice(5)] = s; }
  getAttribute(k) { return this._attrs.has(k) ? this._attrs.get(k) : null; }
  addEventListener(type, fn) { if (!this._listeners.has(type)) this._listeners.set(type, []); this._listeners.get(type).push(fn); }
  removeEventListener(type, fn) { const a = this._listeners.get(type); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } }
  dispatchEvent(ev) {
    if (!ev.target) ev.target = this;
    for (const fn of (this._listeners.get(ev.type) || []).slice()) fn(ev);
    return !ev.defaultPrevented;
  }
  async click() {
    for (const fn of (this._listeners.get('click') || []).slice()) await fn({ target: this });
  }
  focus() { this.focused = true; }
  matches(sel) {
    if (sel.startsWith('.')) return this.classList.contains(sel.slice(1));
    if (sel === '[contenteditable]:not([contenteditable="false"])') return this.isContentEditable;
    return this.tagName === sel.toUpperCase();
  }
  closest(sel) {
    let cur = this;
    while (cur && cur.nodeType === 1) {
      if (sel.split(',').some((s) => cur.matches(s.trim()))) return cur;
      cur = cur.parentNode;
    }
    return null;
  }
  attachShadow({ mode = 'open' } = {}) {
    const sr = new MockElement('shadow-root');
    sr.mode = mode;
    const toastEl = new MockElement('div');
    toastEl.className = 't';
    const barEl = new MockElement('div');
    barEl.className = 'bar';
    sr.append(barEl, toastEl);
    sr.querySelector = (s) => (s === '.t' ? toastEl : s === '.bar' ? barEl : null);
    this._shadow = sr;
    return sr;
  }
}

class MockInput extends MockElement {
  constructor(tag = 'input') {
    super(tag);
    this.value = '';
    this.selectionStart = 0;
    this.selectionEnd = 0;
    this.type = 'text';
  }
  setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
}

class MockTextArea extends MockInput {
  constructor() { super('textarea'); }
}

function createPopupHarness({ tabUrl, tabsResult, pingResponse = { ready: true }, clipboardImpl } = {}) {
  const elements = new Map();
  const make = (id, tag = 'div') => {
    const el = tag === 'input' ? new MockInput('input') : new MockElement(tag);
    el.id = id;
    elements.set(id, el);
    return el;
  };
  for (const id of [
    'mark', 'title', 'enabled', 'dot', 'stat', 'canvasBanner', 'openWebWriter',
    'diag', 'why', 'retry', 'tryLabel', 'copyTry', 'learned', 'forget', 'undo',
    'siteRow', 'siteStatusRow', 'siteStatusTitle', 'siteStatusDetail',
    'host', 'siteoff', 'danda', 'bar', 'dandaHint', 'toggleKey', 'ver',
    'g-vowels', 'g-consonants', 'g-specials',
  ]) make(id, id === 'enabled' || id === 'danda' || id === 'bar' || id === 'siteoff' ? 'input' : 'div');
  make('try', 'input');
  elements.get('canvasBanner').hidden = true;
  elements.get('siteStatusRow').hidden = true;
  elements.get('host').textContent = 'this site';
  elements.get('copyTry').textContent = 'Copy';

  const langButtons = ['ne', 'hi'].map((v) => {
    const b = new MockElement('button');
    b.dataset.v = v;
    return b;
  });
  const guideTabs = ['vowels', 'consonants', 'specials'].map((t) => {
    const b = new MockElement('button');
    b.dataset.tab = t;
    return b;
  });
  const guidePanels = ['g-vowels', 'g-consonants', 'g-specials'].map((id) => elements.get(id));

  const copied = [];
  const openedUrls = [];
  const timers = [];
  let nextTimerId = 1;

  const chrome = {
    runtime: {
      lastError: null,
      getManifest: () => ({ version: '1.0.0' }),
      sendMessage: (msg, cb) => {
        if (msg.t === 'tlm:ping') cb(pingResponse);
        else cb({ ok: true });
      },
    },
    storage: {
      local: {
        get: async () => ({ enabled: true, lang: 'ne', danda: true, bar: true, disabledHosts: [], pref: {}, enWords: {} }),
        set: async () => {},
      },
    },
    tabs: {
      query: async () => (tabsResult !== undefined ? tabsResult : [{ url: tabUrl }]),
      create: (opts) => { openedUrls.push(opts.url); },
    },
    commands: { getAll: async () => [] },
    action: { setBadgeText: () => {} },
  };

  const sandbox = {
    VOWELS,
    CONSONANTS,
    SPECIALS,
    URL,
    Set,
    Object,
    Array,
    Promise,
    String,
    chrome,
    navigator: {
      clipboard: {
        writeText: clipboardImpl || (async (text) => { copied.push(text); }),
      },
    },
    window: { open: (url) => { openedUrls.push(url); } },
    document: {
      title: '',
      getElementById: (id) => elements.get(id) || null,
      createElement: (tag) => new MockElement(tag),
      createTextNode: (t) => new MockText(t),
      querySelectorAll: (sel) => {
        if (sel === '#lang button') return langButtons;
        if (sel === '#guide-tabs button') return guideTabs;
        if (sel === '.g-panel') return guidePanels;
        return [];
      },
    },
    setTimeout: (fn, ms) => {
      const id = nextTimerId++;
      timers.push({ id, fn, ms, cleared: false });
      return id;
    },
    clearTimeout: (id) => {
      const t = timers.find((x) => x.id === id);
      if (t) t.cleared = true;
    },
  };

  const runnable = popupJs
    .replace(/^import\s+\{[^}]+\}\s+from\s+'\.\/engine\/cheatsheet-data\.js';\s*/m, '')
    .replace(/\bexport\s+function\s+classifyTabUrl\b/, 'function classifyTabUrl')
    .replace(/\bexport\s+function\s+isGoogleDocsCanvasUrl\b/, 'function isGoogleDocsCanvasUrl')
    + '\nglobalThis.__isGoogleDocsCanvasUrl = isGoogleDocsCanvasUrl;\n';

  vm.runInNewContext(runnable, sandbox, { filename: 'extension/popup.js' });

  return {
    elements,
    copied,
    openedUrls,
    isGoogleDocsCanvasUrl: sandbox.__isGoogleDocsCanvasUrl,
    flush: async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); },
    runTimers: (msFilter) => {
      for (const t of timers.slice()) {
        if (!t.cleared && (msFilter === undefined || t.ms === msFilter)) {
          t.cleared = true;
          t.fn();
        }
      }
    },
  };
}

function createContentHarness({ hostname = 'docs.google.com', pathname = '/document/d/1abc/edit', enabled = true, disabledHosts = [] } = {}) {
  const winListeners = new Map();
  const toasts = [];
  const docRoot = new MockElement('html');
  docRoot.isConnected = true;
  const body = new MockElement('body');
  docRoot.appendChild(body);

  let toastHostEl = null;
  const chrome = {
    runtime: {
      id: 'ext-id',
      lastError: null,
      sendMessage: (msg, cb) => {
        if (msg.t === 'tlm:cands') cb({ word: msg.word, cands: ['नमस्ते'] });
        else cb({ ok: true });
      },
      onMessage: { addListener: () => {} },
    },
    storage: {
      local: {
        get: async () => ({ enabled, lang: 'ne', danda: true, bar: true, disabledHosts, pref: {}, enWords: {} }),
        set: async () => {},
      },
      onChanged: { addListener: () => {} },
    },
  };

  const sandbox = {
    console,
    setTimeout,
    clearTimeout,
    Promise,
    Set,
    Map,
    Array,
    Object,
    String,
    Number,
    Math,
    RegExp,
    parseFloat,
    innerWidth: 1280,
    innerHeight: 800,
    location: { hostname, pathname },
    Element: MockElement,
    HTMLInputElement: MockInput,
    HTMLTextAreaElement: MockTextArea,
    chrome,
    __tlmGuard: {
      spanBefore: guardMod.spanBefore,
      isGuardedSpan: guardMod.isGuardedSpan,
      isSchemePrefix: guardMod.isSchemePrefix,
      isWwwPrefix: guardMod.isWwwPrefix,
    },
    requestAnimationFrame: (fn) => setTimeout(fn, 0),
    cancelAnimationFrame: (id) => clearTimeout(id),
    getComputedStyle: () => ({ lineHeight: '20px', borderLeftWidth: '0px', borderRightWidth: '0px' }),
    getSelection: () => null,
    addEventListener: (t, fn) => {
      if (!winListeners.has(t)) winListeners.set(t, []);
      winListeners.get(t).push(fn);
    },
    removeEventListener: (t, fn) => {
      const a = winListeners.get(t);
      if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); }
    },
    document: {
      documentElement: docRoot,
      body,
      activeElement: null,
      hasFocus: () => true,
      addEventListener: () => {},
      removeEventListener: () => {},
      execCommand: () => false,
      createElement: (tag) => {
        const el = tag === 'textarea' ? new MockTextArea() : tag === 'input' ? new MockInput('input') : new MockElement(tag);
        const origAttach = el.attachShadow.bind(el);
        el.attachShadow = (init) => {
          const sr = origAttach(init);
          const tEl = sr.querySelector('.t');
          const origToggle = tEl.classList.add.bind(tEl.classList);
          tEl.classList.add = (...cls) => {
            origToggle(...cls);
            if (cls.includes('on')) toasts.push(tEl.textContent);
          };
          toastHostEl = el;
          return sr;
        };
        return el;
      },
      createTextNode: (t) => new MockText(t),
    },
  };
  sandbox.window = sandbox;
  sandbox.top = sandbox;
  sandbox.globalThis = sandbox;

  vm.runInNewContext(contentJs, sandbox, { filename: 'extension/content.js' });

  return {
    toasts,
    body,
    getToastHost: () => toastHostEl,
    flush: async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); },
    dispatchKeydown: (key, target, extra = {}) => {
      const ev = {
        type: 'keydown',
        key,
        target,
        isComposing: false,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        shiftKey: false,
        defaultPrevented: false,
        preventDefault() { this.defaultPrevented = true; },
        stopImmediatePropagation() {},
        composedPath: () => (target ? [target, body, docRoot] : []),
        ...extra,
      };
      for (const fn of (winListeners.get('keydown') || []).slice()) fn(ev);
      return ev;
    },
    dispose: () => sandbox.__tlmKeyboard?.dispose(),
  };
}

/* ---------- Tests ---------- */

test('isGoogleDocsCanvasUrl matches Google Docs document routes and rejects other URLs safely', async () => {
  const h = createPopupHarness({ tabUrl: 'https://example.com' });
  await h.flush();

  const isDocs = h.isGoogleDocsCanvasUrl;
  assert.equal(isDocs('https://docs.google.com/document/d/1AbCdEf/edit'), true);
  assert.equal(isDocs('https://docs.google.com/document/u/0/d/1AbCdEf/edit#heading=h.1'), true);
  assert.equal(isDocs('https://docs.google.com/document/create'), true);
  assert.equal(isDocs('https://docs.google.com/document/'), true);
  assert.equal(isDocs('https://docs.google.com/document'), true);

  assert.equal(isDocs('https://docs.google.com/spreadsheets/d/1AbCdEf/edit'), false);
  assert.equal(isDocs('https://docs.google.com/forms/d/e/123/viewform'), false);
  assert.equal(isDocs('https://docs.google.com/documentary/123'), false);
  assert.equal(isDocs('https://mail.google.com/mail/u/0/'), false);
  assert.equal(isDocs('https://example.com/document/d/123/edit'), false);
  assert.equal(isDocs('chrome://extensions/'), false);
  assert.equal(isDocs('about:blank'), false);
  assert.equal(isDocs('not a valid url'), false);
  assert.equal(isDocs(''), false);
  assert.equal(isDocs(null), false);
  assert.equal(isDocs(undefined), false);
});

test('popup shows Ready and hides banner on standard websites', async () => {
  const h = createPopupHarness({ tabUrl: 'https://example.com/article' });
  await h.flush();

  assert.equal(h.elements.get('dot').className, 'dot ok');
  assert.equal(h.elements.get('stat').textContent, 'Ready');
  assert.equal(h.elements.get('canvasBanner').hidden, true);
  assert.equal(h.elements.get('host').textContent, 'example.com');
});

test('popup shows amber Limited on Google Docs chip and reveals banner on Google Docs tabs', async () => {
  const h = createPopupHarness({ tabUrl: 'https://docs.google.com/document/d/12345/edit' });
  await h.flush();

  assert.equal(h.elements.get('dot').className, 'dot warn');
  assert.equal(h.elements.get('stat').textContent, 'Limited on Google Docs');
  assert.equal(h.elements.get('canvasBanner').hidden, false);
  assert.equal(h.elements.get('host').textContent, 'docs.google.com');
});

test('popup handles restricted browser pages (chrome:// and missing tab.url) without throwing', async () => {
  const h1 = createPopupHarness({ tabUrl: 'chrome://extensions/' });
  await h1.flush();
  assert.equal(h1.elements.get('dot').className, 'dot warn');
  assert.equal(h1.elements.get('stat').textContent, 'Unavailable on this page');
  assert.equal(h1.elements.get('canvasBanner').hidden, true);

  const h2 = createPopupHarness({ tabsResult: [{}] });
  await h2.flush();
  assert.equal(h2.elements.get('dot').className, 'dot warn');
  assert.equal(h2.elements.get('stat').textContent, 'Unavailable on this page');
  assert.equal(h2.elements.get('canvasBanner').hidden, true);
  assert.equal(h2.elements.get('host').textContent, 'this site');
});

test('popup Copy button copies #try value with brief Copied feedback and Open Web Writer opens live URL', async () => {
  const h = createPopupHarness({ tabUrl: 'https://docs.google.com/document/d/12345/edit' });
  await h.flush();

  const tryInput = h.elements.get('try');
  const copyBtn = h.elements.get('copyTry');
  const openBtn = h.elements.get('openWebWriter');

  // Empty scratchpad -> no clipboard write
  tryInput.value = '';
  await copyBtn.click();
  assert.deepEqual(h.copied, []);
  assert.equal(copyBtn.textContent, 'Copy');

  // Non-empty scratchpad -> copies and shows Copied, then resets
  tryInput.value = 'म घर जान्छु';
  await copyBtn.click();
  assert.deepEqual(h.copied, ['म घर जान्छु']);
  assert.equal(copyBtn.textContent, 'Copied');

  h.runTimers(1500);
  assert.equal(copyBtn.textContent, 'Copy');

  // Open Web Writer button opens the live Web Writer URL
  await openBtn.click();
  assert.deepEqual(h.openedUrls, ['https://nikithamal.github.io/transliteration/']);
});

test('content.js shows Google Docs canvas toast once per tab session when editableOf returns null', async () => {
  const h = createContentHarness({ hostname: 'docs.google.com', pathname: '/document/d/12345/edit' });
  await h.flush();

  const canvas = new MockElement('canvas');
  h.body.appendChild(canvas);

  // Non-letter key should not trigger toast
  h.dispatchKeydown('Shift', canvas);
  assert.equal(h.toasts.length, 0);

  // First letter on canvas triggers one-time toast
  h.dispatchKeydown('a', canvas);
  assert.equal(h.toasts.length, 1);
  assert.match(h.toasts[0], /Google Docs/i);
  assert.match(h.toasts[0], /popup/i);

  // Subsequent letters in same tab session are suppressed
  h.dispatchKeydown('b', canvas);
  h.dispatchKeydown('c', canvas);
  assert.equal(h.toasts.length, 1);

  h.dispose();
});

test('content.js does not show canvas toast in standard DOM inputs on Google Docs', async () => {
  const h = createContentHarness({ hostname: 'docs.google.com', pathname: '/document/d/12345/edit' });
  await h.flush();

  const titleInput = new MockInput('input');
  const commentBox = new MockTextArea();
  const ceBox = new MockElement('div');
  ceBox.isContentEditable = true;
  h.body.append(titleInput, commentBox, ceBox);

  h.dispatchKeydown('m', titleInput);
  h.dispatchKeydown('a', commentBox);
  h.dispatchKeydown('n', ceBox);
  assert.equal(h.toasts.length, 0, 'standard DOM inputs on Google Docs must not trigger canvas toast');

  h.dispose();
});

test('content.js skips Google Docs canvas toast when disabled globally, disabled for docs.google.com, or on non-Docs sites', async () => {
  const hDisabled = createContentHarness({ hostname: 'docs.google.com', pathname: '/document/d/1/edit', enabled: false });
  await hDisabled.flush();
  hDisabled.dispatchKeydown('a', new MockElement('canvas'));
  assert.equal(hDisabled.toasts.length, 0, 'should skip toast when extension is disabled');
  hDisabled.dispose();

  const hSiteOff = createContentHarness({ hostname: 'docs.google.com', pathname: '/document/d/1/edit', disabledHosts: ['docs.google.com'] });
  await hSiteOff.flush();
  hSiteOff.dispatchKeydown('a', new MockElement('canvas'));
  assert.equal(hSiteOff.toasts.length, 0, 'should skip toast when turned off for docs.google.com');
  hSiteOff.dispose();

  const hOtherSite = createContentHarness({ hostname: 'example.com', pathname: '/document/d/1/edit' });
  await hOtherSite.flush();
  hOtherSite.dispatchKeydown('a', new MockElement('canvas'));
  assert.equal(hOtherSite.toasts.length, 0, 'should skip toast on non-Google-Docs sites');
  hOtherSite.dispose();
});

test('popup.html and extension/README.md have accurate copy and fallback controls', () => {
  assert.doesNotMatch(popupHtml, /Works on every website\./);
  assert.match(popupHtml, /Works in standard web text fields\./);
  assert.match(popupHtml, /id="canvasBanner"/);
  assert.match(popupHtml, /id="copyTry"/);
  assert.match(popupHtml, /id="openWebWriter"/);
  assert.match(extReadme, /Copy button/i);
  assert.match(extReadme, /Web Writer/i);
});
