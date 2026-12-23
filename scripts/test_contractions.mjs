import test from 'node:test';
import assert from 'node:assert/strict';
import { Transliterator } from '../docs/tlm.js';

function makeEngine() {
  const cfg = {
    keep: ["can't", "don't", "won't", "isn't", "wasn't", "doesn't", "i'm", "it's", "there's", "y'all"],
    hybrid: {},
    suffixes: {},
    join: ['मा'],
  };
  const lexNe = { freq: new Map([['घर', 1000], ['मा', 1000]]) };
  const direct = new Map([
    ['ghar', ['घर']],
    ['ma', ['मा']],
  ]);
  const stubOrt = null;
  const T = new Transliterator(stubOrt, [], cfg, { ne: lexNe, hi: { freq: new Map() } }, direct);
  T.rankWord = async (w) => {
    const k = w.toLowerCase();
    if (k === 'ghar') return [['घर', 0]];
    if (k === 'ma') return [['मा', 0]];
    return [[w, 0]];
  };
  return T;
}

test('docs/tlm.js preserves English contractions, possessives, and curly apostrophes', async () => {
  const T = makeEngine();
  const keepCases = [
    "can't", "wasn't", "i'm", "won't", "isn't", "there's",
    "girl's", "reader's", "y'alllll",
    'doesn\u2019t', 'it\u2019s',
    "I'm", "Can't", 'IT\u2019S',
  ];
  for (const tok of keepCases) {
    assert.equal(T.isWord(tok), false, `expected isWord(${tok}) === false`);
    const segs = await T.analyze(tok, { lang: 'ne', mode: 'byakaran' });
    assert.equal(segs.map((s) => s.out).join(''), tok);
  }

  const mixed = await T.analyze("doesn\u2019t ghar ma it\u2019s", { lang: 'ne', mode: 'byakaran' });
  assert.equal(mixed.map((s) => s.out).join(''), 'doesn\u2019t घरमा it\u2019s');

  const asciiQuoted = await T.analyze("'ghar'", { lang: 'ne', mode: 'byakaran' });
  assert.equal(asciiQuoted.map((s) => s.out).join(''), "'घर'");
  const curlyQuoted = await T.analyze('\u2018ghar\u2019', { lang: 'ne', mode: 'byakaran' });
  assert.equal(curlyQuoted.map((s) => s.out).join(''), '\u2018घर\u2019');
});
