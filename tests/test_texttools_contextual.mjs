import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { CompactLM } from '../docs/tlm.js';
import { TextTools, createTextToolsFrom, fixkey } from '../docs/texttools.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const rules = JSON.parse(fs.readFileSync(path.join(ROOT, 'docs/texttools.json'), 'utf8'));

// Representative lexicon with verb infinitives and snap targets for standalone testing (no committed binaries required)
function baseFreq() {
  return new Map([
    ['गर्नु', 5000], ['जानु', 5000], ['खानु', 5000], ['आउनु', 5000], ['भन्नु', 5000],
    ['पढ्नु', 5000], ['लेख्नु', 5000], ['बस्नु', 5000], ['हेर्नु', 5000], ['बुझ्नु', 5000],
    ['दिनु', 5000], ['लिनु', 5000], ['बनाउनु', 5000], ['चलाउनु', 5000], ['सक्नु', 5000],
    ['हुनु', 5000], ['पर्नु', 5000], ['लाग्नु', 5000], ['राख्नु', 5000], ['बोल्नु', 5000],
    ['नेपाली', 5000], ['नेपालि', 2],
    ['पढ्छन्', 500], ['पढ्छन', 5],
    ['सन्तान', 600], ['संतान', 400], ['संतान्', 1],
    ['बन्द', 600], ['बंद', 400],
    ['आफु', 100], ['प्रसंग', 100],
  ]);
}

test('pre-join standalone कि / की disambiguation', () => {
  const tt = new TextTools(rules, baseFreq());
  assert.equal(tt.fix('उसले भन्यो की ऊ आउँछ।'), 'उसले भन्यो कि ऊ आउँछ।');
  assert.equal(tt.fix('तिमी आउँछौ की आउँदैनौ?'), 'तिमी आउँछौ कि आउँदैनौ?');
  assert.equal(tt.fix('राम कि बहिनी आयो।'), 'रामकी बहिनी आयो।');
  assert.equal(tt.fix('उहाँले भन्नुभयो की म आउँछु।'), 'उहाँले भन्नुभयो कि म आउँछु।');
});

test('genitive and possessive को / का / की agreement with participle and institutional guardrails', () => {
  const tt = new TextTools(rules, baseFreq());
  // Closed-set feminine possessives
  assert.equal(tt.fix('मेरो आमा घरमा हुनुहुन्छ।'), 'मेरी आमा घरमा हुनुहुन्छ।');
  assert.equal(tt.fix('तिम्रो दिदी बजार गइन्।'), 'तिम्री दिदी बजार गइन्।');
  assert.equal(tt.fix('तेरो बहिनी पढ्छिन्।'), 'तेरी बहिनी पढ्छिन्।');
  assert.equal(tt.fix('हाम्रो छोरी डाक्टर छिन्।'), 'हाम्री छोरी डाक्टर छिन्।');
  assert.equal(tt.fix('उसको श्रीमती शिक्षिका छिन्।'), 'उसकी श्रीमती शिक्षिका छिन्।');
  assert.equal(tt.fix('उनको पत्नी घरमा छिन्।'), 'उनकी पत्नी घरमा छिन्।');
  assert.equal(tt.fix('उहाँको बुहारी आउनुभयो।'), 'उहाँकी बुहारी आउनुभयो।');
  assert.equal(tt.fix('तपाईंको आमा कस्तो हुनुहुन्छ?'), 'तपाईंकी आमा कस्तो हुनुहुन्छ?');
  assert.equal(tt.fix('तपाईँको दिदी आउनुभयो।'), 'तपाईँकी दिदी आउनुभयो।');

  // Noun+को before feminine kinship (including case suffixes)
  assert.equal(tt.fix('रामको आमा आयो।'), 'रामकी आमा आयो।');
  assert.equal(tt.fix('रामको छोरीलाई किताब देऊ।'), 'रामकी छोरीलाई किताब देऊ।');
  assert.equal(tt.fix('मेरो बहिनीसँग भेट भयो।'), 'मेरी बहिनीसँग भेट भयो।');

  // Guardrails: participles and institutional compounds must stay unchanged
  assert.equal(tt.fix('नेपालको आमा समूह सक्रिय छ।'), 'नेपालको आमा समूह सक्रिय छ।');
  assert.equal(tt.fix('गाउँको आमा समिति बस्यो।'), 'गाउँको आमा समिति बस्यो।');
  assert.equal(tt.fix('उसले बनाएको आमा प्रतिमा सुन्दर छ।'), 'उसले बनाएको आमा प्रतिमा सुन्दर छ।');
  assert.equal(tt.fix('भन्नुभएको दिदी आउनुभयो।'), 'भन्नुभएको दिदी आउनुभयो।');

  // Plural agreement for closed-set possessives before ...हरू
  assert.equal(tt.fix('मेरो साथीहरू आए।'), 'मेरा साथीहरू आए।');
  assert.equal(tt.fix('उहाँको विचारहरू राम्रा छन्।'), 'उहाँका विचारहरू राम्रा छन्।');
  assert.equal(tt.fix('हाम्रो सपनाहरूले बाटो देखाउँछन्।'), 'हाम्रा सपनाहरूले बाटो देखाउँछन्।');
  // Non-possessive noun+को before ...हरू must remain unchanged
  assert.equal(tt.fix('यस सभ्यताको मानिसहरू को थिए?'), 'यस सभ्यताको मानिसहरू को थिए?');
});

test('intra-clause subject-verb agreement across all person/honorific categories', () => {
  const tt = new TextTools(rules, baseFreq());
  // 1s
  assert.equal(tt.fix('म घर जान्छ।'), 'म घर जान्छु।');
  assert.equal(tt.fix('मैले खाना खायो।'), 'मैले खाना खाएँ।');
  // 1p (including म र X / X र म)
  assert.equal(tt.fix('हामी घर जान्छौ।'), 'हामी घर जान्छौं।');
  assert.equal(tt.fix('हामीले काम गर्यौ।'), 'हामीले काम गर्यौं।');
  assert.equal(tt.fix('म र राम बजार जान्छौ।'), 'म र राम बजार जान्छौं।');
  assert.equal(tt.fix('राम र म बजार जान्छौ।'), 'राम र म बजार जान्छौं।');
  assert.equal(tt.fix('तिमी र म बजार जान्छौ।'), 'तिमी र म बजार जान्छौं।');
  // 2m
  assert.equal(tt.fix('तिमी कहाँ जान्छु?'), 'तिमी कहाँ जान्छौ?');
  assert.equal(tt.fix('तिमीले खाना खायो।'), 'तिमीले खाना खायौ।');
  // 2l
  assert.equal(tt.fix('तँ के गर्छौ?'), 'तँ के गर्छस्?');
  assert.equal(tt.fix('तैंले काम गर्यो।'), 'तैंले काम गरिस्।');
  // 2h
  assert.equal(tt.fix('तपाईं कहाँ जान्छौ?'), 'तपाईं कहाँ जानुहुन्छ?');
  assert.equal(tt.fix('तपाईँ घर जान्छ।'), 'तपाईँ घर जानुहुन्छ।');
  // 3s
  assert.equal(tt.fix('ऊ घर जान्छन्।'), 'ऊ घर जान्छ।');
  assert.equal(tt.fix('उसले काम गरे।'), 'उसले काम गर्यो।');
  // 3p
  assert.equal(tt.fix('उनी घर जान्छ।'), 'उनी घर जान्छन्।');
  assert.equal(tt.fix('उनीहरू बजार जान्छ।'), 'उनीहरू बजार जान्छन्।');
  assert.equal(tt.fix('तिनीहरूले काम गर्यो।'), 'तिनीहरूले काम गरे।');
  // 3h
  assert.equal(tt.fix('उहाँ घर जान्छ।'), 'उहाँ घर जानुहुन्छ।');
  assert.equal(tt.fix('उहाँले काम गर्यो।'), 'उहाँले काम गर्नुभयो।');
});

test('precision guardrails never falsely edit clean formal Nepali', () => {
  const tt = new TextTools(rules, baseFreq());
  const cleanCases = [
    'मैले भनेको कुरा ठीक छ।',
    'हामीले बनाएको घर ठूलो छ।',
    'मैले भनें "ऊ आउँछ"।',
    'उसले भन्यो "म जान्छु"।',
    'तिमी र ऊ बजार जान्छौ।',
    'यदि म गए भने खबर गर्छु।',
    'म त्यहाँ भए राम्रो हुन्थ्यो।',
    'उहाँले काम गर्नुभएको छ।',
    'तपाईंले पुस्तक लेख्नुभएको छ।',
    'उहाँले काम गर्नुभएको थियो।',
    'मलाई चिया मन पर्छ।',
    'उहाँको घर ठूलो छ।',
    'उनी डाक्टर छिन्।',
    'उनले काम गरिसकेकी छिन्।',
    'म घर जान्छु तर ऊ बस्छ।',
    'हामी गयौं किनभने ऊ आयो।',
    'केही समयपछि हामी "नुहाउने दिन आज मेरो हो" भन्थ्यौँ।',
  ];
  for (const s of cleanCases) {
    assert.equal(tt.fix(s), s, `unexpected edit on clean sentence: ${s}`);
  }
});

test('shared Byakaran vectors in desktop/crates/tlm-core/tests/texttools_vectors.json', () => {
  const vecPath = path.join(ROOT, 'desktop/crates/tlm-core/tests/texttools_vectors.json');
  const vecs = JSON.parse(fs.readFileSync(vecPath, 'utf8')).cases;
  const tt = new TextTools(rules, baseFreq());
  // Check the trailing Byakaran fix vectors (all cases after the summary vector)
  const sumIdx = vecs.findIndex((c) => c.tool === 'summary');
  assert.ok(sumIdx >= 0, 'summary vector should exist');
  const byakaranVecs = vecs.slice(sumIdx + 1);
  assert.ok(byakaranVecs.length >= 30, `expected >= 30 Byakaran vectors, got ${byakaranVecs.length}`);
  for (const c of byakaranVecs) {
    assert.equal(c.tool, 'fix');
    assert.equal(tt.fix(c.in), c.out, `mismatch on: ${c.in}`);
  }
});

test('synthetic CompactLM contextual scoring overrides unigram top-1 when context strongly favors #2 fixkey candidate', () => {
  // शन्तान, सन्तान (freq 600, lmSkel = सन्तान), and संतान (freq 400, lmSkel = सनतान) all share fixkey "संतान"
  assert.equal(fixkey('शन्तान'), fixkey('सन्तान'));
  assert.equal(fixkey('सन्तान'), fixkey('संतान'));

  const freq = new Map([
    ['शन्तान', 1],
    ['सन्तान', 600],
    ['संतान', 400],
    ['असली', 500],
    ['प्रेम', 500],
  ]);

  // Without LM: unigram fallback picks highest-frequency fixkey spelling (सन्तान)
  const unigram = new TextTools(rules, freq);
  assert.equal(unigram.hasContext, false);
  assert.equal(unigram.cands, null);
  assert.equal(unigram.fix('असली शन्तान प्रेम'), 'असली सन्तान प्रेम');

  // With synthetic CompactLM strongly favoring (असलि -> सनतान -> प्रेम), contextual scoring picks संतान
  const lmTsv = [
    '#H\t10000\t4000\t0.75',
    '#U',
    'असलि\t200\t20\t20',
    'सन्तान\t300\t30\t30',
    'सनतान\t300\t30\t30',
    'प्रेम\t300\t30\t30',
    '#B',
    'असलि\tसनतान\t190',
    'सनतान\tप्रेम\t280',
  ].join('\n');
  const lm = new CompactLM(lmTsv);

  const contextual = new TextTools(rules, freq, { lm });
  assert.equal(contextual.hasContext, true);
  assert.equal(contextual.fix('असली शन्तान प्रेम'), 'असली संतान प्रेम');
});

test('synthetic freqtab prior overrides lexicon frequency and createTextToolsFrom wires lm/freqtab', async () => {
  // शहरि, सहरी, and शहरी all share fixkey "सहरि"
  assert.equal(fixkey('शहरि'), fixkey('सहरी'));
  assert.equal(fixkey('शहरि'), fixkey('शहरी'));
  const freq = new Map([
    ['शहरि', 1],
    ['सहरी', 600],
    ['शहरी', 400],
  ]);
  const mockFreqTab = {
    logf(w) {
      if (w === 'शहरी') return 12.0;
      if (w === 'सहरी') return 4.0;
      return null;
    },
  };
  const tt = await createTextToolsFrom({
    rules,
    transliterator: { lex: { ne: { freq } }, lm: null, ft: mockFreqTab },
    loadLexicon: async () => '',
  });
  assert.equal(tt.hasContext, true);
  assert.equal(tt.fix('शहरि'), 'शहरी');
});

test('byte-for-byte mirror sync check for docs/texttools.js and build_package.mjs targets', () => {
  const srcPath = path.join(ROOT, 'docs/texttools.js');
  const srcBytes = fs.readFileSync(srcPath);
  const mirrors = [
    path.join(ROOT, 'extension/engine/texttools.js'),
    path.join(ROOT, 'packages/tlm-nepali/src/texttools.js'),
  ];
  for (const m of mirrors) {
    if (fs.existsSync(m)) {
      assert.ok(Buffer.compare(srcBytes, fs.readFileSync(m)) === 0, `${m} must match docs/texttools.js byte-for-byte`);
    }
  }
  const buildPkg = fs.readFileSync(path.join(ROOT, 'scripts/build_package.mjs'), 'utf8');
  assert.match(buildPkg, /cp\(path\.join\(root, 'docs\/texttools\.js'\), path\.join\(pkg, 'src\/texttools\.js'\)\)/);
  assert.match(buildPkg, /cp\(path\.join\(root, 'docs\/texttools\.js'\), path\.join\(ext, 'engine\/texttools\.js'\)\)/);
});
