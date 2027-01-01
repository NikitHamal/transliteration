import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import * as dictMod from '../docs/js/dictionary.js';
import * as guardMod from '../docs/js/guard.js';
import * as composeContextMod from '../docs/js/compose-context.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const manifestJson = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
const popupJs = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
const optionsHtml = fs.readFileSync(path.join(ROOT, 'extension/options.html'), 'utf8');
const optionsJs = fs.readFileSync(path.join(ROOT, 'extension/options.js'), 'utf8');
const contentJs = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
const writeJs = fs.readFileSync(path.join(ROOT, 'docs/js/write.js'), 'utf8');
const convertJs = fs.readFileSync(path.join(ROOT, 'docs/js/convert.js'), 'utf8');
const buildExtJs = fs.readFileSync(path.join(ROOT, 'scripts/build_extension.mjs'), 'utf8');
const buildPkgJs = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');

/* ---------- 1. Shared dictionary module tests ---------- */
test('dictionary validation enforces Roman key pattern and non-empty Devanagari values', () => {
  assert.equal(dictMod.isValidRomanKey('kathmandu'), true);
  assert.equal(dictMod.isValidRomanKey("o'clock"), true);
  assert.equal(dictMod.isValidRomanKey('abc123'), true);
  assert.equal(dictMod.isValidRomanKey(''), false);
  assert.equal(dictMod.isValidRomanKey('123abc'), false);
  assert.equal(dictMod.isValidRomanKey('hello world'), false);
  assert.equal(dictMod.isValidRomanKey('नेपाल'), false);

  assert.equal(dictMod.validateMapping('ne', 'hamal', 'हमाल').ok, true);
  assert.equal(dictMod.validateMapping('hi', 'namaste', 'नमस्ते').ok, true);
  assert.equal(dictMod.validateMapping('fr', 'bonjour', 'बोनजुर').ok, false);
  assert.equal(dictMod.validateMapping('ne', 'hamal', '   ').ok, false);
  assert.equal(dictMod.validateMapping('ne', 'bad key', 'हमाल').ok, false);

  const enOk = dictMod.validateEnWord('  Google  ');
  assert.equal(enOk.ok, true);
  assert.equal(enOk.word, 'google');
  assert.equal(dictMod.validateEnWord('bad word').ok, false);
});

test('JSON and TSV serialization round-trips across extension (|) and web (:) key formats', () => {
  const webPref = { 'ne:hamal': 'हमाल', 'hi:dost': 'दोस्त' };
  const enObj = { google: 1, "don't": 1 };

  const json = dictMod.serializeDictionaryJson({ pref: webPref, enWords: enObj });
  const parsedJson = dictMod.parseDictionaryJson(json);
  assert.equal(parsedJson.ok, true);
  assert.equal(parsedJson.skipped, 0);
  assert.deepEqual(parsedJson.pref, { 'ne|hamal': 'हमाल', 'hi|dost': 'दोस्त' });
  assert.deepEqual(parsedJson.enWords, ['google', "don't"]);

  const rawParsed = JSON.parse(json);
  assert.equal(rawParsed.version, 1);
  assert.deepEqual(rawParsed.pref, { 'ne|hamal': 'हमाल', 'hi|dost': 'दोस्त' });
  assert.deepEqual(rawParsed.enWords, ['google', "don't"]);

  const tsv = dictMod.serializeDictionaryTsv({ pref: webPref, enWords: enObj });
  const parsedTsv = dictMod.parseDictionaryTsv(tsv);
  assert.equal(parsedTsv.ok, true);
  assert.equal(parsedTsv.skipped, 0);
  assert.deepEqual(parsedTsv.pref, { 'ne|hamal': 'हमाल', 'hi|dost': 'दोस्त' });
  assert.deepEqual(parsedTsv.enWords, ['google', "don't"]);
});

test('import parsers skip malformed rows and reject oversized payloads', () => {
  const badTsv = [
    'type\tlang\troman\tword',
    'pref\tne\thamal\tहमाल',
    'pref\tne\tbad key\tहमाल',
    'pref\tne\temptyval\t',
    'pref\txx\tlangbad\tहमाल',
    'en\t\tgithub\t',
    'en\t\t123bad\t',
    'garbage line without tabs',
  ].join('\n');

  const res = dictMod.parseDictionaryTsv(badTsv);
  assert.equal(res.ok, true);
  assert.deepEqual(res.pref, { 'ne|hamal': 'हमाल' });
  assert.deepEqual(res.enWords, ['github']);
  assert.equal(res.skipped, 5);

  const tooBig = dictMod.parseDictionaryJson('{"version":1,"pref":{}}', { maxBytes: 5 });
  assert.equal(tooBig.ok, false);
  assert.match(tooBig.error, /limit/i);
});

test('mergeDictionary resolves conflicts and enforces 5,000 pref / 3,000 enWords caps with warnings', () => {
  const merged = dictMod.mergeDictionary({
    currentPref: { 'ne|apple': 'स्याउ', 'hi|apple': 'सेब' },
    currentEn: { hamal: 1 },
    importedPref: { 'ne|hamal': 'हमाल' },
    importedEn: ['apple'],
    defaultLang: 'ne',
    keySep: '|',
  });
  assert.equal(merged.pref['ne|hamal'], 'हमाल');
  assert.equal('hamal' in merged.enWords, false, 'adding pref removes from enWords');
  assert.equal(merged.enWords.apple, 1);
  assert.equal('ne|apple' in merged.pref, false, 'adding enWord removes pref for active language');
  assert.equal(merged.pref['hi|apple'], 'सेब', 'pref for other language stays intact');

  // Cap enforcement test
  const manyPrefs = {};
  for (let i = 0; i < 12; i++) manyPrefs[`ne|w${i}`] = `शब्द${i}`;
  const manyEn = [];
  for (let i = 0; i < 8; i++) manyEn.push(`enw${i}`);

  const capped = dictMod.mergeDictionary({
    currentPref: {},
    currentEn: {},
    importedPref: manyPrefs,
    importedEn: manyEn,
    maxPrefs: 10,
    maxEnWords: 5,
  });
  assert.equal(Object.keys(capped.pref).length, 10);
  assert.equal(Object.keys(capped.enWords).length, 5);
  assert.equal(capped.summary.truncatedPrefs, 2);
  assert.equal(capped.summary.truncatedEn, 3);

  const formatted = dictMod.formatImportSummary({ ...capped.summary, skipped: 1 });
  assert.match(formatted.text, /12 mappings added/);
  assert.match(formatted.text, /1 malformed row skipped/);
  assert.match(formatted.warning, /5,000 cap/);
  assert.match(formatted.warning, /3,000 cap/);
});

/* ---------- 2. Web store.js tests ---------- */
test('docs/js/store.js enWords store, conflict resolution, and cross-surface import/export', async () => {
  const mem = new Map();
  globalThis.localStorage = {
    getItem: (k) => (mem.has(k) ? mem.get(k) : null),
    setItem: (k, v) => mem.set(k, String(v)),
    removeItem: (k) => mem.delete(k),
    clear: () => mem.clear(),
  };

  const store = await import(`../docs/js/store.js?t=${Date.now()}`);
  store.prefs.clear();
  store.enWords.clear();

  // Add English word
  store.enWords.put('Google');
  assert.equal(store.enWords.has('google'), true);
  assert.equal(store.enWords.has('GOOGLE'), true);
  assert.deepEqual(store.enWords.entries(), ['google']);
  assert.ok(mem.has('tlm.v2.enWords'));

  // Saving Roman trigger as Devanagari mapping removes it from enWords
  store.prefs.put('ne', 'google', 'गुगल');
  assert.equal(store.prefs.get('ne', 'google'), 'गुगल');
  assert.equal(store.enWords.has('google'), false);

  // Saving Roman trigger as English word removes it from prefs for active language
  store.enWords.put('google', 'ne');
  assert.equal(store.enWords.has('google'), true);
  assert.equal(store.prefs.get('ne', 'google'), undefined);

  // Export JSON and re-import after clearing
  store.prefs.put('ne', 'hamal', 'हमाल');
  store.prefs.put('hi', 'dost', 'दोस्त');
  const exportedJson = store.exportDictionary('json');
  const exportedTsv = store.exportDictionary('tsv');

  store.prefs.clear();
  store.enWords.clear();
  assert.equal(store.prefs.entries().length, 0);
  assert.equal(store.enWords.entries().length, 0);

  const resJson = store.importDictionary(exportedJson, { format: 'json' });
  assert.equal(resJson.ok, true);
  assert.equal(store.prefs.get('ne', 'hamal'), 'हमाल');
  assert.equal(store.prefs.get('hi', 'dost'), 'दोस्त');
  assert.equal(store.enWords.has('google'), true);

  store.prefs.clear();
  store.enWords.clear();
  const resTsv = store.importDictionary(exportedTsv, { format: 'tsv' });
  assert.equal(resTsv.ok, true);
  assert.equal(store.prefs.get('ne', 'hamal'), 'हमाल');
  assert.equal(store.enWords.has('google'), true);

  // Respects S.learn === false
  store.set({ learn: false });
  assert.equal(store.enWords.has('google'), false);
  assert.equal(store.prefs.get('ne', 'hamal'), undefined);
  store.set({ learn: true });
  assert.equal(store.enWords.has('google'), true);
});

/* ---------- 3. Extension manifest, popup Manage button, and build scripts ---------- */
test('manifest.json registers options_ui and build scripts package options & dictionary.js', () => {
  assert.deepEqual(manifestJson.options_ui, { page: 'options.html', open_in_tab: true });
  assert.deepEqual(manifestJson.permissions, ['storage', 'offscreen', 'contextMenus', 'scripting']);
  assert.match(popupHtml, /id="manage"/);
  assert.match(popupJs, /openOptionsPage/);
  assert.match(buildExtJs, /'options\.html'/);
  assert.match(buildExtJs, /'options\.js'/);
  assert.match(buildPkgJs, /docs\/js\/dictionary\.js/);
  assert.match(buildPkgJs, /engine\/dictionary\.js/);
});

test('popup Manage button calls chrome.runtime.openOptionsPage()', async () => {
  let opened = 0;
  const elements = new Map();
  const makeEl = (id = '') => {
    const listeners = new Map();
    return {
      id,
      className: '',
      textContent: '',
      value: '',
      checked: false,
      disabled: false,
      hidden: false,
      dataset: {},
      classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
      setAttribute() {},
      getAttribute: () => null,
      append() {},
      appendChild: (n) => n,
      replaceChildren() {},
      addEventListener: (ev, fn) => {
        if (!listeners.has(ev)) listeners.set(ev, []);
        listeners.get(ev).push(fn);
      },
      dispatch: async (ev) => {
        for (const fn of listeners.get(ev) || []) await fn({ target: this });
      },
      focus() {},
    };
  };
  const doc = {
    title: '',
    getElementById: (id) => {
      if (!elements.has(id)) elements.set(id, makeEl(id));
      return elements.get(id);
    },
    createElement: () => makeEl(),
    createTextNode: (t) => ({ textContent: t }),
    querySelectorAll: () => [],
  };
  const chrome = {
    runtime: {
      lastError: null,
      getManifest: () => ({ version: '1.0.0' }),
      sendMessage: (_m, cb) => cb && cb({ ready: true }),
      openOptionsPage: () => { opened++; },
    },
    storage: {
      local: {
        get: async () => ({ pref: { 'ne|hamal': 'हमाल' }, enWords: { google: 1 } }),
        set: async () => {},
      },
      onChanged: { addListener() {} },
    },
    tabs: { query: async () => [{ id: 1, url: 'https://example.com' }] },
    extension: { isAllowedFileSchemeAccess: (cb) => cb(false) },
    commands: { getAll: (cb) => cb([]) },
    action: { setBadgeText() {} },
  };
  const transformed = popupJs
    .replace(/^import\s+\{[^}]+\}\s+from\s+['"][^'"]+['"];\s*/m, '')
    .replace(/\bexport\s+function\s+/g, 'function ');
  const sandbox = {
    VOWELS: [], CONSONANTS: [], SPECIALS: [],
    document: doc, chrome, URL, Set, Promise, Object, Array, String,
    setTimeout: () => 0, clearTimeout: () => {},
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(transformed, sandbox, { filename: 'extension/popup.js' });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  await elements.get('manage').dispatch('click');
  assert.equal(opened, 1);
});

/* ---------- 4. Extension content.js rank() & live storage sync ---------- */
test('extension/content.js rank() injects out-of-beam & empty-beam mappings, checks exact & lowercase keys, and syncs live on storage change', async () => {
  const store = {
    enabled: true,
    lang: 'ne',
    learn: true,
    bar: false,
    ctx: false,
    pref: { 'ne|hamal': 'हमाल', 'ne|BrandX': 'ब्रान्डएक्स' },
    enWords: { accident: 1 },
  };
  const storageListeners = [];
  const docListeners = new Map();

  class MockElement {
    constructor(tag = 'INPUT') {
      this.tagName = tag;
      this.type = 'text';
      this.value = '';
      this.selectionStart = 0;
      this.selectionEnd = 0;
      this.readOnly = false;
      this.disabled = false;
      this.isConnected = true;
      this.style = { cssText: '' };
    }
    focus() {}
    setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
    setRangeText(t, a, b) {
      this.value = this.value.slice(0, a) + t + this.value.slice(b);
      this.selectionStart = this.selectionEnd = a + t.length;
    }
    dispatchEvent() { return true; }
    getRootNode() { return document; }
  }
  class MockHTMLInputElement extends MockElement {}
  class MockHTMLTextAreaElement extends MockElement {}

  const document = {
    activeElement: null,
    documentElement: new MockElement('HTML'),
    body: new MockElement('BODY'),
    hasFocus: () => true,
    createElement: (tag) => new MockElement(tag),
    createTextNode: (t) => ({ data: t }),
    execCommand: () => false,
    addEventListener: () => {},
    removeEventListener: () => {},
  };

  let mockCands = ['हमाळ', 'हमल', 'हमा', 'हम', 'ह'];
  const chrome = {
    runtime: {
      id: 'test-ext',
      lastError: null,
      onMessage: { addListener() {} },
      sendMessage: (msg, cb) => {
        if (msg.t === 'tlm:cands') {
          cb({ cands: mockCands });
        } else {
          cb({});
        }
      },
    },
    storage: {
      local: {
        get: async () => ({ ...store }),
        set: async (patch) => { Object.assign(store, patch); },
      },
      onChanged: {
        addListener: (fn) => storageListeners.push(fn),
      },
    },
  };

  // Expose internal `rank`, `st`, `S`, `refresh`, `learnEn` for deterministic verification
  const instrumented = contentJs.replace(
    'window.__tlmKeyboard = {',
    'window.__tlmDebug = { getS: () => S, getSt: () => st, rank: (w, c) => rank(w, c), learnEn: (w) => learnEn(w), refresh: (el) => refresh(el) };\n  window.__tlmKeyboard = {',
  );

  const sandbox = {
    window: null,
    document,
    chrome,
    Element: MockElement,
    HTMLInputElement: MockHTMLInputElement,
    HTMLTextAreaElement: MockHTMLTextAreaElement,
    location: { hostname: 'example.com', pathname: '/', href: 'https://example.com/', protocol: 'https:' },
    addEventListener: (t, f) => { if (!docListeners.has(t)) docListeners.set(t, []); docListeners.get(t).push(f); },
    removeEventListener: () => {},
    setTimeout,
    clearTimeout,
    requestAnimationFrame: (fn) => setTimeout(fn, 0),
    cancelAnimationFrame: clearTimeout,
    InputEvent: class { constructor(t) { this.type = t; } },
    KeyboardEvent: class { constructor(t) { this.type = t; } },
    __tlmGuard: guardMod,
    __tlmComposeContext: composeContextMod,
  };
  sandbox.window = sandbox;
  sandbox.window.top = sandbox;
  sandbox.globalThis = sandbox;

  vm.runInNewContext(instrumented, sandbox, { filename: 'extension/content.js' });
  await new Promise((r) => setTimeout(r, 20));

  const dbg = sandbox.window.__tlmDebug;

  // 1) Out-of-beam rank-1 injection (lowercase key matches capitalized typing)
  const ranked1 = dbg.rank('Hamal', ['हमाळ', 'हमल', 'हमा', 'हम', 'ह']);
  assert.equal(ranked1[0], 'हमाल');
  assert.equal(ranked1.length, 5);

  // 2) Exact-case key lookup
  const ranked2 = dbg.rank('BrandX', ['ब्रान्ड']);
  assert.equal(ranked2[0], 'ब्रान्डएक्स');

  // 3) Empty/null candidate list still injects custom mapping at rank 1
  assert.deepEqual(Array.from(dbg.rank('hamal', [])), ['हमाल']);
  assert.deepEqual(Array.from(dbg.rank('hamal', null)), ['हमाल']);

  // 4) refresh() when candidatesFor returns empty still surfaces custom mapping
  const inp = new MockHTMLInputElement('INPUT');
  inp.value = 'hamal';
  inp.selectionStart = inp.selectionEnd = 5;
  mockCands = [];
  await dbg.refresh(inp);
  assert.deepEqual(Array.from(dbg.getSt().cands), ['हमाल']);

  // 5) Live chrome.storage.onChanged reflects deletion immediately without reload
  delete store.pref['ne|hamal'];
  delete store.enWords.accident;
  for (const fn of storageListeners) fn({ pref: {}, enWords: {} }, 'local');
  await new Promise((r) => setTimeout(r, 20));

  assert.deepEqual(Array.from(dbg.rank('hamal', ['हमाळ', 'हमल'])), ['हमाळ', 'हमल']);
  assert.equal(dbg.getS().en.accident, undefined);

  // 6) learnEn removes both exact-case and lowercase pref
  store.pref['ne|BrandX'] = 'ब्रान्डएक्स';
  store.pref['ne|brandx'] = 'ब्रान्डएक्स';
  for (const fn of storageListeners) fn({ pref: {} }, 'local');
  await new Promise((r) => setTimeout(r, 20));
  dbg.learnEn('BrandX');
  assert.equal(dbg.getS().en.brandx, 1);
  assert.equal(dbg.getS().pref['ne|BrandX'], undefined);
  assert.equal(dbg.getS().pref['ne|brandx'], undefined);
});

/* ---------- 5. Web Write & Convert ranking contract tests ---------- */
test('docs/js/write.js and docs/js/convert.js implement out-of-beam rank-1 injection and enWords learning', () => {
  // write.js imports enWords, injects out-of-beam prefs at rank 1, saves enWords on word === tok, and pre-selects enWords
  assert.match(writeJs, /import\s+\{[^}]*enWords[^}]*\}\s+from\s+['"]\.\/store\.js['"]/);
  assert.match(writeJs, /else if \(i === -1\)\s*\{\s*if \(list\.length >= 5\) list\.pop\(\);\s*list\.unshift\(p\);\s*\}/);
  assert.match(writeJs, /if \(word === tok\)\s*\{\s*if \(tok\.length >= 2\) enWords\.put\(tok, S\.lang\);\s*return;\s*\}/);
  assert.match(writeJs, /enWords\.has\(t\.tok\)/);

  // convert.js applyPrefs replaces s.out even when not in s.alts
  assert.doesNotMatch(convertJs, /if \(p && s\.alts\?\.includes\(p\)\)/);
  assert.match(convertJs, /const p = prefs\.get\(S\.lang, s\.src\);\s*if \(p\)\s*\{\s*s\.out = p;/);
});

/* ---------- 6. Extension options page CRUD + import/export tests ---------- */
test('extension/options.js supports add, search, filter, edit, delete, conflict resolution, clear all, and JSON/TSV import/export', async () => {
  assert.match(optionsHtml, /id="tab-pref"/);
  assert.match(optionsHtml, /id="tab-en"/);
  assert.match(optionsHtml, /id="searchInput"/);
  assert.match(optionsHtml, /id="langFilter"/);
  assert.match(optionsHtml, /id="importBtn"/);
  assert.match(optionsHtml, /id="exportJsonBtn"/);
  assert.match(optionsHtml, /id="exportTsvBtn"/);

  // Minimal DOM harness for options.js
  class Node {
    constructor(tag = 'DIV') {
      this.tagName = tag.toUpperCase();
      this.children = [];
      this.listeners = new Map();
      this.attrs = new Map();
      this.dataset = {};
      this.value = '';
      this.textContent = '';
      this.hidden = false;
      this.disabled = false;
      this.className = '';
      this.files = [];
    }
    append(...kids) {
      for (const k of kids) {
        if (!k) continue;
        if (k._isFrag) this.children.push(...k.children);
        else this.children.push(k);
      }
    }
    appendChild(k) { this.append(k); return k; }
    replaceChildren(...kids) { this.children = []; this.append(...kids); }
    remove() {}
    focus() {}
    click() { this.dispatch('click'); }
    setAttribute(k, v) { this.attrs.set(k, String(v)); if (k.startsWith('data-')) this.dataset[k.slice(5)] = String(v); }
    getAttribute(k) { return this.attrs.get(k) ?? null; }
    addEventListener(ev, fn) { if (!this.listeners.has(ev)) this.listeners.set(ev, []); this.listeners.get(ev).push(fn); }
    async dispatch(ev, extra = {}) {
      const e = { type: ev, target: this, preventDefault() {}, stopPropagation() {}, ...extra };
      for (const fn of this.listeners.get(ev) || []) await fn(e);
    }
  }

  const ids = [
    'counts', 'importFile', 'importBtn', 'exportJsonBtn', 'exportTsvBtn',
    'statusBanner', 'statusText', 'statusWarning', 'dismissBanner',
    'dictTabs', 'tab-pref', 'tab-en', 'searchInput', 'langFilter',
    'clearAllBtn', 'confirmClearBar', 'confirmClearText', 'cancelClearBtn', 'confirmClearBtn',
    'addPrefForm', 'addRoman', 'addLang', 'addWord', 'addPrefBtn',
    'addEnForm', 'addEnWord', 'addEnBtn', 'formError', 'visibleCount', 'capHint', 'panel-dict',
  ];
  const els = new Map(ids.map((id) => [id, new Node(id.includes('Form') ? 'FORM' : 'DIV')]));
  els.get('tab-pref').dataset.tab = 'pref';
  els.get('tab-en').dataset.tab = 'en';
  els.get('addLang').value = 'ne';
  els.get('langFilter').value = 'all';

  const store = { pref: { 'ne|hamal': 'हमाल', 'hi|dost': 'दोस्त' }, enWords: { google: 1 }, lang: 'ne' };
  const downloads = [];

  const document = {
    body: new Node('BODY'),
    getElementById: (id) => {
      if (!els.has(id)) els.set(id, new Node());
      return els.get(id);
    },
    createElement: (tag) => {
      const n = new Node(tag);
      if (tag === 'a') {
        n.click = () => downloads.push({ name: n.download, href: n.href });
      }
      return n;
    },
    createDocumentFragment: () => Object.assign(new Node('FRAG'), { _isFrag: true }),
    querySelectorAll: (sel) => (sel === '#dictTabs button' ? [els.get('tab-pref'), els.get('tab-en')] : []),
    querySelector: (sel) => {
      if (sel.includes('pref')) return els.get('tab-pref');
      if (sel.includes('en')) return els.get('tab-en');
      return null;
    },
  };

  const chrome = {
    storage: {
      local: {
        get: async () => structuredClone(store),
        set: async (patch) => Object.assign(store, structuredClone(patch)),
      },
      onChanged: { addListener() {} },
    },
  };

  const transformed = optionsJs
    .replace(/^import\s+\{[\s\S]*?\}\s+from\s+['"][^'"]+['"];\s*/m, '')
    .replace(/\bexport\s+async\s+function\s+/g, 'async function ')
    + '\nglobalThis.__importText = importText;\n';

  const sandbox = {
    ...dictMod,
    document,
    chrome,
    Blob: class { constructor(parts) { this.parts = parts; } },
    URL: { createObjectURL: (b) => b.parts.join(''), revokeObjectURL() {} },
    Date,
    Object,
    Array,
    String,
    Set,
    Promise,
    setTimeout: () => 0,
    clearTimeout: () => {},
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(transformed, sandbox, { filename: 'extension/options.js' });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  // Initial render shows 2 mappings, 1 English word
  assert.match(els.get('counts').textContent, /2 mappings · 1 English word/);
  assert.equal(els.get('panel-dict').children.length, 2);

  // Filter by language (hi)
  els.get('langFilter').value = 'hi';
  await els.get('langFilter').dispatch('change');
  assert.equal(els.get('panel-dict').children.length, 1);

  // Reset filter and search by Devanagari substring
  els.get('langFilter').value = 'all';
  await els.get('langFilter').dispatch('change');
  els.get('searchInput').value = 'हमाल';
  await els.get('searchInput').dispatch('input');
  assert.equal(els.get('panel-dict').children.length, 1);
  els.get('searchInput').value = '';
  await els.get('searchInput').dispatch('input');

  // Add mapping that conflicts with existing English word ('google')
  els.get('addLang').value = 'ne';
  els.get('addRoman').value = 'google';
  els.get('addWord').value = 'गुगल';
  await els.get('addPrefForm').dispatch('submit');
  assert.equal(store.pref['ne|google'], 'गुगल');
  assert.equal('google' in store.enWords, false, 'adding mapping removes conflicting enWord');

  // Switch to English tab and add word conflicting with 'ne|hamal'
  await els.get('tab-en').dispatch('click');
  els.get('addEnWord').value = 'hamal';
  await els.get('addEnForm').dispatch('submit');
  assert.equal(store.enWords.hamal, 1);
  assert.equal('ne|hamal' in store.pref, false, 'adding enWord removes conflicting pref');

  // Export JSON & TSV
  await els.get('exportJsonBtn').dispatch('click');
  await els.get('exportTsvBtn').dispatch('click');
  assert.equal(downloads.length, 2);
  assert.match(downloads[0].name, /\.json$/);
  assert.match(downloads[1].name, /\.tsv$/);

  // Clear all English words with confirmation
  await els.get('clearAllBtn').dispatch('click');
  assert.equal(els.get('confirmClearBar').hidden, false);
  await els.get('confirmClearBtn').dispatch('click');
  assert.deepEqual(store.enWords, {});

  // Import previously exported TSV back
  const importRes = await sandbox.__importText(downloads[1].href, { format: 'tsv' });
  assert.equal(importRes.ok, true);
  assert.equal(store.enWords.hamal, 1);
  assert.equal(store.pref['ne|google'], 'गुगल');
});
