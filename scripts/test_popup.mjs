import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { VOWELS, CONSONANTS, SPECIALS } from '../docs/js/cheatsheet-data.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const popupSource = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');

function makeEl(id = '', tag = 'div') {
  const listeners = new Map();
  const classes = new Set();
  const attrs = new Map();
  return {
    id,
    tagName: tag.toUpperCase(),
    className: '',
    textContent: '',
    checked: false,
    disabled: false,
    hidden: false,
    dataset: {},
    children: [],
    classList: {
      add: (c) => classes.add(c),
      remove: (c) => classes.delete(c),
      toggle: (c, force) => (force === undefined ? (classes.has(c) ? classes.delete(c) : classes.add(c)) : (force ? classes.add(c) : classes.delete(c))),
      contains: (c) => classes.has(c),
    },
    setAttribute: (k, v) => attrs.set(k, String(v)),
    getAttribute: (k) => attrs.get(k) ?? null,
    append: (...nodes) => { for (const n of nodes) if (n) attrs.set('__appended', '1'); },
    appendChild: (n) => n,
    replaceChildren: (...nodes) => nodes,
    addEventListener: (ev, fn) => {
      if (!listeners.has(ev)) listeners.set(ev, []);
      listeners.get(ev).push(fn);
    },
    dispatch: async (ev) => {
      for (const fn of listeners.get(ev) || []) await fn({ target: this });
    },
    focus: () => {},
  };
}

async function runPopupHarness({ tabUrl = 'https://example.com/page', allowFileAccess = false, storage = {} } = {}) {
  const ids = [
    'g-vowels', 'g-consonants', 'g-specials', 'ver', 'learned', 'forget', 'undo',
    'enabled', 'danda', 'chatKeep', 'bar', 'siteRow', 'siteStatusRow', 'siteStatusTitle',
    'siteStatusDetail', 'host', 'siteoff', 'mark', 'title', 'tryLabel', 'dandaHint',
    'toggleKey', 'try', 'dot', 'stat', 'diag', 'why', 'retry',
    'openShortcuts', 'scratchpadPaused', 'resumeTyping',
  ];
  const elements = new Map(ids.map((id) => [id, makeEl(id)]));
  elements.get('siteStatusRow').hidden = true;
  elements.get('undo').hidden = true;
  elements.get('scratchpadPaused').hidden = true;

  const langButtons = [
    Object.assign(makeEl('', 'button'), { dataset: { v: 'ne' } }),
    Object.assign(makeEl('', 'button'), { dataset: { v: 'hi' } }),
  ];

  const store = { ...storage };
  const setCalls = [];
  const badgeCalls = [];
  const sentMessages = [];
  const openedUrls = [];

  const document = {
    title: '',
    getElementById: (id) => {
      if (!elements.has(id)) elements.set(id, makeEl(id));
      return elements.get(id);
    },
    createElement: (tag) => makeEl('', tag),
    createTextNode: (t) => ({ textContent: t }),
    querySelectorAll: (sel) => (sel === '#lang button' ? langButtons : []),
  };

  const chrome = {
    runtime: {
      lastError: null,
      getManifest: () => ({ version: '1.0.0' }),
      sendMessage: (msg, cb) => {
        sentMessages.push(structuredClone(msg));
        if (cb) cb(msg.t === 'tlm:ping' ? { ready: true } : { ok: true });
      },
    },
    storage: {
      local: {
        get: async () => ({ ...store }),
        set: async (patch) => {
          Object.assign(store, patch);
          setCalls.push(structuredClone(patch));
        },
      },
    },
    tabs: {
      query: async () => (tabUrl === null ? [] : [{ id: 1, url: tabUrl }]),
      create: (opts) => { openedUrls.push(opts.url); },
    },
    extension: {
      isAllowedFileSchemeAccess: (cb) => cb(allowFileAccess),
    },
    commands: {
      getAll: (cb) => cb([{ name: 'toggle-keyboard', shortcut: 'Alt+Shift+K' }]),
    },
    action: {
      setBadgeText: (arg) => badgeCalls.push(arg),
    },
  };

  const transformed = popupSource
    .replace(/^import\s+\{[^}]+\}\s+from\s+['"][^'"]+['"];\s*/m, '')
    .replace(/\bexport\s+function\s+/g, 'function ')
    + '\nglobalThis.__classifyTabUrl = classifyTabUrl;\n';

  const sandbox = {
    VOWELS,
    CONSONANTS,
    SPECIALS,
    document,
    chrome,
    URL,
    Set,
    Promise,
    Object,
    Array,
    String,
    setTimeout: () => 0,
    clearTimeout: () => {},
  };
  sandbox.globalThis = sandbox;

  vm.runInNewContext(transformed, sandbox, { filename: 'extension/popup.js' });
  // Wait for async IIFE in popup.js to settle
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  return {
    classifyTabUrl: sandbox.__classifyTabUrl,
    elements,
    store,
    setCalls,
    badgeCalls,
    sentMessages,
    openedUrls,
  };
}

test('classifyTabUrl flags all restricted schemes', async () => {
  const { classifyTabUrl } = await runPopupHarness();
  const cases = [
    ['chrome://extensions', /chrome:\/\//i],
    ['chrome://settings/passwords', /chrome:\/\//i],
    ['edge://extensions', /edge:\/\//i],
    ['brave://settings', /brave:\/\//i],
    ['about:blank', /blocks extensions/i],
    ['chrome-extension://abcdefghijklmnop/popup.html', /extension pages/i],
    ['devtools://devtools/bundled/inspector.html', /blocks extensions/i],
    ['view-source:https://example.com/', /blocks extensions/i],
  ];

  for (const [url, pattern] of cases) {
    const res = classifyTabUrl(url);
    assert.equal(res.restricted, true, `expected restricted for ${url}`);
    assert.equal(res.host, '', `host must be empty for ${url}`);
    assert.equal(res.title, 'Unavailable on this page');
    assert.match(res.detail, pattern, `detail for ${url}`);
  }
});

test('classifyTabUrl flags Chrome Web Store hosts, PDF tabs, inaccessible file URLs, and missing URLs', async () => {
  const { classifyTabUrl } = await runPopupHarness();

  // Chrome Web Store
  for (const url of [
    'https://chromewebstore.google.com/detail/example/abc',
    'https://chrome.google.com/webstore/category/extensions',
    'https://chrome.google.com/webstore',
  ]) {
    const res = classifyTabUrl(url);
    assert.equal(res.restricted, true, `expected restricted for ${url}`);
    assert.equal(res.reason, 'webstore');
    assert.match(res.detail, /Chrome Web Store/i);
  }

  // Non-webstore chrome.google.com page is allowed
  const chromeHome = classifyTabUrl('https://chrome.google.com/intl/en/chrome/');
  assert.equal(chromeHome.restricted, false);
  assert.equal(chromeHome.host, 'chrome.google.com');

  // PDF tabs
  for (const url of [
    'https://example.com/report.pdf',
    'https://example.com/DOCS/GUIDE.PDF?download=1#page=2',
    'file:///Users/test/paper.pdf',
  ]) {
    const res = classifyTabUrl(url, { allowFileAccess: true });
    assert.equal(res.restricted, true, `expected restricted for ${url}`);
    assert.equal(res.reason, 'pdf');
    assert.match(res.detail, /PDF/i);
  }

  // Inaccessible file:// URL
  const fileBlocked = classifyTabUrl('file:///Users/test/notes.html', { allowFileAccess: false });
  assert.equal(fileBlocked.restricted, true);
  assert.equal(fileBlocked.reason, 'file');
  assert.match(fileBlocked.detail, /Allow access to file URLs/i);
  assert.match(fileBlocked.detail, /extension settings/i);

  // Accessible file:// HTML URL
  const fileAllowed = classifyTabUrl('file:///Users/test/notes.html', { allowFileAccess: true });
  assert.equal(fileAllowed.restricted, false);
  assert.equal(fileAllowed.host, '');

  // Missing / unparseable URLs
  for (const bad of ['', undefined, null, 'not a url']) {
    const res = classifyTabUrl(bad);
    assert.equal(res.restricted, true);
    assert.equal(res.host, '');
  }
});

test('classifyTabUrl allows standard http and https websites', async () => {
  const { classifyTabUrl } = await runPopupHarness();
  for (const [url, expectedHost] of [
    ['https://example.com/path?a=1', 'example.com'],
    ['http://localhost:3000/editor', 'localhost'],
    ['https://docs.google.com/document/d/123', 'docs.google.com'],
    ['https://example.com/my.pdf.html', 'example.com'],
  ]) {
    const res = classifyTabUrl(url);
    assert.equal(res.restricted, false, `expected allowed for ${url}`);
    assert.equal(res.host, expectedHost);
  }
});

test('popup on chrome://extensions hides site toggle and renders inline restricted status', async () => {
  const { elements } = await runPopupHarness({ tabUrl: 'chrome://extensions' });
  assert.equal(elements.get('siteRow').hidden, true);
  assert.equal(elements.get('siteStatusRow').hidden, false);
  assert.equal(elements.get('siteStatusTitle').textContent, 'Unavailable on this page');
  assert.match(elements.get('siteStatusDetail').textContent, /chrome:\/\//i);
  assert.notEqual(elements.get('host').textContent, 'extensions');
  assert.equal(elements.get('siteoff').disabled, true);
});

test('popup on file:// without file access explains how to allow file URL access', async () => {
  const { elements } = await runPopupHarness({ tabUrl: 'file:///tmp/test.html', allowFileAccess: false });
  assert.equal(elements.get('siteRow').hidden, true);
  assert.equal(elements.get('siteStatusRow').hidden, false);
  assert.equal(elements.get('siteStatusTitle').textContent, 'Unavailable on this page');
  assert.match(elements.get('siteStatusDetail').textContent, /Allow access to file URLs/i);
  assert.match(elements.get('siteStatusDetail').textContent, /extension settings/i);
});

test('popup on https:// website shows site toggle and saves disabledHosts accurately', async () => {
  const { elements, store } = await runPopupHarness({
    tabUrl: 'https://news.example.org/article',
    storage: { disabledHosts: ['other.com'] },
  });
  assert.equal(elements.get('siteRow').hidden, false);
  assert.equal(elements.get('siteStatusRow').hidden, true);
  assert.equal(elements.get('host').textContent, 'news.example.org');
  assert.equal(elements.get('siteoff').disabled, false);
  assert.equal(elements.get('siteoff').checked, false);

  // Toggle site off and verify disabledHosts persistence
  elements.get('siteoff').checked = true;
  await elements.get('siteoff').dispatch('change');
  assert.deepEqual(Array.from(store.disabledHosts).sort(), ['news.example.org', 'other.com']);

  // Toggle back on and verify removal
  elements.get('siteoff').checked = false;
  await elements.get('siteoff').dispatch('change');
  assert.deepEqual(Array.from(store.disabledHosts), ['other.com']);
});

test('popup.html copy, width constraint, and manifest permissions remain compliant', () => {
  assert.match(popupHtml, /Works in standard web text fields\./);
  assert.doesNotMatch(popupHtml, /Works on every website\./);
  assert.match(popupHtml, /body\{[^}]*width:316px/);

  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  assert.deepEqual(manifest.permissions, ['storage', 'offscreen', 'contextMenus', 'scripting']);
  assert.match(popupHtml, /id="chatKeep"[^>]*role="switch"/);
  assert.doesNotMatch(popupHtml, /GGUF/i);
  assert.match(popupHtml, /Roman → देवनागरी · offline on-device/);
  assert.match(popupHtml, /Use surrounding sentence for smarter ranking/);
  assert.match(popupHtml, /<button[^>]*id="openShortcuts"/);
  assert.match(popupHtml, /id="scratchpadPaused"/);
  assert.match(popupHtml, /<button[^>]*id="resumeTyping"/);

  // Verify above-the-fold ordering: site controls directly after statusChip, before settingsDrawer
  const statusIdx = popupHtml.indexOf('id="statusChip"');
  const siteRowIdx = popupHtml.indexOf('id="siteRow"');
  const siteStatusIdx = popupHtml.indexOf('id="siteStatusRow"');
  const langIdx = popupHtml.indexOf('id="lang"');
  const tryIdx = popupHtml.indexOf('id="try"');
  const drawerStart = popupHtml.indexOf('<details class="guide" id="settingsDrawer">');
  const drawerEnd = popupHtml.indexOf('</details>', drawerStart);
  assert.ok(statusIdx > 0 && siteRowIdx > statusIdx && siteStatusIdx > siteRowIdx);
  assert.ok(langIdx > siteStatusIdx && tryIdx > langIdx && drawerStart > tryIdx);
  assert.ok(drawerEnd > drawerStart);

  // Verify all 9 secondary settings, .tip, and .keys live inside collapsed #settingsDrawer
  const drawerHtml = popupHtml.slice(drawerStart, drawerEnd);
  assert.doesNotMatch(drawerHtml, /^<details[^>]*\bopen\b/);
  for (const id of ['bar', 'vkb', 'danda', 'chatKeep', 'digits', 'autojoin', 'ctx', 'learn', 'forget', 'undo', 'openShortcuts']) {
    assert.ok(drawerHtml.includes(`id="${id}"`), `#${id} must be inside #settingsDrawer`);
  }
  assert.ok(drawerHtml.includes('class="tip"'), '.tip must be inside #settingsDrawer');
  assert.ok(drawerHtml.includes('class="keys"'), '.keys must be inside #settingsDrawer');
});

test('clicking #openShortcuts opens chrome://extensions/shortcuts', async () => {
  const { elements, openedUrls } = await runPopupHarness();
  await elements.get('openShortcuts').dispatch('click');
  assert.deepEqual(openedUrls, ['chrome://extensions/shortcuts']);
});

test('turning off #enabled shows #scratchpadPaused and Resume typing re-enables keyboard to Ready', async () => {
  const { elements, store } = await runPopupHarness({ storage: { enabled: true } });
  assert.equal(elements.get('scratchpadPaused').hidden, true);
  assert.equal(elements.get('stat').textContent, 'Ready');

  // Turn off master switch
  elements.get('enabled').checked = false;
  await elements.get('enabled').dispatch('change');
  assert.equal(store.enabled, false);
  assert.equal(elements.get('scratchpadPaused').hidden, false);
  assert.equal(elements.get('stat').textContent, 'Paused · Keyboard off');

  // Click Resume typing button
  await elements.get('resumeTyping').dispatch('click');
  assert.equal(elements.get('enabled').checked, true);
  assert.equal(store.enabled, true);
  assert.equal(elements.get('scratchpadPaused').hidden, true);
  assert.equal(elements.get('dot').className, 'dot ok');
  assert.equal(elements.get('stat').textContent, 'Ready');
});

test('popup chatKeep defaults to true, respects stored false, persists changes, and sends tlm:setChatKeep', async () => {
  // Missing chatKeep in storage defaults to true
  const h1 = await runPopupHarness({ storage: {} });
  assert.equal(h1.elements.get('chatKeep').checked, true);

  // Toggling off persists false and relays tlm:setChatKeep
  h1.elements.get('chatKeep').checked = false;
  await h1.elements.get('chatKeep').dispatch('change');
  assert.equal(h1.store.chatKeep, false);
  assert.deepEqual(
    h1.sentMessages.filter((m) => m.t === 'tlm:setChatKeep'),
    [{ t: 'tlm:setChatKeep', enabled: false }],
  );

  // Stored false initializes unchecked, and toggling back on sends enabled: true
  const h2 = await runPopupHarness({ storage: { chatKeep: false } });
  assert.equal(h2.elements.get('chatKeep').checked, false);
  h2.elements.get('chatKeep').checked = true;
  await h2.elements.get('chatKeep').dispatch('change');
  assert.equal(h2.store.chatKeep, true);
  assert.deepEqual(
    h2.sentMessages.filter((m) => m.t === 'tlm:setChatKeep'),
    [{ t: 'tlm:setChatKeep', enabled: true }],
  );
});
