import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import * as guardMod from '../docs/js/guard.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');

/* ---------- Lightweight DOM harness ---------- */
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
    if (child.nodeType === 11) { // DocumentFragment
      const kids = child.childNodes.slice();
      for (const k of kids) this.appendChild(k);
      child.childNodes.length = 0;
      return child;
    }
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
    for (const c of this.childNodes) {
      c.parentNode = null;
      c._setConnected(false);
    }
    this.childNodes.length = 0;
    this.append(...nodes);
  }
  remove() {
    if (!this.parentNode) return;
    const idx = this.parentNode.childNodes.indexOf(this);
    if (idx >= 0) this.parentNode.childNodes.splice(idx, 1);
    this.parentNode = null;
    this._setConnected(false);
  }
  contains(node) {
    let cur = node;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parentNode;
    }
    return false;
  }
  get lastChild() { return this.childNodes[this.childNodes.length - 1] || null; }
  get parentElement() { return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null; }
  getRootNode() {
    let cur = this;
    while (cur.parentNode) cur = cur.parentNode;
    return cur;
  }
}

class MockText extends MockNode {
  constructor(data = '') {
    super(3);
    this.data = String(data);
  }
  get textContent() { return this.data; }
  set textContent(v) { this.data = String(v); }
}

class MockFragment extends MockNode {
  constructor() { super(11); }
}

class MockShadowRoot extends MockFragment {
  constructor(host, mode = 'open', hooks = {}) {
    super();
    this.host = host;
    this.mode = mode;
    this._hooks = hooks;
    this.activeElement = null;
    this._selection = null;
    this._innerHTML = '';
    this.isConnected = host ? host.isConnected : false;
  }
  get innerHTML() { return this._innerHTML; }
  set innerHTML(v) { this._innerHTML = String(v); }
  getSelection() { return this._selection; }
  querySelectorAll(sel) {
    const out = [];
    const walk = (n) => {
      for (const c of n.childNodes) {
        if (c.nodeType === 1) {
          if (c.matches(sel)) out.push(c);
          walk(c);
        }
      }
    };
    walk(this);
    return out;
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
}

class MockElement extends MockNode {
  constructor(tag, hooks = {}) {
    super(1);
    this.tagName = String(tag).toUpperCase();
    this._hooks = hooks;
    this._attrs = new Map();
    this._listeners = new Map();
    this._className = '';
    this.classList = createClassList(this);
    this.dataset = {};
    this.style = {
      cssText: '',
      setProperty(k, v) { this[k] = v; },
      removeProperty(k) { delete this[k]; },
    };
    this.hidden = false;
    this.disabled = false;
    this.readOnly = false;
    this.isContentEditable = false;
    this.scrollLeft = 0;
    this.scrollTop = 0;
    this.scrollHeight = 40;
    this.clientWidth = 300;
    this._offsetLeft = 12;
    this._offsetTop = 8;
    this._offsetWidth = 80;
    this._offsetHeight = 22;
    this._innerHTML = '';
    this._shadow = null;
    this.shadowRoot = null;
    this._rect = { left: 20, top: 40, right: 320, bottom: 80, width: 300, height: 40 };
  }
  _setConnected(val) {
    super._setConnected(val);
    if (this._shadow) this._shadow._setConnected(val);
  }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  get className() { return this._className; }
  set className(v) { this.classList._setFromString(v); }
  get textContent() {
    if (!this.childNodes.length) return '';
    return this.childNodes.map((c) => c.textContent).join('');
  }
  set textContent(v) {
    const s = v == null ? '' : String(v);
    this.replaceChildren(s ? new MockText(s) : null);
  }
  get innerHTML() { return this._innerHTML; }
  set innerHTML(v) {
    this._hooks.onInnerHTML?.(this, v);
    this._innerHTML = String(v);
  }
  get offsetWidth() {
    this._hooks.onOffsetWidth?.(this);
    return this._offsetWidth;
  }
  get offsetHeight() {
    this._hooks.onOffsetHeight?.(this);
    return this._offsetHeight;
  }
  get offsetLeft() { return this._offsetLeft; }
  get offsetTop() { return this._offsetTop; }
  setAttribute(k, v) {
    const s = String(v);
    this._attrs.set(k, s);
    if (k === 'class') this.className = s;
    if (k.startsWith('data-')) this.dataset[k.slice(5)] = s;
  }
  getAttribute(k) { return this._attrs.has(k) ? this._attrs.get(k) : null; }
  removeAttribute(k) { this._attrs.delete(k); }
  addEventListener(type, fn) {
    if (!this._listeners.has(type)) this._listeners.set(type, []);
    this._listeners.get(type).push(fn);
  }
  removeEventListener(type, fn) {
    const arr = this._listeners.get(type);
    if (!arr) return;
    const i = arr.indexOf(fn);
    if (i >= 0) arr.splice(i, 1);
  }
  dispatchEvent(ev) {
    if (!ev.target) ev.target = this;
    ev.currentTarget = this;
    const arr = (this._listeners.get(ev.type) || []).slice();
    for (const fn of arr) fn(ev);
    return !ev.defaultPrevented;
  }
  focus() {}
  select() {}
  click() { if (this.onclick) this.onclick({}); }
  scrollIntoView() { this._hooks.onScrollIntoView?.(this); }
  getBoundingClientRect() {
    this._hooks.onGetBoundingClientRect?.(this);
    return { ...this._rect };
  }
  getClientRects() {
    this._hooks.onGetClientRects?.(this);
    return [{ ...this._rect }];
  }
  matches(sel) {
    if (sel.startsWith('.')) return this.classList.contains(sel.slice(1));
    if (sel === '[contenteditable]:not([contenteditable="false"])') return this.isContentEditable;
    if (sel === '[data-language]') return this._attrs.has('data-language');
    if (sel.startsWith('[data-v=')) {
      const m = /\[data-v="([^"]+)"\]/.exec(sel);
      return m ? this.getAttribute('data-v') === m[1] : false;
    }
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
  querySelectorAll(sel) {
    const out = [];
    const walk = (n) => {
      for (const c of n.childNodes) {
        if (c.nodeType === 1) {
          if (c.matches(sel)) out.push(c);
          walk(c);
        }
      }
    };
    walk(this);
    return out;
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  attachShadow(init = { mode: 'open' }) {
    const mode = init && init.mode === 'closed' ? 'closed' : 'open';
    const sr = new MockShadowRoot(this, mode, this._hooks);
    sr.isConnected = this.isConnected || mode === 'closed';
    if (mode === 'closed') {
      const bar = new MockElement('div', this._hooks);
      bar.className = 'bar';
      const toast = new MockElement('div', this._hooks);
      toast.className = 't';
      sr.appendChild(bar);
      sr.appendChild(toast);
    }
    this._shadow = sr;
    this.shadowRoot = mode === 'open' ? sr : null;
    return sr;
  }
}

class MockInput extends MockElement {
  constructor(tag, hooks) {
    super(tag, hooks);
    this.value = '';
    this.selectionStart = 0;
    this.selectionEnd = 0;
    this.type = 'text';
  }
  setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
  setRangeText(text, a, b) {
    this.value = this.value.slice(0, a) + text + this.value.slice(b);
    this.selectionStart = this.selectionEnd = a + text.length;
  }
}

class MockTextArea extends MockInput {
  constructor(hooks) { super('textarea', hooks); }
}

function createRafController() {
  let nextId = 1;
  const q = new Map();
  let scheduled = 0, cancelled = 0;
  return {
    requestAnimationFrame(fn) {
      const id = nextId++;
      scheduled++;
      q.set(id, fn);
      return id;
    },
    cancelAnimationFrame(id) {
      if (q.delete(id)) cancelled++;
    },
    flush() {
      const entries = [...q.entries()];
      q.clear();
      for (const [, fn] of entries) fn(performance.now());
      return entries.length;
    },
    get pending() { return q.size; },
    get scheduled() { return scheduled; },
    get cancelled() { return cancelled; },
  };
}

function makeEvent(type, props = {}) {
  return {
    type,
    defaultPrevented: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() {},
    stopImmediatePropagation() {},
    ...props,
  };
}

/* ---------- 1. Tests for docs/js/convert.js & docs/js/write.js ---------- */
function setupDocsEnv() {
  const stats = {
    offsetWidthReads: 0,
    mirrorReplaces: 0,
    placeRectReads: 0,
  };
  const raf = createRafController();
  const hooks = {
    onOffsetWidth(el) {
      if (el.tagName === 'SPAN') stats.offsetWidthReads++;
    },
    onGetClientRects(el) {
      if (el.tagName === 'MARK') stats.placeRectReads++;
    },
  };

  const elements = new Map();
  const docRoot = new MockElement('html', hooks);
  docRoot.isConnected = true;
  const body = new MockElement('body', hooks);
  docRoot.appendChild(body);

  const register = (id, el) => {
    el.id = id;
    elements.set(id, el);
    body.appendChild(el);
    return el;
  };

  // Convert view elements
  register('sin', new MockTextArea(hooks));
  register('sout', new MockElement('div', hooks));
  register('dir-seg', new MockElement('div', hooks));
  register('mode-seg', new MockElement('div', hooks));
  register('s-stat', new MockElement('span', hooks));
  register('s-drop-zone', new MockElement('div', hooks));
  register('s-file', new MockInput('input', hooks));
  register('s-file-bar', new MockElement('div', hooks));
  register('s-file-name', new MockElement('span', hooks));
  register('s-file-meta', new MockElement('span', hooks));
  register('sin-preview', new MockElement('div', hooks));
  register('s-preview', new MockElement('button', hooks));
  register('s-strip-html', new MockElement('button', hooks));
  register('s-swap', new MockElement('button', hooks));
  register('s-upload', new MockElement('button', hooks));
  register('s-file-clear', new MockElement('button', hooks));
  register('s-clear', new MockElement('button', hooks));
  register('s-paste', new MockElement('button', hooks));
  register('s-copy', new MockElement('button', hooks));
  register('s-dl', new MockElement('button', hooks));
  register('s-send', new MockElement('button', hooks));
  register('layer', new MockElement('div', hooks));

  // Write view elements
  register('ime', new MockTextArea(hooks));
  const mirror = register('mirror', new MockElement('div', hooks));
  const origReplace = mirror.replaceChildren.bind(mirror);
  mirror.replaceChildren = (...args) => {
    stats.mirrorReplaces++;
    return origReplace(...args);
  };
  register('hit', new MockElement('div', hooks));
  register('cands', new MockElement('div', hooks));
  register('editor', new MockElement('div', hooks));
  register('ime-count', new MockElement('span', hooks));
  register('ime-stat', new MockElement('span', hooks));
  register('typing-seg', new MockElement('div', hooks));
  register('fs-dn', new MockElement('button', hooks));
  register('fs-up', new MockElement('button', hooks));
  register('f-q', new MockInput('input', hooks));
  register('f-r', new MockInput('input', hooks));
  register('findbar', new MockElement('div', hooks));
  register('f-n', new MockElement('span', hooks));
  register('f-next', new MockElement('button', hooks));
  register('f-prev', new MockElement('button', hooks));
  register('f-x', new MockElement('button', hooks));
  register('f-one', new MockElement('button', hooks));
  register('f-all', new MockElement('button', hooks));
  register('f-case', new MockElement('button', hooks));
  register('ime-find', new MockElement('button', hooks));
  register('ime-copy', new MockElement('button', hooks));
  register('ime-dl', new MockElement('button', hooks));
  register('ime-print', new MockElement('button', hooks));
  register('ime-share', new MockElement('button', hooks));
  register('ime-undo', new MockElement('button', hooks));
  register('ime-redo', new MockElement('button', hooks));
  register('ime-docs', new MockElement('button', hooks));
  register('ime-tools', new MockElement('button', hooks));

  const docListeners = new Map();
  const winListeners = new Map();
  const store = new Map();

  globalThis.localStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  };
  globalThis.document = {
    documentElement: docRoot,
    body,
    activeElement: null,
    getElementById: (id) => elements.get(id) || null,
    createElement: (tag) => (tag === 'textarea' ? new MockTextArea(hooks) : tag === 'input' ? new MockInput('input', hooks) : new MockElement(tag, hooks)),
    createElementNS: (_ns, tag) => new MockElement(tag, hooks),
    createDocumentFragment: () => new MockFragment(),
    createTextNode: (t) => new MockText(t),
    querySelectorAll: () => [],
    addEventListener: (t, fn) => {
      if (!docListeners.has(t)) docListeners.set(t, []);
      docListeners.get(t).push(fn);
    },
    removeEventListener: (t, fn) => {
      const a = docListeners.get(t);
      if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); }
    },
    dispatchEvent: (ev) => {
      for (const fn of (docListeners.get(ev.type) || []).slice()) fn(ev);
      return true;
    },
    execCommand: () => false,
  };
  globalThis.window = globalThis;
  globalThis.innerWidth = 1280;
  globalThis.innerHeight = 800;
  globalThis.scrollX = 0;
  globalThis.scrollY = 0;
  globalThis.scrollTo = () => {};
  globalThis.matchMedia = () => ({ matches: true });
  globalThis.requestAnimationFrame = raf.requestAnimationFrame;
  globalThis.cancelAnimationFrame = raf.cancelAnimationFrame;
  globalThis.addEventListener = (t, fn) => {
    if (!winListeners.has(t)) winListeners.set(t, []);
    winListeners.get(t).push(fn);
  };
  globalThis.removeEventListener = (t, fn) => {
    const a = winListeners.get(t);
    if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); }
  };
  if (typeof globalThis.CustomEvent === 'undefined') {
    globalThis.CustomEvent = class CustomEvent {
      constructor(type, init = {}) { this.type = type; this.detail = init.detail; }
    };
  }
  if (typeof globalThis.Event === 'undefined') {
    globalThis.Event = class Event {
      constructor(type) { this.type = type; }
    };
  }

  return { elements, stats, raf, winListeners };
}

const docsEnv = setupDocsEnv();
const coreMod = await import('../docs/js/core.js');
const convertMod = await import('../docs/js/convert.js');
const writeMod = await import('../docs/js/write.js');

test('convert.js: zero offsetWidth reads, batched rAF flash updates, and cancellation on clear', async () => {
  const sin = docsEnv.elements.get('sin');
  const sout = docsEnv.elements.get('sout');
  let callCount = 0;

  coreMod.setModel({
    analyze: async () => {
      callCount++;
      if (callCount === 1) {
        return [
          { src: 'nepal', out: 'नेपाल', word: true, alts: ['नेपाल'] },
          { src: ' ', out: ' ', word: false },
          { src: 'desh', out: 'देस', word: true, alts: ['देस', 'देश'] },
        ];
      }
      return [
        { src: 'nepal', out: 'नेपाल', word: true, alts: ['नेपाल'] },
        { src: ' ', out: ' ', word: false },
        { src: 'desh', out: 'देश', word: true, alts: ['देश', 'देस'] },
      ];
    },
    candidates: async () => ['नमस्ते', 'नमस्कार'],
  });

  docsEnv.raf.flush();
  docsEnv.stats.offsetWidthReads = 0;
  convertMod.activate(true);

  // First render: fresh spans should not flash and must not read offsetWidth
  sin.value = 'nepal desh';
  await convertMod.run();
  assert.equal(docsEnv.stats.offsetWidthReads, 0);
  assert.equal(sout.children.length, 3);
  assert.equal(sout.children[2].classList.contains('flash'), false);
  assert.equal(docsEnv.raf.pending, 0);

  // Second render: word 2 changes from देस -> देश
  sin.value = 'nepal desh!';
  await convertMod.run();
  assert.equal(docsEnv.stats.offsetWidthReads, 0, 'paint() must not read offsetWidth');
  assert.equal(sout.children[2].textContent, 'देश');
  assert.equal(sout.children[2].classList.contains('flash'), false, 'flash is removed during loop');
  assert.equal(docsEnv.raf.pending, 1, 'flash re-add is batched into one rAF');

  // Flush rAF -> flash added back
  docsEnv.raf.flush();
  assert.equal(sout.children[2].classList.contains('flash'), true, 'flash added in rAF callback');

  // Third render: change again, then clear before rAF fires -> pending rAF must be cancelled
  callCount = 0;
  sin.value = 'nepal desh';
  await convertMod.run();
  assert.equal(docsEnv.raf.pending, 1);
  const cancelledBefore = docsEnv.raf.cancelled;
  sin.value = '   ';
  await convertMod.run();
  assert.equal(docsEnv.raf.pending, 0, 'clearing sout cancels pending flash rAF');
  assert.ok(docsEnv.raf.cancelled > cancelledBefore);
  assert.equal(sout.children.length, 0);
});

test('write.js: caches paintMirror, coalesces paint/place in rAF, and updates only .sel on arrow keys', async () => {
  const ta = docsEnv.elements.get('ime');
  const box = docsEnv.elements.get('cands');
  const mirror = docsEnv.elements.get('mirror');
  const fq = docsEnv.elements.get('f-q');

  let resolveCtx;
  coreMod.setModel({
    isWord: () => true,
    candidates: async (tok) => (tok === 'namaste' ? ['नमस्ते', 'नमस्कार', 'नमास्ते'] : ['नेपाल']),
    analyze: async (_text) => new Promise((res) => {
      resolveCtx = () => res([
        { src: 'मेरो', out: 'मेरो', word: true, alts: ['मेरो'] },
        { src: 'namaste', out: 'नमस्कार', word: true, alts: ['नमस्कार', 'नमस्ते', 'नमास्ते'] },
      ]);
    }),
  });

  // Flush any boot rAF
  docsEnv.raf.flush();
  docsEnv.stats.mirrorReplaces = 0;
  docsEnv.stats.placeRectReads = 0;

  // Type after a Nepali word so ctxCands also triggers a second paint(t)
  ta.value = 'मेरो namaste';
  ta.selectionStart = ta.selectionEnd = ta.value.length;
  ta.dispatchEvent(makeEvent('input'));

  // Wait for plain candidates microtask
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(docsEnv.raf.pending, 1, 'paint() is scheduled on rAF');
  assert.equal(docsEnv.stats.mirrorReplaces, 0, 'mirror not rebuilt synchronously before rAF');

  // Resolve ctxCands in the SAME animation frame -> should coalesce into the single pending rAF
  resolveCtx();
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(docsEnv.raf.pending, 1, 'second paint(t) coalesced into the same rAF');

  docsEnv.raf.flush();
  assert.equal(docsEnv.stats.mirrorReplaces, 1, 'mirror built exactly once for both refresh paint calls');
  assert.equal(docsEnv.stats.placeRectReads, 1, 'place() read layout once');
  const btns = box.querySelectorAll('.cand');
  assert.equal(btns.length, 4); // 3 Devanagari + 1 Roman
  assert.equal(btns[0].classList.contains('sel'), true);
  assert.equal(btns[1].classList.contains('sel'), false);

  // ArrowRight updates ONLY .sel classes — no mirror rebuild, no box rebuild, no place() layout reads
  const firstBtnRef = btns[0];
  ta.dispatchEvent(makeEvent('keydown', { key: 'ArrowRight' }));
  assert.equal(docsEnv.raf.pending, 0, 'arrow key does not schedule full paint rAF');
  assert.equal(docsEnv.stats.mirrorReplaces, 1, 'arrow key does not rebuild mirror');
  assert.equal(docsEnv.stats.placeRectReads, 1, 'arrow key does not run place()');
  assert.equal(box.querySelectorAll('.cand')[0], firstBtnRef, 'existing candidate buttons are reused');
  assert.equal(btns[0].classList.contains('sel'), false);
  assert.equal(btns[1].classList.contains('sel'), true);

  // ArrowLeft moves selection back without rebuilding
  ta.dispatchEvent(makeEvent('keydown', { key: 'ArrowLeft' }));
  assert.equal(btns[0].classList.contains('sel'), true);
  assert.equal(btns[1].classList.contains('sel'), false);
  assert.equal(docsEnv.stats.mirrorReplaces, 1);

  // Trigger resize -> paint(t) runs on rAF, but paintMirror hits cache and skips mirror.replaceChildren
  for (const fn of docsEnv.winListeners.get('resize') || []) fn(makeEvent('resize'));
  docsEnv.raf.flush();
  assert.equal(docsEnv.stats.mirrorReplaces, 1, 'paintMirror skipped rebuild when value/token/find/ctxMark unchanged');

  // Open Find and search -> invalidates mirror cache and rebuilds mirror with .fc mark
  writeMod.openFind();
  fq.value = 'मेरो';
  fq.dispatchEvent(makeEvent('input'));
  assert.ok(docsEnv.stats.mirrorReplaces >= 2, 'findRun invalidated mirror cache and rebuilt mirror');
  assert.ok(mirror.querySelector('.fc'), 'find highlight mark rendered in mirror');

  // Close Find -> invalidates mirror cache and removes .fc mark
  const replacesBeforeClose = docsEnv.stats.mirrorReplaces;
  docsEnv.elements.get('f-x').click();
  assert.equal(docsEnv.stats.mirrorReplaces, replacesBeforeClose + 1, 'closeFind invalidated mirror cache');
  assert.equal(mirror.querySelector('.fc'), null, 'find highlight cleared from mirror');
});

test('write.js: rAF-batched fit(), incremental single-line paintMirror(), and debounced counts()', async () => {
  const ta = docsEnv.elements.get('ime');
  const mirror = docsEnv.elements.get('mirror');
  const countEl = docsEnv.elements.get('ime-count');

  coreMod.setModel({
    isWord: () => true,
    candidates: async () => ['नमस्ते', 'नमस्कार'],
    analyze: async () => null,
  });

  // Track style.height writes on ta
  const heightWrites = [];
  let currentHeight = '';
  Object.defineProperty(ta.style, 'height', {
    configurable: true,
    get() { return currentHeight; },
    set(v) { currentHeight = v; heightWrites.push(v); },
  });
  ta.clientHeight = 350;
  ta.scrollHeight = 350;

  // Seed a multi-paragraph document
  ta.value = 'पहिलो अनुच्छेद नेपाल।\n\nदोस्रो अनुच्छेद हिमाल।\n\nतेस्रो अनुच्छेद ';
  ta.selectionStart = ta.selectionEnd = ta.value.length;
  ta.dispatchEvent(makeEvent('input'));
  await new Promise((r) => setTimeout(r, 10));
  docsEnv.raf.flush();

  // Wait for initial debounced counts to settle
  await new Promise((r) => setTimeout(r, 180));
  assert.equal(countEl.textContent, '8 words  63 chars');

  // Establish initial mirror children (5 lines including blank lines)
  assert.equal(mirror.childNodes.length, 5);
  const para0Ref = mirror.childNodes[0];
  const para2Ref = mirror.childNodes[2];
  const lastLineRef = mirror.childNodes[4];

  // Reset counters before typing characters into the last paragraph
  docsEnv.stats.mirrorReplaces = 0;
  heightWrites.length = 0;
  const countBeforeTyping = countEl.textContent;

  // Type 'n', 'na', 'nam', 'nama' — growing text on the same line
  ta.scrollHeight = 420; // simulate first line wrap exceeding 350px
  for (const ch of ['n', 'a', 'm', 'a']) {
    ta.value += ch;
    ta.selectionStart = ta.selectionEnd = ta.value.length;
    ta.dispatchEvent(makeEvent('input'));
    assert.equal(heightWrites.length, ch === 'n' ? 0 : 1, 'fit() never writes style.height synchronously on input');
    assert.equal(countEl.textContent, countBeforeTyping, 'counts() is debounced during typing');
    await new Promise((r) => setTimeout(r, 10));
    docsEnv.raf.flush();
    ta.clientHeight = 420; // browser applied 420px height
  }

  assert.equal(docsEnv.stats.mirrorReplaces, 0, 'incremental single-line typing never calls mirror.replaceChildren');
  assert.equal(mirror.childNodes[0], para0Ref, 'untouched paragraph 0 DOM node is preserved');
  assert.equal(mirror.childNodes[2], para2Ref, 'untouched paragraph 2 DOM node is preserved');
  assert.equal(mirror.childNodes[4], lastLineRef, 'active paragraph DOM node is updated in place');
  const markEl = mirror.querySelector('.cm');
  assert.ok(markEl, 'composing mark rendered in active line');
  assert.equal(markEl.textContent, 'nama');
  assert.deepEqual(heightWrites, ['420px'], 'fit() wrote new height once without collapsing to auto');

  // Extend token by one more char -> exact same <mark class="cm"> element reused in place
  ta.value += 's';
  ta.selectionStart = ta.selectionEnd = ta.value.length;
  ta.dispatchEvent(makeEvent('input'));
  await new Promise((r) => setTimeout(r, 10));
  docsEnv.raf.flush();
  assert.equal(docsEnv.stats.mirrorReplaces, 0);
  assert.equal(mirror.querySelector('.cm'), markEl, 'composing <mark> element is reused in place');
  assert.equal(markEl.textContent, 'namas');

  // Simulate deletion (shrinking) -> fit() measures via 'auto' in rAF and shrinks
  heightWrites.length = 0;
  ta.value = ta.value.slice(0, -10) + ' 😀';
  ta.selectionStart = ta.selectionEnd = ta.value.length;
  ta.scrollHeight = 350;
  ta.clientHeight = 350;
  ta.dispatchEvent(makeEvent('input'));
  await new Promise((r) => setTimeout(r, 10));
  docsEnv.raf.flush();
  assert.deepEqual(heightWrites, ['auto'], 'fit() collapses to auto on shrink and resets height when within min-height');

  // Wait for debounced counts() -> verify emoji surrogate pair counts as 1 code point
  await new Promise((r) => setTimeout(r, 180));
  const expectedWords = ta.value.trim().split(/\s+/).length;
  const expectedChars = [...ta.value].length;
  assert.equal(countEl.textContent, `${expectedWords} words  ${expectedChars} chars`);

  // Restore plain style.height property
  delete ta.style.height;
  ta.style.height = '';
});

/* ---------- 2. Tests for extension/content.js ---------- */
function setupExtensionEnv(opts = {}) {
  const raf = createRafController();
  const winListeners = new Map();
  const docListeners = new Map();
  const messageListeners = [];
  const metrics = {
    createdDivs: 0,
    computedStyleCalls: 0,
    sendMessageCalls: 0,
    candsRequests: 0,
    barInnerHTMLWrites: 0,
    barOffsetWidthReads: 0,
    barOffsetHeightReads: 0,
    rectReads: 0,
    mirrorRemovals: 0,
  };

  let barElRef = null;
  const hooks = {
    onInnerHTML(el, v) {
      if (el === barElRef || el.classList.contains('bar')) {
        metrics.barInnerHTMLWrites++;
        const html = String(v || '');
        const chips = [];
        const re = /<div class="([^"]+)" data-i="(\d+)"[^>]*>/g;
        let m;
        while ((m = re.exec(html))) {
          const chip = new MockElement('div', hooks);
          chip.className = m[1];
          chip.dataset.i = m[2];
          chips.push(chip);
        }
        el.replaceChildren(...chips);
      }
    },
    onOffsetWidth(el) {
      if (el === barElRef || el.classList.contains('bar')) metrics.barOffsetWidthReads++;
    },
    onOffsetHeight(el) {
      if (el === barElRef || el.classList.contains('bar')) metrics.barOffsetHeightReads++;
    },
    onGetBoundingClientRect() {
      metrics.rectReads++;
    },
    onGetClientRects() {
      metrics.rectReads++;
    },
  };

  const docRoot = new MockElement('html', hooks);
  docRoot.isConnected = true;
  const body = new MockElement('body', hooks);
  docRoot.appendChild(body);

  class MockRange {
    constructor(rect = { left: 20, top: 40, right: 20, bottom: 60, width: 0, height: 20 }) {
      this.startContainer = null;
      this.startOffset = 0;
      this.endContainer = null;
      this.endOffset = 0;
      this._rect = rect;
    }
    setStart(node, offset) { this.startContainer = node; this.startOffset = offset; }
    setEnd(node, offset) { this.endContainer = node; this.endOffset = offset; }
    collapse(toStart) {
      if (toStart) { this.endContainer = this.startContainer; this.endOffset = this.startOffset; }
      else { this.startContainer = this.endContainer; this.startOffset = this.endOffset; }
    }
    cloneRange() {
      const r = new MockRange({ ...this._rect });
      r.startContainer = this.startContainer; r.startOffset = this.startOffset;
      r.endContainer = this.endContainer; r.endOffset = this.endOffset;
      return r;
    }
    getClientRects() { return [{ ...this._rect }]; }
    getBoundingClientRect() { return { ...this._rect }; }
  }

  function createMockSelection(textNode, startOffset, endOffset = startOffset, rect) {
    const range = new MockRange(rect);
    range.setStart(textNode, startOffset);
    range.setEnd(textNode, endOffset);
    const sel = {
      _ranges: [range],
      get rangeCount() { return this._ranges.length; },
      get isCollapsed() {
        const r = this._ranges[0];
        return !!r && r.startContainer === r.endContainer && r.startOffset === r.endOffset;
      },
      get anchorNode() { return this._ranges[0] ? this._ranges[0].startContainer : null; },
      get anchorOffset() { return this._ranges[0] ? this._ranges[0].startOffset : 0; },
      getRangeAt(i) { return this._ranges[i]; },
      removeAllRanges() { this._ranges = []; },
      addRange(r) {
        if (rect && (!r._rect || (r._rect.left === 20 && r._rect.top === 40))) r._rect = { ...rect };
        this._ranges = [r];
      },
      toString() {
        const r = this._ranges[0];
        if (!r || !r.startContainer || r.startContainer.nodeType !== 3) return '';
        return r.startContainer.data.slice(r.startOffset, r.endOffset);
      },
    };
    return sel;
  }

  class MockInputEvent {
    constructor(type, init = {}) {
      this.type = type;
      Object.assign(this, init);
    }
  }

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
    location: { hostname: 'example.com' },
    Element: MockElement,
    HTMLInputElement: MockInput,
    HTMLTextAreaElement: MockTextArea,
    ShadowRoot: MockShadowRoot,
    InputEvent: MockInputEvent,
    requestAnimationFrame: raf.requestAnimationFrame,
    cancelAnimationFrame: raf.cancelAnimationFrame,
    addEventListener(type, fn) {
      if (!winListeners.has(type)) winListeners.set(type, []);
      winListeners.get(type).push(fn);
    },
    removeEventListener(type, fn) {
      const a = winListeners.get(type);
      if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); }
    },
    getComputedStyle(el) {
      metrics.computedStyleCalls++;
      return {
        fontFamily: 'sans-serif',
        fontSize: el._fontSize || '16px',
        fontWeight: '400',
        fontStyle: 'normal',
        letterSpacing: '0px',
        textTransform: 'none',
        wordSpacing: '0px',
        textIndent: '0px',
        paddingTop: '4px',
        paddingRight: '4px',
        paddingBottom: '4px',
        paddingLeft: '4px',
        borderTopWidth: '1px',
        borderRightWidth: '1px',
        borderBottomWidth: '1px',
        borderLeftWidth: '1px',
        boxSizing: 'border-box',
        lineHeight: '20px',
        tabSize: '4',
      };
    },
    getSelection() { return null; },
    document: {
      documentElement: docRoot,
      body,
      activeElement: null,
      hasFocus: () => true,
      addEventListener(type, fn) {
        if (!docListeners.has(type)) docListeners.set(type, []);
        docListeners.get(type).push(fn);
      },
      removeEventListener(type, fn) {
        const a = docListeners.get(type);
        if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); }
      },
      createRange: () => new MockRange(),
      createElement(tag) {
        if (tag === 'div') metrics.createdDivs++;
        const el = tag === 'textarea' ? new MockTextArea(hooks) : tag === 'input' ? new MockInput('input', hooks) : new MockElement(tag, hooks);
        if (tag === 'div') {
          const orig = el.remove.bind(el);
          el.remove = () => {
            if (el.style.cssText.includes('visibility:hidden')) metrics.mirrorRemovals++;
            return orig();
          };
        }
        return el;
      },
      createTextNode: (t) => new MockText(t),
      execCommand(cmd, _ui, val) {
        if (cmd !== 'insertText') return false;
        let active = sandbox.document.activeElement;
        while (active && active.shadowRoot && active.shadowRoot.activeElement) active = active.shadowRoot.activeElement;
        if (!active) return false;
        if ('value' in active) {
          active.setRangeText(String(val), active.selectionStart, active.selectionEnd);
          return true;
        }
        const root = active.getRootNode();
        const sel = (root && typeof root.getSelection === 'function' ? root.getSelection() : null) || sandbox.getSelection();
        if (!sel || !sel.rangeCount) return false;
        const r = sel.getRangeAt(0);
        if (!r.startContainer || r.startContainer.nodeType !== 3) return false;
        const s = String(val);
        r.startContainer.data = r.startContainer.data.slice(0, r.startOffset) + s + r.startContainer.data.slice(r.endOffset);
        const pos = r.startOffset + s.length;
        r.setStart(r.startContainer, pos);
        r.setEnd(r.startContainer, pos);
        return true;
      },
    },
    chrome: {
      runtime: {
        id: 'test-ext-id',
        lastError: null,
        sendMessage(msg, cb) {
          metrics.sendMessageCalls++;
          if (msg.t === 'tlm:cands') metrics.candsRequests++;
          if (opts.onMessage) { opts.onMessage(msg, cb); return; }
          if (msg.t === 'tlm:cands') cb({ cands: ['नमस्ते', 'नमस्कार'] });
          else if (msg.t === 'tlm:convert') cb({ out: `DEV(${msg.text})` });
          else if (msg.t === 'tlm:texttool') cb({ out: `TOOL[${msg.tool}](${msg.text})` });
          else cb({});
        },
        onMessage: { addListener(fn) { messageListeners.push(fn); } },
      },
      storage: {
        local: {
          get: () => Promise.resolve({ enabled: true, lang: 'ne', danda: true, bar: true, disabledHosts: [], pref: {}, enWords: {} }),
          set: () => Promise.resolve(),
        },
        onChanged: { addListener() {} },
      },
    },
  };
  sandbox.window = sandbox;
  sandbox.window.top = sandbox.window;
  sandbox.__tlmGuard = { ...guardMod };

  const code = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
  vm.runInNewContext(code, sandbox, { filename: 'extension/content.js' });

  const dispatchWin = (type, ev) => {
    for (const fn of (winListeners.get(type) || []).slice()) fn(ev);
  };
  const dispatchMessage = (msg) => {
    for (const fn of messageListeners.slice()) fn(msg);
  };

  const captureBarEl = () => {
    for (const child of docRoot.childNodes) {
      if (child._shadow) {
        const b = child._shadow.querySelector('.bar');
        if (b) { barElRef = b; return b; }
      }
    }
    return null;
  };

  return { sandbox, raf, metrics, body, docRoot, dispatchWin, dispatchMessage, captureBarEl, createMockSelection, MockInput, MockTextArea, MockElement, MockText, MockShadowRoot };
}

test('extension/content.js: caches caret mirror, recopies styles lazily, and disposes cleanly', async () => {
  const env = setupExtensionEnv();
  await new Promise((r) => setTimeout(r, 10)); // allow chrome.storage.local.get to resolve

  const input1 = new env.MockInput('input');
  const input2 = new env.MockInput('input');
  env.body.appendChild(input1);
  env.body.appendChild(input2);

  // Type "n" then "na" then "nam" in input1
  input1.value = 'n'; input1.selectionStart = input1.selectionEnd = 1;
  env.dispatchWin('input', makeEvent('input', { target: input1 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();

  const divsAfterFirst = env.metrics.createdDivs;
  const stylesAfterFirst = env.metrics.computedStyleCalls;
  assert.equal(stylesAfterFirst, 1, 'computed styles copied once for input1');

  input1.value = 'na'; input1.selectionStart = input1.selectionEnd = 2;
  env.dispatchWin('input', makeEvent('input', { target: input1 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();

  input1.value = 'nam'; input1.selectionStart = input1.selectionEnd = 3;
  env.dispatchWin('input', makeEvent('input', { target: input1 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();

  assert.equal(env.metrics.createdDivs, divsAfterFirst, 'mirror div is reused across renders');
  assert.equal(env.metrics.computedStyleCalls, stylesAfterFirst, 'computed styles are not recopied for same element/width');

  // Resize input1 width -> styles recopied once
  input1.clientWidth = 420;
  input1.value = 'nama'; input1.selectionStart = input1.selectionEnd = 4;
  env.dispatchWin('input', makeEvent('input', { target: input1 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(env.metrics.computedStyleCalls, stylesAfterFirst + 1, 'styles recopied when element width changes');

  // Switch focus to input2 -> styles recopied once
  input2.value = 'nepal'; input2.selectionStart = input2.selectionEnd = 5;
  env.dispatchWin('input', makeEvent('input', { target: input2 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(env.metrics.computedStyleCalls, stylesAfterFirst + 2, 'styles recopied when focused element changes');

  // Window resize invalidates mirror styles
  const stylesBeforeResize = env.metrics.computedStyleCalls;
  env.dispatchWin('resize', makeEvent('resize'));
  env.raf.flush();
  assert.equal(env.metrics.computedStyleCalls, stylesBeforeResize + 1, 'window resize invalidates mirror styles');

  // Blur invalidates mirror styles
  const stylesBeforeBlur = env.metrics.computedStyleCalls;
  env.dispatchWin('blur', makeEvent('blur', { target: input2 }));
  input2.value = 'nepa'; input2.selectionStart = input2.selectionEnd = 4;
  env.dispatchWin('input', makeEvent('input', { target: input2 }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(env.metrics.computedStyleCalls, stylesBeforeBlur + 1, 'blur invalidates mirror styles');

  // Dispose removes cached mirror div
  const mirrorRemovalsBefore = env.metrics.mirrorRemovals;
  env.sandbox.window.__tlmKeyboard.dispose();
  assert.equal(env.metrics.mirrorRemovals, mirrorRemovalsBefore + 1, 'dispose() removes cached mirror div');
  assert.equal(env.sandbox.window.__tlmKeyboard, null);
});

test('extension/content.js: deduplicates keyup after input, allows nav keys and custom editors, and rAF-throttles scroll', async () => {
  const env = setupExtensionEnv();
  await new Promise((r) => setTimeout(r, 10));

  const input = new env.MockInput('input');
  env.body.appendChild(input);

  // 1. Normal input followed by keyup with same prefix -> keyup does NOT call refresh again
  input.value = 'hello'; input.selectionStart = input.selectionEnd = 5;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  const barEl = env.captureBarEl();
  assert.ok(barEl, 'candidate bar created');

  const innerHTMLWritesAfterInput = env.metrics.barInnerHTMLWrites;
  const sendsAfterInput = env.metrics.sendMessageCalls;

  env.dispatchWin('keyup', makeEvent('keyup', { target: input, key: 'o' }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(env.metrics.sendMessageCalls, sendsAfterInput, 'keyup after input with same prefix skipped refresh');
  assert.equal(env.metrics.barInnerHTMLWrites, innerHTMLWritesAfterInput, 'keyup after input did not re-render bar');

  // 2. Custom editor that does NOT emit input -> keyup DOES run refresh
  input.value = 'world'; input.selectionStart = input.selectionEnd = 5;
  env.dispatchWin('keyup', makeEvent('keyup', { target: input, key: 'd' }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(env.metrics.sendMessageCalls, sendsAfterInput + 1, 'keyup without prior input runs refresh');

  // 3. Navigation key (Home / Backspace) ALWAYS runs refresh even if prefix matches
  const writesBeforeNav = env.metrics.barInnerHTMLWrites;
  input.value = 'worl'; input.selectionStart = input.selectionEnd = 4;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  const writesAfterBackInput = env.metrics.barInnerHTMLWrites;
  assert.ok(writesAfterBackInput > writesBeforeNav);
  env.dispatchWin('keyup', makeEvent('keyup', { target: input, key: 'Backspace' }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.ok(env.metrics.barInnerHTMLWrites > writesAfterBackInput, 'Backspace keyup is allowed to run refresh');

  // 4. Scroll events are throttled via one rAF and do NOT rewrite barEl.innerHTML
  const writesBeforeScroll = env.metrics.barInnerHTMLWrites;
  const scheduledBeforeScroll = env.raf.scheduled;
  input._rect.top = 120;
  env.dispatchWin('scroll', makeEvent('scroll'));
  env.dispatchWin('scroll', makeEvent('scroll'));
  env.dispatchWin('scroll', makeEvent('scroll'));
  assert.equal(env.raf.pending, 1, 'multiple scroll events coalesce into one rAF');
  assert.equal(env.raf.scheduled, scheduledBeforeScroll + 1);
  assert.equal(env.metrics.barInnerHTMLWrites, writesBeforeScroll, 'scroll never rewrites barEl.innerHTML');

  env.raf.flush();
  assert.equal(env.metrics.barInnerHTMLWrites, writesBeforeScroll, 'flushed scroll rAF only repositions bar');
  assert.equal(barEl.style.top, '156px'); // er.top(120) + offsetTop(8) + offsetHeight(22) + 6 = 156px

  env.sandbox.window.__tlmKeyboard.dispose();
});

test('extension/content.js: single open Shadow DOM input, textarea, and contenteditable typing, commit, and Backspace revert', async () => {
  const env = setupExtensionEnv();
  await new Promise((r) => setTimeout(r, 10));

  // 1. Open Shadow DOM <input>: retargeted e.target is host, composedPath starts with inner input
  const host = new env.MockElement('x-search');
  env.body.appendChild(host);
  const shadow = host.attachShadow({ mode: 'open' });
  const input = new env.MockInput('input');
  shadow.appendChild(input);

  env.sandbox.document.activeElement = host;
  shadow.activeElement = input;

  input.value = 'namaste';
  input.selectionStart = input.selectionEnd = 7;
  env.dispatchWin('input', makeEvent('input', {
    target: host,
    composedPath: () => [input, shadow, host, env.body, env.docRoot],
  }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();

  const barEl = env.captureBarEl();
  assert.ok(barEl, 'candidate bar created for shadow input');
  assert.equal(barEl.style.display, 'flex', 'candidate bar visible for shadow input');
  assert.ok(barEl.innerHTML.includes('नमस्ते'), 'candidates rendered for shadow input');

  // Press Space -> commits synchronously inside shadow input
  env.dispatchWin('keydown', makeEvent('keydown', {
    key: ' ',
    target: host,
    composedPath: () => [input, shadow, host, env.body, env.docRoot],
  }));
  assert.equal(input.value, 'नमस्ते', 'Space commits Devanagari in shadow input');
  // Browser inserts trailing space after synchronous commit
  input.value = 'नमस्ते ';
  input.selectionStart = input.selectionEnd = input.value.length;

  // Press Backspace right after commit -> reverts to Roman text
  const bsEv = makeEvent('keydown', {
    key: 'Backspace',
    target: host,
    composedPath: () => [input, shadow, host, env.body, env.docRoot],
  });
  env.dispatchWin('keydown', bsEv);
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(bsEv.defaultPrevented, true, 'Backspace revert intercepted in shadow input');
  assert.equal(input.value, 'namaste', 'Backspace reverts committed word to Roman in shadow input');

  // 2. Open Shadow DOM <textarea> with period -> danda commit
  const ta = new env.MockTextArea();
  shadow.appendChild(ta);
  shadow.activeElement = ta;
  ta.value = 'namaste';
  ta.selectionStart = ta.selectionEnd = 7;
  env.dispatchWin('input', makeEvent('input', {
    target: host,
    composedPath: () => [ta, shadow, host, env.body, env.docRoot],
  }));
  await new Promise((r) => setTimeout(r, 10));
  const dotEv = makeEvent('keydown', {
    key: '.',
    target: host,
    composedPath: () => [ta, shadow, host, env.body, env.docRoot],
  });
  env.dispatchWin('keydown', dotEv);
  assert.equal(dotEv.defaultPrevented, true, 'period danda commit intercepts default key');
  assert.equal(ta.value, 'नमस्ते।', 'period commits Devanagari with danda in shadow textarea');

  // 3. Open Shadow DOM contenteditable: window.getSelection() is null, shadow.getSelection() provides caret & rect
  const ce = new env.MockElement('div');
  ce.isContentEditable = true;
  const txt = new env.MockText('namaste');
  ce.appendChild(txt);
  shadow.appendChild(ce);
  shadow.activeElement = ce;
  shadow._selection = env.createMockSelection(txt, 7, 7, { left: 100, top: 200, right: 100, bottom: 222, width: 0, height: 22 });

  // Event composedPath starts with Text node -> composedTarget resolves to parentElement (ce)
  env.dispatchWin('input', makeEvent('input', {
    target: host,
    composedPath: () => [txt, ce, shadow, host, env.body, env.docRoot],
  }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(barEl.style.display, 'flex', 'candidate bar visible for shadow contenteditable');
  assert.equal(barEl.style.top, '228px', 'caretRect uses shadowRoot.getSelection() range rect (222 + 6)');

  // Commit with Space in contenteditable (async path uses shadowRoot.getSelection() in selectBack & caretPos)
  const spaceEv = makeEvent('keydown', {
    key: ' ',
    target: host,
    composedPath: () => [txt, ce, shadow, host, env.body, env.docRoot],
  });
  env.dispatchWin('keydown', spaceEv);
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(spaceEv.defaultPrevented, true);
  assert.equal(txt.data, 'नमस्ते ', 'contenteditable in shadow DOM commits via shadowRoot.getSelection()');

  // Backspace right after commit in shadow contenteditable -> reverts
  const ceBsEv = makeEvent('keydown', {
    key: 'Backspace',
    target: host,
    composedPath: () => [txt, ce, shadow, host, env.body, env.docRoot],
  });
  env.dispatchWin('keydown', ceBsEv);
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(ceBsEv.defaultPrevented, true);
  assert.equal(txt.data, 'namaste', 'Backspace reverts committed word in shadow contenteditable');

  env.sandbox.window.__tlmKeyboard.dispose();
});

test('extension/content.js: nested open Shadow DOM (2 levels) resolves inner editable across all event listeners and context menu actions', async () => {
  const env = setupExtensionEnv();
  await new Promise((r) => setTimeout(r, 10));

  const outerHost = new env.MockElement('outer-app');
  env.body.appendChild(outerHost);
  const outerShadow = outerHost.attachShadow({ mode: 'open' });

  const innerHost = new env.MockElement('inner-editor');
  outerShadow.appendChild(innerHost);
  const innerShadow = innerHost.attachShadow({ mode: 'open' });

  const input = new env.MockInput('input');
  innerShadow.appendChild(input);
  const ce = new env.MockElement('div');
  ce.isContentEditable = true;
  const ceText = new env.MockText('hello');
  ce.appendChild(ceText);
  innerShadow.appendChild(ce);

  const nestedPath = (el) => [el, innerShadow, innerHost, outerShadow, outerHost, env.body, env.docRoot];

  // Focus into nested input
  env.sandbox.document.activeElement = outerHost;
  outerShadow.activeElement = innerHost;
  innerShadow.activeElement = input;

  // 1. keyup without prior input (custom editor path) resolves nested input
  input.value = 'nepal';
  input.selectionStart = input.selectionEnd = 5;
  env.dispatchWin('keyup', makeEvent('keyup', { key: 'l', target: outerHost, composedPath: () => nestedPath(input) }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  const barEl = env.captureBarEl();
  assert.equal(barEl.style.display, 'flex', 'keyup resolves nested shadow input');

  // 2. click inside nested shadow input keeps bar open / refreshes
  env.dispatchWin('click', makeEvent('click', { target: outerHost, composedPath: () => nestedPath(input) }));
  await new Promise((r) => setTimeout(r, 10));
  env.raf.flush();
  assert.equal(barEl.style.display, 'flex', 'click inside nested shadow input preserves candidate bar');

  // 3. compositionend resolves nested shadow input
  input.value = 'kathmandu';
  input.selectionStart = input.selectionEnd = 9;
  env.dispatchWin('compositionend', makeEvent('compositionend', { target: outerHost, composedPath: () => nestedPath(input) }));
  await new Promise((r) => setTimeout(r, 30));
  env.raf.flush();
  assert.equal(barEl.style.display, 'flex', 'compositionend resolves nested shadow input');

  // 4. Commit then focusin on a different nested element clears st.last so Backspace does not revert
  env.dispatchWin('keydown', makeEvent('keydown', { key: ' ', target: outerHost, composedPath: () => nestedPath(input) }));
  input.value = 'नमस्ते ';
  input.selectionStart = input.selectionEnd = input.value.length;
  env.dispatchWin('focusin', makeEvent('focusin', { target: outerHost, composedPath: () => nestedPath(ce) }));
  const bsAfterFocusSwitch = makeEvent('keydown', { key: 'Backspace', target: outerHost, composedPath: () => nestedPath(input) });
  env.dispatchWin('keydown', bsAfterFocusSwitch);
  assert.equal(bsAfterFocusSwitch.defaultPrevented, false, 'focusin on different nested element clears revert state');

  // 5. beforeinput on nested contenteditable schedules refresh
  innerShadow.activeElement = ce;
  innerShadow._selection = env.createMockSelection(ceText, 5, 5, { left: 40, top: 80, right: 40, bottom: 100, width: 0, height: 20 });
  env.dispatchWin('beforeinput', makeEvent('beforeinput', { target: outerHost, composedPath: () => [ceText, ...nestedPath(ce)] }));
  await new Promise((r) => setTimeout(r, 30));
  env.raf.flush();
  assert.equal(barEl.style.display, 'flex', 'beforeinput resolves nested shadow contenteditable');

  // 6. Context menu: content:convertSelection in nested shadow contenteditable (uses deepActiveElement + selectionFor)
  innerShadow._selection = env.createMockSelection(ceText, 0, 5);
  env.dispatchMessage({ t: 'content:convertSelection' });
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(ceText.data, 'DEV(hello)', 'content:convertSelection converts selection in nested shadow contenteditable');

  // 7. Context menu: content:textTool in nested shadow input (uses deepActiveElement)
  innerShadow.activeElement = input;
  input.value = 'namaste nepal';
  input.selectionStart = 0;
  input.selectionEnd = 7;
  env.dispatchMessage({ t: 'content:textTool', tool: 'fix' });
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(input.value, 'TOOL[fix](namaste) nepal', 'content:textTool replaces selection in nested shadow input');

  // 8. Guardrails: password input and code editor inside open shadow DOM remain skipped; closed shadow root is ignored
  const pw = new env.MockInput('input');
  pw.type = 'password';
  pw.value = 'secret';
  pw.selectionStart = pw.selectionEnd = 6;
  innerShadow.appendChild(pw);
  const sendsBeforeGuard = env.metrics.sendMessageCalls;
  env.dispatchWin('input', makeEvent('input', { target: outerHost, composedPath: () => nestedPath(pw) }));
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(env.metrics.sendMessageCalls, sendsBeforeGuard, 'password input inside shadow DOM is skipped');

  const codeWrap = new env.MockElement('div');
  codeWrap.className = 'cm-editor';
  const codeCe = new env.MockElement('div');
  codeCe.isContentEditable = true;
  codeWrap.appendChild(codeCe);
  innerShadow.appendChild(codeWrap);
  env.dispatchWin('input', makeEvent('input', { target: outerHost, composedPath: () => nestedPath(codeCe) }));
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(env.metrics.sendMessageCalls, sendsBeforeGuard, 'code editor inside shadow DOM is skipped');

  const closedHost = new env.MockElement('closed-widget');
  env.body.appendChild(closedHost);
  closedHost.attachShadow({ mode: 'closed' });
  env.sandbox.document.activeElement = closedHost;
  env.dispatchMessage({ t: 'content:convertSelection' });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(env.metrics.sendMessageCalls, sendsBeforeGuard, 'closed shadow root is ignored safely');

  env.sandbox.window.__tlmKeyboard.dispose();
});

test('extension/content.js: cancels pending beforeinput timer on input/clear/dispose while keeping beforeinput-only fallback', async () => {
  const pendingCbs = [];
  const env = setupExtensionEnv({
    onMessage(msg, cb) {
      if (msg.t === 'tlm:cands') {
        pendingCbs.push(() => cb({ cands: ['नमस्ते', 'नमस्कार'] }));
        setTimeout(() => {
          const fn = pendingCbs.shift();
          if (fn) fn();
        }, 25);
        return;
      }
      cb({});
    },
  });
  await new Promise((r) => setTimeout(r, 10));

  const ce = new env.MockElement('div');
  ce.isContentEditable = true;
  const txt = new env.MockText('namaste');
  ce.appendChild(txt);
  env.body.appendChild(ce);
  env.sandbox.document.activeElement = ce;
  env.sandbox.getSelection = () => env.createMockSelection(txt, txt.data.length, txt.data.length, { left: 50, top: 100, right: 50, bottom: 120, width: 0, height: 20 });

  // 1. Standard contenteditable keystroke: beforeinput followed by input -> softT canceled, only ONE refresh/lookup runs
  env.dispatchWin('beforeinput', makeEvent('beforeinput', { target: ce }));
  env.dispatchWin('input', makeEvent('input', { target: ce }));
  await new Promise((r) => setTimeout(r, 45)); // past 16ms softT and 25ms async lookup
  assert.equal(env.metrics.candsRequests, 1, 'beforeinput + input runs refresh() once without firing stale softT');
  assert.equal(env.raf.pending, 1, 'single rAF scheduled for loading + candidate resolution');
  env.raf.flush();
  const barEl = env.captureBarEl();
  assert.equal(barEl.style.display, 'flex');
  assert.equal(env.metrics.barInnerHTMLWrites, 1, 'loading + candidate response coalesced into one bar write');

  // 2. Custom contenteditable editor emitting beforeinput WITHOUT input -> 16ms fallback still fires
  txt.data = 'nepal';
  env.dispatchWin('beforeinput', makeEvent('beforeinput', { target: ce }));
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(env.metrics.candsRequests, 2, 'beforeinput without input still triggers 16ms soft() fallback');
  env.raf.flush();
  assert.equal(barEl.style.display, 'flex');

  // 3. blur / clear() cancels pending beforeinput softT timer
  txt.data = 'pokhara';
  env.dispatchWin('beforeinput', makeEvent('beforeinput', { target: ce }));
  env.dispatchWin('blur', makeEvent('blur', { target: ce }));
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(env.metrics.candsRequests, 2, 'blur/clear() cancels pending softT timer');
  assert.equal(barEl.style.display, 'none');

  // 4. dispose() cancels pending beforeinput softT timer
  txt.data = 'lalitpur';
  env.dispatchWin('beforeinput', makeEvent('beforeinput', { target: ce }));
  env.sandbox.window.__tlmKeyboard.dispose();
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(env.metrics.candsRequests, 2, 'dispose() cancels pending softT timer');
});

test('extension/content.js: coalesces rapid renders into one rAF, cancels on hideBar, and toggles arrow selection in place', async () => {
  const env = setupExtensionEnv();
  await new Promise((r) => setTimeout(r, 10));

  const input = new env.MockInput('input');
  env.body.appendChild(input);
  env.sandbox.document.activeElement = input;

  // 1. Rapid candidate updates in the same frame coalesce to 1 barEl.innerHTML write and 1 layout pass
  input.value = 'n'; input.selectionStart = input.selectionEnd = 1;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  input.value = 'na'; input.selectionStart = input.selectionEnd = 2;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  input.value = 'nam'; input.selectionStart = input.selectionEnd = 3;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  await new Promise((r) => setTimeout(r, 10));

  assert.equal(env.raf.pending, 1, 'rapid updates coalesce into one pending render rAF');
  assert.equal(env.metrics.barInnerHTMLWrites, 0, 'no barEl.innerHTML writes before rAF flush');
  assert.equal(env.metrics.barOffsetWidthReads, 0, 'no bar layout reads before rAF flush');

  // 2. Fast ArrowRight before rAF flushes updates st.sel via barOpen() without scheduling extra rAF
  const fastArrow = makeEvent('keydown', { key: 'ArrowRight', target: input });
  env.dispatchWin('keydown', fastArrow);
  assert.equal(fastArrow.defaultPrevented, true, 'ArrowRight intercepted while renderRaf is pending');
  assert.equal(env.raf.pending, 1, 'still only one pending render rAF');
  assert.equal(env.metrics.barInnerHTMLWrites, 0, 'no innerHTML write before flush');

  env.raf.flush();
  const barEl = env.captureBarEl();
  assert.ok(barEl, 'bar created on rAF flush');
  assert.equal(barEl.style.display, 'flex');
  assert.equal(env.metrics.barInnerHTMLWrites, 1, 'all updates in frame coalesced into 1 barEl.innerHTML write');
  assert.equal(env.metrics.barOffsetWidthReads, 1, 'bar offsetWidth read once on flush');
  assert.equal(env.metrics.barOffsetHeightReads, 1, 'bar offsetHeight read once on flush');

  const chips = barEl.querySelectorAll('.c');
  assert.equal(chips.length, 3, '2 Devanagari candidates + 1 English Esc chip');
  assert.equal(chips[0].classList.contains('s'), false);
  assert.equal(chips[1].classList.contains('s'), true, 'fast ArrowRight selection reflected on first flush');
  assert.equal(chips[2].classList.contains('s'), false);

  // 3. Arrow-key navigation toggles .s in place with ZERO DOM rebuilds and ZERO layout reads
  const writesBeforeArrow = env.metrics.barInnerHTMLWrites;
  const owBeforeArrow = env.metrics.barOffsetWidthReads;
  const ohBeforeArrow = env.metrics.barOffsetHeightReads;
  const rectsBeforeArrow = env.metrics.rectReads;
  const rafsBeforeArrow = env.raf.scheduled;
  const chipRefs = chips.slice();

  env.dispatchWin('keydown', makeEvent('keydown', { key: 'ArrowDown', target: input }));
  assert.equal(chips[1].classList.contains('s'), false);
  assert.equal(chips[2].classList.contains('s'), true, 'ArrowDown moved selection to English chip');

  env.dispatchWin('keydown', makeEvent('keydown', { key: 'ArrowRight', target: input }));
  assert.equal(chips[2].classList.contains('s'), false);
  assert.equal(chips[0].classList.contains('s'), true, 'ArrowRight wrapped selection to first candidate');

  env.dispatchWin('keydown', makeEvent('keydown', { key: 'ArrowUp', target: input }));
  assert.equal(chips[0].classList.contains('s'), false);
  assert.equal(chips[2].classList.contains('s'), true, 'ArrowUp wrapped selection back to English chip');

  env.dispatchWin('keydown', makeEvent('keydown', { key: 'ArrowLeft', target: input }));
  assert.equal(chips[2].classList.contains('s'), false);
  assert.equal(chips[1].classList.contains('s'), true, 'ArrowLeft moved selection to second candidate');

  assert.equal(env.metrics.barInnerHTMLWrites, writesBeforeArrow, 'arrow keys cause 0 barEl.innerHTML writes');
  assert.equal(env.metrics.barOffsetWidthReads, owBeforeArrow, 'arrow keys cause 0 bar offsetWidth reads');
  assert.equal(env.metrics.barOffsetHeightReads, ohBeforeArrow, 'arrow keys cause 0 bar offsetHeight reads');
  assert.equal(env.metrics.rectReads, rectsBeforeArrow, 'arrow keys cause 0 caret/bounding rect reads');
  assert.equal(env.raf.scheduled, rafsBeforeArrow, 'arrow keys schedule 0 rAFs');
  assert.deepEqual(barEl.querySelectorAll('.c'), chipRefs, 'existing .c chip elements are reused in place');

  // 4. hideBar() before rAF flushes cancels pending renderRaf so stale bar never paints
  env.dispatchWin('keydown', makeEvent('keydown', { key: 'Escape', target: input }));
  assert.equal(barEl.style.display, 'none');

  const writesBeforeCancel = env.metrics.barInnerHTMLWrites;
  input.value = 'nepal'; input.selectionStart = input.selectionEnd = 5;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(env.raf.pending, 1, 'renderRaf pending before Escape');

  env.dispatchWin('keydown', makeEvent('keydown', { key: 'Escape', target: input }));
  assert.equal(env.raf.pending, 0, 'Escape -> hideBar() canceled pending renderRaf');
  env.raf.flush();
  assert.equal(env.metrics.barInnerHTMLWrites, writesBeforeCancel, 'canceled renderRaf never painted');
  assert.equal(barEl.style.display, 'none', 'bar remains hidden');

  // 5. Fast digit shortcut ('1') before rAF flushes still commits via barOpen() and cancels renderRaf
  input.value = 'ghar'; input.selectionStart = input.selectionEnd = 4;
  env.dispatchWin('input', makeEvent('input', { target: input }));
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(env.raf.pending, 1);

  const pickEv = makeEvent('keydown', { key: '1', target: input });
  env.dispatchWin('keydown', pickEv);
  assert.equal(pickEv.defaultPrevented, true, 'digit 1 works while renderRaf is pending');
  assert.equal(input.value, 'नमस्ते', 'digit 1 committed candidate 0');
  assert.equal(env.raf.pending, 0, 'commit canceled pending renderRaf');

  env.sandbox.window.__tlmKeyboard.dispose();
});
