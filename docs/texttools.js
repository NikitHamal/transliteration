// Nepali writing tools for text that is already typed. Runs fully offline.
//   fix(text)     spelling (hrasva/dirgha, ब/व, dropped halanta, हरु), postpositions and honorific verbs written apart,
//                 danda and punctuation spacing
//   formal(text)  तिमी/तँ and ऊ/उनी speech raised to the तपाईं/उहाँ register, verbs conjugated to match
//   summary(text) extractive summary: keeps the sentences that carry the paragraph's main words
// Rules: texttools.json. Word frequencies: the transliteration lexicon (lex_ne.tsv), passed in as a Map.
// Output matches the Android keyboard and desktop engines exactly (tests/texttools_vectors.json).

const TOKEN = /[ऀ-ॣॱ-ॿ‌‍]+|[0-9०-९]+|\s+|./gsu;
const WORD = /^[ऀ-ॣॱ-ॿ]+$/u;
const DEV_WORD = /[ऀ-ॣॱ-ॿ]+/gu;
const SPACE = /^\s+$/u;
const SPLIT = /(?<=[।?!॥])\s+|\n+/u;
const NASAL = /[ङञणन]्/gu;
const SENT_END = new Set(['।', '?', '!', '\n', '॥']);
const FINAL_NEXT = new Set(['न', 'है', 'ल', 'त', ',']);
const AFTER_PUNCT = new Set(['।', '?', '!', ',']);
const SUBJ_EXCLUDE = ['को', 'का', 'की', 'लाई', 'सँग'];
const PERFECT_AUX3 = new Set(['छ', 'छन्', 'थियो', 'थिए']);
const PARTICIPLES = [['ेको', true], ['ेका', true], ['ेकी', true], ['एको', false], ['एका', false], ['एकी', false]];
const HD = { 'ी': 'ि', 'ू': 'ु', 'ई': 'इ', 'ऊ': 'उ', 'ँ': 'ं', 'श': 'स', 'ष': 'स' };

export const norm = (s) => s.normalize('NFC').replaceAll('र्‍', 'र्');
export const tokens = (s) => s.match(TOKEN) || [];
export const isWord = (t) => t.length > 0 && WORD.test(t);
const isSpace = (t) => t.length > 0 && SPACE.test(t);
export const hdkey = (w) => { let o = ''; for (const ch of w.normalize('NFC')) o += HD[ch] || ch; return o.replace(NASAL, 'ं'); };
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

export async function createTextToolsFrom({ rules, transliterator, loadLexicon }) {
  const freq = transliterator?.lex?.ne?.freq || parseLexiconFreq(await loadLexicon());
  return new TextTools(rules, freq);
}

export class TextTools {
  /** rules: parsed texttools.json; freq: Map word -> count (the lexicon's). */
  constructor(rules, freq) {
    this.F = rules.formal; this.X = rules.fix; this.S = rules.summary; this.freq = freq;
    const ends = (a) => a.map(([s, k, h]) => ({ s, c: k === 'c', h })).sort((x, y) => y.s.length - x.s.length);   // stable
    this.endings2 = ends(this.F.endings2); this.endings3 = ends(this.F.endings3);
    this.pronSuffixes = new Set(this.F.pron_suffixes); this.fpp = new Set(this.F.first_person_plural);
    this.post = new Set(this.X.postpositions); this.honAux = new Set(this.X.honorific_aux);
    this.punctSpace = new Set(this.X.space_before_punct); this.qKo = new Set(this.X.question_ko); this.qCop = new Set(this.X.copula_after_question);
    this.stop = new Set(this.S.stop);
    // fixkey -> most frequent spelling; only words that can win a snap or out-rank a halanta candidate matter
    const floor = Math.min(this.X.snap_min_tgt_freq, this.X.halanta_min_freq);
    const rows = [...freq].filter(([, c]) => c >= floor).sort((a, b) => b[1] - a[1] || cmpStr(a[0], b[0]));
    this.best = new Map();
    for (const [w] of rows) { const k = fixkey(w); if (!this.best.has(k)) this.best.set(k, w); }
  }

  static async load(rulesUrl, freq) { return new TextTools(await (await fetch(rulesUrl)).json(), freq); }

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
  fixWord(w0) {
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
      const t = this.best.get(fixkey(w)) ?? null, h = w + '्', fh = this.f(h);   // h: a dropped halanta, पढ्छन -> पढ्छन्
      if ('नतदमक'.includes(w[w.length - 1]) && fh >= X.halanta_min_freq && fh >= X.snap_ratio * fw && fh > this.f(t)) return h;
      const ft = this.f(t);
      // a rare spelling snaps to a far more common one with the same sounds; an anusvara/chandrabindu swap is a style choice
      if (t != null && t !== w && ft >= X.snap_min_tgt_freq && (fw <= X.snap_max_src_freq || ft >= X.snap_ratio * fw) &&
        t.replaceAll('ँ', 'ं') !== w.replaceAll('ँ', 'ं')) return t;
    }
    return w;
  }

  fix(text) {
    const toks = tokens(norm(text)), n = toks.length, nw = toks.slice();
    for (let i = 0; i < n; i++) {
      const w = toks[i];
      if (isWord(w)) nw[i] = this.fixWord(w);
      else if ((w === '|' || w === '.') && i > 0 && (i + 1 === n || isSpace(toks[i + 1]))) {
        const j = !isSpace(toks[i - 1]) || w === '.' ? i - 1 : i - 2;   // a pipe or full stop closing a Devanagari sentence is a danda
        if (j >= 0 && isWord(toks[j]) && !(w === '.' && j !== i - 1)) nw[i] = '।';
      }
    }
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
    return nw.join('');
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
