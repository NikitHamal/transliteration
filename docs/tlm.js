// transliterationlm v2, 3-layer hybrid Nepali keyboard engine (browser / Node). Mirrors model/hybrid.py 1:1.
//  L1: verified Nepali lexicon (frequency) + phonetic skeleton keys + vibhakti/plural morphology  -> candidates
//  L2: tiny ONNX seq2seq: teacher-forced rescoring of every lexicon candidate; beam search only when unsure / OOV
//  L3: sentence post-processing: Padayog/Padabiyog joining, hraswa/dirgha snapping, English keep tokens
// Usage: const T = await Transliterator.create({ort, base:'./model'});  await T.transliterate('ma ghar jaanchhu')
const MA_NEXT = new Set(['लाई', 'ले', 'को', 'का', 'बाट', 'भन्दा', 'सँग', 'सित', 'देखि', 'सम्म', 'प्रति']);   // s12: मा never takes another postposition -> म
export const JOIN_DEFAULT = ['ले', 'लाई', 'मा', 'बाट', 'देखि', 'सम्म', 'सँग', 'सँगै', 'भन्दा', 'हरू', 'हरु', 'का', 'की', 'को', 'हरूलाई', 'हरूमा', 'हरूको', 'हरूले', 'हरूका', 'हरूबाट', 'हरूसँग', 'प्रति', 'तिर', 'मै'];
// s14: informal-typing views. normRoman collapses elongation (paraaaa -> paraa); altRoman rewrites chat conventions
// (ye->ya, te->tya, v->bh) so the model can score words typed the way people really text.
export const normRoman = (w) => w.replace(/([aeiou])\1{3,}/g, '$1$1').replace(/([^aeiou])\1{3,}/g, '$1');
export function altRoman(w) {
  if (w.length < 4) return w;
  let a = w.replace(/^ye(?=[a-z]{2})/, 'ya').replace(/^te(?=[sht])/, 'tya').replaceAll('v', 'bh').replace(/irakhe/, 'irahe');
  return a;
}
const WHO_NEXT = new Set(['हो', 'हुन्', 'हुनुहुन्छ', 'होइन', 'छ', 'छन्', 'हुन्छ']);
const PRONOUN = new Set(['तपाईं', 'तिमी', 'ऊ', 'यो', 'त्यो', 'उनी', 'को']);
// Prefer complete identifiers and links over the Roman word matcher in both modes.
const PROTECTED = /[Hh][Tt][Tt][Pp][Ss]?:\/\/\S+|[Ww][Ww][Ww]\.\S+|[\p{L}\p{M}\p{N}_.+-]+@[\p{L}\p{M}\p{N}_-]+\.[\p{L}\p{M}\p{N}_.-]+|[#@][\p{L}\p{M}\p{N}_]+/u;
const OTHER = /\d+(?:[.,]\d+)*|\s+|[\s\S]/u;
const tokenizer = word => new RegExp([PROTECTED, word, OTHER].map(r => r.source).join('|'), 'gu');
const TOKEN_RE = tokenizer(/[A-Za-z][A-Za-z0-9_]*(?:'+[A-Za-z0-9_]+)*/);
const MARKED_RE = tokenizer(/\p{Script=Latin}[\p{Script=Latin}\u0300-\u036f0-9_]*(?:'+[\p{Script=Latin}\u0300-\u036f0-9_]+)*/u);
// Use the model's existing informal Roman spellings. Leave unsupported accents literal.
const ROMAN_MARKS = { ā: 'aa', ī: 'ii', ū: 'uu', ṛ: 'ri', ṝ: 'rii', ṭ: 't', ḍ: 'd', ṇ: 'n', ṅ: 'ng', ñ: 'ny', ś: 'sh', ṣ: 'sh', ṃ: 'm', ṁ: 'm', ḥ: 'h', ã: 'an', ĩ: 'in', ũ: 'un', ẽ: 'en', õ: 'on', '\u0303': 'n' };
function foldMarked(word) {
  if (!/^[\p{Script=Latin}\u0300-\u036f']+$/u.test(word) || !/[^\x00-\x7f]/.test(word)) return word;
  const folded = word.normalize('NFC').toLowerCase().replace(/[^a-z']/gu, c => ROMAN_MARKS[c] ?? c);
  return /^[a-z']+$/.test(folded) ? folded : word;
}
const DEVA = /[\u0900-\u097F]/;
const DEVL = /[\u0900-\u0963\u0971-\u097F]/;
const SUBJ1P = new Set(['हामी', 'हामीले']), SUBJ1S = new Set(['म', 'मैले']), SUBJ2 = new Set(['तिमी', 'तिमीले']);
const RESET = new Set(['ऊ', 'उनी', 'उसले', 'उनले', 'यसले', 'त्यसले', 'तिनीहरू', 'उनीहरू', 'यो', 'त्यो', 'तपाईं', 'तपाईंले']);
const DEM_RESET = new Set(['यो', 'त्यो']);
const COND_MARKERS = new Set(['यदि', 'कदाचित', 'सायद']);
const CONC_PARTICLES = new Set(['पनि', 'भने', 'तापनि', 'मात्र', 'मात्रै']);
const CLAUSE_END_PUNCT = new Set(['', '।', '?', '!', ',', ';', '"', '”', '’']);
const HARU_12 = new Set(['हामीहरू', 'हामीहरु', 'तिमीहरू', 'तिमीहरु', 'तपाईंहरू', 'तपाईंहरु', 'तपाईँहरू', 'तपाईँहरु']);
const CLAUSE_BREAK_PUNCT = new Set(['।', '?', '!', ',', ';', '"', "'", '“', '”', '‘', '’', '(', ')', ':', '-', '—']);
const FSM_CONS = new Set([...'कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ']), FSM_IV = new Set([...'अआइईउऊऋएऐओऔ']), FSM_M = new Set([...'ािीुूृेैोौ']);
const FSM_IV_HI = new Set([...FSM_IV, 'ऑ']), FSM_M_HI = new Set([...FSM_M, 'ॉ']);
const FSM_OK = { '^': 'CV', C: 'CMHNXZV', V: 'CNXV', M: 'CNXV', H: 'CJ', J: 'C', N: 'CV', X: 'CV', Z: 'CMHN', O: 'CVO' };
/** Devanagari orthotactic FSM - beam candidates must be well-formed (mirrors model/hybrid.py fsm_ok) */
function fsmOk(w, lang = 'ne') { const iv = lang === 'hi' ? FSM_IV_HI : FSM_IV, mt = lang === 'hi' ? FSM_M_HI : FSM_M; let p = '^'; for (const c of w) { const k = FSM_CONS.has(c) ? 'C' : iv.has(c) ? 'V' : mt.has(c) ? 'M' : c === '्' ? 'H' : c === '‍' ? 'J' : (c === 'ं' || c === 'ँ') ? 'N' : c === 'ः' ? 'X' : c === '़' ? 'Z' : 'O'; if (!FSM_OK[p].includes(k)) return false; p = k; } return p !== '^'; }
const VERBISH = ['छु', 'छ', 'छौं', 'छौँ', 'छौ', 'छन्', 'यो', 'एँ', 'ए', 'ये', 'यौ', 'यौं', 'यौँ', 'एको', 'थियो', 'हुन्छ', 'ेर', 'दै', 'ने', 'ला', 'ली', 'इन्', 'इयो', 'ेँ', 'होस्', 'नुस्', 'नुभयो', 'नुहुन्छ', 'काले', 'एपछि', 'सकेपछि'];
const PARTICLES = new Set(['र', 'तर', 'कि', 'अनि', 'भने', 'जब', 'अब', 'त', 'नि', 'पनि', 'के', 'कसरी', 'किन', 'भोलि', 'आज', 'हिजो', 'अहिले', 'फेरि', 'चाहिँ', 'बिना', 'लागि', 'त्यसैले', 'किनभने', 'किनकि', 'जसले', 'तैपनि', 'अर्थात्', 'पछि', 'अगाडि', 'अघि', 'गर्दा', 'हुँदा', 'भनेर', 'यदि']);
const KHAN_NEXT = new Set(['man', 'jana', 'jane', 'gaye', 'gayo', 'gayau', 'gaya', 'janxu', 'jaanxu', 'janchu', 'janchhu', 'jaanchhu', 'jaanchu', 'janxa', 'janchha', 'jaanchha', 'gayeko']);
const SANGAI_NOT = ['मा', 'देखि', 'बाट', 'सम्म', 'लाई', 'भन्दा', 'एर', 'हरू'];
const PRATI_NOT = new Set(['एक', 'दुई', 'तीन', 'चार', 'पाँच', 'छ', 'सात', 'आठ', 'नौ', 'दस', 'अन्तिम', 'डिजिटल', 'नयाँ', 'अर्को', 'पहिलो', 'सक्कल', 'छाया']);
const BHANDA_NOT = new Set(['राम्ररी', 'भनेर', 'गरेर', 'पहिले']);
const MA_JOIN_NOT = ['ले', 'लाई', 'बाट', 'देखि', 'सम्म', 'होस्', 'नुस्', 'पछि'];
const MA_PUNCT = new Set(['।', '?', '!', ',', ';', '"', "'", '“', '‘', '(', ':', '-', '—']);
const POSS = new Set(['मेरो', 'तिम्रो', 'हाम्रो', 'उसको', 'यसको', 'उनको', 'तपाईंको', 'तिनको', 'उहाँको']);
const SAK_RE = /^सक(ेको|ेका|्यो|ियो|ेँ|्यौं|ेछ|्छ|्छु|ेन)/;
const NOT_SUBJ_NEXT = new Set(['लाई', 'को', 'का', 'की', 'सँग', 'बाट', 'देखि', 'भन्दा', 'सित', 'प्रति']);
const KI_SUBJ = new Set(['तिमी', 'म', 'हामी', 'ऊ', 'उनी', 'तपाईं', 'उहाँ', 'तिमीले', 'हामीले', 'मैले', 'उनीहरू', 'तिनीहरू']);
const KI_VERB = ['यो', 'छ', 'छन्', 'हो', 'भो', 'थियो', 'छु', 'छौ', 'छौं', 'छौँ', 'एँ', 'ला', 'हुन्छ', 'यौ', 'यौं', 'यौँ', 'छिन्', 'ेँ', 'ने'];
const PAR = new Set(['पर्छ', 'पर्दैन', 'पर्‍यो', 'पर्यो', 'पर्ने', 'पर्नेछ']);
const HON = new Set(['हुन्छ', 'भयो', 'भएको', 'हुनुभयो', 'हुनुहोस्', 'हुनुहुन्छ', 'भएन', 'हुनेछ', 'हुँदैन', 'हुनुहुन्न', 'पर्छ', 'पर्दैन', 'पर्‍यो', 'पर्ने', 'पर्नेछ']);
const DEV_DIGITS = '०१२३४५६७८९';
const SUF_DEFAULT = { haru: 'हरू', haroo: 'हरू', harulai: 'हरूलाई', haruma: 'हरूमा', haruko: 'हरूको', haruka: 'हरूका', haruki: 'हरूकी', harule: 'हरूले', harubata: 'हरूबाट', harusanga: 'हरूसँग', harusita: 'हरूसित', harudekhi: 'हरूदेखि', harusamma: 'हरूसम्म', haruprati: 'हरूप्रति', lai: 'लाई', laai: 'लाई', ma: 'मा', maa: 'मा', bata: 'बाट', baata: 'बाट', ko: 'को', ka: 'का', ki: 'की', le: 'ले', sanga: 'सँग', sita: 'सित', dekhi: 'देखि', samma: 'सम्म', bhanda: 'भन्दा', prati: 'प्रति', bare: 'बारे', tira: 'तिर', ntira: 'न्तिर', jasto: 'जस्तो', tarfa: 'तर्फ', madhye: 'मध्ये', bhitra: 'भित्र', bahira: 'बाहिर', pachhi: 'पछि', aghi: 'अघि', dwara: 'द्वारा', bina: 'बिना', mathi: 'माथि', tala: 'तल', warga: 'वर्ग', wargale: 'वर्गले', wargako: 'वर्गको', wargalai: 'वर्गलाई', harumadhye: 'हरूमध्ये', harubhitra: 'हरूभित्र', harupachhi: 'हरूपछि', harubina: 'हरूबिना' };

// ---------------------------------------------------------------- phonetic skeleton keys
const DC = { 'क': 'k', 'ख': 'K', 'ग': 'g', 'घ': 'G', 'ङ': 'n', 'च': 'C', 'छ': 'C', 'ज': 'j', 'झ': 'Z', 'ञ': 'n', 'ट': 't', 'ठ': 'T', 'ड': 'd', 'ढ': 'D', 'ण': 'n', 'त': 't', 'थ': 'T', 'द': 'd', 'ध': 'D', 'न': 'n', 'प': 'p', 'फ': 'P', 'ब': 'b', 'भ': 'B', 'म': 'm', 'य': 'y', 'र': 'r', 'ल': 'l', 'व': 'b', 'श': 's', 'ष': 's', 'स': 's', 'ह': 'h', 'ळ': 'l' };
const DV = { 'अ': 'a', 'आ': 'a', 'इ': 'i', 'ई': 'i', 'उ': 'u', 'ऊ': 'u', 'ऋ': 'ri', 'ए': 'e', 'ऐ': 'ai', 'ओ': 'o', 'औ': 'au', 'ा': 'a', 'ि': 'i', 'ी': 'i', 'ु': 'u', 'ू': 'u', 'ृ': 'ri', 'े': 'e', 'ै': 'ai', 'ो': 'o', 'ौ': 'au', 'ॉ': 'o' };
const DKEY_1 = new Uint8Array(128);
const DKEY_2 = new Uint8Array(128);
for (const [ch, v] of Object.entries(DC)) DKEY_1[ch.charCodeAt(0) - 0x0900] = v.charCodeAt(0);
for (const [ch, v] of Object.entries(DV)) {
  const idx = ch.charCodeAt(0) - 0x0900;
  DKEY_1[idx] = v.charCodeAt(0);
  if (v.length > 1) DKEY_2[idx] = v.charCodeAt(1);
}
DKEY_1[0x0903 - 0x0900] = 104; // 'ः' -> 'h'
const LAB_T = new Uint8Array(128);
for (const ch of 'पफबभम') LAB_T[ch.charCodeAt(0) - 0x0900] = 1;
const HD_T = new Array(128).fill('');
HD_T[0x0940 - 0x0900] = 'ि'; HD_T[0x0942 - 0x0900] = 'ु'; HD_T[0x0908 - 0x0900] = 'इ'; HD_T[0x090A - 0x0900] = 'उ';
HD_T[0x0901 - 0x0900] = 'ं'; HD_T[0x0936 - 0x0900] = 'स'; HD_T[0x0937 - 0x0900] = 'स';
const finish = (s) => (s.slice(0, 1) + s.slice(1).replaceAll('a', '')).replace(/(.)\1+/g, '$1');
function _dkey(w, includeDiac) {
  let normalized = false;
  for (;;) {
    let out = '', last = 0, restart = false;
    const len = w.length;
    for (let i = 0; i < len; i++) {
      const c = w.charCodeAt(i);
      if (c >= 0x0900 && c <= 0x097F) {
        if (!normalized && (c === 0x093C || (c >= 0x0951 && c <= 0x095F))) {
          w = w.normalize('NFC'); normalized = true; restart = true; break;
        }
        let c1 = 0, c2 = 0;
        if (c === 0x0915 && i + 2 < len && w.charCodeAt(i + 1) === 0x094D && w.charCodeAt(i + 2) === 0x0937) {
          c1 = 67; i += 2; // 'क्ष' -> 'C'
        } else if (c === 0x091C && i + 2 < len && w.charCodeAt(i + 1) === 0x094D && w.charCodeAt(i + 2) === 0x091E) {
          c1 = 74; i += 2; // 'ज्ञ' -> 'J'
        } else if (includeDiac && (c === 0x0902 || c === 0x0901)) {
          const nc = i + 1 < len ? w.charCodeAt(i + 1) : 0;
          c1 = (nc >= 0x0900 && nc <= 0x097F && LAB_T[nc - 0x0900]) ? 109 : 110; // 'm' : 'n'
        } else {
          const idx = c - 0x0900;
          c1 = DKEY_1[idx];
          c2 = DKEY_2[idx];
        }
        if (c1) {
          if (c1 !== 97 || last === 0) { if (c1 !== last) { out += String.fromCharCode(c1); last = c1; } }
          if (c2 && c2 !== last) { out += String.fromCharCode(c2); last = c2; }
        }
      } else if (c === 67 || c === 74) {
        if (c !== last) { out += String.fromCharCode(c); last = c; }
      } else if (!normalized && c >= 0x80) {
        w = w.normalize('NFC'); normalized = true; restart = true; break;
      }
    }
    if (!restart) return out;
  }
}
export function dkey(w) { return _dkey(w, true); }
export function dkeyNodiac(w) { return _dkey(w, false); }
const RCL = [['kshy', 'C'], ['ksh', 'C'], ['chh', 'C'], ['ch', 'C'], ['gny', 'J'], ['gy', 'J'], ['jny', 'J'], ['jn', 'J'], ['sh', 's'], ['kh', 'K'], ['gh', 'G'], ['th', 'T'], ['dh', 'D'], ['ph', 'P'], ['bh', 'B'], ['jh', 'Z'], ['ee', 'i'], ['ii', 'i'], ['oo', 'u'], ['uu', 'u'], ['ks', 'C']];
const RSG = { x: 'C', f: 'P', w: 'b', v: 'b', z: 'j', q: 'k', c: 'C' };
export function rkey(r) {
  let s = r.toLowerCase().replace(/[^a-z]/g, '');
  for (const [a, b] of RCL) s = s.replaceAll(a, b);
  s = Array.from(s, (c) => RSG[c] || c).join('');
  return finish(s);
}
export function hdkey(w) {
  let normalized = false;
  for (;;) {
    let out = '', start = 0, restart = false;
    const len = w.length;
    for (let i = 0; i < len; i++) {
      const c = w.charCodeAt(i);
      if (c >= 0x0900 && c <= 0x097F) {
        if (!normalized && (c === 0x093C || (c >= 0x0951 && c <= 0x095F))) {
          w = w.normalize('NFC'); normalized = true; restart = true; break;
        }
        const rep = HD_T[c - 0x0900];
        if (rep) {
          out += w.slice(start, i) + rep;
          start = i + 1;
        } else if ((c === 0x0919 || c === 0x091E || c === 0x0923 || c === 0x0928) && i + 1 < len && w.charCodeAt(i + 1) === 0x094D) {
          out += w.slice(start, i) + 'ं';
          i++;
          start = i + 1;
        }
      } else if (!normalized && c >= 0x80) {
        w = w.normalize('NFC'); normalized = true; restart = true; break;
      }
    }
    if (!restart) return start === 0 ? w : out + w.slice(start);
  }
}

const KINDS = ['lex', 'lex_nn', 'comp', 'comp2', 'direct', 'beam'];
function editDist(a, b) {
  let p = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) { const c = [i]; for (let j = 1; j <= b.length; j++) c[j] = Math.min(p[j] + 1, c[j - 1] + 1, p[j - 1] + (a[i - 1] !== b[j - 1] ? 1 : 0)); p = c; }
  return p[b.length];
}
// Fine-grained Devanagari -> Roman projection for Tier-0 phonetic similarity (preserves internal 'a', vowel length, geminates, ch/chh vs ksh)
const FK_C = { 'क': 'k', 'ख': 'kh', 'ग': 'g', 'घ': 'gh', 'ङ': 'ng', 'च': 'ch', 'छ': 'chh', 'ज': 'j', 'झ': 'jh', 'ञ': 'n', 'ट': 't', 'ठ': 'th', 'ड': 'd', 'ढ': 'dh', 'ण': 'n', 'त': 't', 'थ': 'th', 'द': 'd', 'ध': 'dh', 'न': 'n', 'प': 'p', 'फ': 'ph', 'ब': 'b', 'भ': 'bh', 'म': 'm', 'य': 'y', 'र': 'r', 'ल': 'l', 'व': 'w', 'श': 'sh', 'ष': 'sh', 'स': 's', 'ह': 'h', 'ळ': 'l' };
const FK_IV = { 'अ': 'a', 'आ': 'aa', 'इ': 'i', 'ई': 'ii', 'उ': 'u', 'ऊ': 'uu', 'ऋ': 'ri', 'ए': 'e', 'ऐ': 'ai', 'ओ': 'o', 'औ': 'au', 'ऑ': 'o' };
const FK_M = { 'ा': 'aa', 'ि': 'i', 'ी': 'ii', 'ु': 'u', 'ू': 'uu', 'ृ': 'ri', 'े': 'e', 'ै': 'ai', 'ो': 'o', 'ौ': 'au', 'ॉ': 'o' };
const FK_NUK = { 'क़': 'क', 'ख़': 'ख', 'ग़': 'ग', 'ज़': 'ज', 'ड़': 'ड', 'ढ़': 'ढ', 'फ़': 'फ' };
const FK_LAB = 'पफबभम';
export function fineKey(dev) {
  let w = dev.normalize('NFC').replace(/[\u200d\u200c\u093c]/g, '');
  for (const [k, v] of Object.entries(FK_NUK)) if (w.includes(k)) w = w.replaceAll(k, v);
  let out = '';
  const len = w.length;
  for (let i = 0; i < len; i++) {
    const ch = w[i];
    if (ch === 'क' && i + 2 < len && w[i + 1] === '्' && w[i + 2] === 'ष') {
      out += 'ksh'; i += 2;
      const nx = i + 1 < len ? w[i + 1] : '';
      if (nx && nx !== '्' && !FK_M[nx]) out += 'a';
      continue;
    }
    if (ch === 'ज' && i + 2 < len && w[i + 1] === '्' && w[i + 2] === 'ञ') {
      out += 'gy'; i += 2;
      const nx = i + 1 < len ? w[i + 1] : '';
      if (nx && nx !== '्' && !FK_M[nx]) out += 'a';
      continue;
    }
    const c = FK_C[ch];
    if (c) {
      out += c;
      const nx = i + 1 < len ? w[i + 1] : '';
      if (nx && nx !== '्' && !FK_M[nx]) out += 'a';
      continue;
    }
    const iv = FK_IV[ch]; if (iv) { out += iv; continue; }
    const m = FK_M[ch]; if (m) { out += m; continue; }
    if (ch === 'ं' || ch === 'ँ') {
      const nx = i + 1 < len ? w[i + 1] : '';
      out += (nx && FK_LAB.includes(nx)) ? 'm' : 'n';
      continue;
    }
    if (ch === 'ः') { out += 'h'; continue; }
  }
  return out;
}
function fineRoman(w) {
  let s = w.toLowerCase().replace(/[^a-z]/g, '');
  s = s.replaceAll('kshy', 'ksh').replaceAll('gny', 'gy').replaceAll('jny', 'gy').replaceAll('jn', 'gy');
  s = s.replaceAll('ee', 'ii').replaceAll('oo', 'uu').replaceAll('ou', 'au');
  s = s.replaceAll('x', 'chh').replaceAll('f', 'ph').replaceAll('z', 'j').replaceAll('q', 'k').replaceAll('v', 'w');
  return s;
}
const _foldLen = (s) => s.replaceAll('aa', 'a').replaceAll('ii', 'i').replaceAll('uu', 'u').replaceAll('w', 'b');
function phoneticDist(roman, dev) {
  const fr = fineRoman(roman), fk = fineKey(dev);
  const f1 = _foldLen(fr), f2 = _foldLen(fk);
  const dFold = editDist(f1, f2) / Math.max(1, f1.length, f2.length);
  const dRaw = editDist(fr, fk) / Math.max(1, fr.length, fk.length);
  let d = 0.75 * dFold + 0.25 * dRaw;
  const lastCh = dev[dev.length - 1];
  if (lastCh && FK_C[lastCh] && fr.endsWith('a')) {
    const fkA = fk + 'a', f2A = _foldLen(fkA);
    const dA = 0.75 * (editDist(f1, f2A) / Math.max(1, f1.length, f2A.length))
             + 0.25 * (editDist(fr, fkA) / Math.max(1, fr.length, fkA.length)) + 0.06;
    if (dA < d) d = dA;
  }
  return d;
}
// Deterministic rule-based Roman -> Devanagari fallback (modeled after PhoneticEngine.kt)
const PHON_RULES = [
  ['ksh', 'क्ष', '', 0], ['chh', 'छ', '', 0], ['shh', 'ष', '', 0],
  ['kh', 'ख', '', 0], ['gh', 'घ', '', 0], ['ch', 'च', '', 0], ['jh', 'झ', '', 0],
  ['th', 'थ', '', 0], ['dh', 'ध', '', 0], ['ph', 'फ', '', 0], ['bh', 'भ', '', 0],
  ['sh', 'श', '', 0], ['tr', 'त्र', '', 0], ['gy', 'ज्ञ', '', 0],
  ['aa', 'आ', 'ा', 1], ['ai', 'ऐ', 'ै', 1], ['au', 'औ', 'ौ', 1], ['ou', 'औ', 'ौ', 1],
  ['ee', 'ई', 'ी', 1], ['ii', 'ई', 'ी', 1], ['oo', 'ऊ', 'ू', 1], ['uu', 'ऊ', 'ू', 1],
  ['a', 'अ', '', 1], ['i', 'इ', 'ि', 1], ['u', 'उ', 'ु', 1], ['e', 'ए', 'े', 1], ['o', 'ओ', 'ो', 1],
  ['k', 'क', '', 0], ['g', 'ग', '', 0], ['c', 'क', '', 0], ['j', 'ज', '', 0],
  ['t', 'त', '', 0], ['d', 'द', '', 0], ['n', 'न', '', 0], ['p', 'प', '', 0],
  ['b', 'ब', '', 0], ['m', 'म', '', 0], ['y', 'य', '', 0], ['r', 'र', '', 0],
  ['l', 'ल', '', 0], ['v', 'व', '', 0], ['w', 'व', '', 0], ['s', 'स', '', 0],
  ['h', 'ह', '', 0], ['q', 'क', '', 0], ['z', 'ज', '', 0], ['f', 'फ', '', 0], ['x', 'छ', '', 0],
];
const PHON_PLOSIVE = new Set([...'kgcjtdpb']);
export function phoneticFallback(roman) {
  const s = roman.toLowerCase().replace(/[^a-z]/g, '');
  if (!s) return '';
  let out = '', i = 0, pending = false;
  while (i < s.length) {
    if (s[i] === 'n' && out.length > 0 && i + 1 < s.length && PHON_PLOSIVE.has(s[i + 1])) {
      out += 'ं'; pending = false; i++; continue;
    }
    let matched = null;
    for (const r of PHON_RULES) if (s.startsWith(r[0], i)) { matched = r; break; }
    if (!matched) { pending = false; i++; continue; }
    if (matched[3] === 0) {
      if (pending) out += '्';
      out += matched[1];
      pending = true;
    } else {
      out += pending ? matched[2] : matched[1];
      pending = false;
    }
    i += matched[0].length;
  }
  return out;
}
const TIER0_ALPHA = 16.0;
const TIER0_ALT_PEN = 0.6;
const TIER0_FB_THR = 0.35;
const CTX_PUNCT = new Set([',', ';', ':', '।', '?', '!']);

/** Stage 2: tiny bidirectional context transformer (ONNX): logits for K candidate ids at the masked centre of an 11-word window */
/** s32 compact skeleton-keyed Kneser-Ney stem-bigram LM (artifacts/subword_lm.tsv) */
export function lmSkel(s) {
  s = s.normalize('NFC').replace(/[\u200d\u200c]/g, '').replace(/ी/g, 'ि').replace(/ू/g, 'ु').replace(/ई/g, 'इ').replace(/ऊ/g, 'उ').replace(/[ंँ]/g, 'ं').replace(/[शष]/g, 'स');
  s = s.replace(/ङ्/g, 'ं').replace(/ञ्/g, 'ं').replace(/ण/g, 'न').replace(/व/g, 'ब').replace(/ं(?=[कखगघचछजझटठडढतथदधपफबभ])/g, 'न');
  return s.replace(/ृ/g, 'रि').replace(/्+$/, '').replace(/्$/, '');
}
export const ENS = { pan_primary: false, conf: -0.55, defer: 0.25, w: 0.30, w_a4: null, std_lp: null, cap: 0.25, cap_conf: -1.2, cap_multi: true, cap_common_f: 15, cap_dial: null, dial_tier: 1, sw_bm: -0.10, sw_dm: 0.80 }; // s43 Dual-Core weighting + cap=0.25 + single-word common threshold (mirrors model/hybrid.py ENS)
class CompactLM {
  constructor(text) {
    this.u = new Map(); this.b = new Map(); this.suf = []; this._sk = new Map(); this._lp = new Map(); let sec = '';
    for (const ln of text.split('\n')) {
      if (!ln) continue;
      if (ln.startsWith('#H')) { const p = ln.split('\t'); this.N = parseFloat(p[1]); this.NB = parseFloat(p[2]); this.d = parseFloat(p[3]); continue; }
      if (ln.startsWith('#S')) { const p = ln.split('\t'); this.suf.push([p[1], parseInt(p[2], 10) / 100]); continue; }
      if (ln === '#U' || ln === '#B') { sec = ln; continue; }
      const p = ln.split('\t');
      if (sec === '#U') this.u.set(p[0], [parseFloat(p[1]), parseFloat(p[2]), parseFloat(p[3])]); else this.b.set(p[0] + '\t' + p[1], parseFloat(p[2]));
    }
    this.suf.sort((a, b) => b[0].length - a[0].length);
  }
  sk(w) { let r = this._sk.get(w); if (r === undefined) { if (this._sk.size > 100000) this._sk.clear(); r = lmSkel(w); this._sk.set(w, r); } return r; }
  pk(s) { const u = this.u.get(s); return u ? Math.max(u[2], 0.5) / this.NB : 1e-7; }
  _kn(ps, s) {
    let c1, nf;
    if (ps === '^') { c1 = this.N / 12; nf = this.NB / 40; }
    else { const pu = this.u.get(ps); if (!pu) return [Math.log(Math.max(this.pk(s), 1e-8)), 0]; c1 = pu[0]; nf = pu[1]; }
    const c = this.b.get(ps + '\t' + s) || 0;
    return [Math.log(Math.max((Math.max(c - this.d, 0) + this.d * nf * this.pk(s)) / Math.max(c1, 1), 1e-8)), c];
  }
  lp(prev, cand, lam = 0.85) {
    const key = (prev === null ? '^' : prev) + '\u0001' + cand + '\u0001' + lam; let r = this._lp.get(key); if (r !== undefined) return r;
    const ps = prev === null ? '^' : this.sk(prev), s = this.sk(cand); let [l, c] = this._kn(ps, s);
    if (c <= 0) {
      for (const [w, slp] of this.suf) {
        if (cand.length >= w.length + 2 && cand.endsWith(w)) {
          const st = this.sk(cand.slice(0, -w.length)), su = this.u.get(st);
          if (su && su[0] > 20) { const u = this.u.get(s), wc = u ? u[0] : 0, [l2, c2] = this._kn(ps, st); if (c2 > 0 || wc < 5) l = Math.max(l, l2 + slp - lam); break; }
        }
      }
    }
    if (this._lp.size > 400000) this._lp.clear();
    this._lp.set(key, l); return l;
  }
}

export class CtxScorer {
  constructor(ort, sess, words) { this.ort = ort; this.sess = sess; this.cache = new Map(); this.vocab = new Map(words.map((w, i) => [w, i])); }
  async score(win, cand) {
    // Edits can change either the context window or the ordered candidate IDs.
    const key = `${win.join(',')}|${cand.join(',')}`;
    if (this.cache.has(key)) return this.cache.get(key).slice();
    const T = this.ort.Tensor;
    const r = await this.sess.run({ ctx: new T('int64', BigInt64Array.from(win, BigInt), [1, win.length]), cand: new T('int64', BigInt64Array.from(cand, BigInt), [1, cand.length]) });
    const logits = Array.from(r.logits.data);
    this.cache.set(key, logits.slice());
    if (this.cache.size > 4096) this.cache.delete(this.cache.keys().next().value);
    return logits;
  }
}

/** Pure-JS SentencePiece Unigram Viterbi tokenizer (bit-for-bit parity with sp_ne_8k.model, zero native deps). */
export class UnigramTokenizer {
  constructor(tsvText) {
    this.vocab = new Map();
    this.pieceToId = new Map();
    this.maxLen = 1;
    this.unkId = 1;
    const lines = tsvText.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const l = lines[i];
      if (!l) continue;
      const t1 = l.indexOf('\t'), t2 = l.indexOf('\t', t1 + 1);
      if (t1 === -1) continue;
      const piece = l.slice(0, t1);
      const score = parseFloat(t2 === -1 ? l.slice(t1 + 1) : l.slice(t1 + 1, t2));
      const kind = t2 === -1 ? 0 : parseInt(l.slice(t2 + 1), 10);
      this.pieceToId.set(piece, i);
      if (kind === 2) this.unkId = i;
      else if (kind === 0) {
        this.vocab.set(piece, [i, score]);
        if (piece.length > this.maxLen) this.maxLen = piece.length;
      }
    }
    this.maskId = this.pieceToId.get('<mask>') ?? 4;
    this.numId = this.pieceToId.get('<num>') ?? 5;
    this.latId = this.pieceToId.get('<lat>') ?? 6;
  }
  encode(w) {
    if (w === '<num>') return [this.numId];
    if (w === '<lat>') return [this.latId];
    const s = '\u2581' + w.normalize('NFKC').replace(/ /g, '\u2581');
    const L = s.length;
    const dp = new Float64Array(L + 1).fill(-1e18);
    const btPrev = new Int32Array(L + 1).fill(-1);
    const btId = new Int32Array(L + 1).fill(-1);
    dp[0] = 0;
    for (let i = 0; i < L; i++) {
      if (dp[i] <= -1e17) continue;
      let matched = false;
      const end = Math.min(L, i + this.maxLen);
      for (let j = i + 1; j <= end; j++) {
        const hit = this.vocab.get(s.slice(i, j));
        if (hit !== undefined) {
          const cand = dp[i] + hit[1];
          if (cand > dp[j]) { dp[j] = cand; btPrev[j] = i; btId[j] = hit[0]; }
          matched = true;
        }
      }
      if (!matched) {
        const cand = dp[i] - 100.0;
        if (cand > dp[i + 1]) { dp[i + 1] = cand; btPrev[i + 1] = i; btId[i + 1] = this.unkId; }
      }
    }
    const ids = [];
    let cur = L;
    while (cur > 0) { ids.push(btId[cur]); cur = btPrev[cur]; }
    ids.reverse();
    return ids.length ? ids.slice(0, 8) : [this.unkId];
  }
}

/** Zero-OOV INT8 ONNX subword context rescorer (mirrors model/subword_ctx.py SubwordOnnxCtx). */
export class SubwordCtxScorer {
  constructor(ort, sess, tokenizer) {
    this.ort = ort; this.sess = sess; this.tok = tokenizer;
    this.subCache = new Map(); this.scoreCache = new Map();
  }
  _subs(w) {
    let r = this.subCache.get(w);
    if (!r) {
      r = this.tok.encode(w);
      this.subCache.set(w, r);
      if (this.subCache.size > 16384) this.subCache.delete(this.subCache.keys().next().value);
    }
    return r;
  }
  async scoreWords(lw, rw, candWords) {
    const key = `${lw.join(' ')}|${rw.join(' ')}|${candWords.join(',')}`;
    if (this.scoreCache.has(key)) return this.scoreCache.get(key).slice();
    const ctx = new BigInt64Array(33);
    let ls = [];
    for (let i = lw.length - 1; i >= 0; i--) {
      const s = this._subs(lw[i]);
      if (ls.length + s.length >= 16) {
        const rem = 16 - ls.length;
        if (rem > 0) ls = s.slice(s.length - rem).concat(ls);
        break;
      }
      ls = s.concat(ls);
    }
    for (let i = 0; i < ls.length; i++) ctx[16 - ls.length + i] = BigInt(ls[i]);
    ctx[16] = BigInt(this.tok.maskId);
    const rs = [];
    for (let i = 0; i < rw.length; i++) {
      const s = this._subs(rw[i]);
      if (rs.length + s.length >= 16) {
        const rem = 16 - rs.length;
        if (rem > 0) rs.push(...s.slice(0, rem));
        break;
      }
      rs.push(...s);
    }
    for (let i = 0; i < rs.length; i++) ctx[17 + i] = BigInt(rs[i]);
    const K = candWords.length;
    const cands = new BigInt64Array(K * 8);
    for (let k = 0; k < K; k++) {
      const s = this._subs(candWords[k]);
      for (let j = 0; j < s.length && j < 8; j++) cands[k * 8 + j] = BigInt(s[j]);
    }
    const T = this.ort.Tensor;
    const out = await this.sess.run({
      ctx_ids: new T('int64', ctx, [1, 33]),
      cand_subs: new T('int64', cands, [1, K, 8]),
    });
    const outName = this.sess.outputNames ? this.sess.outputNames[0] : Object.keys(out)[0];
    const logits = Array.from(out[outName].data);
    this.scoreCache.set(key, logits.slice());
    if (this.scoreCache.size > 4096) this.scoreCache.delete(this.scoreCache.keys().next().value);
    return logits;
  }
  async logProbs(lw, rw, candWords, temp = 1.15, minLp = -4.5) {
    if (!candWords.length) return [];
    const lg = await this.scoreWords(lw, rw, candWords);
    const t = temp > 0 ? temp : 1.0;
    const slg = lg.map((x) => x / t);
    const mx = Math.max(...slg);
    const z = mx + Math.log(slg.reduce((a, x) => a + Math.exp(x - mx), 0));
    return slg.map((x) => Math.max(x - z, minLp));
  }
}

export class BlendedSubwordCtxScorer {
  constructor(models) {
    const tot = models.reduce((a, [, w]) => a + w, 0) || 1.0;
    this.models = models.map(([m, w]) => [m, w / tot]);
  }
  async logProbs(lw, rw, candWords, temp = 1.15, minLp = -4.5) {
    if (!candWords.length) return [];
    const acc = new Float64Array(candWords.length);
    for (const [m, w] of this.models) {
      const lps = await m.logProbs(lw, rw, candWords, temp, minLp);
      for (let i = 0; i < lps.length; i++) acc[i] += w * lps[i];
    }
    return Array.from(acc);
  }
}

export class Lexicon {
  constructor(text, { index = true, snapMin = 30 } = {}) {
    const freq = new Map(), full = new Map(), nn = new Map(), snap = new Map(), cbsnap = new Map();
    this.freq = freq; this.full = full; this.nn = nn; this.snap = snap; this.cbsnap = cbsnap;
    this._indexed = !!index;
    const words = index ? [] : null, freqs = index ? [] : null;
    let sorted = true, prevC = Infinity, prevW = '', pos = 0;
    const len = text.length;
    while (pos < len) {
      let end = text.indexOf('\n', pos);
      if (end === -1) end = len;
      const tab = text.indexOf('\t', pos);
      if (tab !== -1 && tab < end) {
        const w = text.slice(pos, tab);
        let c = 0, j = tab + 1;
        while (j < end && text.charCodeAt(j) === 32) j++;
        const d0 = j;
        while (j < end) {
          const d = text.charCodeAt(j) - 48;
          if (d < 0 || d > 9) break;
          c = c * 10 + d;
          j++;
        }
        if (j === d0) c = parseInt(text.slice(tab + 1, end), 10);
        freq.set(w, c);
        if (index) {
          if (sorted && (c > prevC || (c === prevC && w < prevW))) sorted = false;
          prevC = c; prevW = w;
          words.push(w); freqs.push(c);
        }
      }
      pos = end + 1;
    }
    if (!index) return;
    const n = words.length;
    if (sorted) {
      for (let i = 0; i < n; i++) {
        const w = words[i], k = dkey(w);
        let a = full.get(k); if (a) a.push(w); else full.set(k, [w]);
        const nk = (w.indexOf('\u0902') === -1 && w.indexOf('\u0901') === -1) ? k : dkeyNodiac(w);
        a = nn.get(nk); if (a) a.push(w); else nn.set(nk, [w]);
        if (freqs[i] >= snapMin) {
          const h = hdkey(w);
          if (!snap.has(h)) snap.set(h, w);
          if (w.indexOf('\u0901') !== -1) {
            const cb = w.replaceAll('\u0901', '');
            if (!cbsnap.has(cb)) cbsnap.set(cb, w);
          }
        }
      }
    } else {
      const order = new Array(n);
      for (let i = 0; i < n; i++) order[i] = i;
      order.sort((i, j) => freqs[j] - freqs[i] || (words[i] < words[j] ? -1 : words[i] > words[j] ? 1 : 0));
      for (let o = 0; o < n; o++) {
        const i = order[o], w = words[i], k = dkey(w);
        let a = full.get(k); if (a) a.push(w); else full.set(k, [w]);
        const nk = (w.indexOf('\u0902') === -1 && w.indexOf('\u0901') === -1) ? k : dkeyNodiac(w);
        a = nn.get(nk); if (a) a.push(w); else nn.set(nk, [w]);
        if (freqs[i] >= snapMin) {
          const h = hdkey(w);
          if (!snap.has(h)) snap.set(h, w);
          if (w.indexOf('\u0901') !== -1) {
            const cb = w.replaceAll('\u0901', '');
            if (!cbsnap.has(cb)) cbsnap.set(cb, w);
          }
        }
      }
    }
  }
  /** Lazily build full & nn indexes for unindexed lexicons (e.g. lex.hi on first Hindi Tier-0 query). */
  ensureIndexed() {
    if (this._indexed) return;
    this._indexed = true;
    const rows = [...this.freq.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    for (const [w] of rows) {
      const k = dkey(w);
      let a = this.full.get(k); if (a) a.push(w); else this.full.set(k, [w]);
      const nk = (w.indexOf('\u0902') === -1 && w.indexOf('\u0901') === -1) ? k : dkeyNodiac(w);
      a = this.nn.get(nk); if (a) a.push(w); else this.nn.set(nk, [w]);
    }
  }
}


const LEX_IDX_MAGIC = 'TLX1';
const LEX_IDX_CACHE = 'tlm-lex-index-v1';

/** Build a compact bucketed binary snapshot (TLX1) from a Lexicon or raw TSV string.
 *  Allows IndexedLexicon to boot in ~2-5 ms (vs ~300-500 ms for eager 5-Map parsing)
 *  while decoding only the buckets actually touched during typing. */
export function buildLexSnapshot(lexOrRaw, { snapMin = 30 } = {}) {
  const lex = typeof lexOrRaw === 'string' ? new Lexicon(lexOrRaw, { snapMin }) : lexOrRaw;
  lex.ensureIndexed();
  const enc = new TextEncoder();
  const chunks = [];
  let offset = 0;
  const packMap = (map, valEncoder, prefixLen = 1) => {
    const groups = new Map();
    for (const [k, v] of map) {
      const b = k.length ? k.slice(0, prefixLen) : '';
      let arr = groups.get(b);
      if (!arr) { arr = []; groups.set(b, arr); }
      arr.push(`${k}\t${valEncoder(v)}`);
    }
    const dir = {};
    for (const [b, lines] of groups) {
      const bytes = enc.encode(lines.join('\n'));
      dir[b] = [offset, bytes.byteLength];
      chunks.push(bytes);
      offset += bytes.byteLength;
    }
    return dir;
  };
  const headerObj = {
    v: 1,
    snapMin,
    size: lex.freq.size,
    freq: packMap(lex.freq, (v) => String(v)),
    full: packMap(lex.full, (v) => v.join('|'), 2),
    nn: packMap(lex.nn, (v) => v.join('|'), 2),
    snap: packMap(lex.snap, (v) => v),
    cbsnap: packMap(lex.cbsnap, (v) => v),
  };
  const hdrBytes = enc.encode(JSON.stringify(headerObj));
  const total = 8 + hdrBytes.byteLength + offset;
  const out = new Uint8Array(total);
  out[0] = 84; out[1] = 76; out[2] = 88; out[3] = 49; // 'TLX1'
  new DataView(out.buffer).setUint32(4, hdrBytes.byteLength, true);
  out.set(hdrBytes, 8);
  let pos = 8 + hdrBytes.byteLength;
  for (const ch of chunks) { out.set(ch, pos); pos += ch.byteLength; }
  return out;
}

class _LazyBucketMap {
  constructor(buf, baseOff, dir, valDecoder, prefixLen = 1) {
    this._buf = buf;
    this._base = baseOff;
    this._dir = dir;
    this._dec = valDecoder;
    this._plen = prefixLen;
    this._loaded = new Map();
    this._td = new TextDecoder();
  }
  _bucket(k) {
    if (typeof k !== 'string' || !k.length) return null;
    const b = k.slice(0, this._plen);
    let m = this._loaded.get(b);
    if (m !== undefined) return m;
    const span = this._dir[b];
    if (!span) { this._loaded.set(b, null); return null; }
    const [off, len] = span;
    if (off < 0 || len < 0 || this._base + off + len > this._buf.byteLength) {
      throw new Error('TLX1 snapshot truncated');
    }
    const txt = this._td.decode(this._buf.subarray(this._base + off, this._base + off + len));
    m = new Map();
    if (txt.length) {
      for (const line of txt.split('\n')) {
        const t = line.indexOf('\t');
        if (t > 0) m.set(line.slice(0, t), this._dec(line.slice(t + 1)));
      }
    }
    this._loaded.set(b, m);
    return m;
  }
  get(k) { const m = this._bucket(k); return m ? m.get(k) : undefined; }
  has(k) { const m = this._bucket(k); return m ? m.has(k) : false; }
}

/** Drop-in lazy bucketed Lexicon reader backed by a TLX1 binary snapshot.
 *  100% API- and ranking-identical to Lexicon, with ~50-100x faster warm startup. */
export class IndexedLexicon {
  constructor(bytes, { expectedSnapMin = null } = {}) {
    const buf = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    if (buf.byteLength < 12 || buf[0] !== 84 || buf[1] !== 76 || buf[2] !== 88 || buf[3] !== 49) {
      throw new Error('Invalid TLX1 magic');
    }
    const hdrLen = new DataView(buf.buffer, buf.byteOffset, buf.byteLength).getUint32(4, true);
    if (hdrLen <= 0 || 8 + hdrLen > buf.byteLength) throw new Error('Corrupt TLX1 header');
    const hdr = JSON.parse(new TextDecoder().decode(buf.subarray(8, 8 + hdrLen)));
    if (hdr.v !== 1 || !hdr.freq || !hdr.full || !hdr.nn || !hdr.snap || !hdr.cbsnap) {
      throw new Error('Unsupported TLX1 schema');
    }
    if (expectedSnapMin !== null && hdr.snapMin !== expectedSnapMin) {
      throw new Error('TLX1 snapMin mismatch');
    }
    const baseOff = 8 + hdrLen;
    // Validate max span upfront so truncated snapshots fail fast and trigger TSV fallback
    for (const sec of [hdr.freq, hdr.full, hdr.nn, hdr.snap, hdr.cbsnap]) {
      for (const k in sec) {
        const [off, len] = sec[k];
        if (off < 0 || len < 0 || baseOff + off + len > buf.byteLength) {
          throw new Error('Truncated TLX1 payload');
        }
      }
    }
    this.snapMin = hdr.snapMin;
    this.size = hdr.size || 0;
    this._indexed = true;
    this.freq = new _LazyBucketMap(buf, baseOff, hdr.freq, (v) => parseInt(v, 10));
    this.full = new _LazyBucketMap(buf, baseOff, hdr.full, (v) => v.split('|'), 2);
    this.nn = new _LazyBucketMap(buf, baseOff, hdr.nn, (v) => v.split('|'), 2);
    this.snap = new _LazyBucketMap(buf, baseOff, hdr.snap, (v) => v);
    this.cbsnap = new _LazyBucketMap(buf, baseOff, hdr.cbsnap, (v) => v);
  }
  ensureIndexed() {}
}

/** Load a cached TLX1 IndexedLexicon from Cache API when available, or parse raw TSV and populate cache in background. */
async function loadOrBuildLexicon(rawTsv, { snapMin = 30, cacheKey = null, cache = true } = {}) {
  if (cache && cacheKey && typeof caches !== 'undefined') {
    try {
      const c = await caches.open(LEX_IDX_CACHE);
      const hit = await c.match(cacheKey);
      if (hit) {
        try {
          const bytes = new Uint8Array(await hit.arrayBuffer());
          return new IndexedLexicon(bytes, { expectedSnapMin: snapMin });
        } catch (_) {
          // Corrupt or truncated snapshot: evict and fall back cleanly to raw TSV
          c.delete(cacheKey).catch(() => {});
        }
      }
      const lex = new Lexicon(rawTsv, { snapMin });
      // Build and persist TLX1 snapshot in background without blocking return
      Promise.resolve().then(() => {
        const snap = buildLexSnapshot(lex, { snapMin });
        if (typeof Response !== 'undefined') {
          return c.put(cacheKey, new Response(snap, { headers: { 'Content-Type': 'application/octet-stream' } }));
        }
      }).catch(() => {});
      return lex;
    } catch (_) {}
  }
  return new Lexicon(rawTsv, { snapMin });
}

/** One int8 seq2seq member (encoder + one-step decoder + its own vocab). An ensemble = mean teacher-forced log-prob over members. */
export class Seq2Seq {
  constructor(ort, enc, dec, vocab, cfg) {
    this.ort = ort; this.enc = enc; this.dec = dec;
    this.s2i = new Map(vocab.src.map((c, i) => [c, i])); this.tgt = vocab.tgt; this.t2i = new Map(vocab.tgt.map((c, i) => [c, i]));
    this.maxSrc = cfg.max_src; this.D = cfg.d; this.rev = !!cfg.rev; this.revSrc = cfg.rev_src !== undefined && cfg.rev_src !== null ? !!cfg.rev_src : this.rev; this.lower = vocab.src.length < 50;
    const decIns = dec.inputNames || [], encOuts = enc.outputNames || [];
    this.hasKV = decIns.includes('past_k_0') && encOuts.includes('ca_k_0');
    this.nLayers = this.hasKV ? decIns.filter((n) => n.startsWith('past_k_')).length : 0;
  }
  _ids(word, lang) {
    if (this.lower) word = word.toLowerCase();
    const chars = [];
    for (const c of word) if (this.s2i.has(c)) chars.push(this.s2i.get(c));
    if (this.revSrc) chars.reverse();
    const ids = [this.s2i.get(`<${lang}>`), ...chars];
    ids.length = Math.min(ids.length, this.maxSrc);
    return ids;
  }
  async encode(word, lang) {
    const ids = this._ids(word, lang), T = this.ort.Tensor;
    const res = await this.enc.run({ src: new T('int64', BigInt64Array.from(ids, BigInt), [1, ids.length]) });
    const mem = res.mem.data;
    let caKV = null;
    if (this.hasKV) {
      caKV = [];
      for (let i = 0; i < this.nLayers; i++) {
        const kt = res[`ca_k_${i}`], vt = res[`ca_v_${i}`];
        caKV.push({ k: kt.data, v: vt.data, dims: kt.dims });
      }
    }
    return { ids, mem, caKV, S: ids.length, word, lang };
  }
  _tile(e, K) {
    const T = this.ort.Tensor, { ids, mem, S } = e, D = this.D;
    const memK = new Float32Array(K * S * D); for (let k = 0; k < K; k++) memK.set(mem, k * S * D);
    const one = BigInt64Array.from(ids, BigInt), srcK = new BigInt64Array(K * S); for (let k = 0; k < K; k++) srcK.set(one, k * S);
    return { memT: new T('float32', memK, [K, S, D]), srcT: new T('int64', srcK, [K, S]) };
  }
  _tileKV(e, B) {
    const T = this.ort.Tensor, { ids, caKV, S } = e;
    const one = BigInt64Array.from(ids, BigInt), srcB = new BigInt64Array(B * S);
    for (let b = 0; b < B; b++) srcB.set(one, b * S);
    const [, H, , dk] = caKV[0].dims, stride = H * S * dk;
    const caK = [], caV = [];
    for (let i = 0; i < this.nLayers; i++) {
      const kBuf = new Float32Array(B * stride), vBuf = new Float32Array(B * stride);
      for (let b = 0; b < B; b++) { kBuf.set(caKV[i].k, b * stride); vBuf.set(caKV[i].v, b * stride); }
      caK.push(new T('float32', kBuf, [B, H, S, dk]));
      caV.push(new T('float32', vBuf, [B, H, S, dk]));
    }
    return { srcT: new T('int64', srcB, [B, S]), caK, caV, H, dk };
  }
  /** teacher-forced log P(native | roman) for a list of candidate words.
   *  s38 parity: int8 dynamic quantisation makes the score depend on the decoder batch composition, so (like model/onnx_backend.py
   *  OnnxBackend.score) every (roman, candidate) is scored once, in a batch of only the not-yet-cached unique candidates, then cached. */
  async score(e, cands) {
    if (!this._sc) this._sc = new Map();
    const pre = `${e.lang}\u0001${e.word}\u0001`, miss = [], scores = new Map();
    // Keep this request's scores alive even if another call rolls over the cache.
    for (const c of cands) {
      if (scores.has(c)) continue;
      const value = this._sc.get(pre + c);
      scores.set(c, value);
      if (value === undefined) miss.push(c);
    }
    if (miss.length) {
      const r = await this._scoreRaw(e, miss);
      if (this._sc.size + miss.length > 800000) this._sc.clear();
      miss.forEach((c, j) => {
        scores.set(c, r[j]);
        if (this._sc.size < 800000) this._sc.set(pre + c, r[j]);
      });
    }
    return cands.map((c) => scores.get(c) ?? -1e9);
  }
  async _scoreRaw(e, cands) {
    if (this.rev) cands = cands.map((c) => [...c].reverse().join(''));
    const T = this.ort.Tensor, V = this.tgt.length, N = cands.length, out = new Array(N).fill(-1e9);
    const ok = []; for (let i = 0; i < N; i++) if ([...cands[i]].every((c) => this.t2i.has(c)) && cands[i].length <= 32) ok.push(i);
    if (!ok.length) return out;
    const Lm = Math.max(...ok.map((i) => [...cands[i]].length)) + 1, M = ok.length;
    const tg = new BigInt64Array(M * Lm), lab = new Int32Array(M * Lm);
    ok.forEach((ci, a) => {
      const t = [1, ...[...cands[ci]].map((c) => this.t2i.get(c)), 2];
      for (let j = 0; j < t.length - 1; j++) { tg[a * Lm + j] = BigInt(t[j]); lab[a * Lm + j] = t[j + 1]; }
    });
    let lp;
    if (this.hasKV) {
      const { srcT, caK, caV, H, dk } = this._tileKV(e, M);
      const feeds = { src: srcT, tgt: new T('int64', tg, [M, Lm]) };
      for (let i = 0; i < this.nLayers; i++) {
        feeds[`past_k_${i}`] = new T('float32', new Float32Array(0), [M, H, 0, dk]);
        feeds[`past_v_${i}`] = new T('float32', new Float32Array(0), [M, H, 0, dk]);
        feeds[`ca_k_${i}`] = caK[i];
        feeds[`ca_v_${i}`] = caV[i];
      }
      lp = (await this.dec.run(feeds)).logp.data;
    } else {
      const { memT, srcT } = this._tile(e, M);
      lp = (await this.dec.run({ mem: memT, src: srcT, tgt: new T('int64', tg, [M, Lm]) })).logp.data;
    }
    ok.forEach((ci, a) => { let s = 0; for (let j = 0; j < Lm; j++) { if (lab[a * Lm + j] === 0) break; s += lp[(a * Lm + j) * V + lab[a * Lm + j]]; } out[ci] = s; });
    return out;
  }
  async _beamKV(e, K) {
    const T = this.ort.Tensor, V = this.tgt.length, nL = this.nLayers;
    const tileCache = new Map();
    const getTile = (B) => {
      let t = tileCache.get(B);
      if (!t) { t = this._tileKV(e, B); tileCache.set(B, t); }
      return t;
    };
    const t0 = getTile(1), { H, dk } = t0;
    const feeds0 = { src: t0.srcT, tgt: new T('int64', BigInt64Array.from([1n]), [1, 1]) };
    for (let i = 0; i < nL; i++) {
      feeds0[`past_k_${i}`] = new T('float32', new Float32Array(0), [1, H, 0, dk]);
      feeds0[`past_v_${i}`] = new T('float32', new Float32Array(0), [1, H, 0, dk]);
      feeds0[`ca_k_${i}`] = t0.caK[i];
      feeds0[`ca_v_${i}`] = t0.caV[i];
    }
    let res = await this.dec.run(feeds0);
    let lp = res.logp.data;
    const topS0 = new Float64Array(K).fill(-1e30), topV0 = new Int32Array(K);
    for (let v = 2; v < V; v++) {
      const s = lp[v];
      if (s > topS0[K - 1] || (s === topS0[K - 1] && v < topV0[K - 1])) {
        let p = K - 1;
        while (p > 0 && (s > topS0[p - 1] || (s === topS0[p - 1] && v < topV0[p - 1]))) {
          topS0[p] = topS0[p - 1]; topV0[p] = topV0[p - 1]; p--;
        }
        topS0[p] = s; topV0[p] = v;
      }
    }
    let ys = Array.from({ length: K }, (_, j) => [1, topV0[j]]);
    let sc = Float32Array.from(topS0);
    let fin = Array.from({ length: K }, (_, j) => topV0[j] === 2);
    let cacheSlot = Array.from({ length: K }, (_, j) => (fin[j] ? -1 : 0));
    let prevK = Array.from({ length: nL }, (_, i) => res[`present_k_${i}`].data);
    let prevV = Array.from({ length: nL }, (_, i) => res[`present_v_${i}`].data);

    for (let step = 1; step < 34; step++) {
      if (fin.every(Boolean)) break;
      const active = [];
      for (let k = 0; k < K; k++) if (!fin[k] && sc[k] > -1e8) active.push(k);
      const A = active.length;
      if (A === 0) break;
      const tA = getTile(A);
      const tg = new BigInt64Array(A);
      for (let a = 0; a < A; a++) tg[a] = BigInt(ys[active[a]][step]);
      const feeds = { src: tA.srcT, tgt: new T('int64', tg, [A, 1]) };
      const stride = H * step * dk;
      for (let i = 0; i < nL; i++) {
        const pk = new Float32Array(A * stride), pv = new Float32Array(A * stride);
        const srcK = prevK[i], srcV = prevV[i];
        for (let a = 0; a < A; a++) {
          const sl = cacheSlot[active[a]] * stride;
          pk.set(srcK.subarray(sl, sl + stride), a * stride);
          pv.set(srcV.subarray(sl, sl + stride), a * stride);
        }
        feeds[`past_k_${i}`] = new T('float32', pk, [A, H, step, dk]);
        feeds[`past_v_${i}`] = new T('float32', pv, [A, H, step, dk]);
        feeds[`ca_k_${i}`] = tA.caK[i];
        feeds[`ca_v_${i}`] = tA.caV[i];
      }
      res = await this.dec.run(feeds);
      lp = res.logp.data;
      const topS = new Float64Array(K).fill(-1e30), topK = new Int32Array(K), topV = new Int32Array(K);
      const activeIdx = new Int32Array(K).fill(-1);
      for (let a = 0; a < A; a++) activeIdx[active[a]] = a;
      for (let k = 0; k < K; k++) {
        if (fin[k]) {
          const s = sc[k], tie = k * V;
          if (s > topS[K - 1] || (s === topS[K - 1] && tie < topK[K - 1] * V + topV[K - 1])) {
            let p = K - 1;
            while (p > 0 && (s > topS[p - 1] || (s === topS[p - 1] && tie < topK[p - 1] * V + topV[p - 1]))) {
              topS[p] = topS[p - 1]; topK[p] = topK[p - 1]; topV[p] = topV[p - 1]; p--;
            }
            topS[p] = s; topK[p] = k; topV[p] = 0;
          }
          continue;
        }
        const a = activeIdx[k];
        if (a < 0) continue;
        const sk = sc[k], base = a * V;
        for (let v = 2; v < V; v++) {
          const s = sk + lp[base + v], tie = k * V + v;
          if (s > topS[K - 1] || (s === topS[K - 1] && tie < topK[K - 1] * V + topV[K - 1])) {
            let p = K - 1;
            while (p > 0 && (s > topS[p - 1] || (s === topS[p - 1] && tie < topK[p - 1] * V + topV[p - 1]))) {
              topS[p] = topS[p - 1]; topK[p] = topK[p - 1]; topV[p] = topV[p - 1]; p--;
            }
            topS[p] = s; topK[p] = k; topV[p] = v;
          }
        }
      }
      const nextYs = new Array(K), nextFin = new Array(K), nextSlot = new Array(K);
      const nextSc = new Float32Array(K);
      for (let j = 0; j < K; j++) {
        const pk = topK[j], pv = topV[j];
        nextYs[j] = ys[pk].concat([pv]);
        nextSc[j] = topS[j];
        nextFin[j] = fin[pk] || pv === 2;
        nextSlot[j] = nextFin[j] ? -1 : activeIdx[pk];
      }
      ys = nextYs; sc = nextSc; fin = nextFin; cacheSlot = nextSlot;
      prevK = Array.from({ length: nL }, (_, i) => res[`present_k_${i}`].data);
      prevV = Array.from({ length: nL }, (_, i) => res[`present_v_${i}`].data);
    }
    const out = [], seen = new Set();
    for (let k = 0; k < K; k++) {
      let w = ''; for (const t of ys[k].slice(1)) { if (t === 0 || t === 2) break; w += this.tgt[t]; }
      if (this.rev) w = [...w].reverse().join('');
      if (w && !seen.has(w) && sc[k] > -1e8) { seen.add(w); out.push([w, sc[k]]); }
    }
    return out;
  }
  async beam(e, K) {
    if (this.hasKV) return this._beamKV(e, K);
    const T = this.ort.Tensor, V = this.tgt.length, { memT, srcT } = this._tile(e, K);
    let ys = Array.from({ length: K }, () => [1]); let sc = new Float32Array(K).fill(-1e9); sc[0] = 0; let fin = new Array(K).fill(false);
    for (let step = 0; step < 34; step++) {
      const L = ys[0].length, tg = new BigInt64Array(K * L);
      for (let k = 0; k < K; k++) for (let j = 0; j < L; j++) tg[k * L + j] = BigInt(ys[k][j]);
      const lp = (await this.dec.run({ mem: memT, src: srcT, tgt: new T('int64', tg, [K, L]) })).logp.data;
      const topS = new Float64Array(K).fill(-1e30), topK = new Int32Array(K), topV = new Int32Array(K);
      for (let k = 0; k < K; k++) {
        const base = (k * L + L - 1) * V;
        if (fin[k]) {
          const s = sc[k], tie = k * V;
          if (s > topS[K - 1] || (s === topS[K - 1] && tie < topK[K - 1] * V + topV[K - 1])) {
            let p = K - 1;
            while (p > 0 && (s > topS[p - 1] || (s === topS[p - 1] && tie < topK[p - 1] * V + topV[p - 1]))) {
              topS[p] = topS[p - 1]; topK[p] = topK[p - 1]; topV[p] = topV[p - 1]; p--;
            }
            topS[p] = s; topK[p] = k; topV[p] = 0;
          }
          continue;
        }
        const sk = sc[k];
        if (sk <= -1e8) continue;
        for (let v = 2; v < V; v++) {
          const s = sk + lp[base + v], tie = k * V + v;
          if (s > topS[K - 1] || (s === topS[K - 1] && tie < topK[K - 1] * V + topV[K - 1])) {
            let p = K - 1;
            while (p > 0 && (s > topS[p - 1] || (s === topS[p - 1] && tie < topK[p - 1] * V + topV[p - 1]))) {
              topS[p] = topS[p - 1]; topK[p] = topK[p - 1]; topV[p] = topV[p - 1]; p--;
            }
            topS[p] = s; topK[p] = k; topV[p] = v;
          }
        }
      }
      const top = Array.from({ length: K }, (_, j) => [topS[j], topK[j], topV[j]]);
      ys = top.map(([, k, v]) => ys[k].concat([v])); fin = top.map(([, k, v]) => fin[k] || v === 2); sc = Float32Array.from(top, (x) => x[0]);
      if (fin.every(Boolean)) break;
    }
    const out = [], seen = new Set();
    for (let k = 0; k < K; k++) {
      let w = ''; for (const t of ys[k].slice(1)) { if (t === 0 || t === 2) break; w += this.tgt[t]; }
      if (this.rev) w = [...w].reverse().join('');
      if (w && !seen.has(w) && sc[k] > -1e8) { seen.add(w); out.push([w, sc[k]]); }
    }
    return out;
  }
}

const DEFAULT_MODEL_CACHE = 'tlm-model-cache-v1';

/** Persistent Cache API loader (falls back cleanly to fetch in Node/private mode). */
function makeDefaultLoader(base, { cache = true, cacheName = DEFAULT_MODEL_CACHE } = {}) {
  let cachePromise = null;
  const openCache = () => {
    if (!cache || typeof caches === 'undefined') return Promise.resolve(null);
    if (!cachePromise) cachePromise = caches.open(cacheName).catch(() => null);
    return cachePromise;
  };
  return async (n) => {
    const url = `${base}/${n}`;
    const bin = n.endsWith('.onnx');
    const read = async (r) => (bin ? new Uint8Array(await r.arrayBuffer()) : await r.text());
    const c = await openCache();
    if (c) {
      try {
        const hit = await c.match(url);
        if (hit) return await read(hit);
      } catch (_) {}
    }
    const r = await fetch(url);
    if (!r.ok) throw new Error(n);
    if (c) {
      try { await c.put(url, r.clone()); } catch (_) {}
    }
    return read(r);
  };
}

/** Bounded-concurrency FIFO queue around ort.InferenceSession.create() to cap WASM heap spikes. */
function makeSessionCompiler(ort, sessionOptions, concurrency = 2) {
  const limit = Math.max(1, Number.isFinite(concurrency) ? Math.floor(concurrency) : 2);
  let active = 0;
  const queue = [];
  const pump = () => {
    while (active < limit && queue.length > 0) {
      const job = queue.shift();
      active++;
      let p;
      try { p = Promise.resolve(ort.InferenceSession.create(job.buf, sessionOptions)); }
      catch (e) { p = Promise.reject(e); }
      p.then(job.resolve, job.reject).finally(() => { active--; pump(); });
    }
  };
  return (buf) => new Promise((resolve, reject) => {
    queue.push({ buf, resolve, reject });
    pump();
  });
}

function _guardPromise(p) {
  if (p && typeof p.catch === 'function') p.catch(() => {});
  return p;
}

function normalizeEnsembleWeights(weights, n) {
  if (weights === undefined || weights === null) return null;
  if (!Array.isArray(weights) || weights.length !== n) {
    throw new Error(`ensemble_weights length (${Array.isArray(weights) ? weights.length : typeof weights}) must match ensemble size (${n})`);
  }
  let sum = 0;
  const out = new Array(n);
  for (let i = 0; i < n; i++) {
    const raw = weights[i];
    if (typeof raw !== 'number' || !Number.isFinite(raw) || raw < 0) {
      throw new Error(`ensemble_weights[${i}] must be a finite non-negative number`);
    }
    out[i] = raw;
    sum += raw;
  }
  if (sum <= 0) throw new Error('ensemble_weights must have a positive sum');
  return out.map((w) => w / sum);

}

export class Transliterator {
  constructor(ort, members, cfg, lex, direct) {
    this.ort = ort; this.members = members;
    this.baseIdx = []; this.specIdx = [];
    members.forEach((m, i) => (m.lower ? this.specIdx : this.baseIdx).push(i));
    this._rawEnsembleWeights = cfg.ensemble_weights ?? null;
    this.ensembleWeights = members.length > 0 ? normalizeEnsembleWeights(this._rawEnsembleWeights, members.length) : null;
    this.dual = this.baseIdx.length > 0 && this.specIdx.length > 0 && this.ensembleWeights === null;
    this.keep = new Set(cfg.keep); this.lex = lex; this.direct = direct;
    this.P = Object.assign({ lam: 0.5, mu: 2.0, direct: 8.0, direct_step: 3.0, snap_ratio: 0.1, comp2_pen: 2.5, comp_pen: 3.0, nn_pen: 1.0, n_full: 16, n_nn: 6, n_stem: 4, K: 5, snap_min: 30, beam_thr: -1.5, ctx_beta: 1.0, ctx_margin: 8.0, ctx_unk: 2.0, ctx_temp: 1.0, ctx_min_lp: null, sw_w: 0.40, sw_temp: 1.15, lm_mu: 0.3, lm_skel: 0.0, lm_margin: 4.0, lm_lam: 0.85, oov: 0.0, oov_conf: 0.0, conf_lp: -0.3, fmin: 0, gate_k: 0, gate_d: 1.0, gate_hm: 1.0, gen_max: 0, gen_pen: 0, join_hon: true }, cfg.hybrid || {});
    if (this.P.alt_pen === undefined) this.P.alt_pen = 1.5;
    if (this.P.dfloor === undefined) this.P.dfloor = -4.0;
    this.rr = null; this.cx = null; this.sw_cx = null; this.sw_w = this.P.sw_w ?? 0.40; this.sw_temp = this.P.sw_temp ?? 1.15; this.lm = null;
    this.suf = Object.entries(cfg.suffixes || SUF_DEFAULT); this.JOIN = new Set(cfg.join || JOIN_DEFAULT);
    this.fastCache = new Map();
    this.definitive = new Set(); this.cache = new Map(); this.stats = { beam: 0, words: 0, tier0: 0 };
    this.neuralReady = members.length > 0;
    this.ctxReady = false;
    this.whenNeuralReady = Promise.resolve(this);
    this.whenCtxReady = Promise.resolve(this);
    this.whenReady = Promise.resolve(this);
  }
  attachNeural(members) {
    this.members = members;
    this.baseIdx = []; this.specIdx = [];
    members.forEach((m, i) => (m.lower ? this.specIdx : this.baseIdx).push(i));
    this.ensembleWeights = members.length > 0 ? normalizeEnsembleWeights(this._rawEnsembleWeights, members.length) : null;
    this.dual = this.baseIdx.length > 0 && this.specIdx.length > 0 && this.ensembleWeights === null;
    this.neuralReady = members.length > 0;
    // Purge provisional Tier-0 cache entries so every subsequent lookup uses 100% full neural scoring.
    this.cache.clear();
    this.fastCache.clear();
  }
  static _parseDirect(raw) {
    const direct = new Map(), definitive = new Set();
    for (const l of raw.split(/\r?\n/)) {
      const p = l.split('\t');
      if (p.length >= 2) {
        const v = p.slice(1);
        if (v[0].startsWith('!')) { v[0] = v[0].slice(1); definitive.add(p[0]); }
        direct.set(p[0], v);
      }
    }
    return { direct, definitive };
  }
  static _prefetchCtxAssets({ L, cfgo, quant, useCtx, useSubwordCtx, ctx = null }) {
    const safe = (p) => p.then((v) => ({ ok: true, v }), (e) => ({ ok: false, e }));
    const out = { ctx: null, subwordCtx: null, lm: null };
    if (cfgo.ctx && useCtx && !ctx) {
      out.ctx = safe(Promise.all([L(`ctx.${quant}.onnx`), L('ctx_vocab.txt')]));
    }
    if (cfgo.subword_ctx && useCtx && useSubwordCtx) {
      const swTok = cfgo.subword_ctx_vocab || 'subword_ctx/sp_ne_8k.tsv';
      const specs = Array.isArray(cfgo.subword_ctx)
        ? cfgo.subword_ctx
            .map((entry) => {
              if (typeof entry === 'string') return { model: entry, weight: 1.0 };
              if (Array.isArray(entry)) return { model: entry[0], weight: Number(entry[1] ?? 1.0) };
              if (entry && typeof entry === 'object') return { model: entry.model || entry.path, weight: Number(entry.weight ?? 1.0) };
              return null;
            })
            .filter((x) => x && x.model && x.weight > 0)
        : [{ model: typeof cfgo.subword_ctx === 'string' ? cfgo.subword_ctx : `subword_ctx/subword_ctx.${quant}.onnx`, weight: 1.0 }];
      if (specs.length) {
        out.subwordCtx = safe(Promise.all([
          L(swTok),
          Promise.allSettled(specs.map(async ({ model, weight }) => ({ buf: await L(model), weight }))),
        ]));
      }
    }
    if (cfgo.lm_file) {
      out.lm = safe(L(cfgo.lm_file));
    }
    return out;
  }
  static async _loadCtxModels(T, { ort, L, cfgo, sessionOptions, quant, useCtx, useSubwordCtx, S, ctx = null, compile = null, compileConcurrency = 2, prefetched = null }) {
    const runCompile = compile || makeSessionCompiler(ort, sessionOptions, compileConcurrency);
    const pre = prefetched || Transliterator._prefetchCtxAssets({ L, cfgo, quant, useCtx, useSubwordCtx, ctx });
    const unwrap = async (x) => {
      const v = await x;
      if (v && typeof v === 'object' && 'ok' in v && ('v' in v || 'e' in v)) {
        if (!v.ok) throw v.e;
        return v.v;
      }
      return v;
    };
    const tasks = [];
    if (cfgo.ctx && useCtx && ctx) { T.cx = ctx; } else if (pre.ctx) {
      tasks.push((async () => {
        const [cb, cv] = await unwrap(pre.ctx);
        T.cx = new CtxScorer(ort, await runCompile(cb), S(cv).split(/\r?\n/));
      })());
    }
    if (pre.subwordCtx) {
      tasks.push((async () => {
        try {
          const [sv, settledBufs] = await unwrap(pre.subwordCtx);
          const tok = new UnigramTokenizer(S(sv));
          const settled = await Promise.allSettled(
            settledBufs
              .filter((r) => r.status === 'fulfilled')
              .map(async (r) => [new SubwordCtxScorer(ort, await runCompile(r.value.buf), tok), r.value.weight]),
          );
          const loaded = settled.filter((r) => r.status === 'fulfilled').map((r) => r.value);
          if (loaded.length === 1) T.sw_cx = loaded[0][0];
          else if (loaded.length > 1) T.sw_cx = new BlendedSubwordCtxScorer(loaded);
          else T.sw_cx = null;
          if (cfgo.hybrid?.sw_w != null) T.sw_w = cfgo.hybrid.sw_w;
          if (cfgo.hybrid?.sw_temp != null) T.sw_temp = cfgo.hybrid.sw_temp;
        } catch (e) { T.sw_cx = null; }
      })());
    }
    if (pre.lm) {
      tasks.push((async () => {
        try {
          T.lm = new CompactLM(S(await unwrap(pre.lm)));
        } catch (e) { T.lm = null; }
      })());
    }
    await Promise.all(tasks);
    T.ctxReady = true;
    return T;
  }
  /** loader(name) -> Uint8Array | string ; defaults to persistent Cache API + fetch(base + '/' + name) */
  static async create({ ort, base = './model', loader, sessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all' }, quant = 'int8', useCtx = true, useSubwordCtx = true, lex = null, ctx = null, cache = true, lazyCtx = false, onCtxReady = null, compileConcurrency = 2 }) {
    const L = loader || makeDefaultLoader(base, { cache });
    const S = (x) => (typeof x === 'string' ? x : new TextDecoder().decode(x)), J = (x) => JSON.parse(S(x));
    const compile = makeSessionCompiler(ort, sessionOptions, compileConcurrency);

    // Wave 1: fetch config.json alongside all known base assets in parallel
    const cfgP = L('config.json');
    const encP = _guardPromise(L(`encoder.${quant}.onnx`));
    const decP = _guardPromise(L(`decoder.${quant}.onnx`));
    const vocabP = _guardPromise(L('vocab.json'));
    const dneP = _guardPromise(L('direct_ne.tsv'));
    const lneP = lex ? null : _guardPromise(L('lex_ne.tsv'));
    const lhiP = lex ? null : _guardPromise(L('lex_hi.tsv'));

    // Start base ONNX compiles as soon as buffers arrive (bounded by compileConcurrency)
    const baseEncP = _guardPromise(encP.then(compile));
    const baseDecP = _guardPromise(decP.then(compile));

    // Wave 2: parse config.json and immediately dispatch all remaining config-derived assets in one parallel batch
    const cfgo = J(await cfgP);
    const ensPs = (cfgo.ensemble || []).map((sub) => _guardPromise(
      Promise.all([
        L(`${sub}/encoder.${quant}.onnx`).then(compile),
        L(`${sub}/decoder.${quant}.onnx`).then(compile),
        L(`${sub}/vocab.json`),
        L(`${sub}/config.json`),
      ]).then(([e, d, vB, cB]) => new Seq2Seq(ort, e, d, J(vB), J(cB)))
    ));
    const rrP = cfgo.rerank ? _guardPromise(L('rerank.json')) : null;
    const ctxPrefetch = Transliterator._prefetchCtxAssets({ L, cfgo, quant, useCtx, useSubwordCtx, ctx });

    const baseP = Promise.all([baseEncP, baseDecP, vocabP]).then(([enc, dec, vocab]) => new Seq2Seq(ort, enc, dec, J(vocab), cfgo));
    const [members, dne, lne, lhi, rrB] = await Promise.all([
      Promise.all([baseP, ...ensPs]),
      dneP,
      lneP,
      lhiP,
      rrP,
    ]);

    const { direct, definitive } = Transliterator._parseDirect(S(dne));
    const snapMin = cfgo.hybrid?.snap_min ?? 30;
    const lneStr = lex ? null : S(lne);
    const lexCacheKey = lneStr ? `https://tlm.local/lex-idx/v1/${encodeURIComponent(base)}/${snapMin}/${lneStr.length}` : null;
    const lexObj = lex || { ne: await loadOrBuildLexicon(lneStr, { snapMin, cacheKey: lexCacheKey, cache }), hi: new Lexicon(S(lhi), { index: false }) };
    const T = new Transliterator(ort, members, cfgo, lexObj, direct);
    T.definitive = definitive;
    if (cfgo.rerank) { T.rr = J(rrB); T.P.beam_thr = T.rr.beam_thr; }
    const ctxPromise = Transliterator._loadCtxModels(T, { ort, L, cfgo, sessionOptions, quant, useCtx, useSubwordCtx, S, ctx, compile, compileConcurrency, prefetched: ctxPrefetch }).then((t) => { onCtxReady?.(t); return t; });
    T.whenCtxReady = ctxPromise;
    T.whenReady = ctxPromise;
    if (!lazyCtx) await ctxPromise;
    return T;
  }
  /** 0 ms Tier-0 Instant Boot: returns immediately with lexicon + direct rules while ONNX compiles in background.
   *  Once `T.whenReady` resolves, output is 100% bit-for-bit identical to `Transliterator.create()`. */
  static async createInstant({ ort, base = './model', loader, sessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all' }, quant = 'int8', useCtx = true, useSubwordCtx = true, lex = null, ctx = null, cache = true, onNeuralReady = null, onCtxReady = null, compileConcurrency = 2 }) {
    const isLazyOrt = typeof ort === 'function' || typeof ort?.then === 'function';
    if (typeof ort?.then === 'function') ort.catch(() => {});
    const L = loader || makeDefaultLoader(base, { cache });
    const S = (x) => (typeof x === 'string' ? x : new TextDecoder().decode(x)), J = (x) => JSON.parse(S(x));
    const reqs = [L('config.json'), L('direct_ne.tsv')];
    if (!lex) reqs.push(L('lex_ne.tsv'), L('lex_hi.tsv'));
    const [cfg, dne, lne, lhi] = await Promise.all(reqs);
    const cfgo = J(cfg);
    const { direct, definitive } = Transliterator._parseDirect(S(dne));
    const snapMin = cfgo.hybrid?.snap_min ?? 30;
    const lneStr = lex ? null : S(lne);
    const lexCacheKey = lneStr ? `https://tlm.local/lex-idx/v1/${encodeURIComponent(base)}/${snapMin}/${lneStr.length}` : null;
    const lexObj = lex || { ne: await loadOrBuildLexicon(lneStr, { snapMin, cacheKey: lexCacheKey, cache }), hi: new Lexicon(S(lhi), { index: false }) };
    const T = new Transliterator(isLazyOrt ? null : ort, [], cfgo, lexObj, direct);
    T.definitive = definitive;

    // Wave 2 (background): dispatch all neural, ensemble, rerank, and context asset fetches in one parallel batch
    const ortP = _guardPromise(Promise.resolve().then(() => (typeof ort === 'function' ? ort() : ort)));
    const encP = _guardPromise(L(`encoder.${quant}.onnx`));
    const decP = _guardPromise(L(`decoder.${quant}.onnx`));
    const vocabP = _guardPromise(L('vocab.json'));
    const ensAssetPs = (cfgo.ensemble || []).map((sub) => _guardPromise(
      Promise.all([
        L(`${sub}/encoder.${quant}.onnx`),
        L(`${sub}/decoder.${quant}.onnx`),
        L(`${sub}/vocab.json`),
        L(`${sub}/config.json`),
      ])
    ));
    const rrP = cfgo.rerank ? _guardPromise(L('rerank.json')) : null;
    const ctxPrefetch = Transliterator._prefetchCtxAssets({ L, cfgo, quant, useCtx, useSubwordCtx, ctx });

    let sharedCompile = null;
    T.whenNeuralReady = (async () => {
      const resolvedOrt = await ortP;
      T.ort = resolvedOrt;
      const compile = makeSessionCompiler(resolvedOrt, sessionOptions, compileConcurrency);
      sharedCompile = compile;
      const baseP = Promise.all([encP.then(compile), decP.then(compile), vocabP])
        .then(([enc, dec, vocab]) => new Seq2Seq(resolvedOrt, enc, dec, J(vocab), cfgo));
      const ensPs = ensAssetPs.map((p) => p.then(([eB, dB, vB, cB]) =>
        Promise.all([compile(eB), compile(dB)]).then(([e, d]) => new Seq2Seq(resolvedOrt, e, d, J(vB), J(cB)))
      ));
      const [members, rrB] = await Promise.all([
        Promise.all([baseP, ...ensPs]),
        rrP,
      ]);
      if (cfgo.rerank) { T.rr = J(rrB); T.P.beam_thr = T.rr.beam_thr; }
      T.attachNeural(members);
      onNeuralReady?.(T);
      return T;
    })();
    T.whenCtxReady = T.whenNeuralReady.then(() =>
      Transliterator._loadCtxModels(T, { ort: T.ort, L, cfgo, sessionOptions, quant, useCtx, useSubwordCtx, S, ctx, compile: sharedCompile, compileConcurrency, prefetched: ctxPrefetch }).then((t) => { onCtxReady?.(t); return t; })
    );
    T.whenReady = T.whenCtxReady;
    return T;
  }

  // ------------------------------------------------------------ layer 2: neural primitives
  async _encode(word, lang) { const es = []; for (const m of this.members) es.push(await m.encode(word, lang)); es.word = word; return es; }
  /** ensemble teacher-forced log P: (weighted) mean over members, or Dual-Core Specialist PoE when base + specialist members are present */
  async _score(es, cands) {
    const n = this.members.length;
    if (n === 1) return this.members[0].score(es[0], cands);
    const outs = []; for (let i = 0; i < n; i++) outs.push(await this.members[i].score(es[i], cands));
    if (!this.dual) {
      const w = this.ensembleWeights;
      return cands.map((_, j) => {
        let s = 0;
        for (let i = 0; i < n; i++) {
          if (outs[i][j] <= -1e8) return -1e9;
          s += w ? w[i] * outs[i][j] : outs[i][j];
        }
        return w ? s : s / n;
      });
    }
    const nb = this.baseIdx.length, ns = this.specIdx.length, midUp = /[A-Z]/.test((es.word || '').slice(1));
    let mxA = -1e9, mxB = -1e9;
    const ab = cands.map((_, j) => {
      for (const o of outs) if (o[j] <= -1e8) return null;
      let a = 0, b = 0;
      for (const q of this.baseIdx) a += outs[q][j]; a /= nb;
      for (const q of this.specIdx) b += outs[q][j]; b /= ns;
      if (ENS.cap !== null && b >= ENS.cap_conf && (!ENS.cap_multi || es.cap)) a = Math.max(a, b - (es.capv !== undefined && es.capv !== null ? es.capv : ENS.cap));   // s39 two-tier: es.capv = ENS.cap_dial on dialectal suffix; s37 capped veto; s38 gate: es.cap = multi-word AND non-common (tail/OOV/dialectal) word
      if (a > mxA) mxA = a; if (b > mxB) mxB = b;
      return [a, b];
    });
    const bm = es.swc ? ENS.sw_bm : -0.42, dm = es.swc ? ENS.sw_dm : 0.32;
    const w = midUp ? 0.08 : (ENS.w_a4 !== null && !(ENS.std_lp !== null && mxA >= ENS.std_lp && mxB < mxA - 0.3)) ? ENS.w_a4 : (ENS.pan_primary && mxB >= ENS.conf && (mxA - mxB) <= ENS.defer) ? ENS.w : (((mxA < -0.95 && mxB >= -0.85 && mxB > mxA + 0.55) || (mxB >= bm && mxB > mxA + dm)) ? (es.swc ? 0.70 : 0.85) : (mxA < -1.25 ? 0.20 : 0.15));
    return ab.map((x) => (x === null ? -1e9 : (1 - w) * x[0] + w * x[1]));
  }
  /** union of every member's beam, re-scored by the ensemble mean */
  async _beam(es, K) {
    const n = this.members.length;
    if (n === 1) return this.members[0].beam(es[0], K);
    const names = []; const seen = new Set();
    for (let i = 0; i < n; i++) for (const [w] of await this.members[i].beam(es[i], K)) if (!seen.has(w)) { seen.add(w); names.push(w); }
    const sc = names.length ? await this._score(es, names) : [];
    return names.map((w, i) => [w, sc[i]]).sort((a, b) => b[1] - a[1]).slice(0, K).filter((x) => x[1] > -1e8);
  }
  /** neural-only beam (kept for diagnostics) */
  async topkWord(word, lang = 'ne', K = 5) { return this._beam(await this._encode(word, lang), K); }

  // ------------------------------------------------------------ layer 1: lexicon + morphology candidates
  lexCands(roman) {
    const P = this.P, L = this.lex.ne, out = new Map(), k = rkey(roman);
    for (const w of (L.full.get(k) || []).slice(0, P.n_full)) out.set(w, ['lex', L.freq.get(w)]);
    for (const w of (L.nn.get(k) || []).slice(0, P.n_nn)) if (!out.has(w)) out.set(w, ['lex_nn', L.freq.get(w)]);
    const rl = roman.toLowerCase().replace(/[^a-z]/g, '');
    for (const [sr, sd] of this.suf) {
      if (rl.endsWith(sr) && rl.length - sr.length >= 2) {
        const sk = rkey(rl.slice(0, -sr.length)); if (!sk) continue;
        const stemR = rl.slice(0, -sr.length);
        const stems = (L.full.get(sk) || []).slice(0, P.n_stem);
        for (const w of (L.nn.get(sk) || []).slice(0, 2)) if (!stems.includes(w)) stems.push(w);
        for (const w of (this.direct.get(stemR) || [])) if (!stems.includes(w)) stems.push(w);
        for (const st of stems) {
          if (this.JOIN.has(st)) continue;
          const w = st + sd;
          const sf = L.freq.has(st) ? L.freq.get(st) : 500;
          if (!out.has(w)) out.set(w, ['comp', L.freq.has(w) ? Math.max(L.freq.get(w), sf) : sf]);
        }
      }
    }
    return out;
  }
  comp2Cands(roman) {
    const rl = roman.toLowerCase().replace(/[^a-z]/g, ''), L = this.lex.ne, out = new Map();
    if (rl.length < 9) return out;
    for (let i = 3; i < rl.length - 2; i++) {
      for (const x of (L.full.get(rkey(rl.slice(0, i))) || []).slice(0, 2)) for (const y of (L.full.get(rkey(rl.slice(i))) || []).slice(0, 2)) {
        if ([...x].length >= 2 && [...y].length >= 2 && !out.has(x + y)) out.set(x + y, ['comp2', Math.min(L.freq.get(x), L.freq.get(y))]);
      }
    }
    return out;
  }
  _cbSnap(n, w) {
    const L = this.lex.ne;
    if (w && n.length >= 3 && !n.includes('ँ') && !n.includes('ं')) {
      const cb = L.cbsnap.get(n);
      if (cb && cb !== n && L.freq.has(cb)
          && !['छौँ', 'यौँ', 'ेनौँ', 'एँ', 'ेँ', 'थेँ', 'ऊँ', 'औँ'].some((s) => cb.endsWith(s))
          && L.freq.get(cb) >= this.P.snap_min
          && L.freq.get(cb) >= 2.5 * Math.max(L.freq.get(n) || 0, 1)) {
        let rkN = 0, dkN = 0;
        for (const c of rkey(w)) if (c === 'n' || c === 'm') rkN++;
        for (const c of dkey(n)) if (c === 'n' || c === 'm') dkN++;
        if (rkN <= dkN) return cb;
      }
    }
    return n;
  }
  canon(n, kind, w = '', lp = -99) {
    if (kind === 'direct') return this._cbSnap(n, w);   // s21: Pragya chandrabindu forms are canonical
    if (n === 'गरो') return 'गाह्रो';
    { const mr = /^(.*िरहे)(छ|छु|छौ|छौं|छौँ)$/u.exec(n); if (mr && /irahe(chh|x)/.test(w)) return mr[1] + 'को ' + mr[2]; }   // s14: lagirahechha -> लागिरहेको छ
    const wl = w.toLowerCase();
    if (wl === 'sorry' && n === 'सोरी') return 'सरी';
    if (n.endsWith('उन्छु')) n = n.slice(0, -4) + 'उँछु';
    if (n.startsWith('तपाईँ')) return 'तपाईं' + n.slice(5);
    if (n.startsWith('तपाई') && !n.startsWith('तपाईं') && !n.startsWith('तपाईँ')) return 'तपाईं' + n.slice(4);
    const mye = /^(.*(?:[ािीुू]|[गभआ]))ये(र|को|का|की|कै|न|पछि|मा|छ|थियो|)$/u.exec(n);   // s12: खायेर -> खाएर (ties go to the standard form)
    if (mye) { const alt = mye[1] + 'ए' + mye[2]; if ((this.lex.ne.freq.get(alt) || 0) >= (this.lex.ne.freq.get(n) || 0)) n = alt; }
    const L = this.lex.ne;
    if (n.endsWith('द्') && (L.freq.get(n.slice(0, -1)) || 0) >= 2 * (L.freq.get(n) || 0) && (L.freq.get(n.slice(0, -1)) || 0) >= 200) n = n.slice(0, -1);
    if (['hru', 'hrule', 'hrulai', 'hruko', 'hruma', 'hrubata'].some((x) => wl.endsWith(x)) && n.length >= 5 && n.includes('हरु')) {
      n = n.replace(/हरु(लाई|मा|को|का|की|ले|बाट|सँग|सित|देखि|सम्म|प्रति)?$/, 'हरू$1');
    }
    if ((['ii', 'ee', 'oo', 'uu', 'ng'].some((x) => wl.includes(x)) || /m[kgcjtdnpbsh]/.test(wl)) && lp > -1.8) return n;
    if (wl.includes('sh') && (n.includes('श') || n.includes('ष')) && lp > -1.2) return n;
    const alt = L.snap.get(hdkey(n));
    if (alt && alt !== n && L.freq.has(alt) && L.freq.get(alt) >= this.P.snap_min && (L.freq.get(n) || 0) < this.P.snap_ratio * L.freq.get(alt)) return alt;
    return this._cbSnap(n, w);
  }
  _b(f) { const P = this.P; return f >= P.fmin ? P.lam * Math.log1p(f) + P.mu - (f <= P.gen_max ? P.gen_pen : 0) : P.oov; }
  _prior(w, kind, f, lang, lp = 0, rkW = null, hasStrongLex = false) {
    const P = this.P, L = this.lex[lang];
    if (kind === 'beam') return L.freq.has(w) && !(hasStrongLex && rkW != null && dkey(w) !== rkW) ? this._b(L.freq.get(w)) : P.oov + (lp >= P.conf_lp ? P.oov_conf : 0);
    if (kind === 'direct') return P.direct - P.direct_step * f + (lp < P.dfloor ? P.dfloor - lp : 0);   // s14: a curated direct entry cannot be sunk by an overconfident model
    if (kind === 'comp2') return this._b(f) - P.comp2_pen;
    if (kind === 'lex') return this._b(f);
    if (kind === 'lex_nn') return this._b(f) - P.nn_pen;
    if (kind === 'comp') return L.freq.has(w) ? this._b(L.freq.get(w)) : this._b(f) - P.comp_pen;
    return 0;
  }
  /** neural-agreement gate: lexicon/morphology candidates far below the model's best log-prob cannot ride on their frequency boost */
  _gate(n, kind, lp, mx, bk, rkW = null, hasStrongLex = false) {
    const P = this.P, L = this.lex.ne;
    let g = 0;
    if (mx != null && P.gate_k && (kind === 'lex' || kind === 'lex_nn' || kind === 'comp' || kind === 'comp2')) {
      g = P.gate_k * Math.max(0, (mx - lp) - P.gate_d);
      if (bk != null && hdkey(n) === bk) g *= P.gate_hm;
    }
    if (kind === 'beam' && mx != null && rkW != null && L.freq.has(n) && !(hasStrongLex && dkey(n) !== rkW) && dkey(n) !== rkW) {
      g += 1.2 * Math.max(0, (mx - lp) - 2.4);
    }
    return g;
  }
  /** s35 multi-word split-only shield (ne only): never fires on single-word inputs or direct full-word lexicon stems */
  _shield(n, kind, f, pr, lp, mx, sent = false) {
    const P = this.P, F = this.lex.ne.freq, inLex = F.has(n);
    if (sent && P.sh_tau != null && mx != null && kind !== 'direct' && pr > 0 && (mx - lp) > P.sh_tau) {
      if ((!inLex && (kind === 'comp' || kind === 'comp2')) || (f < 15 && (mx - lp) > Math.max(P.sh_tau, 2.2) && !(inLex && F.get(n) >= (P.sh_lock != null ? P.sh_lock : 15)))) {
        return pr * (P.sh_att != null ? P.sh_att : 0);
      }
    }
    return pr;
  }
  _hand(n, kind, f, lp, lang, mx, bk, rkW = null, hasStrongLex = false, sent = false) {
    const P = this.P; let pr = this._prior(n, kind, f, lang, lp, rkW, hasStrongLex);
    pr = this._shield(n, kind, f, pr, lp, mx, sent);
    return lp + pr - this._gate(n, kind, lp, mx, bk, rkW, hasStrongLex);
  }
  /** per-candidate feature rows (order mirrors model/hybrid.py Hybrid.features) */
  _features(w, pool, sent = false) {
    const F = this.lex.ne.freq, order = [...pool.keys()].sort((a, b) => pool.get(b)[2] - pool.get(a)[2]), bestN = order[0];
    const mx = Math.max(pool.get(bestN)[2], -25), bk = hdkey(bestN), rank = new Map(order.map((n, i) => [n, i]));
    const lw = Math.log(Math.max(1, w.length)) / 3, bfl = Math.log1p(F.get(bestN) || 0), bin = F.has(bestN) ? 1 : 0, LEXK = ['lex', 'lex_nn', 'comp', 'comp2'];
    let topf = 0; for (const [n, p] of pool) if (LEXK.includes(p[0])) topf = Math.max(topf, F.has(n) ? F.get(n) : p[1]);
    const rows = [];
    for (const [n, [kind, f, lp0]] of pool) {
      const lp = Math.max(lp0, -25), inlex = F.has(n), fr = inlex ? F.get(n) : (LEXK.includes(kind) ? f : 0), m = this.canon(n, kind), lfr = Math.log1p(fr);
      const ed = editDist(n, bestN) / Math.max(1, Math.max(n.length, bestN.length));
      rows.push({ n, m, hs: this._hand(n, kind, f, lp0, 'ne', mx, bk, null, false, sent), x: [lp / 5, (lp - mx) / 5, inlex ? 1 : 0, lfr / 10,
        ...KINDS.map((k) => (kind === k ? 1 : 0)), kind === 'direct' ? f / 4 : 0, hdkey(n) === bk ? 1 : 0, n === bestN ? 1 : 0, mx / 5, lw, m !== n ? 1 : 0,
        Math.min(rank.get(n), 5) / 5, bin, bfl / 10, (lfr - bfl) / 10, ed, Math.min(pool.size, 20) / 20, LEXK.includes(kind) && fr === topf ? 1 : 0] });
    }
    return rows;
  }
  _mlp(x) {
    const R = this.rr; let s = R.b2;
    for (let j = 0; j < R.W1.length; j++) { let a = R.b1[j]; const c = R.W1[j]; for (let i = 0; i < x.length; i++) a += x[i] * c[i]; s += Math.tanh(a) * R.W2[j]; }
    return s;
  }

  /** s38 (mirrors hybrid.py cap_common): common standard lexicon entry / curated direct entry without a dialectal suffix -> ENS.cap stays OFF */
  _capCommon(w) {
    if (this.direct.has(w)) return true;
    const L = this.lex.ne; let f = 0; for (const x of (L.full.get(rkey(w)) || []).slice(0, this.P.n_full)) f = Math.max(f, L.freq.get(x));
    return f >= ENS.cap_common_f && !/(nya|yako|chham|tami|harule|bata)$/.test(w);
  }
  /** s39 two-tier cap (mirrors hybrid.py DIAL_TIERS): tighter ENS.cap_dial when the Roman token ends in a regional dialectal inflection */
  _capVal(w) {
    if (ENS.cap_dial === null || w.length < 6) return ENS.cap;
    const T = [['nya', 'yako', 'chham', 'tami'], ['nya', 'yako', 'chham', 'tami', 'chhau', 'mui', 'bathe', 'bata', 'kheri', 'ikana', 'harule'], ['nya', 'yako', 'chham', 'tami', 'chhau', 'mui', 'bathe', 'bata', 'kheri', 'ikana', 'harule', 'ya', 'au', 'ou']][ENS.dial_tier];
    return T.some((x) => w.endsWith(x)) ? ENS.cap_dial : ENS.cap;
  }
  /** ranked candidates [[devanagari, score, kind]] best first for ONE roman word */
  _rankTier0(w, lang = 'ne') {
    this.stats.tier0++;
    const pool = new Map();
    const addPool = (n, kind, f, vw, vp) => {
      const cur = pool.get(n);
      if (!cur) pool.set(n, [kind, f, vw, vp]);
      else if (vp < cur[3] || (kind === 'direct' && cur[0] !== 'direct')) pool.set(n, [kind, f, vw, vp]);
    };
    if (lang === 'ne') {
      const views = [[w, 0]];
      const a = altRoman(w);
      if (a !== w) views.push([a, TIER0_ALT_PEN]);
      else if (w.includes('v')) { const av = w.replaceAll('v', 'bh'); if (av !== w) views.push([av, TIER0_ALT_PEN]); }
      for (const [vw, vp] of views) {
        (this.direct.get(vw) || []).forEach((n, pos) => addPool(n, 'direct', pos, vw, vp));
        for (const [n, [kind, f]] of this.lexCands(vw)) addPool(n, kind, f, vw, vp);
      }
      if (!pool.size) {
        for (const [vw, vp] of views) {
          for (const [n, [kind, f]] of this.comp2Cands(vw)) addPool(n, kind, f, vw, vp);
        }
      }
    } else if (lang === 'hi') {
      const L = this.lex.hi;
      if (L) {
        L.ensureIndexed();
        const k = rkey(w);
        for (const n of (L.full.get(k) || []).slice(0, this.P.n_full)) addPool(n, 'lex', L.freq.get(n), w, 0);
        for (const n of (L.nn.get(k) || []).slice(0, this.P.n_nn)) addPool(n, 'lex_nn', L.freq.get(n), w, 0);
      }
    }
    const rkW = rkey(w), best = new Map();
    let minDist = Infinity;
    for (const [n, [kind, f, vw, vp]] of pool) {
      const pr = this._prior(n, kind, f, lang, 0, rkW, false);
      const dist = kind === 'direct' ? 0 : phoneticDist(vw, n);
      if (dist < minDist) minDist = dist;
      const sc = pr - TIER0_ALPHA * dist - vp;
      const m = lang === 'ne' ? this.canon(n, kind, vw, 0) : n;
      if (!best.has(m) || sc > best.get(m)[0]) best.set(m, [sc, kind]);
    }
    if (!best.size || minDist > TIER0_FB_THR) {
      const fb = phoneticFallback(w);
      if (fb && !best.has(fb)) {
        const fbSc = best.size ? Math.max(...[...best.values()].map((x) => x[0])) + 0.1 : 0;
        best.set(fb, [fbSc, 'rule']);
      }
    }
    const lst = [...best].map(([n, [sc, kind]]) => [n, sc, kind]);
    lst.sort((a, b) => b[1] - a[1]);
    return lst.slice(0, 12);
  }
  async rankWord(roman, { lang = 'ne', topn = 5, alwaysBeam = false, sent = false } = {}) {
    const w = normRoman(roman.toLowerCase()), ck = `${lang}|${alwaysBeam ? 1 : 0}|${sent ? 1 : 0}|${w}`;
    let res = this.cache.get(ck);
    if (!res) {
      if (!this.members.length) {
        res = this._rankTier0(w, lang);
        this.cache.set(ck, res); if (this.cache.size > 4000) this.cache.delete(this.cache.keys().next().value);
        return res.slice(0, topn);
      }
      const P = this.P, e = await this._encode(w, lang), pool = new Map();
      const isCom = lang === 'ne' && this._capCommon(w), capOn = ENS.cap !== null && sent && lang === 'ne' && !isCom; e.cap = capOn; e.capv = capOn ? this._capVal(w) : null; e.swc = !sent && isCom;   // s38/s41 multi-word cap gate + single-word common protection
      if (lang === 'ne') {
        for (const [n, [kind, f]] of this.lexCands(w)) pool.set(n, [kind, f, null]);
        (this.direct.get(w) || []).forEach((n, pos) => { if (pool.has(n)) { pool.get(n)[0] = 'direct'; pool.get(n)[1] = pos; } else pool.set(n, ['direct', pos, null]); });
        const names = [...pool.keys()];
        if (names.length) (await this._score(e, names)).forEach((s, i) => { pool.get(names[i])[2] = s; });
      }
      // s14: informal-typing view (v->bh, ye->ya, te->tya, -Co->-Cyo): candidates from both views, lp = max(lp(w), lp(alt) - alt_pen)
      let alt = null, ea = null;
      if (lang === 'ne') { const a = altRoman(w); if (a !== w) { alt = a; ea = await this._encode(a, lang); ea.cap = capOn; ea.capv = e.capv; ea.swc = e.swc; } }
      if (alt) {
        for (const [n, [kind, f]] of this.lexCands(alt)) if (!pool.has(n)) pool.set(n, [kind, f, null]);
        const nul = [...pool.keys()].filter((n) => pool.get(n)[2] === null);
        if (nul.length) (await this._score(e, nul)).forEach((s, i) => { pool.get(nul[i])[2] = s; });
        const all = [...pool.keys()];
        (await this._score(ea, all)).forEach((s, i) => { const v = pool.get(all[i]); v[2] = Math.max(v[2], s - P.alt_pen); });
      }
      let mx = -1e9; for (const v of pool.values()) mx = Math.max(mx, v[2]);
      if (alwaysBeam || lang !== 'ne' || !pool.size || (!sent && pool.size < 3) || mx < ((sent && P.sh_beam != null) ? Math.max(P.beam_thr, P.sh_beam) : P.beam_thr)) {
        this.stats.beam++;
        if (lang === 'ne') {
          const c2 = [...this.comp2Cands(w)].filter(([n]) => !pool.has(n)); for (const [n, v] of c2) pool.set(n, [v[0], v[1], null]);
          if (c2.length) (await this._score(e, c2.map((x) => x[0]))).forEach((sc, i) => { pool.get(c2[i][0])[2] = sc; });
        }
        const addW = [];
        for (const [n, lp] of await this._beam(e, P.K)) { if (pool.has(n)) pool.get(n)[2] = alt ? Math.max(pool.get(n)[2], lp) : lp; else if (fsmOk(n, lang)) { pool.set(n, ['beam', 0, lp]); addW.push(n); } }
        if (alt) {
          const addA = [];
          for (const [n, lp] of await this._beam(ea, P.K)) { if (pool.has(n)) pool.get(n)[2] = Math.max(pool.get(n)[2], lp - P.alt_pen); else if (fsmOk(n, lang)) { pool.set(n, ['beam', 0, lp - P.alt_pen]); addA.push(n); } }
          if (addA.length) (await this._score(e, addA)).forEach((s, i) => { const v = pool.get(addA[i]); v[2] = Math.max(v[2], s); });
          if (addW.length) (await this._score(ea, addW)).forEach((s, i) => { const v = pool.get(addW[i]); v[2] = Math.max(v[2], s - P.alt_pen); });
        }
      }
      const best = new Map();
      if (this.rr && lang === 'ne' && pool.size) {
        for (const { n, m, x, hs } of this._features(w, pool, sent)) { const sc = hs + this._mlp(x); if (!best.has(m) || sc > best.get(m)[0]) best.set(m, [sc, pool.get(n)[0]]); }
      } else {
        let gmx = -1e9, gbn = null, hasStrongLex = false, hasShortNasal = false, isChhu = false;
        for (const [n, v] of pool) {
          if (v[2] > gmx) { gmx = v[2]; gbn = n; }
          if (lang === 'ne' && v[0] === 'lex' && v[1] >= 500 && v[2] >= -1.8) hasStrongLex = true;
          if (lang === 'ne' && v[0] === 'lex' && v[1] >= 50 && !n.includes('ाँ') && (n.includes('ं') || n.includes('ण्ड') || n.includes('न्द'))) hasShortNasal = true;
          if (lang === 'ne' && (n.endsWith('छु') || n.endsWith('उन्छु'))) isChhu = true;
        }
        hasShortNasal = hasShortNasal && !w.includes('aa') && /an[sjd]/.test(w);
        isChhu = isChhu && (w.endsWith('chhu') || w.endsWith('xu'));
        const gbk = gbn == null ? null : hdkey(gbn), rkW = lang === 'ne' ? rkey(w) : null; gmx = Math.max(gmx, -25);
        for (const [n, [kind, f, lp]] of pool) {
          const m = lang === 'ne' ? this.canon(n, kind, w, lp) : n;
          const fEff = (lang === 'ne' && w === 'pani' && n === 'पानी' && kind === 'direct' && f === 0) ? 1 : f;
          let sc = lp + (lang === 'ne' ? this._shield(n, kind, fEff, this._prior(n, kind, fEff, lang, lp, rkW, hasStrongLex), lp, gmx, sent) : this._prior(n, kind, fEff, lang, lp, rkW, hasStrongLex)) - (lang === 'ne' ? this._gate(n, kind, lp, gmx, gbk, rkW, hasStrongLex) : 0);
          if (lang === 'ne') {
            if (hasShortNasal && n.includes('ाँ')) sc -= 1.2;
            if (isChhu) { if (m.endsWith('छु')) sc += 3.0; else if (m.endsWith('ला')) sc -= 8.0; }
            if (kind !== 'direct' && gbn != null && n !== gbn && w.includes('b') && !w.includes('v') && !w.includes('w') && gbn.slice(1).includes('ब') && !gbn.slice(1).includes('व') && n.slice(1).includes('व') && !n.slice(1).includes('ब') && gmx > -0.65 && (gmx - lp) > 1.2 && f < 100) sc -= 2.0 * (gmx - lp);
          }
          if (!best.has(m) || sc > best.get(m)[0]) best.set(m, [sc, kind]);
          if (m !== n && (!best.has(n) || sc - 0.15 > best.get(n)[0])) best.set(n, [sc - 0.15, kind]);
        }
        if (lang === 'ne' && !sent && best.size) {
          let tw = null, ts = -1e9;
          for (const [k, v] of best) if (v[0] > ts) { ts = v[0]; tw = k; }
          if (tw && tw.includes('\u0901')) {
            const altNas = tw.replace(/\u0901/g, '\u0902');
            if (!best.has(altNas)) best.set(altNas, [ts - 0.85, 'alt']);
          }
        }
      }
      const lst = [...best].map(([n, [sc, kind]]) => [n, sc, kind]); lst.sort((a, b) => b[1] - a[1]); res = lst.slice(0, 12);
      this.cache.set(ck, res); if (this.cache.size > 4000) this.cache.delete(this.cache.keys().next().value);
    }
    return res.slice(0, topn);
  }
  _pick(res) { return res.length ? res[0][0] : null; }
  /** IME chips. Deep search appends alternatives only when a larger list is requested. */
  async candidates(word, { lang = 'ne', n = 5, expand = false, diacritics = false } = {}) {
    if (diacritics) word = foldMarked(word);
    const words = (await this.rankWord(word, { lang, topn: n })).map((x) => x[0]);
    if (!expand || n <= 5 || words.length >= n || lang !== 'ne' || !this.members.length) return words;
    // Decode independently of the teacher-forcing cache. Its int8 scores depend
    // on batch composition, so speculative candidates must never warm it.
    const roman = normRoman(word.toLowerCase());
    // Cache only the extra beam. Reapply the current ranked prefix on every call.
    if (!this.expandedBeams) this.expandedBeams = new Map();
    let extra = this.expandedBeams.get(roman);
    if (!extra) {
      const scores = new Map(), member = this.members[0];
      for (const view of new Set([roman, altRoman(roman)])) {
        const penalty = view === roman ? 0 : this.P.alt_pen;
        for (const [native, score] of await member.beam(await member.encode(view, lang), 16)) {
          if (fsmOk(native, lang)) scores.set(native, Math.max(scores.get(native) ?? -Infinity, score - penalty));
        }
      }
      extra = [...scores].sort((a, b) => b[1] - a[1]).map(([native]) => native);
      this.expandedBeams.set(roman, extra);
      if (this.expandedBeams.size > 256) this.expandedBeams.delete(this.expandedBeams.keys().next().value);
    }
    return [...new Set([...words, ...extra])].slice(0, n);
  }
  async suggest(prefix, lang = 'ne', k = 3) { return this.candidates(prefix, { lang, n: k }); }

  isWord(t) {
    if (!/^[A-Za-z][A-Za-z0-9_']*$/.test(t)) return false;
    if (/\d/.test(t) || this.keep.has(t.toLowerCase().replace(/'+$/, '')) || (t.length >= 2 && t === t.toUpperCase())) return false;
    return true;
  }

  // Greedy decoding is independent of surrounding words. Cache empty beams as null
  // so the fallback preserves the current input's original casing.
  async _fastWord(token, lang, fallback = token) {
    const word = token.toLowerCase(), key = lang + '|' + word;
    let result = this.fastCache.get(key);
    if (result === undefined) {
      result = this._pick(await this._beam(await this._encode(word, lang), 1));
      this.fastCache.set(key, result);
      if (this.fastCache.size > 4000) this.fastCache.delete(this.fastCache.keys().next().value);
    }
    return result ?? fallback;
  }

  // ------------------------------------------------------------ layer 3: sentence
  /** per-token analysis for UIs: [{src,out,word,alts,low}] (vibhakti already joined in byakaran mode) */
  async analyze(text, { lang = 'ne', mode = 'byakaran', diacritics = false, devanagariDigits = false } = {}) {
    const raw = text.match(diacritics ? MARKED_RE : TOKEN_RE) || [];
    const toks = diacritics ? raw.map(foldMarked) : raw, segs = [], ranked = new Map();
    const sent = mode !== 'fast' && toks.filter((t) => this.isWord(t)).length >= 2;
    for (let i = 0; i < toks.length; i++) {
      const t = toks[i];
      if (this.isWord(t)) {
        let alts, out;
        if (mode === 'fast') { out = await this._fastWord(t, lang, raw[i]); alts = [out]; }
        else { const r = await this.rankWord(t, { lang, topn: 5, sent }); ranked.set(segs.length, r); out = this._pick(r) || raw[i]; alts = r.map((x) => x[0]); if (!alts.includes(out)) alts.unshift(out); alts = [out, ...alts.filter((a) => a !== out)]; }
        this.stats.words++;
        segs.push({ src: raw[i], out, word: true, alts, low: mode !== 'fast' && !this.lex[lang].freq.has(out) });
      } else if (raw[i] !== t) segs.push({ src: raw[i], out: raw[i], word: false });
      else if (devanagariDigits && /^\d+(?:[.,]\d+)*$/.test(t) && lang === 'ne') segs.push({ src: t, out: t.replace(/\d/g, (d) => DEV_DIGITS[+d]), word: false });
      else if (t === '.') {
        const nxt = i + 1 < toks.length ? toks[i + 1] : ''; let prev = ''; for (let j = segs.length - 1; j >= 0; j--) { if (segs[j].out.includes('\n')) break; if (!/^\s+$/.test(segs[j].out)) { prev = segs[j].out; break; } }
        segs.push({ src: t, out: (nxt === '' || /^\s+$/.test(nxt)) && prev && DEVA.test(prev.slice(-1)) ? '।' : t, word: false });
      } else segs.push({ src: t, out: t, word: false });
    }
    if (mode !== 'byakaran' || lang !== 'ne') return segs;
    if ((this.cx || this.sw_cx) && ranked.size) { this._lmAdjust(segs, ranked); await this._ctx(segs, ranked); }
    this._agree(segs);
    return this._join(segs, false).res;
  }
  /** Padayog / Padabiyog joining; track=true also returns where[i] (segment -> joined piece) and head[k] (first segment of piece k) */
  _join(segs, track) {
    const res = [], where = new Map(), head = new Map();
    for (let i = 0; i < segs.length; i++) {
      const g = segs[i], n = res.length;
      if (this.P.join_hon && g.word && HON.has(g.out) && n >= 2 && res[n - 1].out === ' ' && !this.JOIN.has(res[n - 2].out) && (res[n - 2].out.endsWith('नु') || (PAR.has(g.out) && /(्न|ान|उन)$/.test(res[n - 2].out)))) {
        res.pop(); const p = res[res.length - 1]; if (!p.out.endsWith('नु')) p.out += 'ु'; p.out += g.out; p.src += ' ' + g.src; p.alts = [p.out]; where.set(i, res.length - 1);
      } else if (g.word && SAK_RE.test(g.out) && n >= 2 && res[n - 1].out === ' ' && /[िी]$/.test(res[n - 2].out) && res[n - 2].out.length >= 4 && !PARTICLES.has(res[n - 2].out)) {   // s14: थाकि सकेको -> थाकिसकेको
        res.pop(); const p = res[res.length - 1]; p.out = p.out.replace(/ी$/, 'ि') + g.out; p.src += ' ' + g.src; p.alts = [p.out]; where.set(i, res.length - 1);
      } else if (g.word && this.JOIN.has(g.out) && n >= 2 && res[n - 1].out === ' ' && DEVL.test(res[n - 2].out.slice(-1)) && !this.JOIN.has(res[n - 2].out)) {
        let nxt = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nxt = segs[j].out; break; }
        const prev = res[n - 2].out;
        if ((g.out === 'को' && PRONOUN.has(prev) && WHO_NEXT.has(nxt))
            || (g.out === 'सँग' && (prev === 'राम्रो' || prev === 'नराम्रो'))
            || (g.out === 'सँगै' && (SANGAI_NOT.some((x) => prev.endsWith(x)) || PARTICLES.has(prev)))
            || (g.out === 'तिर' && POSS.has(prev))
            || (g.out === 'प्रति' && (PRATI_NOT.has(prev) || prev.endsWith('एको') || prev.endsWith('एका') || prev.endsWith('एकी') || PARTICLES.has(prev)))
            || (g.out === 'भन्दा' && (PARTICLES.has(prev) || BHANDA_NOT.has(prev) || prev.endsWith('एर') || prev.endsWith('नु')))
            || (g.out === 'मा' && (PARTICLES.has(prev) || MA_JOIN_NOT.some((x) => prev.endsWith(x))))
            || (g.out === 'सम्म' && (prev === 'कहिले' || prev.endsWith('दा') || prev.endsWith('जेल')))) { res.push(g); where.set(i, res.length - 1); head.set(res.length - 1, i); }
        else { res.pop(); const p = res[res.length - 1]; const sfx = g.out; p.out += sfx; p.src += ' ' + g.src; p.alts = [p.out, ...(p.alts || []).slice(1).map((a) => a + sfx)]; p.word = p.word || false; where.set(i, res.length - 1); }
      } else { res.push(g); where.set(i, res.length - 1); head.set(res.length - 1, i); }
    }
    return { res, where, head };
  }
  _ctxSeq(res) {
    const V = this.cx.vocab, ids = [], sid = [], pos = new Map(); let s = 0, fresh = true;
    res.forEach((g, k) => {
      const p = g.out;
      if (/^\s+$/.test(p)) { if (p.includes('\n') && !fresh) { s++; fresh = true; } return; }
      let t;
      if (CTX_PUNCT.has(p)) t = V.get(p);
      else if ('0123456789०१२३४५६७८९'.includes(p[0])) t = V.get('<num>');
      else if (/^[A-Za-z]/.test(p[0])) t = V.get('<lat>');
      else if (DEVL.test(p[0])) t = V.has(p) ? V.get(p) : 1;
      else return;
      if (fresh) { ids.push(V.get('<bos>')); sid.push(s); fresh = false; }
      pos.set(k, ids.length); ids.push(t); sid.push(s);
      if (p === '।' || p === '?' || p === '!') { s++; fresh = true; }
    });
    return { ids, sid, pos };
  }
  /** Stage 2: sequential left-to-right contextual rescoring of ambiguous words (mirrors Hybrid._ctx) */
  // ------------------------------------------------------------ s32 Stage 1.5: skeleton-clustered consensus + compact stem-bigram KN Viterbi (mirrors model/hybrid.py _lm_adjust)
  _lmAdjust(segs, ranked) {
    const P = this.P, lm = this.lm; if (!lm) return;
    const mu = P.lm_mu, bs = P.lm_skel, marg = P.lm_margin, lam = P.lm_lam; if (mu <= 0 && bs <= 0) return;
    const chains = []; let cur = [], last = null;
    for (const i of [...ranked.keys()].sort((a, b) => a - b)) {
      if (last !== null) { let brk = false; for (let j = last + 1; j < i; j++) { const t = segs[j].src; if (t.trim() !== '' || t.includes('\n')) { brk = true; break; } } if (brk) { chains.push(cur); cur = []; } }
      last = i; const cands = ranked.get(i);
      if (!cands.length || this.JOIN.has(cands[0][0])) continue;
      const tl = segs[i].src.toLowerCase(), dl = this.direct.get(tl);
      const locked = cands.length < 2 || ['ma', 'k', 'baba', 'paani', 'sir'].includes(tl) || (dl && this.definitive.has(tl) && cands[0][0] === dl[0]);
      const top = cands[0][1], st = locked ? [cands[0]] : cands.filter(([c, s]) => top - s <= marg && !this.JOIN.has(c)).slice(0, 5);
      cur.push({ i, st, free: st.length > 1 });
    }
    chains.push(cur);
    for (const ch of chains) {
      if (!ch.some((x) => x.free)) continue;
      const em = ch.map(({ st, free }) => {
        if (!(free && bs > 0)) return st.map(([, s]) => s);
        const top = st[0][1], pr = st.map(([, s]) => Math.exp(s - top)), z = pr.reduce((a, b) => a + b, 0), sk = st.map(([c]) => lm.sk(c)), mass = new Map();
        sk.forEach((k, j) => mass.set(k, (mass.get(k) || 0) + pr[j]));
        return st.map(([, s], j) => s + bs * Math.log(mass.get(sk[j]) / z));
      });
      const n = ch.length, fw = [], bw = new Array(n);
      for (let t = 0; t < n; t++) {
        const cs = ch[t].st;
        if (t === 0) fw.push(cs.map(([c], j) => em[0][j] + mu * lm.lp(null, c, lam)));
        else { const pc = ch[t - 1].st; fw.push(cs.map(([c], j) => em[t][j] + Math.max(...pc.map(([p], q) => fw[t - 1][q] + mu * lm.lp(p, c, lam))))); }
      }
      bw[n - 1] = ch[n - 1].st.map(() => 0);
      for (let t = n - 2; t >= 0; t--) { const nx = ch[t + 1].st; bw[t] = ch[t].st.map(([c]) => Math.max(...nx.map(([x], q) => mu * lm.lp(c, x, lam) + em[t + 1][q] + bw[t + 1][q]))); }
      ch.forEach(({ i, st, free }, t) => {
        if (!free) return;
        const mm = st.map((_, j) => fw[t][j] + bw[t][j]), mb = Math.max(...mm), top = ranked.get(i)[0][1];
        const nw = st.map(([c], j) => [c, top + mm[j] - mb]).sort((a, b) => b[1] - a[1]), seen = new Set(nw.map((x) => x[0]));
        ranked.set(i, nw.concat(ranked.get(i).filter(([c]) => !seen.has(c))));
        const out = nw[0][0]; segs[i].out = out; segs[i].alts = [out, ...(segs[i].alts || []).filter((a) => a !== out)];
      });
    }
  }
  async _ctx(segs, ranked) {
    // A changed prediction invalidates the joined context only in its sentence.
    // Keep terminal punctuation for _agree's lookahead. Newlines alone don't
    // stop all the lookahead rules, so they stay inside the same slice.
    let start = 0, local = new Map(), disc = null;
    for (let i = 0; i < segs.length; i++) {
      if (ranked.has(i)) local.set(i - start, ranked.get(i));
      const { word, out } = segs[i];
      if (!word && (out === '।' || out === '?' || out === '!')) {
        const slice = segs.slice(start, i + 1);
        if (local.size) disc = await this._ctxSentence(slice, local, disc);
        else { const clone = slice.map((g) => ({ ...g, alts: g.alts ? [...g.alts] : g.alts })); disc = this._agree(clone, { initDisc: disc }).endDisc; }
        start = i + 1;
        local = new Map();
      }
    }
    if (local.size) await this._ctxSentence(segs.slice(start), local, disc);
  }
  _swCtxWindows(res, k) {
    const lw = [], rw = [];
    for (let j = k - 1; j >= 0; j--) {
      const t = res[j].out;
      if (/^\s+$/.test(t)) { if (t.includes('\n')) break; continue; }
      if (t === '।' || t === '?' || t === '!') break;
      if (CTX_PUNCT.has(t)) lw.push(t);
      else if ('0123456789०१२३४५६७८९'.includes(t[0])) lw.push('<num>');
      else if (/^[A-Za-z]/.test(t[0])) lw.push('<lat>');
      else if (DEVL.test(t[0])) lw.push(t);
      if (lw.length >= 6) break;
    }
    lw.reverse();
    for (let j = k + 1; j < res.length; j++) {
      const t = res[j].out;
      if (/^\s+$/.test(t)) { if (t.includes('\n')) break; continue; }
      if (t === '।' || t === '?' || t === '!') { rw.push(t); break; }
      if (CTX_PUNCT.has(t)) rw.push(t);
      else if ('0123456789०१२३४५६७८९'.includes(t[0])) rw.push('<num>');
      else if (/^[A-Za-z]/.test(t[0])) rw.push('<lat>');
      else if (DEVL.test(t[0])) rw.push(t);
      if (rw.length >= 6) break;
    }
    return [lw, rw];
  }
  async _ctxSentence(segs, ranked, initDisc = null) {
    const P = this.P, V = this.cx ? this.cx.vocab : null, swCx = this.sw_cx;
    if (!V && !swCx) return initDisc;
    let cached = null;
    for (const [i, cands] of ranked) {
      const tl = segs[i].src.toLowerCase();
      if (cands.length < 2 || ['ma', 'k', 'baba', 'paani', 'sir'].includes(tl)) continue;
      { const dl = this.direct.get(tl); if (dl && this.definitive.has(tl) && cands[0][0] === dl[0]) continue; }
      const top = cands[0][1];
      let cs;
      if (this.JOIN.has(cands[0][0])) {
        cs = cands.filter(([c, s]) => top - s <= P.ctx_margin).slice(0, 5);
        if (!cs.some(([c]) => !this.JOIN.has(c))) continue;
      } else {
        cs = cands.filter(([c, s]) => top - s <= P.ctx_margin && !this.JOIN.has(c)).slice(0, 5);
      }
      if (cs.length < 2) continue;
      if (!cached) {
        const clone = segs.map((g) => ({ ...g, alts: g.alts ? [...g.alts] : g.alts }));
        const agInfo = this._agree(clone, { returnDisc: true, initDisc });
        const jn = this._join(clone, true);
        const seq = V ? this._ctxSeq(jn.res) : { ids: [], sid: [], pos: new Map() };
        cached = { clone, discMap: agInfo.discMap, endDisc: agInfo.endDisc, res: jn.res, where: jn.where, head: jn.head, ids: seq.ids, sid: seq.sid, pos: seq.pos };
      }
      let { clone, discMap, res, where, head, ids, sid, pos } = cached;
      let own = clone[i].out;
      if (this.JOIN.has(own)) {
        const tmp = clone.map((g) => ({ ...g, alts: g.alts ? [...g.alts] : g.alts }));
        const nonJoin = cs.find(([c]) => !this.JOIN.has(c));
        if (nonJoin) tmp[i].out = nonJoin[0];
        const jn = this._join(tmp, true);
        const seq = V ? this._ctxSeq(jn.res) : { ids: [], sid: [], pos: new Map() };
        res = jn.res; where = jn.where; head = jn.head; ids = seq.ids; sid = seq.sid; pos = seq.pos; own = tmp[i].out;
      }
      const k = where.get(i);
      if (head.get(k) !== i) continue;
      const suffix = res[k].out.startsWith(own) ? res[k].out.slice(own.length) : '';

      let lpCx = null;
      if (V && pos.has(k)) {
        const p = pos.get(k), win = [];
        for (let o = -5; o <= 5; o++) { const q = p + o; win.push(o === 0 ? 2 : (q >= 0 && q < ids.length && sid[q] === sid[p] ? ids[q] : 0)); }
        const cid = cs.map(([c]) => (V.has(c + suffix) ? V.get(c + suffix) : 1)), known = cid.map((x, j) => (x !== 1 ? j : -1)).filter((j) => j >= 0);
        if (known.length) {
          const temp = P.ctx_temp > 0 ? P.ctx_temp : 1.0;
          const minLp = P.ctx_min_lp != null && Number.isFinite(P.ctx_min_lp) ? P.ctx_min_lp : -Infinity;
          const lg = await this.cx.score(win, cid), slg = Array.from(lg, (x) => x / temp);
          const mx = Math.max(...known.map((j) => slg[j])), z = mx + Math.log(known.reduce((a, j) => a + Math.exp(slg[j] - mx), 0));
          const lp = cid.map((x, j) => (x !== 1 ? Math.max(slg[j] - z, minLp) : null)), floor = Math.min(...lp.filter((x) => x !== null)) - P.ctx_unk;
          lpCx = lp.map((x) => (x !== null ? x : floor));
        }
      }

      let lpSw = null;
      if (swCx) {
        const [lw, rw] = this._swCtxWindows(res, k);
        lpSw = await swCx.logProbs(lw, rw, cs.map(([c]) => c + suffix), this.sw_temp ?? 1.15);
      }

      if (!lpCx && !lpSw) continue;
      let lpBlend;
      if (lpCx && lpSw) {
        const wSw = this.sw_w ?? 0.40;
        lpBlend = lpCx.map((x, j) => (1.0 - wSw) * x + wSw * lpSw[j]);
      } else {
        lpBlend = lpSw || lpCx;
      }

      const sc = cs.map(([, s], j) => s + P.ctx_beta * lpBlend[j]);
      let b = 0; for (let j = 1; j < cs.length; j++) if (sc[j] > sc[b]) b = j;
      const g = segs[i];
      if (cs[b][0] !== g.out) {
        if (discMap.get(i) === '1s' && (g.out.endsWith('एँ') || g.out.endsWith('ेँ')) && cs[b][0] === g.out.slice(0, -1)) continue;
        g.out = cs[b][0]; g.alts = [g.out, ...cands.map((x) => x[0]).filter((a) => a !== g.out)]; g.low = !this.lex.ne.freq.has(g.out);
        cached = null;
      }
    }
    if (cached) return cached.endDisc;
    const clone = segs.map((g) => ({ ...g, alts: g.alts ? [...g.alts] : g.alts }));
    return this._agree(clone, { initDisc }).endDisc;
  }
  _nextSrc(segs, i) { for (let j = i + 1; j < segs.length; j++) { if (/^\s+$/.test(segs[j].out)) continue; return segs[j].word ? segs[j].src.toLowerCase() : ''; } return ''; }
  _nextMa(segs, i) { for (let j = i + 1; j < segs.length; j++) { if (/^\s+$/.test(segs[j].out)) continue; return segs[j].word && segs[j].src.toLowerCase() === 'ma'; } return false; }
  _prevIdx(segs, i) { for (let j = i - 1; j >= 0; j--) { const o = segs[j].out; if (o.includes('\n')) return -1; if (!/^\s+$/.test(o)) return j; } return -1; }
  _nextIdx(segs, i) { for (let j = i + 1; j < segs.length; j++) { const o = segs[j].out; if (o.includes('\n')) return -1; if (!/^\s+$/.test(o)) return j; } return -1; }
  _prev(segs, i) { const j = this._prevIdx(segs, i); return j >= 0 ? segs[j].out : ''; }
  _isEPastVerb(t, prev, nx) {
    const F = this.lex.ne.freq;
    if (t.length < 3 || !t.endsWith('े') || t === 'ले' || t === 'बारे' || t === 'बजे' || t.endsWith('ये')) return false;
    if (t.endsWith('ने')) {
      if (t === 'जाने' || t[t.length - 3] === '्') return false;
      if (t === 'भने') return ['', '।', '?', '!', ',', ';', 'र'].includes(nx) && !VERBISH.some((v) => prev.endsWith(v));
      if ((F.get(t) || 0) >= 50 && (F.get(t.slice(0, -1) + '्यो') || 0) < 1) return false;
    }
    return (F.get(t + 'ँ') || 0) >= 1 || ((F.get(t + 'र') || 0) >= 1 && (F.get(t + 'को') || 0) >= 1);
  }
  /** subject-verb agreement (हामी ..छौं / तिमी ..छौ / म ..एँ) and कि vs की */
  _agree(segs, { returnDisc = false, initDisc = null } = {}) {
    const F = this.lex.ne.freq; let subj = null, disc = initDisc, teach = false, cond = false, lastSubj = -9;
    const qstack = []; let straightQ = false;
    const discMap = returnDisc ? new Map() : null;
    segs.forEach((g, i) => {
      let t = g.out;
      if (!g.word) {
        if (t.includes('\n')) { subj = null; disc = null; teach = false; cond = false; lastSubj = -9; qstack.length = 0; straightQ = false; }
        else if (t === '"') {
          if (!straightQ) { qstack.push([subj, lastSubj, teach, cond]); subj = null; teach = false; cond = false; lastSubj = -9; straightQ = true; }
          else { if (qstack.length) [subj, lastSubj, teach, cond] = qstack.pop(); straightQ = false; }
        } else if (t === '“' || t === '‘') { qstack.push([subj, lastSubj, teach, cond]); subj = null; teach = false; cond = false; lastSubj = -9; }
        else if (t === '”' || t === '’') { if (qstack.length) [subj, lastSubj, teach, cond] = qstack.pop(); }
        else if (['।', '?', '!', ',', ';'].includes(t)) { subj = null; teach = false; cond = false; }
        return;
      }
      if (g.src.toLowerCase() === 'ma' && (t === 'म' || t === 'मा')) {
        const prev = this._prev(segs, i);
        let nx = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nx = segs[j].out; break; }
        g.out = (!(prev.endsWith('एको') && ['धन्यवाद', 'आभारी'].includes(nx)) && (MA_NEXT.has(nx) || nx === 'र' || prev === '' || MA_PUNCT.has(prev) || PARTICLES.has(prev) || this.JOIN.has(prev) || VERBISH.some((v) => prev.endsWith(v)))) ? 'म' : 'मा';   // s14: nx==र (म र ...), 'एकोमा धन्यवाद'
        if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
      }
      if (/^paraa?$/.test(normRoman(g.src.toLowerCase())) && ['पर', 'परा', 'पार', 'पारा'].includes(t)) {   // s14: "heroic para ma" (manner, पारा) vs "alik para" (far, पर)
        let ns = null; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { ns = segs[j]; break; }
        if (ns && ns.word && ns.src.toLowerCase() === 'ma') { g.out = 'पारा'; if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }
      }
      if (g.src.toLowerCase() === 'khana' && (t === 'खाना' || t === 'खान') && KHAN_NEXT.has(this._nextSrc(segs, i))) { g.out = 'खान'; g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }   // s14: चिया खान गयौं / खान मन लाग्छ
      if (g.src.toLowerCase() === 'baba' && t === 'बाबा' && this._prev(segs, i) === 'र') {
        g.out = 'बुबा'; g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
      }
      if (g.src.toLowerCase() === 'pani' && (t === 'पनि' || t === 'पानी')) {
        const prev = this._prev(segs, i);
        let nxt = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nxt = segs[j].out; break; }
        if ((['यहाँ', 'त्यहाँ', 'कहाँ', 'धारामा', 'तातो', 'चिसो', 'सफा', 'फोहोर'].includes(prev) && ['छ', 'छैन', 'थियो', 'थिएन', 'पर्यो', 'पर्‍यो', 'पर्छ'].includes(nxt)) || (['आज', 'भोलि', 'हिजो', 'अहिले', 'त', 'धेरै', 'बिहानै'].includes(prev) && ['परेन', 'पर्दैन', 'परिरहेको', 'पर्दै'].includes(nxt))) {
          g.out = 'पानी'; if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
        }
      }
      if (t.startsWith('शिक्षक') || t.startsWith('गुरु') || t.startsWith('मास्टर')) teach = true;
      if (teach && t.startsWith('पठाउ')) { g.out = 'पढाउ' + t.slice(4); if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }
      if (COND_MARKERS.has(t)) cond = true;
      const ni = this._nextIdx(segs, i), nx = ni >= 0 ? segs[ni].out : '';
      if (returnDisc) discMap.set(i, subj !== null ? subj : disc);
      if (t === 'र' && subj === '1s' && lastSubj === i - 2) { subj = '1p'; disc = '1p'; return; }   // s14: "ma ra mera sathi ..." = we
      if (SUBJ1P.has(t)) { if (!NOT_SUBJ_NEXT.has(nx)) { subj = '1p'; disc = '1p'; lastSubj = i; } return; }
      if (SUBJ1S.has(t)) {
        if (!NOT_SUBJ_NEXT.has(nx)) {
          const pi = this._prevIdx(segs, i), prevTok = pi >= 0 ? segs[pi].out : '';
          if (prevTok === 'र') {
            const p2i = this._prevIdx(segs, pi), prev2 = p2i >= 0 ? segs[p2i].out : '';
            if (prev2 && !CLAUSE_BREAK_PUNCT.has(prev2) && !PARTICLES.has(prev2) && !VERBISH.some((v) => prev2.endsWith(v))) {
              subj = '1p'; disc = '1p'; lastSubj = i; return;
            }
          }
          subj = '1s'; disc = '1s'; lastSubj = i;
        }
        return;
      }
      if (SUBJ2.has(t)) { if (!NOT_SUBJ_NEXT.has(nx)) { subj = '2'; disc = '2'; lastSubj = i; } return; }
      if (t === 'हाम्रो' && subj === null) {
        const n2i = ni >= 0 ? this._nextIdx(segs, ni) : -1, nx2 = n2i >= 0 ? segs[n2i].out : '';
        if (nx && !NOT_SUBJ_NEXT.has(nx) && !NOT_SUBJ_NEXT.has(nx2)) { subj = '1p'; disc = '1p'; lastSubj = i; }
        return;
      }
      if (RESET.has(t)) {
        if (!NOT_SUBJ_NEXT.has(nx)) {
          if (DEM_RESET.has(t)) { if (subj === null) { subj = '3'; lastSubj = i; } }
          else { subj = '3'; disc = '3'; lastSubj = i; }
        }
        return;
      }
      if ((t.endsWith('हरू') || t.endsWith('हरु')) && t.length >= 5 && !HARU_12.has(t)) {
        if (!NOT_SUBJ_NEXT.has(nx)) { subj = '3'; disc = '3'; lastSubj = i; }
        return;
      }
      if (subj === null && t.length >= 4 && t.endsWith('ले') && !PARTICLES.has(t)
          && !['काले', 'कोले', 'नाले', 'ैले', 'िले', 'उले'].some((s) => t.endsWith(s))
          && (F.get(t + 'र') || 0) === 0 && (F.get(t + 'को') || 0) === 0) { subj = '3'; lastSubj = i; }
      const eff = subj !== null ? subj : disc;
      const prev = this._prev(segs, i);
      if (eff === '1p' && (t.endsWith('छौ') || t.endsWith('यौ') || t.endsWith('ेनौ'))) g.out = t + 'ँ';
      else if (subj === '2' && (t.endsWith('छौं') || t.endsWith('यौं') || t.endsWith('ेनौं') || t.endsWith('छौँ') || t.endsWith('यौँ') || t.endsWith('ेनौँ'))) g.out = t.slice(0, -1);
      else if (subj === '3' && t.length >= 3 && (t.endsWith('एँ') || t.endsWith('ेँ')) && t !== 'येँ' && (F.get(t.slice(0, -1)) || 0) >= 1 && !(/[nm]$/.test(g.src.toLowerCase()))) g.out = t.slice(0, -1);
      else if (eff === '1s' && t.endsWith('ए') && (F.get(t) || 0) >= 3 && (F.get(t + 'ँ') || 0) >= 1) {
        if (!CONC_PARTICLES.has(nx) && !(t === 'भए' && (cond || !CLAUSE_END_PUNCT.has(nx)))) g.out = t + 'ँ';
      } else if ((eff === '1s' || this._nextMa(segs, i)) && this._isEPastVerb(t, prev, nx)) g.out = t + 'ँ';
      else if (eff === '1s' && t.length >= 3 && t.endsWith('थे')) g.out = t + 'ँ';   // s14: बस्थे -> बस्थेँ
      else if (eff === '1s' && t.endsWith('ये') && (F.get(t.slice(0, -2) + 'एँ') || 0) >= 20) g.out = t.slice(0, -2) + 'एँ';
      const curT = g.out;
      if (!qstack.length) {
        if (curT.endsWith('छु') || curT.endsWith('रहेछु') || (subj !== '3' && curT.length >= 3 && (curT.endsWith('एँ') || curT.endsWith('ेँ')))) disc = '1s';
        else if (['छौं', 'छौँ', 'यौं', 'यौँ', 'ेनौं', 'ेनौँ'].some((s) => curT.endsWith(s))) disc = '1p';
      }
      if (t === 'की' || t === 'कि') {
        g.out = (KI_VERB.some((v) => prev.endsWith(v)) || (['', '।', '?', '!', ',', ';'].includes(prev) && KI_SUBJ.has(nx))) ? 'कि' : 'की';
      }
      if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)];
    });
    return { discMap, endDisc: disc };
  }
  async transliterate(text, { devanagariDigits = false, ...opts } = {}) { return (await this.analyze(text, { ...opts, devanagariDigits })).map((s) => s.out).join(''); }
}

/* ---------- UniTLM-v2: context-conditioned transducer (arch: unitlm_v2) ----------
   Input is 'left words # target # right words' (or the bare word for IME queries).
   Same interface the app expects from Transliterator: candidates() and analyze(). */
export class UniTLM {
  constructor(ort, enc, dec, vocab, cfg) {
    this.ort = ort; this.enc = enc; this.dec = dec;
    this.src = vocab.src; this.tgt = vocab.tgt;
    this.s2i = new Map(this.src.map((c, i) => [c, i]));
    this.maxSrc = cfg.max_src || 64; this.maxTgt = 34;
    this.cache = new Map();
  }
  static async create({ ort, base = './model', loader, sessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all' }, quant = 'int8', cache = true }) {
    const L = loader || makeDefaultLoader(base, { cache });
    const [encB, decB, vocab, cfg] = await Promise.all([L(`encoder.${quant}.onnx`), L(`decoder.${quant}.onnx`), L('vocab.json'), L('config.json')]);
    const J = (x) => (typeof x === 'string' ? JSON.parse(x) : JSON.parse(new TextDecoder().decode(x)));
    return new UniTLM(ort, await ort.InferenceSession.create(encB, sessionOptions), await ort.InferenceSession.create(decB, sessionOptions), J(vocab), J(cfg));
  }
  encSrc(lang, text) {
    const ids = [this.s2i.get(`<${lang}>`) ?? 1], cf = [0];
    let atStart = true;
    for (const ch of text) {
      if (ch === ' ' || ch === '#') { if (this.s2i.has(ch)) { ids.push(this.s2i.get(ch)); cf.push(0); } atStart = true; continue; }
      const cl = ch.toLowerCase();
      if (this.s2i.has(cl)) { ids.push(this.s2i.get(cl)); cf.push(!atStart && ch !== cl ? 1 : 0); atStart = false; }
      if (ids.length >= this.maxSrc) break;
    }
    return [ids.slice(0, this.maxSrc), cf.slice(0, this.maxSrc)];
  }
  formatWindow(word, left = [], right = []) {
    if (!left.length && !right.length) return word;
    const l = left.slice(-2).map((w) => w.slice(-9).toLowerCase()).join(' ');
    const r = right.slice(0, 2).map((w) => w.slice(0, 9).toLowerCase()).join(' ');
    return `${l}#${word}#${r}`;
  }
  decTgt(ids) {
    let out = '';
    for (const i of ids) { if (i === 0 || i === 2) break; if (i !== 1) out += this.tgt[i] || ''; }
    return out;
  }
  /** windows: string[]; returns per window [[word, logp], ...] best-first (K beams). */
  async decode(windows, lang = 'ne', K = 1) {
    const B = windows.length; if (!B) return [];
    const E = windows.map((w) => this.encSrc(lang, w));
    const L = Math.max(...E.map((e) => e[0].length));
    const src = new BigInt64Array(B * L), cf = new BigInt64Array(B * L);
    E.forEach((e, i) => { src.set(BigInt64Array.from(e[0], BigInt), i * L); cf.set(BigInt64Array.from(e[1], BigInt), i * L); });
    const Tn = this.ort.Tensor;
    const mem1 = (await this.enc.run({ src: new Tn('int64', src, [B, L]), case_flags: new Tn('int64', cf, [B, L]) })).mem.data;
    const D = mem1.length / (B * L), memK = new Float32Array(B * K * L * D), srcK = new BigInt64Array(B * K * L);
    for (let b = 0; b < B; b++) for (let k = 0; k < K; k++) {
      memK.set(mem1.subarray(b * L * D, (b + 1) * L * D), (b * K + k) * L * D);
      srcK.set(src.subarray(b * L, (b + 1) * L), (b * K + k) * L);
    }
    const memT = new Tn('float32', memK, [B * K, L, D]), srcT = new Tn('int64', srcK, [B * K, L]);
    let ys = Array.from({ length: B * K }, () => [1]);
    let sc = new Float32Array(B * K).fill(-1e9); for (let b = 0; b < B; b++) sc[b * K] = 0;
    let fin = new Array(B * K).fill(false);
    const V = this.tgt.length;
    for (let step = 0; step < this.maxTgt; step++) {
      const Ln = ys[0].length, tg = new BigInt64Array(B * K * Ln);
      for (let r = 0; r < B * K; r++) for (let j = 0; j < Ln; j++) tg[r * Ln + j] = BigInt(ys[r][j]);
      const lp = (await this.dec.run({ mem: memT, src: srcT, tgt: new Tn('int64', tg, [B * K, Ln]) })).logp.data;
      const out = [];
      for (let b = 0; b < B; b++) {
        const cand = [];
        for (let k = 0; k < K; k++) {
          const r = b * K + k;
          for (let v = 0; v < V; v++) {
            const s = fin[r] ? (v === 0 ? sc[r] : -1e9) : (v <= 1 ? -1e9 : sc[r] + lp[r * Ln * V + (Ln - 1) * V + v]);
            cand.push([s, k, v]);
          }
        }
        cand.sort((a, z) => z[0] - a[0] || (a[1] * V + a[2]) - (z[1] * V + z[2]));
        for (let j = 0; j < K; j++) out.push([b, cand[j][1], cand[j][2], cand[j][0]]);
      }
      const nys = new Array(B * K);
      for (let b = 0; b < B; b++) for (let j = 0; j < K; j++) {
        const [, k, v, s] = out[b * K + j];
        nys[b * K + j] = ys[b * K + k].concat([v]);
        fin[b * K + j] = fin[b * K + k] || v === 2;
        sc[b * K + j] = s;
      }
      ys = nys;
      if (fin.every(Boolean)) break;
    }
    const res = [];
    for (let b = 0; b < B; b++) {
      const out = [], seen = new Set();
      for (let k = 0; k < K; k++) { const r = b * K + k, w = this.decTgt(ys[r]); if (w && !seen.has(w) && sc[r] > -1e8) { seen.add(w); out.push([w, sc[r]]); } }
      res.push(out);
    }
    return res;
  }
  async candidates(tok, { lang = 'ne', n = 5 } = {}) {
    const key = `${lang}|${n}|${tok}`;
    if (this.cache.has(key)) return this.cache.get(key);
    const [best] = await this.decode([tok], lang, Math.max(1, n));
    const out = (best || []).map((x) => x[0]);
    this.cache.set(key, out); if (this.cache.size > 4000) this.cache.delete(this.cache.keys().next().value);
    return out;
  }
  async analyze(text, { lang = 'ne', mode = 'byakaran', devanagariDigits = false } = {}) {
    const toks = text.match(TOKEN_RE) || [];
    const isW = toks.map((t) => /^[A-Za-z][A-Za-z0-9_']*$/.test(t) && !/\d/.test(t));
    const idx = []; isW.forEach((v, i) => { if (v) idx.push(i); });
    const words = idx.map((i) => toks[i]);
    const windows = idx.map((i, j) => this.formatWindow(toks[i], words.slice(Math.max(0, j - 2), j), words.slice(j + 1, j + 3)));
    // one window per ONNX call: int8 logits depend on batch composition, so this keeps JS bit-equal with Python
    const dec = [];
    for (const w of windows) dec.push((await this.decode([w], lang, 3))[0] || []);
    const out = toks.slice(), alts = new Map();
    idx.forEach((i, j) => { const d = dec[j] || []; if (d.length) { out[i] = d[0][0]; alts.set(i, d.slice(1).map((x) => x[0])); } });
    if (devanagariDigits && lang === 'ne') {
      for (let i = 0; i < toks.length; i++) if (!isW[i] && /^\d+([.,]\d+)*$/.test(toks[i])) out[i] = toks[i].replace(/\d/g, (d) => DEV_DIGITS[+d]);
    }
    return toks.map((t, i) => isW[i] ? { word: t, src: t, out: out[i], alts: alts.get(i) || [] } : { word: t, src: t, out: out[i], alts: [] });
  }
}
