// Shared custom dictionary schema, validation, conflict resolution, and JSON/TSV import/export.
// Single source of truth for both Web Write (docs/js/store.js, docs/app.js) and the Chrome Extension (extension/options.js).

export const DICT_VERSION = 1;
export const MAX_PREFS = 5000;
export const MAX_EN_WORDS = 3000;
export const MAX_IMPORT_BYTES = 2 * 1024 * 1024; // 2 MiB guard against UI freezes / storage quota errors
export const ROMAN_KEY_RE = /^[A-Za-z'][A-Za-z0-9']*$/;
export const VALID_LANGS = new Set(['ne', 'hi']);

export function normalizeLang(lang, fallback = 'ne') {
  const s = String(lang || '').trim().toLowerCase();
  if (VALID_LANGS.has(s)) return s;
  return VALID_LANGS.has(fallback) ? fallback : 'ne';
}

export function isValidRomanKey(key) {
  if (typeof key !== 'string') return false;
  const s = key.trim();
  return s.length > 0 && s.length <= 128 && ROMAN_KEY_RE.test(s);
}

export function validateMapping(lang, roman, word) {
  const cleanLang = String(lang || '').trim().toLowerCase();
  if (!VALID_LANGS.has(cleanLang)) return { ok: false, error: 'Language must be ne or hi' };
  const cleanRoman = String(roman || '').trim();
  if (!isValidRomanKey(cleanRoman)) return { ok: false, error: 'Roman key must use ASCII letters, digits, or apostrophes' };
  const cleanWord = String(word || '').replace(/[\r\n\t]/g, ' ').trim();
  if (!cleanWord) return { ok: false, error: 'Devanagari value cannot be empty' };
  if (cleanWord.length > 256) return { ok: false, error: 'Devanagari value is too long' };
  return { ok: true, lang: cleanLang, roman: cleanRoman, word: cleanWord };
}

export function validateEnWord(word) {
  const clean = String(word || '').trim().toLowerCase();
  if (!isValidRomanKey(clean)) return { ok: false, error: 'English word must use ASCII letters, digits, or apostrophes' };
  return { ok: true, word: clean };
}

export function parsePrefKey(rawKey, defaultLang = 'ne') {
  const s = String(rawKey || '').trim();
  if (!s) return null;
  let sep = s.indexOf('|');
  if (sep < 0) sep = s.indexOf(':');
  if (sep > 0) {
    const lang = s.slice(0, sep).trim().toLowerCase();
    const roman = s.slice(sep + 1).trim();
    if (!VALID_LANGS.has(lang) || !isValidRomanKey(roman)) return null;
    return { lang, roman };
  }
  if (!isValidRomanKey(s)) return null;
  return { lang: normalizeLang(defaultLang), roman: s };
}

export function toCanonicalPrefMap(prefObj, defaultLang = 'ne') {
  const out = {};
  if (!prefObj || typeof prefObj !== 'object') return out;
  for (const [k, v] of Object.entries(prefObj)) {
    const parsed = parsePrefKey(k, defaultLang);
    if (!parsed) continue;
    const val = String(v || '').replace(/[\r\n\t]/g, ' ').trim();
    if (!val) continue;
    out[`${parsed.lang}|${parsed.roman}`] = val;
  }
  return out;
}

export function toCanonicalEnList(enWords) {
  const seen = new Set();
  const out = [];
  const items = Array.isArray(enWords)
    ? enWords
    : (enWords && typeof enWords === 'object' ? Object.keys(enWords) : []);
  for (const item of items) {
    const res = validateEnWord(item);
    if (res.ok && !seen.has(res.word)) {
      seen.add(res.word);
      out.push(res.word);
    }
  }
  return out;
}

/**
 * Serialize dictionary to canonical shared JSON schema:
 * { version: 1, pref: { "ne|roman": "देवनागरी" }, enWords: ["word"] }
 */
export function serializeDictionaryJson({ pref = {}, enWords = [] } = {}) {
  const payload = {
    version: DICT_VERSION,
    pref: toCanonicalPrefMap(pref),
    enWords: toCanonicalEnList(enWords),
  };
  return JSON.stringify(payload, null, 2);
}

/**
 * Serialize dictionary to TSV:
 * Header: type\tlang\troman\tword
 * Rows:
 *   pref\t<lang>\t<roman>\t<word>
 *   en\t\t<word>\t
 */
export function serializeDictionaryTsv({ pref = {}, enWords = [] } = {}) {
  const lines = ['type\tlang\troman\tword'];
  const canonicalPref = toCanonicalPrefMap(pref);
  for (const [k, word] of Object.entries(canonicalPref)) {
    const sep = k.indexOf('|');
    const lang = k.slice(0, sep);
    const roman = k.slice(sep + 1);
    const safeWord = String(word).replace(/[\r\n\t]/g, ' ').trim();
    lines.push(`pref\t${lang}\t${roman}\t${safeWord}`);
  }
  for (const w of toCanonicalEnList(enWords)) {
    lines.push(`en\t\t${w}\t`);
  }
  return lines.join('\n') + '\n';
}

function byteLength(text) {
  if (typeof TextEncoder !== 'undefined') return new TextEncoder().encode(text).length;
  return text.length * 2;
}

export function parseDictionaryJson(text, { defaultLang = 'ne', maxBytes = MAX_IMPORT_BYTES } = {}) {
  if (typeof text !== 'string') return { ok: false, error: 'Invalid input', pref: {}, enWords: [], skipped: 0 };
  if (byteLength(text) > maxBytes) {
    return { ok: false, error: `File exceeds ${(maxBytes / (1024 * 1024)).toFixed(1)} MB limit`, pref: {}, enWords: [], skipped: 0 };
  }
  let data;
  try {
    data = JSON.parse(text);
  } catch {
    return { ok: false, error: 'Invalid JSON file', pref: {}, enWords: [], skipped: 0 };
  }
  if (!data || typeof data !== 'object' || Array.isArray(data)) {
    return { ok: false, error: 'JSON root must be an object with pref and/or enWords', pref: {}, enWords: [], skipped: 0 };
  }
  if (data.version != null && (typeof data.version !== 'number' || data.version < 1)) {
    return { ok: false, error: 'Unsupported dictionary version', pref: {}, enWords: [], skipped: 0 };
  }

  const pref = {};
  const enSet = new Set();
  let skipped = 0;

  const rawPref = data.pref ?? data.prefs;
  if (rawPref != null) {
    if (typeof rawPref !== 'object' || Array.isArray(rawPref)) {
      return { ok: false, error: 'Field "pref" must be an object', pref: {}, enWords: [], skipped: 0 };
    }
    for (const [k, v] of Object.entries(rawPref)) {
      const parsed = parsePrefKey(k, defaultLang);
      if (!parsed || typeof v !== 'string') { skipped++; continue; }
      const checked = validateMapping(parsed.lang, parsed.roman, v);
      if (!checked.ok) { skipped++; continue; }
      pref[`${checked.lang}|${checked.roman}`] = checked.word;
    }
  }

  const rawEn = data.enWords;
  if (rawEn != null) {
    let items;
    if (Array.isArray(rawEn)) items = rawEn;
    else if (typeof rawEn === 'object') items = Object.keys(rawEn);
    else return { ok: false, error: 'Field "enWords" must be an array or object', pref: {}, enWords: [], skipped: 0 };

    for (const item of items) {
      if (typeof item !== 'string') { skipped++; continue; }
      const checked = validateEnWord(item);
      if (!checked.ok) { skipped++; continue; }
      enSet.add(checked.word);
    }
  }

  if (rawPref == null && rawEn == null) {
    return { ok: false, error: 'JSON must contain "pref" or "enWords"', pref: {}, enWords: [], skipped: 0 };
  }

  return { ok: true, pref, enWords: [...enSet], skipped };
}

export function parseDictionaryTsv(text, { defaultLang = 'ne', maxBytes = MAX_IMPORT_BYTES } = {}) {
  if (typeof text !== 'string') return { ok: false, error: 'Invalid input', pref: {}, enWords: [], skipped: 0 };
  if (byteLength(text) > maxBytes) {
    return { ok: false, error: `File exceeds ${(maxBytes / (1024 * 1024)).toFixed(1)} MB limit`, pref: {}, enWords: [], skipped: 0 };
  }
  const fallbackLang = normalizeLang(defaultLang);
  const pref = {};
  const enSet = new Set();
  let skipped = 0;

  const lines = text.replace(/^\uFEFF/, '').split(/\r?\n/);
  for (let idx = 0; idx < lines.length; idx++) {
    const raw = lines[idx];
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const cols = raw.split('\t').map((c) => c.trim());
    // Skip header row
    if (idx === 0 && cols[0].toLowerCase() === 'type' && cols[1]?.toLowerCase() === 'lang') continue;
    if (cols[0].toLowerCase() === 'type' && cols[1]?.toLowerCase() === 'lang' && cols[2]?.toLowerCase() === 'roman') continue;

    const tag = cols[0].toLowerCase();
    if (tag === 'pref') {
      if (cols.length < 4) { skipped++; continue; }
      const checked = validateMapping(cols[1], cols[2], cols[3]);
      if (!checked.ok) { skipped++; continue; }
      pref[`${checked.lang}|${checked.roman}`] = checked.word;
    } else if (tag === 'en' || tag === 'enword') {
      // Support both `en\t\tword\t` (canonical 4-col) and `en\tword` (2-col)
      const candidate = cols.length >= 3 && cols[2] ? cols[2] : (cols[1] || '');
      const checked = validateEnWord(candidate);
      if (!checked.ok) { skipped++; continue; }
      enSet.add(checked.word);
    } else if (cols.length === 3 && VALID_LANGS.has(tag)) {
      const checked = validateMapping(cols[0], cols[1], cols[2]);
      if (!checked.ok) { skipped++; continue; }
      pref[`${checked.lang}|${checked.roman}`] = checked.word;
    } else if (cols.length === 2) {
      const checked = validateMapping(fallbackLang, cols[0], cols[1]);
      if (!checked.ok) { skipped++; continue; }
      pref[`${checked.lang}|${checked.roman}`] = checked.word;
    } else {
      skipped++;
    }
  }

  return { ok: true, pref, enWords: [...enSet], skipped };
}

export function parseDictionaryText(text, { format, defaultLang = 'ne', maxBytes = MAX_IMPORT_BYTES } = {}) {
  const fmt = String(format || '').trim().toLowerCase();
  if (fmt === 'json') return parseDictionaryJson(text, { defaultLang, maxBytes });
  if (fmt === 'tsv') return parseDictionaryTsv(text, { defaultLang, maxBytes });
  const trimmed = String(text || '').replace(/^\uFEFF/, '').trimStart();
  if (trimmed.startsWith('{')) return parseDictionaryJson(text, { defaultLang, maxBytes });
  return parseDictionaryTsv(text, { defaultLang, maxBytes });
}

export function trimObjectToCap(obj, max) {
  const keys = Object.keys(obj);
  const excess = Math.max(0, keys.length - max);
  for (let i = 0; i < excess; i++) delete obj[keys[i]];
  return excess;
}

/**
 * Merge imported dictionary entries into current storage with conflict resolution and cap enforcement.
 * `keySep` controls the pref key separator ('|' for extension, ':' for Web Write).
 * `lowercasePrefKeys` controls whether Roman keys in pref are lowercased (true for Web Write, false for extension).
 */
export function mergeDictionary({
  currentPref = {},
  currentEn = {},
  importedPref = {},
  importedEn = [],
  defaultLang = 'ne',
  keySep = '|',
  lowercasePrefKeys = false,
  maxPrefs = MAX_PREFS,
  maxEnWords = MAX_EN_WORDS,
} = {}) {
  const langDefault = normalizeLang(defaultLang);
  const nextPref = { ...currentPref };
  const nextEn = Array.isArray(currentEn)
    ? Object.fromEntries(currentEn.map((w) => [String(w).toLowerCase(), 1]))
    : { ...currentEn };

  let addedPrefs = 0;
  let updatedPrefs = 0;
  let addedEn = 0;

  // Apply imported Devanagari mappings (removes conflicting English word)
  for (const [k, word] of Object.entries(importedPref || {})) {
    const parsed = parsePrefKey(k, langDefault);
    if (!parsed) continue;
    const roman = lowercasePrefKeys ? parsed.roman.toLowerCase() : parsed.roman;
    const targetKey = `${parsed.lang}${keySep}${roman}`;
    const existed = targetKey in nextPref;
    if (!existed) {
      addedPrefs++;
    } else if (nextPref[targetKey] !== word) {
      updatedPrefs++;
    }
    if (existed) delete nextPref[targetKey]; // refresh insertion order
    nextPref[targetKey] = word;
    delete nextEn[parsed.roman.toLowerCase()];
  }

  // Apply imported English words (removes conflicting pref for active/default language)
  const enList = Array.isArray(importedEn) ? importedEn : Object.keys(importedEn || {});
  for (const rawWord of enList) {
    const checked = validateEnWord(rawWord);
    if (!checked.ok) continue;
    const w = checked.word;
    if (!(w in nextEn)) addedEn++;
    else delete nextEn[w];
    nextEn[w] = 1;
    // Remove conflicting pref in defaultLang (exact lowercase and case-insensitive matches)
    for (const pk of Object.keys(nextPref)) {
      const sep = pk.indexOf(keySep);
      if (sep < 0) continue;
      const pkLang = pk.slice(0, sep);
      const pkRoman = pk.slice(sep + 1);
      if (pkLang === langDefault && pkRoman.toLowerCase() === w) {
        delete nextPref[pk];
      }
    }
  }

  const truncatedPrefs = trimObjectToCap(nextPref, maxPrefs);
  const truncatedEn = trimObjectToCap(nextEn, maxEnWords);

  return {
    pref: nextPref,
    enWords: nextEn,
    summary: {
      addedPrefs,
      updatedPrefs,
      addedEn,
      truncatedPrefs,
      truncatedEn,
    },
  };
}

export function formatImportSummary({ addedPrefs = 0, updatedPrefs = 0, addedEn = 0, skipped = 0, truncatedPrefs = 0, truncatedEn = 0 } = {}) {
  const parts = [];
  if (addedPrefs) parts.push(`${addedPrefs} mapping${addedPrefs === 1 ? '' : 's'} added`);
  if (updatedPrefs) parts.push(`${updatedPrefs} updated`);
  if (addedEn) parts.push(`${addedEn} English word${addedEn === 1 ? '' : 's'} added`);
  if (!parts.length) parts.push('No new entries added');
  if (skipped) parts.push(`${skipped} malformed row${skipped === 1 ? '' : 's'} skipped`);
  const trunc = [];
  if (truncatedPrefs) trunc.push(`${truncatedPrefs} mapping${truncatedPrefs === 1 ? '' : 's'} dropped (5,000 cap)`);
  if (truncatedEn) trunc.push(`${truncatedEn} English word${truncatedEn === 1 ? '' : 's'} dropped (3,000 cap)`);
  const warning = trunc.length ? `Storage limit reached: ${trunc.join(', ')}.` : '';
  return { text: parts.join(' · '), warning };
}
