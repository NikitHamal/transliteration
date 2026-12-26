// Boot: model loading, navigation, theme, language, command palette, settings, dictionary and shortcuts sheets.
import { Transliterator } from './tlm.js';
import { core, setLoading, setModel, setError, setEngineActions, registerCommand, $, MOD } from './js/core.js';
import { S, set, prefs, onChange } from './js/store.js';
import { h, icon, select, seg, tabs, switchRow, openDialog, closeDialog, closeMenu, toast } from './js/ui.js';
import { DEFAULT_ENGINE, QUALITY_PRESETS, getModel, resolveEngine, supportsContext, getEngineStatusTip, getEngineToastLabel } from './js/models.js';
import { morphLoader } from './js/shapes.js';
import { renderCheatsheet } from './js/cheatsheet.js';
import * as write from './js/write.js';
import * as convert from './js/convert.js';
import { loadModelProfile, resetGgufUnavailable } from './js/model-loader.js';

window.__tlm = core;

/* ---------- model (runs off-thread in Web Worker so UI never blocks) ---------- */
const status = $('status'), statusT = $('status-t');
const CRASH_COOLDOWN_MS = 30_000;
const MAX_AUTO_RESTARTS = 1;
let loader = null, worker = null, workerGen = 0, workerReady = false, rpcSeq = 0, loadSeq = 0;
let autoRestartCount = 0, lastCrashAt = 0;
const rpcPending = new Map();

function classifyLoadError(e, engine = S.engine || DEFAULT_ENGINE) {
  const raw = String((e && e.message) || e || 'Unknown error');
  const detail = String((e && e.detail) || raw);
  const code = e && e.code;
  const offline = typeof navigator !== 'undefined' && navigator.onLine === false;

  let category;
  if (code === 'http' && /HTTP\s+\d+/i.test(raw)) {
    category = 'http';
  } else if (code === 'offline' || offline) {
    category = 'offline';
  } else if (code === 'http' || /HTTP\s+\d+/i.test(raw)) {
    category = 'http';
  } else if (code === 'cdn' || /ort\.wasm|jsdelivr|dynamically imported/i.test(raw)) {
    category = 'cdn';
  } else if (code === 'wasm' || /wasm|webassembly|onnx|inferencesession|worker/i.test(raw)) {
    category = 'wasm';
  } else if (/failed to fetch|networkerror|network error/i.test(raw)) {
    category = 'http';
  } else {
    category = 'wasm';
  }

  const copy = {
    offline: {
      pill: 'Offline',
      title: 'You are offline',
      cause: 'Reconnect to download the Nepali model.',
    },
    http: {
      pill: 'Model unavailable',
      title: 'Nepali model could not load',
      cause: 'Could not download model files while online.',
    },
    cdn: {
      pill: 'Engine unavailable',
      title: 'Typing engine could not load',
      cause: 'Could not load the typing engine. Check your connection and try again.',
    },
    wasm: {
      pill: 'Engine error',
      title: 'Typing engine failed to start',
      cause: 'This browser could not start the typing engine. Try reloading or switching models.',
    },
  }[category];

  return {
    category,
    pill: copy.pill,
    title: copy.title,
    cause: copy.cause,
    message: `${copy.title}. ${copy.cause}`,
    detail: `[${category}] (${engine}) ${detail}`,
  };
}

function formatProgress(m) {
  if (m.stage === 'Downloading') {
    if (m.bytesTotal > 0) {
      const totalMb = m.bytesTotal / (1024 * 1024);
      if (totalMb >= 0.05) {
        const loadedMb = Math.min(m.bytesLoaded || 0, m.bytesTotal) / (1024 * 1024);
        return `Downloading ${loadedMb.toFixed(1)} / ${totalMb.toFixed(1)} MB`;
      }
    }
    if (m.total > 1) return `Downloading ${m.done}/${m.total}`;
    return 'Downloading';
  }
  if (m.stage === 'Starting' || m.stage === 'Starting engine') return 'Starting…';
  return 'Loading';
}

function handleWorkerCrash(crashedWorker, gen, e, fallbackMsg) {
  if (crashedWorker !== worker || gen !== workerGen) return;
  const wasReady = workerReady;
  const engine = resolveEngine(core.engine || S.engine || DEFAULT_ENGINE);
  try { crashedWorker.terminate(); } catch { /* ignore */ }
  worker = null;
  workerReady = false;
  workerGen++;

  const now = Date.now();
  if (now - lastCrashAt > CRASH_COOLDOWN_MS) {
    autoRestartCount = 0;
  }
  const canAutoRestart = wasReady && autoRestartCount < MAX_AUTO_RESTARTS;

  const msg = (e && e.message) || fallbackMsg;
  const err = new Error(msg);
  err.code = 'wasm';
  err.detail = `Worker error: ${msg}`;
  err.restarting = canAutoRestart;

  const pending = [...rpcPending.values()];
  rpcPending.clear();

  if (canAutoRestart) {
    autoRestartCount++;
    lastCrashAt = now;
    for (const p of pending) p.reject(err);
    loadModel(engine, { restarting: true });
    return;
  }

  loadSeq++;
  for (const p of pending) p.reject(err);
  const info = classifyLoadError(err, engine);
  setError(info);
  setStatus('error', info.pill);
}

function ensureWorker() {
  if (worker) return worker;
  const w = new Worker(new URL('./js/worker.js', import.meta.url), { type: 'module' });
  const gen = ++workerGen;
  worker = w;
  workerReady = false;
  w.onmessage = (e) => {
    if (w !== worker || gen !== workerGen) return;
    const m = e.data;
    if (!m) return;
    if (m.type === 'progress') {
      if (status.dataset.state === 'loading') {
        statusT.textContent = formatProgress(m);
      }
      return;
    }
    if (m.type === 'res') {
      const p = rpcPending.get(m.id);
      if (!p || p.gen !== gen) return;
      rpcPending.delete(m.id);
      if (m.canceled) p.resolve(null);
      else if (m.error) {
        const err = new Error(m.error);
        if (m.code) err.code = m.code;
        if (m.detail) err.detail = m.detail;
        p.reject(err);
      } else p.resolve(m.result);
    }
  };
  w.onerror = (e) => handleWorkerCrash(w, gen, e, 'Worker failed');
  w.onmessageerror = (e) => handleWorkerCrash(w, gen, e, 'Worker message error');
  return w;
}

function callWorker(msg) {
  if (msg.op !== 'init' && (!worker || !workerReady)) {
    const err = new Error(core.restarting ? 'Engine is restarting' : 'Model not loaded');
    err.code = 'wasm';
    err.restarting = Boolean(core.restarting);
    return Promise.reject(err);
  }
  const w = msg.op === 'init' ? ensureWorker() : worker;
  const gen = workerGen;
  const id = ++rpcSeq;
  return new Promise((resolve, reject) => {
    rpcPending.set(id, { resolve, reject, gen });
    w.postMessage({ ...msg, id });
  });
}

function makeWorkerProxy(profile) {
  return {
    profile,
    candidates: (word, opts = {}) => callWorker({ op: 'candidates', word, opts, channel: opts._ch || 'ime' }).then((r) => r || []),
    analyze: (text, opts = {}) => callWorker({ op: 'analyze', text, opts, channel: opts._ch }).then((r) => r || []),
    transliterate: (text, opts = {}) => callWorker({ op: 'transliterate', text, opts }).then((r) => r || ''),
    setChatKeep: (enabled) => callWorker({ op: 'setChatKeep', enabled: Boolean(enabled) }),
    textTool: (tool, text) => callWorker({ op: 'texttool', tool, text }),
  };
}

function setStatus(state, msg, tip) {
  status.dataset.state = state;
  if (state === 'loading') { loader ||= morphLoader(status.querySelector('.mload')); } else { loader?.stop(); loader = null; }
  statusT.textContent = state === 'loading' ? (msg || 'Loading') : state === 'error' ? (msg || 'Model unavailable') : (msg || 'Ready');
  status.setAttribute('data-tip', tip || (state === 'error' ? 'Retry loading model' : state === 'ready' ? 'Ready' : 'Loading model'));
}

async function loadModel(engine = S.engine || DEFAULT_ENGINE, { resetFallback = false, restarting = false } = {}) {
  if (resetFallback) {
    resetGgufUnavailable();
    autoRestartCount = 0;
    lastCrashAt = 0;
  }
  engine = resolveEngine(engine);
  const myLoad = ++loadSeq;
  setLoading(engine, { clearModel: restarting, restarting });
  setStatus('loading', restarting ? 'Restarting…' : 'Loading', restarting ? 'Restarting typing engine' : 'Loading model');
  try {
    const initChatKeep = S.chatKeep;
    if (typeof Worker !== 'undefined') {
      const initMsg = { op: 'init', baseUrl: document.baseURI, profile: engine, chatKeep: initChatKeep, channel: 'init' };
      if (resetFallback) initMsg.resetFallback = true;
      const w = ensureWorker();
      const myGen = workerGen;
      const info = await callWorker(initMsg);
      if (!info || myLoad !== loadSeq || worker !== w || myGen !== workerGen) return;
      workerReady = true;
      const T = makeWorkerProxy(engine);
      if (S.chatKeep !== initChatKeep) Promise.resolve(T.setChatKeep(S.chatKeep)).catch(() => {});
      setModel(T, info.loadMs || 0, engine);
      setStatus('ready', 'Ready', getEngineStatusTip(engine));
      document.dispatchEvent(new CustomEvent('tlm:model', { detail: { engine } }));
      return;
    }
    const t0 = performance.now();
    const T = await loadModelProfile({
      profile: engine,
      Transliterator,
      chatKeep: initChatKeep,
      isCanceled: () => myLoad !== loadSeq,
      onProgress: (m) => {
        if (myLoad === loadSeq && status.dataset.state === 'loading') {
          statusT.textContent = formatProgress(m);
        }
      },
    });
    if (!T || myLoad !== loadSeq) return;
    if (S.chatKeep !== initChatKeep) T.setChatKeep?.(S.chatKeep);
    setModel(T, performance.now() - t0, engine);
    setStatus('ready', 'Ready', getEngineStatusTip(engine));
    document.dispatchEvent(new CustomEvent('tlm:model', { detail: { engine } }));
  } catch (e) {
    if (myLoad !== loadSeq) return;
    workerReady = false;
    console.error(e);
    const info = classifyLoadError(e, engine);
    setError(info);
    setStatus('error', info.pill);
  }
}
status.onclick = () => { if (status.dataset.state === 'error') loadModel(undefined, { resetFallback: true }); else openSettings(); };
setEngineActions({ retry: () => loadModel(undefined, { resetFallback: true }), openSettings });

/* ---------- views ---------- */
const VIEWS = ['write', 'convert'];
const ALL_VIEWS = [...VIEWS, 'check'];
let currentView = 'write', checkMod = null, checkPromise = null;
function loadCheck() {
  if (checkMod) return Promise.resolve(checkMod);
  if (!checkPromise) {
    checkPromise = import('./js/check.js').then((m) => { checkMod = m; return m; }).catch((e) => { checkPromise = null; throw e; });
  }
  return checkPromise;
}
function go(view, { focus = true } = {}) {
  if (!ALL_VIEWS.includes(view)) view = 'write';
  currentView = view;
  closeMenu(false);
  for (const v of ALL_VIEWS) {
    const sec = $('v-' + v), tab = $('tab-' + v), on = v === view;
    if (tab) { tab.toggleAttribute('aria-current', on); if (on) tab.setAttribute('aria-current', 'page'); }
    if (sec) {
      if (on && !sec.classList.contains('on')) { sec.classList.add('on'); }
      else if (!on) sec.classList.remove('on');
    }
  }
  document.dispatchEvent(new CustomEvent('tlm:viewchange', { detail: view }));
  convert.activate(view === 'convert');
  if (view === 'check') {
    loadCheck().then((m) => { if (currentView === 'check') m.activate(true); }).catch((e) => { console.error(e); toast('Failed to load diagnostics'); });
  } else if (checkMod) {
    checkMod.activate(false);
  }
  if (view === 'write') { write.refit(); if (focus) write.focusEditor(); }
  if (VIEWS.includes(view) && S.view !== view) set({ view });
  if (location.hash !== '#' + view) history.replaceState(null, '', '#' + view);
}
for (const v of VIEWS) $('tab-' + v).onclick = () => go(v);
$('check-back').onclick = () => go('write');
addEventListener('hashchange', () => { const v = location.hash.slice(1); if (ALL_VIEWS.includes(v) && v !== currentView) go(v, { focus: false }); });
document.addEventListener('tlm:view', (e) => go(e.detail));
document.addEventListener('tlm:send', (e) => { write.appendToDoc(e.detail); go('write'); toast('Added to editor'); });

/* ---------- theme ---------- */
const isDark = () => document.documentElement.dataset.theme === 'dark';
function paintTheme(dark) {
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  $('theme-ic').firstElementChild.setAttribute('href', dark ? '#i-sun' : '#i-moon');
  document.querySelector('meta[name="theme-color"]').setAttribute('content', dark ? '#0e1513' : '#f6faf8');
}
function setTheme(dark, ev) {
  set({ theme: dark ? 'dark' : 'light' });
  const ic = $('theme-ic'); ic.classList.remove('flip'); void ic.getBoundingClientRect(); ic.classList.add('flip');
  if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches) { paintTheme(dark); return; }
  const r = $('theme').getBoundingClientRect(), x = ev ? ev.clientX || r.x + r.width / 2 : r.x + r.width / 2, y = ev ? ev.clientY || r.y + r.height / 2 : r.y + r.height / 2;
  const rad = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  const vt = document.startViewTransition(() => paintTheme(dark));
  vt.ready.then(() => document.documentElement.animate({ clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${rad}px at ${x}px ${y}px)`] }, { duration: 650, easing: 'cubic-bezier(.2,0,0,1)', pseudoElement: '::view-transition-new(root)' })).catch(() => {});
}
paintTheme(isDark());
$('theme').onclick = (e) => setTheme(!isDark(), e);
registerCommand({ id: 'theme', label: 'Toggle theme', icon: 'sun', run: () => setTheme(!isDark()) });

/* ---------- language ---------- */
function syncContentLang(lang = S.lang) {
  const code = lang === 'hi' ? 'hi' : 'ne';
  for (const id of ['ime', 'sout', 'cands']) {
    const el = $(id);
    if (el) el.setAttribute('lang', code);
  }
}
const langSel = select($('lang-host'), { ic: 'lang', label: 'Language', value: S.lang, items: [{ value: 'ne', label: 'नेपाली', dev: true }, { value: 'hi', label: 'हिन्दी', dev: true }], onChange: (v) => set({ lang: v }) });
syncContentLang();
registerCommand({ id: 'lang-ne', label: 'Language: Nepali', icon: 'lang', run: () => { set({ lang: 'ne' }); langSel.set('ne'); } });
registerCommand({ id: 'lang-hi', label: 'Language: Hinglish', icon: 'lang', run: () => { set({ lang: 'hi' }); langSel.set('hi'); } });

/* ---------- sheets ---------- */
function openSettings() {
  const themeSeg = h('div', { class: 'seg', 'aria-label': 'Theme' });
  seg(themeSeg, [{ value: 'light', label: 'Light', icon: 'sun' }, { value: 'dark', label: 'Dark', icon: 'moon' }], isDark() ? 'dark' : 'light', (v) => setTheme(v === 'dark'));
  const curEng = resolveEngine(S.engine);
  const qualHost = h('div', { class: 'seg', 'aria-label': 'Typing quality' });

  const joinSw = switchRow('Join vibhakti', S.autojoin, (v) => set({ autojoin: v }), {
    subtitle: 'Attach postpositions like ram ko → रामको',
  });
  const ctxSw = switchRow('Use context', S.ctx, (v) => set({ ctx: v }), {
    subtitle: 'Use surrounding words for better matches',
  });
  const digitsSw = switchRow('Nepali digits', S.digits, (v) => set({ digits: v }), {
    subtitle: 'Type ०-९ instead of 0-9',
  });
  const learnSw = switchRow('Learn my choices', S.learn, (v) => set({ learn: v }), {
    subtitle: 'Remember preferred spellings',
  });
  const chatKeepSw = switchRow('Keep English chat slang', S.chatKeep, (v) => set({ chatKeep: v }), {
    subtitle: 'Keep words like lol, ok, bro in English',
  });

  const advSub = h('span', { class: 'set-disclosure-sub' }, 'Model diagnostics & benchmarks');

  let qualSeg = null;
  const syncEngineUi = (eng) => {
    const resolved = resolveEngine(eng);
    const model = getModel(resolved);
    qualSeg?.set(resolved);
    const canCtx = supportsContext(resolved);
    ctxSw.setDisabled(!canCtx, model?.contextDisabledNote || 'Not supported by this model');
    ctxSw.setChecked(canCtx ? S.ctx : false);
  };

  const pickEng = (v) => {
    const next = resolveEngine(v);
    if (next === resolveEngine(S.engine)) return;
    set({ engine: next });
    syncEngineUi(next);
    loadModel(next);
    toast(`Switched to ${getEngineToastLabel(next)}`);
  };

  qualSeg = seg(
    qualHost,
    QUALITY_PRESETS.map((m) => ({ value: m.id, label: m.presetLabel, icon: m.icon })),
    curEng,
    pickEng,
  );

  const fsVal = h('span', { class: 'fs-val', 'aria-live': 'polite' }, `${S.fs}px`);
  const fsDn = h('button', { class: 'btn sm', type: 'button', 'aria-label': 'Smaller text', onclick: () => stepFs(-2) }, 'A-');
  const fsUp = h('button', { class: 'btn sm', type: 'button', 'aria-label': 'Larger text', onclick: () => stepFs(2) }, 'A+');
  const syncFs = () => { fsVal.textContent = `${S.fs}px`; fsDn.disabled = S.fs <= 14; fsUp.disabled = S.fs >= 40; };
  const stepFs = (d) => { set({ fs: Math.max(14, Math.min(40, S.fs + d)) }); syncFs(); };
  syncFs();
  const fsRow = h('div', { class: 'set-row' }, h('span', {}, 'Text size'), h('div', { class: 'fs-step', role: 'group', 'aria-label': 'Text size' }, fsDn, fsVal, fsUp));
  const actRow = (ic, label, run) => h('button', { class: 'set-act', type: 'button', onclick: run }, icon(ic), h('span', {}, label), icon('chev', 'ic go'));

  const advPanel = h('div', { class: 'set-disclosure-body', id: 'adv-panel', hidden: true },
    h('div', { class: 'sheet-act' },
      h('span', {}, 'Model diagnostics'),
      h('button', { class: 'btn tonal sm', id: 'open-diagnostics', type: 'button', onclick: () => { closeDialog(); go('check'); } }, 'Open benchmarks')));
  const advBtn = h('button', {
    class: 'set-disclosure',
    type: 'button',
    'aria-expanded': 'false',
    'aria-controls': 'adv-panel',
    onclick: () => {
      const open = advPanel.hidden;
      advPanel.hidden = !open;
      advBtn.setAttribute('aria-expanded', String(open));
      if (open) advPanel.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    },
  }, h('span', { class: 'set-disclosure-copy' }, h('span', { class: 'set-disclosure-title' }, 'Advanced & diagnostics'), advSub), icon('chev', 'ic set-disclosure-chev'));

  syncEngineUi(curEng);

  const body = h('div', { class: 'sheet-b stack' },
    h('div', { style: 'display:flex;justify-content:center;padding-bottom:4px' }, themeSeg),
    h('div', { class: 'set-row' }, h('span', {}, 'Typing quality'), qualHost),
    fsRow,
    joinSw,
    ctxSw,
    digitsSw,
    learnSw,
    chatKeepSw,
    h('div', { class: 'msep' }),
    actRow('book', 'Dictionary', openDict),
    actRow('keyboard', 'Shortcuts', openKeys),
    h('div', { class: 'msep' }),
    advBtn,
    advPanel);
  openDialog({ title: 'Settings', body });
}
function openDict() {
  const body = h('div', { class: 'sheet-b' });
  const draw = () => {
    const es = prefs.entries(); body.replaceChildren();
    if (!es.length) { body.append(h('div', { class: 'empty' }, icon('book'), 'Empty')); return; }
    es.forEach((e) => body.append(h('div', { class: 'dict-row' }, h('span', { class: 'r' }, e.roman), icon('send', 'ic'), h('span', { class: 'd' }, e.word),
      h('button', { class: 'icon-btn', type: 'button', 'aria-label': 'Remove', onclick: () => { prefs.removeKey(e.key); draw(); } }, icon('x')))));
    body.append(h('div', { class: 'row-end' }, h('button', { class: 'btn text', type: 'button', onclick: () => { prefs.clear(); draw(); } }, 'Clear all')));
  };
  draw(); openDialog({ title: 'Dictionary', body });
}
function openKeys(initialTab = 'shortcuts') {
  const start = typeof initialTab === 'string' ? initialTab : 'shortcuts';
  const rows = [
    [['Space'], 'Commit'], [['1', '5'], 'Pick'], [['←', '→'], 'Select'], [['Tab'], 'Commit, no space'], [['Backspace'], 'Back to Roman'],
    [['Esc'], 'Dismiss'], [['.'], '।'], [[MOD, 'Space'], 'Nepali / English'], [[MOD, 'K'], 'Actions'], [['Alt', '1-2'], 'Sections'],
  ];
  const tabHost = h('div', { class: 'seg' });
  const panel = h('div', { class: 'cs-panel' });
  const drawTab = (tab) => {
    if (tab === 'shortcuts') {
      panel.replaceChildren(...rows.map(([k, l]) => h('div', { class: 'krow' }, h('span', {}, l), h('span', { class: 'keys' }, k.map((x) => h('kbd', {}, x))))));
    } else {
      panel.replaceChildren(renderCheatsheet(tab));
    }
  };
  tabs(tabHost, panel, [
    { value: 'shortcuts', label: 'Shortcuts' },
    { value: 'vowels', label: 'Vowels' },
    { value: 'consonants', label: 'Consonants' },
    { value: 'specials', label: 'Specials' },
  ], start, drawTab, { idPrefix: 'guide-tab', label: 'Guide sections' });
  drawTab(start);
  const body = h('div', { class: 'sheet-b' }, h('div', { class: 'cs-tabs' }, tabHost), panel);
  openDialog({ title: 'Shortcuts & guide', body });
}
$('settings').onclick = openSettings; $('open-dict').onclick = openDict; $('open-keys').onclick = () => openKeys();
document.addEventListener('tlm:dict', openDict);
registerCommand({ id: 'settings', label: 'Settings', icon: 'tune', run: openSettings });
registerCommand({ id: 'dict', label: 'Dictionary', icon: 'book', run: openDict });
registerCommand({ id: 'keys', label: 'Shortcuts', icon: 'keyboard', run: () => openKeys('shortcuts') });
registerCommand({ id: 'guide', label: 'Phonetic guide', icon: 'lang', run: () => openKeys('vowels') });
for (const v of VIEWS) registerCommand({ id: 'go-' + v, label: v[0].toUpperCase() + v.slice(1), first: true, icon: { write: 'write', convert: 'convert' }[v], kbd: ['Alt', String(VIEWS.indexOf(v) + 1)], run: () => go(v) });
registerCommand({ id: 'run-checks', label: 'Run checks', icon: 'play', run: () => { go('check'); loadCheck().then((m) => { if (currentView === 'check') m.runAll(); }).catch(() => {}); } });

/* ---------- command palette ---------- */
function openPalette() {
  const input = h('input', { type: 'text', placeholder: 'Search actions', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Search actions' });
  const listEl = h('div', { class: 'palette-list', role: 'listbox' });
  let items = [], idx = 0;
  const draw = () => {
    const q = input.value.trim().toLowerCase();
    items = core.commands.filter((c) => !q || c.label.toLowerCase().includes(q) || c.id.includes(q))
      .sort((a, b) => (q ? +!a.label.toLowerCase().startsWith(q) - +!b.label.toLowerCase().startsWith(q) : 0) || (a.first ? 0 : 1) - (b.first ? 0 : 1));
    idx = Math.min(idx, Math.max(0, items.length - 1)); listEl.replaceChildren();
    if (!items.length) { listEl.append(h('div', { class: 'palette-empty' }, 'No match')); return; }
    items.forEach((c, i) => listEl.append(h('button', { type: 'button', role: 'option', class: 'pi', 'aria-selected': String(i === idx), onclick: () => run(c), onmousemove: () => { if (idx !== i) { idx = i; mark(); } } },
      icon(c.icon || 'spark'), h('span', { class: 'grow' }, c.label), c.kbd ? h('span', { class: 'keys' }, c.kbd.map((k) => h('kbd', {}, k))) : null)));
  };
  const mark = () => { [...listEl.children].forEach((el, i) => el.setAttribute('aria-selected', String(i === idx))); listEl.children[idx]?.scrollIntoView({ block: 'nearest' }); };
  const run = (c) => { closeDialog(); setTimeout(() => c.run(), 60); };
  input.addEventListener('input', () => { idx = 0; draw(); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); idx = (idx + 1) % Math.max(1, items.length); mark(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); idx = (idx - 1 + items.length) % Math.max(1, items.length); mark(); }
    else if (e.key === 'Enter' && items[idx]) { e.preventDefault(); run(items[idx]); }
  });
  draw();
  openDialog({ cls: 'palette', title: null, body: h('div', { style: 'display:flex;flex-direction:column;min-height:0' }, h('div', { class: 'palette-in' }, icon('search'), input, h('kbd', {}, 'Esc')), listEl), focus: 'input' });
}
$('cmd-btn').onclick = openPalette; $('cmd-kbd').textContent = MOD + ' K';

/* ---------- global keys ---------- */
let installEvt = null;
addEventListener('beforeinstallprompt', (e) => { e.preventDefault(); installEvt = e; });
registerCommand({ id: 'install', label: 'Install app', icon: 'download', run: async () => { if (!installEvt) { toast('Use the browser menu to install'); return; } installEvt.prompt(); installEvt = null; } });
document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); openPalette(); return; }
  if (e.altKey && /^[1-2]$/.test(e.key)) { e.preventDefault(); go(VIEWS[+e.key - 1]); return; }
  const tag = document.activeElement?.tagName;
  if (e.key === '?' && tag !== 'TEXTAREA' && tag !== 'INPUT') { e.preventDefault(); openKeys(); }
});
onChange((p) => {
  if ('lang' in p) { langSel.set(S.lang); syncContentLang(S.lang); }
  if ('chatKeep' in p) Promise.resolve(core.T?.setChatKeep?.(S.chatKeep)).catch(() => {});
});

/* ---------- start ---------- */
go(location.hash.slice(1) || S.view, { focus: matchMedia('(pointer: fine)').matches });
loadModel();

if ('serviceWorker' in navigator && location.protocol !== 'file:') {
  addEventListener('load', () => navigator.serviceWorker.register('sw.js').catch(() => {}));
  navigator.storage?.persist?.().catch(() => {});
}
