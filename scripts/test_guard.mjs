import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import {
  SCHEME_RE,
  spanBefore,
  isGuardedSpan,
  isSchemePrefix,
  isWwwPrefix,
  isNumericSlashSpan,
  shouldSkipNumeralConversion,
} from '../docs/js/guard.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('spanBefore extracts trailing non-whitespace span and handles empty/whitespace inputs', () => {
  assert.equal(spanBefore(''), '');
  assert.equal(spanBefore(null), '');
  assert.equal(spanBefore(undefined), '');
  assert.equal(spanBefore('   '), '');
  assert.equal(spanBefore('namaste '), '');
  assert.equal(spanBefore('namaste\n'), '');
  assert.equal(spanBefore('namaste'), 'namaste');
  assert.equal(spanBefore('hello https://example.com'), 'https://example.com');
  assert.equal(spanBefore('line1\n(user@example.com'), '(user@example.com');
  assert.equal(spanBefore('a\t/usr/local/bin'), '/usr/local/bin');
});

test('isGuardedSpan guards URLs, schemes, domains, emails, paths, handles, and hashtags', () => {
  const guarded = [
    // URLs & schemes
    'https://example.com',
    'http://localhost:3000/path',
    'HTTPS://EXAMPLE.COM',
    'www.nepal.gov.np',
    'WWW.example.org',
    'http:',
    'https:',
    'ftp://files.example.org',
    'ftp:',
    'mailto:user@example.com',
    'mailto:',
    'file:///tmp/test.txt',
    'file:',
    'custom://app/open',
    // Domains
    'example.com',
    'sub.domain.co.uk',
    'v2.api',
    // Emails
    'user@example.com',
    'first.last@domain.org',
    'a@b',
    // Paths
    '/usr/local/bin',
    'docs/js/guard.js',
    'foo/bar',
    // Handles & hashtags
    '@username',
    '#nepal',
    '#tag123',
    // Leading punctuation wrappers
    '(https://example.com',
    '[www.example.com',
    '{user@example.com',
    '<docs/js/guard.js',
    '"#hashtag',
    "'@handle",
    '(["<example.com',
  ];

  for (const span of guarded) {
    assert.equal(isGuardedSpan(span), true, `expected guarded: ${JSON.stringify(span)}`);
  }
});

test('isGuardedSpan allows plain words, numbers, and empty/punctuation-only inputs', () => {
  const unguarded = [
    '',
    null,
    undefined,
    '(',
    '([<"\'',
    'namaste',
    'nepal',
    'ghar',
    'http',
    'https',
    'www',
    'ftp',
    'mailto',
    'file',
    '123',
    '1.5',
    'namaste.',
    '.',
    '(namaste',
    '"nepal',
    "don't",
  ];

  for (const span of unguarded) {
    assert.equal(isGuardedSpan(span), false, `expected unguarded: ${JSON.stringify(span)}`);
  }
});

test('isSchemePrefix matches supported URL schemes case-insensitively with optional leading punctuation', () => {
  for (const span of ['http', 'https', 'HTTP', 'HTTPS', 'ftp', 'FTP', 'mailto', 'file', '(https', '["http', '<mailto']) {
    assert.equal(isSchemePrefix(span), true, `expected scheme prefix: ${JSON.stringify(span)}`);
  }
  assert.equal(SCHEME_RE.test('https'), true);
  assert.equal(SCHEME_RE.test('http2'), false);

  for (const span of ['', null, undefined, 'http:', 'https://', 'http2', 'www', 'namaste', '(']) {
    assert.equal(isSchemePrefix(span), false, `expected non-scheme prefix: ${JSON.stringify(span)}`);
  }
});

test('isWwwPrefix matches www case-insensitively with optional leading punctuation', () => {
  for (const span of ['www', 'WWW', 'Www', '(www', '[WWW', '"www', "'www"]) {
    assert.equal(isWwwPrefix(span), true, `expected www prefix: ${JSON.stringify(span)}`);
  }

  for (const span of ['', null, undefined, 'www.', 'wwww', 'ww', 'http', 'namaste', '(']) {
    assert.equal(isWwwPrefix(span), false, `expected non-www prefix: ${JSON.stringify(span)}`);
  }
});

test('isNumericSlashSpan matches Nepali slash dates and rejects paths or double slashes', () => {
  for (const span of ['2082/', '2082/0', '2082/01/', '2082/01/15', '२०८२/', '२०८२/०१/', '२०८२/०१/१५', '२०८२/01']) {
    assert.equal(isNumericSlashSpan(span), true, `expected numeric slash span: ${JSON.stringify(span)}`);
  }
  for (const span of ['', null, undefined, '2082', '/', '/2082/', './2082', '../2082', 'foo/', 'foo/2082', '2082//', '2082//01', '(2082/01/']) {
    assert.equal(isNumericSlashSpan(span), false, `expected non-numeric slash span: ${JSON.stringify(span)}`);
  }
});

test('shouldSkipNumeralConversion matches desktop span.rs cases for dates, numbers, URLs, paths, and identifiers', () => {
  const allowed = [
    '',
    '(',
    '"(',
    '2082',
    '2082/',
    '2082/0',
    '2082/01/',
    '2082/01/15',
    '(2082/01/',
    '२०८२/०१/',
    '100.',
    '100.5',
    '1,',
    '1,000',
    '+977-',
    '9841-',
  ];
  for (const span of allowed) {
    assert.equal(shouldSkipNumeralConversion(span), false, `expected numeral conversion allowed for: ${JSON.stringify(span)}`);
  }

  const skipped = [
    'https://example.com:',
    'https://example.com:808',
    'http://localhost:',
    'www.nepal.gov.np/',
    'user',
    'user202',
    'user2026@example.com',
    'name@example.',
    '@',
    '@user',
    '#',
    '#208',
    '#nepal',
    '/',
    '/2082/',
    '/usr/local/bin/',
    './2082',
    '../2082',
    'foo/',
    'foo/2082',
    '2082//',
    'C:\\Users\\',
    'v',
    'v2',
    'v2.',
    'abc',
    'abc1',
    'abc12',
    'item_',
  ];
  for (const span of skipped) {
    assert.equal(shouldSkipNumeralConversion(span), true, `expected numeral conversion skipped for: ${JSON.stringify(span)}`);
  }
});

test('classic IIFE wrapper mirrors docs/js/guard.js and supports idempotent re-injection', () => {
  const src = fs.readFileSync(path.join(ROOT, 'docs/js/guard.js'), 'utf8').replace(/^export\s+/gm, '');
  const classic = `(() => {\n${src.trimEnd()}\nglobalThis.__tlmGuard = { SCHEME_RE, spanBefore, isGuardedSpan, isSchemePrefix, isWwwPrefix, isNumericSlashSpan, shouldSkipNumeralConversion };\n})();\n`;

  const sandbox = { RegExp };
  const ctx = vm.createContext(sandbox);
  // First injection
  vm.runInContext(classic, ctx, { filename: 'extension/engine/guard.js' });
  // Second injection (extension reload on already-open tab) must not throw SyntaxError
  vm.runInContext(classic, ctx, { filename: 'extension/engine/guard.js' });

  const g = sandbox.__tlmGuard;
  assert.ok(g, 'globalThis.__tlmGuard should be defined');
  assert.equal(Object.prototype.toString.call(g.SCHEME_RE), '[object RegExp]');
  assert.equal(g.SCHEME_RE.test('https'), true);
  assert.equal(g.SCHEME_RE.test('http2'), false);
  assert.equal(g.spanBefore('hi https://a.co'), 'https://a.co');
  assert.equal(g.isGuardedSpan('https://a.co'), true);
  assert.equal(g.isGuardedSpan('namaste'), false);
  assert.equal(g.isSchemePrefix('(https'), true);
  assert.equal(g.isWwwPrefix('(www'), true);
  assert.equal(g.isNumericSlashSpan('2082/01/15'), true);
  assert.equal(g.isNumericSlashSpan('/2082/'), false);
  assert.equal(g.shouldSkipNumeralConversion('2082/01/'), false);
  assert.equal(g.shouldSkipNumeralConversion('item_'), true);
  assert.equal(g.shouldSkipNumeralConversion('v2'), true);
});

test('extension entry points load engine/guard.js before content.js', () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  const jsList = manifest.content_scripts[0].js;
  const mGuardIdx = jsList.indexOf('engine/guard.js');
  const mContentIdx = jsList.indexOf('content.js');
  assert.ok(mGuardIdx >= 0, 'manifest must load engine/guard.js');
  assert.ok(mContentIdx > mGuardIdx, 'manifest must load engine/guard.js before content.js');

  const bg = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
  assert.match(bg, /CONTENT_SCRIPTS\s*=\s*\[\s*'engine\/guard\.js'\s*,\s*'engine\/keyboard-data\.js'\s*,\s*'engine\/keyboard-controller\.js'\s*,\s*'engine\/compose-context\.js'\s*,\s*'engine\/tools\.js'\s*,\s*'content\.js'\s*\]/);
  assert.doesNotMatch(bg, /files:\s*\[\s*'content\.js'\s*\]/);

  const popup = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
  const guardIdx = popup.indexOf('<script src="engine/guard.js"></script>');
  const contentIdx = popup.indexOf('<script src="content.js"></script>');
  assert.ok(guardIdx >= 0, 'popup.html must load engine/guard.js');
  assert.ok(contentIdx > guardIdx, 'popup.html must load engine/guard.js before content.js');
});

test('extension/content.js initializes without TypeError when globalThis.__tlmGuard is undefined', () => {
  const src = fs.readFileSync(path.join(ROOT, 'extension/content.js'), 'utf8');
  const sandbox = {
    window: {},
    document: {
      hasFocus: () => false,
      addEventListener: () => {},
      removeEventListener: () => {},
      documentElement: null,
      activeElement: null,
    },
    location: { hostname: 'example.com' },
    chrome: {
      runtime: { id: 'test-ext', onMessage: { addListener: () => {} }, sendMessage: () => {} },
      storage: { local: { get: async () => ({}) }, onChanged: { addListener: () => {} } },
    },
    addEventListener: () => {},
    removeEventListener: () => {},
    setTimeout,
    clearTimeout,
    requestAnimationFrame: () => 0,
    cancelAnimationFrame: () => {},
    Element: class Element {},
    HTMLTextAreaElement: class HTMLTextAreaElement {},
    HTMLInputElement: class HTMLInputElement {},
    Map,
    Set,
    RegExp,
    Promise,
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  assert.doesNotThrow(() => {
    vm.runInNewContext(src, sandbox, { filename: 'extension/content.js' });
  });
  assert.ok(sandbox.__tlmKeyboard && typeof sandbox.__tlmKeyboard.dispose === 'function');
  sandbox.__tlmKeyboard.dispose();
});
