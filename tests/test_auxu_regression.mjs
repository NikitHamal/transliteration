import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');

const { fsmOk, Lexicon, Transliterator } = await import(path.join(ROOT, 'docs', 'tlm.js'));

test('fsmOk rejects consecutive independent उ/ऊ vowels (including across nasal marks)', () => {
  for (const bad of ['आउउँछु', 'आउउँछौ', 'आउउँछ', 'गाउउँछु', 'पाउउँछु', 'आउउछु', 'आउउउँछु', 'आउऊँछु', 'आउँउछु', 'आउंउछु']) {
    assert.equal(fsmOk(bad), false, `fsmOk should reject duplicate उ/ऊ in ${bad}`);
  }
  for (const good of ['आउँछु', 'आउँछौ', 'आउँछ', 'आउँछन्', 'आउँछिन्', 'आउछु', 'गाउँछु', 'पाउँछु', 'खाउँछु', 'लाउँछु', 'आउ', 'आए', 'आआफ्नो', 'खाइए', 'उनी']) {
    assert.equal(fsmOk(good), true, `fsmOk should accept valid ${good}`);
  }
});

test('Transliterator.canon fixes उन्छु -> उँछु without duplicating उ', () => {
  const eng = Object.create(Transliterator.prototype);
  eng.lex = {
    ne: new Lexicon('आउँछु\t400\nपाउँछु\t400\nखाउँछु\t100\nलाउँछु\t100\nगाउँछु\t100\n'),
  };
  eng.P = { snap_min: 30, snap_ratio: 0.25 };

  for (const [bad, want] of [
    ['आउन्छु', 'आउँछु'],
    ['पाउन्छु', 'पाउँछु'],
    ['खाउन्छु', 'खाउँछु'],
    ['लाउन्छु', 'लाउँछु'],
    ['गाउन्छु', 'गाउँछु'],
    ['उन्छु', 'उँछु'],
  ]) {
    assert.equal(eng.canon(bad, 'beam', 'auxu'), want, `canon(${bad})`);
  }
});

test('built JS copies of tlm.js (when present) stay byte-for-byte synced with docs/tlm.js', () => {
  const docsBytes = fs.readFileSync(path.join(ROOT, 'docs', 'tlm.js'));
  for (const rel of ['extension/engine/tlm.js', 'packages/tlm-nepali/src/tlm.js', 'web/tlm.js']) {
    const p = path.join(ROOT, rel);
    if (fs.existsSync(p)) {
      assert.ok(fs.readFileSync(p).equals(docsBytes), `${rel} drifted from docs/tlm.js`);
    }
  }
});
