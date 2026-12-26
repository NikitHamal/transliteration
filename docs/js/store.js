// Persistent settings, learned word choices ("dictionary") and autosaved documents. All local.
const K = 'tlm.v2.';
const load = (k, d) => { try { const v = localStorage.getItem(K + k); return v == null ? d : JSON.parse(v); } catch { return d; } };
const save = (k, v) => { try { localStorage.setItem(K + k, JSON.stringify(v)); } catch { /* storage full or blocked */ } };

const defaults = { lang: 'ne', theme: null, autojoin: true, ctx: true, digits: true, learn: true, chatKeep: true, mode: 'byakaran', engine: 'v8_compact', fs: 18, typing: 'ne', view: 'write', preetiPreview: false, stripHtml: false, legacyFont: 'auto' };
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
const pk = (lang, tok) => `${lang}:${tok.toLowerCase()}`;
export const prefs = {
  get: (lang, tok) => (S.learn ? learned[pk(lang, tok)] : undefined),
  put(lang, tok, word) { learned[pk(lang, tok)] = word; save('prefs', learned); },
  remove(lang, tok) { if (pk(lang, tok) in learned) { delete learned[pk(lang, tok)]; save('prefs', learned); } },
  removeKey(key) { delete learned[key]; save('prefs', learned); },
  entries: () => Object.entries(learned).map(([k, w]) => ({ key: k, lang: k.slice(0, k.indexOf(':')), roman: k.slice(k.indexOf(':') + 1), word: w })),
  clear() { learned = {}; save('prefs', learned); },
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
