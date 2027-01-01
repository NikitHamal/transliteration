import {
  MAX_PREFS, MAX_EN_WORDS, MAX_IMPORT_BYTES,
  validateMapping, validateEnWord,
  serializeDictionaryJson, serializeDictionaryTsv,
  parseDictionaryText, mergeDictionary, trimObjectToCap, formatImportSummary,
} from './engine/dictionary.js';

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};

const state = {
  tab: 'pref',      // 'pref' | 'en'
  langFilter: 'all', // 'all' | 'ne' | 'hi'
  activeLang: 'ne',
  query: '',
  pref: {},
  enWords: {},
  editingKey: null,
  confirmClear: false,
};

function showError(msg) {
  const errEl = $('formError');
  if (!errEl) return;
  errEl.textContent = msg || '';
  errEl.hidden = !msg;
}

function showBanner(text, { warning = '', kind = 'ok' } = {}) {
  const b = $('statusBanner');
  if (!b) return;
  b.className = `banner ${kind}`;
  $('statusText').textContent = text || '';
  const w = $('statusWarning');
  w.textContent = warning || '';
  w.hidden = !warning;
  b.hidden = !text;
}

function hideBanner() {
  const b = $('statusBanner');
  if (b) b.hidden = true;
}

function parseEntry(key, word) {
  const sep = key.indexOf('|');
  if (sep < 0) return { key, lang: 'ne', roman: key, word };
  return { key, lang: key.slice(0, sep), roman: key.slice(sep + 1), word };
}

function prefList() {
  const q = state.query.trim().toLowerCase();
  const out = [];
  for (const [key, word] of Object.entries(state.pref || {})) {
    const entry = parseEntry(key, word);
    if (state.langFilter !== 'all' && entry.lang !== state.langFilter) continue;
    if (q && !entry.roman.toLowerCase().includes(q) && !String(entry.word).toLowerCase().includes(q)) continue;
    out.push(entry);
  }
  return out.reverse();
}

function enList() {
  const q = state.query.trim().toLowerCase();
  const out = [];
  for (const word of Object.keys(state.enWords || {})) {
    if (q && !word.toLowerCase().includes(q)) continue;
    out.push(word);
  }
  return out.reverse();
}

async function saveDict(pref, enWords) {
  state.pref = { ...pref };
  state.enWords = { ...enWords };
  await chrome.storage.local.set({ pref: state.pref, enWords: state.enWords });
  render();
}

async function addMapping(lang, roman, word) {
  const checked = validateMapping(lang, roman, word);
  if (!checked.ok) { showError(checked.error); return false; }
  showError('');
  const nextPref = { ...state.pref };
  const nextEn = { ...state.enWords };
  const key = `${checked.lang}|${checked.roman}`;
  delete nextPref[key];
  nextPref[key] = checked.word;
  delete nextEn[checked.roman.toLowerCase()];
  const dropped = trimObjectToCap(nextPref, MAX_PREFS);
  await saveDict(nextPref, nextEn);
  if (dropped) {
    showBanner(`Saved “${checked.roman} → ${checked.word}”.`, {
      warning: `Storage limit reached: ${dropped} oldest mapping${dropped === 1 ? '' : 's'} dropped (5,000 cap).`,
      kind: 'warn',
    });
  }
  return true;
}

async function updateMapping(oldKey, lang, roman, word) {
  const checked = validateMapping(lang, roman, word);
  if (!checked.ok) { showError(checked.error); return false; }
  showError('');
  const nextPref = { ...state.pref };
  const nextEn = { ...state.enWords };
  delete nextPref[oldKey];
  const newKey = `${checked.lang}|${checked.roman}`;
  delete nextPref[newKey];
  nextPref[newKey] = checked.word;
  delete nextEn[checked.roman.toLowerCase()];
  trimObjectToCap(nextPref, MAX_PREFS);
  state.editingKey = null;
  await saveDict(nextPref, nextEn);
  return true;
}

async function deleteMapping(key) {
  const nextPref = { ...state.pref };
  delete nextPref[key];
  if (state.editingKey === key) state.editingKey = null;
  await saveDict(nextPref, state.enWords);
}

async function addEnglishWord(word) {
  const checked = validateEnWord(word);
  if (!checked.ok) { showError(checked.error); return false; }
  showError('');
  const nextPref = { ...state.pref };
  const nextEn = { ...state.enWords };
  delete nextEn[checked.word];
  nextEn[checked.word] = 1;
  // Remove conflicting pref in active language (exact or case-insensitive)
  const targetLang = state.langFilter !== 'all' ? state.langFilter : state.activeLang;
  for (const k of Object.keys(nextPref)) {
    const parsed = parseEntry(k, nextPref[k]);
    if (parsed.lang === targetLang && parsed.roman.toLowerCase() === checked.word) {
      delete nextPref[k];
    }
  }
  const dropped = trimObjectToCap(nextEn, MAX_EN_WORDS);
  await saveDict(nextPref, nextEn);
  if (dropped) {
    showBanner(`Saved English word “${checked.word}”.`, {
      warning: `Storage limit reached: ${dropped} oldest English word${dropped === 1 ? '' : 's'} dropped (3,000 cap).`,
      kind: 'warn',
    });
  }
  return true;
}

async function updateEnglishWord(oldWord, newWord) {
  const checked = validateEnWord(newWord);
  if (!checked.ok) { showError(checked.error); return false; }
  showError('');
  const nextPref = { ...state.pref };
  const nextEn = { ...state.enWords };
  delete nextEn[oldWord];
  delete nextEn[checked.word];
  nextEn[checked.word] = 1;
  const targetLang = state.langFilter !== 'all' ? state.langFilter : state.activeLang;
  for (const k of Object.keys(nextPref)) {
    const parsed = parseEntry(k, nextPref[k]);
    if (parsed.lang === targetLang && parsed.roman.toLowerCase() === checked.word) {
      delete nextPref[k];
    }
  }
  trimObjectToCap(nextEn, MAX_EN_WORDS);
  state.editingKey = null;
  await saveDict(nextPref, nextEn);
  return true;
}

async function deleteEnglishWord(word) {
  const nextEn = { ...state.enWords };
  delete nextEn[word];
  if (state.editingKey === word) state.editingKey = null;
  await saveDict(state.pref, nextEn);
}

async function clearActiveTab() {
  state.confirmClear = false;
  state.editingKey = null;
  if (state.tab === 'pref') {
    if (state.langFilter === 'all') {
      await saveDict({}, state.enWords);
      showBanner('Cleared all custom mappings.');
    } else {
      const nextPref = {};
      for (const [k, v] of Object.entries(state.pref)) {
        if (parseEntry(k, v).lang !== state.langFilter) nextPref[k] = v;
      }
      await saveDict(nextPref, state.enWords);
      showBanner(`Cleared all ${state.langFilter === 'hi' ? 'Hinglish' : 'Nepali'} mappings.`);
    }
  } else {
    await saveDict(state.pref, {});
    showBanner('Cleared all English words.');
  }
}

function downloadFile(name, content, mime) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

function stamp() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}`;
}

export async function importText(text, { format } = {}) {
  const parsed = parseDictionaryText(text, {
    format,
    defaultLang: state.activeLang,
    maxBytes: MAX_IMPORT_BYTES,
  });
  if (!parsed.ok) {
    showBanner(parsed.error || 'Import failed', { kind: 'err' });
    return parsed;
  }
  const merged = mergeDictionary({
    currentPref: state.pref,
    currentEn: state.enWords,
    importedPref: parsed.pref,
    importedEn: parsed.enWords,
    defaultLang: state.activeLang,
    keySep: '|',
    lowercasePrefKeys: false,
    maxPrefs: MAX_PREFS,
    maxEnWords: MAX_EN_WORDS,
  });
  await saveDict(merged.pref, merged.enWords);
  const fullSummary = { ...merged.summary, skipped: parsed.skipped };
  const formatted = formatImportSummary(fullSummary);
  showBanner(formatted.text, {
    warning: formatted.warning,
    kind: formatted.warning || parsed.skipped ? 'warn' : 'ok',
  });
  return { ok: true, summary: fullSummary };
}

function renderPrefRows(panel) {
  const items = prefList();
  $('visibleCount').textContent = `${items.length} mapping${items.length === 1 ? '' : 's'}`;
  if (!items.length) {
    panel.replaceChildren(el('div', 'empty', state.query ? 'No mappings match your search.' : 'No custom mappings yet. Add one above or import a dictionary.'));
    return;
  }
  const frag = document.createDocumentFragment();
  for (const item of items) {
    const row = el('div', 'row' + (state.editingKey === item.key ? ' editing' : ''));
    if (state.editingKey === item.key) {
      const rIn = el('input', 'input');
      rIn.type = 'text';
      rIn.value = item.roman;
      rIn.setAttribute('aria-label', 'Edit Roman trigger');

      const lSel = el('select', 'select');
      lSel.setAttribute('aria-label', 'Edit language');
      for (const [val, label] of [['ne', 'Nepali (ne)'], ['hi', 'Hinglish (hi)']]) {
        const opt = el('option', '', label);
        opt.value = val;
        if (val === item.lang) opt.selected = true;
        lSel.appendChild(opt);
      }

      const wIn = el('input', 'input dev');
      wIn.type = 'text';
      wIn.value = item.word;
      wIn.setAttribute('aria-label', 'Edit Devanagari value');

      const actions = el('div', 'row-actions');
      const saveBtn = el('button', 'btn filled sm', 'Save');
      saveBtn.type = 'button';
      saveBtn.addEventListener('click', () => updateMapping(item.key, lSel.value, rIn.value, wIn.value));
      const cancelBtn = el('button', 'btn outline sm', 'Cancel');
      cancelBtn.type = 'button';
      cancelBtn.addEventListener('click', () => { state.editingKey = null; showError(''); render(); });
      actions.append(saveBtn, cancelBtn);

      const onEnter = (e) => {
        if (e.key === 'Enter') { e.preventDefault(); updateMapping(item.key, lSel.value, rIn.value, wIn.value); }
        else if (e.key === 'Escape') { state.editingKey = null; showError(''); render(); }
      };
      rIn.addEventListener('keydown', onEnter);
      wIn.addEventListener('keydown', onEnter);

      row.append(rIn, lSel, wIn, actions);
    } else {
      const romEl = el('span', 'roman', item.roman);
      const langEl = el('span', 'lang-pill', item.lang);
      const devEl = el('span', 'dev-word', item.word);
      const actions = el('div', 'row-actions');
      const editBtn = el('button', 'btn outline sm', 'Edit');
      editBtn.type = 'button';
      editBtn.addEventListener('click', () => { state.editingKey = item.key; showError(''); render(); });
      const delBtn = el('button', 'btn danger sm', 'Delete');
      delBtn.type = 'button';
      delBtn.setAttribute('aria-label', `Delete ${item.roman}`);
      delBtn.addEventListener('click', () => deleteMapping(item.key));
      actions.append(editBtn, delBtn);
      row.append(romEl, langEl, devEl, actions);
    }
    frag.appendChild(row);
  }
  panel.replaceChildren(frag);
}

function renderEnRows(panel) {
  const items = enList();
  $('visibleCount').textContent = `${items.length} English word${items.length === 1 ? '' : 's'}`;
  if (!items.length) {
    panel.replaceChildren(el('div', 'empty', state.query ? 'No English words match your search.' : 'No English-kept words yet. Add one above or press Esc while typing.'));
    return;
  }
  const frag = document.createDocumentFragment();
  for (const word of items) {
    const row = el('div', 'row en-row' + (state.editingKey === word ? ' editing' : ''));
    if (state.editingKey === word) {
      const wIn = el('input', 'input');
      wIn.type = 'text';
      wIn.value = word;
      wIn.setAttribute('aria-label', 'Edit English word');
      const actions = el('div', 'row-actions');
      const saveBtn = el('button', 'btn filled sm', 'Save');
      saveBtn.type = 'button';
      saveBtn.addEventListener('click', () => updateEnglishWord(word, wIn.value));
      const cancelBtn = el('button', 'btn outline sm', 'Cancel');
      cancelBtn.type = 'button';
      cancelBtn.addEventListener('click', () => { state.editingKey = null; showError(''); render(); });
      actions.append(saveBtn, cancelBtn);
      wIn.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); updateEnglishWord(word, wIn.value); }
        else if (e.key === 'Escape') { state.editingKey = null; showError(''); render(); }
      });
      row.append(wIn, actions);
    } else {
      const romEl = el('span', 'roman', word);
      const actions = el('div', 'row-actions');
      const editBtn = el('button', 'btn outline sm', 'Edit');
      editBtn.type = 'button';
      editBtn.addEventListener('click', () => { state.editingKey = word; showError(''); render(); });
      const delBtn = el('button', 'btn danger sm', 'Delete');
      delBtn.type = 'button';
      delBtn.setAttribute('aria-label', `Delete ${word}`);
      delBtn.addEventListener('click', () => deleteEnglishWord(word));
      actions.append(editBtn, delBtn);
      row.append(romEl, actions);
    }
    frag.appendChild(row);
  }
  panel.replaceChildren(frag);
}

function render() {
  const prefCount = Object.keys(state.pref || {}).length;
  const enCount = Object.keys(state.enWords || {}).length;
  $('counts').textContent = `${prefCount} mapping${prefCount === 1 ? '' : 's'} · ${enCount} English word${enCount === 1 ? '' : 's'}`;

  const tabBtns = [...document.querySelectorAll('#dictTabs button')];
  tabBtns.forEach((b) => {
    const on = b.dataset.tab === state.tab;
    b.setAttribute('aria-selected', String(on));
    b.setAttribute('tabindex', on ? '0' : '-1');
  });

  const panel = $('panel-dict');
  panel.setAttribute('aria-labelledby', state.tab === 'pref' ? 'tab-pref' : 'tab-en');

  const isPref = state.tab === 'pref';
  $('langFilter').hidden = !isPref;
  $('addPrefForm').hidden = !isPref;
  $('addEnForm').hidden = isPref;
  $('searchInput').placeholder = isPref ? 'Search Roman keys or Devanagari…' : 'Search English words…';

  const activeCount = isPref ? prefList().length : Object.keys(state.enWords || {}).length;
  $('clearAllBtn').disabled = isPref ? (state.langFilter === 'all' ? prefCount === 0 : activeCount === 0) : enCount === 0;
  $('confirmClearBar').hidden = !state.confirmClear;
  if (state.confirmClear) {
    $('confirmClearText').textContent = isPref
      ? (state.langFilter === 'all' ? 'Clear all custom mappings?' : `Clear all ${state.langFilter === 'hi' ? 'Hinglish' : 'Nepali'} mappings?`)
      : 'Clear all English-kept words?';
  }

  if (isPref) renderPrefRows(panel);
  else renderEnRows(panel);
}

function selectTab(tab, focus = false) {
  if (tab !== 'pref' && tab !== 'en') return;
  state.tab = tab;
  state.editingKey = null;
  state.confirmClear = false;
  showError('');
  render();
  if (focus) {
    const btn = document.querySelector(`#dictTabs button[data-tab="${tab}"]`);
    if (btn) btn.focus();
  }
}

async function loadFromStorage() {
  const v = await chrome.storage.local.get(['pref', 'enWords', 'lang']);
  state.pref = (v.pref && typeof v.pref === 'object') ? { ...v.pref } : {};
  state.enWords = (v.enWords && typeof v.enWords === 'object') ? { ...v.enWords } : {};
  state.activeLang = v.lang === 'hi' ? 'hi' : 'ne';
  const addLang = $('addLang');
  if (addLang) addLang.value = state.activeLang;
  render();
}

function wireEvents() {
  const tabBtns = [...document.querySelectorAll('#dictTabs button')];
  tabBtns.forEach((btn, idx) => {
    btn.addEventListener('click', () => selectTab(btn.dataset.tab, false));
    btn.addEventListener('keydown', (e) => {
      let next = -1;
      if (e.key === 'ArrowRight' || e.key === 'ArrowDown') next = (idx + 1) % tabBtns.length;
      else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') next = (idx - 1 + tabBtns.length) % tabBtns.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = tabBtns.length - 1;
      if (next >= 0) {
        e.preventDefault();
        selectTab(tabBtns[next].dataset.tab, true);
      }
    });
  });

  $('searchInput').addEventListener('input', (e) => {
    state.query = e.target.value || '';
    render();
  });

  $('langFilter').addEventListener('change', (e) => {
    state.langFilter = e.target.value || 'all';
    if (state.langFilter === 'ne' || state.langFilter === 'hi') {
      $('addLang').value = state.langFilter;
    }
    state.confirmClear = false;
    render();
  });

  $('addPrefForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const ok = await addMapping($('addLang').value, $('addRoman').value, $('addWord').value);
    if (ok) {
      $('addRoman').value = '';
      $('addWord').value = '';
      $('addRoman').focus();
    }
  });

  $('addEnForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const ok = await addEnglishWord($('addEnWord').value);
    if (ok) {
      $('addEnWord').value = '';
      $('addEnWord').focus();
    }
  });

  $('clearAllBtn').addEventListener('click', () => {
    state.confirmClear = true;
    render();
  });
  $('cancelClearBtn').addEventListener('click', () => {
    state.confirmClear = false;
    render();
  });
  $('confirmClearBtn').addEventListener('click', () => clearActiveTab());

  $('dismissBanner').addEventListener('click', hideBanner);

  $('exportJsonBtn').addEventListener('click', () => {
    const out = serializeDictionaryJson({ pref: state.pref, enWords: state.enWords });
    downloadFile(`tlm-dictionary-${stamp()}.json`, out, 'application/json;charset=utf-8');
    showBanner('Exported dictionary as JSON.');
  });

  $('exportTsvBtn').addEventListener('click', () => {
    const out = serializeDictionaryTsv({ pref: state.pref, enWords: state.enWords });
    downloadFile(`tlm-dictionary-${stamp()}.tsv`, out, 'text/tab-separated-values;charset=utf-8');
    showBanner('Exported dictionary as TSV.');
  });

  $('importBtn').addEventListener('click', () => {
    const input = $('importFile');
    input.value = '';
    input.click();
  });

  $('importFile').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file) return;
    if (file.size > MAX_IMPORT_BYTES) {
      showBanner(`File exceeds ${(MAX_IMPORT_BYTES / (1024 * 1024)).toFixed(1)} MB limit`, { kind: 'err' });
      return;
    }
    const text = await file.text();
    const format = /\.json$/i.test(file.name) ? 'json' : (/\.tsv$/i.test(file.name) ? 'tsv' : undefined);
    await importText(text, { format });
  });

  if (chrome.storage && chrome.storage.onChanged && typeof chrome.storage.onChanged.addListener === 'function') {
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area && area !== 'local') return;
      if (changes && ('pref' in changes || 'enWords' in changes || 'lang' in changes)) {
        loadFromStorage();
      }
    });
  }
}

wireEvents();
loadFromStorage();
