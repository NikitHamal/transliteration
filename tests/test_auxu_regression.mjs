import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');

const { fsmOk, Lexicon, Transliterator } = await import(path.join(ROOT, 'docs', 'tlm.js'));

test('fsmOk rejects duplicate independent vowel families (including across nasal marks)', () => {
  for (const bad of [
    // उ/ऊ duplicates
    'आउउँछु', 'आउउँछौ', 'आउउँछ', 'गाउउँछु', 'पाउउँछु', 'आउउछु', 'आउउउँछु', 'आउऊँछु', 'आउँउछु', 'आउंउछु',
    // इ/ई duplicates
    'आइइरहेको', 'आइइरहेछ', 'खाइइरहेछु', 'जाइइरहेछ', 'इइ', 'इई', 'ईइ', 'ईई', 'इँइ', 'इंई',
    // ए/ऐ duplicates
    'आएएको', 'ल्याएएको', 'एए', 'एऐ', 'ऐए', 'ऐऐ', 'एँए',
    // अ, ऋ, ओ/औ duplicates
    'अअ', 'अंअ', 'ऋऋ', 'ओओ', 'ओऔ', 'औओ', 'औऔ', 'ओंओ',
    // आ nasalized duplicate or triple आ
    'आँआ', 'आंआ', 'आआआ',
  ]) {
    assert.equal(fsmOk(bad), false, `fsmOk should reject duplicate vowel in ${bad}`);
  }
  for (const good of [
    'आउँछु', 'आउँछौ', 'आउँछ', 'आउँछन्', 'आउँछिन्', 'आउछु',
    'गाउँछु', 'पाउँछु', 'खाउँछु', 'लाउँछु', 'आउ', 'आए',
    'आआफ्नो', 'आआफ्ना', 'आआफ्नै',
    'आइरहेको', 'आएको', 'ल्याएको', 'खाइए', 'बनाइएका',
    'एउटा', 'ओइरो', 'ठाउँअनुसार', 'गर्‍यो', 'पर्‍यो', 'उनी',
  ]) {
    assert.equal(fsmOk(good), true, `fsmOk should accept valid ${good}`);
  }
});

test('Transliterator.canon fixes all उन्छ* -> उँछ* variants without duplicating उ', () => {
  const eng = Object.create(Transliterator.prototype);
  eng.lex = {
    ne: new Lexicon([
      'आउँछु\t400', 'आउँछ\t2115', 'आउँछौ\t200', 'आउँछन्\t725', 'आउँछिन्\t100',
      'आउँछस्\t50', 'आउँछौं\t100', 'आउँछौँ\t100',
      'पाउँछु\t400', 'पाउँछ\t403', 'खाउँछु\t100', 'लाउँछु\t100', 'गाउँछु\t100',
      'बनाउँछ\t1613', 'धुन्छु\t50', 'हुन्छ\t5000',
    ].join('\n')),
  };
  eng.P = { snap_min: 30, snap_ratio: 0.25 };

  for (const [bad, want] of [
    ['आउन्छु', 'आउँछु'],
    ['आउन्छ', 'आउँछ'],
    ['आउन्छौ', 'आउँछौ'],
    ['आउन्छन्', 'आउँछन्'],
    ['आउन्छिन्', 'आउँछिन्'],
    ['आउन्छस्', 'आउँछस्'],
    ['आउन्छौं', 'आउँछौं'],
    ['आउन्छौँ', 'आउँछौँ'],
    ['पाउन्छु', 'पाउँछु'],
    ['पाउन्छ', 'पाउँछ'],
    ['खाउन्छु', 'खाउँछु'],
    ['लाउन्छु', 'लाउँछु'],
    ['गाउन्छु', 'गाउँछु'],
    ['बनाउन्छ', 'बनाउँछ'],
    ['उन्छु', 'उँछु'],
    // Matra ु (not independent उ) must stay unchanged
    ['धुन्छु', 'धुन्छु'],
    ['हुन्छ', 'हुन्छ'],
  ]) {
    assert.equal(eng.canon(bad, 'beam', 'auxu'), want, `canon(${bad})`);
  }
});

test('Transliterator.lexCands prevents doubled compound suffixes while preserving legitimate repeated syllables', () => {
  const eng = Object.create(Transliterator.prototype);
  eng.lex = {
    ne: new Lexicon([
      'हेरिरहेको\t6', 'लागिरहेको\t50', 'बसिरहेको\t40', 'सोचिरहेको\t30',
      'टाउको\t300', 'अमेरिका\t500', 'सीमा\t400', 'गाउँले\t200',
      'तिनीहरू\t400', 'उनीहरू\t800', 'उनीहरु\t200',
    ].join('\n')),
  };
  eng.direct = new Map([
    ['herira', ['हेरिरहेको']],
    ['lagira', ['लागिरा', 'लागिरहेको']],
    ['basira', ['बसिरा', 'बसिरहेको']],
    ['sochira', ['सोचिरा', 'सोचिरहेको']],
    ['tinaru', ['तिनीहरू']],
    ['unaru', ['उनीहरू']],
  ]);
  eng.suf = [
    ['harulai', 'हरूलाई'],
    ['haru', 'हरू'],
    ['ko', 'को'],
    ['ka', 'का'],
    ['ma', 'मा'],
    ['le', 'ले'],
  ];
  eng.JOIN = new Set();
  eng.keep = new Set();
  eng._chatKeep = false;
  eng.P = { n_full: 6, n_nn: 4, n_stem: 4 };

  // Clipped direct stems that already end in को must not get को appended again
  assert.equal(eng.lexCands('herirako').has('हेरिरहेकोको'), false);
  assert.equal(eng.lexCands('lagirako').has('लागिरहेकोको'), false);
  assert.equal(eng.lexCands('basirako').has('बसिरहेकोको'), false);
  assert.equal(eng.lexCands('sochirako').has('सोचिरहेकोको'), false);

  // Plural stems must not get हरू* appended again
  assert.equal(eng.lexCands('tinaruharu').has('तिनीहरूहरू'), false);
  assert.equal(eng.lexCands('unaruharu').has('उनीहरूहरू'), false);
  assert.equal(eng.lexCands('uniharuharu').has('उनीहरूहरू'), false);
  assert.equal(eng.lexCands('uniharuharu').has('उनीहरुहरू'), false);
  assert.equal(eng.lexCands('uniharuharulai').has('उनीहरूहरूलाई'), false);

  // Genuine noun stems ending in the same syllable where Roman also has it must be preserved
  assert.equal(eng.lexCands('taukoko').has('टाउकोको'), true);
  assert.equal(eng.lexCands('amerikaka').has('अमेरिकाका'), true);
  assert.equal(eng.lexCands('simama').has('सीमामा'), true);
  assert.equal(eng.lexCands('gaunlele').has('गाउँलेले'), true);
});

test('Transliterator.comp2Cands guards concatenations with fsmOk', () => {
  const eng = Object.create(Transliterator.prototype);
  eng.lex = {
    ne: new Lexicon([
      'आइ\t200', 'इरहेको\t200',
      'राम्रो\t500', 'मान्छे\t500',
    ].join('\n')),
  };
  assert.equal(eng.comp2Cands('aaiiraheko').has('आइइरहेको'), false);
  assert.equal(eng.comp2Cands('ramromanchhe').has('राम्रोमान्छे'), true);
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
