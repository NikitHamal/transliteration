import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { altRoman, Lexicon, rkey, TOKEN_RE, Transliterator } from '../docs/tlm.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const FIXTURE = JSON.parse(fs.readFileSync(path.join(ROOT, 'tests/chat_parity_cases.json'), 'utf8'));

function makeEngine({ chatKeep, includeTiers = true } = {}) {
  const cfg = {
    keep: FIXTURE.base_keep,
    ...(includeTiers ? { keep_tiers: { chat: FIXTURE.chat_keep_words } } : {}),
  };
  const lex = { ne: new Lexicon('छ\t10000\nछैन\t5000\nगरे\t4000\nभयो\t8000\nनमस्ते\t3000\n'), hi: new Lexicon('') };
  const direct = new Map([
    ['bro', ['ब्रो']],
    ['lol', ['लोल']],
    ['msg', ['म्यासेज']],
  ]);
  const opts = chatKeep === undefined ? undefined : { chatKeep };
  return new Transliterator(null, [], cfg, lex, direct, opts);
}

test('rkey matches shared chat parity fixture', () => {
  for (const [input, expected] of FIXTURE.rkey) {
    assert.equal(rkey(input), expected, `rkey(${JSON.stringify(input)})`);
  }
});

test('altRoman matches shared chat parity fixture', () => {
  for (const [input, expected] of FIXTURE.alt_roman) {
    assert.equal(altRoman(input), expected, `altRoman(${JSON.stringify(input)})`);
  }
});

test('TOKEN_RE matches shared chat parity fixture', () => {
  for (const [text, expected] of FIXTURE.tokenize) {
    assert.deepEqual(text.match(TOKEN_RE) || [], expected, `tokenize(${JSON.stringify(text)})`);
  }
});

test('Transliterator enables chatKeep by default and supports runtime toggle', () => {
  const T = makeEngine();
  assert.equal(T.chatKeep, true);
  assert.equal(FIXTURE.chat_keep_words.length, 15);
  for (const [tok, expected] of FIXTURE.is_word_chat_on) {
    assert.equal(T.isWord(tok), expected, `chatKeep=true isWord(${JSON.stringify(tok)})`);
  }
  for (const tok of FIXTURE.chat_keep_words) {
    assert.equal(T.keepsLatin(tok), true, `expected keepsLatin(${tok}) === true`);
  }

  T.chatKeep = false;
  assert.equal(T.chatKeep, false);
  for (const [tok, expected] of FIXTURE.is_word_chat_off) {
    assert.equal(T.isWord(tok), expected, `chatKeep=false isWord(${JSON.stringify(tok)})`);
  }

  T.setChatKeep(true);
  assert.equal(T.chatKeep, true);
  assert.equal(T.isWord('bro'), false);
  assert.equal(T.isWord('lol'), false);
});

test('Transliterator honors chatKeep: false in constructor and loads cleanly without keep_tiers', () => {
  const off = makeEngine({ chatKeep: false });
  assert.equal(off.chatKeep, false);
  assert.equal(off.isWord('bro'), true);
  assert.equal(off.isWord('preeti'), false);

  const noTiers = makeEngine({ includeTiers: false });
  assert.equal(noTiers.chatKeep, true);
  assert.equal(noTiers.keepsLatin('preeti'), true);
  assert.equal(noTiers.keepsLatin('bro'), false);
  assert.equal(noTiers.isWord('bro'), true);
});
