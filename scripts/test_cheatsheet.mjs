import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { VOWELS, CONSONANTS, SPECIALS } from '../docs/js/cheatsheet-data.js';
import * as cheatsheet from '../docs/js/cheatsheet.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('cheatsheet-data.js exports all 54 phonetic entries with expected values', () => {
  assert.equal(VOWELS.length, 12);
  assert.equal(VOWELS.filter((v) => v.matra).length, 11);
  assert.equal(CONSONANTS.length, 33);
  assert.equal(SPECIALS.length, 9);
  assert.equal(VOWELS.length + CONSONANTS.length + SPECIALS.length, 54);

  const wa = CONSONANTS.find((c) => c.dev === 'व');
  assert.deepEqual(wa, { dev: 'व', rom: 'wa / va' });

  const halanta = SPECIALS.find((s) => s.dev === '्');
  assert.deepEqual(halanta, {
    dev: '्',
    rom: 'c + c',
    label: 'Halanta (half-letter)',
    example: 'namaste → नमस्ते',
  });

  const purna = SPECIALS.find((s) => s.dev === '।');
  assert.deepEqual(purna, {
    dev: '।',
    rom: '.',
    label: 'Purna biram',
    example: 'namaste. → नमस्ते।',
  });
});

test('cheatsheet.js re-exports VOWELS, CONSONANTS, and SPECIALS from cheatsheet-data.js', () => {
  assert.strictEqual(cheatsheet.VOWELS, VOWELS);
  assert.strictEqual(cheatsheet.CONSONANTS, CONSONANTS);
  assert.strictEqual(cheatsheet.SPECIALS, SPECIALS);
  assert.equal(typeof cheatsheet.renderCheatsheet, 'function');
});

test('docs/sw.js precaches js/cheatsheet-data.js', () => {
  const sw = fs.readFileSync(path.join(root, 'docs/sw.js'), 'utf8');
  assert.match(sw, /'js\/cheatsheet-data\.js'/);
});

test('extension/popup.html has no hardcoded guide cells/rows and loads popup.js as an ES module', () => {
  const html = fs.readFileSync(path.join(root, 'extension/popup.html'), 'utf8');
  assert.doesNotMatch(html, /<div class="g-cell">/);
  assert.doesNotMatch(html, /<div class="g-row">/);
  assert.match(html, /<div class="g-panel on" id="g-vowels" role="tabpanel"[^>]*><\/div>/);
  assert.match(html, /<div class="g-panel" id="g-consonants" role="tabpanel"[^>]*><\/div>/);
  assert.match(html, /<div class="g-panel" id="g-specials" role="tabpanel"[^>]*><\/div>/);
  assert.match(html, /<script src="content\.js"><\/script>/);
  assert.match(html, /<script type="module" src="popup\.js"><\/script>/);
});

test('extension/popup.js imports shared cheatsheet data and avoids innerHTML', () => {
  const js = fs.readFileSync(path.join(root, 'extension/popup.js'), 'utf8');
  assert.match(js, /from '\.\/engine\/cheatsheet-data\.js'/);
  assert.doesNotMatch(js, /innerHTML/);
});

test('.github/workflows/extension.yml triggers on docs/js/cheatsheet-data.js', () => {
  const yml = fs.readFileSync(path.join(root, '.github/workflows/extension.yml'), 'utf8');
  assert.match(yml, /'docs\/js\/cheatsheet-data\.js'/);
});
