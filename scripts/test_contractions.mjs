import test from 'node:test';
import assert from 'node:assert/strict';
import { Transliterator } from '../docs/tlm.js';

function makeEngine({ chatKeep = true, keep, chatKeepWords } = {}) {
  const cfg = {
    keep: keep ?? [
      "can't", "don't", "won't", "isn't", "wasn't", "doesn't", "i'm", "it's", "there's", "y'all",
      'gen-z', 'wi-fi', 'wifi', 't-shirt', 'pre-payment', 'check-in', 'e-commerce', 'x-ray',
    ],
    keep_tiers: {
      chat: chatKeepWords ?? ['esewa', 'e-sewa'],
    },
    hybrid: {},
    suffixes: {},
    join: ['मा'],
  };
  const lexNe = {
    freq: new Map([
      ['घर', 1000], ['मा', 1000], ['राम', 1000], ['सानो', 1000], ['आज', 1000], ['भोलि', 1000],
      ['ए', 1000], ['सेवा', 1000],
    ]),
  };
  const direct = new Map([
    ['ghar', ['घर']],
    ['ma', ['मा']],
    ['ram', ['राम']],
    ['sano', ['सानो']],
    ['aaja', ['आज']],
    ['bholi', ['भोलि']],
    ['e', ['ए']],
    ['sewa', ['सेवा']],
  ]);
  const stubOrt = null;
  const T = new Transliterator(stubOrt, [], cfg, { ne: lexNe, hi: { freq: new Map() } }, direct, { chatKeep });
  T.rankWord = async (w) => {
    const k = w.toLowerCase();
    const mapped = direct.get(k);
    if (mapped) return [[mapped[0], 0]];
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

test('docs/tlm.js preserves hyphenated keep compounds and splits Nepali reduplications', async () => {
  const T = makeEngine({ chatKeep: true });
  const baseHyphen = ['gen-z', 'wi-fi', 't-shirt', 'pre-payment', 'check-in', 'e-commerce', 'x-ray'];
  for (const tok of [...baseHyphen, 'e-sewa', 'Gen-Z', 'E-Sewa', 'Wi-Fi', 'T-Shirt', 'X-Ray']) {
    assert.equal(T.keepsLatin(tok), true, `expected keepsLatin(${tok}) === true`);
    const segs = await T.analyze(tok, { lang: 'ne', mode: 'byakaran' });
    assert.equal(segs.map((s) => s.out).join(''), tok);
  }

  for (const [rom, dev] of [
    ['ram-ram', 'राम-राम'],
    ['ghar-ghar', 'घर-घर'],
    ['sano-sano', 'सानो-सानो'],
    ['aaja-bholi', 'आज-भोलि'],
  ]) {
    assert.equal(T.keepsLatin(rom), false, `expected keepsLatin(${rom}) === false`);
    const segs = await T.analyze(rom, { lang: 'ne', mode: 'byakaran' });
    assert.equal(segs.map((s) => s.out).join(''), dev);
  }

  // Leading, trailing, and double hyphens remain separate punctuation tokens
  assert.equal((await T.analyze('-ghar', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), '-घर');
  assert.equal((await T.analyze('ghar-', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'घर-');
  assert.equal((await T.analyze('ghar--ghar', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'घर--घर');

  // Hyphen-stripped fallback matches wifi / esewa even without hyphenated config entries
  const stripped = makeEngine({ chatKeep: true, keep: ['wifi'], chatKeepWords: ['esewa'] });
  assert.equal(stripped.keepsLatin('wi-fi'), true);
  assert.equal(stripped.keepsLatin('Wi-Fi'), true);
  assert.equal(stripped.keepsLatin('e-sewa'), true);
  assert.equal((await stripped.analyze('Wi-Fi E-Sewa', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'Wi-Fi E-Sewa');

  // Disabling chatKeep respects active keep tier for e-sewa while keeping base compounds intact
  T.setChatKeep(false);
  for (const tok of baseHyphen) {
    assert.equal(T.keepsLatin(tok), true, `expected base compound ${tok} to stay Latin when chatKeep is off`);
    const segs = await T.analyze(tok, { lang: 'ne', mode: 'byakaran' });
    assert.equal(segs.map((s) => s.out).join(''), tok);
  }
  assert.equal(T.keepsLatin('e-sewa'), false);
  assert.equal((await T.analyze('e-sewa', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'ए-सेवा');
});

test('docs/tlm.js guards uppercase Latin preservation by acronym shape and direct dictionary', async () => {
  const cfg = {
    keep: ['pm', 'qr', 'npl', 'ai', 'rsp', 'otp', 'nepse', 'covid', 'http', 'https', 'json', 'html', 'ntc', 'pdf', 'id', 'neb'],
    keep_tiers: { chat: ['bro', 'vat'] },
    hybrid: {},
    suffixes: {},
    join: ['मा'],
  };
  const direct = new Map([
    ['namaste', ['नमस्ते']],
    ['kathmandu', ['काठमाडौँ']],
    ['nepal', ['नेपाल']],
    ['natak', ['नाटक']],
    ['chha', ['छ']],
    ['ko', ['को']],
    ['bro', ['ब्रो']],
    ['vat', ['भात']],
  ]);
  const lexNe = { freq: new Map([...direct.values()].map(([w]) => [w, 1000])) };
  const T = new Transliterator(null, [], cfg, { ne: lexNe, hi: { freq: new Map() } }, direct, { chatKeep: true });
  T.rankWord = async (w) => {
    const mapped = direct.get(w.toLowerCase());
    return [[mapped ? mapped[0] : w, 0]];
  };

  for (const tok of [
    'PM', 'QR', 'NPL', 'AI', 'CAN', 'NTA', 'RSP', 'NEA', 'IME',
    'OTP', 'NEPSE', 'COVID', 'CCTV', 'HTTP', 'HTTPS', 'JSON', 'HTML', 'USA',
  ]) {
    assert.equal(T.keepsLatin(tok), true, `expected acronym keepsLatin(${tok}) === true`);
    assert.equal(T.isWord(tok), false, `expected acronym isWord(${tok}) === false`);
    assert.equal((await T.analyze(tok, { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), tok);
  }

  for (const tok of [
    'NAMASTE', 'KATHMANDU', 'NEPAL', 'SAHAKARI', 'GAJEDI',
    'NATAK', 'CHEPARE', 'DEUBA', 'BALEN', 'CHHA', 'KO',
  ]) {
    assert.equal(T.keepsLatin(tok), false, `expected Nepali uppercase keepsLatin(${tok}) === false`);
    assert.equal(T.isWord(tok), true, `expected Nepali uppercase isWord(${tok}) === true`);
  }

  for (const [tok, expected] of [
    ['NAMASTE', 'नमस्ते'],
    ['KATHMANDU', 'काठमाडौँ'],
    ['NEPAL', 'नेपाल'],
    ['NATAK', 'नाटक'],
    ['CHHA', 'छ'],
    ['KO', 'को'],
  ]) {
    assert.equal((await T.analyze(tok, { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), expected);
  }

  assert.equal(T.keepsLatin('ABA'), true);
  assert.equal(T.keepsLatin('THUG'), true);
  assert.equal(T.keepsLatin('2080'), false);
  assert.equal(T.isWord('2080'), false);

  assert.equal(T.keepsLatin('BRO'), true);
  assert.equal(T.keepsLatin('VAT'), true);
  T.setChatKeep(false);
  assert.equal(T.keepsLatin('BRO'), false);
  assert.equal(T.keepsLatin('VAT'), false);
  assert.equal((await T.analyze('BRO', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'ब्रो');
  assert.equal((await T.analyze('VAT', { lang: 'ne', mode: 'byakaran' })).map((s) => s.out).join(''), 'भात');
});
