import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';
import {
  preetiToUnicode,
  unicodeToPreeti,
  registerLegacyFont,
  getLegacyFonts,
  getLegacyFont,
  matchLegacyFont,
  isLegacyFont,
  legacyToUnicode,
} from '../docs/js/preeti.js';

const GOLDEN_PATH = new URL('../desktop/crates/tlm-core/tests/preeti_vectors.json', import.meta.url);
const GOLDEN_VECTORS = JSON.parse(readFileSync(GOLDEN_PATH, 'utf8'));

test('shared golden vectors (desktop/crates/tlm-core/tests/preeti_vectors.json)', () => {
  assert.ok(GOLDEN_VECTORS.length >= 100, `expected >= 100 golden vectors, got ${GOLDEN_VECTORS.length}`);
  for (const { op, in: input, out: expected } of GOLDEN_VECTORS) {
    if (op === 'p2u') {
      assert.equal(preetiToUnicode(input), expected, `p2u(${JSON.stringify(input)})`);
    } else if (op === 'u2p') {
      assert.equal(unicodeToPreeti(input), expected, `u2p(${JSON.stringify(input)})`);
    } else if (op === 'roundtrip') {
      const preeti = unicodeToPreeti(input);
      assert.equal(preetiToUnicode(preeti), expected, `roundtrip(${JSON.stringify(input)}) -> ${JSON.stringify(preeti)}`);
    } else {
      assert.fail(`unknown golden op: ${op}`);
    }
  }
});

test('empty and whitespace inputs', () => {
  assert.equal(preetiToUnicode(''), '');
  assert.equal(unicodeToPreeti(''), '');
  assert.equal(preetiToUnicode('   \n\t  '), '   \n\t  ');
  assert.equal(unicodeToPreeti('   \n\t  '), '   \n\t  ');
});

test('preetiToUnicode: common Nepali words and sentences', () => {
  const cases = [
    ['g]kfn', 'नेपाल'],
    ['gd:t]', 'नमस्ते'],
    ['g]kfndf lzIffsf] ljsf;', 'नेपालमा शिक्षाको विकास'],
    ['g]kfnL', 'नेपाली'],
    ['sf&df*f}+', 'काठमाडौं'],
    ['ufpF', 'गाउँ'],
    ['dnfO{', 'मलाई'],
    ["ug'{xf];\\", 'गर्नुहोस्'],
    ['?k}ofF', 'रुपैयाँ'],
    ['efiff', 'भाषा'],
    [';+;f/', 'संसार'],
    ['#/', 'घर'],
    ['kfgL', 'पानी'],
    ['vfgf', 'खाना'],
    ['zAb', 'शब्द'],
    [':yfg', 'स्थान'],
    ['t/fO{', 'तराई'],
    [';do', 'समय'],
  ];
  for (const [preeti, expected] of cases) {
    assert.equal(preetiToUnicode(preeti), expected, `preetiToUnicode(${JSON.stringify(preeti)})`);
  }
});

test('preetiToUnicode: short-i reordering past consonants, half forms, and conjuncts', () => {
  const cases = [
    ['ljsf;', 'विकास'],
    ['lzIff', 'शिक्षा'],
    ['ljifo', 'विषय'],
    ['l:ylt', 'स्थिति'],
    ['klZrd', 'पश्चिम'],
    ['klqsf', 'पत्रिका'],
    ['lk|o', 'प्रिय'],
    ['blIf)f', 'दक्षिण'],
    ['s]lGb|o', 'केन्द्रिय'],
    ['lkmNd', 'फिल्म'],
    ['s[lif', 'कृषि'],
    ['ljBfno', 'विद्यालय'],
    ['lj!fg', 'विज्ञान'],
  ];
  for (const [preeti, expected] of cases) {
    assert.equal(preetiToUnicode(preeti), expected, `preetiToUnicode(${JSON.stringify(preeti)})`);
  }
});

test('preetiToUnicode: reph placement before base syllable and with short-i', () => {
  const cases = [
    ['wd{', 'धर्म'],
    ['k"j{', 'पूर्व'],
    [';"o{', 'सूर्य'],
    ['sfo{s|d', 'कार्यक्रम'],
    ['csf]{', 'अर्को'],
    ['k%{', 'पर्छ'],
    ['u%{g\\', 'गर्छन्'],
    ['wfld{s', 'धार्मिक'],
    ['ljBfyL{', 'विद्यार्थी'],
    ['cfzLjf{b', 'आशीर्वाद'],
    ['lgdf{)f', 'निर्माण'],
    ['lg)f{o', 'निर्णय'],
    [';Dk")f{', 'सम्पूर्ण'],
    ['cGtu{t', 'अन्तर्गत'],
    ['cy{zf:q', 'अर्थशास्त्र'],
    ['sd{rf/L', 'कर्मचारी'],
    [';j]{If)f', 'सर्वेक्षण'],
    ['cGtlg{lxt', 'अन्तर्निहित'],
    ['cGt/f{li^¥o', 'अन्तर्राष्ट्रिय'],
    ['cGt/f{li^|o', 'अन्तर्राष्ट्रिय'],
  ];
  for (const [preeti, expected] of cases) {
    assert.equal(preetiToUnicode(preeti), expected, `preetiToUnicode(${JSON.stringify(preeti)})`);
  }
});

test('preetiToUnicode: conjuncts, digits, and punctuation', () => {
  assert.equal(preetiToUnicode('nIo'), 'लक्ष्य');
  assert.equal(preetiToUnicode('p@]Zo'), 'उद्देश्य');
  assert.equal(preetiToUnicode("a'$"), 'बुद्ध');
  assert.equal(preetiToUnicode('pQ/'), 'उत्तर');
  assert.equal(preetiToUnicode('>L'), 'श्री');
  assert.equal(preetiToUnicode('åf/f'), 'द्वारा');
  assert.equal(preetiToUnicode('0123456789'), '०१२३४५६७८९');
  assert.equal(preetiToUnicode('2082'), '२०८२');
  assert.equal(preetiToUnicode('gd:t].'), 'नमस्ते।');
  assert.equal(preetiToUnicode('s] %<'), 'के छ?');
  assert.equal(preetiToUnicode('-g]kfn_'), '(नेपाल)');
  assert.equal(preetiToUnicode('g+='), 'नं.');
});

test('preetiToUnicode: decomposed vowel normalization', () => {
  assert.equal(preetiToUnicode('अा'), 'आ');
  assert.equal(preetiToUnicode('अो'), 'ओ');
  assert.equal(preetiToUnicode('आे'), 'ओ');
  assert.equal(preetiToUnicode('र्इ'), 'ई');
  assert.equal(preetiToUnicode('अौ'), 'औ');
  assert.equal(preetiToUnicode('आै'), 'औ');
  assert.equal(preetiToUnicode('एे'), 'ऐ');
  assert.equal(preetiToUnicode('cf'), 'आ');
  assert.equal(preetiToUnicode('cf]'), 'ओ');
  assert.equal(preetiToUnicode('cf}'), 'औ');
  assert.equal(preetiToUnicode('P]'), 'ऐ');
  assert.equal(preetiToUnicode('O{'), 'ई');
  assert.equal(preetiToUnicode('pm'), 'ऊ');
  // Ensure no decomposed vowel artifacts remain
  const sample = preetiToUnicode('cf cf] cf} P] O{ pm अा अो आे र्इ');
  assert.equal(/अा|अो|आे|र्इ|अौ|आै|एे/.test(sample), false);
});

test('unicodeToPreeti: expected Preeti ASCII sequences', () => {
  const cases = [
    ['नेपाल', 'g]kfn'],
    ['नमस्ते', 'gd:t]'],
    ['नेपालमा शिक्षाको विकास', 'g]kfndf lzIffsf] ljsf;'],
    ['विद्यालय', 'ljBfno'],
    ['विज्ञान', 'lj!fg'],
    ['पत्रिका', 'klqsf'],
    ['प्रिय', 'lk|o'],
    ['पश्चिम', 'klZrd'],
    ['धर्म', 'wd{'],
    ['धार्मिक', 'wfld{s'],
    ['विद्यार्थी', 'ljBfyL{'],
    ['कार्यक्रम', 'sfo{s|d'],
    ['गर्नुहोस्', "ug'{xf];\\"],
    ['०१२३४५६७८९', '0123456789'],
    ['नमस्ते।', 'gd:t].'],
    ['के छ?', 's] %<'],
    ['(नेपाल)', '-g]kfn_'],
  ];
  for (const [uni, expected] of cases) {
    assert.equal(unicodeToPreeti(uni), expected, `unicodeToPreeti(${JSON.stringify(uni)})`);
  }
});

test('round-trip fidelity: preetiToUnicode(unicodeToPreeti(s)) === s', () => {
  const corpus = [
    'नेपालमा शिक्षाको विकास।',
    'नमस्ते, तपाईंलाई कस्तो छ?',
    'काठमाडौं (नेपाल) २०८२ साल।',
    'धार्मिक, सांस्कृतिक र ऐतिहासिक कार्यक्रम।',
    'अन्तर्राष्ट्रिय विद्यार्थी संगठनको निर्णय।',
    'प्रधानमन्त्री कार्यालय, सिंहदरबार।',
    'कृषि, विज्ञान, प्रविधि र अर्थशास्त्र।',
    'सूर्य पूर्वबाट उदाउँछ र पश्चिममा अस्ताउँछ।',
    'सम्पूर्ण कर्मचारीहरूले समयमा काम गर्नुहोस्।',
    'लक्ष्य, उद्देश्य, बुद्धि, उत्तर, श्री, द्वारा, केन्द्रिय।',
    'अ आ इ ई उ ऊ ऋ ए ऐ ओ औ।',
    '०१२३४५६७८९ रुपैयाँ खर्च भयो।',
    'पहिलो हरफ।\nदोस्रो हरफ।',
  ];
  for (const text of corpus) {
    const preeti = unicodeToPreeti(text);
    const back = preetiToUnicode(preeti);
    assert.equal(back, text, `Round-trip failed for ${JSON.stringify(text)} -> ${JSON.stringify(preeti)}`);
  }
});

test('performance: 2,000-word document converts in under 10 ms', () => {
  const sentenceUni = 'नेपालमा शिक्षाको विकास र अन्तर्राष्ट्रिय विद्यार्थी कार्यक्रमको निर्णय समयमा गर्नुहोस्। ';
  // 10 words per sentence * 200 = 2,000 words
  const docUni = sentenceUni.repeat(200).trim();
  const docPreeti = unicodeToPreeti(docUni);

  // Warm up JIT
  preetiToUnicode(docPreeti);
  unicodeToPreeti(docUni);

  const t0 = performance.now();
  const outUni = preetiToUnicode(docPreeti);
  const dtP2U = performance.now() - t0;

  const t1 = performance.now();
  const outPreeti = unicodeToPreeti(docUni);
  const dtU2P = performance.now() - t1;

  assert.equal(outUni, docUni);
  assert.equal(outPreeti, docPreeti);
  assert.ok(dtP2U < 10, `preetiToUnicode took ${dtP2U.toFixed(2)} ms (>= 10 ms)`);
  assert.ok(dtU2P < 10, `unicodeToPreeti took ${dtU2P.toFixed(2)} ms (>= 10 ms)`);
});

test('legacy font registry: lists built-in fonts and matches family variants', () => {
  const ids = getLegacyFonts().map((f) => f.id);
  assert.deepEqual(ids.slice(0, 5), ['preeti', 'kantipur', 'pcs_nepali', 'fontasy_himali', 'sagarmatha']);

  assert.equal(matchLegacyFont('Preeti Bold')?.id, 'preeti');
  assert.equal(matchLegacyFont('Kantipur')?.id, 'kantipur');
  assert.equal(matchLegacyFont('KANTIPUR-Regular')?.id, 'kantipur');
  assert.equal(matchLegacyFont('PCS Nepali')?.id, 'pcs_nepali');
  assert.equal(matchLegacyFont('PCS_Nepali Bold')?.id, 'pcs_nepali');
  assert.equal(matchLegacyFont('PCSNepali')?.id, 'pcs_nepali');
  assert.equal(matchLegacyFont('Fontasy Himali')?.id, 'fontasy_himali');
  assert.equal(matchLegacyFont('Fontasy Himali TT')?.id, 'fontasy_himali');
  assert.equal(matchLegacyFont('Himali Bold')?.id, 'fontasy_himali');
  assert.equal(matchLegacyFont('Sagarmatha')?.id, 'sagarmatha');
  assert.equal(matchLegacyFont('Sagarmatha-Regular')?.id, 'sagarmatha');

  assert.equal(isLegacyFont('Kantipur'), true);
  assert.equal(isLegacyFont('Calibri'), false);
  assert.equal(isLegacyFont('Noto Sans Devanagari'), false);
  assert.equal(isLegacyFont('Ananda'), false);
  assert.equal(isLegacyFont(null), false);
  assert.equal(matchLegacyFont(''), null);
});

test('legacyToUnicode: applies per-font glyph deltas layered over shared reordering pipeline', () => {
  // Shared Nepali text works across all 5 legacy fonts
  for (const id of ['preeti', 'kantipur', 'pcs_nepali', 'fontasy_himali', 'sagarmatha']) {
    assert.equal(legacyToUnicode('g]kfndf lzIffsf] ljsf;', id), 'नेपालमा शिक्षाको विकास', `shared phrase for ${id}`);
  }

  // Kantipur deltas
  assert.equal(legacyToUnicode('¬', 'kantipur'), 'ॐ');
  assert.equal(legacyToUnicode('¤/', 'kantipur'), 'घर');
  assert.equal(legacyToUnicode('k|m', 'kantipur'), 'फ्र');
  assert.equal(legacyToUnicode('´f', 'kantipur'), 'झ');
  assert.equal(legacyToUnicode('æg]kfnÆ', 'kantipur'), '“नेपाल”');
  assert.equal(legacyToUnicode('Ö', 'kantipur'), '=');

  // PCS Nepali deltas
  assert.equal(legacyToUnicode('¢f/f', 'pcs_nepali'), 'द्वारा');
  assert.equal(legacyToUnicode("a'¤", 'pcs_nepali'), 'बुद्ध');
  assert.equal(legacyToUnicode('²', 'pcs_nepali'), 'द्म');
  assert.equal(legacyToUnicode('³', 'pcs_nepali'), 'हृ');
  assert.equal(legacyToUnicode('¶d', 'pcs_nepali'), 'क्रम');
  assert.equal(legacyToUnicode('¹', 'pcs_nepali'), 'ह्म');

  // Fontasy Himali deltas
  assert.equal(legacyToUnicode('Åf/f', 'fontasy_himali'), 'द्वारा');
  assert.equal(legacyToUnicode('À', 'fontasy_himali'), 'ह्य');
  assert.equal(legacyToUnicode('Á', 'fontasy_himali'), 'ह्म');
  assert.equal(legacyToUnicode('Ò', 'fontasy_himali'), 'क्त');
  assert.equal(legacyToUnicode('É', 'fontasy_himali'), 'ट्ट');
  assert.equal(legacyToUnicode('¬', 'fontasy_himali'), 'ॐ');

  // Sagarmatha deltas
  assert.equal(legacyToUnicode('Åf/f', 'sagarmatha'), 'द्वारा');
  assert.equal(legacyToUnicode('Ò', 'sagarmatha'), 'क्त');
  assert.equal(legacyToUnicode('¶d', 'sagarmatha'), 'क्रम');
  assert.equal(legacyToUnicode('¬', 'sagarmatha'), 'ॐ');

  // Auto defaults to Preeti for raw text
  assert.equal(legacyToUnicode('g]kfn', 'auto'), 'नेपाल');
});

test('registerLegacyFont: supports pluggable custom legacy fonts', () => {
  registerLegacyFont({
    id: 'test_custom_legacy',
    label: 'Test Custom',
    match: /^test\s+custom/i,
    multiOverrides: [['@@', 'क्ष']],
    charOverrides: { '¤': 'ॐ' },
  });
  assert.equal(getLegacyFont('test_custom_legacy')?.label, 'Test Custom');
  assert.equal(matchLegacyFont('Test Custom Bold')?.id, 'test_custom_legacy');
  assert.equal(legacyToUnicode('@@ ¤ g]kfn', 'test_custom_legacy'), 'क्ष ॐ नेपाल');
});
