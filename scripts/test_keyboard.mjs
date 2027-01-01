import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import {
  VKB_TABS,
  MATRA_STRIP,
  TRADITIONAL_LAYOUT,
  PHONETIC_LAYOUT,
  SYMBOLS_LAYOUT,
} from '../docs/js/keyboard-data.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('keyboard-data.js exports all 3 tabs and complete Devanagari character sets', () => {
  assert.deepEqual(
    VKB_TABS.map((t) => t.id),
    ['traditional', 'phonetic', 'symbols'],
  );
  assert.equal(MATRA_STRIP.length, 13);

  const collect = (rows) => rows.flat().map((k) => k.dev);
  const tradBase = collect(TRADITIONAL_LAYOUT.base);
  const tradShift = collect(TRADITIONAL_LAYOUT.shift);
  const phonetic = collect(PHONETIC_LAYOUT);
  const symbols = collect(SYMBOLS_LAYOUT);
  const matras = MATRA_STRIP.map((m) => m.dev);
  const all = new Set([...tradBase, ...tradShift, ...phonetic, ...symbols, ...matras]);

  // Required matras, marks, conjuncts, digits, and purna biram
  for (const ch of ['ा', 'ि', 'ी', 'ु', 'ू', 'ृ', 'े', 'ै', 'ो', 'ौ', '्', 'ँ', 'ं', 'ः', 'क्ष', 'त्र', 'ज्ञ', 'श्र', '।']) {
    assert.ok(all.has(ch), `expected character ${ch} in keyboard dataset`);
  }
  for (const ch of ['०', '१', '२', '३', '४', '५', '६', '७', '८', '९']) {
    assert.ok(symbols.includes(ch), `expected Nepali digit ${ch} in SYMBOLS_LAYOUT`);
  }
  for (const ch of ['क्ष', 'त्र', 'ज्ञ', 'श्र', '्', 'ँ', 'ं', 'ः', '।']) {
    assert.ok(symbols.includes(ch), `expected symbol ${ch} in SYMBOLS_LAYOUT`);
  }
  // Traditional Shift layer must include retroflexes and conjuncts
  for (const ch of ['ट', 'ठ', 'ड', 'ढ', 'ण', 'क्ष', 'त्र', 'ज्ञ', 'श्र']) {
    assert.ok(tradShift.includes(ch), `expected ${ch} in Traditional shift layer`);
  }
  // Phonetic layout must include vowels and consonants
  for (const ch of ['अ', 'आ', 'इ', 'उ', 'ए', 'ओ', 'क', 'ख', 'ग', 'त', 'न', 'प', 'म', 'स', 'ह']) {
    assert.ok(phonetic.includes(ch), `expected ${ch} in PHONETIC_LAYOUT`);
  }
});

test('classic IIFE wrapper mirrors docs/js/keyboard-data.js and supports idempotent re-injection', () => {
  const src = fs.readFileSync(path.join(ROOT, 'docs/js/keyboard-data.js'), 'utf8').replace(/^export\s+/gm, '');
  const classic = `(() => {\n${src.trimEnd()}\nglobalThis.__tlmKeyboardData = { VKB_TABS, MATRA_STRIP, TRADITIONAL_LAYOUT, PHONETIC_LAYOUT, SYMBOLS_LAYOUT };\n})();\n`;

  const sandbox = {};
  const ctx = vm.createContext(sandbox);
  vm.runInContext(classic, ctx, { filename: 'extension/engine/keyboard-data.js' });
  // Second injection (extension reload) must not throw
  vm.runInContext(classic, ctx, { filename: 'extension/engine/keyboard-data.js' });

  const d = sandbox.__tlmKeyboardData;
  assert.ok(d, 'globalThis.__tlmKeyboardData should be defined');
  assert.deepEqual(JSON.parse(JSON.stringify(d.VKB_TABS)), VKB_TABS);
  assert.deepEqual(JSON.parse(JSON.stringify(d.MATRA_STRIP)), MATRA_STRIP);
  assert.deepEqual(JSON.parse(JSON.stringify(d.TRADITIONAL_LAYOUT)), TRADITIONAL_LAYOUT);
  assert.deepEqual(JSON.parse(JSON.stringify(d.PHONETIC_LAYOUT)), PHONETIC_LAYOUT);
  assert.deepEqual(JSON.parse(JSON.stringify(d.SYMBOLS_LAYOUT)), SYMBOLS_LAYOUT);
});

test('classic IIFE wrapper mirrors docs/js/keyboard-controller.js and supports idempotent re-injection', () => {
  const src = fs.readFileSync(path.join(ROOT, 'docs/js/keyboard-controller.js'), 'utf8').replace(/^export\s+/gm, '');
  assert.doesNotMatch(src, /^\s*import\s+/m, 'keyboard-controller.js must remain zero-dependency with no import statements');
  const classic = `(() => {\n${src.trimEnd()}\nglobalThis.__tlmKeyboardController = { createKeyboardController, keyAriaLabel, keyTitle };\n})();\n`;

  const sandbox = {};
  const ctx = vm.createContext(sandbox);
  vm.runInContext(classic, ctx, { filename: 'extension/engine/keyboard-controller.js' });
  // Second injection (extension reload) must not throw
  vm.runInContext(classic, ctx, { filename: 'extension/engine/keyboard-controller.js' });

  const c = sandbox.__tlmKeyboardController;
  assert.ok(c, 'globalThis.__tlmKeyboardController should be defined');
  assert.equal(typeof c.createKeyboardController, 'function');
  assert.equal(typeof c.keyAriaLabel, 'function');
  assert.equal(typeof c.keyTitle, 'function');
  assert.equal(c.keyAriaLabel({ dev: 'क्ष', hint: 'ksh', ariaLabel: 'ksha' }), 'ksha');
  assert.equal(c.keyTitle({ dev: 'क्ष', hint: 'ksh', ariaLabel: 'ksha' }), 'क्ष — ksha');
});

test('web and extension entry points wire keyboard-data.js, keyboard-controller.js, keyboard.js, and popup controls', () => {
  const sw = fs.readFileSync(path.join(ROOT, 'docs/sw.js'), 'utf8');
  assert.match(sw, /'js\/keyboard-data\.js'/);
  assert.match(sw, /'js\/keyboard-controller\.js'/);
  assert.match(sw, /'js\/keyboard\.js'/);

  const yml = fs.readFileSync(path.join(ROOT, '.github/workflows/extension.yml'), 'utf8');
  assert.match(yml, /'docs\/js\/keyboard-data\.js'/);
  assert.match(yml, /'docs\/js\/keyboard-controller\.js'/);

  const buildPkg = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');
  assert.match(buildPkg, /engine\/keyboard-data\.js/);
  assert.match(buildPkg, /engine\/keyboard-controller\.js/);

  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  const jsList = manifest.content_scripts[0].js;
  assert.ok(jsList.includes('engine/keyboard-data.js'));
  assert.ok(jsList.includes('engine/keyboard-controller.js'));
  assert.ok(jsList.indexOf('engine/keyboard-data.js') < jsList.indexOf('engine/keyboard-controller.js'));
  assert.ok(jsList.indexOf('engine/keyboard-controller.js') < jsList.indexOf('content.js'));

  const bg = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
  assert.match(bg, /'engine\/keyboard-data\.js'/);
  assert.match(bg, /'engine\/keyboard-controller\.js'/);

  const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
  assert.match(popupHtml, /id="vkb"/);
  assert.ok(popupHtml.indexOf('<script src="engine/keyboard-data.js"></script>') < popupHtml.indexOf('<script src="engine/keyboard-controller.js"></script>'));
  assert.ok(popupHtml.indexOf('<script src="engine/keyboard-controller.js"></script>') < popupHtml.indexOf('<script src="content.js"></script>'));

  const popupJs = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
  assert.match(popupJs, /'vkb'/);
  assert.match(popupJs, /insertIntoTry/);
  assert.doesNotMatch(popupJs, /innerHTML/);

  const indexHtml = fs.readFileSync(path.join(ROOT, 'docs/index.html'), 'utf8');
  assert.match(indexHtml, /id="ime-vkb"/);
  assert.match(indexHtml, /id="vkb"/);
});

test('every combining mark in SYMBOLS_LAYOUT and TRADITIONAL_LAYOUT.shift has a non-empty ariaLabel', () => {
  const COMBINING = /[\u0901-\u0903\u093e-\u094d]/;
  for (const row of SYMBOLS_LAYOUT) {
    for (const key of row) {
      assert.ok(typeof key.ariaLabel === 'string' && key.ariaLabel.trim().length > 0, `expected ariaLabel for symbol ${key.dev}`);
    }
  }
  for (const row of TRADITIONAL_LAYOUT.shift) {
    for (const key of row) {
      if (COMBINING.test(key.dev)) {
        assert.ok(typeof key.ariaLabel === 'string' && key.ariaLabel.trim().length > 0, `expected ariaLabel for combining mark ${key.dev}`);
      }
    }
  }
  for (const m of MATRA_STRIP) {
    assert.ok(typeof m.label === 'string' && m.label.trim().length > 0, `expected label for matra ${m.dev}`);
  }
});

test('mountVirtualKeyboard wires ARIA tabs, roving tabindex, combining-mark aria-labels, Device button, and Escape', async () => {
  class MiniEl {
    constructor(tag) {
      this.tagName = tag.toUpperCase();
      this.attrs = new Map();
      this.listeners = new Map();
      this.children = [];
      this.dataset = {};
      this.hidden = false;
      this.isConnected = true;
      this._cls = new Set();
      this.classList = {
        toggle: (c, f) => {
          const on = f === undefined ? !this._cls.has(c) : !!f;
          if (on) this._cls.add(c); else this._cls.delete(c);
          return on;
        },
        contains: (c) => this._cls.has(c),
      };
    }
    set className(v) { this._cls = new Set(String(v || '').split(/\s+/).filter(Boolean)); }
    get className() { return [...this._cls].join(' '); }
    setAttribute(k, v) {
      const s = String(v);
      this.attrs.set(k, s);
      if (k === 'id') this.id = s;
      if (k === 'class') this.className = s;
      if (k.startsWith('data-')) this.dataset[k.slice(5)] = s;
    }
    getAttribute(k) { return this.attrs.has(k) ? this.attrs.get(k) : null; }
    removeAttribute(k) { this.attrs.delete(k); }
    addEventListener(t, fn) {
      if (!this.listeners.has(t)) this.listeners.set(t, []);
      this.listeners.get(t).push(fn);
    }
    dispatchEvent(ev) {
      if (!ev.target) ev.target = this;
      ev.currentTarget = this;
      for (const fn of (this.listeners.get(ev.type) || [])) fn(ev);
      if (ev.bubbles && this.parentNode && !ev._stopped) this.parentNode.dispatchEvent(ev);
    }
    append(...nodes) {
      for (const n of nodes) {
        if (n == null || n === false) continue;
        if (typeof n === 'string') { this.children.push({ text: n }); continue; }
        n.parentNode = this;
        this.children.push(n);
      }
    }
    replaceChildren(...nodes) { this.children = []; this.append(...nodes); }
    focus() { globalThis.document.activeElement = this; this.dispatchEvent({ type: 'focus', target: this }); }
    querySelectorAll(sel) {
      const out = [];
      const walk = (el) => {
        for (const c of el.children || []) {
          if (!c.tagName) continue;
          if (sel.startsWith('.') ? c.classList.contains(sel.slice(1)) : c.tagName === sel.toUpperCase()) out.push(c);
          walk(c);
        }
      };
      walk(this);
      return out;
    }
    querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  }

  const prevDoc = globalThis.document;
  const prevMatchMedia = globalThis.matchMedia;
  const docListeners = new Map();
  globalThis.document = {
    activeElement: null,
    createElement: (tag) => new MiniEl(tag),
    createElementNS: (_ns, tag) => new MiniEl(tag),
    addEventListener: (t, fn) => {
      if (!docListeners.has(t)) docListeners.set(t, []);
      docListeners.get(t).push(fn);
    },
    removeEventListener: () => {},
  };
  globalThis.matchMedia = () => ({ matches: false });

  try {
    const { mountVirtualKeyboard } = await import('../docs/js/keyboard.js');
    const host = new MiniEl('div');
    const events = [];
    const api = mountVirtualKeyboard(host, {
      onChar: (ch, opts) => events.push(['char', ch, opts]),
      onSpace: (opts) => events.push(['space', opts]),
      onEnter: (opts) => events.push(['enter', opts]),
      onBackspace: (opts) => events.push(['bksp', opts]),
      onClose: (opts) => events.push(['close', opts]),
      onDeviceKeyboard: () => events.push(['device']),
    });

    const tabs = host.querySelectorAll('.vkb-tab');
    const panel = host.querySelector('.vkb-rows');
    assert.equal(tabs.length, 3);
    assert.equal(panel.getAttribute('role'), 'tabpanel');
    assert.ok(panel.id);
    assert.equal(tabs[0].getAttribute('aria-controls'), panel.id);
    assert.equal(tabs[0].getAttribute('tabindex'), '0');
    assert.equal(tabs[1].getAttribute('tabindex'), '-1');
    assert.equal(panel.getAttribute('aria-labelledby'), tabs[0].id);

    // ArrowRight on tab switches to Phonetic and focuses it
    tabs[0].dispatchEvent({ type: 'keydown', key: 'ArrowRight', preventDefault() {}, stopPropagation() {} });
    assert.equal(api.getState().tab, 'phonetic');
    assert.equal(tabs[1].getAttribute('aria-selected'), 'true');
    assert.equal(tabs[1].getAttribute('tabindex'), '0');
    assert.equal(tabs[0].getAttribute('tabindex'), '-1');
    assert.equal(panel.getAttribute('aria-labelledby'), tabs[1].id);
    assert.equal(globalThis.document.activeElement, tabs[1]);

    // End switches to Symbols; every key has non-empty aria-label
    tabs[1].dispatchEvent({ type: 'keydown', key: 'End', preventDefault() {}, stopPropagation() {} });
    assert.equal(api.getState().tab, 'symbols');
    const symKeys = host.querySelectorAll('.vkb-key');
    assert.ok(symKeys.length > 0);
    assert.equal(symKeys[0].getAttribute('tabindex'), '0');
    assert.equal(symKeys[1].getAttribute('tabindex'), '-1');
    for (const k of symKeys) {
      assert.ok(k.getAttribute('aria-label')?.trim(), `missing aria-label on ${k.dataset.dev}`);
    }

    // Home returns to Traditional
    tabs[2].dispatchEvent({ type: 'keydown', key: 'Home', preventDefault() {}, stopPropagation() {} });
    assert.equal(api.getState().tab, 'traditional');

    // Device keyboard button fires callback and is focusable (no tabindex="-1")
    const deviceBtn = host.querySelector('.vkb-device');
    assert.ok(deviceBtn);
    assert.equal(deviceBtn.getAttribute('tabindex'), null);
    deviceBtn.dispatchEvent({ type: 'click', detail: 1 });
    assert.deepEqual(events[events.length - 1], ['device']);

    // Close and action buttons are focusable (no tabindex="-1")
    assert.equal(host.querySelector('.vkb-close').getAttribute('tabindex'), null);
    for (const act of host.querySelectorAll('.vkb-act')) {
      assert.equal(act.getAttribute('tabindex'), null);
    }

    // Escape closes panel with restoreFocus: true
    host.dispatchEvent({ type: 'keydown', key: 'Escape', preventDefault() {}, stopPropagation() {} });
    assert.deepEqual(events[events.length - 1], ['close', { restoreFocus: true }]);
  } finally {
    globalThis.document = prevDoc;
    globalThis.matchMedia = prevMatchMedia;
  }
});
