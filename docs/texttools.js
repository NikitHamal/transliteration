// Nepali writing tools for text that is already typed. Runs fully offline.
//   fix(text)     spelling (hrasva/dirgha, ब/व, dropped halanta, हरु), postpositions and honorific verbs written apart,
//                 danda and punctuation spacing
//   formal(text)  तिमी/तँ and ऊ/उनी speech raised to the तपाईं/उहाँ register, verbs conjugated to match
//   summary(text) extractive summary: keeps the sentences that carry the paragraph's main words
// Rules: texttools.json. Word frequencies: the transliteration lexicon (lex_ne.tsv), passed in as a Map.
// Output matches the Android keyboard and desktop engines exactly (tests/texttools_vectors.json).

import { hdkey } from './tlm.js';

const TOKEN = /[ऀ-ॣॱ-ॿ‌‍]+|[0-9०-९]+|\s+|./gsu;
const WORD = /^[ऀ-ॣॱ-ॿ]+$/u;
const DEV_WORD = /[ऀ-ॣॱ-ॿ]+/gu;
const SPACE = /^\s+$/u;
const SPLIT = /(?<=[।?!॥])\s+|\n+/u;
const SENT_END = new Set(['।', '?', '!', '\n', '॥']);
const FINAL_NEXT = new Set(['न', 'है', 'ल', 'त', ',']);
const AFTER_PUNCT = new Set(['।', '?', '!', ',']);
const SUBJ_EXCLUDE = ['को', 'का', 'की', 'लाई', 'सँग'];
const PERFECT_AUX3 = new Set(['छ', 'छन्', 'थियो', 'थिए']);
const PARTICIPLES = [['ेको', true], ['ेका', true], ['ेकी', true], ['एको', false], ['एका', false], ['एकी', false]];

// Contextual Byakaran agreement constants (shared 1:1 with desktop/crates/tlm-core/src/texttools.rs)
const LM_WEIGHT = 0.6;
const LM_LAM = 0.85;
const FIXKEY_TOP_K = 5;

const CLAUSE_BREAK_PUNCT = new Set(['।', '?', '!', '॥', ',', ';', ':', '(', ')', '[', ']', '—', '–', '-', '"', "'", '“', '”', '‘', '’']);
const SVA_RESET_PUNCT = new Set(['।', '?', '!', '॥', ',', ';', ':', '(', ')', '[', ']', '—', '–']);
const SVA_CLAUSE_FINAL_NEXT = new Set([
  '।', '?', '!', '॥', ',', ';', ':', ')', ']', '"', "'", '”', '’',
  'न', 'है', 'ल', 'त', 'नि', 'कि', 'तर', 'अनि', 'किनभने', 'किनकि', 'त्यसैले', 'भनेर', 'भनी', 'र',
]);
const SVA_SUBORD = new Set([
  'कि', 'तर', 'किनभने', 'किनकि', 'अनि', 'त्यसैले', 'भने', 'जब', 'जसले', 'जुन',
  'जसको', 'जसमा', 'जहाँ', 'तैपनि', 'तापनि', 'अर्थात्', 'वा', 'अथवा', 'नत्र',
  'यद्यपि', 'जबकि', 'भन्ने', 'भनेर', 'भनी',
]);
const KI_PARTICLES = new Set([
  'र', 'तर', 'कि', 'अनि', 'भने', 'जब', 'अब', 'त', 'नि', 'पनि', 'के', 'कसरी', 'किन',
  'भोलि', 'आज', 'हिजो', 'अहिले', 'फेरि', 'चाहिँ', 'बिना', 'लागि', 'त्यसैले', 'किनभने',
  'किनकि', 'जसले', 'तैपनि', 'तापनि', 'अर्थात्', 'वा', 'अथवा', 'नत्र', 'यद्यपि', 'जबकि',
  'पछि', 'अगाडि', 'अघि', 'गर्दा', 'हुँदा', 'भनेर', 'भनी', 'भन्ने',
]);
const KI_VERB_SUFFIXES = [
  'नुहुन्छ', 'नुभयो', 'नुहुन्थ्यो', 'नुहुन्न', 'नुभएन', 'नुहोस्', 'नुहोला', 'नुहुनेछ',
  'थियौं', 'थियौँ', 'थिएनन्', 'थिएन', 'थिएँ', 'थियौ', 'थिइन्', 'थियो', 'थिए',
  'छैनौं', 'छैनौँ', 'छैनन्', 'छैनौ', 'छैनस्', 'छैन', 'छौं', 'छौँ', 'छिन्', 'छन्', 'छौ', 'छस्', 'छु', 'छ',
  'दैनौं', 'दैनौँ', 'दैनन्', 'दैनौ', 'दैनस्', 'दैन', 'होइन', 'हुन्छ', 'हुन्न', 'हुन्', 'हो', 'भो',
  'यौं', 'यौँ', 'यौ', 'यो', 'एँ', 'ेँ', 'ला', 'नस्', 'एस्', 'इस्', 'नुस्', 'ओस्', 'ोस्',
  'इयो', 'ियो', 'िन्', 'एनन्', 'एन', 'ेनन्', 'ेन', 'थ्यो', 'थे', 'थिन्',
];
const FEM_KINSHIP = new Set([
  'आमा', 'दिदी', 'बहिनी', 'छोरी', 'श्रीमती', 'पत्नी', 'बुहारी', 'भाउजू', 'भाउजु', 'काकी',
  'माइजू', 'माइजु', 'फुपू', 'फुपु', 'सानीमा', 'ठूलीआमा', 'ठुलीआमा', 'हजुरआमा', 'नातिनी',
  'भतिजी', 'भान्जी', 'साली', 'सासू', 'सासु', 'नन्द', 'आमाजू', 'आमाजु', 'प्रेमिका', 'दुलही', 'बेहुली',
]);
const CASE_SUFFIXES = ['लाई', 'सँग', 'संग', 'बाट', 'ले', 'को', 'का', 'की', 'मा'];
const INSTITUTIONAL_NOUNS = new Set([
  'समूह', 'समाज', 'सङ्घ', 'संघ', 'संस्था', 'समिति', 'परिषद्', 'परिषद', 'केन्द्र', 'क्लब',
  'मञ्च', 'मंच', 'अभियान', 'कार्यक्रम', 'दिवस', 'कोष', 'आयोग', 'मन्त्रालय', 'विभाग',
  'पार्टी', 'दल', 'महासङ्घ', 'महासंघ', 'प्रतिष्ठान', 'निकाय', 'संगठन', 'सङ्गठन', 'टोली',
  'परियोजना', 'योजना', 'पुरस्कार', 'छात्रवृत्ति', 'भवन', 'विद्यालय', 'अस्पताल',
]);
const POSS_FEM = {
  'मेरो': 'मेरी', 'तिम्रो': 'तिम्री', 'तेरो': 'तेरी', 'हाम्रो': 'हाम्री',
  'उसको': 'उसकी', 'उनको': 'उनकी', 'उहाँको': 'उहाँकी', 'तपाईंको': 'तपाईंकी', 'तपाईँको': 'तपाईँकी',
};
const POSS_PL = {
  'मेरो': 'मेरा', 'तिम्रो': 'तिम्रा', 'तेरो': 'तेरा', 'हाम्रो': 'हाम्रा',
  'उसको': 'उसका', 'उनको': 'उनका', 'उहाँको': 'उहाँका', 'तपाईंको': 'तपाईंका', 'तपाईँको': 'तपाईँका',
};
const PARTICIPLE_KO_GUARDS = ['नुभएको', 'िएको', 'ेको', 'एको'];
const ATTRIBUTIVE_PART_SUFFIXES = ['नुभएको', 'नुभएका', 'नुभएकी', 'ेको', 'ेका', 'ेकी', 'एको', 'एका', 'एकी'];
const HON_PART_SUFFIXES = ['नुभएको', 'नुभएका', 'नुभएकी', 'नुहुँदै', 'नुहुने'];
const AUX_AFTER_PART = new Set([
  'छ', 'छु', 'छौ', 'छौं', 'छौँ', 'छस्', 'छन्', 'छिन्',
  'छैन', 'छैनँ', 'छैनौ', 'छैनौं', 'छैनौँ', 'छैनस्', 'छैनन्',
  'थियो', 'थिए', 'थिएँ', 'थियौ', 'थियौं', 'थियौँ', 'थिइस्', 'थिइन्', 'थिएन', 'थिएनँ', 'थिएनौ', 'थिएनौं', 'थिएनौँ', 'थिएनस्', 'थिएनन्',
  'हो', 'हुँ', 'हौ', 'हौं', 'हौँ', 'हुन्', 'होइन', 'हुनुहुन्छ', 'हुनुहुन्थ्यो', 'हुनुहुन्न',
  'रहेछ', 'रहेछन्', 'रहेछु', 'रहेछौ', 'रहेछौं', 'होला', 'होलान्', 'पर्छ', 'पर्दैन',
]);
const OBLIQUE_NEXT_POST = new Set(['लाई', 'को', 'का', 'की', 'सँग', 'संग', 'बाट', 'देखि', 'भन्दा', 'सित', 'प्रति', 'मा']);
const IMPERSONAL_VERBS = new Set(['पर्छ', 'पर्दैन', 'पर्यो', 'पर्‍यो', 'लाग्छ', 'लाग्यो', 'चाहिन्छ', 'चाहियो']);

// Subject table: word -> [personCode, isErgative]
const SUBJECT_MAP = {
  'म': ['1s', false], 'मैले': ['1s', true],
  'हामी': ['1p', false], 'हामीले': ['1p', true], 'हामीहरू': ['1p', false], 'हामीहरूले': ['1p', true],
  'तिमी': ['2m', false], 'तिमीले': ['2m', true], 'तिमीहरू': ['2m', false], 'तिमीहरूले': ['2m', true],
  'तँ': ['2l', false], 'तैँले': ['2l', true], 'तैंले': ['2l', true], 'तँले': ['2l', true],
  'तपाईं': ['2h', false], 'तपाईँ': ['2h', false], 'तपाईंले': ['2h', true], 'तपाईँले': ['2h', true],
  'तपाईंहरू': ['2h', false], 'तपाईँहरू': ['2h', false], 'तपाईंहरूले': ['2h', true], 'तपाईँहरूले': ['2h', true],
  'ऊ': ['3s', false], 'उसले': ['3s', true],
  'उनी': ['3p', false], 'उनले': ['3p', true], 'उनीहरू': ['3p', false], 'उनीहरूले': ['3p', true],
  'तिनी': ['3p', false], 'तिनले': ['3p', true], 'तिनीहरू': ['3p', false], 'तिनीहरूले': ['3p', true],
  'उहाँ': ['3h', false], 'उहाँले': ['3h', true], 'उहाँहरू': ['3h', false], 'उहाँहरूले': ['3h', true],
};

// Closed verb paradigms: each paradigm maps person -> canonical form and acceptable forms
const CLOSED_PARADIGMS = [
  // Present copula/aux छ
  {
    honAuxGuard: true,
    forms: { '1s': ['छु'], '1p': ['छौं', 'छौँ'], '2m': ['छौ'], '2l': ['छस्'], '2h': ['हुनुहुन्छ'], '3h': ['हुनुहुन्छ'], '3s': ['छ', 'छिन्'], '3p': ['छन्', 'छिन्'] },
  },
  // Present negative छैन
  {
    honAuxGuard: true,
    forms: { '1s': ['छैनँ'], '1p': ['छैनौं', 'छैनौँ'], '2m': ['छैनौ'], '2l': ['छैनस्'], '2h': ['हुनुहुन्न'], '3h': ['हुनुहुन्न'], '3s': ['छैन'], '3p': ['छैनन्'] },
  },
  // Past copula/aux थियो
  {
    honAuxGuard: true,
    forms: { '1s': ['थिएँ'], '1p': ['थियौं', 'थियौँ'], '2m': ['थियौ'], '2l': ['थिइस्'], '2h': ['हुनुहुन्थ्यो'], '3h': ['हुनुहुन्थ्यो'], '3s': ['थियो', 'थिइन्', 'थिई'], '3p': ['थिए', 'थिइन्'] },
  },
  // Past negative थिएन
  {
    honAuxGuard: true,
    forms: { '1s': ['थिएनँ'], '1p': ['थिएनौं', 'थिएनौँ'], '2m': ['थिएनौ'], '2l': ['थिएनस्'], '2h': ['हुनुहुन्थेन'], '3h': ['हुनुहुन्थेन'], '3s': ['थिएन'], '3p': ['थिएनन्'] },
  },
  // Irregular जानु past
  {
    forms: { '1s': ['गएँ'], '1p': ['गयौं', 'गयौँ'], '2m': ['गयौ'], '2l': ['गइस्'], '2h': ['जानुभयो'], '3h': ['जानुभयो'], '3s': ['गयो', 'गइन्'], '3p': ['गए', 'गइन्'] },
  },
  // Irregular जानु past negative
  {
    forms: { '1s': ['गइनँ'], '1p': ['गएनौं', 'गएनौँ'], '2m': ['गएनौ'], '2l': ['गएनस्'], '2h': ['जानुभएन'], '3h': ['जानुभएन'], '3s': ['गएन'], '3p': ['गएनन्', 'गइनन्'] },
  },
  // Irregular आउनु past
  {
    forms: { '1s': ['आएँ'], '1p': ['आयौं', 'आयौँ'], '2m': ['आयौ'], '2l': ['आइस्'], '2h': ['आउनुभयो'], '3h': ['आउनुभयो'], '3s': ['आयो', 'आइन्'], '3p': ['आए', 'आइन्'] },
  },
  // Irregular आउनु past negative
  {
    forms: { '1s': ['आइनँ'], '1p': ['आएनौं', 'आएनौँ'], '2m': ['आएनौ'], '2l': ['आएनस्'], '2h': ['आउनुभएन'], '3h': ['आउनुभएन'], '3s': ['आएन'], '3p': ['आएनन्', 'आइनन्'] },
  },
];

// Regular verb paradigms: [isConsonantStem, formsByPerson]
const REGULAR_PARADIGMS = [
  // Present affirmative (consonant stem)
  [true, { '1s': ['्छु'], '1p': ['्छौं', '्छौँ'], '2m': ['्छौ'], '2l': ['्छस्'], '2h': ['्नुहुन्छ'], '3h': ['्नुहुन्छ'], '3s': ['्छ', '्छिन्'], '3p': ['्छन्', '्छिन्'] }],
  // Present affirmative (vowel stem न्छ)
  [false, { '1s': ['न्छु'], '1p': ['न्छौं', 'न्छौँ'], '2m': ['न्छौ'], '2l': ['न्छस्'], '2h': ['नुहुन्छ'], '3h': ['नुहुन्छ'], '3s': ['न्छ', 'न्छिन्'], '3p': ['न्छन्', 'न्छिन्'] }],
  // Present affirmative (vowel stem ँछ)
  [false, { '1s': ['ँछु'], '1p': ['ँछौं', 'ँछौँ'], '2m': ['ँछौ'], '2l': ['ँछस्'], '2h': ['नुहुन्छ'], '3h': ['नुहुन्छ'], '3s': ['ँछ', 'ँछिन्'], '3p': ['ँछन्', 'ँछिन्'] }],
  // Present negative (consonant stem)
  [true, { '1s': ['्दिनँ'], '1p': ['्दैनौं', '्दैनौँ'], '2m': ['्दैनौ'], '2l': ['्दैनस्'], '2h': ['्नुहुन्न'], '3h': ['्नुहुन्न'], '3s': ['्दैन', '्दिनन्'], '3p': ['्दैनन्', '्दिनन्'] }],
  // Present negative (vowel stem ँदैन)
  [false, { '1s': ['ँदिनँ'], '1p': ['ँदैनौं', 'ँदैनौँ'], '2m': ['ँदैनौ'], '2l': ['ँदैनस्'], '2h': ['नुहुन्न'], '3h': ['नुहुन्न'], '3s': ['ँदैन', 'ँदिनन्'], '3p': ['ँदैनन्', 'ँदिनन्'] }],
  // Present negative (vowel stem न्दैन)
  [false, { '1s': ['न्दिनँ'], '1p': ['न्दैनौं', 'न्दैनौँ'], '2m': ['न्दैनौ'], '2l': ['न्दैनस्'], '2h': ['नुहुन्न'], '3h': ['नुहुन्न'], '3s': ['न्दैन', 'न्दिनन्'], '3p': ['न्दैनन्', 'न्दिनन्'] }],
  // Past affirmative (consonant stem)
  [true, { '1s': ['ें', 'ेँ'], '1p': ['्यौं', '्यौँ'], '2m': ['्यौ'], '2l': ['िस्'], '2h': ['्नुभयो'], '3h': ['्नुभयो'], '3s': ['्यो', 'िन्'], '3p': ['े', 'िन्'] }],
  // Past affirmative (vowel stem)
  [false, { '1s': ['एँ'], '1p': ['यौं', 'यौँ'], '2m': ['यौ'], '2l': ['इस्'], '2h': ['नुभयो'], '3h': ['नुभयो'], '3s': ['यो', 'इन्'], '3p': ['ए', 'इन्'] }],
  // Past negative (consonant stem)
  [true, { '1s': ['िनँ'], '1p': ['ेनौं', 'ेनौँ'], '2m': ['ेनौ'], '2l': ['ेनस्'], '2h': ['्नुभएन'], '3h': ['्नुभएन'], '3s': ['ेन', 'िनन्'], '3p': ['ेनन्', 'िनन्'] }],
  // Past negative (vowel stem)
  [false, { '1s': ['इनँ'], '1p': ['एनौं', 'एनौँ'], '2m': ['एनौ'], '2l': ['एनस्'], '2h': ['नुभएन'], '3h': ['नुभएन'], '3s': ['एन', 'इनन्'], '3p': ['एनन्', 'इनन्'] }],
  // Past habitual (consonant stem)
  [true, { '1s': ['्थें', '्थेँ'], '1p': ['्थ्यौं', '्थ्यौँ'], '2m': ['्थ्यौ'], '2l': ['्थिस्'], '2h': ['्नुहुन्थ्यो'], '3h': ['्नुहुन्थ्यो'], '3s': ['्थ्यो', '्थिन्'], '3p': ['्थे', '्थिन्'] }],
  // Past habitual (vowel stem)
  [false, { '1s': ['न्थें', 'न्थेँ'], '1p': ['न्थ्यौं', 'न्थ्यौँ'], '2m': ['न्थ्यौ'], '2l': ['न्थिस्'], '2h': ['नुहुन्थ्यो'], '3h': ['नुहुन्थ्यो'], '3s': ['न्थ्यो', 'न्थिन्'], '3p': ['न्थे', 'न्थिन्'] }],
  // Future (consonant stem)
  [true, { '1s': ['्नेछु'], '1p': ['्नेछौं', '्नेछौँ'], '2m': ['्नेछौ'], '2l': ['्नेछस्'], '2h': ['्नुहुनेछ'], '3h': ['्नुहुनेछ'], '3s': ['्नेछ', '्नेछिन्'], '3p': ['्नेछन्', '्नेछिन्'] }],
  // Future (vowel stem)
  [false, { '1s': ['नेछु'], '1p': ['नेछौं', 'नेछौँ'], '2m': ['नेछौ'], '2l': ['नेछस्'], '2h': ['नुहुनेछ'], '3h': ['नुहुनेछ'], '3s': ['नेछ', 'नेछिन्'], '3p': ['नेछन्', 'नेछिन्'] }],
];

// Flatten regular suffix table sorted by descending suffix length for greedy matching
const REGULAR_MATCHERS = [];
for (const [isCons, forms] of REGULAR_PARADIGMS) {
  const seen = new Set();
  for (const list of Object.values(forms)) {
    for (const suf of list) {
      if (seen.has(suf)) continue;
      seen.add(suf);
      REGULAR_MATCHERS.push({ suf, isCons, forms });
    }
  }
}
REGULAR_MATCHERS.sort((a, b) => b.suf.length - a.suf.length);

function isFemKinship(w) {
  if (!w) return false;
  if (FEM_KINSHIP.has(w)) return true;
  for (const s of CASE_SUFFIXES) {
    if (w.length > s.length && w.endsWith(s) && FEM_KINSHIP.has(w.slice(0, -s.length))) return true;
  }
  return false;
}

function isInstitutionalNoun(w) {
  if (!w) return false;
  if (INSTITUTIONAL_NOUNS.has(w)) return true;
  if (w.endsWith('हरू') && INSTITUTIONAL_NOUNS.has(w.slice(0, -3))) return true;
  for (const s of CASE_SUFFIXES) {
    if (w.length > s.length && w.endsWith(s)) {
      const stem = w.slice(0, -s.length);
      if (INSTITUTIONAL_NOUNS.has(stem) || (stem.endsWith('हरू') && INSTITUTIONAL_NOUNS.has(stem.slice(0, -3)))) return true;
    }
  }
  return false;
}

function isExplicitPluralNoun(w) {
  if (!w) return false;
  if (w.length >= 5 && w.endsWith('हरू')) return true;
  for (const s of CASE_SUFFIXES) {
    if (w.length >= s.length + 5 && w.endsWith('हरू' + s)) return true;
  }
  return false;
}

function prevNonSpaceInLine(arr, i) {
  for (let k = i - 1; k >= 0; k--) {
    const t = arr[k];
    if (t === '') continue;
    if (t.includes('\n')) return null;
    if (!isSpace(t)) return t;
  }
  return null;
}

function nextNonSpaceInLine(arr, i) {
  for (let k = i + 1; k < arr.length; k++) {
    const t = arr[k];
    if (t === '') continue;
    if (t.includes('\n')) return null;
    if (!isSpace(t)) return t;
  }
  return null;
}

function prevWordAdjacent(arr, i) {
  const t = prevNonSpaceInLine(arr, i);
  return t != null && isWord(t) ? t : null;
}

function nextWordAdjacent(arr, i) {
  const t = nextNonSpaceInLine(arr, i);
  return t != null && isWord(t) ? t : null;
}

export { hdkey };
export const norm = (s) => s.normalize('NFC').replaceAll('र्‍', 'र्');
export const tokens = (s) => s.match(TOKEN) || [];
export const isWord = (t) => t.length > 0 && WORD.test(t);
const isSpace = (t) => t.length > 0 && SPACE.test(t);
export const fixkey = (w) => hdkey(w).replaceAll('ब', 'व');
const cmpStr = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const roundHalfEven = (x) => { const r = Math.round(x); return Math.abs(x % 1) === 0.5 && r % 2 !== 0 ? r - 1 : r; };

function sentences(toks) {
  const out = []; let start = 0;
  toks.forEach((t, i) => { if (SENT_END.has(t) || t.includes('\n')) { out.push([start, i + 1]); start = i + 1; } });
  if (start < toks.length) out.push([start, toks.length]);
  return out;
}

export function parseLexiconFreq(tsv) {
  const freq = new Map();
  for (const l of tsv.split('\n')) { const p = l.split('\t'); if (p.length >= 2) freq.set(p[0], parseInt(p[1], 10)); }
  return freq;
}

export async function createTextToolsFrom({ rules, transliterator, loadLexicon, lm, freqtab }) {
  const freq = transliterator?.lex?.ne?.freq || parseLexiconFreq(await loadLexicon());
  return new TextTools(rules, freq, {
    lm: lm ?? transliterator?.lm ?? null,
    freqtab: freqtab ?? transliterator?.ft ?? null,
  });
}

export class TextTools {
  /** rules: parsed texttools.json; freq: Map word -> count (the lexicon's); opts: optional { lm, freqtab }. */
  constructor(rules, freq, opts = null) {
    this.F = rules.formal; this.X = rules.fix; this.S = rules.summary; this.freq = freq;
    this.lm = opts?.lm ?? null;
    this.freqtab = opts?.freqtab ?? null;
    this.hasContext = Boolean(this.lm || this.freqtab);
    const ends = (a) => a.map(([s, k, h]) => ({ s, c: k === 'c', h })).sort((x, y) => y.s.length - x.s.length);   // stable
    this.endings2 = ends(this.F.endings2); this.endings3 = ends(this.F.endings3);
    this.pronSuffixes = new Set(this.F.pron_suffixes); this.fpp = new Set(this.F.first_person_plural);
    this.post = new Set(this.X.postpositions); this.honAux = new Set(this.X.honorific_aux);
    this.punctSpace = new Set(this.X.space_before_punct); this.qKo = new Set(this.X.question_ko); this.qCop = new Set(this.X.copula_after_question);
    this.stop = new Set(this.S.stop);
    // fixkey -> most frequent spelling (or top-5 spellings when contextual LM/FreqTab is provided)
    const floor = Math.min(this.X.snap_min_tgt_freq, this.X.halanta_min_freq);
    const rows = [...freq].filter(([, c]) => c >= floor).sort((a, b) => b[1] - a[1] || cmpStr(a[0], b[0]));
    this.best = new Map();
    this.cands = this.hasContext ? new Map() : null;
    for (const [w] of rows) {
      const k = fixkey(w);
      if (!this.best.has(k)) this.best.set(k, w);
      if (this.cands) {
        let arr = this.cands.get(k);
        if (!arr) { arr = [w]; this.cands.set(k, arr); }
        else if (arr.length < FIXKEY_TOP_K) arr.push(w);
      }
    }
  }

  static async load(rulesUrl, freq, opts = null) { return new TextTools(await (await fetch(rulesUrl)).json(), freq, opts); }

  f(w) { return w == null ? 0 : this.freq.get(w) || 0; }

  // ---------------------------------------------------------------- Formal
  infOk(stem) { return this.f(stem + 'नु') >= this.F.infinitive_min_freq; }

  conj(w, ends) {
    for (const e of ends) {
      if (w.length > e.s.length && w.endsWith(e.s)) {
        const pre = w.slice(0, w.length - e.s.length), stem = e.c ? pre + '्' : pre;
        if (this.infOk(stem)) return stem + e.h;
      }
    }
    return null;
  }

  pron(w, base, special) {
    if (Object.hasOwn(special, w)) return special[w];
    if (Object.hasOwn(base, w)) return base[w];
    for (const [b, tgt] of Object.entries(base)) {
      if (w.startsWith(b) && this.pronSuffixes.has(w.slice(b.length))) return tgt + w.slice(b.length).replaceAll('हरु', 'हरू');
    }
    return null;
  }

  participle(w) {
    for (const [suf, c] of PARTICIPLES) {
      if (w.length > suf.length && w.endsWith(suf)) {
        const pre = w.slice(0, w.length - suf.length), stem = c ? pre + '्' : pre;
        if (this.infOk(stem)) return stem + 'नुभएको';
      }
    }
    return null;
  }

  formal(text) {
    const F = this.F, has = (o, k) => Object.hasOwn(o, k);
    const toks = tokens(norm(text)), nw = toks.slice();
    for (const [a, b] of sentences(toks)) {
      const idx = []; for (let i = a; i < b; i++) if (isWord(toks[i])) idx.push(i);
      const p2 = new Map(), p3 = new Map();
      for (const i of idx) { p2.set(i, this.pron(toks[i], F.pron2, F.pron2_special)); p3.set(i, this.pron(toks[i], F.pron3, F.pron3_special)); }
      const has2 = idx.some((i) => p2.get(i) != null);
      const has3 = idx.some((i) => p3.get(i) != null && !SUBJ_EXCLUDE.some((s) => toks[i].endsWith(s)));
      const has1pl = idx.some((i) => this.fpp.has(toks[i]));
      for (const i of idx) { if (p2.get(i) != null) nw[i] = p2.get(i); else if (p3.get(i) != null) nw[i] = p3.get(i); }
      idx.forEach((i, k) => {
        const w = toks[i];
        if (p2.get(i) != null || p3.get(i) != null) return;
        let nxt = null; for (let j = i + 1; j < b; j++) if (!isSpace(toks[j])) { nxt = toks[j]; break; }
        const fin = nxt == null || SENT_END.has(nxt) || FINAL_NEXT.has(nxt);
        const prev = k > 0 ? idx[k - 1] : null;
        if (prev != null && has(F.perfect_aux2, w) && !has1pl && p2.get(prev) == null && p3.get(prev) == null) {
          const part = this.participle(toks[prev]);
          if (part) { nw[prev] = part; nw[i] = F.perfect_aux2[w]; return; }
        }
        if (has(F.irregular2, w)) { nw[i] = F.irregular2[w]; return; }
        if (has(F.copula2, w) && !(has1pl && w.endsWith('ौ'))) { nw[i] = F.copula2[w]; return; }
        if (!(has1pl && (w.endsWith('ौ') || w.endsWith('ौं')))) { const c = this.conj(w, this.endings2); if (c) { nw[i] = c; return; } }
        if (fin) {
          const neg = w.startsWith('न') && has(F.imperative, w.slice(1));
          if (has(F.imperative, w) || neg) nw[i] = neg && !has(F.imperative, w) ? 'न' + F.imperative[w.slice(1)] : F.imperative[w];
        }
      });
      // third person: raise the clause-final verb when the subject is ऊ/उनी and no second-person subject
      if (has3 && !has2 && idx.length) {
        const i = idx[idx.length - 1], w = toks[i];
        if (nw[i] === w) {
          const prev = idx.length > 1 ? idx[idx.length - 2] : null;
          const part = prev != null && PERFECT_AUX3.has(w) && nw[prev] === toks[prev] ? this.participle(toks[prev]) : null;
          if (part) { nw[prev] = part; nw[i] = w === 'छ' || w === 'छन्' ? 'छ' : 'थियो'; }
          else if (has(F.irregular3, w)) nw[i] = F.irregular3[w];
          else if (has(F.copula3, w)) nw[i] = F.copula3[w];
          else { const c = this.conj(w, this.endings3); if (c) nw[i] = c; }
        }
      }
    }
    return nw.join('');
  }

  // ---------------------------------------------------------------- Fix
  priorScore(w) {
    if (this.freqtab != null) {
      const lf = this.freqtab.logf(w);
      if (lf != null) return lf;
    }
    return Math.log(Math.max(this.f(w), 0.5));
  }

  fixWord(w0, prev = null, next = null) {
    const X = this.X;
    if (Object.hasOwn(X.replace, w0)) return X.replace[w0];
    let w = w0;
    for (const [a, b] of X.suffix_replace) {
      const j = w.indexOf(a);
      if (j > 0) {
        const rest = w.slice(j + a.length);
        // हरु is never right; संग only after a word that stands on its own: आफूसंग -> आफूसँग, but प्रसंग stays
        if ((rest === '' || this.post.has(rest)) && (a === 'हरु' || (this.f(w) < X.suffix_min_stem_freq && this.f(w.slice(0, j)) >= X.suffix_min_stem_freq))) w = w.slice(0, j) + b + rest;
      }
    }
    const fw = this.f(w);
    if (fw < X.snap_protect_freq && w.length >= 4) {
      const h = w + '्', fh = this.f(h);   // h: a dropped halanta, पढ्छन -> पढ्छन्
      const halantaOk = 'नतदमक'.includes(w[w.length - 1]) && fh >= X.halanta_min_freq && fh >= X.snap_ratio * fw;
      if (!this.hasContext) {
        const t = this.best.get(fixkey(w)) ?? null;
        if (halantaOk && fh > this.f(t)) return h;
        const ft = this.f(t);
        // a rare spelling snaps to a far more common one with the same sounds; an anusvara/chandrabindu swap is a style choice
        if (t != null && t !== w && ft >= X.snap_min_tgt_freq && (fw <= X.snap_max_src_freq || ft >= X.snap_ratio * fw) &&
          t.replaceAll('ँ', 'ं') !== w.replaceAll('ँ', 'ं')) return t;
      } else {
        const eligible = [w];
        if (halantaOk) eligible.push(h);
        const wNormNasal = w.replaceAll('ँ', 'ं');
        const fkCands = this.cands.get(fixkey(w));
        if (fkCands) {
          for (const t of fkCands) {
            if (t === w || eligible.includes(t)) continue;
            const ft = this.f(t);
            if (ft >= X.snap_min_tgt_freq && (fw <= X.snap_max_src_freq || ft >= X.snap_ratio * fw) &&
              t.replaceAll('ँ', 'ं') !== wNormNasal) {
              eligible.push(t);
            }
          }
        }
        if (eligible.length > 1) {
          let bestC = eligible[0], bestScore = -Infinity, bestFreq = this.f(bestC);
          for (const c of eligible) {
            let sc = this.priorScore(c);
            if (this.lm != null) {
              const lpPrev = this.lm.lp(prev, c, LM_LAM);
              const lpNext = next != null ? this.lm.lp(c, next, LM_LAM) : 0;
              sc += LM_WEIGHT * (lpPrev + lpNext);
            }
            const fc = this.f(c);
            if (sc > bestScore || (sc === bestScore && (fc > bestFreq || (fc === bestFreq && cmpStr(c, bestC) < 0)))) {
              bestC = c; bestScore = sc; bestFreq = fc;
            }
          }
          return bestC;
        }
      }
    }
    return w;
  }

  _disambiguateKiPreJoin(nw) {
    const n = nw.length;
    for (let i = 0; i < n; i++) {
      const w = nw[i];
      if (w !== 'कि' && w !== 'की') continue;
      const prev = prevNonSpaceInLine(nw, i);
      const nx = nextNonSpaceInLine(nw, i);
      const prevIsVerb = prev != null && isWord(prev) && KI_VERB_SUFFIXES.some((s) => prev.endsWith(s));
      const validGenitivePrev = prev != null && isWord(prev) && !CLAUSE_BREAK_PUNCT.has(prev) &&
        !KI_PARTICLES.has(prev) && !this.post.has(prev) && !prevIsVerb;
      if (w === 'की') {
        if (!validGenitivePrev && !(nx != null && isFemKinship(nx))) {
          nw[i] = 'कि';
        }
      } else {
        // w === 'कि': convert to feminine genitive की only before kinship nouns after a valid nominal stem
        if (validGenitivePrev && nx != null && isWord(nx) && isFemKinship(nx)) {
          nw[i] = 'की';
        }
      }
    }
  }

  _agreeGenitive(toks) {
    const n = toks.length;
    for (let i = 0; i < n; i++) {
      const w = toks[i];
      if (!isWord(w)) continue;
      let nextIdx = -1;
      for (let k = i + 1; k < n; k++) {
        if (toks[k].includes('\n')) break;
        if (!isSpace(toks[k])) { nextIdx = k; break; }
      }
      if (nextIdx < 0 || !isWord(toks[nextIdx])) continue;
      const nx = toks[nextIdx];
      const nx2 = nextWordAdjacent(toks, nextIdx);
      // 1) Feminine kinship agreement (closed-set possessives + noun+को)
      if (isFemKinship(nx) && !(nx2 != null && isInstitutionalNoun(nx2))) {
        if (Object.hasOwn(POSS_FEM, w)) {
          toks[i] = POSS_FEM[w];
          continue;
        }
        if (w.length > 2 && w.endsWith('को') && !PARTICIPLE_KO_GUARDS.some((g) => w.endsWith(g))) {
          toks[i] = w.slice(0, -2) + 'की';
          continue;
        }
      }
      // 2) Plural agreement for closed-set possessive pronouns before explicit ...हरू nouns
      if (Object.hasOwn(POSS_PL, w) && isExplicitPluralNoun(nx)) {
        toks[i] = POSS_PL[w];
      }
    }
  }

  _conjugateForSubject(w, subj, prevWord) {
    if (w === 'भए' || IMPERSONAL_VERBS.has(w)) return w;
    const isHonSubj = subj === '2h' || subj === '3h';
    const prevIsHonPart = prevWord != null && HON_PART_SUFFIXES.some((s) => prevWord.endsWith(s));
    // Closed verb paradigms (copulas & irregular pasts)
    for (const para of CLOSED_PARADIGMS) {
      let matched = false;
      for (const list of Object.values(para.forms)) {
        if (list.includes(w)) { matched = true; break; }
      }
      if (!matched) continue;
      if (para.honAuxGuard && isHonSubj && prevIsHonPart) return w;
      const allowed = para.forms[subj];
      if (!allowed || allowed.includes(w)) return w;
      return allowed[0];
    }
    // Regular verb paradigms (verified against infinitive lexicon frequency)
    for (const m of REGULAR_MATCHERS) {
      if (w.length <= m.suf.length || !w.endsWith(m.suf)) continue;
      const pre = w.slice(0, w.length - m.suf.length);
      const stem = m.isCons ? pre + '्' : pre;
      if (!this.infOk(stem)) continue;
      const allowed = m.forms[subj];
      if (!allowed || allowed.includes(m.suf)) return w;
      return pre + allowed[0];
    }
    return w;
  }

  _agreeSubjectVerb(toks) {
    const n = toks.length;
    const quoteStack = [];
    let subj = null;
    let subjWordIdx = -10;
    let multiSubj = false;
    let skipCoordPartner = false;
    let wordIdx = 0;
    let prevWord = null;
    let prevPrevWord = null;

    const resetClause = () => {
      subj = null;
      subjWordIdx = -10;
      multiSubj = false;
      skipCoordPartner = false;
    };

    for (let i = 0; i < n; i++) {
      const t = toks[i];
      if (t.includes('\n')) {
        resetClause();
        prevWord = null; prevPrevWord = null;
        continue;
      }
      if (isSpace(t)) continue;

      // Quote stack isolation
      if (t === '"' || t === "'" || t === '“' || t === '”' || t === '‘' || t === '’') {
        const expectedClose = quoteStack.length ? quoteStack[quoteStack.length - 1].close : null;
        if (t === expectedClose) {
          const saved = quoteStack.pop();
          subj = saved.subj; subjWordIdx = saved.subjWordIdx;
          multiSubj = saved.multiSubj; skipCoordPartner = saved.skipCoordPartner;
        } else if (t === '"' || t === "'" || t === '“' || t === '‘') {
          const close = t === '“' ? '”' : t === '‘' ? '’' : t;
          quoteStack.push({ close, subj, subjWordIdx, multiSubj, skipCoordPartner });
          resetClause();
        }
        prevWord = null; prevPrevWord = null;
        continue;
      }

      if (!isWord(t)) {
        if (SVA_RESET_PUNCT.has(t)) {
          resetClause();
        }
        prevWord = null; prevPrevWord = null;
        continue;
      }

      const curWordIdx = wordIdx++;
      const nxTok = nextNonSpaceInLine(toks, i);
      const nxWord = nxTok != null && isWord(nxTok) ? nxTok : null;

      // Subordinating conjunctions (and mid-clause conditional भए) reset clause subject
      if (SVA_SUBORD.has(t) || (t === 'भए' && nxWord != null)) {
        resetClause();
        prevPrevWord = prevWord; prevWord = t;
        continue;
      }

      // Coordination with र
      if (t === 'र') {
        if (nxWord === 'म' || nxWord === 'मैले') {
          // X र म -> resolved to 1p when म/मैले is processed next
        } else if (subj === '1s' && subjWordIdx === curWordIdx - 1) {
          subj = '1p';
          skipCoordPartner = true;
        } else if (subj != null && subjWordIdx === curWordIdx - 1) {
          subj = null;
          multiSubj = true;
          skipCoordPartner = true;
        } else if (prevWord != null && KI_VERB_SUFFIXES.some((s) => prevWord.endsWith(s))) {
          resetClause();
        }
        prevPrevWord = prevWord; prevWord = t;
        continue;
      }

      if (skipCoordPartner) {
        skipCoordPartner = false;
        prevPrevWord = prevWord; prevWord = t;
        continue;
      }

      // Detect closed-set subject pronoun (skipping oblique forms)
      if (Object.hasOwn(SUBJECT_MAP, t) && !(nxWord != null && OBLIQUE_NEXT_POST.has(nxWord))) {
        const [person] = SUBJECT_MAP[t];
        if (!multiSubj) {
          if (person === '1s' && prevWord === 'र' && prevPrevWord != null && !SVA_SUBORD.has(prevPrevWord) &&
            !KI_VERB_SUFFIXES.some((s) => prevPrevWord.endsWith(s))) {
            subj = '1p';
          } else {
            subj = person;
          }
          subjWordIdx = curWordIdx;
        }
        prevPrevWord = prevWord; prevWord = t;
        continue;
      }

      // Reset on relative/attributive participles modifying a following non-auxiliary noun
      if (t.length >= 4 && ATTRIBUTIVE_PART_SUFFIXES.some((s) => t.endsWith(s)) &&
        nxWord != null && !AUX_AFTER_PART.has(nxWord) && !SVA_SUBORD.has(nxWord)) {
        resetClause();
        prevPrevWord = prevWord; prevWord = t;
        continue;
      }

      // Skip conditional verbs before भने
      if (subj != null && !multiSubj && nxWord !== 'भने') {
        const isFinal = nxTok == null || SVA_CLAUSE_FINAL_NEXT.has(nxTok);
        if (isFinal) {
          const updated = this._conjugateForSubject(t, subj, prevWord);
          if (updated !== t) toks[i] = updated;
        }
      }

      prevPrevWord = prevWord; prevWord = toks[i];
    }
  }

  fix(text) {
    const toks = tokens(norm(text)), n = toks.length, nw = toks.slice();
    for (let i = 0; i < n; i++) {
      const w = toks[i];
      if (isWord(w)) {
        const prev = this.hasContext ? prevWordAdjacent(nw, i) : null;
        const next = this.hasContext ? nextWordAdjacent(toks, i) : null;
        nw[i] = this.fixWord(w, prev, next);
      } else if ((w === '|' || w === '.') && i > 0 && (i + 1 === n || isSpace(toks[i + 1]))) {
        const j = !isSpace(toks[i - 1]) || w === '.' ? i - 1 : i - 2;   // a pipe or full stop closing a Devanagari sentence is a danda
        if (j >= 0 && isWord(toks[j]) && !(w === '.' && j !== i - 1)) nw[i] = '।';
      }
    }
    // pre-join standalone कि / की disambiguation (must run before postposition joining)
    this._disambiguateKiPreJoin(nw);
    // join postpositions and honorific auxiliaries written apart (नेपाल को -> नेपालको, गर्नु भयो -> गर्नुभयो)
    for (let i = 2; i < n; i++) {
      const w = nw[i];
      if (!isWord(w) || nw[i - 1] !== ' ') continue;
      let j = i - 2; while (j >= 0 && nw[j] === '') j--;
      if (j < 0 || !isWord(nw[j])) continue;
      const pw = nw[j];
      let nx = null; for (let k = i + 1; k < n; k++) if (nw[k] !== '' && !isSpace(nw[k])) { nx = nw[k]; break; }
      if (this.qKo.has(w) && (nx == null || this.qCop.has(nx) || nx === '?' || nx === '।')) continue;   // interrogative को
      if (this.post.has(w) && !this.post.has(pw)) { nw[i - 1] = ''; nw[i] = w.replaceAll('हरु', 'हरू').replaceAll('संग', 'सँग'); }
      else if (this.honAux.has(w) && pw.endsWith('नु') && pw.length > 3) nw[i - 1] = '';
    }
    // spacing around punctuation
    for (let i = 0; i < n; i++) {
      const w = nw[i];
      if (this.punctSpace.has(w) && i > 0 && isSpace(nw[i - 1]) && !nw[i - 1].includes('\n')) nw[i - 1] = '';
      else if (isSpace(w) && !w.includes('\n') && w.length > 1) nw[i] = ' ';
      else if (AFTER_PUNCT.has(w) && i + 1 < n && isWord(nw[i + 1])) nw[i] = w + ' ';
    }
    // contextual Byakaran agreement over cleanly joined tokens
    const joined = tokens(nw.join(''));
    this._agreeGenitive(joined);
    this._agreeSubjectVerb(joined);
    return joined.join('');
  }

  // ---------------------------------------------------------------- Summary (extractive)
  stem(w) { for (const s of this.S.strip_suffixes) if (w.endsWith(s) && w.length > s.length + 1) return w.slice(0, w.length - s.length); return w; }

  summary(text) {
    const S = this.S, t = norm(text).trim();
    const parts = t.split(SPLIT).map((p) => p.trim()).filter(Boolean);
    if (parts.length <= 2) return t;
    const bags = parts.map((p) => (p.match(DEV_WORD) || []).filter((w) => !this.stop.has(w) && w.length > 1).map((w) => this.stem(w)));
    const uniq = (bag) => [...new Set(bag)].sort(cmpStr);
    const tf = new Map();
    for (const bag of bags) for (const w of uniq(bag)) tf.set(w, (tf.get(w) || 0) + 1);
    const scores = bags.map((bag, k) => {
      let s = 0; for (const w of uniq(bag)) { const c = tf.get(w); if (c > 1) s += Math.log1p(c); }
      s /= Math.sqrt(Math.max(4, bag.length));
      if (k === 0) s += S.lead_bonus * (1 + s);
      return s;
    });
    const n = Math.max(1, Math.min(S.max_sentences, roundHalfEven(parts.length * S.ratio)));
    const keep = parts.map((_, k) => k).sort((a, b) => scores[b] - scores[a] || a - b).slice(0, n).sort((a, b) => a - b);
    return keep.map((k) => parts[k]).join(' ');
  }

  run(tool, text) { return tool === 'fix' ? this.fix(text) : tool === 'formal' ? this.formal(text) : tool === 'summary' ? this.summary(text) : text; }
}
