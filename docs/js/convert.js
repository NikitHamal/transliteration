// Convert view: whole-sentence conversion with Byakaran, per-word alternatives menu, learned choices.
import { core, whenReady, registerCommand, $ } from './core.js';
import { S, set, prefs, doc, onChange } from './store.js';
import { h, seg, openMenu, openContext, toast, copyText, download } from './ui.js';
import { romanize, WORD_RE } from './tools.js';
import { preetiToUnicode, unicodeToPreeti } from './preeti.js';

const sin = $('sin'), sout = $('sout');
let segs = [], timer = 0, rseq = 0, active = false, saveT = 0;
document.addEventListener('tlm:loading', () => { rseq++; clearTimeout(timer); });
const outText = () => segs.map((s) => s.out).join('');
const dlName = () => {
  if (S.dir === 'preeti2uni') return 'nepali-unicode.txt';
  if (S.dir === 'uni2preeti') return 'nepali-preeti.txt';
  if (S.dir === 'rev') return 'nepali-roman.txt';
  return 'nepali-converted.txt';
};

const dir = seg($('dir-seg'), [
  { value: 'fwd', label: 'A → अ' },
  { value: 'rev', label: 'अ → A' },
  { value: 'preeti2uni', label: 'Preeti → अ' },
  { value: 'uni2preeti', label: 'अ → Preeti' },
], S.dir || 'fwd', (v) => {
  set({ dir: v }); clipboardSeq++; sin.value = ''; doc.set('convert', ''); skin(); run(); sin.focus();
});
function skin() {
  const d = S.dir || 'fwd';
  const devaIn = d === 'rev' || d === 'uni2preeti';
  const preetiIn = d === 'preeti2uni';
  const romOut = d === 'rev' || d === 'uni2preeti';
  const preetiOut = d === 'uni2preeti';
  $('mode-seg').hidden = d !== 'fwd';
  sin.classList.toggle('rom-in', devaIn);
  sin.classList.toggle('dev-in', !devaIn);
  sin.classList.toggle('preeti-in', preetiIn);
  sout.classList.toggle('rom', romOut);
  sout.classList.toggle('preeti', preetiOut);
  if (d === 'rev') {
    sin.placeholder = 'नेपालमा शिक्षाको विकास';
    sout.dataset.ph = 'nepalma shiksha ko bikash';
    sin.setAttribute('aria-label', 'Devanagari text');
  } else if (d === 'preeti2uni') {
    sin.placeholder = 'g]kfndf lzIffsf] ljsf;';
    sout.dataset.ph = 'नेपालमा शिक्षाको विकास';
    sin.setAttribute('aria-label', 'Preeti text');
  } else if (d === 'uni2preeti') {
    sin.placeholder = 'नेपालमा शिक्षाको विकास';
    sout.dataset.ph = 'g]kfndf lzIffsf] ljsf;';
    sin.setAttribute('aria-label', 'Devanagari text');
  } else {
    sin.placeholder = 'yo prashna ko uttar k xa? nepalma shiksha ko bikash';
    sout.dataset.ph = 'नमस्ते';
    sin.setAttribute('aria-label', 'Roman text');
  }
}
const mode = seg($('mode-seg'), [{ value: 'byakaran', label: 'Byakaran', icon: 'spark' }, { value: 'fast', label: 'Fast', icon: 'zap' }], S.mode, (v) => { set({ mode: v }); run(); });

function applyPrefs() {
  for (const s of segs) {
    if (!s.word || s.src.includes(' ')) continue;
    const p = prefs.get(S.lang, s.src);
    if (p) {
      s.out = p;
      if (!s.alts?.includes(p)) s.alts = [...(s.alts || []), p];
    }
  }
}

function paint() {
  const kids = sout.children;
  segs.forEach((s, i) => {
    let n = kids[i], fresh = false;
    if (!n) { n = h('span'); sout.append(n); fresh = true; }
    const cls = s.word ? 'w' + (s.low ? ' low' : '') : '';
    if (n.textContent !== s.out) { n.textContent = s.out; if (!fresh && s.word) { n.classList.remove('flash'); void n.offsetWidth; n.classList.add('flash'); } }
    n.className = cls + (n.classList.contains('flash') ? ' flash' : '');
    n.onclick = s.word ? () => pick(i, n) : null;
    n.oncontextmenu = s.word ? (e) => { e.preventDefault(); e.stopPropagation(); wordMenu(i, n, e); } : null;
    if (s.word) n.setAttribute('role', 'button'); else n.removeAttribute('role');
  });
  while (kids.length > segs.length) kids[kids.length - 1].remove();
}

function setWord(i, node, v) {
  const s = segs[i]; s.out = v; node.textContent = v; node.classList.remove('low');
  if (S.learn && !s.src.includes(' ') && v !== s.src) { if (v !== s.alts?.[0]) prefs.put(S.lang, s.src, v); else prefs.remove(S.lang, s.src); }
}
function wordMenu(i, node, e) {
  const s = segs[i], list = [...new Set([s.out, ...(s.alts || [])])].slice(0, 8);
  const pinned = prefs.get(S.lang, s.src) === s.out;
  openContext({ x: e.clientX, y: e.clientY,
    header: h('div', { class: 'ctx-head' }, h('span', { class: 'ch-r' }, s.src)),
    chips: list.map((a) => ({ label: a, on: a === s.out, run: () => setWord(i, node, a) })).concat(s.src !== s.out ? [{ label: s.src, rom: true, run: () => setWord(i, node, s.src) }] : []),
    items: [
      { icon: 'copy', label: 'Copy word', run: async () => toast((await copyText(s.out)) ? 'Copied' : 'Copy failed') },
      { icon: 'copy', label: 'Copy all', run: copyOut },
      pinned ? { icon: 'x', label: 'Forget this choice', run: () => { prefs.remove(S.lang, s.src); toast('Forgotten'); } } : { icon: 'pin', label: 'Always use this', run: () => { prefs.put(S.lang, s.src, s.out); toast('Saved'); } },
      { sep: true },
      { icon: 'send', label: 'Add to editor', run: () => document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })) },
    ] });
}
function outMenu(e) {
  e.preventDefault(); const has = segs.length > 0;
  openContext({ x: e.clientX, y: e.clientY, items: [
    { icon: 'copy', label: 'Copy all', run: copyOut, disabled: !has },
    { icon: 'send', label: 'Add to editor', run: () => document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })), disabled: !has },
    { icon: 'download', label: 'Download', run: () => { if (has) { download(dlName(), outText()); toast('Downloaded'); } }, disabled: !has },
  ] });
}
// Clipboard permission prompts can outlive the selection or even the draft.
let clipboardSeq = 0;
function clipboardTarget() {
  const id = ++clipboardSeq, { value, selectionStart: a, selectionEnd: b } = sin;
  const current = () => id === clipboardSeq && value === sin.value && a === sin.selectionStart && b === sin.selectionEnd;
  const put = (text, all = false) => {
    if (!current()) return;
    if (all) sin.value = text;
    else { sin.focus(); sin.setRangeText(text, a, b, 'end'); }
    sin.dispatchEvent(new Event('input'));
  };
  const paste = async (all = false) => {
    try { const text = await navigator.clipboard.readText(); if (text) put(text, all); }
    catch { if (current()) { toast('Clipboard unavailable'); sin.focus(); } }
  };
  return { selected: value.slice(a, b), put, paste };
}
function inMenu(e) {
  e.preventDefault(); const { selected, put, paste } = clipboardTarget();
  openContext({ x: e.clientX, y: e.clientY, items: [
    { icon: 'cut', label: 'Cut', run: async () => { if (await copyText(selected)) put(''); else toast('Copy failed'); }, disabled: !selected },
    { icon: 'copy', label: 'Copy', run: () => copyText(selected), disabled: !selected },
    { icon: 'paste', label: 'Paste', run: paste },
    { icon: 'select', label: 'Select all', run: () => { sin.focus(); sin.select(); } },
    { sep: true }, { icon: 'x', label: 'Clear', danger: true, run: () => $('s-clear').click(), disabled: !sin.value },
  ] });
}
sout.addEventListener('contextmenu', outMenu); sin.addEventListener('contextmenu', inMenu);

function pick(i, node) {
  const s = segs[i], items = [...new Set([...(s.alts || [s.out]), s.out])].map((a) => ({ value: a, label: a, dev: true }));
  if (!items.some((x) => x.value === s.src)) items.push({ sep: true }, { value: s.src, label: s.src });
  openMenu(node, items, {
    selected: s.out,
    onPick: (v) => setWord(i, node, v),
  });
}

export async function run() {
  if (!active) return;
  const d = S.dir || 'fwd';
  const local = d === 'rev' || d === 'preeti2uni' || d === 'uni2preeti';
  if (!local && !core.T) return;
  const text = sin.value, my = ++rseq, t0 = performance.now();
  if (!text.trim()) { segs = []; sout.replaceChildren(); $('s-stat').textContent = ''; return; }
  const busyT = setTimeout(() => { if (my === rseq) $('s-stat').textContent = 'Converting…'; }, 120);
  let r;
  if (d === 'rev') r = [{ src: text, out: romanize(text), word: false }];
  else if (d === 'preeti2uni') r = [{ src: text, out: preetiToUnicode(text), word: false }];
  else if (d === 'uni2preeti') r = [{ src: text, out: unicodeToPreeti(text), word: false }];
  else { try { r = await core.T.analyze(text, { lang: S.lang, mode: S.mode, _ch: 'convert' }); } catch (e) { clearTimeout(busyT); console.error(e); return; } }
  clearTimeout(busyT);
  if (my !== rseq || !r || !r.length) return;
  segs = r; if (!local) applyPrefs(); paint();
  const dt = performance.now() - t0;
  const nw = d === 'preeti2uni' ? (r[0].out.match(WORD_RE) || []).length : local ? (text.match(WORD_RE) || []).length : segs.filter((s) => s.word).length;
  $('s-stat').textContent = `${nw} words  ${dt.toFixed(1)} ms`;
}
export function activate(on) { active = on; if (on) run(); else { clipboardSeq++; rseq++; } }

sin.addEventListener('input', () => { clipboardSeq++; rseq++; clearTimeout(timer); timer = setTimeout(run, 45); clearTimeout(saveT); saveT = setTimeout(() => doc.set('convert', sin.value), 300); });
$('s-clear').onclick = () => { clipboardSeq++; sin.value = ''; doc.set('convert', ''); run(); sin.focus(); };
$('s-paste').onclick = () => clipboardTarget().paste(true);
export const copyOut = async () => { if (!segs.length) return; toast((await copyText(outText())) ? 'Copied' : 'Copy failed'); };
$('s-copy').onclick = copyOut;
$('s-dl').onclick = () => { if (segs.length) { download(dlName(), outText()); toast('Downloaded'); } };
$('s-send').onclick = () => { if (!segs.length) return; document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })); };

registerCommand({ id: 'copy-out', label: 'Copy converted text', icon: 'copy', run: copyOut });
registerCommand({ id: 'mode-b', label: 'Mode: Byakaran', icon: 'spark', run: () => { mode.set('byakaran', true); } });
registerCommand({ id: 'mode-f', label: 'Mode: Fast', icon: 'zap', run: () => { mode.set('fast', true); } });

sin.value = doc.get('convert', ''); skin();
whenReady(run);
document.addEventListener('tlm:model', () => { if (active) run(); });
onChange((p) => { if ('lang' in p) run(); });
