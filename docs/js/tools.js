// Pure text tools: word and sentence hit-testing, Devanagari to Roman, cleanup transforms, statistics.
export const WORD_RE = /[\u0900-\u0963\u0966-\u097F\u200c\u200dA-Za-z0-9']+/g;
export const DEVA = /[\u0900-\u097F]/;
const NOT_WORD = /[^\u0900-\u0963\u0966-\u097F\u200c\u200dA-Za-z0-9']/;
const DIG = '०१२३४५६७८९';

export function wordAt(text, i) {
  let s = Math.min(i, text.length), e = s;
  while (s > 0 && !NOT_WORD.test(text[s - 1])) s--;
  while (e < text.length && !NOT_WORD.test(text[e])) e++;
  return e > s ? { start: s, end: e, text: text.slice(s, e) } : null;
}
export function sentenceAt(text, i) {
  const stop = /[।?!\n.]/;
  let s = Math.min(i, text.length), e = s;
  while (s > 0 && !stop.test(text[s - 1])) s--;
  while (e < text.length && !stop.test(text[e])) e++;
  if (e < text.length && text[e] !== '\n') e++;
  while (s < e && /\s/.test(text[s])) s++;
  return { start: s, end: e, text: text.slice(s, e) };
}
export function lineAt(text, i) {
  const s = text.lastIndexOf('\n', i - 1) + 1; let e = text.indexOf('\n', i); if (e < 0) e = text.length;
  return { start: s, end: e, text: text.slice(s, e) };
}

/* ---------- Devanagari to Roman ---------- */
const C = { 'क': 'k', 'ख': 'kh', 'ग': 'g', 'घ': 'gh', 'ङ': 'ng', 'च': 'ch', 'छ': 'chh', 'ज': 'j', 'झ': 'jh', 'ञ': 'ny', 'ट': 't', 'ठ': 'th', 'ड': 'd', 'ढ': 'dh', 'ण': 'n', 'त': 't', 'थ': 'th', 'द': 'd', 'ध': 'dh', 'न': 'n', 'प': 'p', 'फ': 'ph', 'ब': 'b', 'भ': 'bh', 'म': 'm', 'य': 'y', 'र': 'r', 'ल': 'l', 'व': 'b', 'श': 'sh', 'ष': 'sh', 'स': 's', 'ह': 'h', 'क्ष': 'ksh', 'त्र': 'tr', 'ज्ञ': 'gy' };
const V = { 'अ': 'a', 'आ': 'aa', 'इ': 'i', 'ई': 'i', 'उ': 'u', 'ऊ': 'u', 'ऋ': 'ri', 'ए': 'e', 'ऐ': 'ai', 'ओ': 'o', 'औ': 'au' };
const M = { 'ा': 'a', 'ि': 'i', 'ी': 'i', 'ु': 'u', 'ू': 'u', 'ृ': 'ri', 'े': 'e', 'ै': 'ai', 'ो': 'o', 'ौ': 'au' };
const SIGN = { 'ं': 'n', 'ँ': 'n', 'ः': 'h', '।': '.', '॥': '.' };
export function romanizeWord(w) {
  const ch = [...w]; let out = '';
  for (let i = 0; i < ch.length; i++) {
    let c = ch[i];
    const tri = ch[i] + ch[i + 1] + ch[i + 2];
    if (tri === 'क्ष' || tri === 'त्र' || tri === 'ज्ञ') { c = tri; i += 2; }
    if (c in C) {
      const nx = ch[i + 1];
      if (nx === '्') { out += C[c]; i++; continue; }
      if (nx && nx in M) { out += C[c] + M[nx]; i++; continue; }
      const last = i === ch.length - 1 || (i === ch.length - 2 && (ch[i + 1] in SIGN));
      const cluster = i > 0 && ch[i - 1] === '्';
      out += last && !cluster && ch.length > 1 ? C[c] : C[c] + 'a';
      if (last && ch.length === 1) continue;
    } else if (c in V) out += V[c];
    else if (c in SIGN) out += SIGN[c];
    else if (DIG.includes(c)) out += DIG.indexOf(c);
    else if (c === '\u200c' || c === '\u200d' || c === '्') continue;
    else out += c;
  }
  return out;
}
export const romanize = (text) => text.replace(WORD_RE, (w) => (DEVA.test(w) ? romanizeWord(w) : w)).replace(/।/g, '.');

/* ---------- transforms ---------- */
export const toNepaliDigits = (t) => t.replace(/[0-9]/g, (d) => DIG[+d]);
export const toLatinDigits = (t) => t.replace(/[०-९]/g, (d) => String(DIG.indexOf(d)));
export function fixPunct(t) {
  return t.split('\n').map((l) => l
    .replace(/([\u0900-\u0963\u0966-\u097F])\s*\.(?=\s|$)/g, '$1।')
    .replace(/[ \t]+([।?!,;:])/g, '$1')
    .replace(/([।?!,;:])(?=[\u0900-\u097FA-Za-z])/g, '$1 ')
    .replace(/[ \t]{2,}/g, ' ').replace(/[ \t]+$/g, '').replace(/^[ \t]+(?=\S)/, (m) => m)).join('\n');
}
export function joinVibhakti(t, join) {
  return t.replace(/([\u0900-\u097F]+)[ \t]+([\u0900-\u097F]+)/g, (m, a, b) => (join.has(b) && !/[।॥]$/.test(a) ? a + b : m));
}
export const trimSpaces = (t) => t.split('\n').map((l) => l.trim().replace(/[ \t]{2,}/g, ' ')).join('\n');
export const removeBlank = (t) => t.split('\n').filter((l) => l.trim()).join('\n');
export const dedupeLines = (t) => { const s = new Set(); return t.split('\n').filter((l) => { if (!l.trim()) return true; if (s.has(l)) return false; s.add(l); return true; }).join('\n'); };
export const sortLines = (t) => t.split('\n').sort((a, b) => a.localeCompare(b, 'ne')).join('\n');
export const oneSentencePerLine = (t) => t.replace(/([।?!])\s+/g, '$1\n');

export function stats(t) {
  const words = t.match(WORD_RE) || [], freq = new Map();
  for (const w of words) freq.set(w, (freq.get(w) || 0) + 1);
  const sentences = t.split(/[।?!.]+/).filter((s) => s.trim()).length;
  const paragraphs = t.split(/\n\s*\n|\n/).filter((s) => s.trim()).length;
  const top = [...freq].filter(([w]) => w.length > 1).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, 8);
  return { words: words.length, chars: [...t].length, noSpace: [...t.replace(/\s/g, '')].length, sentences, paragraphs, unique: freq.size, minutes: words.length / 180, top };
}
export const ago = (t) => {
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 60) return 'now'; if (s < 3600) return Math.floor(s / 60) + 'm'; if (s < 86400) return Math.floor(s / 3600) + 'h'; return Math.floor(s / 86400) + 'd';
};
