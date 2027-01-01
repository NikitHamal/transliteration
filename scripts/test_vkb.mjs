import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import * as guardMod from '../docs/js/guard.js';
import {
  VKB_TABS,
  MATRA_STRIP,
  TRADITIONAL_LAYOUT,
  PHONETIC_LAYOUT,
  SYMBOLS_LAYOUT,
} from '../docs/js/keyboard-data.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const contentJs = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
const bgJs = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
const kbdCtrlSrc = fs.readFileSync(path.join(ROOT, 'docs/js/keyboard-controller.js'), 'utf8').replace(/^export\s+/gm, '');
const kbdCtrlClassic = `(() => {\n${kbdCtrlSrc.trimEnd()}\nglobalThis.__tlmKeyboardController = { createKeyboardController, keyAriaLabel, keyTitle };\n})();\n`;

const VKB_DATA = { VKB_TABS, MATRA_STRIP, TRADITIONAL_LAYOUT, PHONETIC_LAYOUT, SYMBOLS_LAYOUT };

/* ---------- Minimal DOM & Shadow DOM simulator ---------- */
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

function parseSimpleHtml(html) {
  const root = new MockElement('fragment');
  const stack = [root];
  const cleaned = html.replace(/<style>[\s\S]*?<\/style>/g, '');
  const tokenRe = /<\/([a-z0-9-]+)>|<([a-z0-9-]+)([^>]*)>|([^<]+)/gi;
  let m;
  while ((m = tokenRe.exec(cleaned))) {
    if (m[1]) {
      if (stack.length > 1) stack.pop();
    } else if (m[2]) {
      const tag = m[2].toLowerCase();
      const el = new MockElement(tag);
      const attrs = m[3] || '';
      const attrRe = /([a-z0-9:-]+)(?:="([^"]*)")?/gi;
      let am;
      while ((am = attrRe.exec(attrs))) {
        const k = am[1];
        const v = am[2] !== undefined ? am[2] : '';
        if (k === '/') continue;
        el.setAttribute(k, v);
      }
      stack[stack.length - 1].appendChild(el);
      if (!attrs.trim().endsWith('/')) stack.push(el);
    } else if (m[4]) {
      const txt = m[4];
      if (txt.trim()) stack[stack.length - 1].appendChild(new MockText(txt));
    }
  }
  return root.childNodes.slice();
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
    this.style = {
      cssText: '',
      setProperty(k, v) { this[k] = v; },
    };
    this.hidden = false;
    this.disabled = false;
    this.readOnly = false;
    this.isContentEditable = false;
    this.offsetWidth = 456;
    this.offsetHeight = 220;
    this._rect = { left: 800, top: 500, width: 456, height: 220 };
    this._capturedPointers = new Set();
    this.capturedLog = [];
    this.releasedLog = [];
  }
  get className() { return this._className; }
  set className(v) { this.classList._setFromString(v); }
  get textContent() { return this.childNodes.map((c) => c.textContent).join(''); }
  set textContent(v) {
    for (const c of this.childNodes) { c.parentNode = null; c._setConnected(false); }
    this.childNodes.length = 0;
    const s = v == null ? '' : String(v);
    if (s) this.appendChild(new MockText(s));
  }
  set innerHTML(html) {
    for (const c of this.childNodes) { c.parentNode = null; c._setConnected(false); }
    this.childNodes.length = 0;
    for (const n of parseSimpleHtml(String(html || ''))) this.appendChild(n);
  }
  setAttribute(k, v) {
    const s = String(v);
    this._attrs.set(k, s);
    if (k === 'class') this.className = s;
    if (k.startsWith('data-')) this.dataset[k.slice(5)] = s;
    if (k === 'title') this.title = s;
    if (k === 'tabindex') this.tabIndex = Number(s);
  }
  getAttribute(k) { return this._attrs.has(k) ? this._attrs.get(k) : null; }
  addEventListener(type, fn) { if (!this._listeners.has(type)) this._listeners.set(type, []); this._listeners.get(type).push(fn); }
  removeEventListener(type, fn) { const a = this._listeners.get(type); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } }
  dispatchEvent(ev) {
    if (!ev.target) ev.target = this;
    let cur = this;
    while (cur && cur.nodeType === 1) {
      for (const fn of (cur._listeners.get(ev.type) || []).slice()) fn(ev);
      if (!ev.bubbles) break;
      cur = cur.parentNode;
    }
    return !ev.defaultPrevented;
  }
  focus() {
    if (this._ownerDoc) this._ownerDoc.activeElement = this;
  }
  getBoundingClientRect() {
    const left = this.style.left ? parseFloat(this.style.left) : this._rect.left;
    const top = this.style.top ? parseFloat(this.style.top) : this._rect.top;
    return { left, top, width: this.offsetWidth, height: this.offsetHeight, right: left + this.offsetWidth, bottom: top + this.offsetHeight };
  }
  setPointerCapture(id) { this._capturedPointers.add(id); this.capturedLog.push(id); }
  releasePointerCapture(id) { this._capturedPointers.delete(id); this.releasedLog.push(id); }
  hasPointerCapture(id) { return this._capturedPointers.has(id); }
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
  attachShadow({ mode = 'open' } = {}) {
    const sr = new MockElement('shadow-root');
    sr.mode = mode;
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
  setRangeText(text, start = this.selectionStart, end = this.selectionEnd) {
    this.value = this.value.slice(0, start) + text + this.value.slice(end);
    const next = start + text.length;
    this.selectionStart = next;
    this.selectionEnd = next;
  }
}

class MockTextArea extends MockInput {
  constructor() { super('textarea'); }
}

class MockEvent {
  constructor(type, init = {}) {
    this.type = type;
    this.bubbles = !!init.bubbles;
    this.cancelable = !!init.cancelable;
    this.defaultPrevented = false;
    Object.assign(this, init);
  }
  preventDefault() { this.defaultPrevented = true; }
  stopImmediatePropagation() {}
}

function createTabEnv({
  hostname = 'example.com',
  pathname = '/',
  initialStorage = {},
  innerWidth = 1280,
  innerHeight = 800,
} = {}) {
  const storage = {
    enabled: true,
    lang: 'ne',
    danda: true,
    bar: true,
    vkb: true,
    disabledHosts: [],
    pref: {},
    enWords: {},
    ...initialStorage,
  };
  const storageWrites = [];
  const storageListeners = [];
  const bgMessageListeners = [];
  const frames = new Map(); // frameId -> { onMessageListeners, ... }

  const bgChrome = {
    runtime: {
      getContexts: async () => [],
      sendMessage: async () => ({ ready: true }),
      onMessage: { addListener: (fn) => bgMessageListeners.push(fn) },
      onInstalled: { addListener: () => {} },
      onStartup: { addListener: () => {} },
    },
    offscreen: { createDocument: async () => {}, closeDocument: async () => {} },
    storage: {
      local: {
        get: async () => ({ ...storage }),
        set: async (patch) => { Object.assign(storage, patch); },
      },
    },
    action: { setBadgeText: async () => {}, setBadgeBackgroundColor: async () => {}, setTitle: async () => {} },
    commands: { onCommand: { addListener: () => {} } },
    contextMenus: { removeAll: async () => {}, create: () => {}, onClicked: { addListener: () => {} } },
    tabs: {
      query: async () => [],
      sendMessage: async (_tabId, msg, opts) => {
        const fid = opts && typeof opts.frameId === 'number' ? opts.frameId : 0;
        const target = frames.get(fid);
        if (!target || target.detached) {
          throw new Error('Could not establish connection. Receiving end does not exist.');
        }
        return target.deliverRuntimeMessage(msg);
      },
    },
    scripting: { executeScript: async () => [] },
  };

  vm.runInNewContext(bgJs, { chrome: bgChrome, self: {}, setTimeout, clearTimeout, Date, Promise, Error, String }, { filename: 'extension/background.js' });

  function sendToBackground(msg, sender) {
    return new Promise((resolve) => {
      let responded = false;
      const done = (val) => { if (!responded) { responded = true; resolve(val); } };
      for (const fn of bgMessageListeners) {
        const keepOpen = fn(msg, sender, done);
        if (keepOpen) return;
      }
      if (!responded) resolve(undefined);
    });
  }

  function mountFrame(frameId, frameOpts = {}) {
    const winListeners = new Map();
    const runtimeListeners = [];
    const toasts = [];
    const docRoot = new MockElement('html');
    docRoot.isConnected = true;
    const body = new MockElement('body');
    docRoot.appendChild(body);
    let vkbShadow = null;

    const frameChrome = {
      runtime: {
        id: 'ext-id',
        lastError: null,
        sendMessage: (msg, cb) => {
          sendToBackground(msg, { tab: { id: 1 }, frameId }).then((res) => {
            if (cb) cb(res);
          });
        },
        onMessage: { addListener: (fn) => runtimeListeners.push(fn) },
      },
      storage: {
        local: {
          get: async () => ({ ...storage }),
          set: async (patch) => {
            storageWrites.push(structuredClone(patch));
            Object.assign(storage, patch);
            for (const fn of storageListeners) fn();
          },
        },
        onChanged: { addListener: (fn) => storageListeners.push(fn) },
      },
    };

    const doc = {
      documentElement: docRoot,
      body,
      activeElement: null,
      hasFocus: () => true,
      addEventListener: () => {},
      removeEventListener: () => {},
      execCommand: () => false,
      createElement: (tag) => {
        const el = tag === 'textarea' ? new MockTextArea() : tag === 'input' ? new MockInput('input') : new MockElement(tag);
        el._ownerDoc = doc;
        const origAttach = el.attachShadow.bind(el);
        el.attachShadow = (init) => {
          const sr = origAttach(init);
          const origSetter = Object.getOwnPropertyDescriptor(MockElement.prototype, 'innerHTML').set;
          Object.defineProperty(sr, 'innerHTML', {
            set(html) {
              origSetter.call(this, html);
              const tEl = this.querySelector('.t');
              if (tEl) {
                const origAdd = tEl.classList.add.bind(tEl.classList);
                tEl.classList.add = (...cls) => {
                  origAdd(...cls);
                  if (cls.includes('on')) toasts.push(tEl.textContent);
                };
              }
              if (this.querySelector('.vkb')) vkbShadow = this;
            },
          });
          return sr;
        };
        return el;
      },
      createTextNode: (t) => new MockText(t),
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
      innerWidth: frameOpts.innerWidth ?? innerWidth,
      innerHeight: frameOpts.innerHeight ?? innerHeight,
      location: {
        protocol: 'https:',
        hostname: frameOpts.hostname ?? hostname,
        pathname: frameOpts.pathname ?? pathname,
      },
      Element: MockElement,
      HTMLInputElement: MockInput,
      HTMLTextAreaElement: MockTextArea,
      InputEvent: MockEvent,
      KeyboardEvent: MockEvent,
      ClipboardEvent: MockEvent,
      chrome: frameChrome,
      __tlmGuard: {
        spanBefore: guardMod.spanBefore,
        isGuardedSpan: guardMod.isGuardedSpan,
        isSchemePrefix: guardMod.isSchemePrefix,
        isWwwPrefix: guardMod.isWwwPrefix,
      },
      __tlmKeyboardData: VKB_DATA,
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
      document: doc,
    };
    sandbox.window = sandbox;
    sandbox.top = frameId === 0 ? sandbox : {};
    sandbox.globalThis = sandbox;

    vm.runInNewContext(kbdCtrlClassic, sandbox, { filename: `extension/engine/keyboard-controller.js#frame-${frameId}` });
    vm.runInContext(contentJs, vm.createContext(sandbox), { filename: `extension/content.js#frame-${frameId}` });

    const frameHandle = {
      frameId,
      detached: false,
      sandbox,
      doc,
      body,
      toasts,
      getVkbShadow: () => vkbShadow,
      deliverRuntimeMessage: (msg) => new Promise((resolve) => {
        let responded = false;
        const done = (val) => { if (!responded) { responded = true; resolve(val); } };
        for (const fn of runtimeListeners) fn(msg, {}, done);
        if (!responded) resolve(undefined);
      }),
      dispatchWinEvent: (type, ev) => {
        const event = ev instanceof MockEvent ? ev : new MockEvent(type, ev);
        for (const fn of (winListeners.get(type) || []).slice()) fn(event);
        return event;
      },
      focusEditable: (el) => {
        el._ownerDoc = doc;
        el.focus();
        frameHandle.dispatchWinEvent('focusin', {
          target: el,
          composedPath: () => [el, body, docRoot],
        });
      },
      detach: () => { frameHandle.detached = true; },
      dispose: () => sandbox.__tlmKeyboard?.dispose(),
    };
    frames.set(frameId, frameHandle);
    return frameHandle;
  }

  return {
    storage,
    storageWrites,
    mountFrame,
    setStorage: async (patch) => {
      Object.assign(storage, patch);
      for (const fn of storageListeners) fn();
      for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
    },
    flush: async () => { for (let i = 0; i < 10; i++) await new Promise((r) => setImmediate(r)); },
  };
}

function clickButton(btn) {
  btn.dispatchEvent(new MockEvent('click', { bubbles: true, cancelable: true, target: btn }));
}

/* ---------- Tests ---------- */

test('virtual keyboard routes insert, matra, space, enter, and backspace into a focused subframe', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true } });
  const top = env.mountFrame(0);
  const sub = env.mountFrame(7, { hostname: 'embed.example.org' });
  await env.flush();

  const ta = new MockTextArea();
  sub.body.appendChild(ta);
  sub.focusEditable(ta);
  await env.flush();

  // Subframe must NOT mount a duplicate floating keyboard
  assert.equal(sub.getVkbShadow(), null, 'subframe must not render floating VKB');

  const sr = top.getVkbShadow();
  assert.ok(sr, 'top frame must render floating VKB');

  // Click a character key ('क'), a matra ('ा'), Space, Enter, and Backspace
  const keyKa = sr.querySelectorAll('.k').find((b) => b.dataset.dev === 'क');
  const matraAa = sr.querySelectorAll('.m').find((b) => b.dataset.dev === 'ा');
  const spaceBtn = sr.querySelectorAll('.a').find((b) => b.dataset.act === 'space');
  const enterBtn = sr.querySelectorAll('.a').find((b) => b.dataset.act === 'enter');
  const bkspBtn = sr.querySelectorAll('.a').find((b) => b.dataset.act === 'bksp');

  clickButton(keyKa);
  await env.flush();
  assert.equal(ta.value, 'क');

  clickButton(matraAa);
  await env.flush();
  assert.equal(ta.value, 'का');

  clickButton(spaceBtn);
  await env.flush();
  assert.equal(ta.value, 'का ');

  clickButton(bkspBtn);
  await env.flush();
  assert.equal(ta.value, 'का');

  clickButton(enterBtn);
  await env.flush();
  // Textarea enter calls execCommand('insertParagraph') -> fallback execInsert('\n') or valueFallback via pressEnter
  // In MockTextArea, pressEnter dispatches keydown Enter; verify no error & no unfocused toast
  assert.equal(top.toasts.length, 0);

  top.dispose();
  sub.dispose();
});

test('stale or detached target iframe clears frame ID and shows unfocused-field toast without throwing', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true } });
  const top = env.mountFrame(0);
  const sub = env.mountFrame(12);
  await env.flush();

  const input = new MockInput('input');
  sub.body.appendChild(input);
  sub.focusEditable(input);
  await env.flush();

  // Detach/navigate subframe away before key click
  sub.detach();

  const sr = top.getVkbShadow();
  const keyKa = sr.querySelectorAll('.k').find((b) => b.dataset.dev === 'क');
  clickButton(keyKa);
  await env.flush();

  assert.equal(top.toasts.length, 1);
  assert.match(top.toasts[0], /click a text field/i);

  // Subsequent click with no focus still shows hint cleanly without trying stale frame
  clickButton(keyKa);
  await env.flush();
  assert.equal(top.toasts.length, 2);

  top.dispose();
  sub.dispose();
});

test('clicking a key on an unfocused page displays the unfocused-field hint toast', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true } });
  const top = env.mountFrame(0);
  await env.flush();

  const sr = top.getVkbShadow();
  const keyKa = sr.querySelectorAll('.k').find((b) => b.dataset.dev === 'क');
  clickButton(keyKa);
  await env.flush();

  assert.equal(top.toasts.length, 1);
  assert.match(top.toasts[0], /click a text field/i);

  top.dispose();
});

test('Google Docs document suppresses floating virtual keyboard and shows DOCS_CANVAS_MSG once', async () => {
  const env = createTabEnv({
    hostname: 'docs.google.com',
    pathname: '/document/d/1abc/edit',
    initialStorage: { vkb: true },
  });
  const top = env.mountFrame(0);
  await env.flush();

  assert.equal(top.getVkbShadow(), null, 'floating keyboard must not be mounted on Google Docs');
  assert.equal(top.toasts.length, 1);
  assert.match(top.toasts[0], /Google Docs canvas/i);
  assert.match(top.toasts[0], /popup scratchpad/i);

  // Triggering storage reload again must NOT duplicate the notice
  await env.setStorage({ lang: 'hi' });
  assert.equal(top.toasts.length, 1);

  top.dispose();
});

test('vkbTab and clamped vkbPos persist in chrome.storage.local across reloads and window resize', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true }, innerWidth: 1280, innerHeight: 800 });
  const top1 = env.mountFrame(0);
  await env.flush();

  const sr1 = top1.getVkbShadow();
  const phoneticTab = sr1.querySelectorAll('.tab').find((b) => b.dataset.tab === 'phonetic');
  clickButton(phoneticTab);
  await env.flush();
  assert.equal(env.storage.vkbTab, 'phonetic');

  // Drag panel using Pointer Events (touch)
  const panel1 = sr1.querySelector('.vkb');
  const hdr1 = sr1.querySelector('.hdr');
  panel1._rect = { left: 600, top: 400, width: 456, height: 220 };
  const downEv = new MockEvent('pointerdown', { bubbles: true, cancelable: true, pointerId: 3, pointerType: 'touch', clientX: 650, clientY: 420, target: hdr1 });
  hdr1.dispatchEvent(downEv);
  assert.equal(downEv.defaultPrevented, true);
  assert.deepEqual(hdr1.capturedLog, [3]);

  top1.dispatchWinEvent('pointermove', { pointerId: 3, pointerType: 'touch', clientX: 1100, clientY: 700 });
  top1.dispatchWinEvent('pointerup', { pointerId: 3, pointerType: 'touch', clientX: 1100, clientY: 700 });
  await env.flush();

  assert.deepEqual(hdr1.releasedLog, [3]);
  assert.ok(env.storage.vkbPos, 'vkbPos should be persisted after drag');
  assert.ok(env.storage.vkbPos.x <= 1280 - 456 - 8);
  assert.ok(env.storage.vkbPos.y <= 800 - 220 - 8);
  top1.dispose();

  // Simulate reload on a smaller viewport (600x400): saved tab and clamped position are restored
  const top2 = env.mountFrame(0, { innerWidth: 600, innerHeight: 400 });
  await env.flush();
  const sr2 = top2.getVkbShadow();
  const panel2 = sr2.querySelector('.vkb');
  const activeTab = sr2.querySelectorAll('.tab').find((b) => b.getAttribute('aria-selected') === 'true');
  assert.equal(activeTab.dataset.tab, 'phonetic');
  assert.equal(parseFloat(panel2.style.left), 600 - 456 - 8);
  assert.equal(parseFloat(panel2.style.top), 400 - 220 - 8);

  // Window resize further clamps panel
  top2.sandbox.innerWidth = 500;
  top2.sandbox.innerHeight = 300;
  top2.dispatchWinEvent('resize', {});
  assert.equal(parseFloat(panel2.style.left), 500 - 456 - 8);
  assert.equal(parseFloat(panel2.style.top), 300 - 220 - 8);

  top2.dispose();
});

test('minimize collapses panel to restore pill per-tab without changing chrome.storage.local.vkb; close disables globally', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true } });
  const top = env.mountFrame(0);
  await env.flush();

  const sr = top.getVkbShadow();
  const panel = sr.querySelector('.vkb');
  const pill = sr.querySelector('.pill');
  const minBtn = sr.querySelector('.min');
  const closeBtn = sr.querySelector('.x');

  assert.equal(panel.classList.contains('show'), true);
  assert.equal(pill.classList.contains('show'), false);

  // Minimize: hides panel, shows pill, does NOT write to storage
  env.storageWrites.length = 0;
  clickButton(minBtn);
  await env.flush();
  assert.equal(panel.classList.contains('show'), false);
  assert.equal(pill.classList.contains('show'), true);
  assert.equal(env.storage.vkb, true);
  assert.equal(env.storageWrites.length, 0, 'minimize must not mutate chrome.storage.local');

  // Restore via pill
  clickButton(pill);
  await env.flush();
  assert.equal(panel.classList.contains('show'), true);
  assert.equal(pill.classList.contains('show'), false);

  // Close: disables globally in chrome.storage.local
  clickButton(closeBtn);
  await env.flush();
  assert.equal(panel.classList.contains('show'), false);
  assert.equal(pill.classList.contains('show'), false);
  assert.equal(env.storage.vkb, false);

  top.dispose();
});

test('shadow DOM ARIA attributes and Hinglish/Nepali header labels match web app parity', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true, lang: 'ne' } });
  const top = env.mountFrame(0);
  await env.flush();

  const sr = top.getVkbShadow();
  const tabsEl = sr.querySelector('.tabs');
  const tabBtns = sr.querySelectorAll('.tab');
  const matrasEl = sr.querySelector('.matras');
  const matraBtns = sr.querySelectorAll('.m');
  const rowsEl = sr.querySelector('.rows');
  const grip = sr.querySelector('.grip');
  const pill = sr.querySelector('.pill');

  assert.equal(tabsEl.getAttribute('role'), 'tablist');
  assert.equal(tabsEl.getAttribute('aria-label'), 'Keyboard layout');
  assert.equal(tabBtns.length, VKB_TABS.length);
  for (const b of tabBtns) {
    assert.equal(b.getAttribute('role'), 'tab');
    assert.ok(b.getAttribute('aria-selected') === 'true' || b.getAttribute('aria-selected') === 'false');
  }

  assert.equal(matrasEl.getAttribute('role'), 'group');
  assert.equal(matrasEl.getAttribute('aria-label'), 'Matras and marks');
  assert.equal(matraBtns.length, MATRA_STRIP.length);
  for (let i = 0; i < MATRA_STRIP.length; i++) {
    assert.equal(matraBtns[i].getAttribute('aria-label'), MATRA_STRIP[i].label);
  }

  assert.equal(rowsEl.getAttribute('role'), 'tabpanel');
  assert.ok(rowsEl.id, 'tabpanel must have an id');
  assert.equal(rowsEl.getAttribute('aria-labelledby'), tabBtns[0].id);
  for (const b of tabBtns) {
    assert.ok(b.id, 'tab button must have an id');
    assert.equal(b.getAttribute('aria-controls'), rowsEl.id);
    assert.equal(b.getAttribute('tabindex'), '-1');
  }
  assert.equal(grip.textContent, '⋮⋮ नेपाली');
  assert.equal(pill.textContent, '⌨ नेपाली');

  // Switch language to Hinglish ('hi') -> grip & pill update immediately
  await env.setStorage({ lang: 'hi' });
  assert.equal(grip.textContent, '⋮⋮ हिन्दी');
  assert.equal(pill.textContent, '⌨ हिन्दी');

  top.dispose();
});

test('extension Shadow DOM exposes all ariaLabel entries, aria-hidden spans, and identical tab/shift transitions', async () => {
  const env = createTabEnv({ initialStorage: { vkb: true, lang: 'ne' } });
  const top = env.mountFrame(0);
  await env.flush();

  const sr = top.getVkbShadow();
  const tabBtns = sr.querySelectorAll('.tab');
  const matrasEl = sr.querySelector('.matras');
  const rowsEl = sr.querySelector('.rows');
  const shiftBtn = sr.querySelector('.sh');

  // Traditional (base): matras visible, shift visible & unpressed
  assert.equal(matrasEl.hidden, false);
  assert.equal(shiftBtn.hidden, false);
  assert.equal(shiftBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(rowsEl.getAttribute('aria-labelledby'), tabBtns[0].id);

  // Toggle Shift on Traditional -> verifies all 6 ariaLabel entries in TRADITIONAL_LAYOUT.shift
  clickButton(shiftBtn);
  await env.flush();
  assert.equal(shiftBtn.getAttribute('aria-pressed'), 'true');
  assert.equal(shiftBtn.classList.contains('on'), true);

  const expectedTradShiftAria = TRADITIONAL_LAYOUT.shift.flat().filter((k) => k.ariaLabel);
  const tradShiftKeys = sr.querySelectorAll('.k');
  for (const k of expectedTradShiftAria) {
    const btn = tradShiftKeys.find((b) => b.dataset.dev === k.dev);
    assert.ok(btn, `expected shift key ${k.dev} in Shadow DOM`);
    assert.equal(btn.getAttribute('aria-label'), k.ariaLabel);
    assert.equal(btn.getAttribute('title'), `${k.dev} — ${k.ariaLabel}`);
    assert.equal(btn.getAttribute('tabindex'), '-1');
    const devSpan = btn.querySelector('.d');
    const hintSpan = btn.querySelector('.h');
    assert.equal(devSpan.getAttribute('aria-hidden'), 'true');
    if (k.hint) assert.equal(hintSpan.getAttribute('aria-hidden'), 'true');
  }

  // Switch to Phonetic: matras visible, shift hidden, aria-labelledby updates
  clickButton(tabBtns[1]);
  await env.flush();
  assert.equal(tabBtns[1].getAttribute('aria-selected'), 'true');
  assert.equal(rowsEl.getAttribute('aria-labelledby'), tabBtns[1].id);
  assert.equal(matrasEl.hidden, false);
  assert.equal(shiftBtn.hidden, true);

  // Switch to Matras & Symbols: matras hidden, shift hidden, all 30 SYMBOLS_LAYOUT ariaLabel entries present
  clickButton(tabBtns[2]);
  await env.flush();
  assert.equal(tabBtns[2].getAttribute('aria-selected'), 'true');
  assert.equal(rowsEl.getAttribute('aria-labelledby'), tabBtns[2].id);
  assert.equal(matrasEl.hidden, true);
  assert.equal(shiftBtn.hidden, true);

  const expectedSymbolsAria = SYMBOLS_LAYOUT.flat().filter((k) => k.ariaLabel);
  assert.equal(expectedTradShiftAria.length + expectedSymbolsAria.length, 37, 'expected all 37 ariaLabel entries in keyboard-data.js');
  const symKeys = sr.querySelectorAll('.k');
  for (const k of expectedSymbolsAria) {
    const btn = symKeys.find((b) => b.dataset.dev === k.dev);
    assert.ok(btn, `expected symbol key ${k.dev} in Shadow DOM`);
    assert.equal(btn.getAttribute('aria-label'), k.ariaLabel);
    assert.equal(btn.getAttribute('title'), `${k.dev} — ${k.ariaLabel}`);
    assert.equal(btn.getAttribute('tabindex'), '-1');
    assert.equal(btn.querySelector('.d').getAttribute('aria-hidden'), 'true');
    if (k.hint) assert.equal(btn.querySelector('.h').getAttribute('aria-hidden'), 'true');
  }

  top.dispose();
});
