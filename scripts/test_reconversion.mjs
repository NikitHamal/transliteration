import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import * as guardMod from '../docs/js/guard.js';
import * as composeContextMod from '../docs/js/compose-context.js';
import * as toolsMod from '../docs/js/tools.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const contentJs = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');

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
  get firstChild() { return this.childNodes[0] || null; }
  get lastChild() { return this.childNodes[this.childNodes.length - 1] || null; }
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
    this.style = { cssText: '', display: 'none' };
    this.disabled = false;
    this.readOnly = false;
    this.isContentEditable = false;
    this.focused = false;
    this.clientWidth = 320;
    this.offsetWidth = 180;
    this.offsetHeight = 40;
    this.offsetLeft = 0;
    this.offsetTop = 0;
    this.scrollLeft = 0;
    this.scrollTop = 0;
    this._html = '';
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
  get innerHTML() { return this._html; }
  set innerHTML(v) { this._html = String(v); }
  get className() { return [...this._classes].join(' '); }
  set className(v) { this._classes.clear(); for (const c of String(v || '').trim().split(/\s+/)) if (c) this._classes.add(c); }
  get textContent() { return this.childNodes.map((c) => c.textContent).join(''); }
  set textContent(v) {
    for (const c of this.childNodes) { c.parentNode = null; c._setConnected(false); }
    this.childNodes.length = 0;
    if (v) this.appendChild(new MockText(v));
  }
  addEventListener(type, fn) { if (!this._listeners.has(type)) this._listeners.set(type, []); this._listeners.get(type).push(fn); }
  removeEventListener(type, fn) { const a = this._listeners.get(type); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } }
  dispatchEvent(ev) {
    if (!ev.target) ev.target = this;
    for (const fn of (this._listeners.get(ev.type) || []).slice()) fn(ev);
    return !ev.defaultPrevented;
  }
  focus() { this.focused = true; }
  getBoundingClientRect() { return { left: 12, top: 24, right: 332, bottom: 56, width: 320, height: 32 }; }
  matches(sel) {
    if (sel.startsWith('.')) return this.classList.contains(sel.slice(1));
    if (sel === '[contenteditable]:not([contenteditable="false"])') return this.isContentEditable;
    if (sel === '[data-language]') return this._attrs.has('data-language');
    if (sel === '[data-contents="true"]') return this._attrs.get('data-contents') === 'true';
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
    const barEl = new MockElement('div'); barEl.className = 'bar';
    const toastEl = new MockElement('div'); toastEl.className = 't';
    sr.appendChild(barEl);
    sr.appendChild(toastEl);
    sr.querySelector = (s) => (s === '.bar' ? barEl : s === '.t' ? toastEl : null);
    this._shadow = sr;
    this._barEl = barEl;
    return sr;
  }
}

class MockInput extends MockElement {
  constructor(tag = 'input', type = 'text') {
    super(tag);
    this.value = '';
    this.selectionStart = 0;
    this.selectionEnd = 0;
    this.type = type;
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

class MockRange {
  constructor() {
    this.startContainer = null; this.startOffset = 0;
    this.endContainer = null; this.endOffset = 0;
  }
  setStart(n, o) { this.startContainer = n; this.startOffset = o; }
  setEnd(n, o) { this.endContainer = n; this.endOffset = o; }
  collapse(toStart) {
    if (toStart) { this.endContainer = this.startContainer; this.endOffset = this.startOffset; }
    else { this.startContainer = this.endContainer; this.startOffset = this.endOffset; }
  }
  cloneRange() {
    const r = new MockRange();
    r.startContainer = this.startContainer; r.startOffset = this.startOffset;
    r.endContainer = this.endContainer; r.endOffset = this.endOffset;
    return r;
  }
  getClientRects() { return [{ left: 40, top: 60, right: 40, bottom: 80, width: 0, height: 20 }]; }
  getBoundingClientRect() { return { left: 40, top: 60, right: 40, bottom: 80, width: 0, height: 20 }; }
  toString() {
    if (this.startContainer === this.endContainer && this.startContainer && this.startContainer.nodeType === 3) {
      return this.startContainer.data.slice(this.startOffset, this.endOffset);
    }
    return '';
  }
}

function createReconvEnv({ storage = {}, candsMap = {}, ctxMap = {}, onMessage, execInsertCe = true } = {}) {
  const sentMessages = [];
  const storageWrites = [];
  const storageState = {
    enabled: true, lang: 'ne', danda: true, bar: true, vkb: false,
    digits: true, autojoin: true, learn: true, ctx: true,
    disabledHosts: [], pref: {}, enWords: {},
    ...storage,
  };
  let storageChangedCb = null;
  const winListeners = new Map();
  const docListeners = new Map();
  const docRoot = new MockElement('html'); docRoot.isConnected = true;
  const body = new MockElement('body'); docRoot.appendChild(body);
  let activeEl = null;

  const selState = {
    ranges: [],
    get rangeCount() { return this.ranges.length; },
    get isCollapsed() {
      if (!this.ranges.length) return true;
      const r = this.ranges[0];
      return r.startContainer === r.endContainer && r.startOffset === r.endOffset;
    },
    get anchorNode() { return this.ranges.length ? this.ranges[0].startContainer : null; },
    get anchorOffset() { return this.ranges.length ? this.ranges[0].startOffset : 0; },
    getRangeAt(i) { return this.ranges[i]; },
    removeAllRanges() { this.ranges.length = 0; },
    addRange(r) {
      this.ranges = [r];
      for (const fn of (docListeners.get('selectionchange') || []).slice()) fn({ type: 'selectionchange' });
    },
    setCaret(node, offset) {
      const r = new MockRange();
      r.setStart(node, offset); r.setEnd(node, offset);
      this.addRange(r);
    },
    setSelection(node, start, end) {
      const r = new MockRange();
      r.setStart(node, start); r.setEnd(node, end);
      this.addRange(r);
    },
  };

  const chrome = {
    runtime: {
      id: 'ext-id',
      lastError: null,
      sendMessage: (msg, cb) => {
        sentMessages.push(structuredClone(msg));
        if (onMessage) { onMessage(msg, cb); return; }
        if (msg.t === 'tlm:cands') {
          const list = candsMap[msg.word] || [msg.word];
          cb({ word: msg.word, cands: list.slice(0, msg.n || 5) });
        } else if (msg.t === 'tlm:ctxcands') {
          const list = ctxMap[msg.context + '|' + msg.word] || ctxMap[msg.word] || [];
          cb({ word: msg.word, context: msg.context, cands: list.slice(0, msg.n || 5) });
        } else {
          cb({ ok: true });
        }
      },
      onMessage: { addListener: () => {} },
    },
    storage: {
      local: {
        get: async () => structuredClone(storageState),
        set: async (patch) => {
          storageWrites.push(structuredClone(patch));
          Object.assign(storageState, structuredClone(patch));
        },
      },
      onChanged: { addListener: (fn) => { storageChangedCb = fn; } },
    },
  };

  class MockDataTransfer {
    constructor() { this._d = {}; }
    setData(k, v) { this._d[k] = v; }
    getData(k) { return this._d[k] || ''; }
  }
  class MockClipboardEvent {
    constructor(type, init = {}) {
      this.type = type;
      this.clipboardData = init.clipboardData;
      this.defaultPrevented = false;
    }
    preventDefault() { this.defaultPrevented = true; }
  }

  const sandbox = {
    console, setTimeout, clearTimeout, Promise, Set, Map, Array, Object, String, Number, Math, RegExp, parseFloat,
    innerWidth: 1280, innerHeight: 800,
    location: { hostname: 'example.com', pathname: '/', protocol: 'https:' },
    Element: MockElement, HTMLInputElement: MockInput, HTMLTextAreaElement: MockTextArea,
    InputEvent: class InputEvent { constructor(t, init = {}) { this.type = t; Object.assign(this, init); } },
    DataTransfer: MockDataTransfer,
    ClipboardEvent: MockClipboardEvent,
    chrome,
    __tlmGuard: guardMod,
    __tlmComposeContext: composeContextMod,
    __tlmTools: toolsMod,
    requestAnimationFrame: (fn) => setTimeout(fn, 0),
    cancelAnimationFrame: (id) => clearTimeout(id),
    getComputedStyle: () => ({ lineHeight: '20px', borderLeftWidth: '0px', borderRightWidth: '0px' }),
    getSelection: () => selState,
    addEventListener: (t, fn) => { if (!winListeners.has(t)) winListeners.set(t, []); winListeners.get(t).push(fn); },
    removeEventListener: (t, fn) => { const a = winListeners.get(t); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } },
    document: {
      documentElement: docRoot, body,
      get activeElement() { return activeEl; },
      hasFocus: () => true,
      addEventListener: (t, fn) => { if (!docListeners.has(t)) docListeners.set(t, []); docListeners.get(t).push(fn); },
      removeEventListener: (t, fn) => { const a = docListeners.get(t); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } },
      createRange: () => new MockRange(),
      execCommand: (cmd, _ui, text) => {
        if (cmd !== 'insertText') return false;
        if (activeEl && 'value' in activeEl) {
          activeEl.setRangeText(text, activeEl.selectionStart, activeEl.selectionEnd);
          return true;
        }
        if (execInsertCe && selState.rangeCount) {
          const r = selState.getRangeAt(0);
          if (r.startContainer === r.endContainer && r.startContainer && r.startContainer.nodeType === 3) {
            const node = r.startContainer;
            node.data = node.data.slice(0, r.startOffset) + text + node.data.slice(r.endOffset);
            selState.setCaret(node, r.startOffset + text.length);
            return true;
          }
        }
        return false;
      },
      createElement: (tag) => new MockElement(tag),
      createTextNode: (t) => new MockText(t),
    },
  };
  sandbox.window = sandbox; sandbox.top = sandbox; sandbox.globalThis = sandbox;
  vm.runInNewContext(contentJs, sandbox, { filename: 'extension/content.js' });

  const flush = async (ms = 0) => {
    for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
    if (ms > 0) await new Promise((r) => setTimeout(r, ms));
  };

  const fire = (type, target, extra = {}) => {
    let stopped = false;
    const pathArr = [];
    let cur = target;
    while (cur) { pathArr.push(cur); cur = cur.parentNode; }
    const ev = {
      type, target, isComposing: false, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
      defaultPrevented: false,
      preventDefault() { this.defaultPrevented = true; },
      stopImmediatePropagation() { stopped = true; },
      get stopped() { return stopped; },
      composedPath: () => pathArr,
      ...extra,
    };
    for (const fn of (winListeners.get(type) || []).slice()) {
      fn(ev);
      if (stopped) break;
    }
    return ev;
  };

  const getBarEl = () => {
    for (const c of docRoot.childNodes) {
      if (c._barEl) return c._barEl;
    }
    return null;
  };

  const clickBarChip = (dataset) => {
    const barEl = getBarEl();
    assert.ok(barEl, 'candidate bar should exist');
    const chip = new MockElement('div');
    chip.className = 'c';
    chip.dataset = { ...dataset };
    barEl.dispatchEvent({
      type: 'mousedown',
      target: chip,
      defaultPrevented: false,
      preventDefault() { this.defaultPrevented = true; },
    });
  };

  const parseBarChips = () => {
    const barEl = getBarEl();
    if (!barEl || barEl.style.display !== 'flex') return [];
    const out = [];
    const re = /<div class="([^"]*)"([^>]*)>([\s\S]*?)<\/div>/g;
    let m;
    while ((m = re.exec(barEl.innerHTML))) {
      const cls = m[1], attrs = m[2], inner = m[3];
      const di = attrs.match(/data-i="(\d+)"/);
      const dcue = attrs.match(/data-cue="1"/);
      const dact = attrs.match(/data-act="([^"]+)"/);
      const text = inner.replace(/<i>[\s\S]*?<\/i>/g, '').replace(/<[^>]+>/g, '').trim();
      out.push({
        cls,
        index: di ? Number(di[1]) : null,
        isCue: !!dcue,
        action: dact ? dact[1] : null,
        selected: cls.split(/\s+/).includes('s'),
        text,
        inner,
      });
    }
    return out;
  };

  return {
    docRoot, body, selState, sentMessages, storageState, storageWrites,
    setActive: (el) => { activeEl = el; },
    triggerStorageChange: () => storageChangedCb && storageChangedCb(),
    fire, flush, getBarEl, clickBarChip, parseBarChips,
    dispose: () => sandbox.__tlmKeyboard?.dispose(),
  };
}

test('docs/js/tools.js classic IIFE wrapper mirrors exports and extension entry points wire engine/tools.js before content.js', () => {
  const src = fs.readFileSync(path.join(ROOT, 'docs/js/tools.js'), 'utf8').replace(/^export\s+/gm, '');
  const classic = `(() => {\n${src.trimEnd()}\nglobalThis.__tlmTools = { WORD_RE, DEVA, romanizeWord, romanize };\n})();\n`;
  const sandbox = { RegExp, Set, Map, Array, Object, String, Math, Date };
  const ctx = vm.createContext(sandbox);
  vm.runInContext(classic, ctx, { filename: 'extension/engine/tools.js' });
  vm.runInContext(classic, ctx, { filename: 'extension/engine/tools.js' }); // idempotent reload

  assert.equal(sandbox.__tlmTools.romanizeWord('नमस्ते'), toolsMod.romanizeWord('नमस्ते'));
  assert.equal(sandbox.__tlmTools.romanizeWord('नेपाल'), toolsMod.romanizeWord('नेपाल'));
  assert.equal(sandbox.__tlmTools.romanizeWord('क्षत्रिय'), toolsMod.romanizeWord('क्षत्रिय'));

  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  const jsList = manifest.content_scripts[0].js;
  assert.ok(jsList.includes('engine/tools.js'), 'manifest must load engine/tools.js');
  assert.ok(jsList.indexOf('engine/tools.js') < jsList.indexOf('content.js'), 'engine/tools.js must load before content.js');

  const bg = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
  assert.match(bg, /'engine\/tools\.js'/);

  const popup = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
  assert.ok(popup.indexOf('<script src="engine/tools.js"></script>') > 0);
  assert.ok(popup.indexOf('<script src="engine/tools.js"></script>') < popup.indexOf('<script src="content.js"></script>'));

  const buildPkg = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');
  assert.match(buildPkg, /engine\/tools\.js/);

  const yml = fs.readFileSync(path.join(ROOT, '.github/workflows/extension.yml'), 'utf8');
  assert.match(yml, /'docs\/js\/tools\.js'/);
});

test('type 3+ Nepali words, navigate back to first word, trigger reconversion (7 alternatives + Edit in Roman), replace in place & learn pick', async () => {
  const env = createReconvEnv({
    candsMap: {
      mero: ['मेरो', 'मेरौ', 'मेरोै', 'मरो', 'मेरु', 'मेरा', 'मेरी', 'मेर्'],
      ghar: ['घर', 'घार', 'घर्'],
      nepal: ['नेपाल', 'नेपल'],
    },
  });
  await env.flush();

  const input = new MockInput('input');
  env.body.appendChild(input);
  env.setActive(input);

  const typeAndCommit = async (roman, delim = ' ') => {
    input.value += roman;
    input.setSelectionRange(input.value.length, input.value.length);
    env.fire('input', input);
    await env.flush();
    env.fire('keydown', input, { key: delim });
    // Simulate browser inserting delimiter after sync commit
    input.setRangeText(delim, input.selectionStart, input.selectionEnd);
  };

  await typeAndCommit('mero', ' ');
  await typeAndCommit('ghar', ' ');
  await typeAndCommit('nepal', ' ');
  assert.equal(input.value, 'मेरो घर नेपाल ');

  // Move caret back inside the first word ("मेरो") via ArrowLeft navigation
  input.setSelectionRange(2, 2);
  env.fire('keydown', input, { key: 'ArrowLeft' });
  env.fire('keyup', input, { key: 'ArrowLeft' });
  await env.flush();

  // Inline cue should appear without trapping arrow keys
  const cueChips = env.parseBarChips();
  assert.equal(cueChips.length, 1);
  assert.equal(cueChips[0].isCue, true);

  // Trigger reconversion with Alt+ArrowDown
  const scEv = env.fire('keydown', input, { key: 'ArrowDown', altKey: true });
  assert.equal(scEv.defaultPrevented, true);
  assert.equal(scEv.stopped, true);
  await env.flush();

  // Verify n: 7 was requested from tlm:cands
  const reconvReq = env.sentMessages.find((m) => m.t === 'tlm:cands' && m.word === 'mero' && m.n === 7);
  assert.ok(reconvReq, 'should request up to 7 candidates for reconversion');

  // Popover should display 7 Devanagari alternatives + Edit in Roman chip
  const chips = env.parseBarChips();
  assert.equal(chips.length, 8, 'should render 7 alternatives plus Edit in Roman');
  const devChips = chips.slice(0, 7);
  assert.deepEqual(devChips.map((c) => c.text), ['मेरो', 'मेरौ', 'मेरोै', 'मरो', 'मेरु', 'मेरा', 'मेरी']);
  const romanChip = chips[7];
  assert.equal(romanChip.action, 'roman');
  assert.equal(romanChip.text, 'mero');

  // Press '6' to pick 'मेरा'
  const pickEv = env.fire('keydown', input, { key: '6' });
  assert.equal(pickEv.defaultPrevented, true);
  assert.equal(input.value, 'मेरा घर नेपाल ', 'must replace only the first word and preserve surrounding text');
  assert.equal(input.selectionStart, 'मेरा'.length, 'caret should sit at end of replaced word');
  assert.equal(env.getBarEl().style.display, 'none', 'popover should close after picking');

  // Wait for debounced pref persistence (400ms) and verify learned preference recorded
  await env.flush(450);
  assert.equal(env.storageState.pref['ne|mero'], 'मेरा', 'learned preference must be updated for reconversion pick');

  env.dispose();
});

test('Edit in Roman restores exact typed Roman for session commits, pref Roman, and phonetic fallback for pasted words', async () => {
  const env = createReconvEnv({
    storage: { pref: { 'ne|xaina': 'छैन' } },
    candsMap: {
      ramro: ['राम्रो', 'राम्रा', 'राम्री'],
      xaina: ['छैन', 'छैनन्'],
      namaste: ['नमस्ते', 'नमस्कार'],
    },
  });
  await env.flush();

  const ta = new MockTextArea();
  env.body.appendChild(ta);
  env.setActive(ta);

  // 1) Session commit with non-phonetic Roman ("ramro" -> "राम्रो", whereas romanizeWord("राम्रो") is "ramro" — let's use "xaina"-style custom typing "kxa" -> "केछ")
  env.sentMessages.length = 0;
  // Commit "ramro" -> "राम्रो"
  ta.value = 'ramro';
  ta.setSelectionRange(5, 5);
  env.fire('input', ta);
  await env.flush();
  env.fire('keydown', ta, { key: ' ' });
  ta.setRangeText(' ', ta.selectionStart, ta.selectionEnd);
  assert.equal(ta.value, 'राम्रो ');

  // Also add a word from S.pref ("छैन") and a pasted word ("नमस्ते")
  ta.value = 'राम्रो छैन नमस्ते।';

  // Case A: Reconvert pasted word "नमस्ते" (not in session buffer, not in S.pref -> romanizeWord fallback = "namaste")
  const pastePos = ta.value.indexOf('नमस्ते') + 3;
  ta.setSelectionRange(pastePos, pastePos);
  env.fire('keydown', ta, { key: 'R', altKey: true, shiftKey: true, code: 'KeyR' });
  await env.flush();
  let chips = env.parseBarChips();
  assert.equal(chips[chips.length - 1].text, 'namaste', 'pasted word should fall back to romanizeWord');
  // Press '0' for Edit in Roman
  env.fire('keydown', ta, { key: '0' });
  await env.flush();
  assert.equal(ta.value, 'राम्रो छैन namaste।', 'Edit in Roman must replace only target word and keep danda');

  // Case B: Reconvert word from learned S.pref ("छैन" -> "xaina")
  const prefPos = ta.value.indexOf('छैन') + 1;
  ta.setSelectionRange(prefPos, prefPos);
  env.fire('keydown', ta, { key: 'ArrowDown', altKey: true });
  await env.flush();
  chips = env.parseBarChips();
  assert.equal(chips[chips.length - 1].text, 'xaina', 'should resolve Roman from learned S.pref');
  env.clickBarChip({ i: String(chips.length - 1), act: 'roman' });
  await env.flush();
  assert.equal(ta.value, 'राम्रो xaina namaste।');

  // Case C: Reconvert session-committed word ("राम्रो" -> "ramro") via inline cue click
  ta.setSelectionRange(2, 2);
  env.fire('click', ta);
  await env.flush();
  assert.equal(env.parseBarChips()[0].isCue, true);
  env.clickBarChip({ cue: '1' });
  await env.flush();
  chips = env.parseBarChips();
  assert.equal(chips[chips.length - 1].text, 'ramro');
  env.fire('keydown', ta, { key: '0' });
  await env.flush();
  assert.equal(ta.value, 'ramro xaina namaste।');

  env.dispose();
});

test('ring buffer caps at 200 entries in tab memory only and never persists commit history to chrome.storage.local', async () => {
  const candsMap = {};
  for (let i = 0; i < 205; i++) {
    // Distinct Devanagari words mapped from custom non-phonetic Roman strings `w${i}`
    const dev = 'क' + String.fromCharCode(0x0915 + (i % 30)) + String.fromCharCode(0x0915 + Math.floor(i / 30));
    candsMap['w' + i] = [dev];
  }
  const env = createReconvEnv({ candsMap });
  await env.flush();

  const input = new MockInput('input');
  env.body.appendChild(input);
  env.setActive(input);

  // Commit 205 distinct words with custom Roman keys w0..w204
  for (let i = 0; i < 205; i++) {
    const rom = 'w' + i;
    input.value = rom;
    input.setSelectionRange(rom.length, rom.length);
    env.fire('input', input);
    await env.flush();
    env.fire('keydown', input, { key: ' ' });
  }

  // Entry 0 (w0 -> candsMap.w0[0]) should have been evicted (> 200), falling back to romanizeWord
  const evictedDev = candsMap.w0[0];
  input.value = evictedDev;
  input.setSelectionRange(1, 1);
  env.fire('keydown', input, { key: 'ArrowDown', altKey: true });
  await env.flush();
  let chips = env.parseBarChips();
  assert.equal(chips[chips.length - 1].text, toolsMod.romanizeWord(evictedDev), 'oldest entry past 200 must be evicted');
  env.fire('keydown', input, { key: 'Escape' });

  // Entry 204 (w204 -> candsMap.w204[0]) should still be in ring buffer
  const newestDev = candsMap.w204[0];
  input.value = newestDev;
  input.setSelectionRange(1, 1);
  env.fire('keydown', input, { key: 'ArrowDown', altKey: true });
  await env.flush();
  chips = env.parseBarChips();
  assert.equal(chips[chips.length - 1].text, 'w204', 'recent entry within 200 must be retained in ring buffer');

  // Verify chrome.storage.local never received commitHistory or typed document text
  await env.flush(450);
  for (const write of env.storageWrites) {
    assert.equal('commitHistory' in write, false, 'commitHistory must never be persisted to storage');
    assert.equal('history' in write, false, 'history must never be persisted to storage');
  }

  env.dispose();
});

test('immediate Backspace after a fresh commit still reverts via st.last without opening reconversion menu', async () => {
  const env = createReconvEnv({
    candsMap: { namaste: ['नमस्ते', 'नमस्कार'] },
  });
  await env.flush();

  const input = new MockInput('input');
  env.body.appendChild(input);
  env.setActive(input);

  input.value = 'namaste';
  input.setSelectionRange(7, 7);
  env.fire('input', input);
  await env.flush();
  env.fire('keydown', input, { key: ' ' });
  input.setRangeText(' ', input.selectionStart, input.selectionEnd);
  assert.equal(input.value, 'नमस्ते ');

  // Immediate Backspace reverts via st.last
  const bsEv = env.fire('keydown', input, { key: 'Backspace' });
  assert.equal(bsEv.defaultPrevented, true);
  assert.equal(input.value, 'namaste');

  env.dispose();
});

test('reconversion works in contenteditable editors including context ranking and Draft.js paste fallback', async () => {
  // 1) Standard contenteditable with execCommand('insertText')
  const env = createReconvEnv({
    candsMap: { khana: ['खाना', 'खान', 'खना'] },
    ctxMap: { 'म|khana': ['खान', 'खाना', 'खना'] },
  });
  await env.flush();

  const ce = new MockElement('div');
  ce.isContentEditable = true;
  const textNode = new MockText('म खाना जान्छु');
  ce.appendChild(textNode);
  env.body.appendChild(ce);
  env.setActive(ce);

  // Place caret inside 'खाना' (offset 4)
  env.selState.setCaret(textNode, 4);
  env.fire('keydown', ce, { key: 'ArrowDown', altKey: true });
  await env.flush(30);

  // Verify context candidates were requested with preceding word 'म' and n: 7
  const ctxReq = env.sentMessages.find((m) => m.t === 'tlm:ctxcands' && m.context === 'म' && m.n === 7);
  assert.ok(ctxReq, 'should request context-ranked candidates with preceding Devanagari words');

  const chips = env.parseBarChips();
  assert.equal(chips[0].text, 'खाना');
  assert.equal(chips[1].text, 'खान');

  // Pick 'खान' with '2'
  env.fire('keydown', ce, { key: '2' });
  await env.flush(60);
  assert.equal(textNode.data, 'म खान जान्छु', 'contenteditable word replaced cleanly preserving surrounding text');
  env.dispose();

  // 2) Draft.js editor paste fallback when execCommand is unavailable / Draft.js detected
  const draftEnv = createReconvEnv({
    candsMap: { ghar: ['घर', 'घार'] },
    execInsertCe: false,
  });
  await draftEnv.flush();

  const draftRoot = new MockElement('div');
  draftRoot.className = 'DraftEditor-root';
  const draftCe = new MockElement('div');
  draftCe.isContentEditable = true;
  const draftText = new MockText('मेरो घर राम्रो');
  draftCe.appendChild(draftText);
  draftRoot.appendChild(draftCe);
  draftEnv.body.appendChild(draftRoot);
  draftEnv.setActive(draftCe);

  let pastedText = null;
  draftCe.addEventListener('paste', (e) => {
    pastedText = e.clipboardData.getData('text/plain');
    e.preventDefault();
    const r = draftEnv.selState.getRangeAt(0);
    draftText.data = draftText.data.slice(0, r.startOffset) + pastedText + draftText.data.slice(r.endOffset);
    draftEnv.selState.setCaret(draftText, r.startOffset + pastedText.length);
  });

  draftEnv.selState.setCaret(draftText, 6);
  draftEnv.fire('keydown', draftCe, { key: 'ArrowDown', altKey: true });
  await draftEnv.flush(30);
  draftEnv.fire('keydown', draftCe, { key: '2' });
  await draftEnv.flush(60);

  assert.equal(pastedText, 'घार', 'Draft.js editor should receive synthetic paste with replacement');
  assert.equal(draftText.data, 'मेरो घार राम्रो');
  draftEnv.dispose();
});

test('Escape dismisses reconversion popover and swallows key without modifying text or learning English', async () => {
  const env = createReconvEnv({
    candsMap: { namaste: ['नमस्ते', 'नमस्कार'] },
  });
  await env.flush();

  const input = new MockInput('input');
  env.body.appendChild(input);
  env.setActive(input);
  input.value = 'नमस्ते साथी';
  input.setSelectionRange(3, 3);

  env.fire('keydown', input, { key: 'ArrowDown', altKey: true });
  await env.flush();
  assert.equal(env.getBarEl().style.display, 'flex');

  const escDown = env.fire('keydown', input, { key: 'Escape' });
  assert.equal(escDown.defaultPrevented, true, 'Escape keydown must be prevented');
  assert.equal(escDown.stopped, true, 'Escape keydown must stopImmediatePropagation');
  assert.equal(env.getBarEl().style.display, 'none', 'popover must close on Escape');
  assert.equal(input.value, 'नमस्ते साथी', 'word must not be modified on Escape');

  const escUp = env.fire('keyup', input, { key: 'Escape' });
  assert.equal(escUp.defaultPrevented, true, 'Escape keyup must also be swallowed');
  assert.equal(escUp.stopped, true);
  assert.deepEqual(env.storageState.enWords, {}, 'Escape in reconversion must not learn English');

  env.dispose();
});

test('guardrails: disabled on SKIP_TYPES, CODE_ED, non-collapsed text selections, and link clicks', async () => {
  const env = createReconvEnv({
    candsMap: { namaste: ['नमस्ते', 'नमस्कार'] },
  });
  await env.flush();

  // 1) Password / email / url / number inputs
  for (const type of ['password', 'email', 'url', 'number']) {
    const inp = new MockInput('input', type);
    inp.value = 'नमस्ते';
    inp.setSelectionRange(3, 3);
    env.body.appendChild(inp);
    env.setActive(inp);
    const ev = env.fire('keydown', inp, { key: 'ArrowDown', altKey: true });
    assert.equal(ev.defaultPrevented, false, `reconversion must stay disabled on input[type=${type}]`);
    env.fire('click', inp);
    assert.equal(env.parseBarChips().length, 0);
  }

  // 2) Code editor (.monaco-editor)
  const monaco = new MockElement('div');
  monaco.className = 'monaco-editor';
  const codeCe = new MockElement('div');
  codeCe.isContentEditable = true;
  const codeText = new MockText('नमस्ते');
  codeCe.appendChild(codeText);
  monaco.appendChild(codeCe);
  env.body.appendChild(monaco);
  env.setActive(codeCe);
  env.selState.setCaret(codeText, 3);
  const codeEv = env.fire('keydown', codeCe, { key: 'ArrowDown', altKey: true });
  assert.equal(codeEv.defaultPrevented, false, 'reconversion must stay disabled inside CODE_ED');

  // 3) Non-collapsed text selection in normal input must NOT open cue or popover
  const textInput = new MockInput('input', 'text');
  textInput.value = 'नमस्ते साथी';
  textInput.setSelectionRange(0, 6); // selected text
  env.body.appendChild(textInput);
  env.setActive(textInput);
  env.fire('click', textInput);
  await env.flush();
  assert.equal(env.parseBarChips().length, 0, 'ambient click with text selection must not open popover');

  // 4) Link click inside contenteditable must NOT open cue or popover
  const richCe = new MockElement('div');
  richCe.isContentEditable = true;
  const link = new MockElement('a');
  const linkText = new MockText('नमस्ते');
  link.appendChild(linkText);
  richCe.appendChild(link);
  env.body.appendChild(richCe);
  env.setActive(richCe);
  env.selState.setCaret(linkText, 3);
  env.fire('click', link);
  await env.flush();
  assert.equal(env.parseBarChips().length, 0, 'clicking a link must not open popover');

  env.dispose();
});
