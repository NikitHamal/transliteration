import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { JOIN_DEFAULT as TLM_JOIN_DEFAULT } from '../docs/tlm.js';
import {
  DEVA_RE,
  JOIN_DEFAULT,
  JOIN_SET,
  contextWordsBefore,
  analyzedCandidates,
  mergeContextCandidates,
  shouldAutoJoin,
} from '../docs/js/compose-context.js';
import * as guardMod from '../docs/js/guard.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function deferred() {
  let resolve, reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test('JOIN_DEFAULT in compose-context.js matches docs/tlm.js exactly', () => {
  assert.deepEqual(JOIN_DEFAULT, TLM_JOIN_DEFAULT);
  assert.equal(JOIN_SET.size, JOIN_DEFAULT.length);
  for (const p of ['को', 'मा', 'लाई', 'ले', 'बाट', 'सँग', 'हरू', 'मै']) {
    assert.equal(JOIN_SET.has(p), true, `expected ${p} in JOIN_SET`);
  }
});

test('contextWordsBefore extracts up to 6 preceding Devanagari words within current sentence', () => {
  assert.deepEqual(contextWordsBefore(''), []);
  assert.deepEqual(contextWordsBefore(null), []);
  assert.deepEqual(contextWordsBefore('म'), []);
  assert.deepEqual(contextWordsBefore('म '), ['म']);
  assert.deepEqual(contextWordsBefore('म घर '), ['म', 'घर']);
  assert.deepEqual(contextWordsBefore('म\u00a0घर\u00a0'), ['म', 'घर']);
  assert.deepEqual(contextWordsBefore('hello world '), []);
  assert.deepEqual(contextWordsBefore('म today घर '), ['म', 'घर']);

  // Sentence boundaries: ।, ?, !, \n
  assert.deepEqual(contextWordsBefore('नमस्ते। म घर '), ['म', 'घर']);
  assert.deepEqual(contextWordsBefore('के छ? म '), ['म']);
  assert.deepEqual(contextWordsBefore('वाह! आज '), ['आज']);
  assert.deepEqual(contextWordsBefore('पहिलो वाक्य\nदोस्रो '), ['दोस्रो']);
  assert.deepEqual(contextWordsBefore('नमस्ते। '), []);
  assert.deepEqual(contextWordsBefore('म\n'), []);

  // Cap at 6 preceding Devanagari words
  assert.deepEqual(
    contextWordsBefore('एक दुई तीन चार पाँच छ सात आठ '),
    ['तीन', 'चार', 'पाँच', 'छ', 'सात', 'आठ'],
  );
  assert.deepEqual(contextWordsBefore('एक दुई तीन ', 2), ['दुई', 'तीन']);
});

test('analyzedCandidates validates trailing word segment and rejects merged vibhakti tokens', () => {
  assert.equal(analyzedCandidates(null, 'ma'), null);
  assert.equal(analyzedCandidates([], 'ma'), null);
  assert.equal(analyzedCandidates([{ word: true, src: 'घर ma', out: 'घरमा', alts: ['घरमा'] }], 'ma'), null);
  assert.equal(analyzedCandidates([{ word: false, src: 'ma', out: 'मा', alts: ['मा'] }], 'ma'), null);
  assert.equal(analyzedCandidates([{ word: true, src: 'ma', out: 'मा', alts: [] }], 'ma'), null);

  assert.deepEqual(
    analyzedCandidates(
      [
        { word: true, src: 'म', out: 'म', alts: ['म'] },
        { word: false, src: ' ', out: ' ' },
        { word: true, src: 'khana', out: 'खान', alts: ['खान', 'खाना', 'खना'] },
      ],
      'khana',
    ),
    ['खान', 'खान', 'खाना', 'खना'],
  );
});

test('mergeContextCandidates deduplicates, preserves context order, appends plain fallbacks, and caps at max', () => {
  assert.equal(mergeContextCandidates(null, ['खाना']), null);
  assert.equal(mergeContextCandidates([], ['खाना']), null);
  assert.deepEqual(
    mergeContextCandidates(['खान', 'खाना'], ['खाना', 'खना', 'खान', 'खान्', 'खन'], 5),
    ['खान', 'खाना', 'खना', 'खान्', 'खन'],
  );
  assert.deepEqual(
    mergeContextCandidates(['क', 'ख', 'ग', 'घ', 'ङ', 'च'], ['छ'], 5),
    ['क', 'ख', 'ग', 'घ', 'ङ'],
  );
});

test('shouldAutoJoin detects Nepali JOIN_DEFAULT postpositions after Devanagari + single space/NBSP', () => {
  assert.equal(shouldAutoJoin('घर ', 'मा', 'ne'), true);
  assert.equal(shouldAutoJoin('घर\u00a0', 'मा', 'ne'), true);
  assert.equal(shouldAutoJoin('म घर ', 'को', 'ne'), true);
  assert.equal(shouldAutoJoin('किताब ', 'लाई', 'ne'), true);

  // Guardrails: Hinglish, non-JOIN words, double space, non-Devanagari preceding char, no space
  assert.equal(shouldAutoJoin('घर ', 'मा', 'hi'), false);
  assert.equal(shouldAutoJoin('घर ', 'जान्छु', 'ne'), false);
  assert.equal(shouldAutoJoin('घर  ', 'मा', 'ne'), false);
  assert.equal(shouldAutoJoin('ghar ', 'मा', 'ne'), false);
  assert.equal(shouldAutoJoin('घर', 'मा', 'ne'), false);
  assert.equal(shouldAutoJoin(' ', 'मा', 'ne'), false);
  assert.equal(shouldAutoJoin('', 'मा', 'ne'), false);
  assert.equal(shouldAutoJoin('घर। ', 'मा', 'ne'), true); // '।' is in U+0964 (Devanagari block), matching write.js DEVA
});

test('classic IIFE wrapper mirrors docs/js/compose-context.js and supports idempotent re-injection', () => {
  const src = fs.readFileSync(path.join(ROOT, 'docs/js/compose-context.js'), 'utf8').replace(/^export\s+/gm, '');
  const classic = `(() => {\n${src.trimEnd()}\nglobalThis.__tlmComposeContext = { DEVA_RE, JOIN_DEFAULT, JOIN_SET, contextWordsBefore, analyzedCandidates, mergeContextCandidates, shouldAutoJoin };\n})();\n`;

  const sandbox = { RegExp, Set, Array };
  const ctx = vm.createContext(sandbox);
  vm.runInContext(classic, ctx, { filename: 'extension/engine/compose-context.js' });
  // Second injection (extension reload) must not throw
  vm.runInContext(classic, ctx, { filename: 'extension/engine/compose-context.js' });

  const c = sandbox.__tlmComposeContext;
  assert.ok(c, 'globalThis.__tlmComposeContext should be defined');
  assert.equal(c.DEVA_RE.source, DEVA_RE.source);
  assert.deepEqual([...c.JOIN_DEFAULT], JOIN_DEFAULT);
  assert.deepEqual([...c.contextWordsBefore('नमस्ते। म घर ')], ['म', 'घर']);
  assert.deepEqual([...c.mergeContextCandidates(['खान'], ['खाना', 'खान'], 5)], ['खान', 'खाना']);
  assert.equal(c.shouldAutoJoin('घर ', 'मा', 'ne'), true);
  assert.equal(c.shouldAutoJoin('घर ', 'मा', 'hi'), false);
});

test('extension and web entry points wire compose-context.js before content.js', () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  const jsList = manifest.content_scripts[0].js;
  const mCtxIdx = jsList.indexOf('engine/compose-context.js');
  const mContentIdx = jsList.indexOf('content.js');
  assert.ok(mCtxIdx >= 0, 'manifest must load engine/compose-context.js');
  assert.ok(mContentIdx > mCtxIdx, 'manifest must load engine/compose-context.js before content.js');

  const bg = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
  assert.match(bg, /'engine\/compose-context\.js'/);

  const popup = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
  const pCtxIdx = popup.indexOf('<script src="engine/compose-context.js"></script>');
  const pContentIdx = popup.indexOf('<script src="content.js"></script>');
  assert.ok(pCtxIdx >= 0, 'popup.html must load engine/compose-context.js');
  assert.ok(pContentIdx > pCtxIdx, 'popup.html must load engine/compose-context.js before content.js');

  const sw = fs.readFileSync(path.join(ROOT, 'docs/sw.js'), 'utf8');
  assert.match(sw, /'js\/compose-context\.js'/);

  const yml = fs.readFileSync(path.join(ROOT, '.github/workflows/extension.yml'), 'utf8');
  assert.match(yml, /'docs\/js\/compose-context\.js'/);

  const buildPkg = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');
  assert.match(buildPkg, /engine\/compose-context\.js/);

  const writeSrc = fs.readFileSync(path.join(ROOT, 'docs/js/write.js'), 'utf8');
  assert.match(writeSrc, /from '\.\/compose-context\.js'/);
});

function createContentHarness({ lang = 'ne', enWords = {}, onMessage } = {}) {
  const listeners = new Map();
  const storage = { enabled: true, lang, danda: true, bar: true, vkb: false, disabledHosts: [], pref: {}, enWords };
  const sentMessages = [];

  class FakeElement {
    constructor(tag = 'DIV') {
      this.tagName = tag;
      this.style = { cssText: '', display: 'none', setProperty() {} };
      this.classList = {
        _set: new Set(),
        add(c) { this._set.add(c); },
        remove(c) { this._set.delete(c); },
        toggle(c, f) { if (f) this._set.add(c); else this._set.delete(c); },
        contains(c) { return this._set.has(c); },
      };
      this.dataset = {};
      this.children = [];
      this.isConnected = true;
      this.offsetWidth = 120;
      this.offsetHeight = 40;
      this.clientWidth = 200;
      this.scrollLeft = 0;
      this.scrollTop = 0;
      this.offsetLeft = 0;
      this.offsetTop = 0;
      this._html = '';
    }
    set innerHTML(v) { this._html = String(v); }
    get innerHTML() { return this._html; }
    appendChild(c) { this.children.push(c); return c; }
    remove() { this.isConnected = false; }
    addEventListener() {}
    removeEventListener() {}
    closest() { return null; }
    contains(n) { return n === this || this._textNode === n; }
    focus() {}
    dispatchEvent() { return true; }
    getBoundingClientRect() { return { left: 10, top: 20, right: 210, bottom: 50, width: 200, height: 30 }; }
    attachShadow() {
      const bar = new FakeElement('DIV');
      const toastEl = new FakeElement('DIV');
      return {
        _html: '',
        set innerHTML(v) { this._html = v; },
        querySelector(sel) {
          if (sel === '.bar') return bar;
          if (sel === '.t') return toastEl;
          return new FakeElement('DIV');
        },
        querySelectorAll() { return []; },
      };
    }
  }

  class FakeInputElement extends FakeElement {
    constructor(value = '') {
      super('INPUT');
      this.type = 'text';
      this.value = value;
      this.selectionStart = value.length;
      this.selectionEnd = value.length;
      this.readOnly = false;
      this.disabled = false;
    }
    setSelectionRange(a, b) {
      this.selectionStart = a;
      this.selectionEnd = b;
    }
    setRangeText(text, a, b) {
      this.value = this.value.slice(0, a) + text + this.value.slice(b);
      this.selectionStart = this.selectionEnd = a + text.length;
    }
  }

  class FakeTextAreaElement extends FakeInputElement {
    constructor(value = '') {
      super(value);
      this.tagName = 'TEXTAREA';
    }
  }

  class FakeContentEditable extends FakeElement {
    constructor(initialText = '') {
      super('DIV');
      this.isContentEditable = true;
      this._textNode = { nodeType: 3, data: initialText, parentElement: this };
      this._caretOffset = initialText.length;
      this._rangeStart = initialText.length;
      this._rangeEnd = initialText.length;
    }
    closest(sel) {
      if (sel.includes('contenteditable')) return this;
      return null;
    }
  }

  let activeCe = null;
  const fakeSelection = {
    rangeCount: 1,
    get isCollapsed() { return !activeCe || activeCe._rangeStart === activeCe._rangeEnd; },
    get anchorNode() { return activeCe ? activeCe._textNode : null; },
    get anchorOffset() { return activeCe ? activeCe._caretOffset : 0; },
    getRangeAt() {
      return {
        cloneRange() { return this; },
        collapse() {},
        getClientRects() { return [{ left: 10, top: 20, right: 10, bottom: 40, width: 0, height: 20 }]; },
        getBoundingClientRect() { return { left: 10, top: 20, right: 10, bottom: 40, width: 0, height: 20 }; },
      };
    },
    removeAllRanges() {},
    addRange(r) {
      if (activeCe) {
        activeCe._rangeStart = r.startOffset;
        activeCe._rangeEnd = r.endOffset;
        activeCe._caretOffset = r.endOffset;
      }
    },
  };

  let barElRef = null;
  const docEl = new FakeElement('HTML');
  const bodyEl = new FakeElement('BODY');

  const document = {
    documentElement: docEl,
    body: bodyEl,
    activeElement: null,
    hasFocus: () => true,
    addEventListener(type, fn) {
      if (type === 'selectionchange') setTimeout(fn, 0);
    },
    removeEventListener() {},
    createElement(tag) {
      const el = new FakeElement(tag.toUpperCase());
      const origShadow = el.attachShadow.bind(el);
      el.attachShadow = (...args) => {
        const sr = origShadow(...args);
        const origQs = sr.querySelector.bind(sr);
        sr.querySelector = (sel) => {
          const found = origQs(sel);
          if (sel === '.bar') barElRef = found;
          return found;
        };
        return sr;
      };
      return el;
    },
    createTextNode(t) { return { nodeType: 3, data: t }; },
    createRange() {
      return {
        startContainer: null,
        startOffset: 0,
        endContainer: null,
        endOffset: 0,
        setStart(n, o) {
          if (o < 0 || o > n.data.length) throw new RangeError(`IndexSizeError: offset ${o} out of bounds`);
          this.startContainer = n;
          this.startOffset = o;
        },
        setEnd(n, o) {
          if (o < 0 || o > n.data.length) throw new RangeError(`IndexSizeError: offset ${o} out of bounds`);
          this.endContainer = n;
          this.endOffset = o;
        },
      };
    },
    execCommand(cmd, _ui, text) {
      if (cmd !== 'insertText') return false;
      const el = document.activeElement;
      if (el instanceof FakeInputElement) {
        el.setRangeText(text, el.selectionStart, el.selectionEnd);
        return true;
      }
      if (el instanceof FakeContentEditable) {
        const d = el._textNode.data;
        el._textNode.data = d.slice(0, el._rangeStart) + text + d.slice(el._rangeEnd);
        el._caretOffset = el._rangeStart + text.length;
        el._rangeStart = el._rangeEnd = el._caretOffset;
        return true;
      }
      return false;
    },
  };

  const sandbox = {
    document,
    location: { hostname: 'example.com', pathname: '/', protocol: 'https:' },
    innerWidth: 1024,
    innerHeight: 768,
    getComputedStyle: () => ({ borderLeftWidth: '0', borderRightWidth: '0', lineHeight: '20' }),
    getSelection: () => fakeSelection,
    chrome: {
      runtime: {
        id: 'test-ext',
        lastError: null,
        onMessage: { addListener: () => {} },
        sendMessage: (msg, cb) => {
          sentMessages.push(msg);
          Promise.resolve(onMessage ? onMessage(msg) : {}).then((res) => cb && cb(res));
        },
      },
      storage: {
        local: {
          get: async () => ({ ...storage }),
          set: async (p) => Object.assign(storage, p),
        },
        onChanged: { addListener: () => {} },
      },
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    removeEventListener(type, fn) {
      const arr = listeners.get(type);
      if (!arr) return;
      const idx = arr.indexOf(fn);
      if (idx >= 0) arr.splice(idx, 1);
    },
    setTimeout,
    clearTimeout,
    requestAnimationFrame: (fn) => { fn(); return 1; },
    cancelAnimationFrame: () => {},
    Element: FakeElement,
    HTMLInputElement: FakeInputElement,
    HTMLTextAreaElement: FakeTextAreaElement,
    InputEvent: class InputEvent { constructor(t, o) { this.type = t; Object.assign(this, o); } },
    KeyboardEvent: class KeyboardEvent { constructor(t, o) { this.type = t; Object.assign(this, o); } },
    Map,
    Set,
    RegExp,
    Promise,
    Array,
    Math,
    console,
    __tlmGuard: { ...guardMod },
    __tlmComposeContext: { DEVA_RE, JOIN_DEFAULT, JOIN_SET, contextWordsBefore, analyzedCandidates, mergeContextCandidates, shouldAutoJoin },
  };
  sandbox.window = sandbox;
  sandbox.top = sandbox;
  sandbox.globalThis = sandbox;

  const contentSrc = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
  vm.runInNewContext(contentSrc, sandbox, { filename: 'extension/content.js' });

  const emit = (type, ev) => {
    for (const fn of (listeners.get(type) || []).slice()) fn(ev);
  };

  return {
    sandbox,
    sentMessages,
    FakeInputElement,
    FakeContentEditable,
    getBarHtml: () => (barElRef ? barElRef.innerHTML : ''),
    setActive(el) {
      document.activeElement = el;
      activeCe = el instanceof FakeContentEditable ? el : null;
    },
    fireInput(el) {
      emit('input', { target: el, isComposing: false, composedPath: () => [el] });
    },
    fireKeydown(el, key) {
      let prevented = false;
      emit('keydown', {
        target: el,
        key,
        isComposing: false,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        shiftKey: false,
        composedPath: () => [el],
        preventDefault() { prevented = true; },
        stopImmediatePropagation() {},
      });
      return prevented;
    },
    dispose() {
      sandbox.__tlmKeyboard?.dispose();
    },
  };
}

test('extension/content.js runs two-stage context ranking, preserves user selection, discards stale responses, and separates caches', async () => {
  const ctxGate = deferred();
  const h = createContentHarness({
    lang: 'ne',
    onMessage: (msg) => {
      if (msg.t === 'tlm:cands' && msg.word === 'khana') return { word: 'khana', cands: ['खाना', 'खान', 'खना'] };
      if (msg.t === 'tlm:ctxcands' && msg.word === 'khana') return ctxGate.promise;
      if (msg.t === 'tlm:cands' && msg.word === 'ghar') return { word: 'ghar', cands: ['घर'] };
      return { cands: [] };
    },
  });

  try {
    // Allow initial storage load to settle
    await new Promise((r) => setTimeout(r, 10));

    const inp = new h.FakeInputElement('म khana');
    h.setActive(inp);
    h.fireInput(inp);

    // Stage 1 renders immediately with single-word ranking ['खाना', 'खान', 'खना']
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="0"><i>1<\/i>खाना<\/div>/);
    const ctxCalls = h.sentMessages.filter((m) => m.t === 'tlm:ctxcands');
    assert.equal(ctxCalls.length, 1);
    assert.deepEqual({ ...ctxCalls[0] }, { t: 'tlm:ctxcands', context: 'म', word: 'khana', lang: 'ne', n: 5 });

    // Stage 2 resolves with context-ranked ['खान', 'खाना'] -> bar updates top candidate to 'खान'
    ctxGate.resolve({ word: 'khana', context: 'म', cands: ['खान', 'खाना'] });
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="0"><i>1<\/i>खान<\/div>/);

    // Neutral single-word cache must NOT be overwritten by context ranking
    const neutralInp = new h.FakeInputElement('khana');
    h.setActive(neutralInp);
    h.fireInput(neutralInp);
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="0"><i>1<\/i>खाना<\/div>/);
  } finally {
    h.dispose();
  }
});

test('extension/content.js discards stale Stage 2 responses when seq changes', async () => {
  const staleGate = deferred();
  const h = createContentHarness({
    lang: 'ne',
    onMessage: (msg) => {
      if (msg.t === 'tlm:cands' && msg.word === 'kha') return { word: 'kha', cands: ['खा', 'ख'] };
      if (msg.t === 'tlm:ctxcands' && msg.word === 'kha') return staleGate.promise;
      if (msg.t === 'tlm:cands' && msg.word === 'khana') return { word: 'khana', cands: ['खाना', 'खान'] };
      if (msg.t === 'tlm:ctxcands' && msg.word === 'khana') return { word: 'khana', context: 'म', cands: ['खान', 'खाना'] };
      return { cands: [] };
    },
  });

  try {
    await new Promise((r) => setTimeout(r, 10));
    const inp = new h.FakeInputElement('म kha');
    h.setActive(inp);
    h.fireInput(inp);
    await new Promise((r) => setTimeout(r, 10));

    // User continues typing 'na' before 'kha' Stage 2 resolves
    inp.value = 'म khana';
    inp.selectionStart = inp.selectionEnd = inp.value.length;
    h.fireInput(inp);
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="0"><i>1<\/i>खान<\/div>/);

    // Now stale Stage 2 for 'kha' resolves -> must be discarded
    staleGate.resolve({ word: 'kha', context: 'म', cands: ['ख', 'खा'] });
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="0"><i>1<\/i>खान<\/div>/);
  } finally {
    h.dispose();
  }
});

test('extension/content.js preserves explicit arrow selection and English chip when Stage 2 resolves', async () => {
  const ctxGate1 = deferred();
  const ctxGate2 = deferred();
  const h = createContentHarness({
    lang: 'ne',
    enWords: { testword: 1 },
    onMessage: (msg) => {
      if (msg.t === 'tlm:cands' && msg.word === 'khana') return { word: 'khana', cands: ['खाना', 'खान', 'खना'] };
      if (msg.t === 'tlm:ctxcands' && msg.word === 'khana') return ctxGate1.promise;
      if (msg.t === 'tlm:cands' && msg.word === 'testword') return { word: 'testword', cands: ['टेस्टवर्ड', 'टेस्ट'] };
      if (msg.t === 'tlm:ctxcands' && msg.word === 'testword') return ctxGate2.promise;
      return { cands: [] };
    },
  });

  try {
    await new Promise((r) => setTimeout(r, 10));

    // Case 1: User presses ArrowRight before Stage 2 resolves -> selection and order stay preserved
    const inp = new h.FakeInputElement('म khana');
    h.setActive(inp);
    h.fireInput(inp);
    await new Promise((r) => setTimeout(r, 10));
    h.fireKeydown(inp, 'ArrowRight');
    assert.match(h.getBarHtml(), /<div class="c s" data-i="1"><i>2<\/i>खान<\/div>/);

    ctxGate1.resolve({ word: 'khana', context: 'म', cands: ['खना', 'खान', 'खाना'] });
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c s" data-i="1"><i>2<\/i>खान<\/div>/);

    // Case 2: Learned English chip stays selected even when Stage 2 updates candidates
    const inp2 = new h.FakeInputElement('म testword');
    h.setActive(inp2);
    h.fireInput(inp2);
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c en s" data-i="2"/);

    ctxGate2.resolve({ word: 'testword', context: 'म', cands: ['टेस्ट', 'टेस्टवर्ड', 'टेष्ट'] });
    await new Promise((r) => setTimeout(r, 10));
    assert.match(h.getBarHtml(), /<div class="c en s" data-i="3"/);
  } finally {
    h.dispose();
  }
});

test('extension/content.js auto-joins Nepali vibhakti on commit and restores space + Roman word on Backspace revert', async () => {
  const h = createContentHarness({
    lang: 'ne',
    onMessage: (msg) => {
      if (msg.t === 'tlm:cands' && msg.word === 'ma') return { word: 'ma', cands: ['मा', 'म'] };
      return { cands: [] };
    },
  });

  try {
    await new Promise((r) => setTimeout(r, 10));

    // Plain <input>: "घर ma" + Space -> "घरमा " -> Backspace -> "घर ma"
    const inp = new h.FakeInputElement('घर ma');
    h.setActive(inp);
    h.fireInput(inp);
    await new Promise((r) => setTimeout(r, 10));

    h.fireKeydown(inp, ' ');
    // Browser inserts the space after commitSync(el, ' ')
    inp.setRangeText(' ', inp.selectionStart, inp.selectionEnd);
    assert.equal(inp.value, 'घरमा ');

    const prevented = h.fireKeydown(inp, 'Backspace');
    assert.equal(prevented, true);
    assert.equal(inp.value, 'घर ma');

    // Contenteditable with NBSP: "घर\u00a0ma" + Space -> "घरमा " -> Backspace -> "घर\u00a0ma"
    const ce = new h.FakeContentEditable('घर\u00a0ma');
    h.setActive(ce);
    h.fireInput(ce);
    await new Promise((r) => setTimeout(r, 10));

    h.fireKeydown(ce, ' ');
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(ce._textNode.data, 'घरमा ');

    h.fireKeydown(ce, 'Backspace');
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(ce._textNode.data, 'घर\u00a0ma');
  } finally {
    h.dispose();
  }
});

test('extension/content.js skips context ranking and vibhakti auto-join in Hinglish (lang === hi)', async () => {
  const h = createContentHarness({
    lang: 'hi',
    onMessage: (msg) => {
      if (msg.t === 'tlm:cands' && msg.word === 'ma') return { word: 'ma', cands: ['मा', 'म'] };
      return { cands: [] };
    },
  });

  try {
    await new Promise((r) => setTimeout(r, 10));

    const inp = new h.FakeInputElement('घर ma');
    h.setActive(inp);
    h.fireInput(inp);
    await new Promise((r) => setTimeout(r, 10));

    assert.equal(h.sentMessages.filter((m) => m.t === 'tlm:ctxcands').length, 0);

    h.fireKeydown(inp, ' ');
    inp.setRangeText(' ', inp.selectionStart, inp.selectionEnd);
    assert.equal(inp.value, 'घर मा ');
  } finally {
    h.dispose();
  }
});
