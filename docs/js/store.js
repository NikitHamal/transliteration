import {
  DICT_VERSION, MAX_PREFS, MAX_EN_WORDS, MAX_IMPORT_BYTES, ROMAN_KEY_RE,
  validateMapping, validateEnWord,
  serializeDictionaryJson, serializeDictionaryTsv,
  parseDictionaryJson, parseDictionaryTsv, parseDictionaryText,
  mergeDictionary, trimObjectToCap, formatImportSummary,
} from './dictionary.js';

// Persistent settings, learned word choices ("dictionary") and autosaved documents. All local.
const K = 'tlm.v2.';
const load = (k, d) => { try { const v = localStorage.getItem(K + k); return v == null ? d : JSON.parse(v); } catch { return d; } };
const save = (k, v) => { try { localStorage.setItem(K + k, JSON.stringify(v)); } catch { /* storage full or blocked */ } };

const defaults = { lang: 'ne', theme: null, autojoin: true, ctx: true, digits: true, learn: true, chatKeep: true, mode: 'byakaran', engine: 'standard', byakaranEnabled: false, byakaranPreset: 'balanced', fs: 18, typing: 'ne', view: 'write', preetiPreview: false, stripHtml: false, legacyFont: 'auto' };
export const S = { ...defaults, ...load('settings', {}) };
// migrate the old 26px default (only if the user never changed the size themselves)
if (!S.fsSet && (S.fs === 26 || S.fs === 22)) S.fs = defaults.fs;
if (S.view !== 'write' && S.view !== 'convert') S.view = defaults.view;
const subs = new Set();
export function set(patch) {
  if ('view' in patch && patch.view !== 'write' && patch.view !== 'convert') {
    const { view: _ignored, ...rest } = patch;
    patch = rest;
  }
  Object.assign(S, patch); if ('fs' in patch) S.fsSet = true; save('settings', S); subs.forEach((f) => f(patch));
}
export const onChange = (f) => { subs.add(f); return () => subs.delete(f); };

let learned = load('prefs', {});
let keptEn = load('enWords', {});
if (Array.isArray(keptEn)) keptEn = Object.fromEntries(keptEn.map((w) => [String(w).toLowerCase(), 1]));
if (!keptEn || typeof keptEn !== 'object') keptEn = {};
const pk = (lang, tok) => `${lang}:${String(tok || '').toLowerCase()}`;
const ek = (tok) => String(tok || '').trim().toLowerCase();

export const prefs = {
  get: (lang, tok) => (S.learn ? learned[pk(lang, tok)] : undefined),
  put(lang, tok, word) {
    const key = pk(lang, tok);
    delete learned[key];
    learned[key] = word;
    trimObjectToCap(learned, MAX_PREFS);
    save('prefs', learned);
    const eKey = ek(tok);
    if (eKey in keptEn) {
      delete keptEn[eKey];
      save('enWords', keptEn);
    }
  },
  remove(lang, tok) { if (pk(lang, tok) in learned) { delete learned[pk(lang, tok)]; save('prefs', learned); } },
  removeKey(key) { if (key in learned) { delete learned[key]; save('prefs', learned); } },
  entries: () => Object.entries(learned).map(([k, w]) => ({ key: k, lang: k.slice(0, k.indexOf(':')), roman: k.slice(k.indexOf(':') + 1), word: w })),
  clear() { learned = {}; save('prefs', learned); },
};

export const enWords = {
  has: (tok) => (S.learn ? !!keptEn[ek(tok)] : false),
  put(tok, lang = S.lang) {
    const key = ek(tok);
    if (!key) return;
    delete keptEn[key];
    keptEn[key] = 1;
    trimObjectToCap(keptEn, MAX_EN_WORDS);
    save('enWords', keptEn);
    const pKey = pk(lang, key);
    if (pKey in learned) {
      delete learned[pKey];
      save('prefs', learned);
    }
  },
  remove(tok) {
    const key = ek(tok);
    if (key in keptEn) {
      delete keptEn[key];
      save('enWords', keptEn);
    }
  },
  entries: () => Object.keys(keptEn),
  clear() { keptEn = {}; save('enWords', keptEn); },
};

export function exportDictionary(format = 'json') {
  const data = { pref: learned, enWords: keptEn };
  return format === 'tsv' ? serializeDictionaryTsv(data) : serializeDictionaryJson(data);
}

export function importDictionary(text, { format, defaultLang = S.lang } = {}) {
  const parsed = parseDictionaryText(text, { format, defaultLang });
  if (!parsed.ok) return parsed;
  const merged = mergeDictionary({
    currentPref: learned,
    currentEn: keptEn,
    importedPref: parsed.pref,
    importedEn: parsed.enWords,
    defaultLang,
    keySep: ':',
    lowercasePrefKeys: true,
    maxPrefs: MAX_PREFS,
    maxEnWords: MAX_EN_WORDS,
  });
  learned = merged.pref;
  keptEn = merged.enWords;
  save('prefs', learned);
  save('enWords', keptEn);
  return {
    ok: true,
    summary: { ...merged.summary, skipped: parsed.skipped },
  };
}

export {
  DICT_VERSION, MAX_PREFS, MAX_EN_WORDS, MAX_IMPORT_BYTES, ROMAN_KEY_RE,
  validateMapping, validateEnWord,
  serializeDictionaryJson, serializeDictionaryTsv,
  parseDictionaryJson, parseDictionaryTsv, parseDictionaryText,
  mergeDictionary, formatImportSummary,
};

export const doc = { get: (name, d = '') => load('doc.' + name, d), set: (name, v) => save('doc.' + name, v) };
export const cases = { get: () => load('cases', []), set: (v) => save('cases', v) };

// Document library: several drafts, one active. Migrates the legacy single document.
let lib = load('lib', null);
if (!lib || !lib.docs?.length) { lib = { active: 'd1', docs: [{ id: 'd1', text: load('doc.write', ''), t: Date.now() }] }; save('lib', lib); }
const mk = () => ({ id: 'd' + Date.now().toString(36) + Math.random().toString(36).slice(2, 5), text: '', t: Date.now() });
export const library = {
  list: () => [...lib.docs].sort((a, b) => b.t - a.t),
  active: () => lib.docs.find((d) => d.id === lib.active) || lib.docs[0],
  setText(text) { const d = library.active(); if (d.text === text) return; d.text = text; d.t = Date.now(); save('lib', lib); },
  create() { const d = mk(); lib.docs.push(d); lib.active = d.id; save('lib', lib); return d; },
  open(id) { if (lib.docs.some((d) => d.id === id)) { lib.active = id; save('lib', lib); } return library.active(); },
  remove(id) {
    lib.docs = lib.docs.filter((d) => d.id !== id);
    if (!lib.docs.length) lib.docs.push(mk());
    if (!lib.docs.some((d) => d.id === lib.active)) lib.active = library.list()[0].id;
    save('lib', lib); return library.active();
  },
};
