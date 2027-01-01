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
    ['vat', ['भात']],
    ['namaste', ['नमस्ते']],
    ['kathmandu', ['काठमाडौँ']],
    ['nepal', ['नेपाल']],
    ['natak', ['नाटक']],
    ['chha', ['छ']],
    ['ko', ['को']],
  ]);
  for (const w of FIXTURE.direct_words || []) {
    if (!direct.has(w)) direct.set(w, ['ने']);
  }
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
  assert.equal(FIXTURE.chat_keep_words.length, 25);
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

test('Transliterator splits multi-digit and time/duration counters and preserves English alphanumeric tokens', async () => {
  const cfg = { keep: FIXTURE.base_keep, keep_tiers: { chat: FIXTURE.chat_keep_words } };
  const lex = { ne: new Lexicon('दिन\t10000\nबजे\t5000\nअर्ब\t662\nखोका\t5\nलाख\t2501\nहजार\t2195\nवर्ष\t7973\n'), hi: new Lexicon('') };
  const direct = new Map([
    ['din', ['दिन']], ['baje', ['बजे']],
    ['arba', ['अर्ब']], ['khoka', ['खोका']],
    ['lakh', ['लाख']], ['hajar', ['हजार']], ['barsa', ['वर्ष']],
  ]);
  const T = new Transliterator(null, [], cfg, lex, direct);
  T._encode = async (w) => ({ w });
  T._disposeEnc = () => {};
  T._score = async (_e, names) => names.map(() => -0.5);
  T._beam = async () => [];

  for (const [rom, dev, ascii] of [
    ['10ta', '१०टा', '10टा'],
    ['12jana', '१२जना', '12जना'],
    ['20wata', '२०वटा', '20वटा'],
    ['20wota', '२०वटा', '20वटा'],
    ['2din', '२दिन', '2दिन'],
    ['5baje', '५बजे', '5बजे'],
    ['7arba', '७अर्ब', '7अर्ब'],
    ['18khoka', '१८खोका', '18खोका'],
    ['5lakh', '५लाख', '5लाख'],
    ['50hajar', '५०हजार', '50हजार'],
    ['3barsa', '३वर्ष', '3वर्ष'],
    ['2082ma', '२०८२मा', '2082मा'],
    ['100jana', '१००जना', '100जना'],
  ]) {
    assert.equal((await T.rankWord(rom, { devanagariDigits: true }))[0][0], dev, `dev rankWord(${rom})`);
    assert.equal((await T.rankWord(rom, { devanagariDigits: false }))[0][0], ascii, `ascii rankWord(${rom})`);
  }

  for (const tok of [
    '6am', '6AM', '6pm', 'v6', 'ipv6', 'mp3', '4k', '50k', '15k', '300k',
    '12months', '5g', '100mb', '1st', '2nd', '3rd', '1080p', '0ta', '500mA',
  ]) {
    assert.equal(T.isWord(tok), false, `expected isWord(${tok}) === false`);
    assert.equal(await T.transliterate(tok), tok, `expected transliterate(${tok}) === ${tok}`);
  }
});

test('Unified keep policy: keepStemSplit, direct-stem precedence, comp2Cands guard, and altRoman v->bh guard', async () => {
  const cfg = {
    keep: ['preeti'],
    keep_tiers: { chat: ['app', 'link', 'file', 'live', 'service', 'offer', 'recharge'] },
  };
  const lex = {
    ne: new Lexicon([
      'अप\t100',
      'अपमा\t4',
      'आँपमा\t7',
      'एप\t83',
      'लिनको\t54',
      'लिङ्क\t285',
      'फैलाएको\t23',
      'फाइल\t227',
      'सीताले\t168',
      'सित\t500',
      'श्री\t1419',
      'भगवान\t1419',
      'तेरो\t11',
      'रिश्ता\t11',
      'स्पिरिट\t10',
      'उल\t10',
    ].join('\n') + '\n'),
    hi: new Lexicon(''),
  };
  const direct = new Map([
    ['app', ['एप']],
    ['link', ['लिङ्क', 'लिंक']],
    ['file', ['फाइल']],
    ['sita', ['सित']],
  ]);
  const T = new Transliterator(null, [], cfg, lex, direct, { chatKeep: true });
  T._encode = async (w) => ({ w });
  T._disposeEnc = () => {};
  T._score = async (_e, names) => names.map(() => -0.5);
  T._beam = async () => [];

  // chatKeep=true: keepStemSplit matches active keep stems even when stem is in direct
  assert.deepEqual(T.keepStemSplit('appma'), ['app', 'मा']);
  assert.deepEqual(T.keepStemSplit('linkko'), ['link', 'को']);
  assert.equal((await T.rankWord('appma'))[0][0], 'appमा');
  assert.equal((await T.rankWord('linkko'))[0][0], 'linkको');

  // chatKeep=false: direct-stem precedence resolves appma -> एपमा, linkko -> लिङ्कको, fileko -> फाइलको; preserves sitale -> सीताले
  T.setChatKeep(false);
  assert.equal(T.keepStemSplit('appma'), null);
  assert.equal((await T.rankWord('appma'))[0][0], 'एपमा');
  assert.equal((await T.rankWord('linkko'))[0][0], 'लिङ्कको');
  assert.equal((await T.rankWord('fileko'))[0][0], 'फाइलको');
  assert.equal((await T.rankWord('sitale'))[0][0], 'सीताले');

  // comp2Cands guards
  assert.equal(T.comp2Cands('terrorist').size, 0);
  assert.equal(T.comp2Cands('spiritual').size, 0);
  assert.equal(T.comp2Cands('shreebhagawan').has('श्रीभगवान'), true);

  // altRoman v -> bh guards
  for (const w of ['live', 'service', 'active', 'device', 'server', 'delivery', 'level', 'positive']) {
    assert.equal(altRoman(w), w, `altRoman(${w}) should skip v->bh`);
  }
  assert.equal(altRoman('survey').includes('bh'), false);
  for (const [inp, want] of [['vanda', 'bhanda'], ['vayo', 'bhayo'], ['vannu', 'bhannu'], ['gharvanda', 'gharbhanda'], ['vayerw', 'bhayera']]) {
    assert.equal(altRoman(inp), want, `altRoman(${inp})`);
  }
});

