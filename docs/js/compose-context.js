// Shared sentence-context ranking and Nepali vibhakti auto-join helpers.
// Single source of truth for docs/ (ES module) and extension/engine/compose-context.js (IIFE via scripts/build_package.mjs).
export const DEVA_RE = /[\u0900-\u097F]/;

export const JOIN_DEFAULT = [
  'ले', 'लाई', 'मा', 'बाट', 'देखि', 'सम्म', 'सँग', 'सँगै', 'भन्दा',
  'हरू', 'हरु', 'का', 'की', 'को', 'हरूलाई', 'हरूमा', 'हरूको', 'हरूले',
  'हरूका', 'हरूबाट', 'हरूसँग', 'प्रति', 'तिर', 'मै',
];

export const JOIN_SET = new Set(JOIN_DEFAULT);

export function contextWordsBefore(before, maxWords = 6) {
  if (!before || typeof before !== 'string' || maxWords <= 0) return [];
  if (!/\s$/.test(before)) return [];
  const tail = before.split(/[।?!\n]/).pop().trim();
  if (!tail) return [];
  return tail.split(/\s+/).filter((w) => DEVA_RE.test(w)).slice(-maxWords);
}

export function analyzedCandidates(segs, word) {
  if (!Array.isArray(segs) || !segs.length || !word) return null;
  const last = segs[segs.length - 1];
  if (!last || !last.word || last.src !== word || !Array.isArray(last.alts) || !last.alts.length) return null;
  return [last.out, ...last.alts].filter(Boolean);
}

export function mergeContextCandidates(ctxList, plain = [], max = 5) {
  if (!Array.isArray(ctxList) || !ctxList.length || max <= 0) return null;
  const out = [];
  const seen = new Set();
  for (const cand of ctxList) {
    if (!cand || seen.has(cand)) continue;
    seen.add(cand);
    out.push(cand);
    if (out.length >= max) return out;
  }
  if (!out.length) return null;
  if (Array.isArray(plain)) {
    for (const cand of plain) {
      if (!cand || seen.has(cand)) continue;
      seen.add(cand);
      out.push(cand);
      if (out.length >= max) break;
    }
  }
  return out;
}

export function shouldAutoJoin(beforeWord, candidate, lang = 'ne') {
  if (lang !== 'ne' || !candidate || !JOIN_SET.has(candidate)) return false;
  if (!beforeWord || typeof beforeWord !== 'string' || beforeWord.length < 2) return false;
  const sep = beforeWord[beforeWord.length - 1];
  if (sep !== ' ' && sep !== '\u00a0') return false;
  return DEVA_RE.test(beforeWord[beforeWord.length - 2]);
}
