// Write view: caret-anchored IME. Context-aware candidates, learned choices, backspace-to-roman, autosave.
import { JOIN_DEFAULT } from '../tlm.js';
import { core, whenReady, registerCommand, $, MOD } from './core.js';
import { S, set, prefs, library, onChange } from './store.js';
import { h, icon, seg, toast, copyText, download, openContext, openDialog, closeDialog } from './ui.js';
import * as X from './tools.js';
import { preetiToUnicode, unicodeToPreeti } from './preeti.js';

const JOIN = new Set(JOIN_DEFAULT);
const DEVA = /[\u0900-\u097F]/;
const DIG = '०१२३४५६७८९';
const ta = $('ime'), mirror = $('mirror'), hit = $('hit'), box = $('cands'), editor = $('editor');
const origMap = new Map();
let ctxMark = null;
const F = { open: false, q: '', cs: false, ranges: [], cur: 0 };

let cands = [], candsFor = '', rawFirst = '', sel = 0, seq = 0, pending = null, last = null, freshT = 0, saveT = 0, documentRevision = 0;

/* ---------- helpers ---------- */
const SCHEME_RE = /^(?:https?|ftp|mailto|file)$/i;
function spanBefore(before) {
  const m = /\S+$/.exec(before || '');
  return m ? m[0] : '';
}
function isGuardedSpan(span) {
  if (!span) return false;
  const s = span.replace(/^[\(\[\{<"']+/, '');
  if (!s) return false;
  if (/^(?:https?:\/\/|www\.|[#@])/i.test(s)) return true;
  if (/^(?:https?|ftp|mailto|file):/i.test(s)) return true;
  if (/:\/\/|[@/]/.test(s)) return true;
  if (/[A-Za-z0-9]\.[A-Za-z]/.test(s)) return true;
  return false;
}
function isSchemePrefix(span) {
  return SCHEME_RE.test((span || '').replace(/^[\(\[\{<"']+/, ''));
}
function isWwwPrefix(span) {
  return /^www$/i.test((span || '').replace(/^[\(\[\{<"']+/, ''));
}
function getTok() {
  if (S.typing !== 'ne' || ta.selectionStart !== ta.selectionEnd) return null;
  const c = ta.selectionStart, before = ta.value.slice(0, c);
  if (isGuardedSpan(spanBefore(before))) return null;
  const m = /[A-Za-z][A-Za-z0-9']*$/.exec(before);
  return m ? { tok: m[0], start: c - m[0].length, end: c } : null;
}
function replace(start, end, text) {
  ta.focus({ preventScroll: true }); ta.setSelectionRange(start, end);
  let ok = false; try { ok = document.execCommand('insertText', false, text); } catch { /* fall through */ }
  if (!ok) { ta.setRangeText(text, start, end, 'end'); ta.dispatchEvent(new Event('input', { bubbles: true })); }
}
function fit() {
  const y = scrollY; ta.style.height = '0px'; ta.style.height = ta.scrollHeight + 'px'; if (scrollY !== y) scrollTo(scrollX, y);
}
function counts() {
  const w = ta.value.trim() ? ta.value.trim().split(/\s+/).length : 0, c = [...ta.value].length;
  $('ime-count').textContent = `${w} ${w === 1 ? 'word' : 'words'}${c ? '  ' + c + ' chars' : ''}`;
}

/* ---------- candidates ---------- */
async function ctxCands(t, plain, beforeText = ta.value.slice(0, t.start), channel = 'ime-ctx') {
  const T = core.T, lang = S.lang;
  if (!S.ctx || lang !== 'ne') return null;
  const before = beforeText;
  if (before && !/\s$/.test(before)) return null;
  const words = before.split(/[।?!\n]/).pop().trim().split(/\s+/).filter((w) => DEVA.test(w)).slice(-6);
  if (!words.length) return null;
  try {
    const segs = await T.analyze(words.join(' ') + ' ' + t.tok, { lang, mode: 'byakaran', _ch: channel });
    const l = segs[segs.length - 1];
    if (!l || !l.word) return null;
    if (l.src === t.tok) {
      if (!l.alts?.length && !l.out) return null;
      return [...new Set([l.out, ...(l.alts || []), ...plain])].slice(0, 5);
    }
    // Joined postposition (Padayog): e.g. prev='स्कूल', tok='ma' -> l.src='स्कूल ma', l.out='स्कूलमा'
    const prevW = words[words.length - 1];
    if (l.src && l.src.endsWith(' ' + t.tok) && l.out && prevW && l.out.startsWith(prevW) && l.out.length > prevW.length) {
      const joinedTok = l.out.slice(prevW.length);
      return [...new Set([joinedTok, ...plain])].slice(0, 5);
    }
    return null;
  } catch (e) { console.warn('context ranking failed', e); return null; }
}
const CTX_AMBIG = new Set(['ma', 'ki', 'pani', 'khana', 'para', 'paraa', 'baba']);
const withPrefs = (list, t, hasCtx = false) => {
  list = list.slice(); rawFirst = list[0] || '';
  const p = (hasCtx && CTX_AMBIG.has(t.tok.toLowerCase())) ? null : prefs.get(S.lang, t.tok);
  if (p && p !== t.tok) list = [p, ...list.filter(w => w !== p)].slice(0, 5);
  if (!list.includes(t.tok)) list.push(t.tok);
  return list;
};

async function refresh() {
  const my = ++seq, t = getTok(), T = core.T;
  pending = null;
  if (!t || !T || candsFor !== t.tok) { cands = []; candsFor = ''; sel = 0; paint(null); }
  if (!t || !T) return;
  const t0 = performance.now();
  const plainP = (!T.isWord || T.isWord(t.tok))
    ? T.candidates(t.tok, { lang: S.lang, n: 5 }).catch(() => [])
    : Promise.resolve([]);
  const request = { ...t, plain: plainP };
  pending = request;
  const current = () => my === seq && T === core.T && getTok()?.end === t.end;
  const plain = await request.plain;
  if (!current()) return;
  request.ctxDone = !S.ctx || S.lang !== 'ne';
  if (!plain.length) {
    pending = null; cands = []; candsFor = t.tok; sel = 0; paint(null);
    $('ime-stat').textContent = `${(performance.now() - t0).toFixed(1)} ms`;
    return;
  }
  cands = withPrefs(plain, t); candsFor = t.tok; sel = Math.min(sel, cands.length - 1);
  paint(t);
  $('ime-stat').textContent = `${(performance.now() - t0).toFixed(1)} ms`;
  const better = await ctxCands(t, plain);
  request.ctxDone = true;
  if (!current() || !better || sel !== 0) return;
  const next = withPrefs(better, t, true);
  if (next.join('|') !== cands.join('|')) { cands = next; paint(t); }
}

/* ---------- rendering ---------- */
function paintMirror(t) {
  const v = ta.value, marks = [];
  if (F.open) F.ranges.forEach((r, i) => marks.push({ s: r[0], e: r[1], c: i === F.cur ? 'fc' : 'fm' }));
  if (ctxMark) marks.push({ s: ctxMark[0], e: ctxMark[1], c: 'tg' });
  if (t) marks.push({ s: t.start, e: t.end, c: 'cm' });
  marks.sort((a, b) => a.s - b.s);
  const frag = document.createDocumentFragment(); let pos = 0, mk = null;
  for (const m of marks) {
    if (m.s < pos) continue;
    frag.append(v.slice(pos, m.s)); const el = h('mark', { class: m.c }, v.slice(m.s, m.e)); frag.append(el); pos = m.e; if (m.c === 'cm') mk = el;
  }
  frag.append(v.slice(pos) + '\u200b'); mirror.replaceChildren(frag);
  return mk;
}
function paint(t) {
  const wasShown = box.classList.contains('show');
  const mk = paintMirror(t);
  if (!t || !cands.length) { box.classList.remove('show'); return; }
  box.replaceChildren(h('span', { class: 'compose' }, t.tok));
  cands.forEach((w, i) => {
    const isRoman = i === cands.length - 1 && w === t.tok;
    box.append(h('button', { type: 'button', tabindex: '-1', class: 'cand' + (i === sel ? ' sel' : '') + (isRoman ? ' rom' : ''), style: `--k:${i}`, onmousedown: (e) => e.preventDefault(), onclick: () => { commit(i, ''); if (!isRoman) refresh(); } },
      h('span', { class: 'n' }, String(isRoman ? 0 : i + 1)), w));
  });
  if (!wasShown) { box.classList.add('fresh'); clearTimeout(freshT); freshT = setTimeout(() => box.classList.remove('fresh'), 500); }
  place(mk);
  box.classList.add('show');
  box.querySelector('.sel')?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
}
function place(mk) {
  const wide = matchMedia('(min-width: 840px) and (pointer: fine)').matches;
  box.classList.toggle('docked', !wide);
  if (!wide || !mk) return;
  const r = mk.getClientRects()[0] || mk.getBoundingClientRect(), fr = editor.getBoundingClientRect(), bw = box.offsetWidth, bh = box.offsetHeight;
  let x = r.left - fr.left - 10, y = r.bottom - fr.top + 8;
  x = Math.max(12, Math.min(x, fr.width - bw - 12));
  if (r.bottom + bh + 16 > innerHeight && r.top - bh - 16 > 0) y = r.top - fr.top - bh - 8;
  box.style.transform = `translate(${x}px, ${y}px)`;
}

/* ---------- commit ---------- */
function learn(tok, word, first = rawFirst) {
  if (!S.learn || word === tok) return;
  if (word !== first) prefs.put(S.lang, tok, word); else prefs.remove(S.lang, tok);
}
function commit(i, suffix) {
  const t = getTok(); if (!t || !cands.length || candsFor !== t.tok) return false;
  if (i === 0 && suffix && S.ctx && S.lang === 'ne' && CTX_AMBIG.has(t.tok.toLowerCase()) && pending?.tok === t.tok && !pending.ctxDone) return false;
  const w = cands[i] ?? cands[0]; let start = t.start;
  if (S.autojoin && S.lang === 'ne' && JOIN.has(w) && DEVA.test(ta.value[start - 2] || '') && ta.value[start - 1] === ' ') start -= 1;
  const orig = ta.value.slice(start, t.end), out = w + suffix;
  learn(t.tok, w); if (w !== t.tok && DEVA.test(w)) origMap.set(w, t.tok);
  replace(start, t.end, out);
  last = { from: start, to: start + out.length, out, orig };
  sel = 0; cands = []; candsFor = ''; seq++; paint(null);
  return true;
}
function revert() {
  if (!last || ta.selectionStart !== last.to || ta.selectionEnd !== last.to || ta.value.slice(last.from, last.to) !== last.out) return false;
  const l = last; last = null; replace(l.from, l.to, l.orig); return true;
}
const SUFFIX = { ' ': ' ', Enter: '\n', Tab: '' };
function suffixFor(k) {
  if (k in SUFFIX) return SUFFIX[k];
  if (k === '.') return S.lang === 'ne' ? '।' : '.';
  if (/^[,?!;:]$/.test(k)) return k;
  return null;
}

// Write the separator immediately. A slow model can only replace the sealed
// Roman range. Edits inside that prefix cancel it and all dependent requests.
const commits = [];
let applying = false;
function cancelCommits() { commits.length = 0; }
function deferCommit(t, suffix) {
  const request = pending?.tok === t.tok && pending.end === t.end ? pending : null;
  // Only this word owns its preview. A later arrow key must not change a queued choice.
  const choice = request && candsFor === t.tok ? cands[sel] : undefined;
  const job = { ...t, suffix, T: core.T, lang: S.lang, plain: request?.plain, choice, first: rawFirst };
  if (suffix) replace(t.end, t.end, suffix);
  else { seq++; cands = []; candsFor = ''; paint(null); }
  job.prefix = ta.value.slice(0, t.end + suffix.length);
  commits.push(job);
  if (commits.length === 1) drainCommits();
}
async function drainCommits() {
  while (commits.length) {
    const job = commits[0], { T, lang, tok, suffix } = job;
    const valid = () => commits[0] === job && T === core.T && S.lang === lang && S.typing === 'ne';
    try {
      let plain = await job.plain;
      if (!valid()) return;
      // The worker may have coalesced the preview while the next word was typed.
      if (!plain?.length) plain = await T.candidates(tok, { lang, n: 5, _ch: 'ime-commit' });
      if (!valid()) return;
      const { start, end } = job;
      const isAmbig = CTX_AMBIG.has(tok.toLowerCase());
      const better = (job.choice && !isAmbig) ? null : await ctxCands(job, plain, ta.value.slice(0, start), 'ime-commit-context');
      if (!valid()) return;
      const pref = (better && isAmbig) ? null : prefs.get(lang, tok);
      const word = (better && isAmbig) ? better[0] : (job.choice || pref || (better || plain)[0]);
      const stop = end + suffix.length;
      if (!word || word === tok || ta.value.slice(start, stop) !== tok + suffix ||
          !ta.value.startsWith(job.prefix) || document.activeElement !== ta || ta.selectionStart < stop) continue;
      const from = S.autojoin && lang === 'ne' && JOIN.has(word) && DEVA.test(ta.value[start - 2] || '') && ta.value[start - 1] === ' ' ? start - 1 : start;
      const a = ta.selectionStart, b = ta.selectionEnd, dir = ta.selectionDirection;
      const orig = ta.value.slice(from, end), delta = word.length - orig.length;
      applying = true;
      try { replace(from, end, word); } finally { applying = false; }
      ta.setSelectionRange(a + delta, b + delta, dir);
      if (job.choice) learn(tok, word, job.first);
      if (DEVA.test(word)) origMap.set(word, tok);
      for (const later of commits.slice(1)) {
        later.start += delta; later.end += delta;
        later.prefix = ta.value.slice(0, later.end + later.suffix.length);
      }
      if (a === stop && a === b) last = { from, to: stop + delta, out: word + suffix, orig };
      refresh();
    } catch (error) { if (valid()) console.warn('Kept Roman input', error); }
    finally { if (commits[0] === job) commits.shift(); }
  }
}
ta.addEventListener('beforeinput', e => {
  if (applying || !commits.length) return;
  const lastJob = commits[commits.length - 1], stop = lastJob.end + lastJob.suffix.length;
  if (ta.selectionStart < stop || (ta.selectionStart === stop && e.inputType?.startsWith('delete')) ||
      e.inputType?.startsWith('history') || e.isComposing) cancelCommits();
});

/* ---------- events ---------- */
ta.addEventListener('keydown', (e) => {
  if (e.isComposing) return;
  if ((e.ctrlKey || e.metaKey) && e.code === 'Space') { e.preventDefault(); typing.set(S.typing === 'ne' ? 'en' : 'ne', true); return; }
  if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key.toLowerCase() === 'f' || e.key.toLowerCase() === 'h')) { e.preventDefault(); openFind(); return; }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const t = getTok(), k = e.key;
  if (t && core.T) {
    const span = spanBefore(ta.value.slice(0, ta.selectionStart));
    if ((k === ':' && isSchemePrefix(span)) || (k === '.' && isWwwPrefix(span)) || k === '/') {
      cands = []; candsFor = ''; sel = 0; seq++; paint(null);
      return;
    }
    const sfx = suffixFor(k);
    if (sfx !== null) {
      e.preventDefault();
      const chosen = candsFor === t.tok ? cands[sel] : undefined;
      const dotSfx = k === '.' && candsFor === t.tok && (!cands.length || (chosen && !DEVA.test(chosen))) ? '.' : sfx;
      if (!pending && candsFor === t.tok && !cands.length) { if (dotSfx) replace(t.end, t.end, dotSfx); }
      else if (commits.length || !commit(sel, dotSfx)) deferCommit(t, dotSfx);
      return;
    }
    if (k === 'ArrowRight' || k === 'ArrowDown') { if (cands.length) {
      e.preventDefault(); sel = (sel + 1) % cands.length; paint(t);
    } return; }
    if (k === 'ArrowLeft' || k === 'ArrowUp') { if (cands.length) {
      e.preventDefault(); sel = (sel - 1 + cands.length) % cands.length; paint(t);
    } return; }
    if (k === 'Escape') { e.preventDefault(); seq++; pending = null; cands = []; candsFor = t.tok; paint(null); return; }
    if (/^[0-9]$/.test(k)) {
      const idx = k === '0' ? cands.length - 1 : +k - 1;
      if (idx >= 0 && idx < cands.length) { e.preventDefault(); commit(idx, ''); if (k !== '0') refresh(); return; }
    }
  } else {
    if (k === 'Backspace' && revert()) { e.preventDefault(); return; }
    if (S.typing === 'ne' && S.lang === 'ne') {
      const span = spanBefore(ta.value.slice(0, ta.selectionStart));
      if (S.digits && /^[0-9]$/.test(k) && !isGuardedSpan(span)) { e.preventDefault(); replace(ta.selectionStart, ta.selectionEnd, DIG[+k]); return; }
      if (k === '.' && !isGuardedSpan(span) && DEVA.test(ta.value[ta.selectionStart - 1] || '')) { e.preventDefault(); replace(ta.selectionStart, ta.selectionEnd, '।'); return; }
    }
  }
});
ta.addEventListener('input', () => { documentRevision++; last = null; sel = 0; fit(); counts(); if (!applying) refresh(); clearTimeout(saveT); saveT = setTimeout(() => library.setText(ta.value), 300); if (F.open) findRun(false); });
const saveDocument = () => { clearTimeout(saveT); library.setText(ta.value); };
addEventListener('pagehide', saveDocument);
document.addEventListener('visibilitychange', () => { if (document.hidden) saveDocument(); });
document.addEventListener('tlm:loading', () => { cancelCommits(); seq++; cands = []; candsFor = ''; sel = 0; paint(null); });
ta.addEventListener('click', refresh);
ta.addEventListener('keyup', (e) => { if (e.key.startsWith('Arrow') && !(getTok() && cands.length)) refresh(); });
ta.addEventListener('blur', () => { setTimeout(() => { if (document.activeElement !== ta) { cands = []; paint(null); } }, 120); });
addEventListener('resize', () => { fit(); const t = getTok(); if (t && cands.length) paint(t); });
if (window.visualViewport) {
  const kb = () => { const v = visualViewport, d = innerHeight - v.height - v.offsetTop; if (d > 80) document.documentElement.style.setProperty('--kb', d + 'px'); else document.documentElement.style.removeProperty('--kb'); };
  visualViewport.addEventListener('resize', kb); visualViewport.addEventListener('scroll', kb);
}

/* ---------- toolbar ---------- */
const typing = seg($('typing-seg'), [{ value: 'ne', label: 'अ' }, { value: 'en', label: 'A' }], S.typing, (v) => { set({ typing: v }); cands = []; paint(null); ta.focus(); });
$('typing-seg').querySelector('[data-v="ne"]').setAttribute('data-tip', `Nepali  ${MOD}+Space`);
$('typing-seg').querySelector('[data-v="en"]').setAttribute('data-tip', 'English');
const applyFs = () => { document.documentElement.style.setProperty('--fs', S.fs + 'px'); fit(); };
const bump = (d) => { set({ fs: Math.max(14, Math.min(40, S.fs + d)) }); };
$('fs-dn').onclick = () => bump(-2); $('fs-up').onclick = () => bump(2);

/* ---------- document actions ---------- */
const stamp = () => { const d = new Date(), p = (n) => String(n).padStart(2, '0'); return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}`; };
const sync = () => { ta.dispatchEvent(new Event('input')); };
const undo = () => { ta.focus({ preventScroll: true }); document.execCommand('undo'); };
const redo = () => { ta.focus({ preventScroll: true }); document.execCommand('redo'); };
export async function copyDoc() { if (!ta.value) return; toast((await copyText(ta.value)) ? 'Copied' : 'Copy failed'); }
export function downloadDoc() { if (!ta.value) return; download(`nepali-${stamp()}.txt`, ta.value); toast('Downloaded'); }
export function clearDoc() {
  const prev = ta.value; if (!prev) return;
  cancelCommits(); ta.value = ''; sync(); ta.focus();
  const revision = documentRevision;
  toast('Cleared', { action: 'Undo', onAction: () => {
    if (revision !== documentRevision) { toast('Text changed'); return; }
    ta.value = prev; sync(); ta.focus();
  } });
}
export function appendToDoc(text) { const v = ta.value; ta.value = v && !/\s$/.test(v) ? v + '\n' + text : v + text; sync(); }
function loadDoc(d) {
  // The library has already switched its active id. Never save the old text here.
  clearTimeout(saveT); cancelCommits(); origMap.clear();
  ta.value = d.text; last = null; cands = []; F.ranges = []; sync(); ta.focus({ preventScroll: true });
}
function newDoc() { saveDocument(); loadDoc(library.create()); }

async function applyTx(label, fn) {
  let a = ta.selectionStart, b = ta.selectionEnd; if (a === b) { a = 0; b = ta.value.length; }
  const original = ta.value, revision = documentRevision, selection = [ta.selectionStart, ta.selectionEnd], src = original.slice(a, b); if (!src.trim()) { toast('Nothing to change'); return; }
  let out; try { out = await fn(src); } catch (e) { console.error(e); toast('Failed'); return; }
  if (revision !== documentRevision || ta.value !== original || ta.selectionStart !== selection[0] || ta.selectionEnd !== selection[1]) { toast('Text changed; try again'); return; }
  if (out === src) { toast('No changes'); return; }
  replace(a, b, out); toast(label, { action: 'Undo', onAction: undo });
}
async function toNepali(s, diacritics = false) {
  if (!core.T) throw new Error('Engine not ready');
  const parts = await core.T.analyze(s, { lang: S.lang, mode: 'byakaran', diacritics });
  if (!parts?.length) throw new Error('No conversion returned');
  return parts.map(x => x.out).join('');
}
const selOrAll = () => { const a = ta.selectionStart, b = ta.selectionEnd; return a === b ? ta.value : ta.value.slice(a, b); };
async function exportRoman(kind) {
  const t = X.romanize(selOrAll()); if (!t.trim()) return;
  if (kind === 'copy') toast((await copyText(t)) ? 'Copied' : 'Copy failed'); else { download(`roman-${stamp()}.txt`, t); toast('Downloaded'); }
}
async function shareDoc() {
  const t = selOrAll(); if (!t.trim()) return;
  try { await navigator.share({ text: t }); } catch { /* cancelled */ }
}

/* ---------- find and replace ---------- */
let findSeq = 0;
const fq = $('f-q'), fr = $('f-r'), fbar = $('findbar');
function findRun(jump = true) {
  const v = F.cs ? ta.value : ta.value.toLowerCase(), q = F.cs ? fq.value : fq.value.toLowerCase(); F.q = fq.value; F.ranges = [];
  const scan = (qq) => { for (let i = v.indexOf(qq); i >= 0 && F.ranges.length < 5000; i = v.indexOf(qq, i + qq.length)) F.ranges.push([i, i + qq.length]); };
  if (q) scan(q);
  if (q && !F.ranges.length && /^[a-z']+$/.test(q) && core.T) {
    const my = ++findSeq;
    core.T.candidates(q, { lang: S.lang, n: 2, _ch: 'find' }).then((c) => { if (my !== findSeq || !F.open || fq.value.toLowerCase() !== q || F.ranges.length) return; for (const alt of c) { scan(alt); if (F.ranges.length) break; } if (F.ranges.length) { F.cur = 0; $('f-n').textContent = `1/${F.ranges.length}`; fbar.classList.remove('none'); paintMirror(getTok()); showCur(); } }).catch(() => {});
  }
  if (F.cur >= F.ranges.length) F.cur = 0;
  $('f-n').textContent = !q ? '' : F.ranges.length ? `${F.cur + 1}/${F.ranges.length}` : '0';
  fbar.classList.toggle('none', !!q && !F.ranges.length);
  paintMirror(getTok()); if (jump) showCur();
}
function showCur() { mirror.querySelector('.fc')?.scrollIntoView({ block: 'center', behavior: 'smooth' }); }
function stepFind(d) { if (!F.ranges.length) return; F.cur = (F.cur + d + F.ranges.length) % F.ranges.length; findRun(); }
export function openFind() {
  const sel = ta.value.slice(ta.selectionStart, ta.selectionEnd);
  if (!F.open) { F.open = true; fbar.hidden = false; fbar.classList.remove('out'); $('ime-find').setAttribute('aria-pressed', 'true'); }
  if (sel && !sel.includes('\n')) fq.value = sel;
  fq.focus(); fq.select(); findRun(true);
}
function closeFind() {
  if (!F.open) return; F.open = false; F.ranges = []; $('ime-find').setAttribute('aria-pressed', 'false');
  fbar.classList.add('out'); setTimeout(() => { if (!F.open) { fbar.hidden = true; fbar.classList.remove('out'); } }, 200);
  paintMirror(getTok()); ta.focus({ preventScroll: true });
}
function replaceOne() {
  const r = F.ranges[F.cur]; if (!r) return;
  replace(r[0], r[1], fr.value); findRun(true); fr.focus();
}
function replaceAll() {
  if (!F.ranges.length) return; const n = F.ranges.length; let out = '', pos = 0; const v = ta.value;
  for (const [s, e] of F.ranges) { out += v.slice(pos, s) + fr.value; pos = e; }
  out += v.slice(pos); replace(0, v.length, out); findRun(false); toast(`${n} replaced`, { action: 'Undo', onAction: undo });
}
fq.addEventListener('input', () => { F.cur = 0; findRun(true); });
fq.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); stepFind(e.shiftKey ? -1 : 1); } });
fr.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); replaceOne(); } });
fbar.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeFind(); } });
$('f-next').onclick = () => stepFind(1); $('f-prev').onclick = () => stepFind(-1); $('f-x').onclick = closeFind;
$('f-one').onclick = replaceOne; $('f-all').onclick = replaceAll;
$('f-case').onclick = (e) => { F.cs = !F.cs; e.currentTarget.setAttribute('aria-pressed', String(F.cs)); F.cur = 0; findRun(true); };
$('ime-find').onclick = () => (F.open ? closeFind() : openFind());

/* ---------- context menu ---------- */
function hitTest({ x, y, idx }) {
  const v = ta.value, spans = []; let pos = 0; const frag = document.createDocumentFragment();
  for (const m of v.matchAll(X.WORD_RE)) {
    frag.append(v.slice(pos, m.index)); const sp = h('span', {}, m[0]); sp._r = [m.index, m.index + m[0].length]; spans.push(sp); frag.append(sp); pos = m.index + m[0].length;
  }
  frag.append(v.slice(pos) + '\u200b'); hit.replaceChildren(frag);
  let found = null, rect = null;
  for (const sp of spans) {
    for (const r of sp.getClientRects()) {
      const ok = idx != null ? idx >= sp._r[0] && idx <= sp._r[1] : x >= r.left - 2 && x <= r.right + 2 && y >= r.top - 3 && y <= r.bottom + 3;
      if (ok) { found = sp._r; rect = r; break; }
    }
    if (found) break;
  }
  hit.replaceChildren(); return found ? { r: found, rect } : null;
}
const romanOf = (w) => {
  if (origMap.has(w)) return origMap.get(w);
  const e = prefs.entries().find((x) => x.word === w && x.lang === S.lang); if (e) return e.roman;
  return X.romanizeWord(w);
};
async function altsFor(roman, before) {
  const T = core.T; if (!T) return [];
  const plain = await T.candidates(roman, { lang: S.lang, n: 6, force: true, _ch: 'word-menu' }).catch(() => []);
  const sentence = before.split(/[।?!\n]/).pop();
  const better = !sentence.trim() || /\s$/.test(sentence) ? await ctxCands({ tok: roman }, plain, before, 'word-menu-ctx').catch(() => null) : null;
  return { plain, list: [...new Set([...(better || []), ...plain])] };
}
function replaceRange(a, b, text) { replace(a, b, text); ta.setSelectionRange(a + text.length, a + text.length); }
function clipboardRange() {
  const a = ta.selectionStart, b = ta.selectionEnd, revision = documentRevision;
  return { a, b, current: () => revision === documentRevision && ta.selectionStart === a && ta.selectionEnd === b && S.view === 'write' };
}
async function pasteAt() {
  const target = clipboardRange();
  try { const t = await navigator.clipboard.readText(); if (t && target.current()) replace(target.a, target.b, t); }
  catch { ta.focus(); toast(`Press ${MOD}+V`); }
}
const selText = () => ta.value.slice(ta.selectionStart, ta.selectionEnd);
async function copySel() { const t = selText(); if (t) toast((await copyText(t)) ? 'Copied' : 'Copy failed'); }
async function cutSel() {
  const t = selText(), target = clipboardRange(); if (!t) return;
  if (!await copyText(t)) { toast('Copy failed'); return; }
  if (target.current()) { replace(target.a, target.b, ''); toast('Cut', { action: 'Undo', onAction: undo }); }
}
const selectRange = (r) => { ta.focus({ preventScroll: true }); ta.setSelectionRange(r.start, r.end); };
const sub = (label, icon, items) => ({ label, icon, sub: items });
const textTool = (tool) => async (s) => {
  if (!core.T || !core.T.textTool) throw new Error('Engine not ready');
  return core.T.textTool(tool, s);
};
const txItems = {
  write: () => [
    { icon: 'spark', label: 'Fix spelling and spacing', run: () => applyTx('Fixed', textTool('fix')) },
    { icon: 'sentence', label: 'Make formal (तपाईं)', run: () => applyTx('Made formal', textTool('formal')) },
    { icon: 'lines', label: 'Summarize', run: () => applyTx('Summarized', textTool('summary')) },
  ],
  convert: () => [
    { icon: 'wand', label: 'Roman to Nepali', run: () => applyTx('Converted', toNepali) },
    { icon: 'wand', label: 'Roman with diacritics', run: () => applyTx('Converted', s => toNepali(s, true)) },
    { icon: 'roman', label: 'Nepali to Roman', run: () => applyTx('Romanized', async (s) => X.romanize(s)) },
    { icon: 'swap', label: 'Preeti to Unicode', run: () => applyTx('Converted to Unicode', async (s) => preetiToUnicode(s)) },
    { icon: 'swap', label: 'Unicode to Preeti', run: () => applyTx('Converted to Preeti', async (s) => unicodeToPreeti(s)) },
  ],
  clean: () => [
    { icon: 'sentence', label: 'Fix punctuation', run: () => applyTx('Punctuation fixed', async (s) => X.fixPunct(s)) },
    { icon: 'link', label: 'Join vibhakti', run: () => applyTx('Joined', async (s) => X.joinVibhakti(s, JOIN)) },
    { icon: 'eraser', label: 'Trim spaces', run: () => applyTx('Trimmed', async (s) => X.trimSpaces(s)) },
    { icon: 'lines', label: 'One sentence per line', run: () => applyTx('Split', async (s) => X.oneSentencePerLine(s)) },
  ],
  digits: () => [
    { icon: 'hash', label: 'Nepali digits', run: () => applyTx('Digits changed', async (s) => X.toNepaliDigits(s)) },
    { icon: 'hash', label: 'Latin digits', run: () => applyTx('Digits changed', async (s) => X.toLatinDigits(s)) },
  ],
  lines: () => [
    { icon: 'lines', label: 'Sort lines', run: () => applyTx('Sorted', async (s) => X.sortLines(s)) },
    { icon: 'lines', label: 'Remove duplicates', run: () => applyTx('Deduplicated', async (s) => X.dedupeLines(s)) },
    { icon: 'lines', label: 'Remove blank lines', run: () => applyTx('Cleaned', async (s) => X.removeBlank(s)) },
  ],
  export: () => [
    { icon: 'copy', label: 'Copy', run: copyDoc },
    { icon: 'roman', label: 'Copy as Roman', run: () => exportRoman('copy') },
    { icon: 'download', label: 'Download text', run: downloadDoc },
    { icon: 'download', label: 'Download as Roman', run: () => exportRoman('dl') },
    navigator.share ? { icon: 'share', label: 'Share', run: shareDoc } : null,
  ].filter(Boolean),
};
const toolsItems = () => [
  { icon: 'find', label: 'Find and replace', kbd: [MOD, 'F'], run: openFind },
  { icon: 'file', label: 'Documents', run: openDocs },
  { icon: 'book', label: 'Dictionary', run: () => document.dispatchEvent(new CustomEvent('tlm:dict')) },
  sub(`Text size (${S.fs}px)`, 'case', [
    { icon: 'plus', label: 'Larger text', run: () => bump(2), disabled: S.fs >= 40 },
    { icon: 'minus', label: 'Smaller text', run: () => bump(-2), disabled: S.fs <= 14 },
    { icon: 'tune', label: 'Default (18px)', run: () => set({ fs: 18 }), disabled: S.fs === 18 },
  ]),
  { icon: 'chart', label: 'Statistics', run: openStats },
  { sep: true },
  sub('Write', 'spark', txItems.write()), sub('Convert', 'swap', txItems.convert()), sub('Clean up', 'eraser', txItems.clean()), sub('Digits', 'hash', txItems.digits()),
  sub('Lines', 'lines', txItems.lines()), sub('Export', 'share', txItems.export()),
  { sep: true },
  { icon: 'trash', label: 'Clear editor', danger: true, run: clearDoc },
];
function clipboardRows(has) {
  return [{ icon: 'cut', label: 'Cut', kbd: [MOD, 'X'], run: cutSel, disabled: !has }, { icon: 'copy', label: 'Copy', kbd: [MOD, 'C'], run: copySel, disabled: !has }, { icon: 'paste', label: 'Paste', kbd: [MOD, 'V'], run: pasteAt }];
}
async function openWriteMenu(e) {
  e.preventDefault();
  const v = ta.value, kb = e.clientX === 0 && e.clientY === 0 && e.button !== 2;
  let a = ta.selectionStart, b = ta.selectionEnd;
  const found = hitTest(kb ? { idx: a } : { x: e.clientX, y: e.clientY });
  const pos = kb && found ? { x: found.rect.left, y: found.rect.bottom } : { x: e.clientX || 80, y: e.clientY || 160 };
  const onClose = () => { ctxMark = null; paintMirror(getTok()); };
  const mark = (s, t) => { ctxMark = [s, t]; paintMirror(null); };
  cands = []; paint(null);
  if (a !== b && (!found || (found.r[0] >= a && found.r[1] <= b) || kb)) {
    const t = v.slice(a, b), nl = (t.match(X.WORD_RE) || []).length, hasLatin = /[A-Za-z]/.test(t), hasDeva = X.DEVA.test(t);
    mark(a, b);
    openContext({ ...pos, onClose, header: h('div', { class: 'ctx-head' }, h('span', { class: 'ch-w sm' }, t.length > 28 ? t.slice(0, 26) + '…' : t.replace(/\n/g, ' ')), h('span', { class: 'ch-r' }, `${nl} ${nl === 1 ? 'word' : 'words'}`)),
      items: [
        hasLatin ? { icon: 'wand', label: 'Convert to Nepali', run: () => applyTx('Converted', toNepali) } : null,
        hasDeva ? { icon: 'roman', label: 'Copy as Roman', run: async () => toast((await copyText(X.romanize(t))) ? 'Copied' : 'Copy failed') } : null,
        hasDeva ? { icon: 'roman', label: 'Replace with Roman', run: () => applyTx('Romanized', async (s) => X.romanize(s)) } : null,
        { sep: true }, ...clipboardRows(true), { sep: true },
        { icon: 'find', label: 'Find in text', run: openFind },
        sub('Convert', 'swap', txItems.convert()), sub('Clean up', 'eraser', txItems.clean()), sub('Digits', 'hash', txItems.digits()),
        { icon: 'select', label: 'Select all', run: () => { ta.focus(); ta.select(); } },
        { icon: 'x', label: 'Delete', danger: true, run: () => replace(a, b, '') },
      ].filter(Boolean) });
    return;
  }
  if (found) {
    const [s, t] = found.r, w = v.slice(s, t), isDeva = X.DEVA.test(w), roman = isDeva ? romanOf(w) : w;
    ta.setSelectionRange(s, t); mark(s, t);
    const pinned = prefs.get(S.lang, roman) === w, before = v.slice(0, s);
    const joinable = S.lang === 'ne' && JOIN.has(w) && X.DEVA.test(v[s - 2] || '') && v[s - 1] === ' ';
    const h1 = openContext({ ...pos, onClose, chips: 'loading',
      header: isDeva ? h('div', { class: 'ctx-head' }, h('span', { class: 'ch-r' }, roman), h('span', { class: 'ch-r' }, `${X.romanizeWord(w) === roman ? '' : 'learned'}`)) : null,
      items: [
        isDeva ? { icon: 'roman', label: 'Edit in Roman', run: () => { replaceRange(s, t, roman); refresh(); } } : null,
        isDeva && roman !== w ? { icon: pinned ? 'x' : 'pin', label: pinned ? 'Forget this choice' : 'Always use this', run: () => { if (pinned) prefs.remove(S.lang, roman); else prefs.put(S.lang, roman, w); toast(pinned ? 'Forgotten' : 'Saved'); } } : null,
        { sep: true }, ...clipboardRows(true), { sep: true },
        { icon: 'sentence', label: 'Select sentence', run: () => selectRange(X.sentenceAt(v, s)) },
        joinable ? { icon: 'link', label: 'Join to previous', run: () => replace(s - 1, t, w) } : null,
        sub('More', 'more', [
          { icon: 'select', label: 'Select line', run: () => selectRange(X.lineAt(v, s)) },
          { icon: 'sentence', label: 'End with ।', run: () => replaceRange(s, t, w + '।') },
          { icon: 'find', label: 'Find all', run: () => { fq.value = w; openFind(); } },
          isDeva ? { icon: 'roman', label: 'Copy as Roman', run: async () => toast((await copyText(roman)) ? 'Copied' : 'Copy failed') } : null,
          /[0-9]/.test(w) || /[०-९]/.test(w) ? { icon: 'hash', label: /[0-9]/.test(w) ? 'Nepali digits' : 'Latin digits', run: () => replaceRange(s, t, /[0-9]/.test(w) ? X.toNepaliDigits(w) : X.toLatinDigits(w)) } : null,
          { icon: 'x', label: 'Delete sentence', danger: true, run: () => { const q = X.sentenceAt(v, s); replace(q.start, q.end, ''); } },
        ].filter(Boolean)),
        { icon: 'trash', label: 'Delete word', danger: true, run: () => replace(s > 0 && v[s - 1] === ' ' ? s - 1 : s, t, '') },
      ].filter(Boolean) });
    const revision = documentRevision, T = core.T, lang = S.lang;
    const current = () => revision === documentRevision && ta.value.slice(s, t) === w && T === core.T && lang === S.lang;
    const r = await altsFor(roman, before);
    if (!current() || !r?.list) { h1.setChips([]); return; }
    const list = [w, ...r.list.filter(x => x !== w)].slice(0, 7);
    const show = (choices, more) => {
      const chips = choices.map((x, i) => ({ label: x, on: i === 0, run: () => {
        if (!current()) return;
        learn(roman, x, r.plain[0]);
        if (DEVA.test(x)) origMap.set(x, roman);
        replaceRange(s, t, x); refresh();
      } }));
      if (isDeva && roman !== w) chips.push({ label: roman, rom: true, run: () => { if (current()) replaceRange(s, t, roman); } });
      if (more) chips.push({ label: 'More spellings', rom: true, inline: true, run: expand });
      h1.setChips(chips);
    };
    async function expand() {
      if (!current()) return;
      try {
        const extra = await T.candidates(roman, { lang, n: 12, expand: true, _ch: 'word-menu' });
        if (!current()) return;
        const all = [...new Set([...list, ...extra])];
        show(all, false);
        if (all.length === list.length) toast('No more spellings');
      } catch { if (current()) toast('Could not load more spellings'); }
    }
    show(list, lang === 'ne' && /^[a-z']+$/i.test(roman));
    return;
  }
  openContext({ ...pos, onClose, items: [
    ...clipboardRows(false).slice(2), { icon: 'select', label: 'Select all', kbd: [MOD, 'A'], run: () => { ta.focus(); ta.select(); } },
    { sep: true }, { icon: 'undo', label: 'Undo', kbd: [MOD, 'Z'], run: undo }, { icon: 'redo', label: 'Redo', kbd: [MOD, 'Shift Z'], run: redo },
    { sep: true }, ...toolsItems(),
  ] });
}
ta.addEventListener('contextmenu', openWriteMenu);

/* ---------- dialogs ---------- */
function openDocs() {
  const list = h('div', { class: 'doc-list' });
  const draw = () => {
    library.setText(ta.value); list.replaceChildren(); const act = library.active();
    library.list().forEach((d) => {
      const first = (d.text.trim().split('\n')[0] || '').slice(0, 64), wc = (d.text.match(X.WORD_RE) || []).length;
      list.append(h('div', { class: 'doc-row' + (d.id === act.id ? ' on' : '') },
        h('button', { class: 'doc-main', type: 'button', onclick: () => { if (d.id !== act.id) { saveDocument(); loadDoc(library.open(d.id)); } closeDialog(); } },
          h('span', { class: 'dt' }, first || 'Untitled'), h('span', { class: 'dm' }, `${wc} ${wc === 1 ? 'word' : 'words'}  ${X.ago(d.t)}`)),
        h('button', { class: 'icon-btn', type: 'button', 'aria-label': 'Delete', onclick: () => { const was = d.id === library.active().id; const next = library.remove(d.id); if (was) loadDoc(next); draw(); } }, icon('trash'))));
    });
  };
  draw();
  openDialog({ title: 'Documents', focus: '.btn', body: h('div', { class: 'sheet-b' }, h('button', { class: 'btn filled wide', type: 'button', onclick: () => { newDoc(); closeDialog(); } }, icon('plus'), 'New document'), list) });
}
function openStats() {
  const text = selText() || ta.value, s = X.stats(text);
  const tile = (v, l, c) => h('div', { class: 'kpi ' + (c || '') }, h('b', {}, v), h('span', {}, l));
  const mins = s.minutes < 1 ? '<1' : String(Math.round(s.minutes));
  openDialog({ title: 'Statistics', body: h('div', { class: 'sheet-b stack' },
    h('div', { class: 'tiles' }, tile(s.words, 'Words', 'a'), tile(s.chars, 'Characters', 'b'), tile(s.sentences, 'Sentences'), tile(s.paragraphs, 'Paragraphs'), tile(s.unique, 'Unique'), tile(mins + ' min', 'Reading')),
    s.top.length ? h('div', { class: 'cx-row top-words' }, s.top.map(([w, n]) => h('button', { type: 'button', class: 'cx', onclick: () => { closeDialog(); setTimeout(() => { fq.value = w; openFind(); }, 340); } }, w, h('i', {}, n)))) : null) });
}

/* ---------- toolbar ---------- */
$('ime-copy').onclick = copyDoc; $('ime-dl').onclick = downloadDoc;
$('ime-undo').onclick = undo; $('ime-redo').onclick = redo;
$('ime-docs').onclick = openDocs; $('ime-count').onclick = openStats;
$('ime-tools').onclick = (e) => { const r = e.currentTarget.getBoundingClientRect(); openContext({ x: r.right - 244, y: r.bottom + 4, anchor: e.currentTarget, items: toolsItems() }); };
for (const b of document.querySelectorAll('.tools .icon-btn')) b.addEventListener('mousedown', (e) => e.preventDefault());

const C = (id, label, ic, run, kbd) => registerCommand({ id, label, icon: ic, run, kbd });
C('copy', 'Copy text', 'copy', copyDoc); C('download', 'Download text', 'download', downloadDoc); C('clear', 'Clear editor', 'trash', clearDoc);
C('larger', 'Larger text', 'plus', () => bump(2)); C('smaller', 'Smaller text', 'minus', () => bump(-2));
C('typing', 'Toggle Nepali / English typing', 'keyboard', () => typing.set(S.typing === 'ne' ? 'en' : 'ne', true), [MOD, 'Space']);
C('find', 'Find and replace', 'find', () => { document.dispatchEvent(new CustomEvent('tlm:view', { detail: 'write' })); openFind(); }, [MOD, 'F']);
C('docs', 'Documents', 'file', openDocs); C('newdoc', 'New document', 'plus', newDoc); C('stats', 'Statistics', 'chart', openStats);
C('undo', 'Undo', 'undo', undo); C('redo', 'Redo', 'redo', redo);
C('tx-ne', 'Convert Roman to Nepali', 'wand', () => applyTx('Converted', toNepali));
C('tx-ro', 'Convert Nepali to Roman', 'roman', () => applyTx('Romanized', async (s) => X.romanize(s)));
C('tx-p2u', 'Preeti to Unicode', 'swap', () => applyTx('Converted to Unicode', async (s) => preetiToUnicode(s)));
C('tx-u2p', 'Unicode to Preeti', 'swap', () => applyTx('Converted to Preeti', async (s) => unicodeToPreeti(s)));
C('tx-fix', 'Fix spelling and spacing', 'spark', () => applyTx('Fixed', textTool('fix')));
C('tx-formal', 'Make formal (तपाईं)', 'sentence', () => applyTx('Made formal', textTool('formal')));
C('tx-summary', 'Summarize', 'lines', () => applyTx('Summarized', textTool('summary')));
C('tx-punct', 'Fix punctuation', 'sentence', () => applyTx('Punctuation fixed', async (s) => X.fixPunct(s)));
C('tx-join', 'Join vibhakti', 'link', () => applyTx('Joined', async (s) => X.joinVibhakti(s, JOIN)));
C('tx-dev', 'Nepali digits', 'hash', () => applyTx('Digits changed', async (s) => X.toNepaliDigits(s)));
C('tx-lat', 'Latin digits', 'hash', () => applyTx('Digits changed', async (s) => X.toLatinDigits(s)));
C('tx-sort', 'Sort lines', 'lines', () => applyTx('Sorted', async (s) => X.sortLines(s)));
C('tx-dedupe', 'Remove duplicate lines', 'lines', () => applyTx('Deduplicated', async (s) => X.dedupeLines(s)));
C('tx-blank', 'Remove blank lines', 'lines', () => applyTx('Cleaned', async (s) => X.removeBlank(s)));
C('copy-roman', 'Copy as Roman', 'roman', () => exportRoman('copy'));

/* ---------- boot ---------- */
ta.value = library.active().text;
applyFs(); counts();
whenReady(refresh);
document.addEventListener('tlm:model', () => refresh());
onChange((p) => { if ('lang' in p || 'typing' in p || 'view' in p) cancelCommits(); if ('lang' in p || 'ctx' in p || 'typing' in p || 'learn' in p) refresh(); if ('fs' in p) applyFs(); });
export const focusEditor = () => ta.focus({ preventScroll: true });
export const refit = fit;
