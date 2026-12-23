// Check view: benchmark sentences run live in this browser with exact / word accuracy and latency.
import { core, whenReady, onStatus, $ } from './core.js';
import { cases as store } from './store.js';
import { h, icon, seg, toast, openDialog, closeDialog, mountRecoveryBanner } from './ui.js';
import { MODEL_CATALOG, resolveEngine } from './models.js';

const BASE = [
  ['ma bholi school aauxu', 'म भोलि स्कुल आउँछु'],
  ['yo prashna ko uttar k xa', 'यो प्रश्नको उत्तर के छ'],
  ['nepalma shiksha ko bikash', 'नेपालमा शिक्षाको विकास'],
  ['shreebhagawan', 'श्रीभगवान'],
  ['gyan ra bigyan', 'ज्ञान र विज्ञान'],
  ['kripaya', 'कृपया'],
  ['hamilai', 'हामीलाई'],
  ['timiharu', 'तिमीहरू'],
  ['ma ghar jaanchhu', 'म घर जान्छु'],
  ['tapai lai kasto xa', 'तपाईंलाई कस्तो छ'],
  ['ramle pustak padhyo', 'रामले पुस्तक पढ्यो'],
  ['vidyarthi ko pariksha', 'विद्यार्थीको परीक्षा'],
  ['hami paani piuchhau', 'हामी पानी पिउँछौं'],
  ['ma nepal ma baschhu', 'म नेपालमा बस्छु'],
  ['tapai kahaan basnu hunchha', 'तपाईं कहाँ बस्नुहुन्छ'],
  ['usle bhanyo ki ma aauchhu', 'उसले भन्यो कि म आउँछु'],
  ['aama ra baba gaau ma hunuhunxa', 'आमा र बुबा गाउँमा हुनुहुन्छ'],
  ['yo kitab ramro xaina', 'यो किताब राम्रो छैन'],
  ['hami nepali haru', 'हामी नेपालीहरू'],
  ['sanvidhan ko dhara', 'संविधानको धारा'],
  ['aaja ko mausam ramro xa', 'आजको मौसम राम्रो छ'],
  ['byakaran ra nibandha', 'व्याकरण र निबन्ध'],
  ['tapaiko naam ke ho', 'तपाईंको नाम के हो'],
  ['ksetra', 'क्षेत्र'],
  ['pariksha ko tayari garnu parxa', 'परीक्षाको तयारी गर्नुपर्छ'],
].map(([r, e]) => ({ r, e }));

let rows = [], filter = 'all', running = false, started = false, active = false;
const custom = () => store.get();
const all = () => [...BASE, ...custom().map((c) => ({ ...c, custom: true }))];
const raf = () => new Promise((r) => requestAnimationFrame(r));
const list = $('cases');

// S39: word diff aligned by LCS (a split/join mismatch used to turn every following word red), and spelling-variant equivalence:
// chandrabindu vs anusvara (ँ / ं) and the nukta-free forms are accepted spellings of the same word (e.g. पिउँछौं = पिउँछौँ).
const norm = (w) => w.replace(/[\u0901\u0902]/g, '\u0902').replace(/[।,.?!]+$/g, '');
const same = (a, b) => a === b || norm(a) === norm(b);
function align(a, b) {
  const n = a.length, m = b.length, d = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) d[i][j] = same(a[i], b[j]) ? d[i + 1][j + 1] + 1 : Math.max(d[i + 1][j], d[i][j + 1]);
  const ok = new Array(n).fill(false); let i = 0, j = 0;
  while (i < n && j < m) { if (same(a[i], b[j])) { ok[i] = true; i++; j++; } else if (d[i + 1][j] >= d[i][j + 1]) i++; else j++; }
  return ok;
}
const words = (t) => t.split(/\s+/).filter(Boolean);
const isPass = (out, exp) => out === exp || words(out).length === words(exp).length && words(out).every((w, i) => same(w, words(exp)[i]));
function wordDiff(out, exp) {
  const a = words(out), ok = align(a, words(exp));
  return a.map((w, i) => (ok[i] ? document.createTextNode(w + ' ') : h('span', { class: 'bad' }, w + ' ')));
}

function rowEl(c, i) {
  const st = c.status, el = h('div', { class: 'case ' + (st || 'pending'), style: `animation-delay:${Math.min(i, 12) * 25}ms` },
    h('div', { class: 'st' }, icon(st === 'pass' ? 'tick' : st === 'fail' ? 'x' : 'minus')),
    h('div', {}, h('div', { class: 'rm' }, c.r), h('div', { class: 'ou' }, st ? (st === 'fail' ? wordDiff(c.out, c.e) : c.out) : '\u00a0'),
      st === 'fail' ? h('div', { class: 'ex' }, h('b', {}, c.e)) : null),
    h('div', { class: 'ms' }, c.ms != null ? c.ms.toFixed(1) + ' ms' : '',
      c.custom ? h('button', { class: 'icon-btn', type: 'button', 'aria-label': 'Remove', onclick: () => { store.set(custom().filter((x) => x.r !== c.r || x.e !== c.e)); rows = []; render(); } }, icon('x')) : null));
  return el;
}

function render() {
  if (!rows.length) rows = all().map((c) => ({ ...c }));
  list.replaceChildren(...rows.map((c, i) => ({ c, i })).filter(({ c }) => filter === 'all' || c.status === 'fail').map(({ c, i }) => rowEl(c, i)));
  kpis();
}
function kpis() {
  const done = rows.filter((c) => c.status), ok = done.filter((c) => c.status === 'pass').length;
  let wt = 0, wo = 0; for (const c of done) { const b = words(c.e), a = words(c.out); wt += b.length; wo += align(b, a).filter(Boolean).length; }
  const lat = done.length ? done.reduce((s, c) => s + c.ms, 0) / done.length : 0, pct = (n, d) => (d ? (100 * n / d).toFixed(1) + '%' : '-');
  $('sum').replaceChildren(
    kpi(pct(ok, done.length), `Exact ${ok}/${done.length}`), kpi(pct(wo, wt), `Words ${wo}/${wt}`), kpi(done.length ? lat.toFixed(1) + ' ms' : '-', 'Per case'));
  const tot = rows.length || 1, m = $('meter');
  m.children[0].style.width = `calc(${(100 * ok / tot).toFixed(2)}% - 1.5px)`; m.children[1].style.width = `calc(${(100 * (done.length - ok) / tot).toFixed(2)}% - 1.5px)`;
}
const kpi = (v, l) => h('div', { class: 'kpi' }, h('b', {}, v), h('span', {}, l));

function syncRunBtn() {
  const btn = $('runall');
  if (!btn) return;
  btn.disabled = running || !core.ready;
  btn.title = !core.ready
    ? (core.status === 'error' ? 'Checks require a loaded model' : 'Loading model…')
    : '';
}

export async function runAll() {
  if (!core.ready || !core.T || running) {
    if (!core.ready && !running) toast('Checks require a loaded model');
    return;
  }
  running = true; started = true; syncRunBtn();
  rows = all().map((c) => ({ ...c })); render();
  for (let i = 0; i < rows.length; i++) {
    const c = rows[i], t0 = performance.now();
    try { const segs = await core.T.analyze(c.r, { lang: 'ne', mode: 'byakaran' }); c.out = segs.map((s) => s.out).join(''); } catch (e) { c.out = String(e); }
    c.ms = performance.now() - t0; c.status = isPass(c.out, c.e) ? 'pass' : 'fail';
    const el = list.children[filter === 'all' ? i : -1]; if (el) el.replaceWith(rowEl(c, 0)); else if (filter !== 'all') render();
    kpis(); await raf();
  }
  running = false; syncRunBtn();
}

function addCase() {
  const r = h('input', { class: 'field-input mono', placeholder: 'roman', autocapitalize: 'off', spellcheck: 'false', 'aria-label': 'Roman input' });
  const e = h('input', { class: 'field-input dev', placeholder: 'देवनागरी', spellcheck: 'false', 'aria-label': 'Expected output' });
  const go = () => { if (!r.value.trim() || !e.value.trim()) return; store.set([...custom(), { r: r.value.trim(), e: e.value.trim() }]); closeDialog(); rows = []; render(); runAll(); };
  [r, e].forEach((i) => i.addEventListener('keydown', (ev) => { if (ev.key === 'Enter') go(); }));
  openDialog({ title: 'New case', focus: 'input', body: h('div', { class: 'sheet-b stack' }, r, e, h('div', { class: 'row-end' }, h('button', { class: 'btn text', type: 'button', onclick: () => closeDialog() }, 'Cancel'), h('button', { class: 'btn filled', type: 'button', onclick: go }, 'Add'))) });
}

function renderBenchTable() {
  const tbody = $('bench-body');
  if (!tbody) return;
  const activeEngine = resolveEngine(core.engine);
  tbody.replaceChildren(...MODEL_CATALOG.map((m) => {
    const isActive = m.id === activeEngine;
    const badge = m.tier ? h('span', { class: 'bench-badge' + (isActive ? ' active' : '') }, isActive ? 'Active' : m.tier) : null;
    return h('tr', { class: isActive ? 'hi' : (m.selectable ? '' : 'catalog-row'), 'data-model': m.id },
      h('td', {}, h('span', { class: 'bench-name' }, m.name), badge),
      h('td', {}, m.size),
      h('td', {}, m.publicFull),
      h('td', {}, m.frequent),
      h('td', {}, m.entities),
      h('td', {}, m.humanNe),
      h('td', {}, m.longSent));
  }));
}

seg($('filter-seg'), [{ value: 'all', label: 'All' }, { value: 'fail', label: 'Failing' }], 'all', (v) => { filter = v; render(); });
$('runall').onclick = runAll; $('add-case').onclick = addCase;
render();
renderBenchTable();
mountRecoveryBanner($('check-recovery'), { contextHint: 'Accuracy checks require a loaded model.' });
syncRunBtn();
onStatus(() => {
  syncRunBtn();
  renderBenchTable();
  if (active && !started && core.ready) runAll();
});
whenReady(() => { syncRunBtn(); renderBenchTable(); if (active && !started) runAll(); });
export function activate(on) { active = on; syncRunBtn(); renderBenchTable(); if (on && !started && core.ready) runAll(); }
