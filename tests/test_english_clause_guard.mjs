import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const FIXTURE = JSON.parse(fs.readFileSync(path.join(__dirname, 'english_clause_parity_cases.json'), 'utf8'));

const { Transliterator, TOKEN_RE } = await import(path.join(ROOT, 'docs', 'tlm.js'));

function makeStubEngine(keepWords) {
  const eng = Object.create(Transliterator.prototype);
  eng.keep = new Set(keepWords);
  eng.baseKeep = new Set(keepWords);
  eng.keepTiers = {};
  eng._chatKeep = false;
  eng._cacheVersion = 0;
  eng.ft = null;
  eng.cx = null;
  eng.lm = null;
  eng.sentenceCache = new Map();
  eng.stats = { words: 0 };
  eng.lex = { ne: { freq: new Map() } };
  eng.suffixes = [];
  eng._fastWord = async (token) => `ने_${token.toLowerCase()}`;
  return eng;
}

test('Web JS (transliteration/docs/tlm.js) matches shared English clause parity fixture', async () => {
  const eng = makeStubEngine(FIXTURE.keep);
  for (const c of FIXTURE.cases) {
    const segs = await eng.analyze(c.text, { lang: 'ne', mode: 'fast', devanagariDigits: false });
    const out = segs.map((s) => s.out).join('');

    const raw = eng._expandTokens(c.text.match(TOKEN_RE) || []);
    const enIdx = eng._englishClauseIndices(raw);
    const directPreserved = [...enIdx].sort((a, b) => a - b).map((i) => raw[i]);
    assert.deepEqual(directPreserved, c.expected_preserved, `Span mismatch for ${c.id}`);

    if (c.expected_latin_exact !== undefined) {
      assert.equal(out, c.expected_latin_exact, `Output mismatch for ${c.id}`);
    }
    if (c.expect_ascii_period) {
      assert.ok(out.endsWith('.'), `Trailing period should remain ASCII '.' for ${c.id}: ${out}`);
      assert.ok(!out.endsWith('।'), `Unexpected danda for ${c.id}: ${out}`);
    }
    if (c.category === 'romanized_nepali_control') {
      assert.deepEqual(directPreserved, [], `Control case should not preserve any clause tokens: ${c.id}`);
      assert.ok(out.includes('ने_'), `Control case should transliterate Nepali words: ${c.id} -> ${out}`);
    }
    if (c.category === 'mixed_split') {
      assert.ok(out.includes('ने_'), `Mixed split should transliterate Nepali prefix: ${c.id} -> ${out}`);
      for (const tok of c.expected_preserved) {
        assert.ok(out.includes(tok), `Mixed split should preserve English token ${tok}: ${c.id} -> ${out}`);
      }
    }
  }
});

test('Single-token keepsLatin and isWord remain unchanged for isolated English function words', () => {
  const eng = makeStubEngine(FIXTURE.keep);
  for (const w of ['the', 'is', 'are', 'to', 'a', 'in', 'you', 'ready']) {
    assert.equal(eng.keepsLatin(w), false, `${w} should not be in keepsLatin`);
    assert.equal(eng.isWord(w), true, `${w} should still be transliterable alone`);
  }
});
