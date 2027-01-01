import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { VOWELS, CONSONANTS, SPECIALS } from '../docs/js/cheatsheet-data.js';
import * as guardMod from '../docs/js/guard.js';
import * as composeContextMod from '../docs/js/compose-context.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
const popupJs = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
const contentJs = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
const offscreenJs = fs.readFileSync(path.join(ROOT, 'extension/offscreen.js'), 'utf8');
const buildExtJs = fs.readFileSync(path.join(ROOT, 'scripts/build_extension.mjs'), 'utf8');

/* ---------- Lightweight DOM helpers ---------- */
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
    this._classes = new Set();
    this.dataset = {};
    this.style = { cssText: '' };
    this.hidden = false;
    this.disabled = false;
    this.readOnly = false;
    this.checked = false;
    this.isContentEditable = false;
    this.focused = false;
    this.clientWidth = 300;
    this.offsetWidth = 120;
    this.offsetHeight = 32;
    this.offsetLeft = 0;
    this.offsetTop = 0;
    this.scrollLeft = 0;
    this.scrollTop = 0;
    this.classList = {
      add: (...cls) => { for (const c of cls) if (c) this._classes.add(c); },
      remove: (...cls) => { for (const c of cls) this._classes.delete(c); },
      contains: (c) => this._classes.has(c),
      toggle: (c, force) => {
        const on = force === undefined ? !this._classes.has(c) : !!force;
        if (on) this._classes.add(c); else this._classes.delete(c);
        return on;
      },
    };
  }
  get className() { return [...this._classes].join(' '); }
  set className(v) { this._classes.clear(); for (const c of String(v || '').trim().split(/\s+/)) if (c) this._classes.add(c); }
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
  async dispatch(type, ev = {}) {
    const e = { type, target: this, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() {}, ...ev };
    for (const fn of (this._listeners.get(type) || []).slice()) await fn(e);
    return e;
  }
  focus() { this.focused = true; }
  getBoundingClientRect() { return { left: 10, top: 20, right: 310, bottom: 52, width: 300, height: 32 }; }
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
  attachShadow() {
    const sr = new MockElement('shadow-root');
    const toastEl = new MockElement('div'); toastEl.className = 't';
    const barEl = new MockElement('div'); barEl.className = 'bar';
    sr.append(barEl, toastEl);
    sr.querySelector = (s) => (s === '.t' ? toastEl : s === '.bar' ? barEl : null);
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
  setRangeText(text, start, end) {
    this.value = this.value.slice(0, start) + text + this.value.slice(end);
    this.selectionStart = this.selectionEnd = start + text.length;
  }
}

class MockTextArea extends MockInput {
  constructor() { super('textarea'); }
}

function createPopupEnv({ tabUrl = 'https://example.com/page', storage = {}, pingResponse = { ready: true } } = {}) {
  const elements = new Map();
  const make = (id, tag = 'div') => {
    const el = tag === 'input' ? new MockInput('input') : new MockElement(tag);
    el.id = id;
    elements.set(id, el);
    return el;
  };
  for (const id of [
    'mark', 'title', 'dot', 'stat', 'canvasBanner', 'openWebWriter', 'diag', 'why', 'retry',
    'tryLabel', 'copyTry', 'learned', 'forget', 'undo', 'siteRow', 'siteStatusRow',
    'siteStatusTitle', 'siteStatusDetail', 'host', 'dandaHint', 'toggleKey', 'ver',
    'g-vowels', 'g-consonants', 'g-specials',
  ]) make(id, id === 'copyTry' || id === 'forget' || id === 'undo' || id === 'retry' ? 'button' : 'div');
  for (const id of ['enabled', 'bar', 'vkb', 'danda', 'digits', 'autojoin', 'learn', 'ctx', 'siteoff', 'try']) {
    make(id, 'input');
  }
  elements.get('canvasBanner').hidden = true;
  elements.get('siteStatusRow').hidden = true;
  elements.get('undo').hidden = true;
  elements.get('g-consonants').hidden = true;
  elements.get('g-specials').hidden = true;

  const langButtons = ['ne', 'hi'].map((v) => {
    const b = new MockElement('button');
    b.dataset.v = v;
    return b;
  });
  const guideTabs = ['vowels', 'consonants', 'specials'].map((t, i) => {
    const b = new MockElement('button');
    b.id = 'tab-' + t;
    b.dataset.tab = t;
    b.setAttribute('aria-selected', String(i === 0));
    b.setAttribute('tabindex', i === 0 ? '0' : '-1');
    return b;
  });
  const guidePanels = ['g-vowels', 'g-consonants', 'g-specials'].map((id) => elements.get(id));

  const store = { ...storage };
  const messages = [];
  const badgeDirectCalls = [];
  const timers = [];

  const chrome = {
    runtime: {
      lastError: null,
      getManifest: () => ({ version: '1.0.0' }),
      sendMessage: (msg, cb) => {
        messages.push(structuredClone(msg));
        if (cb) cb(msg.t === 'tlm:ping' ? pingResponse : { ok: true });
      },
    },
    storage: {
      local: {
        get: async () => ({ ...store }),
        set: async (patch) => Object.assign(store, patch),
      },
    },
    tabs: { query: async () => [{ url: tabUrl }] },
    commands: { getAll: async () => [] },
    action: { setBadgeText: (arg) => badgeDirectCalls.push(arg) },
  };

  const sandbox = {
    VOWELS, CONSONANTS, SPECIALS, URL, Set, Object, Array, Promise, String, Event: class Event { constructor(t) { this.type = t; } },
    chrome,
    navigator: { clipboard: { writeText: async () => {} } },
    window: { open: () => {} },
    document: {
      title: '',
      execCommand: () => false,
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
    setTimeout: (fn, ms) => { timers.push({ fn, ms }); return timers.length; },
    clearTimeout: () => {},
  };

  const runnable = popupJs
    .replace(/^import\s+\{[^}]+\}\s+from\s+'\.\/engine\/cheatsheet-data\.js';\s*/m, '')
    .replace(/\bexport\s+function\s+/g, 'function ');
  vm.runInNewContext(runnable, sandbox, { filename: 'extension/popup.js' });

  return {
    elements, langButtons, guideTabs, guidePanels, store, messages, badgeDirectCalls, timers,
    flush: async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); },
  };
}

/* ---------- Requirement 1 & 4: Switch labels, hidden checkmarks, focus-visible & disabled styles, no 60ms focus steal ---------- */
test('popup.html binds every switch to an accessible label and hides decorative thumbs/tracks', () => {
  const switchIds = ['enabled', 'bar', 'vkb', 'danda', 'chatKeep', 'digits', 'autojoin', 'ctx', 'learn', 'siteoff'];
  for (const id of switchIds) {
    const re = new RegExp(`<input[^>]*id="${id}"[^>]*role="switch"[^>]*>`);
    const match = popupHtml.match(re);
    assert.ok(match, `switch #${id} must exist`);
    assert.match(match[0], /aria-labelledby="[^"]+"/, `switch #${id} must have aria-labelledby`);
  }
  assert.match(popupHtml, /<span class="thm" aria-hidden="true">✓<\/span>/);
  assert.doesNotMatch(popupHtml, /<span class="trk"><\/span>/);
  assert.doesNotMatch(popupHtml, /<span class="thm">[^<]*<\/span>/);
});

test('popup.html defines :focus-visible and :disabled states and popup.js has no 60ms focus steal', () => {
  for (const sel of ['.btn:focus-visible', '.btn.tonal:focus-visible', '.seg button:focus-visible', '.g-tabs button:focus-visible', '.g-cell:focus-visible', '.g-row:focus-visible']) {
    assert.ok(popupHtml.includes(sel), `missing ${sel} in popup.html`);
  }
  for (const sel of ['.btn:disabled', '.btn.tonal:disabled', '.seg button:disabled', '.g-tabs button:disabled', '.g-cell:disabled', '.g-row:disabled']) {
    assert.ok(popupHtml.includes(sel), `missing ${sel} in popup.html`);
  }
  assert.doesNotMatch(popupJs, /setTimeout\(\s*\(\)\s*=>\s*\$\('try'\)\.focus\(\)/);
});

/* ---------- Requirement 2 & 3: Radiogroup, tablist keyboard nav, and split vowel/matra buttons ---------- */
test('popup.html and popup.js implement accessible radiogroup, tablist keyboard nav, and sibling vowel/matra buttons', async () => {
  assert.match(popupHtml, /id="lang"[^>]*role="radiogroup"[^>]*aria-labelledby="lang-label"/);
  assert.match(popupHtml, /id="guide-tabs"[^>]*role="tablist"[^>]*aria-label="[^"]+"/);
  assert.match(popupHtml, /id="tab-vowels"[^>]*aria-controls="g-vowels"/);
  assert.match(popupHtml, /id="g-vowels"[^>]*aria-labelledby="tab-vowels"/);

  const env = createPopupEnv();
  await env.flush();

  // Check zero nested buttons inside vowel grid and separate sibling buttons for vowel + matra
  const vGrid = env.elements.get('g-vowels').childNodes[0];
  assert.equal(vGrid.childNodes.length, VOWELS.length);
  for (let i = 0; i < VOWELS.length; i++) {
    const cell = vGrid.childNodes[i];
    assert.equal(cell.tagName, 'DIV', 'vowel cell container must be non-interactive DIV');
    const glyph = cell.childNodes[0];
    const buttons = glyph.childNodes.filter((n) => n.tagName === 'BUTTON');
    assert.equal(buttons.length, VOWELS[i].matra ? 2 : 1, `vowel ${VOWELS[i].dev} should have sibling button(s)`);
    for (const b of buttons) {
      assert.ok(b.getAttribute('aria-label'), 'vowel/matra button needs aria-label');
      assert.equal(b.childNodes.some((c) => c.tagName === 'BUTTON'), false, 'must not nest buttons');
    }
  }

  // Test radiogroup ArrowRight / Home / End navigation
  assert.equal(env.langButtons[0].getAttribute('aria-checked'), 'true');
  assert.equal(env.langButtons[0].getAttribute('tabindex'), '0');
  assert.equal(env.langButtons[1].getAttribute('aria-checked'), 'false');
  assert.equal(env.langButtons[1].getAttribute('tabindex'), '-1');

  await env.langButtons[0].dispatch('keydown', { key: 'ArrowRight' });
  assert.equal(env.langButtons[1].getAttribute('aria-checked'), 'true');
  assert.equal(env.langButtons[1].getAttribute('tabindex'), '0');
  assert.equal(env.langButtons[1].focused, true);
  assert.equal(env.store.lang, 'hi');

  await env.langButtons[1].dispatch('keydown', { key: 'Home' });
  assert.equal(env.langButtons[0].getAttribute('aria-checked'), 'true');
  assert.equal(env.store.lang, 'ne');

  // Test tablist ArrowRight / End / Home navigation
  await env.guideTabs[0].dispatch('keydown', { key: 'ArrowRight' });
  assert.equal(env.guideTabs[1].getAttribute('aria-selected'), 'true');
  assert.equal(env.guideTabs[1].getAttribute('tabindex'), '0');
  assert.equal(env.guideTabs[0].getAttribute('tabindex'), '-1');
  assert.equal(env.guideTabs[1].focused, true);
  assert.equal(env.guidePanels[1].hidden, false);
  assert.equal(env.guidePanels[0].hidden, true);

  await env.guideTabs[1].dispatch('keydown', { key: 'End' });
  assert.equal(env.guideTabs[2].getAttribute('aria-selected'), 'true');
  assert.equal(env.guidePanels[2].hidden, false);
});

/* ---------- Requirement 5: Empty-state disabling for #forget and #copyTry ---------- */
test('#forget is disabled at 0 learned items and #copyTry is disabled when #try is empty', async () => {
  const emptyEnv = createPopupEnv({ storage: { pref: {}, enWords: {} } });
  await emptyEnv.flush();
  assert.equal(emptyEnv.elements.get('forget').disabled, true);
  assert.equal(emptyEnv.elements.get('copyTry').disabled, true);

  // Clicking #forget when empty must NOT enter Undo state
  await emptyEnv.elements.get('forget').dispatch('click');
  assert.equal(emptyEnv.elements.get('undo').hidden, true);
  assert.equal(emptyEnv.elements.get('forget').hidden, false);

  // Typing into #try enables #copyTry; clearing disables it
  const tryEl = emptyEnv.elements.get('try');
  tryEl.value = 'नमस्ते';
  await tryEl.dispatch('input');
  assert.equal(emptyEnv.elements.get('copyTry').disabled, false);
  tryEl.value = '   ';
  await tryEl.dispatch('input');
  assert.equal(emptyEnv.elements.get('copyTry').disabled, true);

  // Non-empty learned storage enables #forget and supports Undo
  const fullEnv = createPopupEnv({ storage: { pref: { 'ne|ma': 'म' }, enWords: {} } });
  await fullEnv.flush();
  assert.equal(fullEnv.elements.get('forget').disabled, false);
  await fullEnv.elements.get('forget').dispatch('click');
  assert.equal(fullEnv.elements.get('undo').hidden, false);
  assert.equal(fullEnv.elements.get('learned').textContent, 'Cleared');
});

/* ---------- Requirement 6: Unified status signaling & bg:badge ---------- */
test('status chip reflects global off, site pause, and restricted pages, and save() routes via bg:badge', async () => {
  const env = createPopupEnv({ tabUrl: 'https://example.com', storage: { enabled: true } });
  await env.flush();
  assert.equal(env.elements.get('dot').className, 'dot ok');
  assert.equal(env.elements.get('stat').textContent, 'Ready');

  // Toggle global switch off -> Paused + bg:badge sent (no direct setBadgeText)
  env.elements.get('enabled').checked = false;
  await env.elements.get('enabled').dispatch('change');
  assert.equal(env.elements.get('dot').className, 'dot warn');
  assert.match(env.elements.get('stat').textContent, /Paused/i);
  assert.equal(env.badgeDirectCalls.length, 0, 'popup must not call chrome.action.setBadgeText directly');
  assert.ok(env.messages.some((m) => m.t === 'bg:badge' && m.enabled === false));

  // Turn back on, then pause on site
  env.elements.get('enabled').checked = true;
  env.elements.get('siteoff').checked = true;
  await env.elements.get('siteoff').dispatch('change');
  assert.equal(env.elements.get('dot').className, 'dot warn');
  assert.equal(env.elements.get('stat').textContent, 'Paused on example.com');

  // Restricted page
  const resEnv = createPopupEnv({ tabUrl: 'chrome://settings' });
  await resEnv.flush();
  assert.equal(resEnv.elements.get('dot').className, 'dot warn');
  assert.equal(resEnv.elements.get('stat').textContent, 'Unavailable on this page');
});

/* ---------- Requirement 7: digits, autojoin, learn, ctx defaults, persistence & content.js behavior ---------- */
test('popup defaults digits, autojoin, learn, ctx to true and persists toggles', async () => {
  const env = createPopupEnv();
  await env.flush();
  for (const id of ['digits', 'autojoin', 'learn', 'ctx']) {
    assert.equal(env.elements.get(id).checked, true, `#${id} must default to true`);
  }
  env.elements.get('digits').checked = false;
  env.elements.get('ctx').checked = false;
  await env.elements.get('digits').dispatch('change');
  assert.equal(env.store.digits, false);
  assert.equal(env.store.ctx, false);
  assert.equal(env.store.autojoin, true);
  assert.equal(env.store.learn, true);
});

test('content.js enforces digits, autojoin, learn, and sends preceding sentence words when ctx is enabled', async () => {
  const sentMessages = [];
  const storageState = {
    enabled: true, lang: 'ne', danda: true, bar: true, vkb: false,
    digits: true, autojoin: true, learn: true, ctx: true,
    disabledHosts: [], pref: { 'ne|k': 'के' }, enWords: {},
  };
  let storageChangedCb = null;
  const winListeners = new Map();
  const docRoot = new MockElement('html'); docRoot.isConnected = true;
  const body = new MockElement('body'); docRoot.appendChild(body);
  const input = new MockInput('input'); body.appendChild(input);

  const chrome = {
    runtime: {
      id: 'ext-id',
      lastError: null,
      sendMessage: (msg, cb) => {
        sentMessages.push(structuredClone(msg));
        if (msg.t === 'tlm:cands') {
          if (msg.word === 'ko') cb({ word: 'ko', cands: ['को', 'क'] });
          else if (msg.word === 'k') cb({ word: 'k', cands: ['क', 'के'] });
          else cb({ word: msg.word, cands: ['नेपाल'] });
        } else if (msg.t === 'tlm:ctxcands') {
          cb({ word: msg.word, context: msg.context, cands: ['को', 'क'] });
        } else cb({ ok: true });
      },
      onMessage: { addListener: () => {} },
    },
    storage: {
      local: {
        get: async () => ({ ...storageState }),
        set: async (patch) => Object.assign(storageState, patch),
      },
      onChanged: { addListener: (fn) => { storageChangedCb = fn; } },
    },
  };

  const sandbox = {
    console, setTimeout, clearTimeout, Promise, Set, Map, Array, Object, String, Number, Math, RegExp, parseFloat,
    innerWidth: 1280, innerHeight: 800,
    location: { hostname: 'example.com', pathname: '/', protocol: 'https:' },
    Element: MockElement, HTMLInputElement: MockInput, HTMLTextAreaElement: MockTextArea,
    InputEvent: class InputEvent { constructor(t) { this.type = t; } },
    chrome,
    __tlmGuard: guardMod,
    __tlmComposeContext: composeContextMod,
    requestAnimationFrame: (fn) => setTimeout(fn, 0),
    cancelAnimationFrame: (id) => clearTimeout(id),
    getComputedStyle: () => ({ lineHeight: '20px', borderLeftWidth: '0px', borderRightWidth: '0px' }),
    getSelection: () => null,
    addEventListener: (t, fn) => { if (!winListeners.has(t)) winListeners.set(t, []); winListeners.get(t).push(fn); },
    removeEventListener: () => {},
    document: {
      documentElement: docRoot, body, activeElement: input, hasFocus: () => true,
      addEventListener: () => {}, removeEventListener: () => {},
      execCommand: () => false,
      createElement: (tag) => new MockElement(tag),
      createTextNode: (t) => new MockText(t),
    },
  };
  sandbox.window = sandbox; sandbox.top = sandbox; sandbox.globalThis = sandbox;
  vm.runInNewContext(contentJs, sandbox, { filename: 'extension/content.js' });
  const flush = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
  await flush();

  const fire = (type, extra = {}) => {
    const ev = {
      type, target: input, isComposing: false, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
      defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopImmediatePropagation() {},
      composedPath: () => [input, body, docRoot], ...extra,
    };
    for (const fn of (winListeners.get(type) || []).slice()) fn(ev);
    return ev;
  };

  // 1) Nepali digits when digits=true
  input.value = ''; input.setSelectionRange(0, 0);
  const d1 = fire('keydown', { key: '5' });
  assert.equal(d1.defaultPrevented, true);
  assert.equal(input.value, '५');

  // Digits disabled -> does not convert
  storageState.digits = false;
  storageChangedCb();
  await flush();
  const d2 = fire('keydown', { key: '5' });
  assert.equal(d2.defaultPrevented, false);

  // 2) Sentence context + autojoin (via shared compose-context.js + tlm:ctxcands)
  input.value = 'म नेपाल ko'; input.setSelectionRange(input.value.length, input.value.length);
  fire('input');
  await flush();
  const candsMsg = sentMessages.find((m) => m.t === 'tlm:cands' && m.word === 'ko');
  assert.ok(candsMsg, 'should request candidates for ko');
  const ctxMsg = sentMessages.find((m) => m.t === 'tlm:ctxcands' && m.word === 'ko');
  assert.ok(ctxMsg, 'should request context-ranked candidates when ctx is enabled');
  assert.equal(ctxMsg.context, 'म नेपाल', 'should send preceding Devanagari words');

  // Commit with Space -> autojoins 'को' to 'नेपाल' => 'म नेपालको'
  fire('keydown', { key: ' ' });
  assert.equal(input.value, 'म नेपालको');

  // Turn autojoin=false and ctx=false -> no tlm:ctxcands, no autojoin
  storageState.autojoin = false;
  storageState.ctx = false;
  storageChangedCb();
  await flush();
  sentMessages.length = 0;
  input.value = 'म नेपाल ko'; input.setSelectionRange(input.value.length, input.value.length);
  fire('input');
  await flush();
  const noCtxMsg = sentMessages.find((m) => m.t === 'tlm:ctxcands' && m.word === 'ko');
  assert.equal(noCtxMsg, undefined, 'must not request context candidates when ctx is disabled');
  fire('keydown', { key: ' ' });
  assert.equal(input.value, 'म नेपाल को');

  // 3) Learn toggle: when learn=false, stored pref ('ne|k' -> 'के') is ignored so default 'क' wins
  storageState.learn = false;
  storageChangedCb();
  await flush();
  input.value = 'k'; input.setSelectionRange(1, 1);
  fire('input');
  await flush();
  fire('keydown', { key: ' ' });
  assert.equal(input.value, 'क');

  sandbox.__tlmKeyboard?.dispose();
});

test('content.js commits active candidate on Tab without trailing space, auto-commits plain inputs on blur, and never inserts literal Tab in async feed', async () => {
  const storageState = {
    enabled: true, lang: 'ne', danda: true, bar: true, vkb: false,
    digits: true, autojoin: true, learn: true, ctx: false,
    disabledHosts: [], pref: {}, enWords: {},
  };
  let pendingResolver = null;
  const winListeners = new Map();
  const docRoot = new MockElement('html'); docRoot.isConnected = true;
  const body = new MockElement('body'); docRoot.appendChild(body);
  const input = new MockInput('input'); body.appendChild(input);

  // Contenteditable element with a single text node and mock selection/range
  const ce = new MockElement('div');
  ce.isContentEditable = true;
  const ceText = new MockText('');
  ce.appendChild(ceText);
  body.appendChild(ce);
  const makeRange = (startOffset = 0, endOffset = startOffset) => ({
    startContainer: ceText, startOffset, endContainer: ceText, endOffset,
    setStart(n, o) { this.startContainer = n; this.startOffset = o; },
    setEnd(n, o) { this.endContainer = n; this.endOffset = o; },
    cloneRange() { return { ...this, collapse() {}, getClientRects: () => [], getBoundingClientRect: () => ({ left: 0, top: 0, bottom: 20, width: 0, height: 20 }) }; },
  });
  let selRange = makeRange(0, 0);
  const mockSelection = {
    rangeCount: 1,
    get isCollapsed() { return selRange.startOffset === selRange.endOffset; },
    get anchorNode() { return selRange.endContainer; },
    get anchorOffset() { return selRange.endOffset; },
    getRangeAt: () => selRange,
    removeAllRanges() {},
    addRange(r) { selRange = r; },
  };
  const setCeText = (str) => {
    ceText.data = str;
    selRange = makeRange(str.length, str.length);
  };

  const insertedCommands = [];
  const chrome = {
    runtime: {
      id: 'ext-id',
      lastError: null,
      sendMessage: (msg, cb) => {
        if (msg.t === 'tlm:cands') {
          if (msg.word === 'namaste') cb({ word: 'namaste', cands: ['नमस्ते', 'नमसते'] });
          else if (msg.word === 'nepal') cb({ word: 'nepal', cands: ['नेपाल', 'नेपल'] });
          else if (msg.word === 'hello') cb({ word: 'hello', cands: ['हेलो', 'हेल्लो'] });
          else if (msg.word === 'slow') { pendingResolver = cb; }
          else if (msg.word === 'empty') { pendingResolver = cb; }
          else cb({ word: msg.word, cands: ['नेपाल'] });
        } else cb({ ok: true });
      },
      onMessage: { addListener: () => {} },
    },
    storage: {
      local: {
        get: async () => ({ ...storageState }),
        set: async (patch) => Object.assign(storageState, patch),
      },
      onChanged: { addListener: () => {} },
    },
  };

  const sandbox = {
    console, setTimeout, clearTimeout, Promise, Set, Map, Array, Object, String, Number, Math, RegExp, parseFloat,
    innerWidth: 1280, innerHeight: 800,
    location: { hostname: 'example.com', pathname: '/', protocol: 'https:' },
    Element: MockElement, HTMLInputElement: MockInput, HTMLTextAreaElement: MockTextArea,
    InputEvent: class InputEvent { constructor(t) { this.type = t; } },
    chrome,
    __tlmGuard: guardMod,
    __tlmComposeContext: composeContextMod,
    requestAnimationFrame: (fn) => setTimeout(fn, 0),
    cancelAnimationFrame: (id) => clearTimeout(id),
    getComputedStyle: () => ({ lineHeight: '20px', borderLeftWidth: '0px', borderRightWidth: '0px' }),
    getSelection: () => mockSelection,
    addEventListener: (t, fn) => { if (!winListeners.has(t)) winListeners.set(t, []); winListeners.get(t).push(fn); },
    removeEventListener: () => {},
    document: {
      documentElement: docRoot, body, activeElement: input, hasFocus: () => true,
      addEventListener: () => {}, removeEventListener: () => {},
      execCommand: (cmd, _ui, val) => {
        if (cmd === 'insertText' && sandbox.document.activeElement === ce) {
          insertedCommands.push(val);
          const s = selRange.startOffset, e = selRange.endOffset;
          ceText.data = ceText.data.slice(0, s) + val + ceText.data.slice(e);
          const pos = s + val.length;
          selRange = makeRange(pos, pos);
          return true;
        }
        return false;
      },
      createRange: () => makeRange(0, 0),
      createElement: (tag) => new MockElement(tag),
      createTextNode: (t) => new MockText(t),
    },
  };
  sandbox.window = sandbox; sandbox.top = sandbox; sandbox.globalThis = sandbox;
  vm.runInNewContext(contentJs, sandbox, { filename: 'extension/content.js' });
  const flush = async () => { for (let i = 0; i < 8; i++) await new Promise((r) => setImmediate(r)); };
  await flush();

  const fireOn = (target, type, extra = {}) => {
    const ev = {
      type, target, isComposing: false, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
      defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopImmediatePropagation() {},
      composedPath: () => [target, body, docRoot], ...extra,
    };
    for (const fn of (winListeners.get(type) || []).slice()) fn(ev);
    return ev;
  };

  // 1) Tab commits active candidate without trailing space in plain input and does not preventDefault
  input.value = 'namaste'; input.setSelectionRange(7, 7);
  fireOn(input, 'input');
  await flush();
  const tab1 = fireOn(input, 'keydown', { key: 'Tab' });
  assert.equal(tab1.defaultPrevented, false, 'sync Tab must not preventDefault so focus advances');
  assert.equal(input.value, 'नमस्ते', 'Tab must commit without trailing space');

  // Shift+Tab during composition also commits without preventDefault
  input.value = 'nepal'; input.setSelectionRange(5, 5);
  fireOn(input, 'input');
  await flush();
  const stab = fireOn(input, 'keydown', { key: 'Tab', shiftKey: true });
  assert.equal(stab.defaultPrevented, false, 'Shift+Tab must not preventDefault');
  assert.equal(input.value, 'नेपाल');

  // 2) Tab when not composing leaves text and focus navigation untouched
  const tabIdle = fireOn(input, 'keydown', { key: 'Tab' });
  assert.equal(tabIdle.defaultPrevented, false);
  assert.equal(input.value, 'नेपाल');

  // 3) Tab with English chip selected keeps Roman word, learns it, and does not preventDefault
  input.value = 'hello'; input.setSelectionRange(5, 5);
  fireOn(input, 'input');
  await flush();
  // 2 candidates ('हेलो', 'हेल्लो') -> ArrowDown twice selects index 2 (English chip)
  fireOn(input, 'keydown', { key: 'ArrowDown' });
  fireOn(input, 'keydown', { key: 'ArrowDown' });
  const tabEn = fireOn(input, 'keydown', { key: 'Tab' });
  assert.equal(tabEn.defaultPrevented, false);
  assert.equal(input.value, 'hello', 'English chip selection must keep Roman text');
  await new Promise((r) => setTimeout(r, 450)); // allow debounced persist()
  assert.equal(storageState.enWords.hello, 1, 'Tab with English chip must call learnEn');

  // 4) Blur auto-commits active candidate in plain input without trailing space
  input.value = 'namaste'; input.setSelectionRange(7, 7);
  fireOn(input, 'input');
  await flush();
  fireOn(input, 'blur');
  assert.equal(input.value, 'नमस्ते', 'blur must commit pending plain-input candidate without trailing space');

  // Blur with guarded span (URL) does not convert
  input.value = 'https://nepal'; input.setSelectionRange(input.value.length, input.value.length);
  fireOn(input, 'input');
  await flush();
  fireOn(input, 'blur');
  assert.equal(input.value, 'https://nepal', 'blur must not convert guarded URL span');

  // 5) Async feed path: contenteditable Tab prevents default, commits without trailing space, and never inserts 'Tab'
  sandbox.document.activeElement = ce;
  setCeText('namaste');
  fireOn(ce, 'input');
  await flush();
  const ceTab = fireOn(ce, 'keydown', { key: 'Tab' });
  assert.equal(ceTab.defaultPrevented, true, 'contenteditable Tab must preventDefault before async commit');
  await new Promise((r) => setTimeout(r, 80));
  await flush();
  assert.equal(ceText.data, 'नमस्ते', 'contenteditable Tab must commit without trailing space');
  assert.ok(!insertedCommands.includes('Tab'), 'feed must never insert literal "Tab"');

  // Async feed path when model is still loading and resolves with no candidates: never inserts literal 'Tab'
  sandbox.document.activeElement = input;
  input.value = 'empty'; input.setSelectionRange(5, 5);
  fireOn(input, 'input');
  await flush();
  const loadTab = fireOn(input, 'keydown', { key: 'Tab' });
  assert.equal(loadTab.defaultPrevented, true, 'loading Tab must queue via async feed');
  pendingResolver({ word: 'empty', cands: [] });
  pendingResolver = null;
  await new Promise((r) => setTimeout(r, 30));
  await flush();
  assert.equal(input.value, 'empty', 'feed must not insert literal "Tab" when no candidates resolve');

  // Async feed path when model is still loading and resolves with candidates: commits without trailing space
  input.value = 'slow'; input.setSelectionRange(4, 4);
  fireOn(input, 'input');
  await flush();
  const slowTab = fireOn(input, 'keydown', { key: 'Tab' });
  assert.equal(slowTab.defaultPrevented, true);
  pendingResolver({ word: 'slow', cands: ['स्लो'] });
  pendingResolver = null;
  await new Promise((r) => setTimeout(r, 30));
  await flush();
  assert.equal(input.value, 'स्लो', 'loading Tab must commit resolved candidate without trailing space');

  // 6) popup.html shortcut legend documents Tab
  assert.match(popupHtml, /<kbd>Tab<\/kbd>.*without a trailing space/i, 'popup.html shortcut legend must document Tab');

  sandbox.__tlmKeyboard?.dispose();
});

/* ---------- Requirement 8: GGUF offscreen runtime and build script migration ---------- */
test('offscreen.js and build_extension.mjs use GGUF runtime without ONNX Runtime Web or stale v6 Pro comment', () => {
  assert.doesNotMatch(offscreenJs, /onnxruntime|ort\.wasm|vendor\//i);
  assert.doesNotMatch(offscreenJs, /v6 Pro/i);
  assert.match(offscreenJs, /backend:\s*'gguf'/);
  assert.match(offscreenJs, /T\.analyze\(/);

  assert.doesNotMatch(buildExtJs, /onnxruntime-web|ORT_DIR|ort\.wasm/);
  assert.match(buildExtJs, /\bwasm\b/);
});
