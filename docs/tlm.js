// transliterationlm v2, 3-layer hybrid Nepali keyboard engine (browser / Node). Mirrors model/hybrid.py 1:1.
//  L1: verified Nepali lexicon (frequency) + phonetic skeleton keys + vibhakti/plural morphology  -> candidates
//  L2: tiny ONNX seq2seq: teacher-forced rescoring of every lexicon candidate; beam search only when unsure / OOV
//  L3: sentence post-processing: Padayog/Padabiyog joining, hraswa/dirgha snapping, English keep tokens
// Usage: const T = await Transliterator.create({ort, base:'./model'});  await T.transliterate('ma ghar jaanchhu')
const MA_NEXT = new Set(['लाई', 'ले', 'को', 'का', 'बाट', 'भन्दा', 'सँग', 'सित', 'देखि', 'सम्म', 'प्रति']);   // s12: मा never takes another postposition -> म
const MA_JOIN_EXEMPT = new Set(['हरू', 'हरु', 'सम्म']);
const MA_CASE_SUFFIX = ['लाई', 'बाट', 'देखि'];
export const JOIN_DEFAULT = ['ले', 'लाई', 'मा', 'बाट', 'देखि', 'सम्म', 'सँग', 'सँगै', 'भन्दा', 'हरू', 'हरु', 'का', 'की', 'को', 'हरूलाई', 'हरूमा', 'हरूको', 'हरूले', 'हरूका', 'हरूबाट', 'हरूसँग', 'प्रति', 'तिर', 'मै'];
// s14: informal-typing views. normRoman collapses 3+ repeated ASCII letter runs to one char (paraaaa -> para, merooo -> mero); altRoman rewrites chat conventions
// (ye->ya, te->tya, v->bh) so the model can score words typed the way people really text.
export const normRoman = (w) => w.replace(/([a-zA-Z])\1{2,}/g, '$1');
export const normRoman2 = (w) => w.replace(/([a-zA-Z])\1{2,}/g, '$1$1');
const NON_TRAIL_RUN3_RE = /([a-zA-Z])\1{2,}(?!\1)[a-zA-Z]/;
const hasNonTrailingRun3 = (w) => NON_TRAIL_RUN3_RE.test(w);
const TRAIL_VV_RE = /([aeiou])\1$/;
const ALT_EY_RE = /([bcdfghjklmnpqrstvwxz])ey(?=$|[bcdfghjklmnpqrstvwxz])/g;
const ALT_AY_AE_RE = /([bcdfghjklmnpqrstvwxz])(?:ay|ae)$/;
const ALT_AYERA_RE = /([bcdfghjklmnpqrstvwxz])ayera$/;
const ALT_IYENA_RE = /([bcdfghjklmnpqrstvwxz])iyena(n?)$/;
const ALT_NUBHAKO_RE = /nubhak([oai])$/;
const ALT_CONS_W_RE = /([bcdfghjklmnpqrstvxz])w$/;
const NEPALI_6_RE = /^(?:[A-Za-z]*6[aeiouAEIOUnN][A-Za-z']*|[A-Za-z]{2,}6)$/;
const NEPALI_6_EXCL = new Set(['6am', 'ipv6']);
const NEPALI_NUM_SUF_RE = /^([1-9][0-9]*)(tai|ta|ota|otai|wata|watai|wota|wotai|jana|janai|arba|arab|kharba|kharab|karod|crore|lakh|laakh|hajar|hajaar|khoka|rupiya|paisa|din|baje|ghanta|hapta|mahina|barsa|barsha|sal|saal|gate|gatey|ma|mai|ko|ka|ki|le|lai|bata|dekhi|samma|sanga|tira)$/i;
const NEPALI_NUM_WORD_RE = /^([1-9])(tai|ta|ota|otai|wata|watai|wota|wotai|jana|janai)$/i;
const NEPALI_NUM_SPLIT_RE = /^([1-9][0-9]*)(arba|arab|kharba|kharab|karod|crore|lakh|laakh|hajar|hajaar|khoka|rupiya|paisa|din|baje|ghanta|hapta|mahina|barsa|barsha|sal|saal|gate|gatey|ma|mai|ko|ka|ki|le|lai|bata|dekhi|samma|sanga|tira)$|^([1-9][0-9]+)(tai|ta|ota|otai|wata|watai|wota|wotai|jana|janai)$/i;
const NEPALI_NUM_WORDS = { 1: 'ek', 2: 'dui', 3: 'tin', 4: 'char', 5: 'panch', 6: 'chha', 7: 'sat', 8: 'aath', 9: 'nau' };
const NEPALI_NUM_SPLIT_MAP = {
  ta: 'टा', tai: 'टै',
  ota: 'ओटा', otai: 'ओटै',
  wata: 'वटा', watai: 'वटै',
  wota: 'वटा', wotai: 'वटै',
  jana: 'जना', janai: 'जनै',
  din: 'दिन', baje: 'बजे',
  ma: 'मा', mai: 'मै',
  ko: 'को', ka: 'का', ki: 'की',
  le: 'ले', lai: 'लाई',
};
function isNepaliNumSuf(w) {
  const m = NEPALI_NUM_SUF_RE.exec(w);
  if (!m) return false;
  const rawSuf = m[2];
  if (rawSuf.toLowerCase() === 'ma' && rawSuf !== 'ma' && rawSuf !== 'MA') return false;
  return true;
}
function splitNepaliNumSuf(w) {
  const m = NEPALI_NUM_SPLIT_RE.exec(w);
  if (!m) return null;
  const [digits, rawSuf] = m[1] ? [m[1], m[2]] : [m[3], m[4]];
  if (rawSuf.toLowerCase() === 'ma' && rawSuf !== 'ma' && rawSuf !== 'MA') return null;
  return [digits, rawSuf.toLowerCase()];
}
const EN_V_SUFFIXES = ['ive', 'ice', 've', 'ves', 'ved', 'ving', 'ver', 'vers', 'very', 'vel', 'vey', 'ment', 'tion', 'sion', 'ble', 'ous', 'ity', 'ize', 'ise', 'vent', 'view'];
const EN_V_PREFIXES = ['over', 'ever', 'very', 'video', 'visit', 'value', 'valid', 'verify', 'virtual', 'visual', 'virus', 'voice', 'vote'];
const EN_V_CLUSTERS = ['lv', 'nv', 'cv', 'dv', 'vl', 'vr', 'vt'];
const EN_COMP2_SUFFIXES = ['tion', 'sion', 'ment', 'ness', 'able', 'ible', 'ical', 'ious', 'eous', 'tial', 'cial', 'ual', 'ist', 'ism', 'ity', 'ive', 'ize', 'ise', 'ing', 'ous', 'ful', 'less', 'ship', 'ward'];
const COMP2_MIN_FREQ = 50;
function isEnglishVWord(w) {
  const al = w.toLowerCase();
  if (EN_V_SUFFIXES.some((s) => al.endsWith(s)) || EN_V_PREFIXES.some((p) => al.startsWith(p))) return true;
  return EN_V_CLUSTERS.some((cl) => al.includes(cl));
}
function isEnglishComp2(rl) {
  return EN_COMP2_SUFFIXES.some((s) => rl.endsWith(s));
}
export function altRoman(w) {
  let a = w;
  const m = NEPALI_NUM_WORD_RE.exec(a);
  if (m) {
    let suf = m[2].toLowerCase();
    if (suf === 'wota') suf = 'wata';
    else if (suf === 'wotai') suf = 'watai';
    return NEPALI_NUM_WORDS[m[1]] + suf;
  }
  if (NEPALI_6_EXCL.has(a.toLowerCase())) return a;
  if (a.includes('6') && /[a-zA-Z]/.test(a)) {
    a = a.replace(/6(?=[aeiou])/g, 'chh').replace(/6(?=[nN])/g, 'chha').replace(/([A-Za-z]{2,})6$/, '$1chha');
  }
  if (a.length >= 3 && TRAIL_VV_RE.test(a)) {
    a = a.slice(0, -1);
  }
  if (a.length >= 4) {
    a = a.replace(/^ye(?=[a-z]{2})/, 'ya').replace(/^te(?=[sht])/, 'tya');
    if (!isEnglishVWord(a)) a = a.replace(/vh?/g, 'bh');
    a = a.replace(/irakhe/, 'irahe').replaceAll('eo', 'yo');
    a = a.replace(ALT_AYERA_RE, '$1aera').replace(ALT_IYENA_RE, '$1iena$2').replace(ALT_NUBHAKO_RE, 'nubhaek$1');
  }
  if (a.length >= 3) {
    a = a.replace(ALT_EY_RE, '$1e');
    a = a.replace(ALT_AY_AE_RE, '$1e');
    if (/[aeiou]/.test(a)) a = a.replace(ALT_CONS_W_RE, '$1a');
  }
  return a;
}
const WHO_NEXT = new Set(['हो', 'हुन्', 'हुनुहुन्छ', 'होइन', 'छ', 'छन्', 'हुन्छ']);
const PRONOUN = new Set(['तपाईं', 'तिमी', 'ऊ', 'यो', 'त्यो', 'उनी', 'को']);
export const TOKEN_RE = /https?:\/\/\S+|www\.\S+|[\p{L}\p{N}_.+-]+@[\p{L}\p{N}_-]+\.[\p{L}\p{N}_.-]+|[#@][\p{L}\p{N}_]+|(?:[0-9]+(?=[A-Za-z])|[A-Za-z])[A-Za-z0-9_]*(?:(?:['\u2019]+|-)[A-Za-z0-9_]+)*|\d+(?:[.,]\d+)*|\s+|[\s\S]/gu;
const HYPHEN_WORD_RE = /^(?:[0-9]+(?=[A-Za-z])|[A-Za-z])[A-Za-z0-9_]*(?:(?:['\u2019]+|-)[A-Za-z0-9_]+)*$/;
const SENT_SPLIT_RE = /([Hh][Tt][Tt][Pp][Ss]?:\/\/\S+|[Ww][Ww][Ww]\.\S+|[\p{L}\p{M}\p{N}_.+-]+@[\p{L}\p{M}\p{N}_-]+\.[\p{L}\p{M}\p{N}_.-]+)|([।?!])|(\.)|([^\S\n]*\n\s*)/gu;
const NL_LOOKAHEAD_PREV_RE = /^(?:ko+|co|ma|khana|pani|par+a+|ki+|kee)$/i;
const NL_LOOKAHEAD_NEXT_RE = /^ma$/i;
const SENTENCE_CACHE_MAX = 512;
const EN_CONTRACTION_RE = /^(?:[a-z]+n't+|[a-z]+'(?:s+|m+|re+|ve+|ll+|d+)|y'a+ll+)$/;
const EN_CLAUSE_WORD_RE = /^[A-Za-z][A-Za-z0-9_'\u2019-]*$/;
const EN_CLAUSE_FUNC = new Set([
  'a', 'about', 'after', 'all', 'also', 'am', 'an', 'and', 'another', 'any', 'are', 'as', 'at',
  'be', 'because', 'been', 'before', 'being', 'between', 'both', 'but', 'by',
  'can', 'cannot', 'could',
  'did', 'do', 'does',
  'each', 'every',
  'for', 'from',
  'go',
  'had', 'has', 'have', 'he', 'here', 'him', 'his', 'how',
  'i', 'if', 'in', 'into', 'is', 'it', 'its',
  'just',
  'know',
  'let',
  'many', 'may', 'me', 'might', 'more', 'most', 'much', 'must', 'my',
  'no', 'not', 'now',
  'of', 'off', 'on', 'only', 'or', 'other', 'our', 'out', 'over',
  'please',
  'ready',
  'shall', 'she', 'should', 'some', 'such',
  'than', 'thank', 'thanks', 'that', 'the', 'their', 'them', 'then', 'there', 'these', 'they', 'this', 'those', 'through', 'to', 'too',
  'under', 'until', 'up',
  'very',
  'was', 'we', 'well', 'were', 'what', 'when', 'where', 'which', 'while', 'who', 'why', 'will', 'with', 'without', 'would',
  'you', 'your', 'yours',
]);
const EN_CLAUSE_VETO = new Set([
  'ma', 'ko', 'ka', 'ki', 'le', 'lai', 'ta', 'na', 'ni', 'ra', 'xa', 'chha', 'ho', 'hun',
  'thiyo', 'pani', 'haru', 'timi', 'hami', 'mero', 'tapai', 'haina', 'hola',
  'chhan', 'chhaina', 'xaina', 'bhayo', 'vayo', 'hamro', 'timro', 'malai',
  'bata', 'dekhi', 'sanga', 'kasto', 'ramro', 'garna', 'garchha', 'raicha',
]);
const DEVA = /[\u0900-\u097F]/;
const DEVL = /[\u0900-\u0963\u0971-\u097F]/;
const NE_ABBREV = new Set(['डा', 'प्रा', 'ई', 'रू', 'रु', 'सं', 'पं', 'नं', 'पृ', 'स्व']);
const DOTTED_DEVL_RE = /^[\u0900-\u0963\u0971-\u097F]+(?:\.[\u0900-\u0963\u0971-\u097F]+)+$/;
function prevNonWsRun(segs) {
  let start = segs.length;
  while (start > 0 && segs[start - 1].out && !/^\s+$/.test(segs[start - 1].out)) start--;
  let run = '';
  for (let j = start; j < segs.length; j++) run += segs[j].out;
  return run;
}
function isNepaliAbbrev(run) {
  return !!run && (NE_ABBREV.has(run) || DOTTED_DEVL_RE.test(run));
}
const SUBJ1P = new Set(['हामी', 'हामीले']), SUBJ1S = new Set(['म', 'मैले']), SUBJ2 = new Set(['तिमी', 'तिमीले']);
const RESET = new Set(['ऊ', 'उनी', 'उसले', 'उनले', 'यसले', 'त्यसले', 'तिनीहरू', 'उनीहरू', 'यो', 'त्यो', 'तपाईं', 'तपाईंले']);
const FSM_CONS = new Set([...'कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ']), FSM_IV = new Set([...'अआइईउऊऋएऐओऔ']), FSM_M = new Set([...'ािीुूृेैोौॉ']);
const FSM_OK = { '^': 'CV', C: 'CMHNXZV', V: 'CNXV', M: 'CNXV', H: 'CJ', J: 'C', N: 'CV', X: 'CV', Z: 'CMHN', O: 'CVO' };
const FSM_VFAM = new Map([['अ', 1], ['इ', 2], ['ई', 2], ['उ', 3], ['ऊ', 3], ['ऋ', 4], ['ए', 5], ['ऐ', 5], ['ओ', 6], ['औ', 6], ['ऑ', 6]]);
/** Devanagari orthotactic FSM - beam candidates must be well-formed (mirrors model/hybrid.py fsm_ok) */
export function fsmOk(w) { let p = '^', prevVf = 0; for (const c of w) { const k = FSM_CONS.has(c) ? 'C' : FSM_IV.has(c) ? 'V' : FSM_M.has(c) ? 'M' : c === '्' ? 'H' : c === '‍' ? 'J' : (c === 'ं' || c === 'ँ') ? 'N' : c === 'ः' ? 'X' : c === '़' ? 'Z' : 'O'; if (!FSM_OK[p].includes(k)) return false; const vf = FSM_VFAM.get(c) || 0; if (vf) { if (vf === prevVf) return false; prevVf = vf; } else if (c === 'आ') { if (prevVf === 7) return false; prevVf = prevVf === 8 ? 7 : 8; } else if (k === 'N') { if (prevVf === 8) prevVf = 7; } else { prevVf = 0; } p = k; } return p !== '^'; }
const VERBISH = ['छु', 'छ', 'छौं', 'छौँ', 'छौ', 'छन्', 'यो', 'एँ', 'ए', 'ये', 'यौ', 'यौं', 'यौँ', 'एको', 'थियो', 'हुन्छ', 'ेर', 'दै', 'ने', 'ला', 'ली', 'इन्', 'इयो', 'ेँ', 'होस्', 'नुस्', 'नुभयो', 'नुहुन्छ', 'काले', 'एपछि', 'सकेपछि'];
const PARTICLES = new Set(['र', 'तर', 'कि', 'अनि', 'भने', 'जब', 'अब', 'त', 'नि', 'पनि', 'के', 'कसरी', 'किन', 'भोलि', 'आज', 'हिजो', 'अहिले', 'फेरि', 'चाहिँ', 'बिना', 'लागि', 'त्यसैले', 'किनभने', 'किनकि', 'जसले', 'तैपनि', 'अर्थात्', 'पछि', 'अगाडि', 'अघि', 'गर्दा', 'हुँदा', 'भनेर']);
const KHAN_NEXT = new Set(['man', 'jana', 'jane', 'gaye', 'gayo', 'gayau', 'gaya', 'janxu', 'jaanxu', 'janchu', 'janchhu', 'jaanchhu', 'jaanchu', 'janxa', 'janchha', 'jaanchha', 'gayeko']);
const SANGAI_NOT = ['मा', 'देखि', 'बाट', 'सम्म', 'लाई', 'भन्दा', 'एर'];
const PRATI_NOT = new Set(['एक', 'दुई', 'तीन', 'चार', 'पाँच', 'छ', 'सात', 'आठ', 'नौ', 'दस', 'अन्तिम', 'डिजिटल', 'नयाँ', 'अर्को', 'पहिलो', 'सक्कल', 'छाया']);
const BHANDA_NOT = new Set(['राम्ररी', 'भनेर', 'गरेर']);
const MA_JOIN_NOT = ['ले', 'लाई', 'बाट', 'देखि', 'सम्म', 'होस्', 'नुस्', 'पछि'];
const MA_PUNCT = new Set(['।', '?', '!', ',', ';', '"', "'", '“', '‘', '(', ':', '-', '—']);
const POSS = new Set(['मेरो', 'तिम्रो', 'हाम्रो', 'उसको', 'यसको', 'उनको', 'तपाईंको', 'तिनको', 'उहाँको']);
const SAK_RE = /^सक(ेको|ेका|्यो|ियो|ेँ|्यौं|ेछ|्छ|्छु|ेन)/;
const NOT_SUBJ_NEXT = new Set(['लाई', 'को', 'का', 'की', 'सँग', 'बाट', 'देखि', 'भन्दा', 'सित', 'प्रति']);
const CLAUSE_BREAK_PUNCT = new Set(['।', '?', '!', ',', ';', '"', "'", '“', '”', '‘', '’', '(', ')', ':', '-', '—']);
const KI_FEM_NEXT = new Set([
  'आमा', 'दिदी', 'बहिनी', 'छोरी', 'श्रीमती', 'पत्नी', 'बुहारी', 'भाउजू', 'भाउजु', 'काकी', 'माइजू', 'माइजु',
  'फुपू', 'फुपु', 'सानीमा', 'ठूलीआमा', 'ठुलीआमा', 'हजुरआमा', 'बजै', 'नातिनी', 'भतिजी', 'भान्जी', 'साली',
  'सासू', 'सासु', 'नन्द', 'आमाजू', 'आमाजु', 'प्रेमिका', 'केटी', 'महिला', 'नारी', 'स्त्री', 'युवती', 'बालिका',
  'रानी', 'राजकुमारी', 'देवी', 'अभिनेत्री', 'गायिका', 'लेखिका', 'शिक्षिका', 'नेत्री', 'नायिका', 'छात्रा',
  'राम्री', 'नराम्री', 'सुन्दरी', 'प्यारी', 'सानी', 'ठूली', 'ठुली', 'काली', 'गोरी', 'अग्ली', 'होची', 'मोटी',
  'पातली', 'बुढी', 'बूढी', 'दुलही', 'बेहुली', 'कुमारी', 'गर्भवती', 'जेठी', 'माइली', 'माहिली', 'साइली', 'साहिली',
  'काइली', 'काहिली', 'कान्छी', 'एक्ली', 'बाठी', 'लाटी',
  'थिइन्', 'थिई', 'थिईन्', 'छिन्', 'हुन्', 'रहिछन्', 'रहिछिन्', 'भइन्', 'भई', 'भईन्', 'भएकी', 'गएकी', 'आएकी',
  'बसेकी', 'पढेकी', 'लेखेकी', 'देखेकी', 'सुनेकी', 'गरेकी', 'लिएकी', 'दिएकी', 'बनेकी', 'जन्मेकी', 'जन्मिएकी',
  'हुर्केकी', 'हुर्किएकी', 'परेकी', 'सकेकी', 'पाएकी', 'रहेकी',
]);
const KI_VERB = ['यो', 'छ', 'छन्', 'हो', 'भो', 'थियो', 'छु', 'छौ', 'छौं', 'छौँ', 'एँ', 'ला', 'हुन्छ', 'यौ', 'यौं', 'यौँ', 'छिन्', 'ेँ', 'ने', 'छस्', 'नस्', 'एस्', 'इस्', 'नुस्', 'ओस्', 'ोस्'];
const PAR = new Set(['पर्छ', 'पर्दैन', 'पर्‍यो', 'पर्यो', 'पर्ने', 'पर्नेछ']);
const HON = new Set(['हुन्छ', 'भयो', 'भएको', 'हुनुभयो', 'हुनुहोस्', 'हुनुहुन्छ', 'भएन', 'हुनेछ', 'हुँदैन', 'हुनुहुन्न', 'पर्छ', 'पर्दैन', 'पर्‍यो', 'पर्ने', 'पर्नेछ']);
const DEV_DIGITS = '०१२३४५६७८९';
const SUF_DEFAULT = { haru: 'हरू', haroo: 'हरू', harulai: 'हरूलाई', haruma: 'हरूमा', haruko: 'हरूको', haruka: 'हरूका', haruki: 'हरूकी', harule: 'हरूले', harubata: 'हरूबाट', harusanga: 'हरूसँग', harusita: 'हरूसित', harudekhi: 'हरूदेखि', harusamma: 'हरूसम्म', haruprati: 'हरूप्रति', hru: 'हरू', hrule: 'हरूले', hrulai: 'हरूलाई', hruko: 'हरूको', hruma: 'हरूमा', hrubata: 'हरूबाट', lai: 'लाई', laai: 'लाई', ma: 'मा', maa: 'मा', mai: 'मै', bata: 'बाट', baata: 'बाट', bta: 'बाट', ko: 'को', ka: 'का', ki: 'की', le: 'ले', sanga: 'सँग', snga: 'सँग', sita: 'सित', dekhi: 'देखि', samma: 'सम्म', bhanda: 'भन्दा', vanda: 'भन्दा', prati: 'प्रति', bare: 'बारे', tira: 'तिर', ntira: 'न्तिर', jasto: 'जस्तो', tarfa: 'तर्फ', madhye: 'मध्ये', bhitra: 'भित्र', bahira: 'बाहिर', pachhi: 'पछि', pachi: 'पछि', aghi: 'अघि', dwara: 'द्वारा', bina: 'बिना', mathi: 'माथि', tala: 'तल', warga: 'वर्ग', wargale: 'वर्गले', wargako: 'वर्गको', wargalai: 'वर्गलाई', harumadhye: 'हरूमध्ये', harubhitra: 'हरूभित्र', harupachhi: 'हरूपछि', harubina: 'हरूबिना' };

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
export function dkey(w) {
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
        } else if (c === 0x0902 || c === 0x0901) {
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
const RCL = [['kshy', 'C'], ['ksh', 'C'], ['chh', 'C'], ['ch', 'C'], ['gny', 'J'], ['gy', 'J'], ['jny', 'J'], ['jn', 'J'], ['sh', 's'], ['kh', 'K'], ['gh', 'G'], ['th', 'T'], ['dh', 'D'], ['ph', 'P'], ['bh', 'B'], ['jh', 'Z'], ['ee', 'i'], ['ii', 'i'], ['oo', 'u'], ['uu', 'u'], ['ks', 'C']];
const RSG = { x: 'C', f: 'P', w: 'b', v: 'b', z: 'j', q: 'k', c: 'C', '6': 'C' };
export function rkey(r) {
  const rl = r.toLowerCase();
  const hasLetter = /[a-z]/.test(rl);
  let s = rl.replace(hasLetter ? /[^a-z6]/g : /[^a-z]/g, '').replace(/([a-z])\1{2,}/g, '$1');
  for (const [a, b] of RCL) s = s.replaceAll(a, b);
  s = Array.from(s, (c) => RSG[c] || c).join('');
  return finish(s);
}
const nokey = (k) => k.replaceAll('n', '');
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
const CTX_PUNCT = new Set([',', ';', ':', '।', '?', '!']);

/** Stage 2: tiny bidirectional context transformer (ONNX): logits for K candidate ids at the masked centre of an 11-word window */
/** s32 compact skeleton-keyed Kneser-Ney stem-bigram LM (artifacts/subword_lm.tsv) */
export function lmSkel(s) {
  s = s.normalize('NFC').replace(/[\u200d\u200c]/g, '').replace(/ी/g, 'ि').replace(/ू/g, 'ु').replace(/ई/g, 'इ').replace(/ऊ/g, 'उ').replace(/[ंँ]/g, 'ं').replace(/[शष]/g, 'स');
  s = s.replace(/ङ्/g, 'ं').replace(/ञ्/g, 'ं').replace(/ण/g, 'न').replace(/व/g, 'ब').replace(/ं(?=[कखगघचछजझटठडढतथदधपफबभ])/g, 'न');
  return s.replace(/ृ/g, 'रि').replace(/्+$/, '').replace(/्$/, '');
}
export const ENS = { pan_primary: false, conf: -0.55, defer: 0.25, w: 0.30, w_a4: null, std_lp: null, cap: 0.25, cap_conf: -1.2, cap_multi: true, cap_common_f: 15, cap_dial: null, dial_tier: 1, sw_bm: -0.10, sw_dm: 0.80 }; // s43 Dual-Core weighting + cap=0.25 + single-word common threshold (mirrors model/hybrid.py ENS)
const CLM1_MAGIC = 'CLM1';
const CLM1_CACHE = 'tlm-clm1-v1';

function _toUint8Array(x) {
  if (x instanceof Uint8Array) return x;
  if (x instanceof ArrayBuffer) return new Uint8Array(x);
  if (ArrayBuffer.isView(x)) return new Uint8Array(x.buffer, x.byteOffset, x.byteLength);
  return null;
}

function isCLM1Bytes(x) {
  const buf = _toUint8Array(x);
  return !!(buf && buf.byteLength >= 4 && buf[0] === 67 && buf[1] === 76 && buf[2] === 77 && buf[3] === 49);
}

class _LazyCLM1Map {
  constructor(buf, baseOff, dir, valDecoder, prefixLen = 2, splitLastTab = false) {
    this._buf = buf;
    this._base = baseOff;
    this._dir = dir;
    this._dec = valDecoder;
    this._plen = prefixLen;
    this._lastTab = splitLastTab;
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
      throw new Error('CLM1 snapshot truncated');
    }
    const txt = this._td.decode(this._buf.subarray(this._base + off, this._base + off + len));
    m = new Map();
    if (txt.length) {
      for (const line of txt.split('\n')) {
        const t = this._lastTab ? line.lastIndexOf('\t') : line.indexOf('\t');
        if (t > 0) m.set(line.slice(0, t), this._dec(line.slice(t + 1)));
      }
    }
    this._loaded.set(b, m);
    return m;
  }
  get(k) { const m = this._bucket(k); return m ? m.get(k) : undefined; }
  has(k) { const m = this._bucket(k); return m ? m.has(k) : false; }
  forPrev(ps) {
    if (typeof ps !== 'string' || !ps.length) return [];
    const bk = ps.length >= this._plen ? ps.slice(0, this._plen) : (ps + '\t').slice(0, this._plen);
    const m = this._bucket(bk);
    if (!m) return [];
    const prefix = ps + '\t';
    const items = [];
    for (const [k, cnt] of m) {
      if (k.startsWith(prefix)) items.push([k.slice(prefix.length), cnt]);
    }
    items.sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    return items;
  }
}

export class CompactLM {
  constructor(input) {
    this._sk = new Map(); this._lp = new Map(); this._byPrev = null;
    const bin = _toUint8Array(input);
    if (bin) {
      this._initClm1(bin);
      return;
    }
    this.u = new Map(); this.b = new Map(); this.suf = []; let sec = '';
    for (const rawLn of String(input).split('\n')) {
      const ln = rawLn.endsWith('\r') ? rawLn.slice(0, -1) : rawLn;
      if (!ln) continue;
      if (ln.startsWith('#H')) { const p = ln.split('\t'); this.N = parseFloat(p[1]); this.NB = parseFloat(p[2]); this.d = parseFloat(p[3]); continue; }
      if (ln.startsWith('#S')) { const p = ln.split('\t'); this.suf.push([p[1], parseInt(p[2], 10) / 100]); continue; }
      if (ln === '#U' || ln === '#B') { sec = ln; continue; }
      const p = ln.split('\t');
      if (sec === '#U') this.u.set(p[0], [parseFloat(p[1]), parseFloat(p[2]), parseFloat(p[3])]); else this.b.set(p[0] + '\t' + p[1], parseFloat(p[2]));
    }
    this.suf.sort((a, b) => b[0].length - a[0].length);
  }
  _initClm1(buf) {
    if (buf.byteLength < 12 || buf[0] !== 67 || buf[1] !== 76 || buf[2] !== 77 || buf[3] !== 49) {
      throw new Error('Invalid CLM1 magic');
    }
    const hdrLen = new DataView(buf.buffer, buf.byteOffset, buf.byteLength).getUint32(4, true);
    if (hdrLen <= 0 || 8 + hdrLen > buf.byteLength) throw new Error('Corrupt CLM1 header');
    let hdr;
    try {
      hdr = JSON.parse(new TextDecoder().decode(buf.subarray(8, 8 + hdrLen)));
    } catch (e) {
      throw new Error(`Corrupt CLM1 header JSON: ${e.message}`);
    }
    if (!hdr || typeof hdr !== 'object' || hdr.v !== 1) throw new Error('Unsupported CLM1 schema');
    if (!Number.isFinite(hdr.N) || !Number.isFinite(hdr.NB) || !Number.isFinite(hdr.d)) {
      throw new Error('Invalid CLM1 scalar parameters');
    }
    if (!Array.isArray(hdr.suf)) throw new Error('Invalid CLM1 suffix table');
    const suf = [];
    for (const entry of hdr.suf) {
      if (!Array.isArray(entry) || entry.length !== 2 || typeof entry[0] !== 'string' || !Number.isFinite(entry[1])) {
        throw new Error('Invalid CLM1 suffix entry');
      }
      suf.push([entry[0], entry[1]]);
    }
    const uPlen = hdr.u_plen ?? 2;
    const bPlen = hdr.b_plen ?? 2;
    if (!Number.isInteger(uPlen) || uPlen < 1 || !Number.isInteger(bPlen) || bPlen < 1) {
      throw new Error('Invalid CLM1 prefix length');
    }
    if (!hdr.u || typeof hdr.u !== 'object' || Array.isArray(hdr.u) || !hdr.b || typeof hdr.b !== 'object' || Array.isArray(hdr.b)) {
      throw new Error('Invalid CLM1 bucket directory');
    }
    const baseOff = 8 + hdrLen;
    for (const sec of [hdr.u, hdr.b]) {
      for (const k in sec) {
        const span = sec[k];
        if (!Array.isArray(span) || span.length !== 2) throw new Error('Invalid CLM1 bucket span');
        const [off, len] = span;
        if (!Number.isInteger(off) || !Number.isInteger(len) || off < 0 || len < 0 || baseOff + off + len > buf.byteLength) {
          throw new Error('Truncated CLM1 payload');
        }
      }
    }
    this.N = hdr.N;
    this.NB = hdr.NB;
    this.d = hdr.d;
    this.suf = suf;
    this._clm1Bytes = buf;
    this.u = new _LazyCLM1Map(buf, baseOff, hdr.u, (v) => {
      const p = v.split('\t');
      return [parseFloat(p[0]), parseFloat(p[1]), parseFloat(p[2])];
    }, uPlen, false);
    this.b = new _LazyCLM1Map(buf, baseOff, hdr.b, (v) => parseFloat(v), bPlen, true);
  }
  sk(w) { let r = this._sk.get(w); if (r === undefined) { if (this._sk.size > 100000) this._sk.clear(); r = lmSkel(w); this._sk.set(w, r); } return r; }
  bigramsFor(prevSk) {
    if (!prevSk) return [];
    if (typeof this.b.forPrev === 'function') return this.b.forPrev(prevSk);
    if (!this._byPrev) {
      const byPrev = new Map();
      for (const [k, cnt] of this.b) {
        const t = k.indexOf('\t');
        if (t <= 0) continue;
        const p0 = k.slice(0, t), s = k.slice(t + 1);
        let arr = byPrev.get(p0);
        if (!arr) { arr = []; byPrev.set(p0, arr); }
        arr.push([s, cnt]);
      }
      for (const arr of byPrev.values()) {
        arr.sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      }
      this._byPrev = byPrev;
    }
    return this._byPrev.get(prevSk) || [];
  }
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

/** Build a lazy-bucketed CLM1 binary snapshot from a CompactLM instance or raw TSV string. */
export function buildCompactLMSnapshot(lmOrRaw, { uPlen = 2, bPlen = 2 } = {}) {
  const lm = typeof lmOrRaw === 'string' ? new CompactLM(lmOrRaw) : lmOrRaw;
  if (lm && lm._clm1Bytes) return lm._clm1Bytes;
  if (!lm || !Number.isFinite(lm.N) || !Number.isFinite(lm.NB) || !Number.isFinite(lm.d)) {
    throw new Error('Invalid CompactLM header');
  }
  const enc = new TextEncoder();
  const chunks = [];
  let offset = 0;
  const packMap = (map, valEncoder, prefixLen) => {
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
    N: lm.N,
    NB: lm.NB,
    d: lm.d,
    suf: lm.suf,
    u_plen: uPlen,
    b_plen: bPlen,
    u: packMap(lm.u, (v) => `${v[0]}\t${v[1]}\t${v[2]}`, uPlen),
    b: packMap(lm.b, (v) => String(v), bPlen),
  };
  const hdrBytes = enc.encode(JSON.stringify(headerObj));
  const total = 8 + hdrBytes.byteLength + offset;
  const out = new Uint8Array(total);
  out[0] = 67; out[1] = 76; out[2] = 77; out[3] = 49; // 'CLM1'
  new DataView(out.buffer).setUint32(4, hdrBytes.byteLength, true);
  out.set(hdrBytes, 8);
  let pos = 8 + hdrBytes.byteLength;
  for (const ch of chunks) { out.set(ch, pos); pos += ch.byteLength; }
  return out;
}

/** Load a cached CLM1 CompactLM from Cache API when available, or parse raw TSV and populate cache in background. */
export async function loadOrBuildCompactLM(rawOrBytes, { cacheKey = null, cache = true } = {}) {
  if (isCLM1Bytes(rawOrBytes)) return new CompactLM(rawOrBytes);
  const rawTsv = typeof rawOrBytes === 'string' ? rawOrBytes : new TextDecoder().decode(rawOrBytes);
  if (cache && cacheKey && typeof caches !== 'undefined') {
    try {
      const c = await caches.open(CLM1_CACHE);
      const hit = await c.match(cacheKey);
      if (hit) {
        try {
          const bytes = new Uint8Array(await hit.arrayBuffer());
          return new CompactLM(bytes);
        } catch (_) {
          // Corrupt or truncated snapshot: evict and fall back cleanly to raw TSV
          c.delete(cacheKey).catch(() => {});
        }
      }
      const lm = new CompactLM(rawTsv);
      if (Number.isFinite(lm.N) && Number.isFinite(lm.NB) && Number.isFinite(lm.d)) {
        Promise.resolve().then(() => {
          const snap = buildCompactLMSnapshot(lm);
          if (typeof Response !== 'undefined') {
            return c.put(cacheKey, new Response(snap, { headers: { 'Content-Type': 'application/octet-stream' } }));
          }
        }).catch(() => {});
      }
      return lm;
    } catch (_) {}
  }
  return new CompactLM(rawTsv);
}

export class CtxScorer {
  constructor(ort, sess, words) { this.ort = ort; this.sess = sess; this.cache = new Map(); this.vocab = new Map(words.map((w, i) => [w, i])); }
  async score(win, cand) {
    // Edits can change either the context window or the ordered candidate IDs.
    const key = `${win.join(',')}|${cand.join(',')}`;
    const hit = this.cache.get(key);
    if (hit !== undefined) {
      this.cache.delete(key);
      this.cache.set(key, hit);
      return hit.slice();
    }
    const T = this.ort.Tensor;
    const r = await this.sess.run({ ctx: new T('int64', BigInt64Array.from(win, BigInt), [1, win.length]), cand: new T('int64', BigInt64Array.from(cand, BigInt), [1, cand.length]) });
    const logits = Array.from(r.logits.data);
    this.cache.set(key, logits.slice());
    if (this.cache.size > 4096) this.cache.delete(this.cache.keys().next().value);
    return logits;
  }
}

const LEX_SORTED_TAG = Symbol.for('tlm.sorted');
const LEX_IDX_CACHE = 'tlm-lex-index-v1';

export class Lexicon {
  constructor(text, { index = true, snapMin = 30 } = {}) {
    const freq = new Map(), full = new Map(), nn = new Map(), snap = new Map();
    this.freq = freq; this.full = full; this.nn = nn; this.snap = snap;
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
        const prevSize = freq.size;
        freq.set(w, c);
        if (sorted && (freq.size === prevSize || !(c <= prevC) || (c === prevC && w <= prevW))) sorted = false;
        prevC = c; prevW = w;
        if (index) {
          words.push(w); freqs.push(c);
        }
      }
      pos = end + 1;
    }
    if (sorted) Object.defineProperty(freq, LEX_SORTED_TAG, { value: true });
    if (!index) return;
    const n = words.length;
    if (sorted) {
      for (let i = 0; i < n; i++) {
        const w = words[i], k = dkey(w);
        let a = full.get(k); if (a) a.push(w); else full.set(k, [w]);
        const nk = nokey(k);
        a = nn.get(nk); if (a) a.push(w); else nn.set(nk, [w]);
        if (freqs[i] >= snapMin) {
          const h = hdkey(w);
          if (!snap.has(h)) snap.set(h, w);
        }
      }
    } else {
      const order = new Array(n);
      for (let i = 0; i < n; i++) order[i] = i;
      order.sort((i, j) => freqs[j] - freqs[i] || (words[i] < words[j] ? -1 : words[i] > words[j] ? 1 : 0));
      for (let o = 0; o < n; o++) {
        const i = order[o], w = words[i], k = dkey(w);
        let a = full.get(k); if (a) a.push(w); else full.set(k, [w]);
        const nk = nokey(k);
        a = nn.get(nk); if (a) a.push(w); else nn.set(nk, [w]);
        if (freqs[i] >= snapMin) {
          const h = hdkey(w);
          if (!snap.has(h)) snap.set(h, w);
        }
      }
    }
  }
  ensureIndexed({ snapMin = 30 } = {}) {
    if (this._indexed) return;
    this._indexed = true;
    const rows = [...this.freq.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    for (const [w, c] of rows) {
      const k = dkey(w);
      let a = this.full.get(k); if (a) a.push(w); else this.full.set(k, [w]);
      const nk = nokey(k);
      a = this.nn.get(nk); if (a) a.push(w); else this.nn.set(nk, [w]);
      if (c >= snapMin) {
        const h = hdkey(w);
        if (!this.snap.has(h)) this.snap.set(h, w);
      }
    }
  }
}

/** Build a compact bucketed binary snapshot (TLX1) from a Lexicon or raw TSV string. */
export function buildLexSnapshot(lexOrRaw, { snapMin = 30 } = {}) {
  const lex = typeof lexOrRaw === 'string' ? new Lexicon(lexOrRaw, { snapMin }) : lexOrRaw;
  lex.ensureIndexed({ snapMin });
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
  _loadBucket(b) {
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
        if (t >= 0) m.set(line.slice(0, t), this._dec(line.slice(t + 1)));
      }
    }
    this._loaded.set(b, m);
    return m;
  }
  _bucket(k) {
    if (typeof k !== 'string') return null;
    const b = k.length ? k.slice(0, this._plen) : '';
    return this._loadBucket(b);
  }
  get(k) { const m = this._bucket(k); return m ? m.get(k) : undefined; }
  has(k) { const m = this._bucket(k); return m ? m.has(k) : false; }
  *entries() {
    for (const b of Object.keys(this._dir)) {
      const m = this._loadBucket(b);
      if (m) yield* m.entries();
    }
  }
  [Symbol.iterator]() { return this.entries(); }
}

/** Drop-in lazy bucketed Lexicon reader backed by a TLX1 binary snapshot. */
export class IndexedLexicon {
  constructor(bytes, { expectedSnapMin = null } = {}) {
    const buf = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    if (buf.byteLength < 12 || buf[0] !== 84 || buf[1] !== 76 || buf[2] !== 88 || buf[3] !== 49) {
      throw new Error('Invalid TLX1 magic');
    }
    const hdrLen = new DataView(buf.buffer, buf.byteOffset, buf.byteLength).getUint32(4, true);
    if (hdrLen <= 0 || 8 + hdrLen > buf.byteLength) throw new Error('Corrupt TLX1 header');
    const hdr = JSON.parse(new TextDecoder().decode(buf.subarray(8, 8 + hdrLen)));
    if (hdr.v !== 1 || !hdr.freq || !hdr.full || !hdr.nn || !hdr.snap) {
      throw new Error('Unsupported TLX1 schema');
    }
    if (expectedSnapMin !== null && hdr.snapMin !== expectedSnapMin) {
      throw new Error('TLX1 snapMin mismatch');
    }
    const baseOff = 8 + hdrLen;
    for (const sec of [hdr.freq, hdr.full, hdr.nn, hdr.snap]) {
      for (const k in sec) {
        const [off, len] = sec[k];
        if (typeof off !== 'number' || typeof len !== 'number' || off < 0 || len < 0 || baseOff + off + len > buf.byteLength) {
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
  }
  ensureIndexed() {}
}

/** Load a cached TLX1 IndexedLexicon from Cache API when available, or parse raw TSV and populate cache in background. */
export async function loadOrBuildLexicon(rawTsv, { snapMin = 30, cacheKey = null, cache = true, cacheName = LEX_IDX_CACHE, cacheStorage = undefined } = {}) {
  const storage = cacheStorage !== undefined ? cacheStorage : (typeof caches !== 'undefined' ? caches : null);
  if (cache && cacheKey && storage) {
    try {
      const c = await storage.open(cacheName);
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
class Seq2Seq {
  constructor(ort, enc, dec, vocab, cfg) {
    this.ort = ort; this.enc = enc; this.dec = dec;
    this.s2i = new Map(vocab.src.map((c, i) => [c, i])); this.tgt = vocab.tgt; this.t2i = new Map(vocab.tgt.map((c, i) => [c, i]));
    this.maxSrc = cfg.max_src; this.D = cfg.d; this.rev = !!cfg.rev; this.lower = vocab.src.length < 50;
    const outNames = enc.outputNames || [];
    this.isKv = outNames.includes('ca_k_0');
    this.nDec = this.isKv ? outNames.filter((n) => n.startsWith('ca_k_')).length : 0;
    this.heads = (cfg.cfg && cfg.cfg.h) || (this.D / 32);
    this.dk = this.D / this.heads;
  }
  _ids(word, lang) { if (this.lower) word = word.toLowerCase(); const ids = [this.s2i.get(`<${lang}>`)]; for (const c of word) if (this.s2i.has(c)) ids.push(this.s2i.get(c)); ids.length = Math.min(ids.length, this.maxSrc); return ids; }
  async encode(word, lang) {
    const ids = this._ids(word, lang), T = this.ort.Tensor;
    const outs = await this.enc.run({ src: new T('int64', BigInt64Array.from(ids, BigInt), [1, ids.length]) });
    if (this.isKv) {
      const caK = [], caV = [];
      for (let l = 0; l < this.nDec; l++) { caK.push(outs[`ca_k_${l}`].data); caV.push(outs[`ca_v_${l}`].data); }
      return { ids, mem: outs.mem ? outs.mem.data : null, caK, caV, S: ids.length, word, lang };
    }
    return { ids, mem: outs.mem.data, S: ids.length, word, lang };
  }
  _tile(e, K) {
    const T = this.ort.Tensor, { ids, mem, S } = e, D = this.D;
    const one = BigInt64Array.from(ids, BigInt), srcK = new BigInt64Array(K * S); for (let k = 0; k < K; k++) srcK.set(one, k * S);
    const srcT = new T('int64', srcK, [K, S]);
    if (this.isKv) {
      const caKT = [], caVT = [], stride = this.heads * S * this.dk;
      for (let l = 0; l < this.nDec; l++) {
        const bk = new Float32Array(K * stride), bv = new Float32Array(K * stride);
        for (let k = 0; k < K; k++) { bk.set(e.caK[l], k * stride); bv.set(e.caV[l], k * stride); }
        caKT.push(new T('float32', bk, [K, this.heads, S, this.dk]));
        caVT.push(new T('float32', bv, [K, this.heads, S, this.dk]));
      }
      return { srcT, caKT, caVT };
    }
    const memK = new Float32Array(K * S * D); for (let k = 0; k < K; k++) memK.set(mem, k * S * D);
    return { memT: new T('float32', memK, [K, S, D]), srcT };
  }
  _decFeed(tiled, tg, K, L, pastK = null, pastV = null, pastLen = 0) {
    const T = this.ort.Tensor;
    if (!this.isKv) return { mem: tiled.memT, src: tiled.srcT, tgt: new T('int64', tg, [K, L]) };
    const feed = { src: tiled.srcT, tgt: new T('int64', tg, [K, L]) };
    for (let l = 0; l < this.nDec; l++) {
      feed[`ca_k_${l}`] = tiled.caKT[l];
      feed[`ca_v_${l}`] = tiled.caVT[l];
      feed[`past_k_${l}`] = pastK ? pastK[l] : new T('float32', new Float32Array(0), [K, this.heads, pastLen, this.dk]);
      feed[`past_v_${l}`] = pastV ? pastV[l] : new T('float32', new Float32Array(0), [K, this.heads, pastLen, this.dk]);
    }
    return feed;
  }
  /** teacher-forced log P(native | roman) for a list of candidate words.
   *  s38 parity: int8 dynamic quantisation makes the score depend on the decoder batch composition, so (like model/onnx_backend.py
   *  OnnxBackend.score) every (roman, candidate) is scored once, in a batch of only the not-yet-cached unique candidates, then cached. */
  async score(e, cands) {
    if (!this._sc) this._sc = new Map();
    const pre = `${e.lang}\u0001${e.word}\u0001`, miss = [], seen = new Set();
    for (const c of cands) if (!this._sc.has(pre + c) && !seen.has(c)) { seen.add(c); miss.push(c); }
    if (miss.length) { const r = await this._scoreRaw(e, miss); miss.forEach((c, j) => this._sc.set(pre + c, r[j])); if (this._sc.size > 800000) this._sc.clear(); }
    return cands.map((c) => { const v = this._sc.get(pre + c); return v === undefined ? -1e9 : v; });
  }
  async _scoreRaw(e, cands) {
    if (this.rev) cands = cands.map((c) => [...c].reverse().join(''));
    const T = this.ort.Tensor, V = this.tgt.length, N = cands.length, out = new Array(N).fill(-1e9);
    const ok = []; for (let i = 0; i < N; i++) if ([...cands[i]].every((c) => this.t2i.has(c)) && cands[i].length <= 32) ok.push(i);
    if (!ok.length) return out;
    const Lm = Math.max(...ok.map((i) => [...cands[i]].length)) + 1, M = ok.length;
    const tiled = this._tile(e, M), tg = new BigInt64Array(M * Lm), lab = new Int32Array(M * Lm);
    ok.forEach((ci, a) => {
      const t = [1, ...[...cands[ci]].map((c) => this.t2i.get(c)), 2];
      for (let j = 0; j < t.length - 1; j++) { tg[a * Lm + j] = BigInt(t[j]); lab[a * Lm + j] = t[j + 1]; }
    });
    const lp = (await this.dec.run(this._decFeed(tiled, tg, M, Lm))).logp.data;
    ok.forEach((ci, a) => { let s = 0; for (let j = 0; j < Lm; j++) { if (lab[a * Lm + j] === 0) break; s += lp[(a * Lm + j) * V + lab[a * Lm + j]]; } out[ci] = s; });
    return out;
  }
  async beam(e, K) {
    const T = this.ort.Tensor, V = this.tgt.length, tiled = this._tile(e, K);
    let ys = Array.from({ length: K }, () => [1]); let sc = new Float32Array(K).fill(-1e9); sc[0] = 0; let fin = new Array(K).fill(false);
    let pastK = null, pastV = null;
    for (let step = 0; step < 34; step++) {
      const L = this.isKv ? 1 : ys[0].length, tg = new BigInt64Array(K * L);
      if (this.isKv) {
        for (let k = 0; k < K; k++) tg[k] = BigInt(ys[k][ys[k].length - 1]);
      } else {
        for (let k = 0; k < K; k++) for (let j = 0; j < L; j++) tg[k * L + j] = BigInt(ys[k][j]);
      }
      const outs = await this.dec.run(this._decFeed(tiled, tg, K, L, pastK, pastV, step));
      const lp = outs.logp.data;
      const topS = new Float64Array(K).fill(-1e30), topK = new Int32Array(K), topV = new Int32Array(K);
      const insertTop = (s, k, v) => {
        const tie = k * V + v;
        if (s > topS[K - 1] || (s === topS[K - 1] && tie < topK[K - 1] * V + topV[K - 1])) {
          let p = K - 1;
          while (p > 0 && (s > topS[p - 1] || (s === topS[p - 1] && tie < topK[p - 1] * V + topV[p - 1]))) {
            topS[p] = topS[p - 1]; topK[p] = topK[p - 1]; topV[p] = topV[p - 1]; p--;
          }
          topS[p] = s; topK[p] = k; topV[p] = v;
        }
      };
      for (let k = 0; k < K; k++) {
        const base = (k * L + L - 1) * V;
        if (fin[k]) {
          insertTop(sc[k], k, 0);
          continue;
        }
        const sk = sc[k];
        if (sk <= -1e8) continue;
        for (let v = 2; v < V; v++) insertTop(sk + lp[base + v], k, v);
      }
      const top = Array.from({ length: K }, (_, j) => [topS[j], topK[j], topV[j]]);
      if (this.isKv) {
        const nextLen = step + 1, stride = this.heads * nextLen * this.dk;
        const nPK = [], nPV = [];
        for (let l = 0; l < this.nDec; l++) {
          const pk = outs[`present_k_${l}`].data, pv = outs[`present_v_${l}`].data;
          const bk = new Float32Array(K * stride), bv = new Float32Array(K * stride);
          for (let j = 0; j < K; j++) {
            const srcK = top[j][1];
            bk.set(pk.subarray(srcK * stride, (srcK + 1) * stride), j * stride);
            bv.set(pv.subarray(srcK * stride, (srcK + 1) * stride), j * stride);
          }
          nPK.push(new T('float32', bk, [K, this.heads, nextLen, this.dk]));
          nPV.push(new T('float32', bv, [K, this.heads, nextLen, this.dk]));
        }
        pastK = nPK; pastV = nPV;
      }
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

/** v11 spelling-frequency table (model/freqtab.py): ln(count) of about a million spellings in about 2 bytes each */
export class FreqTab {
  constructor(u8) {
    const b = u8.byteOffset % 2 ? u8.slice() : u8, v = new DataView(b.buffer, b.byteOffset, b.byteLength);
    if (v.byteLength < 28 || v.getUint32(0, true) !== 0x31464c54) throw new Error('not a frequency table');
    this.seed = v.getUint32(4, true); this.L = v.getUint32(12, true); this.S = v.getUint32(16, true);
    this.base = v.getFloat32(20, true); this.step = v.getFloat32(24, true);
    this.t = new Uint16Array(b.buffer, b.byteOffset + 28, (b.byteLength - 28) >> 1);
    if (this.t.length !== (this.S + 2) * this.L) throw new Error('damaged frequency table');
  }
  static _mix(h) { h ^= h >>> 16; h = Math.imul(h, 0x85EBCA6B); h ^= h >>> 13; h = Math.imul(h, 0xC2B2AE35); return (h ^ (h >>> 16)) >>> 0; }
  /** ln(count), or null when the spelling was never seen */
  logf(w) {
    let a = 2166136261 ^ this.seed, b = 0x9E3779B9 ^ this.seed;
    for (let i = 0; i < w.length; i++) { const c = w.charCodeAt(i); a = Math.imul(a ^ c, 16777619); b = Math.imul(b ^ c, 0x85EBCA6B); b ^= b >>> 13; }
    const mix = FreqTab._mix, L = this.L, m = L - 1, t = this.t; a = mix(a); b = mix(b);
    const s = Math.floor(a * this.S / 4294967296);
    const x = t[s * L + (b & m)] ^ t[(s + 1) * L + (((b >>> 11) ^ a) & m)] ^ t[(s + 2) * L + (mix(a ^ b) & m)];
    return (x & 15) && (x >>> 4) === (mix((a + b) >>> 0) >>> 20) ? this.base + this.step * ((x & 15) - 1) : null;
  }
}

export class Transliterator {
  constructor(ort, members, cfg, lex, direct, { chatKeep = true } = {}) {
    this.ort = ort; this.members = members;
    this.baseIdx = []; this.specIdx = [];
    members.forEach((m, i) => (m.lower ? this.specIdx : this.baseIdx).push(i));
    this.dual = this.baseIdx.length > 0 && this.specIdx.length > 0;
    this.baseKeep = new Set(cfg.keep || []);
    this.keepTiers = Object.fromEntries(
      Object.entries(cfg.keep_tiers || {}).map(([tier, words]) => [tier, new Set(Array.isArray(words) ? words : [])]),
    );
    this._chatKeep = Boolean(chatKeep);
    this.keep = this._chatKeep && this.keepTiers.chat ? new Set([...this.baseKeep, ...this.keepTiers.chat]) : new Set(this.baseKeep);
    this.lex = lex; this.direct = direct;
    this.P = Object.assign({ lam: 0.5, mu: 2.0, direct: 8.0, direct_step: 3.0, snap_ratio: 0.1, comp2_pen: 2.5, comp_pen: 3.0, nn_pen: 1.0, n_full: 16, n_nn: 6, n_stem: 4, K: 5, snap_min: 30, beam_thr: -1.5, ctx_beta: 1.0, ctx_margin: 8.0, ctx_unk: 2.0, lm_mu: 0.3, lm_skel: 0.0, lm_margin: 4.0, lm_lam: 0.85, oov: 0.0, oov_conf: 0.0, conf_lp: -0.3, fmin: 0, gate_k: 0, gate_d: 1.0, gate_hm: 1.0, gen_max: 0, gen_pen: 0, ft_lam: 0.6, ft_unk: -1.5, ft_cmp: -1.5, ft_cmin: 500, ft_lex: 0.0, ft_off: 0.0, ft_gate: 0.0, ft_gap: 1.5 }, cfg.hybrid || {});
    if (this.P.alt_pen === undefined) this.P.alt_pen = 1.5;
    if (this.P.dfloor === undefined) this.P.dfloor = -1.5;
    this.rr = null; this.cx = null; this.lm = null; this.ft = null;
    this.ctxTable = null; this._nwp = null; this._glideIndex = null;
    this.suf = Array.isArray(cfg.suffixes) ? cfg.suffixes : Object.entries(cfg.suffixes || SUF_DEFAULT); this.JOIN = new Set(cfg.join || JOIN_DEFAULT);
    this.definitive = new Set(); this.cache = new Map(); this.fastCache = new Map(); this.sentenceCache = new Map(); this._cacheVersion = 0; this.stats = { beam: 0, words: 0 };
    this._loadLexHi = null;
    this._lexHiPromise = null;
  }
  /** Lazily load and memoize lex_hi.tsv on first lang === 'hi' request. */
  async ensureLexHi() {
    if (this.lex?.hi) return this.lex.hi;
    if (!this._loadLexHi) return null;
    if (!this._lexHiPromise) {
      this._lexHiPromise = Promise.resolve()
        .then(() => this._loadLexHi())
        .then((lexHi) => {
          if (this.lex) this.lex.hi = lexHi;
          return lexHi;
        })
        .catch((e) => {
          this._lexHiPromise = null;
          throw e;
        });
    }
    return this._lexHiPromise;
  }
  /** the frequency table named in config.hybrid.freq_tab, or null (older bundles, failed fetch): scoring then uses the lexicon */
  static _loadFreqTab(L, cfgo) {
    const n = cfgo.hybrid?.freq_tab; if (!n) return Promise.resolve(null);
    return Promise.resolve().then(() => L(n)).then((u) => new FreqTab(u)).catch(() => null);
  }
  /** loader(name) -> Uint8Array | string ; defaults to fetch(base + '/' + name) */
  static async create({ ort, gguf = null, backend = 'auto', wasmOpts = undefined, base = './model', loader, sessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all' }, quant = 'int8', useCtx = true, chatKeep = true, lex = null, cache = true, lexCacheVersion = null, lexCacheName = LEX_IDX_CACHE, cacheStorage = undefined }) {
    if (backend !== 'auto' && backend !== 'gguf' && backend !== 'onnx') {
      throw new Error(`Transliterator: invalid backend "${backend}" (use 'auto' | 'gguf' | 'onnx')`);
    }
    const resolveLazy = async (m) => (typeof m === 'function' ? await m() : (m && typeof m.then === 'function' ? await m : m));
    const L = loader || (async (n) => { const r = await fetch(`${base}/${n}`); if (!r.ok) throw new Error(n); return (n.endsWith('.onnx') || n.endsWith('.gguf') || n.endsWith('.bin') || n.endsWith('.clm1')) ? new Uint8Array(await r.arrayBuffer()) : await r.text(); });
    const S = (x) => (typeof x === 'string' ? x : new TextDecoder().decode(x)), J = (x) => JSON.parse(S(x));
    const wantGguf = backend === 'gguf' || (backend === 'auto' && (Boolean(gguf) || !ort));
    const allowFallback = backend === 'auto' && Boolean(ort);
    let useGguf = false;
    let resolvedGguf = null;
    let resolvedOrt = null;
    let vocab, cfg, lne, dne, primary;
    if (wantGguf) {
      try {
        resolvedGguf = gguf ? await resolveLazy(gguf) : await import('./js/gguf-session.js').catch(() => import('./gguf-session.js'));
        let modelB;
        [modelB, vocab, cfg, lne, dne] = await Promise.all([L('model.q8_0.gguf'), L('vocab.json'), L('config.json'), lex ? null : L('lex_ne.tsv'), L('direct_ne.tsv')]);
        primary = await resolvedGguf.GgufSeq2Seq.create(modelB, J(vocab), J(cfg), wasmOpts);
        useGguf = true;
      } catch (e) {
        if (!allowFallback) throw e;
        useGguf = false;
      }
    }
    if (!useGguf) {
      resolvedOrt = await resolveLazy(ort);
      let encB, decB;
      [encB, decB, vocab, cfg, lne, dne] = await Promise.all([L(`encoder.${quant}.onnx`), L(`decoder.${quant}.onnx`), L('vocab.json'), L('config.json'), lex ? null : L('lex_ne.tsv'), L('direct_ne.tsv')]);
      const enc = await resolvedOrt.InferenceSession.create(encB, sessionOptions), dec = await resolvedOrt.InferenceSession.create(decB, sessionOptions);
      primary = new Seq2Seq(resolvedOrt, enc, dec, J(vocab), J(cfg));
    }
    const direct = new Map(), definitive = new Set(); for (const l of S(dne).split('\n')) { const p = l.split('\t'); if (p.length >= 2) { const v = p.slice(1); if (v[0].startsWith('!')) { v[0] = v[0].slice(1); definitive.add(p[0]); } direct.set(p[0], v); } }   // '!' = definitive entry (Stage 2 never overrides it)
    const cfgo = J(cfg), members = [primary];
    for (const sub of cfgo.ensemble || []) {   // extra ensemble members live in <base>/<sub>/ (own vocab); score = mean log-prob
      if (useGguf) {
        const [mB, vB, cB] = await Promise.all([L(`${sub}/model.q8_0.gguf`), L(`${sub}/vocab.json`), L(`${sub}/config.json`)]);
        members.push(await resolvedGguf.GgufSeq2Seq.create(mB, J(vB), J(cB), wasmOpts));
      } else {
        const [eB, dB, vB, cB] = await Promise.all([L(`${sub}/encoder.${quant}.onnx`), L(`${sub}/decoder.${quant}.onnx`), L(`${sub}/vocab.json`), L(`${sub}/config.json`)]);
        members.push(new Seq2Seq(resolvedOrt, await resolvedOrt.InferenceSession.create(eB, sessionOptions), await resolvedOrt.InferenceSession.create(dB, sessionOptions), J(vB), J(cB)));
      }
    }
    const snapMin = cfgo.hybrid?.snap_min ?? 30;
    const lneStr = lex ? null : S(lne);
    const cacheVer = lexCacheVersion || base;
    const lexCacheKey = lneStr ? `https://tlm.local/lex-idx/v1/${encodeURIComponent(cacheVer)}/${snapMin}/${lneStr.length}` : null;
    const lexObj = lex || {
      ne: await loadOrBuildLexicon(lneStr, { snapMin, cacheKey: lexCacheKey, cache, cacheName: lexCacheName, cacheStorage }),
      hi: null,
    };
    const T = new Transliterator(resolvedOrt, members, cfgo, lexObj, direct, { chatKeep });
    T.backend = useGguf ? 'gguf' : 'onnx';
    T.definitive = definitive;
    T._loadLexHi = async () => new Lexicon(S(await L('lex_hi.tsv')), { index: false });
    if (cfgo.rerank) { T.rr = J(await L('rerank.json')); T.P.beam_thr = T.rr.beam_thr; }
    if (cfgo.ctx && useCtx) {
      if (useGguf) {
        const [cb, cv] = await Promise.all([L('ctx.q8_0.gguf'), L('ctx_vocab.txt')]);
        T.cx = await resolvedGguf.GgufCtxScorer.create(cb, S(cv).split('\n'), wasmOpts);
      } else {
        const [cb, cv] = await Promise.all([L(`ctx.${quant}.onnx`), L('ctx_vocab.txt')]);
        T.cx = new CtxScorer(resolvedOrt, await resolvedOrt.InferenceSession.create(cb, sessionOptions), S(cv).split('\n'));
      }
    }
    const clm1File = cfgo.lm_clm1 || (cfgo.lm_file && cfgo.lm_file.endsWith('.clm1') ? cfgo.lm_file : null);
    const tsvFile = cfgo.lm_file && !cfgo.lm_file.endsWith('.clm1') ? cfgo.lm_file : (clm1File ? clm1File.replace(/\.clm1$/i, '.tsv') : null);
    if (clm1File || tsvFile) {
      let lm = null;
      if (clm1File) {
        try {
          lm = new CompactLM(await L(clm1File));
        } catch (_) {
          // Corrupt or missing CLM1: evict any cached .clm1 entries and fall back cleanly to TSV
          if (cache && typeof caches !== 'undefined' && typeof caches.keys === 'function') {
            caches.keys().then((ks) => Promise.all(
              ks.filter((k) => k.startsWith('tlm-models-')).map((k) =>
                caches.open(k).then((c) => typeof c.keys === 'function'
                  ? c.keys().then((reqs) => Promise.all(
                    reqs.filter((req) => {
                      const u = typeof req === 'string' ? req : req?.url;
                      return u && u.endsWith(`/${clm1File}`);
                    }).map((req) => c.delete(req).catch(() => {})),
                  ))
                  : c.delete(`${base}/${clm1File}`).catch(() => {})),
              ),
            )).catch(() => {});
          }
          lm = null;
        }
      }
      if (!lm && tsvFile) {
        try {
          const raw = await L(tsvFile);
          if (isCLM1Bytes(raw)) {
            try { lm = new CompactLM(raw); } catch (_) { lm = null; }
          }
          if (!lm) {
            const txt = S(raw);
            const cacheKey = `https://tlm.local/clm1/v1/${encodeURIComponent(base)}/${encodeURIComponent(tsvFile)}/${txt.length}`;
            lm = await loadOrBuildCompactLM(txt, { cacheKey, cache });
          }
        } catch (_) { lm = null; }
      }
      T.lm = lm;
    }
    T.ft = await Transliterator._loadFreqTab(L, cfgo);
    return T;
  }

  // ------------------------------------------------------------ layer 2: neural primitives
  async _encode(word, lang) { const es = []; for (const m of this.members) es.push(await m.encode(word, lang)); es.word = word; return es; }
  _disposeEnc(es) { if (es) for (const e of es) if (e && typeof e.dispose === 'function') e.dispose(); }
  /** ensemble teacher-forced log P: mean over members, or Dual-Core Specialist PoE when base + specialist members are present */
  async _score(es, cands) {
    const n = this.members.length;
    if (n === 1) return this.members[0].score(es[0], cands);
    const outs = []; for (let i = 0; i < n; i++) outs.push(await this.members[i].score(es[i], cands));
    if (!this.dual) {
      return cands.map((_, j) => { let s = 0; for (const o of outs) { if (o[j] <= -1e8) return -1e9; s += o[j]; } return s / n; });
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
  async topkWord(word, lang = 'ne', K = 5) { const es = await this._encode(word, lang); try { return await this._beam(es, K); } finally { this._disposeEnc(es); } }

  // ------------------------------------------------------------ layer 1: lexicon + morphology candidates
  keepStemSplit(roman) {
    const rl = roman.toLowerCase().replace(/[^a-z0-9]/g, '');
    if (rl.length < 5 || this.direct.has(rl)) return null;
    const L = this.lex.ne;
    const topLex = L?.full.get(rkey(rl));
    if (topLex && topLex.length && (L.freq.get(topLex[0]) || 0) >= 500) return null;
    let best = null;
    for (const [sr, sd] of this.suf) {
      if (rl.endsWith(sr) && rl.length - sr.length >= 3) {
        const stemR = rl.slice(0, -sr.length);
        if (this.keep.has(stemR) && (this.chatKeep || !this.direct.has(stemR))) {
          if (!best || sr.length > best[0].length) best = [sr, stemR, sd];
        }
      }
    }
    return best ? [best[1], best[2]] : null;
  }
  lexCands(roman) {
    const P = this.P, L = this.lex.ne, out = new Map(), k = rkey(roman);
    const rl = roman.toLowerCase().replace(/[^a-z]/g, '');
    const keys = [k];
    if (rl.includes('gy') && k.includes('J')) keys.push(k.replaceAll('J', 'gy'));
    if (rl.endsWith('oo') && !rl.endsWith('ooo') && k.endsWith('u')) {
      for (const x of [...keys]) if (x.endsWith('u')) keys.push(x.slice(0, -1) + 'o');
    }
    if (rl.length >= 4 && rl.endsWith('am')) {
      const ka = rkey(rl.slice(0, -2) + 'aun');
      if (ka && !keys.includes(ka)) keys.push(ka);
      if (ka && ka.endsWith('n') && ka.length > 1 && !keys.includes(ka.slice(0, -1))) keys.push(ka.slice(0, -1));
    }
    if (rl.length >= 4 && rl.endsWith('em')) {
      for (const altK of [rkey(rl.slice(0, -2) + 'yaun'), rkey(rl.slice(0, -2) + 'en')]) {
        if (altK && !keys.includes(altK)) keys.push(altK);
      }
    }
    for (const kk of keys) {
      for (const w of (L.full.get(kk) || []).slice(0, P.n_full)) if (!out.has(w)) out.set(w, ['lex', L.freq.get(w)]);
      for (const w of (L.nn.get(nokey(kk)) || []).slice(0, P.n_nn)) if (!out.has(w)) out.set(w, ['lex_nn', L.freq.get(w)]);
    }
    if (rl.length >= 5 && rl.endsWith('nus')) {
      const nk = rkey(rl.slice(0, -3) + 'nuhos');
      if (nk) {
        const nhHits = (L.full.get(nk) || []).slice(0, P.n_full);
        for (const w of (L.nn.get(nokey(nk)) || []).slice(0, P.n_nn)) if (!nhHits.includes(w)) nhHits.push(w);
        for (const w of nhHits) {
          if (w.endsWith('नुहोस्')) {
            const cw = w.slice(0, -'नुहोस्'.length) + 'नुस्';
            if (!out.has(cw)) {
              const sf = L.freq.get(w);
              out.set(cw, ['lex', Math.max(L.freq.get(cw) || 0, sf)]);
            }
          }
        }
      }
    }
    const topLex = L.full.get(k);
    const topLexFreq = (topLex && topLex.length) ? (L.freq.get(topLex[0]) || 0) : 0;
    for (const [sr, sd] of this.suf) {
      if (rl.endsWith(sr) && rl.length - sr.length >= 2) {
        const sk = rkey(rl.slice(0, -sr.length)); if (!sk) continue;
        const stemR = rl.slice(0, -sr.length);
        const dirStems = this.direct.get(stemR) || [];
        const stems = [];
        for (const w of dirStems) if (!stems.includes(w)) stems.push(w);
        for (const w of (L.full.get(sk) || []).slice(0, P.n_stem)) if (!stems.includes(w)) stems.push(w);
        for (const w of (L.nn.get(nokey(sk)) || []).slice(0, 2)) if (!stems.includes(w)) stems.push(w);
        const promoteDirect = dirStems.length > 0 && stemR.length >= 3 && !this.direct.has(rl) && topLexFreq < 100;
        const srk = rkey(sr);
        for (const st of stems) {
          if (this.JOIN.has(st)) continue;
          if ((sd.startsWith('हरू') && (st.endsWith('हरू') || st.endsWith('हरु'))) || (st.endsWith(sd) && (!srk || !sk.endsWith(srk)))) continue;
          const w = st + sd;
          const dirIdx = promoteDirect ? dirStems.indexOf(st) : -1;
          if (dirIdx >= 0) {
            if (!out.has(w) || out.get(w)[0] !== 'direct') out.set(w, ['direct', dirIdx]);
          } else if (!out.has(w)) {
            const sf = L.freq.has(st) ? L.freq.get(st) : 500;
            out.set(w, ['comp', L.freq.has(w) ? Math.max(L.freq.get(w), sf) : sf]);
          }
        }
      }
    }
    const ks = this.keepStemSplit(roman);
    if (ks) out.set(ks[0] + ks[1], ['keep_comp', 0]);
    return out;
  }
  comp2Cands(roman) {
    const rl = roman.toLowerCase().replace(/[^a-z]/g, ''), L = this.lex.ne, out = new Map();
    if (rl.length < 9 || isEnglishComp2(rl)) return out;
    for (let i = 3; i < rl.length - 2; i++) {
      for (const x of (L.full.get(rkey(rl.slice(0, i))) || []).slice(0, 2)) for (const y of (L.full.get(rkey(rl.slice(i))) || []).slice(0, 2)) {
        if ([...x].length >= 2 && [...y].length >= 2 && !out.has(x + y) && fsmOk(x + y)) {
          const mf = Math.min(L.freq.get(x), L.freq.get(y));
          if (mf >= COMP2_MIN_FREQ) out.set(x + y, ['comp2', mf]);
        }
      }
    }
    return out;
  }
  canon(n, kind, w = '', lp = -99) {
    if (kind === 'keep_comp') return n;
    if (kind === 'direct') return n;   // s21: Pragya chandrabindu forms are canonical
    if (n === 'गरो') return 'गाह्रो';
    { const mr = /^(.*िरहे)(छ|छु|छौ|छौं|छौँ)$/u.exec(n); if (mr && /irahe(chh|x)/.test(w)) return mr[1] + 'को ' + mr[2]; }   // s14: lagirahechha -> लागिरहेको छ
    const wl = w.toLowerCase();
    if (wl === 'sorry' && n === 'सोरी') return 'सरी';
    if (n.includes('उन्छ')) n = n.replace(/उन्छ(ु|ौ|न्|िन्|स्|ौं|ौँ)?$/u, 'उँछ$1');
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
    return n;
  }
  _b(f) { const P = this.P; return f >= P.fmin ? P.lam * Math.log1p(f) + P.mu - (f <= P.gen_max ? P.gen_pen : 0) : P.oov; }
  _prior(w, kind, f, lang, lp = 0, rkW = null, hasStrongLex = false) {
    const P = this.P, L = this.lex[lang];
    if (kind === 'beam') return L && L.freq.has(w) && !(hasStrongLex && rkW != null && dkey(w) !== rkW) ? this._b(L.freq.get(w)) : P.oov + (lp >= P.conf_lp ? P.oov_conf : 0);
    if (kind === 'direct') return P.direct - P.direct_step * f + (lp < P.dfloor ? P.dfloor - lp : 0);   // s14: a curated direct entry cannot be sunk by an overconfident model
    if (kind === 'comp2') return this._b(f) - P.comp2_pen;
    if (kind === 'lex') return this._b(f);
    if (kind === 'lex_nn') return this._b(f) - P.nn_pen;
    if (kind === 'comp') return L && L.freq.has(w) ? this._b(L.freq.get(w)) : this._b(f) - P.comp_pen;
    if (kind === 'keep_comp') return P.direct;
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
  /** v11: score from the frequency table, or null when it does not apply */
  _ftScore(n, kind, f, lp, lang, mx) {
    if (!this.ft || lang !== 'ne' || kind === 'direct' || kind === 'keep_comp') return null;
    const lf = this.ft.logf(n), unseen = kind === 'comp' && f >= this.P.ft_cmin ? this.P.ft_cmp : this.P.ft_unk;
    return lp + this.P.ft_off + (lf !== null ? this.P.ft_lam * lf : unseen) + (this.lex.ne.freq.has(n) ? this.P.ft_lex : 0) - (mx != null ? this.P.ft_gate * Math.max(0, mx - lp - this.P.ft_gap) : 0);
  }
  _hand(n, kind, f, lp, lang, mx, bk, rkW = null, hasStrongLex = false, sent = false) {
    if (kind === 'keep_comp') return lp + this.P.direct;
    const ft = this._ftScore(n, kind, f, lp, lang, mx); if (ft !== null) return ft;
    const P = this.P; let pr = this._prior(n, kind, f, lang, lp, rkW, hasStrongLex);
    if (sent && kind === 'direct' && P.direct_sent != null) pr += P.direct_sent - P.direct;   // inside a sentence a curated entry leaves room for the context scorer
    if (lang !== 'ne') return lp + pr;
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
  async rankWord(roman, { lang = 'ne', topn = 5, alwaysBeam = false, sent = false, devanagariDigits = true } = {}) {
    if (lang === 'hi') await this.ensureLexHi();
    const rl = roman.toLowerCase();
    const w1 = normRoman(rl), w2 = normRoman2(rl);
    let w = w1, elongAlt = null;
    if (w2 !== w1 && lang === 'ne') {
      if ((this.direct.has(w2) && !this.direct.has(w1)) || (!this.direct.has(w1) && hasNonTrailingRun3(rl))) {
        w = w2; elongAlt = w1;
      } else {
        w = w1; elongAlt = w2;
      }
    }
    const ck = `${lang}|${alwaysBeam ? 1 : 0}|${sent ? 1 : 0}|${w}${elongAlt ? '|' + elongAlt : ''}`;
    if (lang === 'ne') {
      const sp = splitNepaliNumSuf(w);
      if (sp) {
        const [digits, suf] = sp;
        const prefix = devanagariDigits ? digits.replace(/\d/g, (d) => DEV_DIGITS[+d]) : digits;
        const mapped = NEPALI_NUM_SPLIT_MAP[suf];
        if (mapped) return [[prefix + mapped, 0, 'direct']];
        const sub = await this.rankWord(suf, { lang, topn, alwaysBeam, sent, devanagariDigits });
        return sub.map(([cand, sc, kind]) => [prefix + cand, sc, kind]);
      }
      if (NEPALI_NUM_WORD_RE.test(w) && !this.direct.has(w)) {
        return this.rankWord(altRoman(w), { lang, topn, alwaysBeam, sent, devanagariDigits });
      }
    }
    let res = this.cache.get(ck);
    if (!res) {
      const P = this.P, e = await this._encode(w, lang), pool = new Map();
      const activeAlts = [];
      try {
      const isCom = lang === 'ne' && this._capCommon(w), capOn = ENS.cap !== null && sent && lang === 'ne' && !isCom; e.cap = capOn; e.capv = capOn ? this._capVal(w) : null; e.swc = !sent && isCom;   // s38/s41 multi-word cap gate + single-word common protection
      if (lang === 'ne') {
        for (const [n, [kind, f]] of this.lexCands(w)) pool.set(n, [kind, f, kind === 'keep_comp' ? 0 : null]);
        (this.direct.get(w) || []).forEach((n, pos) => { if (pool.has(n)) { pool.get(n)[0] = 'direct'; pool.get(n)[1] = pos; } else pool.set(n, ['direct', pos, null]); });
        const names = [...pool.keys()].filter((n) => pool.get(n)[2] === null);
        if (names.length) (await this._score(e, names)).forEach((s, i) => { pool.get(names[i])[2] = s; });
      }
      // s14: informal-typing & elongation views: candidates from all views, lp = max(lp(w), lp(alt) - alt_pen)
      const altViews = [];
      if (lang === 'ne') {
        if (elongAlt && elongAlt !== w) altViews.push(elongAlt);
        const a = altRoman(w);
        if (a !== w && !(this.direct.has(w) && w.length >= 3 && TRAIL_VV_RE.test(w) && a === w.slice(0, -1))) {
          if (!altViews.includes(a)) altViews.push(a);
        }
      }
      if (altViews.length) {
        for (const av of altViews) {
          for (const [n, [kind, f]] of this.lexCands(av)) if (!pool.has(n)) pool.set(n, [kind, f, kind === 'keep_comp' ? 0 : null]);
          (this.direct.get(av) || []).forEach((n, pos) => {
            if (!pool.has(n)) pool.set(n, ['direct', pos, null]);
            else if (pos === 0 && pool.get(n)[0] !== 'direct') { pool.get(n)[0] = 'direct'; pool.get(n)[1] = pos; }
          });
        }
        const nul = [...pool.keys()].filter((n) => pool.get(n)[2] === null);
        if (nul.length) (await this._score(e, nul)).forEach((s, i) => { pool.get(nul[i])[2] = s; });
        let mxAlt = -1e9; for (const v of pool.values()) mxAlt = Math.max(mxAlt, v[2]);
        for (const av of altViews) {
          if (!pool.size || mxAlt < -P.alt_pen || this.direct.has(av)) {
            const ea = await this._encode(av, lang); ea.cap = capOn; ea.capv = e.capv; ea.swc = e.swc;
            activeAlts.push([av, ea]);
            const all = [...pool.keys()].filter((n) => pool.get(n)[0] !== 'keep_comp');
            if (all.length) (await this._score(ea, all)).forEach((s, i) => { const v = pool.get(all[i]); v[2] = Math.max(v[2], s - P.alt_pen); });
          }
        }
      }
      let mx = -1e9; for (const v of pool.values()) mx = Math.max(mx, v[2]);
      if (alwaysBeam || lang !== 'ne' || !pool.size || (!sent && pool.size < 3) || mx < ((sent && P.sh_beam != null) ? Math.max(P.beam_thr, P.sh_beam) : P.beam_thr)) {
        this.stats.beam++;
        if (lang === 'ne') {
          const c2 = [...this.comp2Cands(w)].filter(([n]) => !pool.has(n)); for (const [n, v] of c2) pool.set(n, [v[0], v[1], null]);
          if (c2.length) (await this._score(e, c2.map((x) => x[0]))).forEach((sc, i) => { pool.get(c2[i][0])[2] = sc; });
        }
        const addW = [];
        for (const [n, lp] of await this._beam(e, P.K)) { if (pool.has(n)) pool.get(n)[2] = activeAlts.length ? Math.max(pool.get(n)[2], lp) : lp; else if (fsmOk(n)) { pool.set(n, ['beam', 0, lp]); addW.push(n); } }
        for (const [, ea] of activeAlts) {
          const addA = [];
          for (const [n, lp] of await this._beam(ea, P.K)) { if (pool.has(n)) pool.get(n)[2] = Math.max(pool.get(n)[2], lp - P.alt_pen); else if (fsmOk(n)) { pool.set(n, ['beam', 0, lp - P.alt_pen]); addA.push(n); } }
          if (addA.length) (await this._score(e, addA)).forEach((s, i) => { const v = pool.get(addA[i]); v[2] = Math.max(v[2], s); });
          if (addW.length) (await this._score(ea, addW)).forEach((s, i) => { const v = pool.get(addW[i]); v[2] = Math.max(v[2], s - P.alt_pen); });
        }
      }
      } finally { this._disposeEnc(e); for (const [, ea] of activeAlts) this._disposeEnc(ea); }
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
          let sc = this._hand(n, kind, fEff, lp, lang, gmx, lang === 'ne' ? gbk : null, rkW, hasStrongLex, sent);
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
  /** IME chips: ranked words only */
  async candidates(word, { lang = 'ne', n = 5 } = {}) { return (await this.rankWord(word, { lang, topn: n })).map((x) => x[0]); }
  async suggest(prefix, lang = 'ne', k = 3) { return this.candidates(prefix, { lang, n: k }); }

  _getNwp() {
    if (!this._nwp || this._nwp.lm !== this.lm || this._nwp.ctxTable !== this.ctxTable) {
      const neLex = this.lex?.ne || this.lex || null;
      this._nwp = new NextWordPredictor({ lex: neLex, lexFreq: neLex ? neLex.freq : null, lm: this.lm, ctxTable: this.ctxTable });
    }
    return this._nwp;
  }

  /** Context-aware single-word candidate ranking with optional left/right context.
   *  Uncontextualized calls return base candidates unchanged. */
  async rankWordWithContext(roman, { leftContext = [], rightContext = null, lang = 'ne', topn = 5, sent = null } = {}) {
    if (!roman || !/[A-Za-z]/.test(roman)) return [[roman, 0, 'pass']];
    const hasCtx = (Array.isArray(leftContext) ? leftContext.length > 0 : Boolean(leftContext && String(leftContext).trim())) || Boolean(rightContext && String(rightContext).trim());
    const effSent = sent === null ? hasCtx : Boolean(sent);
    const base = await this.rankWord(roman, { lang, topn: Math.max(topn, 8), sent: effSent });
    if (!hasCtx || lang !== 'ne' || base.length < 2) return base.slice(0, topn);
    const pairs = base.map(([w, s]) => [w, s]);
    const kindMap = new Map(base.map(([w, , k]) => [w, k]));
    const reranked = rerankCandidates(pairs, leftContext, rightContext, {
      roman,
      lm: this.lm,
      ctxTable: this.ctxTable,
    });
    return reranked.slice(0, topn).map(([w, s]) => [w, s, kindMap.get(w) || 'ctx']);
  }

  /** Up to `n` Devanagari candidates disambiguated by optional left and right context. */
  async suggestWithContext(roman, { leftContext = [], rightContext = null, lang = 'ne', n = 5 } = {}) {
    return (await this.rankWordWithContext(roman, { leftContext, rightContext, lang, topn: n })).map((x) => x[0]);
  }

  /** Multi-word IME transliteration with left-context + 1-word retrospective re-ranking on commit. */
  async imeTransliterate(text, { lang = 'ne', devanagariDigits = false } = {}) {
    const toks = this._expandTokens(text.match(TOKEN_RE) || []);
    const enIdx = this._englishClauseIndices(toks);
    const out = [...toks];
    const lm = lang === 'ne' ? this.lm : null;
    const leftCtx = [];
    let lastWord = null; // { idx, roman, prevLeft, baseCands }

    for (let i = 0; i < toks.length; i++) {
      const tok = toks[i];
      if (/^\s+$/.test(tok)) {
        if (tok.includes('\n')) {
          leftCtx.length = 0;
          lastWord = null;
        }
        continue;
      }
      if (!enIdx.has(i) && this.isWord(tok)) {
        if (lang === 'ne') {
          const base = (await this.rankWord(tok, { lang, topn: 8, sent: leftCtx.length > 0 })).map(([w, s]) => [w, s]);
          let curRanked = rerankCandidates(base, leftCtx, null, { roman: tok, lm, ctxTable: this.ctxTable });
          let curWord = curRanked.length ? curRanked[0][0] : tok;
          if (lastWord !== null) {
            const pReranked = rerankCandidates(lastWord.baseCands, lastWord.prevLeft, curWord, {
              roman: lastWord.roman,
              lm,
              ctxTable: this.ctxTable,
            });
            if (pReranked.length && pReranked[0][0] !== out[lastWord.idx]) {
              const newPrev = pReranked[0][0];
              out[lastWord.idx] = newPrev;
              if (leftCtx.length) leftCtx[leftCtx.length - 1] = newPrev;
              curRanked = rerankCandidates(base, leftCtx, null, { roman: tok, lm, ctxTable: this.ctxTable });
              curWord = curRanked.length ? curRanked[0][0] : tok;
            }
          }
          out[i] = curWord;
          const prevLeftSnap = leftCtx.slice(-4);
          leftCtx.push(curWord);
          lastWord = { idx: i, roman: tok, prevLeft: prevLeftSnap, baseCands: base };
        } else {
          const r = await this.rankWord(tok, { lang, topn: 1, sent: leftCtx.length > 0 });
          out[i] = r.length ? r[0][0] : tok;
          lastWord = null;
        }
      } else if (devanagariDigits && /^\d+(?:[.,]\d+)*$/.test(tok) && lang === 'ne') {
        const dOut = tok.replace(/\d/g, (d) => DEV_DIGITS[+d]);
        out[i] = dOut;
        leftCtx.push(dOut);
        lastWord = null;
      } else if (tok === '.') {
        const nxt = i + 1 < toks.length ? toks[i + 1] : '';
        let prev = '';
        for (let j = i - 1; j >= 0; j--) {
          if (out[j].includes('\n')) break;
          if (!/^\s+$/.test(out[j])) { prev = out[j]; break; }
        }
        if ((nxt === '' || /^\s+$/.test(nxt)) && prev && DEVL.test(prev.slice(-1))) {
          out[i] = '।';
          leftCtx.length = 0;
          lastWord = null;
        }
      } else if (tok === '।' || tok === '?' || tok === '!' || tok === ',' || tok === ';' || tok === ':' || tok === '—') {
        leftCtx.length = 0;
        lastWord = null;
      } else if (DEVL.test(tok) || /^\d+(?:[.,]\d+)*$/.test(tok)) {
        leftCtx.push(tok);
        lastWord = null;
      } else {
        lastWord = null;
      }
    }
    return out.join('');
  }

  /** Top-`limit` Nepali spacebar next-word predictions for the given left context. */
  predictNext(leftContext = [], limitOrOpts = 3) {
    const limit = typeof limitOrOpts === 'number' ? limitOrOpts : (limitOrOpts?.limit ?? 3);
    return this._getNwp().predictNext(leftContext, limit);
  }

  _getGlideIndex(layout = null) {
    const neLex = this.lex?.ne || this.lex || null;
    if (layout) return new GlideIndex(neLex, this.direct, { layout });
    if (!this._glideIndex) this._glideIndex = new GlideIndex(neLex, this.direct);
    return this._glideIndex;
  }

  _lexHitPrior(roman) {
    const rl = String(roman || '').toLowerCase();
    if (!rl) return [false, 0];
    if (this.direct && this.direct.has(rl)) return [true, 2.5];
    if (this.keepsLatin(rl)) return [true, 1.5];
    const rk = rkey(rl);
    if (!rk) return [false, 0];
    const lex = this.lex?.ne || this.lex;
    if (!lex) return [false, 0];
    const fullHits = lex.full.get(rk);
    if (fullHits && fullHits.length) {
      const f = lex.freq.get(fullHits[0]) || 1;
      return [true, 0.20 * Math.log1p(f)];
    }
    const nnHits = typeof lex.nnGet === 'function'
      ? lex.nnGet(rk, 1)
      : (lex.nn && typeof lex.nn.get === 'function' ? lex.nn.get(nokey(rk)) : null);
    if (nnHits && nnHits.length) {
      const f = lex.freq.get(nnHits[0]) || 1;
      return [true, 0.15 * Math.log1p(f)];
    }
    const n = rl.length;
    if (n >= 4) {
      const start = Math.max(2, n - 12);
      for (let k = start; k < n - 1; k++) {
        const suf = rl.slice(k);
        if (Object.prototype.hasOwnProperty.call(SUF_DEFAULT, suf)) {
          const stemRk = rkey(rl.slice(0, k));
          if (stemRk) {
            const sh = lex.full.get(stemRk);
            if (sh && sh.length) {
              const f = lex.freq.get(sh[0]) || 1;
              return [true, 0.12 * Math.log1p(f)];
            }
          }
        }
      }
    }
    return [false, 0];
  }

  /** Decode a 2D QWERTY tap sequence into ranked `[word, score]` Devanagari candidates.
   *  Strict zero-regression guardrail: exact key-center taps delegate directly to standard transliteration. */
  async spatialDecode(
    taps,
    {
      leftContext = [],
      rightContext = null,
      limit = 5,
      normalized = false,
      sigmaX = 0.55,
      sigmaY = 0.65,
      layout = null,
      lang = 'ne',
      spatialWeight = 1.8,
      maxEval = 7,
    } = {},
  ) {
    if (!taps || !taps.length) return [];
    const lay = layout || DEFAULT_LAYOUT;
    const kLim = Math.max(1, Math.trunc(limit));
    const [isClean, s0] = lay.isCleanTapSequence(taps, { normalized });
    if (!s0) return [];

    const hasCtx = (Array.isArray(leftContext) ? leftContext.length > 0 : Boolean(leftContext && String(leftContext).trim()))
      || Boolean(rightContext && String(rightContext).trim());

    if (isClean) {
      if (!this.isWord(s0)) return [[s0, 0.0]];
      const base = await this.rankWordWithContext(s0, { leftContext, rightContext, lang, topn: kLim });
      return base.map(([w, s]) => [w, s]);
    }

    const [, maxD] = lay.nearestString(taps, { normalized, sigmaX, sigmaY });
    if (!this.isWord(s0) && maxD <= 0.42) return [[s0, 0.0]];

    const hyps = spatialKeyHypotheses(taps, {
      layout: lay,
      normalized,
      sigmaX,
      sigmaY,
      maxKeysPerTap: 3,
      maxDist: 1.65,
      beamWidth: 32,
      maxHypotheses: 28,
      minRelLp: -6.5,
    });
    if (!hyps.length) return [];

    const selected = [[s0, 0.0]];
    const lexAlts = [];
    for (const [hStr, hLp] of hyps) {
      if (hStr === s0) continue;
      const [hit, prior] = this._lexHitPrior(hStr);
      if (hit) lexAlts.push([hLp + prior, hStr, hLp]);
    }
    lexAlts.sort((a, b) => (b[0] - a[0]) || (a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0));
    for (const [, hStr, hLp] of lexAlts.slice(0, Math.max(0, maxEval - 1))) {
      selected.push([hStr, hLp]);
    }

    const bestByWord = new Map();
    for (const [hStr, hLp] of selected) {
      if (!this.isWord(hStr)) {
        const sc = 6.0 + spatialWeight * hLp;
        const prev = bestByWord.get(hStr);
        if (!prev || sc > prev[0]) bestByWord.set(hStr, [sc, hStr]);
        continue;
      }
      const cands = await this.rankWord(hStr, { lang, topn: Math.max(kLim, 6), sent: hasCtx });
      for (const [candW, hSc] of cands) {
        const sc = Number(hSc) + spatialWeight * hLp;
        const prev = bestByWord.get(candW);
        if (!prev || sc > prev[0]) bestByWord.set(candW, [sc, hStr]);
      }
    }

    const merged = [...bestByWord.entries()]
      .map(([w, [sc]]) => [w, sc])
      .sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    if (!merged.length) return [[s0, 0.0]];

    if (hasCtx && lang === 'ne' && merged.length >= 2) {
      const topRoman = bestByWord.get(merged[0][0])[1];
      const reranked = rerankCandidates(merged.slice(0, Math.max(kLim, 8)), leftContext, rightContext, {
        roman: topRoman,
        lm: this.lm,
        ctxTable: this.ctxTable,
      });
      return reranked.slice(0, kLim);
    }
    return merged.slice(0, kLim);
  }

  /** Return up to `limit` Devanagari candidates for a 2D QWERTY tap sequence. */
  async spatialSuggest(taps, opts = {}) {
    return (await this.spatialDecode(taps, opts)).map(([w]) => w);
  }

  /** Decode a 2D QWERTY glide/swipe polyline into ranked `[word, score]` Devanagari candidates. */
  async glideDecode(
    path,
    {
      leftContext = [],
      rightContext = null,
      limit = 5,
      normalized = false,
      layout = null,
      lang = 'ne',
    } = {},
  ) {
    if (!path || !path.length) return [];
    const kLim = Math.max(1, Math.trunc(limit));
    if (path.length === 1) {
      return this.spatialDecode(path, { leftContext, rightContext, limit: kLim, normalized, layout, lang });
    }
    const idx = this._getGlideIndex(layout);
    const raw = idx.decodePath(path, { normalized, limit: Math.max(kLim, 8) });
    if (!raw.length) return [];

    const hasCtx = (Array.isArray(leftContext) ? leftContext.length > 0 : Boolean(leftContext && String(leftContext).trim()))
      || Boolean(rightContext && String(rightContext).trim());
    if (!hasCtx || lang !== 'ne') {
      return raw.slice(0, kLim).map(([w, sc]) => [w, sc]);
    }

    const neLex = this.lex?.ne || this.lex;
    const byWord = new Map(raw.map(([w, sc]) => [w, sc]));
    const topRoman = raw[0][2];
    if (neLex) {
      for (const [wTop, scTop, rom] of raw.slice(0, 2)) {
        const rk = rkey(rom);
        if (!rk) continue;
        const siblings = neLex.full.get(rk);
        if (!siblings || !siblings.length) continue;
        const topF = Math.max(1, neLex.freq.get(wTop) || 1);
        for (const sib of siblings.slice(0, 4)) {
          if (byWord.has(sib)) continue;
          const sf = neLex.freq.get(sib) || 0;
          if (sf >= Math.max(20, Math.floor(topF / 40))) {
            byWord.set(sib, scTop - 0.35 + 0.15 * (Math.log1p(sf) - Math.log1p(topF)));
          }
        }
      }
    }
    const cands = [...byWord.entries()]
      .sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
      .slice(0, Math.max(kLim, 10));
    const reranked = rerankCandidates(cands, leftContext, rightContext, {
      roman: topRoman,
      lm: this.lm,
      ctxTable: this.ctxTable,
    });
    return reranked.slice(0, kLim);
  }

  /** Return up to `limit` Devanagari candidates for a 2D QWERTY glide/swipe polyline. */
  async glideSuggest(path, opts = {}) {
    return (await this.glideDecode(path, opts)).map(([w]) => w);
  }

  get chatKeep() { return this._chatKeep; }
  set chatKeep(enabled) { this.setChatKeep(enabled); }
  setChatKeep(enabled) {
    const next = Boolean(enabled);
    if (next !== this._chatKeep) {
      this._chatKeep = next;
      this.keep = this._chatKeep && this.keepTiers.chat ? new Set([...this.baseKeep, ...this.keepTiers.chat]) : new Set(this.baseKeep);
      this.cache.clear();
      this._cacheVersion++;
      if (this.sentenceCache) this.sentenceCache.clear();
    }
    return this;
  }
  _inKeepNorm(k) {
    if (!k) return false;
    if (this.keep.has(k)) return true;
    const n1 = normRoman(k);
    if (n1 !== k) {
      if (this.keep.has(n1)) return true;
      const n2 = normRoman2(k);
      if (n2 !== n1 && this.keep.has(n2)) return true;
    }
    return false;
  }
  keepsLatin(t) {
    const k = t.replaceAll('\u2019', "'").toLowerCase().replace(/'+$/, '');
    if (this._inKeepNorm(k)) return true;
    if (k.includes('-')) {
      if (this._inKeepNorm(k.replaceAll('-', ''))) return true;
    }
    if (k.includes("'") && EN_CONTRACTION_RE.test(k)) return true;
    if (t.length >= 2 && t === t.toUpperCase() && /[A-Z]/.test(t)) {
      if (this.direct && this.direct.has(k)) return false;
      return k.length <= 4 || !/[aeiou]/.test(k);
    }
    return false;
  }

  _expandTokens(toks) {
    const out = [];
    for (const t of toks) {
      if (t.includes('-') && HYPHEN_WORD_RE.test(t) && !this.keepsLatin(t)) {
        const parts = t.split('-');
        for (let j = 0; j < parts.length; j++) {
          if (j > 0) out.push('-');
          out.push(parts[j]);
        }
      } else {
        out.push(t);
      }
    }
    return out;
  }

  isWord(t) {
    if (!/^(?:[0-9]+(?=[A-Za-z])|[A-Za-z])[A-Za-z0-9_'\u2019]*$/.test(t)) return false;
    const norm = t.replaceAll('\u2019', "'");
    if (this.keepsLatin(t)) return false;
    if (/\d/.test(norm) && !((NEPALI_6_RE.test(norm) && !NEPALI_6_EXCL.has(norm.toLowerCase())) || isNepaliNumSuf(norm) || this.keepStemSplit(t) !== null)) return false;
    return true;
  }

  // Greedy decoding is independent of surrounding words. Cache empty beams as null
  // so the fallback preserves the current input's original casing.
  async _fastWord(token, lang, fallback = token) {
    if (lang === 'hi') await this.ensureLexHi();
    const word = token.toLowerCase(), key = lang + '|' + word;
    let result = this.fastCache.get(key);
    if (result === undefined) {
      const es = await this._encode(word, lang);
      let b;
      try { b = await this._beam(es, 1); } finally { this._disposeEnc(es); }
      result = this._pick(b);
      this.fastCache.set(key, result);
      if (this.fastCache.size > 4000) this.fastCache.delete(this.fastCache.keys().next().value);
    }
    return result ?? fallback;
  }

  // ------------------------------------------------------------ layer 3: sentence
  _hasTwoWords(text) {
    const toks = this._expandTokens(text.match(TOKEN_RE) || []);
    let count = 0;
    for (const t of toks) {
      if ((this.isWord(t) || (this.ft && /^[0-9A-Za-z]/.test(t))) && ++count >= 2) return true;
    }
    return false;
  }
  _splitSentences(text, { byakaran }) {
    if (!text) return [];
    const wordChar = /[A-Za-z0-9_'\u2019]/;
    const rawChunks = [];
    let start = 0, m;
    SENT_SPLIT_RE.lastIndex = 0;
    while ((m = SENT_SPLIT_RE.exec(text)) !== null) {
      if (m[1]) continue; // URL or email: keep intact
      const end = m.index + m[0].length;
      if (m[2]) {
        // Guard '। .' where '.' sees '।' (which is in DEVA) and also converts to '।'
        if (m[2] === '।') {
          let p = end;
          while (p < text.length && text[p] !== '\n' && /\s/.test(text[p])) p++;
          if (p < text.length && text[p] === '.' && (p + 1 === text.length || /\s/.test(text[p + 1]))) continue;
        }
        rawChunks.push(text.slice(start, end));
        start = end;
      } else if (m[3]) {
        // Sentence-ending '.' only when followed by whitespace or EOF and preceded by Devanagari or a transliterable word
        if (end < text.length && !/\s/.test(text[end])) continue;
        let p = m.index - 1;
        while (p >= start && text[p] !== '\n' && /\s/.test(text[p])) p--;
        if (p < start) continue;
        let canSplit = false;
        if (DEVL.test(text[p])) {
          canSplit = true;
        } else if (wordChar.test(text[p])) {
          let wStart = p;
          while (wStart > start && wordChar.test(text[wStart - 1])) wStart--;
          if (wStart === 0 || (text[wStart - 1] !== '#' && text[wStart - 1] !== '@')) {
            const w = text.slice(wStart, p + 1);
            if (this.isWord(w)) canSplit = true;
          }
        }
        if (canSplit) {
          rawChunks.push(text.slice(start, end));
          start = end;
        }
      } else if (m[4]) {
        // Whitespace run containing '\n': keep entire \s+ token intact
        if (byakaran) {
          let p = m.index - 1;
          while (p >= start && /\s/.test(text[p])) p--;
          let block = false;
          if (p >= start && wordChar.test(text[p])) {
            let wStart = p;
            while (wStart > start && wordChar.test(text[wStart - 1])) wStart--;
            const prevW = text.slice(wStart, p + 1);
            if (NL_LOOKAHEAD_PREV_RE.test(prevW)) block = true;
          }
          if (!block && end < text.length && wordChar.test(text[end])) {
            let wEnd = end;
            while (wEnd < text.length && wordChar.test(text[wEnd])) wEnd++;
            const nextW = text.slice(end, wEnd);
            if (NL_LOOKAHEAD_NEXT_RE.test(nextW)) block = true;
          }
          if (block) continue;
        }
        rawChunks.push(text.slice(start, end));
        start = end;
      }
    }
    if (start < text.length) rawChunks.push(text.slice(start));
    return rawChunks;
  }
  _englishClauseIndices(toks) {
    const preserved = new Set();
    const span = [];
    const flush = () => {
      const n = span.length;
      if (n < 2) { span.length = 0; return; }
      let condA = false, funcCnt = 0, sigCnt = 0;
      const distinctSig = new Set();
      for (let j = 0; j < n; j++) {
        const item = span[j];
        if (item.isC && ((j > 0 && span[j - 1].isSig) || (j + 1 < n && span[j + 1].isSig))) condA = true;
        if (item.isF) funcCnt++;
        if (item.isSig) { sigCnt++; distinctSig.add(item.key); }
      }
      const condB = funcCnt >= 1 && distinctSig.size >= 2 && sigCnt * 5 >= n * 2;
      if (condA || condB) {
        for (let j = 0; j < n; j++) preserved.add(span[j].idx);
      }
      span.length = 0;
    };
    for (let i = 0; i < toks.length; i++) {
      const t = toks[i];
      if (t.includes('\n') || t.includes('\r') || t === '.' || t === '?' || t === '!' || t === '।' || t === '॥' || DEVA.test(t)) {
        flush();
        continue;
      }
      if (!EN_CLAUSE_WORD_RE.test(t)) continue;
      const key = t.replaceAll('\u2019', "'").toLowerCase().replace(/'+$/, '');
      if (!key) continue;
      if (EN_CLAUSE_VETO.has(key)) { flush(); continue; }
      const isC = key.includes("'") && EN_CONTRACTION_RE.test(key);
      const isF = EN_CLAUSE_FUNC.has(key);
      let isK = this.keep.has(key);
      if (!isK && key.includes('-')) {
        const stripped = key.replaceAll('-', '');
        if (stripped && this.keep.has(stripped)) isK = true;
      }
      span.push({ idx: i, key, isC, isF, isSig: isF || isK || isC });
    }
    flush();
    return preserved;
  }

  async _analyzeUnit(text, { lang, mode, sent, devanagariDigits = true }) {
    if (lang === 'hi') await this.ensureLexHi();
    const toks = this._expandTokens(text.match(TOKEN_RE) || []), segs = [], ranked = new Map();
    const enIdx = this._englishClauseIndices(toks);
    let wordCount = 0;
    for (let i = 0; i < toks.length; i++) {
      const t = toks[i];
      if (!enIdx.has(i) && this.isWord(t)) {
        let alts, out;
        if (mode === 'fast') {
          const sp = lang === 'ne' ? splitNepaliNumSuf(t.toLowerCase()) : null;
          if (sp) {
            const [digits, suf] = sp;
            const prefix = devanagariDigits ? digits.replace(/\d/g, (d) => DEV_DIGITS[+d]) : digits;
            const mapped = NEPALI_NUM_SPLIT_MAP[suf];
            if (mapped) { out = prefix + mapped; }
            else { out = prefix + await this._fastWord(suf, lang, suf); }
            alts = [out];
          } else {
            out = await this._fastWord(t, lang, t);
            alts = [out];
          }
        }
        else { const r = await this.rankWord(t, { lang, topn: 5, sent, devanagariDigits }); ranked.set(segs.length, r); out = this._pick(r) || t; alts = r.map((x) => x[0]); if (!alts.includes(out)) alts.unshift(out); alts = [out, ...alts.filter((a) => a !== out)]; }
        wordCount++;
        this.stats.words++;
        segs.push({ src: t, out, word: true, alts, low: mode !== 'fast' && !this.lex[lang]?.freq.has(out) });
      } else if (/^\d+(?:[.,]\d+)*$/.test(t) && lang === 'ne' && devanagariDigits) segs.push({ src: t, out: t.replace(/\d/g, (d) => DEV_DIGITS[+d]), word: false });
      else if (t === '.') {
        const nxt = i + 1 < toks.length ? toks[i + 1] : ''; let prev = ''; for (let j = segs.length - 1; j >= 0; j--) { if (segs[j].out.includes('\n')) break; if (!/^\s+$/.test(segs[j].out)) { prev = segs[j].out; break; } }
        segs.push({ src: t, out: (nxt === '' || /^\s+$/.test(nxt)) && prev && DEVL.test(prev.slice(-1)) && !isNepaliAbbrev(prevNonWsRun(segs)) ? '।' : t, word: false });
      } else segs.push({ src: t, out: t, word: false });
    }
    if (mode !== 'byakaran' || lang !== 'ne') return { res: segs, wordCount };
    if (this.cx && ranked.size && (sent || !this.ft)) { this._lmAdjust(segs, ranked); await this._ctx(segs, ranked); }
    this._agree(segs);
    return { res: this._join(segs, false).res, wordCount };
  }
  /** per-token analysis for UIs: [{src,out,word,alts,low}] (vibhakti already joined in byakaran mode) */
  async analyze(text, { lang = 'ne', mode = 'byakaran', devanagariDigits = true } = {}) {
    if (!text) return [];
    const byakaran = mode === 'byakaran' && lang === 'ne';
    const sent = mode !== 'fast' && this._hasTwoWords(text);
    const scache = this.sentenceCache;
    if (!scache) return (await this._analyzeUnit(text, { lang, mode, sent, devanagariDigits })).res;
    const units = this._splitSentences(text, { byakaran });
    const out = [];
    const modelFlags = (this.cx ? 1 : 0) | (this.lm ? 2 : 0) | (this.ft ? 4 : 0);
    const ver = this._cacheVersion;
    const keyPrefix = `${ver}:${modelFlags}\0${lang}\0${mode}\0${sent ? 1 : 0}\0${this._chatKeep ? 1 : 0}\0${devanagariDigits ? 1 : 0}\0`;

    for (let u = 0; u < units.length; u++) {
      const unit = units[u];
      const key = `${keyPrefix}${unit}`;
      const hit = scache.get(key);
      if (hit !== undefined) {
        // Refresh LRU position
        scache.delete(key);
        scache.set(key, hit);
        this.stats.words += hit.wordCount;
        const segs = hit.segs;
        for (let i = 0; i < segs.length; i++) {
          const g = segs[i];
          out.push(g.alts ? { ...g, alts: [...g.alts] } : { ...g });
        }
        continue;
      }
      const { res, wordCount } = await this._analyzeUnit(unit, { lang, mode, sent, devanagariDigits });
      // Safety net: if a candidate '.' split did not convert to '।', merge with next unit and evaluate uncached.
      if (byakaran && u + 1 < units.length && unit.endsWith('.') && res.length && res[res.length - 1].src === '.' && res[res.length - 1].out !== '।') {
        const merged = unit + units[++u];
        this.stats.words -= wordCount;
        const mres = await this._analyzeUnit(merged, { lang, mode, sent, devanagariDigits });
        for (let i = 0; i < mres.res.length; i++) out.push(mres.res[i]);
        continue;
      }
      if (this._cacheVersion === ver) {
        scache.set(key, { segs: res, wordCount });
        if (scache.size > SENTENCE_CACHE_MAX) {
          scache.delete(scache.keys().next().value);
        }
      }
      for (let i = 0; i < res.length; i++) {
        const g = res[i];
        out.push(g.alts ? { ...g, alts: [...g.alts] } : { ...g });
      }
    }
    return out;
  }
  /** Padayog / Padabiyog joining; track=true also returns where[i] (segment -> joined piece) and head[k] (first segment of piece k) */
  _join(segs, track) {
    const res = [], where = new Map(), head = new Map();
    for (let i = 0; i < segs.length; i++) {
      const g = segs[i], n = res.length;
      if (g.word && HON.has(g.out) && n >= 2 && res[n - 1].out === ' ' && !this.JOIN.has(res[n - 2].out) && (res[n - 2].out.endsWith('नु') || (PAR.has(g.out) && /(्न|ान|उन)$/.test(res[n - 2].out)))) {
        res.pop(); const p = res[res.length - 1]; if (!p.out.endsWith('नु')) p.out += 'ु'; p.out += g.out; p.src += ' ' + g.src; p.alts = [p.out]; where.set(i, res.length - 1);
      } else if (g.word && SAK_RE.test(g.out) && n >= 2 && res[n - 1].out === ' ' && /[िी]$/.test(res[n - 2].out) && res[n - 2].out.length >= 4 && !PARTICLES.has(res[n - 2].out)) {   // s14: थाकि सकेको -> थाकिसकेको
        res.pop(); const p = res[res.length - 1]; p.out = p.out.replace(/ी$/, 'ि') + g.out; p.src += ' ' + g.src; p.alts = [p.out]; where.set(i, res.length - 1);
      } else if (g.word && this.JOIN.has(g.out) && n >= 2 && /^\s+$/.test(res[n - 1].out) && res[n - 1].out.length === 1 && DEVL.test(res[n - 2].out.slice(-1)) && !this.JOIN.has(res[n - 2].out)) {
        let nxt = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nxt = segs[j].out; break; }
        const prev = res[n - 2].out;
        if ((g.out === 'को' && PRONOUN.has(prev) && WHO_NEXT.has(nxt))
            || (g.out === 'सँग' && (prev === 'राम्रो' || prev === 'नराम्रो'))
            || (g.out === 'सँगै' && (SANGAI_NOT.some((x) => prev.endsWith(x)) || PARTICLES.has(prev)))
            || (g.out === 'तिर' && POSS.has(prev))
            || (g.out === 'प्रति' && (PRATI_NOT.has(prev) || prev.endsWith('एको') || prev.endsWith('एका') || prev.endsWith('एकी') || PARTICLES.has(prev)))
            || (g.out === 'भन्दा' && (PARTICLES.has(prev) || BHANDA_NOT.has(prev) || prev.endsWith('एर')))
            || (g.out === 'मा' && (PARTICLES.has(prev) || MA_JOIN_NOT.some((x) => prev.endsWith(x))))) { res.push(g); where.set(i, res.length - 1); head.set(res.length - 1, i); }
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
    let start = 0, local = new Map();
    for (let i = 0; i < segs.length; i++) {
      if (ranked.has(i)) local.set(i - start, ranked.get(i));
      const { word, out } = segs[i];
      if (!word && (out === '।' || out === '?' || out === '!')) {
        if (local.size) await this._ctxSentence(segs.slice(start, i + 1), local);
        start = i + 1;
        local = new Map();
      }
    }
    if (local.size) await this._ctxSentence(segs.slice(start), local);
  }
  async _ctxSentence(segs, ranked) {
    const P = this.P, V = this.cx.vocab;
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
        this._agree(clone);
        const jn = this._join(clone, true);
        const seq = this._ctxSeq(jn.res);
        cached = { clone, res: jn.res, where: jn.where, head: jn.head, ids: seq.ids, sid: seq.sid, pos: seq.pos };
      }
      let { clone, res, where, head, ids, sid, pos } = cached;
      let own = clone[i].out;
      if (this.JOIN.has(own)) {
        const tmp = clone.map((g) => ({ ...g, alts: g.alts ? [...g.alts] : g.alts }));
        const nonJoin = cs.find(([c]) => !this.JOIN.has(c));
        if (nonJoin) tmp[i].out = nonJoin[0];
        const jn = this._join(tmp, true);
        const seq = this._ctxSeq(jn.res);
        res = jn.res; where = jn.where; head = jn.head; ids = seq.ids; sid = seq.sid; pos = seq.pos; own = tmp[i].out;
      }
      const k = where.get(i);
      if (head.get(k) !== i) continue;
      const suffix = res[k].out.startsWith(own) ? res[k].out.slice(own.length) : '';
      if (!pos.has(k)) continue;
      const p = pos.get(k), win = [];
      for (let o = -5; o <= 5; o++) { const q = p + o; win.push(o === 0 ? 2 : (q >= 0 && q < ids.length && sid[q] === sid[p] ? ids[q] : 0)); }
      const cid = cs.map(([c]) => (V.has(c + suffix) ? V.get(c + suffix) : 1)), known = cid.map((x, j) => (x !== 1 ? j : -1)).filter((j) => j >= 0);
      if (!known.length) continue;
      const lg = await this.cx.score(win, cid), mx = Math.max(...known.map((j) => lg[j])), z = mx + Math.log(known.reduce((a, j) => a + Math.exp(lg[j] - mx), 0));
      const lp = cid.map((x, j) => (x !== 1 ? lg[j] - z : null)), floor = Math.max(...lp.filter((x) => x !== null)) - P.ctx_unk;
      const sc = cs.map(([, s], j) => s + P.ctx_beta * (lp[j] !== null ? lp[j] : floor));
      let b = 0; for (let j = 1; j < cs.length; j++) if (sc[j] > sc[b]) b = j;
      const g = segs[i];
      if (cs[b][0] !== g.out) {
        g.out = cs[b][0]; g.alts = [g.out, ...cands.map((x) => x[0]).filter((a) => a !== g.out)]; g.low = !this.lex.ne.freq.has(g.out);
        cached = null;
      }
    }
  }
  _nextSrc(segs, i) { for (let j = i + 1; j < segs.length; j++) { if (/^\s+$/.test(segs[j].out)) continue; return segs[j].word ? segs[j].src.toLowerCase() : ''; } return ''; }
  _nextMa(segs, i) { for (let j = i + 1; j < segs.length; j++) { if (/^\s+$/.test(segs[j].out)) continue; return segs[j].word && segs[j].src.toLowerCase() === 'ma'; } return false; }
  _prev(segs, i) { for (let j = i - 1; j >= 0; j--) { const o = segs[j].out; if (o.includes('\n')) return ''; if (!/^\s+$/.test(o)) return o; } return ''; }
  /** subject-verb agreement (हामी ..छौं / तिमी ..छौ / म ..एँ) and कि vs की */
  _agree(segs) {
    const F = this.lex.ne.freq; let subj = null, teach = false, lastSubj = -9;
    segs.forEach((g, i) => {
      let t = g.out;
      if (g.word && g.src.toLowerCase() === 'ma' && (t === 'म' || t === 'मा')) {
        const prev = this._prev(segs, i);
        let nx = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nx = segs[j].out; break; }
        g.out = (!(prev.endsWith('एको') && ['धन्यवाद', 'आभारी'].includes(nx)) && (MA_NEXT.has(nx) || nx === 'र' || prev === '' || MA_PUNCT.has(prev) || PARTICLES.has(prev) || (this.JOIN.has(prev) && !MA_JOIN_EXEMPT.has(prev)) || MA_CASE_SUFFIX.some((s) => prev.endsWith(s)) || VERBISH.some((v) => prev.endsWith(v)))) ? 'म' : 'मा';   // s14: nx==र (म र ...), 'एकोमा धन्यवाद'
        if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
      }
      if (g.word && /^paraa?$/.test(normRoman(g.src.toLowerCase())) && ['पर', 'परा', 'पार', 'पारा'].includes(t)) {   // s14: "heroic para ma" (manner, पारा) vs "alik para" (far, पर)
        let ns = null; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { ns = segs[j]; break; }
        if (ns && ns.word && ns.src.toLowerCase() === 'ma') { g.out = 'पारा'; if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }
      }
      if (g.word && g.src.toLowerCase() === 'khana' && (t === 'खाना' || t === 'खान') && KHAN_NEXT.has(this._nextSrc(segs, i))) { g.out = 'खान'; g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }   // s14: चिया खान गयौं / खान मन लाग्छ
      if (g.word && g.src.toLowerCase() === 'baba' && t === 'बाबा' && this._prev(segs, i) === 'र') {
        g.out = 'बुबा'; g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
      }
      if (g.word && g.src.toLowerCase() === 'pani' && (t === 'पनि' || t === 'पानी')) {
        const prev = this._prev(segs, i);
        let nxt = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nxt = segs[j].out; break; }
        if ((['यहाँ', 'त्यहाँ', 'कहाँ', 'धारामा', 'तातो', 'चिसो', 'सफा', 'फोहोर'].includes(prev) && ['छ', 'छैन', 'थियो', 'थिएन', 'पर्यो', 'पर्‍यो', 'पर्छ'].includes(nxt)) || (['आज', 'भोलि', 'हिजो', 'अहिले', 'त', 'धेरै', 'बिहानै'].includes(prev) && ['परेन', 'पर्दैन', 'परिरहेको', 'पर्दै'].includes(nxt))) {
          g.out = 'पानी'; if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out;
        }
      }
      if (!g.word) { if (['।', '?', '!', ',', ';'].includes(t) || t.includes('\n')) { subj = null; teach = false; } return; }
      if (t.startsWith('शिक्षक') || t.startsWith('गुरु') || t.startsWith('मास्टर')) teach = true;
      if (teach && t.startsWith('पठाउ')) { g.out = 'पढाउ' + t.slice(4); if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)]; t = g.out; }
      if (t === 'र' && subj === '1s' && lastSubj === i - 2) { subj = '1p'; return; }   // s14: "ma ra mera sathi ..." = we
      if (SUBJ1P.has(t)) { subj = '1p'; lastSubj = i; return; } if (SUBJ1S.has(t)) { subj = '1s'; lastSubj = i; return; } if (SUBJ2.has(t)) { subj = '2'; lastSubj = i; return; }
      if (RESET.has(t)) { let nx = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nx = segs[j].out; break; } if (!NOT_SUBJ_NEXT.has(nx)) subj = null; return; }   // s14: "hami tapai lai ..." keeps the subject
      if (subj === '1p' && (t.endsWith('छौ') || t.endsWith('यौ') || t.endsWith('ेनौ'))) g.out = t + 'ँ';
      else if (subj === '2' && (t.endsWith('छौं') || t.endsWith('यौं') || t.endsWith('ेनौं') || t.endsWith('छौँ') || t.endsWith('यौँ') || t.endsWith('ेनौँ'))) g.out = t.slice(0, -1);
      else if (subj === '1s' && t.endsWith('ए') && (F.get(t) || 0) >= 3 && (F.get(t + 'ँ') || 0) >= 1) g.out = t + 'ँ';
      else if ((subj === '1s' || this._nextMa(segs, i)) && t.length >= 3 && t.endsWith('े') && t !== 'ले' && (F.get(t + 'ँ') || 0) >= 1 && (!t.endsWith('ने') || (t[t.length - 3] !== '्' && (F.get(t) || 0) < 50))) g.out = t + 'ँ';   // s14: देखे -> देखेँ, सरे -> सरेँ, भागे म -> भागेँ म
      else if (subj === '1s' && t.length >= 3 && t.endsWith('थे')) g.out = t + 'ँ';   // s14: बस्थे -> बस्थेँ
      else if (subj === '1s' && t.endsWith('ये') && (F.get(t.slice(0, -2) + 'एँ') || 0) >= 20) g.out = t.slice(0, -2) + 'एँ';
      if (t === 'की' || t === 'कि') {
        const prev = this._prev(segs, i);
        let nx = ''; for (let j = i + 1; j < segs.length; j++) if (!/^\s+$/.test(segs[j].out)) { nx = segs[j].out; break; }
        const srcL = g.src.toLowerCase();
        const validPrev = prev !== '' && !CLAUSE_BREAK_PUNCT.has(prev) && !PARTICLES.has(prev) && !this.JOIN.has(prev) && !KI_VERB.some((v) => prev.endsWith(v));
        g.out = (validPrev && (KI_FEM_NEXT.has(nx) || srcL === 'kii' || srcL === 'kee')) ? 'की' : 'कि';
      }
      if (g.out !== t) g.alts = [g.out, ...g.alts.filter((a) => a !== g.out)];
    });
  }
  async transliterate(text, opts = {}) { return (await this.analyze(text, opts)).map((s) => s.out).join(''); }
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
    this.keep = new Set(cfg.keep || []);
    this.cache = new Map();
  }
  static async create({ ort, base = './model', loader, sessionOptions = { executionProviders: ['wasm'], graphOptimizationLevel: 'all' }, quant = 'int8' }) {
    const L = loader || (async (n) => { const r = await fetch(`${base}/${n}`); if (!r.ok) throw new Error(n); return n.endsWith('.onnx') ? new Uint8Array(await r.arrayBuffer()) : await r.text(); });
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
  isWord(t) {
    if (!/^[A-Za-z][A-Za-z0-9_'\u2019]*$/.test(t)) return false;
    const k = t.replaceAll('\u2019', "'").toLowerCase().replace(/'+$/, '');
    if (/\d/.test(t) || this.keep.has(k) || (k.includes("'") && EN_CONTRACTION_RE.test(k)) || (t.length >= 2 && t === t.toUpperCase())) return false;
    return true;
  }
  async candidates(tok, { lang = 'ne', n = 5 } = {}) {
    const key = `${lang}|${n}|${tok}`;
    if (this.cache.has(key)) return this.cache.get(key);
    const [best] = await this.decode([tok], lang, Math.max(1, n));
    const out = (best || []).map((x) => x[0]);
    this.cache.set(key, out); if (this.cache.size > 4000) this.cache.delete(this.cache.keys().next().value);
    return out;
  }
  async analyze(text, { lang = 'ne', mode = 'byakaran', devanagariDigits = true } = {}) {
    const toks = text.match(TOKEN_RE) || [];
    const isW = toks.map((t) => {
      if (!/^[A-Za-z][A-Za-z0-9_'\u2019]*$/.test(t) || /\d/.test(t)) return false;
      const k = t.replaceAll('\u2019', "'").toLowerCase().replace(/'+$/, '');
      return !(k.includes("'") && EN_CONTRACTION_RE.test(k));
    });
    const idx = []; isW.forEach((v, i) => { if (v) idx.push(i); });
    const words = idx.map((i) => toks[i]);
    const windows = idx.map((i, j) => this.formatWindow(toks[i], words.slice(Math.max(0, j - 2), j), words.slice(j + 1, j + 3)));
    // one window per ONNX call: int8 logits depend on batch composition, so this keeps JS bit-equal with Python
    const dec = [];
    for (const w of windows) dec.push((await this.decode([w], lang, 3))[0] || []);
    const out = toks.slice(), alts = new Map();
    idx.forEach((i, j) => { const d = dec[j] || []; if (d.length) { out[i] = d[0][0]; alts.set(i, d.slice(1).map((x) => x[0])); } });
    for (let i = 0; i < toks.length; i++) if (!isW[i] && devanagariDigits && /^\d+([.,]\d+)*$/.test(toks[i])) out[i] = toks[i].replace(/\d/g, (d) => DEV_DIGITS[+d]);
    return toks.map((t, i) => isW[i] ? { word: t, src: t, out: out[i], alts: alts.get(i) || [] } : { word: t, src: t, out: out[i], alts: [] });
  }
}

// -----------------------------------------------------------------------------
// Fast IME-time Contextual Homograph Reranker, CTX1 Binary Table, and Top-3 Next-Word Predictor
// Mirrors desktop/crates/tlm-core/src/context_rerank.rs 1:1.
// -----------------------------------------------------------------------------

const _CTX_DEV_WORD_RE = /^[\u0900-\u0963\u0971-\u097F\u200c\u200d]+$/;
const _CTX_HAS_DIGIT_RE = /[0-9०-९]/;
const _CTX_NEXT_BLOCK_JOIN = new Set([
  'ले', 'लाई', 'मा', 'बाट', 'देखि', 'सम्म', 'सँग', 'सँगै', 'भन्दा',
  'हरू', 'हरु', 'का', 'की', 'को', 'हरूलाई', 'हरूमा', 'हरूको', 'हरूले',
  'हरूका', 'हरूबाट', 'हरूसँग', 'प्रति', 'तिर', 'मै',
]);
const _CTX_VALID_SINGLE_CHAR = new Set(['म', 'र', 'त', 'छ', 'ऊ', 'न']);
const _CTX_ACADEMY_HALANT = new Map([
  ['छन', 'छन्'], ['हुन', 'हुन्'], ['छैनन', 'छैनन्'], ['थिएनन', 'थिएनन्'],
  ['गर्छन', 'गर्छन्'], ['जान्छन', 'जान्छन्'], ['आउँछन', 'आउँछन्'], ['सक्छन', 'सक्छन्'],
  ['पर्छन', 'पर्छन्'], ['हुन्छन', 'हुन्छन्'], ['बस्छन', 'बस्छन्'], ['खान्छन', 'खान्छन्'],
  ['हेर्नुहोस', 'हेर्नुहोस्'], ['आउनुहोस', 'आउनुहोस्'], ['गर्नुहोस', 'गर्नुहोस्'], ['दिनुहोस', 'दिनुहोस्'],
  ['बस्नुहोस', 'बस्नुहोस्'], ['लिनुहोस', 'लिनुहोस्'], ['भन्नुहोस', 'भन्नुहोस्'], ['जानुहोस', 'जानुहोस्'],
  ['तपाई', 'तपाईं'],
]);
const _CTX_DEFAULT_STARTERS = ['म', 'यो', 'आज', 'तपाईं', 'हामी', 'नेपाल', 'के', 'अहिले'];
const _CTX_DEFAULT_FALLBACK_NEXT = ['पनि', 'छ', 'र', 'हो', 'नै', 'त', 'यो', 'छैन'];

const _CTX_ROMAN_LOOKAHEAD = new Map([
  ['parxa', 'पर्छ'], ['parchha', 'पर्छ'], ['parcha', 'पर्छ'],
  ['pardaina', 'पर्दैन'], ['paryo', 'पर्‍यो'], ['parne', 'पर्ने'], ['pareko', 'परेको'], ['parla', 'पर्ला'],
  ['paidaina', 'पाइँदैन'], ['paaidaina', 'पाइँदैन'], ['painxa', 'पाइन्छ'], ['painchha', 'पाइन्छ'],
  ['thalyo', 'थाल्यो'], ['thale', 'थाले'], ['thaleko', 'थालेको'], ['thalin', 'थालिन्'],
  ['sakinxa', 'सकिन्छ'], ['sakinchha', 'सकिन्छ'], ['sakincha', 'सकिन्छ'],
  ['sakxa', 'सक्छ'], ['sakchha', 'सक्छ'], ['sakcha', 'सक्छ'],
  ['sakne', 'सक्ने'], ['sakdina', 'सक्दिन'], ['sakena', 'सकेन'], ['sakiena', 'सकिएन'], ['sakla', 'सक्ला'],
  ['hudaina', 'हुँदैन'], ['hundaina', 'हुँदैन'], ['hunxa', 'हुन्छ'], ['hunchha', 'हुन्छ'], ['huncha', 'हुन्छ'],
  ['man', 'मन'], ['mann', 'मन'], ['lagyo', 'लाग्यो'], ['lagxa', 'लाग्छ'], ['lagchha', 'लाग्छ'], ['lageko', 'लागेको'], ['lageka', 'लागेका'],
  ['khojeko', 'खोजेको'], ['khoje', 'खोजेँ'], ['khojdai', 'खोज्दै'],
  ['chahanxu', 'चाहन्छु'], ['chahanchhu', 'चाहन्छु'], ['chahanxa', 'चाहन्छ'], ['chahanchha', 'चाहन्छ'],
  ['milxa', 'मिल्छ'], ['milchha', 'मिल्छ'], ['mildaina', 'मिल्दैन'],
  ['dinuhos', 'दिनुहोस्'], ['dinus', 'दिनुस्'], ['deu', 'देऊ'], ['nadinu', 'नदिनु'],
  ['tayar', 'तयार'], ['tayaar', 'तयार'],
  ['pardai', 'पर्दै'], ['pariraheko', 'परिरहेको'], ['parena', 'परेन'],
  ['piunu', 'पिउनु'], ['piun', 'पिउन'], ['piuxu', 'पिउँछु'], ['piuchhu', 'पिउँछु'], ['piye', 'पिएँ'],
  ['lyaunu', 'ल्याउनु'], ['lyau', 'ल्याऊ'], ['chahiyo', 'चाहियो'], ['chahiyeko', 'चाहिएको'],
  ['bagyo', 'बग्यो'], ['bharnu', 'भर्नु'], ['sakiyo', 'सकियो'],
  ['khayo', 'खायो'], ['khaye', 'खाएँ'], ['khanxu', 'खान्छु'], ['khanchhu', 'खान्छु'],
  ['pakaunu', 'पकाउनु'], ['pakaye', 'पकाएँ'],
  ['janxu', 'जान्छु'], ['janchhu', 'जान्छु'], ['jaanchhu', 'जान्छु'], ['gaye', 'गएँ'], ['gayau', 'गयौँ'], ['gayo', 'गयो'],
  ['aaye', 'आएँ'], ['aau', 'आऊ'], ['aayo', 'आयो'], ['auxa', 'आउँछ'], ['aauchha', 'आउँछ'], ['aairaheko', 'आइरहेको'],
  ['dukhi', 'दुःखी'], ['hin', 'हीन'], ['heen', 'हीन'],
  ['fulyo', 'फुल्यो'], ['phulyo', 'फुल्यो'], ['fulxa', 'फुल्छ'], ['phulchha', 'फुल्छ'], ['mala', 'माला'],
  ['parnu', 'पार्नु'], ['parxa_egg', 'पार्छ'],
  ['tara', 'तारा'], ['udayo', 'उदायो'], ['udauxa', 'उदाउँछ'], ['kiran', 'किरण'], ['ujyalo', 'उज्यालो'],
  ['bhayo', 'भयो'], ['garnu', 'गर्नु'], ['garxu', 'गर्छु'], ['garchhu', 'गर्छु'], ['garyo', 'गर्‍यो'], ['gareko', 'गरेको'],
  ['hanyo', 'हान्यो'], ['hannu', 'हान्नु'], ['chalaunu', 'चलाउनु'],
  ['aama', 'आमा'], ['ama', 'आमा'], ['didi', 'दिदी'], ['bahini', 'बहिनी'], ['chhori', 'छोरी'], ['xori', 'छोरी'],
  ['shrimati', 'श्रीमती'], ['keti', 'केटी'], ['ramri', 'राम्री'], ['sani', 'सानी'], ['chhin', 'छिन्'], ['thiin', 'थिइन्'],
]);

const _CTX_JANA_MODAL_NEXT = new Set([
  'पर्छ', 'पर्दैन', 'पर्‍यो', 'पर्यो', 'पर्ने', 'परेको', 'पर्ला', 'पर्थ्यो',
  'पाइँदैन', 'पाइदैन', 'पाइन्छ', 'पाइँछ',
  'थाल्यो', 'थाले', 'थालेको', 'थालेका', 'थालिन्', 'थाल्छ', 'थाल्छु',
  'सकिन्छ', 'सकिँदैन', 'सक्छ', 'सक्छु', 'सक्ने', 'सक्दिन', 'सक्दैन', 'सकेन', 'सकिएन', 'सक्ला', 'सक्थ्यो',
  'हुँदैन', 'हुदैन', 'हुन्छ', 'हुने',
  'मन', 'लाग्यो', 'लाग्छ', 'लागेको', 'लागेका', 'लाग्दैन',
  'खोजेको', 'खोजेँ', 'खोजे', 'खोज्दै', 'खोज्छ', 'खोज्छु',
  'चाहन्छु', 'चाहन्छ', 'चाहन्छन्', 'चाहेको', 'चाहन्थेँ',
  'मिल्छ', 'मिल्दैन', 'तयार',
  'दिनुहोस्', 'दिनुस्', 'देऊ', 'नदिनु', 'दिन्छु', 'दिएँ', 'दिएन',
  'भनेको', 'भन्यो', 'भनेर', 'आटेको', 'आँटेको', 'लागेकी',
]);

const _CTX_QUANTIFIER_WORDS = new Set([
  'एक', 'दुई', 'दुइ', 'तीन', 'तिन', 'चार', 'पाँच', 'पाच', 'छ', 'सात', 'आठ', 'नौ',
  'दस', 'दश', 'एघार', 'बाह्र', 'तेह्र', 'चौध', 'पन्ध्र', 'सोह्र', 'सत्र', 'अठार', 'उन्नाइस',
  'बीस', 'बिस', 'तीस', 'तिस', 'चालीस', 'चालिस', 'पचास', 'साठी', 'सत्तरी', 'असी', 'नब्बे',
  'सय', 'हजार', 'लाख', 'करोड', 'दर्जन',
  'कति', 'धेरै', 'थोरै', 'केही', 'केहि', 'सबै', 'प्रत्येक', 'जम्मा', 'अरू', 'अरु', 'अर्को',
  'दुवै', 'तिनै', 'चारै', 'पाँचै', 'कयौँ', 'कयौं', 'अनेक', 'सयौँ', 'हजारौँ', 'कतिपय', 'दुइटा',
]);

const _CTX_JANA_VERB_FRAME_LEFT = new Set([
  'घर', 'एयरपोर्ट', 'अफिस', 'कार्यालय', 'स्कुल', 'विद्यालय', 'कलेज', 'बजार', 'अस्पताल',
  'काठमाडौँ', 'काठमाडौं', 'पोखरा', 'ललितपुर', 'भक्तपुर', 'विदेश', 'नेपाल', 'भारत', 'अमेरिका',
  'त्यहाँ', 'यहाँ', 'कहाँ', 'उता', 'यता', 'बाहिर', 'भित्र', 'माथि', 'तल', 'टाढा', 'नजिक',
  'गाउँ', 'सहर', 'मन्दिर', 'होटल', 'रेस्टुरेन्ट', 'सिनेमा', 'पार्क', 'बैंक', 'थाना', 'स्टेशन',
  'भोलि', 'आज', 'अहिले', 'छिट्टै', 'सँगै', 'एक्लै', 'फेरि', 'चाँडै', 'बिहान', 'बेलुका',
  'मलाई', 'हामीलाई', 'तिमीलाई', 'तपाईंलाई', 'उसलाई', 'उनलाई', 'घुम्न', 'भेट्न', 'पढ्न', 'काम',
]);

const _CTX_PANI_LEFT = new Set([
  'चिसो', 'तातो', 'पिउने', 'खाने', 'शुद्ध', 'वर्षा', 'बर्सा', 'सफा', 'फोहोर',
  'गिलास', 'बोतल', 'धारा', 'धारामा', 'इनार', 'नदी', 'खोला', 'कुवा', 'ट्याङ्की',
  'मनतातो', 'उमालेको', 'फिल्टर', 'मिनरल', 'नुहाउने', 'झरी', 'बर्सात', 'खोलाको',
  'नदीको', 'धाराको', 'इनारको', 'वर्षाको', 'हल्का', 'मीठो', 'मिठो', 'नुनिलो', 'गहिरो',
  'बरफ', 'हिउँ', 'बर्षा',
]);

const _CTX_PANI_RIGHT = new Set([
  'पर्‍यो', 'पर्यो', 'पर्छ', 'पर्दै', 'परिरहेको', 'परेन', 'पर्दैन', 'पर्ने', 'परेको',
  'पिउनु', 'पिउन', 'पिउँछु', 'पिएँ', 'पिउँदै', 'पिएर', 'पिउँछ',
  'ल्याउनु', 'ल्याऊ', 'ल्याइदिनुहोस्', 'ल्याइदिनुस्', 'ल्याइदेऊ',
  'दिनुहोस्', 'दिनुस्', 'चाहियो', 'चाहिएको', 'बग्यो', 'बग्छ', 'बग्दै',
  'भर्नु', 'भरेँ', 'सकियो', 'चिसो', 'तातो', 'उमाल्नु', 'तताउनु', 'खन्याउनु', 'छर्कनु',
]);

const _CTX_PANI_SUBJ = new Set(['म', 'तिमी', 'हामी', 'तपाईं', 'ऊ', 'उनी', 'यो', 'त्यो', 'उनीहरू', 'तिनीहरू']);
const _CTX_DEEN = new Set(['दुःखी', 'दुखी', 'दुःख', 'हीन', 'असहाय', 'गरीब', 'गरिब', 'दयाल', 'बन्धु', 'नाथ', 'दरिद्र']);
const _CTX_EGG_LEFT = new Set(['कुखुराको', 'हाँसको', 'उसिनेको', 'उसिनेर', 'तारेको', 'काँचो', 'अण्डा', 'कुखुरा', 'हाँस']);
const _CTX_EGG_RIGHT = new Set(['पार्नु', 'पार्छ', 'पार्‍यो', 'पारेको', 'पार्दै', 'उसिन', 'उसिन्नु', 'तार्नु', 'फुट्यो']);
const _CTX_FLOWER = new Set([
  'रातो', 'पहेँलो', 'पहेलो', 'सेतो', 'नीलो', 'गुलाबी', 'गुलाबको', 'सयपत्री', 'मखमली',
  'कमलको', 'बगैँचाको', 'बगैंचाको', 'सुन्दर', 'सुगन्धित', 'ताजा', 'फुल्छ', 'फुल्यो',
  'फुलेको', 'फुल्दै', 'चढाउनु', 'माला', 'बगैँचा', 'बगैंचा', 'पुजा', 'पूजा', 'थुँगा',
]);
const _CTX_MOON = new Set([
  'आकाशमा', 'आकाशको', 'आकाश', 'रातको', 'राति', 'पूर्णिमाको', 'पूर्णिमा', 'चम्किलो',
  'तारा', 'उदायो', 'उदाउँछ', 'उदाएको', 'किरण', 'उज्यालो', 'चाँदनी', 'गगनमा',
]);
const _CTX_PURA_LEFT = new Set([
  'काम', 'सपना', 'इच्छा', 'आशा', 'लक्ष्य', 'योजना', 'वाचा', 'कोर्स', 'पाठ', 'अध्ययन',
  'तयारी', 'प्रक्रिया', 'जिम्मेवारी', 'कर्तव्य', 'अवधि', 'समय', 'जीवन',
]);
const _CTX_PURA_RIGHT = new Set([
  'भयो', 'भएन', 'गर्नु', 'गर्छु', 'गरेँ', 'गर्‍यो', 'गर्यो', 'हुन्छ', 'हुनेछ', 'गरेको',
  'गर्न', 'गर्दै', 'पार्नु', 'पारेँ', 'दिन', 'रात', 'वर्ष', 'महिना', 'हप्ता', 'समय', 'जीवन',
]);
const _CTX_ARROW = new Set([
  'धनुष', 'धनु', 'बाण', 'कमान', 'नदीको', 'नदी', 'खोलाको', 'खोला', 'समुद्रको', 'गङ्गाको', 'बागमतीको',
  'हान्नु', 'हान्यो', 'हान्दै', 'चलाउनु', 'चलायो', 'लाग्यो', 'निशाना',
]);
const _CTX_KI_FEM = new Set([
  'आमा', 'दिदी', 'बहिनी', 'छोरी', 'श्रीमती', 'पत्नी', 'बुहारी', 'भाउजू', 'भाउजु',
  'काकी', 'माइजू', 'माइजु', 'फुपू', 'फुपु', 'सानीमा', 'ठूलीआमा', 'ठुलीआमा', 'हजुरआमा',
  'नातिनी', 'भतिजी', 'भान्जी', 'साली', 'सासू', 'सासु', 'नन्द', 'प्रेमिका', 'केटी',
  'महिला', 'नारी', 'युवती', 'बालिका', 'रानी', 'राजकुमारी', 'देवी', 'शिक्षिका', 'छात्रा',
  'राम्री', 'नराम्री', 'सुन्दरी', 'प्यारी', 'सानी', 'ठूली', 'ठुली', 'काली', 'गोरी',
  'जेठी', 'माइली', 'साइली', 'कान्छी', 'एक्ली', 'थिइन्', 'छिन्', 'भइन्', 'गएकी', 'आएकी',
]);
const _CTX_KI_NON_POSS = new Set([
  '', 'हो', 'होइन', 'छ', 'छैन', 'थियो', 'भन्यो', 'भनेँ', 'भन्छन्', 'सोध्यो', 'थाहा',
  'र', 'तर', 'अनि', 'पनि', 'त', 'कि', 'वा', 'अथवा',
]);
const _CTX_KHAN_INF_NEXT = new Set([
  ..._CTX_JANA_MODAL_NEXT,
  'जान्छु', 'गएँ', 'गयौँ', 'गयो', 'गएको', 'आएँ', 'आऊ', 'आयो', 'आउनुहोस्', 'बसेँ', 'बस्यो',
]);
const _CTX_KHANA_LEFT = new Set([
  'मिठो', 'मीठो', 'तातो', 'चिसो', 'बिहानको', 'बेलुकाको', 'दिउँसोको', 'नेपाली', 'घरको', 'होटलको', 'रातिको',
]);
const _CTX_KHANA_RIGHT = new Set([
  'खायो', 'खाएँ', 'खान्छु', 'खाँदै', 'खाएर', 'खानुहोस्', 'खानु', 'खान',
  'पकाउनु', 'पकाएँ', 'पकाउँदै', 'पकायो', 'पकाउने', 'बनाउनु', 'तयार', 'पाक्यो', 'मिठो', 'मीठो',
]);
const _CTX_BASNA_LEFT = new Set([
  'मिठो', 'मीठो', 'राम्रो', 'नमिठो', 'सुगन्धित', 'फूलको', 'अत्तरको', 'चियाको', 'खानाको', 'धूपको', 'कफीको', 'माटोको',
]);
const _CTX_BASNA_RIGHT = new Set(['आयो', 'आउँछ', 'आइरहेको', 'आउँदै', 'चल्छ', 'चल्यो', 'फैलियो']);
const _CTX_SUBJ_1S = new Set(['म', 'मैले']);
const _CTX_SUBJ_2 = new Set(['तिमी', 'तिमीले']);
const _CTX_SUBJ_1P = new Set(['हामी', 'हामीले', 'हामीहरू', 'हामीहरूले']);
const _CTX_SUBJ_3P = new Set(['उनीहरू', 'तिनीहरू', 'तपाईंहरू', 'सबै', 'मानिसहरू', 'विद्यार्थीहरू', 'बच्चाहरू', 'नेताहरू', 'साथीहरू', 'उनी', 'उहाँ']);
const _CTX_KAM_LESS_LEFT = new Set(['अलि', 'धेरै', 'न्यून', 'पैसा', 'समय', 'तौल', 'उमेर', 'मूल्य', 'दाम', 'मात्रा', 'बजेट', 'खर्च', 'तलब', 'अङ्क', 'नम्बर', 'तापक्रम', 'भोल्टेज', 'स्पिड']);
const _CTX_KAM_LESS_RIGHT = new Set(['छ', 'भयो', 'भए', 'हुन्छ', 'गर्न', 'गर्नु', 'पर्छ', 'पर्‍यो', 'लाग्छ', 'देखिन्छ', 'रहेछ', 'थियो', 'हो']);
const _CTX_KAAM_WORK_LEFT = new Set(['मेरो', 'तिम्रो', 'हाम्रो', 'तपाईंको', 'उसको', 'उनको', 'अफिसको', 'घरको', 'नयाँ', 'ठूलो', 'जरुरी', 'सरकारी']);
const _CTX_KAAM_WORK_RIGHT = new Set(['सकियो', 'बाँकी', 'बाकी', 'गर्न', 'गर्नु', 'गर्छु', 'गरेँ', 'गरे', 'गर्दै', 'छ', 'पाएँ', 'खोज्दै']);
const _CTX_PAST_3P_PLURAL_PAIRS = [['आए', 'आएँ'], ['गए', 'गएँ'], ['खाए', 'खाएँ'], ['भए', 'भएँ'], ['बसे', 'बसेँ']];
const _CTX_KATA_WHERE_RIGHT = new Set(['जान', 'जाने', 'गए', 'गयो', 'गयौ', 'गयौं', 'गयौँ', 'गएँ', 'गएको', 'गएकी', 'जान्छु', 'जान्छौ', 'जान्छ', 'जाँदै', 'हिँडेको', 'हिँड्यौ', 'पुग्यौ', 'पुग्यो', 'तिर', 'बाट', 'पट्टि', 'आएको']);
const _CTX_KATHA_STORY_CTX = new Set(['सुनाउ', 'सुनाऊ', 'सुनाउनु', 'पढ्न', 'पढेँ', 'पढ्यो', 'लेख्न', 'लेख्यो', 'राम्रो', 'रोचक', 'लामो', 'छोटो', 'लोक', 'पुस्तक', 'किताब', 'भन', 'भन्नु']);
const _CTX_COPULA = new Set(['छ', 'छु', 'छन्', 'छौ', 'छौँ', 'छौं']);

const _CTX_CURATED_TRIGRAMS = new Map([
  [`${lmSkel('म')}\t${lmSkel('घर')}`, [['जान्छु', 12.0], ['गएँ', 10.0], ['आएँ', 8.0]]],
  [`${lmSkel('म')}\t${lmSkel('पनि')}`, [['जान्छु', 12.0], ['आउँछु', 10.0], ['गर्छु', 8.0]]],
  [`${lmSkel('म')}\t${lmSkel('आज')}`, [['घर', 11.0], ['अफिस', 9.0], ['बजार', 8.0]]],
  [`${lmSkel('म')}\t${lmSkel('भोलि')}`, [['जान्छु', 11.0], ['आउँछु', 9.5], ['बिहान', 8.5]]],
  [`${lmSkel('मलाई')}\t${lmSkel('चिसो')}`, [['पानी', 13.0], ['लाग्यो', 10.0], ['छ', 7.0]]],
  [`${lmSkel('मलाई')}\t${lmSkel('तातो')}`, [['पानी', 13.0], ['चिया', 10.5], ['खाना', 8.0]]],
  [`${lmSkel('तपाईं')}\t${lmSkel('कस्तो')}`, [['हुनुहुन्छ', 14.0], ['छ', 8.0], ['लाग्यो', 6.0]]],
  [`${lmSkel('तपाईं')}\t${lmSkel('कहाँ')}`, [['हुनुहुन्छ', 13.0], ['जानुहुन्छ', 10.5], ['बस्नुहुन्छ', 8.5]]],
  [`${lmSkel('तिमी')}\t${lmSkel('कहाँ')}`, [['छौ', 13.0], ['जान्छौ', 10.5], ['गयौ', 8.5]]],
  [`${lmSkel('तिमी')}\t${lmSkel('कस्तो')}`, [['छौ', 14.0], ['लाग्यो', 8.0], ['छ', 6.0]]],
  [`${lmSkel('हामी')}\t${lmSkel('भोलि')}`, [['जान्छौँ', 12.0], ['भेटौँला', 10.0], ['बिहान', 8.5]]],
  [`${lmSkel('हामी')}\t${lmSkel('घर')}`, [['जान्छौँ', 12.0], ['गयौँ', 10.0], ['आउँछौँ', 8.0]]],
  [`${lmSkel('भोलि')}\t${lmSkel('एयरपोर्ट')}`, [['जान', 13.0], ['पुग्न', 9.5], ['जाने', 8.0]]],
  [`${lmSkel('एयरपोर्ट')}\t${lmSkel('जान')}`, [['पर्छ', 13.0], ['लागेको', 10.0], ['सक्छ', 8.0]]],
  [`${lmSkel('घर')}\t${lmSkel('जान')}`, [['पर्छ', 12.5], ['मन', 11.0], ['लाग्यो', 9.0]]],
  [`${lmSkel('चिसो')}\t${lmSkel('पानी')}`, [['पिउन', 12.0], ['खान', 10.0], ['छ', 8.5]]],
  [`${lmSkel('तातो')}\t${lmSkel('पानी')}`, [['पिउन', 12.0], ['खान', 10.0], ['छ', 8.5]]],
  [`${lmSkel('दुई')}\t${lmSkel('जना')}`, [['मान्छे', 12.0], ['साथी', 10.5], ['आए', 9.0]]],
  [`${lmSkel('एक')}\t${lmSkel('जना')}`, [['मान्छे', 12.0], ['साथी', 10.5], ['व्यक्ति', 9.0]]],
  [`${lmSkel('सबै')}\t${lmSkel('जना')}`, [['आए', 11.5], ['मिलेर', 10.5], ['खुसी', 8.5]]],
  [`${lmSkel('खाना')}\t${lmSkel('खान')}`, [['मन', 12.0], ['जान्छु', 10.0], ['पर्छ', 9.0]]],
  [`${lmSkel('काम')}\t${lmSkel('गर्न')}`, [['पर्छ', 13.0], ['सकिन्छ', 10.5], ['मन', 9.0]]],
  [`${lmSkel('काम')}\t${lmSkel('पूरा')}`, [['भयो', 13.0], ['गर्न', 10.5], ['गरेँ', 9.0]]],
  [`${lmSkel('के')}\t${lmSkel('गर्दै')}`, [['हुनुहुन्छ', 13.0], ['छौ', 11.0], ['छ', 9.0]]],
  [`${lmSkel('के')}\t${lmSkel('खबर')}`, [['छ', 14.0], ['हो', 9.0], ['सुनाउनुहोस्', 7.5]]],
  [`${lmSkel('कस्तो')}\t${lmSkel('राम्रो')}`, [['छ', 13.0], ['दिन', 10.5], ['लाग्यो', 9.0]]],
  [`${lmSkel('आज')}\t${lmSkel('पानी')}`, [['पर्छ', 12.5], ['पर्‍यो', 11.0], ['पर्दै', 9.5]]],
  [`${lmSkel('आकाशमा')}\t${lmSkel('जून')}`, [['उदायो', 12.0], ['तारा', 10.5], ['लाग्यो', 9.0]]],
  [`${lmSkel('मेरो')}\t${lmSkel('नाम')}`, [['हो', 11.0], ['र', 8.0], ['पनि', 7.0]]],
  [`${lmSkel('धन्यवाद')}\t${lmSkel('तपाईंलाई')}`, [['धेरै', 11.0], ['पनि', 9.5], ['हजुर', 8.0]]],
]);

const _CTX_CURATED_BIGRAMS = new Map([
  [lmSkel('चिसो'), [['पानी', 9.5], ['मौसम', 8.5], ['हावा', 7.5]]],
  [lmSkel('तातो'), [['पानी', 10.0], ['चिया', 9.0], ['खाना', 8.0]]],
  [lmSkel('पिउने'), [['पानी', 11.0], ['गिलास', 7.0], ['चिया', 6.5]]],
  [lmSkel('शुद्ध'), [['पानी', 10.0], ['हावा', 8.0], ['नेपाली', 7.0]]],
  [lmSkel('दुई'), [['जना', 10.0], ['सय', 8.5], ['हजार', 8.0]]],
  [lmSkel('एक'), [['जना', 9.5], ['दिन', 9.0], ['पटक', 8.5]]],
  [lmSkel('तीन'), [['जना', 9.5], ['दिन', 8.5], ['वटा', 8.0]]],
  [lmSkel('कति'), [['जना', 9.5], ['बजे', 9.0], ['पर्छ', 8.5]]],
  [lmSkel('जान'), [['पर्छ', 10.0], ['लागेको', 9.0], ['सक्छ', 8.5]]],
  [lmSkel('गर्न'), [['पर्छ', 10.0], ['सकिन्छ', 9.0], ['सक्छ', 8.5]]],
  [lmSkel('खान'), [['मन', 9.5], ['पर्छ', 9.0], ['जान्छु', 8.0]]],
  [lmSkel('बस्न'), [['पर्छ', 9.5], ['सकिन्छ', 9.0], ['मन', 8.5]]],
  [lmSkel('नमस्ते'), [['कस्तो', 9.5], ['सञ्चै', 9.0], ['हजुर', 8.0]]],
  [lmSkel('कस्तो'), [['छ', 10.0], ['हुनुहुन्छ', 9.5], ['राम्रो', 8.5]]],
  [lmSkel('के'), [['छ', 10.0], ['हो', 9.5], ['भयो', 8.5]]],
  [lmSkel('तपाईं'), [['कस्तो', 9.5], ['पनि', 8.5], ['आफ्नो', 8.0]]],
  [lmSkel('भोलि'), [['बिहान', 9.5], ['नै', 8.5], ['भेटौँला', 8.0]]],
  [lmSkel('रातो'), [['फूल', 9.5], ['रङ', 8.0], ['टीका', 7.5]]],
  [lmSkel('आकाशमा'), [['जून', 9.5], ['तारा', 9.0], ['बादल', 8.5]]],
]);

function _ctxIsQuantifier(tok) {
  if (!tok) return false;
  if (_CTX_QUANTIFIER_WORDS.has(tok)) return true;
  if (_CTX_HAS_DIGIT_RE.test(tok)) return true;
  if (tok.length >= 4 && (tok.endsWith('वटा') || tok.endsWith('ओटा') || tok.endsWith('टा'))) return true;
  return false;
}

function _ctxIsVerbFrameLeft(prev1, left) {
  if (!prev1) return false;
  if (_CTX_JANA_VERB_FRAME_LEFT.has(prev1)) return true;
  if (prev1.length >= 3 && ['तिर', 'मा', 'बाट', 'सम्म', 'तर्फ', 'अगाडि', 'पछाडि', 'भित्र', 'बाहिर'].some((s) => prev1.endsWith(s))) return true;
  for (const w of left) if (_CTX_JANA_VERB_FRAME_LEFT.has(w)) return true;
  return false;
}

function _ctxResolveRight(rightContext) {
  if (!rightContext) return '';
  const s = String(rightContext).trim();
  if (!s) return '';
  const tok = s.split(/\s+/)[0];
  if (/^[\x00-\x7F]+$/.test(tok)) return _CTX_ROMAN_LOOKAHEAD.get(tok.toLowerCase()) || '';
  return tok;
}

function _ctxNormLeft(leftContext) {
  if (!leftContext) return [];
  const toks = typeof leftContext === 'string'
    ? leftContext.trim().split(/\s+/).filter(Boolean)
    : Array.from(leftContext, (t) => String(t).trim()).filter(Boolean);
  return toks.slice(-4);
}

function _ctxAcademyNorm(w) { return _CTX_ACADEMY_HALANT.get(w) || w; }

export function isValidNextWord(w) {
  if (!w) return false;
  if (_CTX_NEXT_BLOCK_JOIN.has(w)) return false;
  if (!_CTX_DEV_WORD_RE.test(w)) return false;
  if (w.length === 1 && !_CTX_VALID_SINGLE_CHAR.has(w)) return false;
  if (w.endsWith('्') && w.length <= 2) return false;
  return true;
}

function _ctxRuleDelta(cand, candSet, prev1, prev2, left, nxt) {
  let delta = 0.0;
  const leftHasQuant = _ctxIsQuantifier(prev1);
  const leftVerbFrame = _ctxIsVerbFrameLeft(prev1, left);
  const last2 = left.slice(-2);
  const last3 = left.slice(-3);

  if (cand === 'जान' || cand === 'जना') {
    if (leftHasQuant) {
      if (cand === 'जना') delta += 4.5;
      else delta -= 2.5;
    } else if (_CTX_JANA_MODAL_NEXT.has(nxt)) {
      if (cand === 'जान') delta += 4.5;
      else delta -= 3.0;
    } else if (leftVerbFrame) {
      if (cand === 'जान') delta += 3.0;
      else delta -= 2.0;
    }
  }
  if (cand === 'पानी' || cand === 'पनि') {
    const waterLeft = _CTX_PANI_LEFT.has(prev1) || last2.some((w) => _CTX_PANI_LEFT.has(w));
    const waterRight = _CTX_PANI_RIGHT.has(nxt);
    if (waterLeft || waterRight) {
      if (cand === 'पानी') delta += 4.5;
      else delta -= 2.0;
    } else if (_CTX_PANI_SUBJ.has(prev1)) {
      if (cand === 'पनि') delta += 1.8;
      else delta -= 0.5;
    }
  }
  if (cand === 'दिन' || cand === 'दीन') {
    if (_CTX_DEEN.has(prev1) || _CTX_DEEN.has(nxt) || last2.some((w) => _CTX_DEEN.has(w))) {
      if (cand === 'दीन') delta += 12.0;
      else delta -= 2.0;
    }
  }
  if (cand === 'फुल' || cand === 'फूल') {
    const eggCtx = _CTX_EGG_LEFT.has(prev1) || _CTX_EGG_RIGHT.has(nxt) || last2.some((w) => _CTX_EGG_LEFT.has(w));
    const flowerCtx = _CTX_FLOWER.has(prev1) || _CTX_FLOWER.has(nxt) || last2.some((w) => _CTX_FLOWER.has(w));
    if (eggCtx && !flowerCtx) delta += cand === 'फुल' ? 4.0 : -2.0;
    else if (flowerCtx && !eggCtx) delta += cand === 'फूल' ? 4.0 : -2.0;
  }
  if (cand === 'जुन' || cand === 'जून') {
    if (_CTX_MOON.has(prev1) || _CTX_MOON.has(nxt) || last2.some((w) => _CTX_MOON.has(w))) {
      delta += cand === 'जून' ? 6.5 : -2.0;
    }
  }
  if (cand === 'पूरा' || cand === 'पुरा') {
    if (_CTX_PURA_LEFT.has(prev1) || _CTX_PURA_RIGHT.has(nxt) || last2.some((w) => _CTX_PURA_LEFT.has(w))) {
      delta += cand === 'पूरा' ? 3.5 : -1.5;
    }
  }
  if (cand === 'तिर' || cand === 'तीर') {
    if (_CTX_ARROW.has(prev1) || _CTX_ARROW.has(nxt) || last3.some((w) => _CTX_ARROW.has(w))) {
      delta += cand === 'तीर' ? 5.0 : -2.0;
    }
  }
  if (cand === 'कि' || cand === 'की') {
    if (_CTX_KI_FEM.has(nxt) && prev1 && !_CTX_KI_NON_POSS.has(prev1)) {
      delta += cand === 'की' ? 4.5 : -2.0;
    } else if (nxt && !_CTX_KI_FEM.has(nxt) && _CTX_KI_NON_POSS.has(prev1) && cand === 'कि') {
      delta += 1.5;
    }
  }
  if (cand === 'गर्न' || cand === 'गर्ना') {
    if (cand === 'गर्न' && (_CTX_JANA_MODAL_NEXT.has(nxt) || prev1)) delta += 2.0;
    else if (cand === 'गर्ना') delta -= 3.5;
  }
  if (cand === 'खान' || cand === 'खाना' || cand === 'खना') {
    if (cand === 'खना') delta -= 4.5;
    else if (_CTX_KHAN_INF_NEXT.has(nxt)) delta += cand === 'खान' ? 7.5 : -2.0;
    else if ((_CTX_KHANA_LEFT.has(prev1) || _CTX_KHANA_RIGHT.has(nxt)) && cand === 'खाना') delta += 3.0;
  }
  if (cand === 'बस्न' || cand === 'बास्ना' || cand === 'बासना' || cand === 'वासना') {
    const aromaCtx = _CTX_BASNA_LEFT.has(prev1) || _CTX_BASNA_RIGHT.has(nxt) || last2.some((w) => _CTX_BASNA_LEFT.has(w));
    if (aromaCtx) {
      if (cand === 'बास्ना') delta += 5.0;
      else if (cand === 'बासना') delta += 3.5;
      else delta -= 2.0;
    } else if (_CTX_JANA_MODAL_NEXT.has(nxt)) {
      delta += cand === 'बस्न' ? 3.0 : -1.5;
    }
  }
  if ((cand === 'कता' || cand === 'कथा') && candSet.has('कता') && candSet.has('कथा')) {
    const whereRight = _CTX_KATA_WHERE_RIGHT.has(nxt);
    const storyCtx = _CTX_KATHA_STORY_CTX.has(prev1) || _CTX_KATHA_STORY_CTX.has(nxt) || last2.some((w) => _CTX_KATHA_STORY_CTX.has(w));
    if (whereRight && !storyCtx) delta += cand === 'कता' ? 4.5 : -2.0;
    else if (storyCtx && !whereRight) delta += cand === 'कथा' ? 3.5 : -1.5;
  }
  if (cand === 'कम' || cand === 'काम') {
    const lessLeft = _CTX_KAM_LESS_LEFT.has(prev1) || last2.some((w) => _CTX_KAM_LESS_LEFT.has(w));
    const lessRight = _CTX_KAM_LESS_RIGHT.has(nxt);
    const workLeft = _CTX_KAAM_WORK_LEFT.has(prev1) || last2.some((w) => _CTX_KAAM_WORK_LEFT.has(w));
    const workRight = _CTX_KAAM_WORK_RIGHT.has(nxt);
    if (lessLeft && lessRight && !workLeft && !workRight) delta += cand === 'कम' ? 6.5 : -3.0;
    else if ((workLeft || workRight) && !(lessLeft && lessRight)) delta += cand === 'काम' ? 3.0 : -1.5;
  }
  for (const [p3, p1] of _CTX_PAST_3P_PLURAL_PAIRS) {
    if ((cand === p3 || cand === p1) && candSet.has(p3) && candSet.has(p1)) {
      let subjIs1s = false;
      let subjIs3p = false;
      for (let i = left.length - 1; i >= 0; i--) {
        const w = left[i];
        if (_CTX_SUBJ_1S.has(w)) { subjIs1s = true; break; }
        if (_CTX_SUBJ_3P.has(w) || w === 'जना' || w === 'मान्छे' || w === 'साथी' || (w.length >= 5 && (w.endsWith('हरू') || w.endsWith('हरु')))) {
          subjIs3p = true; break;
        }
      }
      if (subjIs3p) delta += cand === p3 ? 3.5 : -2.5;
      else if (subjIs1s) delta += cand === p1 ? 2.5 : -1.5;
    }
  }
  if (_CTX_COPULA.has(cand)) {
    let copCount = 0;
    for (const c of _CTX_COPULA) if (candSet.has(c)) copCount++;
    if (copCount >= 2) {
      let subj = null;
      for (let i = left.length - 1; i >= 0; i--) {
        const w = left[i];
        if (_CTX_SUBJ_1S.has(w)) { subj = '1s'; break; }
        if (_CTX_SUBJ_2.has(w)) { subj = '2'; break; }
        if (_CTX_SUBJ_1P.has(w)) { subj = '1p'; break; }
        if (_CTX_SUBJ_3P.has(w) || (w.length >= 5 && (w.endsWith('हरू') || w.endsWith('हरु')))) { subj = '3p'; break; }
      }
      if (subj === '1s' && cand === 'छु') delta += 1.8;
      else if (subj === '2' && cand === 'छौ') delta += 1.8;
      else if (subj === '1p' && (cand === 'छौँ' || cand === 'छौं')) delta += 1.8;
      else if (subj === '3p' && cand === 'छन्') delta += 1.8;
    }
  }
  return delta;
}

export function rerankCandidates(cands, leftContext = [], rightContext = null, { roman = null, lm = null, ctxTable = null, lmLeftW = 0.35, lmRightW = 0.30, lmMargin = 4.5 } = {}) {
  const left = _ctxNormLeft(leftContext);
  const nxt = _ctxResolveRight(rightContext);
  if (cands.length < 2 || (!left.length && !nxt)) return cands.map(([w, s]) => [w, s]);

  const prev1 = left.length ? left[left.length - 1] : '';
  const prev2 = left.length >= 2 ? left[left.length - 2] : '';
  const romanL = roman ? String(roman).toLowerCase() : '';

  const work = cands.map(([w, s]) => [w, Number(s)]);
  const candSet = new Set(work.map(([w]) => w));
  const topSc = work[0][1];

  if ((romanL === 'din' || romanL === 'deen') && candSet.has('दिन') && !candSet.has('दीन')) {
    if (_CTX_DEEN.has(prev1) || _CTX_DEEN.has(nxt) || left.slice(-2).some((w) => _CTX_DEEN.has(w))) {
      work.push(['दीन', topSc - 9.5]);
      candSet.add('दीन');
    }
  } else if ((romanL === 'basna' || romanL === 'baasna') && candSet.has('बस्न') && !candSet.has('बास्ना')) {
    if (_CTX_BASNA_LEFT.has(prev1) || _CTX_BASNA_RIGHT.has(nxt)) {
      work.push(['बास्ना', topSc - 2.5]);
      candSet.add('बास्ना');
    }
  }

  const triBoost = new Map();
  if (prev2 && prev1) {
    const k2 = `${lmSkel(prev2)}\t${lmSkel(prev1)}`;
    const cur = _CTX_CURATED_TRIGRAMS.get(k2);
    if (cur) for (const [w] of cur) triBoost.set(w, 0.85);
    if (ctxTable) {
      for (const [w, q] of ctxTable.lookupTrigram(prev2, prev1)) {
        triBoost.set(w, Math.max(triBoost.get(w) || 0, 0.75 * (q / 65535.0)));
      }
    }
  }

  const scored = work.map(([w, sc], idx) => {
    let adj = sc + _ctxRuleDelta(w, candSet, prev1, prev2, left, nxt);
    if ((romanL === 'kti' && w === 'केटी') || (romanL === 'kta' && w === 'केटा')) adj += 2.5;
    if (triBoost.has(w)) adj += triBoost.get(w);
    if (lm) {
      if (prev1 && lmLeftW > 0) adj += lmLeftW * lm.lp(prev1, w, 0.85);
      if (nxt && lmRightW > 0) adj += lmRightW * lm.lp(w, nxt, 0.85);
    }
    return [adj, idx, w];
  });
  scored.sort((a, b) => (b[0] - a[0]) || (a[1] - b[1]));
  return scored.map(([adj, , w]) => [w, adj]);
}

function _cmpBytes(a, b) {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] - b[i];
  return a.length - b.length;
}

export function serializeCtx1(unigramNext, trigramNext = null, { maxPerKey = 8 } = {}) {
  const te = new TextEncoder();
  const vocabId = new Map();
  const vocabList = [];
  const intern = (w) => {
    let id = vocabId.get(w);
    if (id === undefined) { id = vocabList.length; vocabId.set(w, id); vocabList.push(w); }
    return id;
  };
  const uniEntries = [];
  for (const [k, vals] of (unigramNext instanceof Map ? unigramNext.entries() : Object.entries(unigramNext || {}))) {
    if (!k || !vals || !vals.length) continue;
    const top = [...vals].sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)).slice(0, maxPerKey);
    const mx = Math.max(...top.map((x) => x[1]));
    const scale = mx > 0 ? 65535.0 / mx : 1.0;
    const recs = top.map(([w, v]) => [intern(w), Math.max(1, Math.min(65535, Math.round(v * scale)))]);
    uniEntries.push([te.encode(k), recs]);
  }
  uniEntries.sort((a, b) => _cmpBytes(a[0], b[0]));

  const biEntries = [];
  for (const [k, vals] of (trigramNext instanceof Map ? trigramNext.entries() : Object.entries(trigramNext || {}))) {
    if (!k || !vals || !vals.length) continue;
    const top = [...vals].sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)).slice(0, maxPerKey);
    const mx = Math.max(...top.map((x) => x[1]));
    const scale = mx > 0 ? 65535.0 / mx : 1.0;
    const recs = top.map(([w, v]) => [intern(w), Math.max(1, Math.min(65535, Math.round(v * scale)))]);
    biEntries.push([te.encode(k), recs]);
  }
  biEntries.sort((a, b) => _cmpBytes(a[0], b[0]));

  const poolParts = [];
  let poolLen = 0;
  const pushPool = (bytes) => { const off = poolLen; poolParts.push(bytes); poolLen += bytes.length; return [off, bytes.length]; };
  const vocabSpans = vocabList.map((w) => pushPool(te.encode(w)));
  const uniKeySpans = uniEntries.map(([kb]) => pushPool(kb));
  const biKeySpans = biEntries.map(([kb]) => pushPool(kb));

  let recsCount = 0;
  for (const [, recs] of uniEntries) recsCount += recs.length;
  for (const [, recs] of biEntries) recsCount += recs.length;
  const recsBuf = new Uint8Array(recsCount * 6);
  const recsView = new DataView(recsBuf.buffer);
  let rPos = 0;
  const uniRecSpans = uniEntries.map(([, recs]) => {
    const off = rPos;
    for (const [wid, q] of recs) { recsView.setUint32(rPos, wid, true); recsView.setUint16(rPos + 4, q, true); rPos += 6; }
    return [off, recs.length];
  });
  const biRecSpans = biEntries.map(([, recs]) => {
    const off = rPos;
    for (const [wid, q] of recs) { recsView.setUint32(rPos, wid, true); recsView.setUint16(rPos + 4, q, true); rPos += 6; }
    return [off, recs.length];
  });

  const vocabOff = 40;
  const uniOff = vocabOff + vocabSpans.length * 6;
  const biOff = uniOff + uniEntries.length * 12;
  const recsOff = biOff + biEntries.length * 12;
  const poolOff = recsOff + recsBuf.byteLength;
  const out = new Uint8Array(poolOff + poolLen);
  const dv = new DataView(out.buffer);
  out.set([67, 84, 88, 49], 0); // CTX1
  dv.setUint16(4, 1, true);
  dv.setUint16(6, 0, true);
  dv.setUint32(8, vocabSpans.length, true);
  dv.setUint32(12, uniEntries.length, true);
  dv.setUint32(16, biEntries.length, true);
  dv.setUint32(20, vocabOff, true);
  dv.setUint32(24, uniOff, true);
  dv.setUint32(28, biOff, true);
  dv.setUint32(32, recsOff, true);
  dv.setUint32(36, poolOff, true);

  let pos = vocabOff;
  for (const [off, ln] of vocabSpans) { dv.setUint32(pos, off, true); dv.setUint16(pos + 4, ln, true); pos += 6; }
  pos = uniOff;
  for (let i = 0; i < uniEntries.length; i++) {
    dv.setUint32(pos, uniKeySpans[i][0], true); dv.setUint16(pos + 4, uniKeySpans[i][1], true);
    dv.setUint32(pos + 6, uniRecSpans[i][0], true); dv.setUint8(pos + 10, uniRecSpans[i][1]); dv.setUint8(pos + 11, 0);
    pos += 12;
  }
  pos = biOff;
  for (let i = 0; i < biEntries.length; i++) {
    dv.setUint32(pos, biKeySpans[i][0], true); dv.setUint16(pos + 4, biKeySpans[i][1], true);
    dv.setUint32(pos + 6, biRecSpans[i][0], true); dv.setUint8(pos + 10, biRecSpans[i][1]); dv.setUint8(pos + 11, 0);
    pos += 12;
  }
  out.set(recsBuf, recsOff);
  let pPos = poolOff;
  for (const part of poolParts) { out.set(part, pPos); pPos += part.length; }
  return out;
}

export class Ctx1Table {
  constructor(bytes) {
    const u8 = _toUint8Array(bytes);
    if (!u8 || u8.byteLength < 40 || u8[0] !== 67 || u8[1] !== 84 || u8[2] !== 88 || u8[3] !== 49) {
      throw new Error('Invalid CTX1 magic');
    }
    const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
    const ver = dv.getUint16(4, true);
    if (ver !== 1) throw new Error(`Unsupported CTX1 version: ${ver}`);
    this._u8 = u8;
    this._dv = dv;
    this._td = new TextDecoder();
    this._te = new TextEncoder();
    this.nVocab = dv.getUint32(8, true);
    this.nUni = dv.getUint32(12, true);
    this.nBi = dv.getUint32(16, true);
    this.vocabOff = dv.getUint32(20, true);
    this.uniOff = dv.getUint32(24, true);
    this.biOff = dv.getUint32(28, true);
    this.recsOff = dv.getUint32(32, true);
    this.poolOff = dv.getUint32(36, true);
    if (!(40 <= this.vocabOff && this.vocabOff <= this.uniOff && this.uniOff <= this.biOff && this.biOff <= this.recsOff && this.recsOff <= this.poolOff && this.poolOff <= u8.byteLength)) {
      throw new Error('Corrupt CTX1 section offsets');
    }
  }
  _vocabWord(wid) {
    const off = this._dv.getUint32(this.vocabOff + wid * 6, true);
    const ln = this._dv.getUint16(this.vocabOff + wid * 6 + 4, true);
    return this._td.decode(this._u8.subarray(this.poolOff + off, this.poolOff + off + ln));
  }
  _bsearch(tableOff, count, keyBytes) {
    let lo = 0, hi = count - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const base = tableOff + mid * 12;
      const koff = this._dv.getUint32(base, true);
      const kln = this._dv.getUint16(base + 4, true);
      const midSlice = this._u8.subarray(this.poolOff + koff, this.poolOff + koff + kln);
      const cmp = _cmpBytes(midSlice, keyBytes);
      if (cmp === 0) {
        const roff = this._dv.getUint32(base + 6, true);
        const rcnt = this._dv.getUint8(base + 10);
        const res = [];
        for (let i = 0; i < rcnt; i++) {
          const rb = this.recsOff + roff + i * 6;
          res.push([this._vocabWord(this._dv.getUint32(rb, true)), this._dv.getUint16(rb + 4, true)]);
        }
        return res;
      }
      if (cmp < 0) lo = mid + 1;
      else hi = mid - 1;
    }
    return [];
  }
  lookupBigram(prev1) {
    if (!prev1 || this.nUni === 0) return [];
    return this._bsearch(this.uniOff, this.nUni, this._te.encode(lmSkel(prev1)));
  }
  lookupTrigram(prev2, prev1) {
    if (!prev2 || !prev1 || this.nBi === 0) return [];
    return this._bsearch(this.biOff, this.nBi, this._te.encode(`${lmSkel(prev2)}\t${lmSkel(prev1)}`));
  }
}

export class NextWordPredictor {
  constructor({ lex = null, lexFreq = null, lm = null, ctxTable = null } = {}) {
    this.lex = lex;
    this.lm = lm;
    this.ctxTable = ctxTable;
    this._skelSurface = new Map();
    this._bigramCache = new Map();
    if (lexFreq instanceof Map) this._buildSurfaceMap(lexFreq);
  }
  _resolveSurface(nsk) {
    const cached = this._skelSurface.get(nsk);
    if (cached !== undefined) return cached;
    let bestW = null, bestF = -1;
    if (this.lex && this.lex.full && typeof this.lex.full.get === 'function') {
      const cands = this.lex.full.get(dkey(nsk));
      if (cands && cands.length) {
        for (const rawW of cands) {
          const w = _ctxAcademyNorm(rawW);
          if (!isValidNextWord(w) || lmSkel(w) !== nsk) continue;
          const f = Number(this.lex.freq ? (this.lex.freq.get(rawW) || 0) : 0) + (w !== rawW ? 1 : 0);
          if (bestW === null || f > bestF || (f === bestF && w < bestW)) {
            bestW = w; bestF = f;
          }
        }
      }
    }
    if (bestW === null) {
      const cand = _ctxAcademyNorm(nsk);
      if (isValidNextWord(cand)) bestW = cand;
    }
    if (this._skelSurface.size > 32768) this._skelSurface.clear();
    this._skelSurface.set(nsk, bestW);
    return bestW;
  }
  _buildSurfaceMap(lexFreq) {
    const best = new Map();
    for (const [rawW, freq] of lexFreq.entries()) {
      const w = _ctxAcademyNorm(rawW);
      if (!isValidNextWord(w)) continue;
      const sk = lmSkel(w);
      const effFreq = Number(freq) + (w !== rawW ? 1 : 0);
      const cur = best.get(sk);
      if (!cur || effFreq > cur[1] || (effFreq === cur[1] && w < cur[0])) {
        best.set(sk, [w, effFreq]);
      }
    }
    for (const [sk, [w]] of best) this._skelSurface.set(sk, w);
  }
  _lmBigramsForSkel(prevSk) {
    const cached = this._bigramCache.get(prevSk);
    if (cached !== undefined) return cached;
    const out = [];
    if (this.lm && typeof this.lm.bigramsFor === 'function') {
      const items = this.lm.bigramsFor(prevSk);
      if (items && items.length) {
        const seen = new Set();
        for (const [nsk, cnt] of items) {
          const surf = this._resolveSurface(nsk);
          if (surf && !seen.has(surf) && isValidNextWord(surf)) {
            seen.add(surf);
            out.push([surf, Math.log1p(Number(cnt))]);
            if (out.length >= 12) break;
          }
        }
      }
    }
    if (this._bigramCache.size > 16384) this._bigramCache.clear();
    this._bigramCache.set(prevSk, out);
    return out;
  }
  predictNext(leftContext = [], limit = 3) {
    const k = Math.max(1, Math.trunc(limit));
    const left = _ctxNormLeft(leftContext);
    if (!left.length) return _CTX_DEFAULT_STARTERS.slice(0, k);

    const prev1 = left[left.length - 1];
    const prev2 = left.length >= 2 ? left[left.length - 2] : '';
    const sk1 = lmSkel(prev1);
    const sk2 = prev2 ? lmSkel(prev2) : '';
    const scores = new Map();
    const addCand = (rawW, sc) => {
      const w = _ctxAcademyNorm(rawW);
      if (!isValidNextWord(w) || w === prev1) return;
      scores.set(w, (scores.get(w) || 0) + sc);
    };

    if (sk2) {
      const tri = _CTX_CURATED_TRIGRAMS.get(`${sk2}\t${sk1}`);
      if (tri) for (const [w, sc] of tri) addCand(w, 3.0 * sc);
      if (this.ctxTable) {
        for (const [w, q] of this.ctxTable.lookupTrigram(prev2, prev1)) addCand(w, 25.0 * (q / 65535.0));
      }
    }
    const bi = _CTX_CURATED_BIGRAMS.get(sk1);
    if (bi) for (const [w, sc] of bi) addCand(w, 2.0 * sc);

    if (this.ctxTable) {
      for (const [w, q] of this.ctxTable.lookupBigram(prev1)) addCand(w, 12.0 * (q / 65535.0));
    } else if (this.lm) {
      for (const [w, sc] of this._lmBigramsForSkel(sk1)) addCand(w, sc);
    }

    const ranked = [...scores.entries()].sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    const out = ranked.slice(0, k).map(([w]) => w);
    if (out.length < k) {
      for (const fb of _CTX_DEFAULT_FALLBACK_NEXT) {
        if (fb !== prev1 && !out.includes(fb)) {
          out.push(fb);
          if (out.length >= k) break;
        }
      }
    }
    return out;
  }
}

// ----------------------------------------------------------------------------- 2D QWERTY Spatial Touch & Glide Typing

export const DEFAULT_QWERTY_KEYS = Object.freeze({
  q: [0.5, 0.5], w: [1.5, 0.5], e: [2.5, 0.5], r: [3.5, 0.5], t: [4.5, 0.5],
  y: [5.5, 0.5], u: [6.5, 0.5], i: [7.5, 0.5], o: [8.5, 0.5], p: [9.5, 0.5],
  a: [0.75, 1.5], s: [1.75, 1.5], d: [2.75, 1.5], f: [3.75, 1.5], g: [4.75, 1.5],
  h: [5.75, 1.5], j: [6.75, 1.5], k: [7.75, 1.5], l: [8.75, 1.5],
  z: [1.25, 2.5], x: [2.25, 2.5], c: [3.25, 2.5], v: [4.25, 2.5], b: [5.25, 2.5],
  n: [6.25, 2.5], m: [7.25, 2.5],
});

const _SPATIAL_GRID_W = 10.0;
const _SPATIAL_GRID_H = 3.0;
const _GLIDE_RESAMPLE_N = 24;
const _GLIDE_MAX_LEX_WORDS = 12000;

export class QwertyLayout {
  constructor({ keys = null, width = _SPATIAL_GRID_W, height = _SPATIAL_GRID_H } = {}) {
    this.width = width > 0 ? Number(width) : _SPATIAL_GRID_W;
    this.height = height > 0 ? Number(height) : _SPATIAL_GRID_H;
    const base = keys || DEFAULT_QWERTY_KEYS;
    const sx = _SPATIAL_GRID_W / this.width;
    const sy = _SPATIAL_GRID_H / this.height;
    this.keys = new Map();
    for (const [k, xy] of Object.entries(base)) {
      const lc = k.toLowerCase();
      if (lc.length === 1 && lc >= 'a' && lc <= 'z') {
        this.keys.set(lc, [Number(xy[0]) * sx, Number(xy[1]) * sy]);
      }
    }
    this._sortedKeys = [...this.keys.entries()]
      .sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
      .map(([ch, [x, y]]) => [ch, x, y]);
  }
  toGrid(x, y, normalized = false) {
    if (normalized) return [Number(x) * _SPATIAL_GRID_W, Number(y) * _SPATIAL_GRID_H];
    return [Number(x) * (_SPATIAL_GRID_W / this.width), Number(y) * (_SPATIAL_GRID_H / this.height)];
  }
  keyCenter(ch, normalized = false) {
    const pt = this.keys.get(String(ch || '').toLowerCase());
    if (!pt) return null;
    if (normalized) return [pt[0] / _SPATIAL_GRID_W, pt[1] / _SPATIAL_GRID_H];
    return [pt[0] * (this.width / _SPATIAL_GRID_W), pt[1] * (this.height / _SPATIAL_GRID_H)];
  }
  nearestKeys(x, y, { normalized = false, sigmaX = 0.55, sigmaY = 0.65, maxKeys = 3, maxDist = 1.65 } = {}) {
    const [gx, gy] = this.toGrid(x, y, normalized);
    const sx = sigmaX > 1e-6 ? Number(sigmaX) : 0.55;
    const sy = sigmaY > 1e-6 ? Number(sigmaY) : 0.65;
    const invSx2 = 1.0 / (sx * sx);
    const invSy2 = 1.0 / (sy * sy);
    const scored = [];
    for (let i = 0; i < this._sortedKeys.length; i++) {
      const [ch, kx, ky] = this._sortedKeys[i];
      const dx = gx - kx, dy = gy - ky;
      const dist = Math.hypot(dx, dy);
      const d2 = dx * dx * invSx2 + dy * dy * invSy2;
      scored.push([d2, dist, ch]);
    }
    if (!scored.length) return [];
    scored.sort((a, b) => (a[0] - b[0]) || (a[1] - b[1]) || (a[2] < b[2] ? -1 : a[2] > b[2] ? 1 : 0));
    const bestD2 = scored[0][0];
    const limit = Math.max(1, Math.trunc(maxKeys));
    const out = [];
    for (let idx = 0; idx < scored.length; idx++) {
      const [d2, dist, ch] = scored[idx];
      if (idx > 0 && dist > maxDist) continue;
      out.push([ch, -0.5 * (d2 - bestD2), dist]);
      if (out.length >= limit) break;
    }
    return out;
  }
  nearestString(taps, { normalized = false, sigmaX = 0.55, sigmaY = 0.65 } = {}) {
    let s = '';
    let maxD = 0.0;
    for (const pt of taps) {
      const nk = this.nearestKeys(pt[0], pt[1], { normalized, sigmaX, sigmaY, maxKeys: 1 });
      if (nk.length) {
        s += nk[0][0];
        if (nk[0][2] > maxD) maxD = nk[0][2];
      }
    }
    return [s, maxD];
  }
  isCleanTapSequence(taps, { normalized = false, eps = 1e-4 } = {}) {
    const [s, maxD] = this.nearestString(taps, { normalized });
    return [maxD <= eps, s];
  }
}

export const DEFAULT_LAYOUT = new QwertyLayout();

export function spatialKeyHypotheses(
  taps,
  {
    layout = null,
    normalized = false,
    sigmaX = 0.55,
    sigmaY = 0.65,
    maxKeysPerTap = 3,
    maxDist = 1.65,
    beamWidth = 32,
    maxHypotheses = 24,
    minRelLp = -6.5,
  } = {},
) {
  if (!taps || !taps.length) return [];
  const lay = layout || DEFAULT_LAYOUT;
  const perTap = [];
  let s0 = '';
  for (const pt of taps) {
    const nk = lay.nearestKeys(pt[0], pt[1], { normalized, sigmaX, sigmaY, maxKeys: maxKeysPerTap, maxDist });
    if (!nk.length) continue;
    s0 += nk[0][0];
    perTap.push(nk.filter(([, lp]) => lp >= minRelLp).map(([ch, lp]) => [ch, lp]));
  }
  if (!perTap.length) return [];

  let beam = [[0.0, '']];
  const bw = Math.max(1, Math.trunc(beamWidth));
  for (const choices of perTap) {
    const nxt = new Map();
    for (const [prevLp, prevS] of beam) {
      const nextLen = prevS.length + 1;
      for (const [ch, relLp] of choices) {
        const newLp = prevLp + relLp;
        const cand = prevS + ch;
        if (newLp < minRelLp && cand !== s0.slice(0, nextLen)) continue;
        const old = nxt.get(cand);
        if (old === undefined || newLp > old) nxt.set(cand, newLp);
      }
    }
    beam = [...nxt.entries()]
      .sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
      .slice(0, bw)
      .map(([s, lp]) => [lp, s]);
  }

  const byStr = new Map(beam.map(([lp, s]) => [s, lp]));
  byStr.set(s0, 0.0);
  return [...byStr.entries()]
    .sort((a, b) => (b[1] - a[1]) || ((a[0] === s0 ? 0 : 1) - (b[0] === s0 ? 0 : 1)) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
    .slice(0, Math.max(1, Math.trunc(maxHypotheses)));
}

const _DEVA_CONS_MAP = {
  'क': 'k', 'ख': 'kh', 'ग': 'g', 'घ': 'gh', 'ङ': 'ng',
  'च': 'ch', 'छ': 'chh', 'ज': 'j', 'झ': 'jh', 'ञ': 'n',
  'ट': 't', 'ठ': 'th', 'ड': 'd', 'ढ': 'dh', 'ण': 'n',
  'त': 't', 'थ': 'th', 'द': 'd', 'ध': 'dh', 'न': 'n',
  'प': 'p', 'फ': 'ph', 'ब': 'b', 'भ': 'bh', 'म': 'm',
  'य': 'y', 'र': 'r', 'ल': 'l', 'व': 'b',
  'श': 'sh', 'ष': 'sh', 'स': 's', 'ह': 'h', 'ळ': 'l',
};
const _DEVA_INDEP_VOWEL_MAP = {
  'अ': 'a', 'आ': 'a', 'इ': 'i', 'ई': 'i', 'उ': 'u', 'ऊ': 'u',
  'ऋ': 'ri', 'ए': 'e', 'ऐ': 'ai', 'ओ': 'o', 'औ': 'au',
};
const _DEVA_MATRA_MAP = {
  'ा': 'a', 'ि': 'i', 'ी': 'i', 'ु': 'u', 'ू': 'u', 'ृ': 'ri',
  'े': 'e', 'ै': 'ai', 'ो': 'o', 'ौ': 'au', 'ॉ': 'o',
};
const _DEVA_LABIAL_SET = new Set(['प', 'फ', 'ब', 'भ', 'म']);
const _DEVA_NUKTA_PRE = {
  '\u0958': 'क', '\u0959': 'ख', '\u095a': 'ग', '\u095b': 'ज',
  '\u095c': 'ड', '\u095d': 'ढ', '\u095e': 'फ',
};

export function devaToRoman(word) {
  const norm = String(word || '').normalize('NFC');
  const chars = [];
  for (const c of norm) {
    if (c === '\u093c') continue;
    chars.push(_DEVA_NUKTA_PRE[c] || c);
  }
  const n = chars.length;
  const out = [];
  let i = 0;
  while (i < n) {
    const ch = chars[i];
    if (i + 2 < n && ch === 'क' && chars[i + 1] === '्' && chars[i + 2] === 'ष') {
      out.push('ksh');
      i += 3;
      if (i < n) {
        if (_DEVA_MATRA_MAP[chars[i]]) { out.push(_DEVA_MATRA_MAP[chars[i]]); i++; }
        else if (chars[i] === '्') { i++; }
        else { out.push('a'); }
      }
      continue;
    }
    if (i + 2 < n && ch === 'ज' && chars[i + 1] === '्' && chars[i + 2] === 'ञ') {
      out.push('gy');
      i += 3;
      if (i < n) {
        if (_DEVA_MATRA_MAP[chars[i]]) { out.push(_DEVA_MATRA_MAP[chars[i]]); i++; }
        else if (chars[i] === '्') { i++; }
        else { out.push('a'); }
      }
      continue;
    }
    if (_DEVA_CONS_MAP[ch]) {
      out.push(_DEVA_CONS_MAP[ch]);
      const nxt = i + 1 < n ? chars[i + 1] : '';
      if (nxt === '्') {
        i += 2;
      } else if (_DEVA_MATRA_MAP[nxt]) {
        out.push(_DEVA_MATRA_MAP[nxt]);
        i += 2;
      } else {
        const isLast = (i + 1 === n) || (i + 2 === n && (chars[i + 1] === 'ं' || chars[i + 1] === 'ँ' || chars[i + 1] === 'ः'));
        const prevWasHalant = i >= 1 && chars[i - 1] === '्';
        if (!isLast || prevWasHalant || ch === 'य') out.push('a');
        i += 1;
      }
    } else if (_DEVA_INDEP_VOWEL_MAP[ch]) {
      out.push(_DEVA_INDEP_VOWEL_MAP[ch]);
      i += 1;
    } else if (ch === 'ं' || ch === 'ँ') {
      const nxt = i + 1 < n ? chars[i + 1] : '';
      if (ch === 'ं') out.push(_DEVA_LABIAL_SET.has(nxt) ? 'm' : 'n');
      else if (_DEVA_LABIAL_SET.has(nxt)) out.push('m');
      else if (i + 1 < n) out.push('n');
      i += 1;
    } else if (ch === 'ः') {
      out.push('h');
      i += 1;
    } else {
      i += 1;
    }
  }
  return out.join('').replace(/[^a-z]/g, '');
}

function _dedupConsecutive(s) {
  if (!s) return '';
  let out = s[0];
  for (let i = 1; i < s.length; i++) {
    if (s[i] !== out[out.length - 1]) out += s[i];
  }
  return out;
}

export function resamplePolyline(points, n = _GLIDE_RESAMPLE_N) {
  if (!points || !points.length) return [[], 0.0];
  const clean = [[Number(points[0][0]), Number(points[0][1])]];
  for (let i = 1; i < points.length; i++) {
    const fx = Number(points[i][0]), fy = Number(points[i][1]);
    const prev = clean[clean.length - 1];
    if (Math.hypot(fx - prev[0], fy - prev[1]) > 1e-6) clean.push([fx, fy]);
  }
  if (clean.length === 1 || n <= 1) {
    return [Array.from({ length: Math.max(1, n) }, () => clean[0]), 0.0];
  }
  const cum = [0.0];
  for (let i = 1; i < clean.length; i++) {
    cum.push(cum[i - 1] + Math.hypot(clean[i][0] - clean[i - 1][0], clean[i][1] - clean[i - 1][1]));
  }
  const total = cum[cum.length - 1];
  if (total <= 1e-6) return [Array.from({ length: n }, () => clean[0]), 0.0];
  const out = new Array(n);
  const step = total / (n - 1);
  let segIdx = 0;
  for (let k = 0; k < n; k++) {
    const target = Math.min(total, k * step);
    while (segIdx + 1 < cum.length - 1 && cum[segIdx + 1] < target) segIdx++;
    const d0 = cum[segIdx], d1 = cum[segIdx + 1], denom = d1 - d0;
    const t = denom > 1e-9 ? (target - d0) / denom : 0.0;
    const [x0, y0] = clean[segIdx], [x1, y1] = clean[segIdx + 1];
    out[k] = [x0 + t * (x1 - x0), y0 + t * (y1 - y0)];
  }
  return [out, total];
}

export function normalizeShape(points) {
  if (!points || !points.length) return [];
  const n = points.length;
  let cx = 0, cy = 0, minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (let i = 0; i < n; i++) {
    const x = points[i][0], y = points[i][1];
    cx += x; cy += y;
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  cx /= n; cy /= n;
  const invS = 1.0 / Math.max(maxX - minX, maxY - minY, 1.0);
  const out = new Array(n);
  for (let i = 0; i < n; i++) out[i] = [(points[i][0] - cx) * invS, (points[i][1] - cy) * invS];
  return out;
}

export function detectCorners(resampled, cosThresh = 0.72) {
  const m = resampled.length;
  if (m === 0) return [];
  if (m <= 3) return [resampled[0], resampled[m - 1]];
  const corners = [resampled[0]];
  for (let i = 2; i < m - 2; i++) {
    const vx1 = resampled[i][0] - resampled[i - 2][0];
    const vy1 = resampled[i][1] - resampled[i - 2][1];
    const vx2 = resampled[i + 2][0] - resampled[i][0];
    const vy2 = resampled[i + 2][1] - resampled[i][1];
    const l1 = Math.hypot(vx1, vy1), l2 = Math.hypot(vx2, vy2);
    if (l1 > 1e-4 && l2 > 1e-4) {
      const cosA = (vx1 * vx2 + vy1 * vy2) / (l1 * l2);
      if (cosA < cosThresh) {
        const last = corners[corners.length - 1];
        if (Math.hypot(resampled[i][0] - last[0], resampled[i][1] - last[1]) >= 0.45) {
          corners.push(resampled[i]);
        }
      }
    }
  }
  const end = resampled[m - 1], last = corners[corners.length - 1];
  if (Math.hypot(end[0] - last[0], end[1] - last[1]) > 1e-4) corners.push(end);
  return corners;
}

export function elasticKeyAlign(keyPts, pathPts) {
  const kLen = keyPts.length, mLen = pathPts.length;
  if (kLen === 0 || mLen === 0) return 10.0;
  if (kLen === 1) {
    const [kx, ky] = keyPts[0];
    let best = Infinity;
    for (let j = 0; j < mLen; j++) {
      const d = Math.hypot(kx - pathPts[j][0], ky - pathPts[j][1]);
      if (d < best) best = d;
    }
    return best;
  }
  let prev = new Float64Array(mLen);
  const [kx0, ky0] = keyPts[0];
  for (let j = 0; j < mLen; j++) {
    prev[j] = Math.hypot(kx0 - pathPts[j][0], ky0 - pathPts[j][1]) + 0.35 * j;
  }
  let cur = new Float64Array(mLen);
  for (let i = 1; i < kLen; i++) {
    const [kx, ky] = keyPts[i];
    let runningMin = prev[0];
    for (let j = 0; j < mLen; j++) {
      if (prev[j] < runningMin) runningMin = prev[j];
      cur[j] = runningMin + Math.hypot(kx - pathPts[j][0], ky - pathPts[j][1]);
    }
    const tmp = prev; prev = cur; cur = tmp;
  }
  let best = prev[mLen - 1];
  if (mLen >= 2 && prev[mLen - 2] + 0.35 < best) best = prev[mLen - 2] + 0.35;
  return best / kLen;
}

export class GlideIndex {
  constructor(lex, direct = null, { layout = null, maxLexWords = _GLIDE_MAX_LEX_WORDS } = {}) {
    this.layout = layout || DEFAULT_LAYOUT;
    this.buckets = Array.from({ length: 26 * 26 }, () => []);
    this.singleKey = [];
    const seen = new Set();

    const add = (roman, word, freq, isDirect) => {
      const rl = String(roman || '').toLowerCase().replace(/[^a-z]/g, '');
      if (!rl) return;
      const geom = _dedupConsecutive(rl);
      if (!geom) return;
      const keyPts = [];
      for (let i = 0; i < geom.length; i++) {
        const pt = this.layout.keys.get(geom[i]);
        if (!pt) return;
        keyPts.push(pt);
      }
      const pairKey = `${geom}\t${word}`;
      if (seen.has(pairKey)) return;
      seen.add(pairKey);
      const [pts, pathLen] = resamplePolyline(keyPts, _GLIDE_RESAMPLE_N);
      const normPts = normalizeShape(pts);
      const startKey = geom.charCodeAt(0) - 97;
      const endKey = geom.charCodeAt(geom.length - 1) - 97;
      const tpl = { roman: rl, geom, word, freq, isDirect, startKey, endKey, keyPts, pts, normPts, pathLen };
      if (geom.length === 1) this.singleKey.push(tpl);
      else this.buckets[startKey * 26 + endKey].push(tpl);
    };

    if (direct) {
      const entries = direct instanceof Map ? [...direct.entries()] : Object.entries(direct);
      entries.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      for (const [rom, targets] of entries) {
        if (!/^[A-Za-z]+$/.test(rom) || !targets || !targets.length) continue;
        const w0 = targets[0];
        if (w0.includes(' ')) continue;
        const f0 = Math.max(500, lex && lex.freq ? (lex.freq.get(w0) || 500) : 500);
        add(rom, w0, f0, true);
      }
    }

    if (lex && lex.freq) {
      let count = 0;
      for (const [w, f] of lex.freq.entries()) {
        if (count >= maxLexWords) break;
        count++;
        if (!w || w.length < 2) continue;
        const rom = devaToRoman(w);
        if (rom.length >= 2) {
          add(rom, w, Number(f), false);
          if (w.includes('व') && rom.includes('b')) add(rom.replaceAll('b', 'w'), w, Number(f), false);
          if (w.includes('फ') && rom.includes('ph')) add(rom.replaceAll('ph', 'f'), w, Number(f), false);
        }
      }
    }
  }

  decodePath(path, { normalized = false, limit = 5 } = {}) {
    if (!path || !path.length) return [];
    const lay = this.layout;
    const gridPts = path.map((p) => lay.toGrid(p[0], p[1], normalized));
    const [resampled, totalLen] = resamplePolyline(gridPts, _GLIDE_RESAMPLE_N);
    if (!resampled.length) return [];

    const startPt = resampled[0], endPt = resampled[_GLIDE_RESAMPLE_N - 1];
    const startKeys = lay.nearestKeys(startPt[0], startPt[1], { maxKeys: 4, maxDist: 1.85 });
    const endKeys = lay.nearestKeys(endPt[0], endPt[1], { maxKeys: 4, maxDist: 1.85 });
    if (!startKeys.length || !endKeys.length) return [];

    const cands = [];
    if (totalLen < 0.75) {
      const sSet = new Set(startKeys.slice(0, 2).map(([ch]) => ch.charCodeAt(0) - 97));
      for (const tpl of this.singleKey) if (sSet.has(tpl.startKey)) cands.push(tpl);
    }
    for (const [skCh] of startKeys) {
      const si = (skCh.charCodeAt(0) - 97) * 26;
      for (const [ekCh] of endKeys) {
        const b = this.buckets[si + (ekCh.charCodeAt(0) - 97)];
        for (let i = 0; i < b.length; i++) cands.push(b[i]);
      }
    }
    if (!cands.length) return [];

    const invN = 1.0 / _GLIDE_RESAMPLE_N;
    const [sx0, sy0] = startPt, [ex0, ey0] = endPt;
    const stage1 = new Array(cands.length);
    for (let c = 0; c < cands.length; c++) {
      const tpl = cands[c];
      const t0 = tpl.keyPts[0], t1 = tpl.keyPts[tpl.keyPts.length - 1];
      const dAnchor2 = (sx0 - t0[0]) ** 2 + (sy0 - t0[1]) ** 2 + (ex0 - t1[0]) ** 2 + (ey0 - t1[1]) ** 2;
      let locSum = 0.0;
      const tpts = tpl.pts;
      for (let i = 0; i < _GLIDE_RESAMPLE_N; i++) {
        locSum += Math.hypot(resampled[i][0] - tpts[i][0], resampled[i][1] - tpts[i][1]);
      }
      const locDist = locSum * invN;
      const lenRatio = Math.abs(totalLen - tpl.pathLen) / Math.max(totalLen, tpl.pathLen, 1.0);
      const s1 = -1.6 * dAnchor2 - 2.2 * locDist - 3.5 * lenRatio + 0.22 * Math.log1p(tpl.freq) + (tpl.isDirect ? 0.6 : 0.0);
      stage1[c] = [s1, tpl, dAnchor2, locDist, lenRatio];
    }
    stage1.sort((a, b) => (b[0] - a[0]) || (a[1].word < b[1].word ? -1 : a[1].word > b[1].word ? 1 : 0));
    const topStage1 = stage1.slice(0, 36);

    const qNorm = normalizeShape(resampled);
    const corners = detectCorners(resampled, 0.72);
    const bestByWord = new Map();
    for (let idx = 0; idx < topStage1.length; idx++) {
      const [, tpl, dAnchor2, locDist, lenRatio] = topStage1[idx];
      const elDist = elasticKeyAlign(tpl.keyPts, resampled);
      let cornerDist = 0.0;
      if (corners.length) {
        let cSum = 0.0;
        for (let ci = 0; ci < corners.length; ci++) {
          const [cx, cy] = corners[ci];
          let minD = Infinity;
          for (let ki = 0; ki < tpl.keyPts.length; ki++) {
            const d = Math.hypot(cx - tpl.keyPts[ki][0], cy - tpl.keyPts[ki][1]);
            if (d < minD) minD = d;
          }
          cSum += minD;
        }
        cornerDist = cSum / corners.length;
      }
      let shSum = 0.0;
      const tn = tpl.normPts;
      for (let i = 0; i < _GLIDE_RESAMPLE_N; i++) {
        shSum += Math.hypot(qNorm[i][0] - tn[i][0], qNorm[i][1] - tn[i][1]);
      }
      const shapeDist = shSum * invN;
      const score = -1.8 * dAnchor2
        - 1.9 * locDist
        - 2.8 * elDist
        - 2.0 * cornerDist
        - 1.5 * shapeDist
        - 3.4 * lenRatio
        + 0.22 * Math.log1p(tpl.freq)
        + (tpl.isDirect ? 0.75 : 0.0);
      const prev = bestByWord.get(tpl.word);
      if (!prev || score > prev[0]) bestByWord.set(tpl.word, [score, tpl.roman]);
    }

    return [...bestByWord.entries()]
      .map(([w, [sc, rom]]) => [w, sc, rom])
      .sort((a, b) => (b[1] - a[1]) || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
      .slice(0, Math.max(1, Math.trunc(limit)));
  }
}
