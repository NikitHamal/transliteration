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

test('web and extension entry points wire keyboard-data.js, keyboard.js, and popup controls', () => {
  const sw = fs.readFileSync(path.join(ROOT, 'docs/sw.js'), 'utf8');
  assert.match(sw, /'js\/keyboard-data\.js'/);
  assert.match(sw, /'js\/keyboard\.js'/);

  const yml = fs.readFileSync(path.join(ROOT, '.github/workflows/extension.yml'), 'utf8');
  assert.match(yml, /'docs\/js\/keyboard-data\.js'/);

  const buildPkg = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');
  assert.match(buildPkg, /engine\/keyboard-data\.js/);

  const manifest = JSON.parse(fs.readFileSync(path.join(ROOT, 'extension/manifest.json'), 'utf8'));
  const jsList = manifest.content_scripts[0].js;
  assert.ok(jsList.includes('engine/keyboard-data.js'));
  assert.ok(jsList.indexOf('engine/keyboard-data.js') < jsList.indexOf('content.js'));

  const bg = fs.readFileSync(path.join(ROOT, 'extension/background.js'), 'utf8');
  assert.match(bg, /'engine\/keyboard-data\.js'/);

  const popupHtml = fs.readFileSync(path.join(ROOT, 'extension/popup.html'), 'utf8');
  assert.match(popupHtml, /id="vkb"/);
  assert.ok(popupHtml.indexOf('<script src="engine/keyboard-data.js"></script>') < popupHtml.indexOf('<script src="content.js"></script>'));

  const popupJs = fs.readFileSync(path.join(ROOT, 'extension/popup.js'), 'utf8');
  assert.match(popupJs, /'vkb'/);
  assert.match(popupJs, /insertIntoTry/);
  assert.doesNotMatch(popupJs, /innerHTML/);

  const indexHtml = fs.readFileSync(path.join(ROOT, 'docs/index.html'), 'utf8');
  assert.match(indexHtml, /id="ime-vkb"/);
  assert.match(indexHtml, /id="vkb"/);
});
