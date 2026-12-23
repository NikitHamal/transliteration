// Convert view: whole-sentence conversion with Byakaran, per-word alternatives menu, learned choices.
import { core, whenReady, onStatus, registerCommand, $ } from './core.js';
import { S, set, prefs, doc, onChange } from './store.js';
import { h, icon, seg, openMenu, openContext, toast, copyText, download, mountRecoveryBanner } from './ui.js';
import { romanize, WORD_RE } from './tools.js';
import { preetiToUnicode, unicodeToPreeti } from './preeti.js';

const sin = $('sin'), sout = $('sout');
let segs = [], timer = 0, rseq = 0, active = false, saveT = 0, flashRaf = 0;
const outText = () => segs.map((s) => s.out).join('');
const dlName = () => {
  if (S.dir === 'preeti2uni') return 'nepali-unicode.txt';
  if (S.dir === 'uni2preeti' || S.dir === 'rom2preeti') return 'nepali-preeti.txt';
  if (S.dir === 'rev') return 'nepali-roman.txt';
  return 'nepali-converted.txt';
};

const dir = seg($('dir-seg'), [
  { value: 'fwd', label: 'A → अ' },
  { value: 'rev', label: 'अ → A' },
  { value: 'preeti2uni', label: 'Preeti → अ' },
  { value: 'uni2preeti', label: 'अ → Preeti' },
  { value: 'rom2preeti', label: 'Roman → Preeti' },
], S.dir || 'fwd', (v) => {
  set({ dir: v }); sin.value = ''; doc.set('convert', ''); skin(); run(); sin.focus();
});
function skin() {
  const d = S.dir || 'fwd';
  const devaIn = d === 'rev' || d === 'uni2preeti';
  const preetiIn = d === 'preeti2uni';
  const romOut = d === 'rev' || d === 'uni2preeti' || d === 'rom2preeti';
  const preetiOut = d === 'uni2preeti' || d === 'rom2preeti';
  $('mode-seg').hidden = d !== 'fwd' && d !== 'rom2preeti';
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
  } else if (d === 'rom2preeti') {
    sin.placeholder = 'yo prashna ko uttar k xa? nepalma shiksha ko bikash';
    sout.dataset.ph = 'g]kfndf lzIffsf] ljsf;';
    sin.setAttribute('aria-label', 'Roman text');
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
    if (p && s.alts?.includes(p)) s.out = p;
  }
}

function paint() {
  if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; }
  const kids = sout.children, toFlash = [];
  segs.forEach((s, i) => {
    let n = kids[i], fresh = false;
    if (!n) { n = h('span'); sout.append(n); fresh = true; }
    const cls = s.word ? 'w' + (s.low ? ' low' : '') : '';
    let changed = false;
    if (n.textContent !== s.out) {
      n.textContent = s.out;
      if (!fresh && s.word) { changed = true; n.classList.remove('flash'); toFlash.push(n); }
    }
    n.className = cls + (!changed && n.classList.contains('flash') ? ' flash' : '');
    n.onclick = s.word ? () => pick(i, n) : null;
    n.oncontextmenu = s.word ? (e) => { e.preventDefault(); e.stopPropagation(); wordMenu(i, n, e); } : null;
    n.onkeydown = s.word ? (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        pick(i, n);
      } else if ((e.shiftKey && e.key === 'F10') || e.key === 'ContextMenu') {
        e.preventDefault();
        e.stopPropagation();
        const r = n.getBoundingClientRect();
        wordMenu(i, n, { clientX: r.left, clientY: r.bottom });
      }
    } : null;
    if (s.word) {
      n.setAttribute('role', 'button');
      n.setAttribute('tabindex', '0');
      n.setAttribute('aria-haspopup', 'listbox');
      n.setAttribute('aria-expanded', 'false');
    } else {
      n.removeAttribute('role');
      n.removeAttribute('tabindex');
      n.removeAttribute('aria-haspopup');
      n.removeAttribute('aria-expanded');
    }
  });
  while (kids.length > segs.length) kids[kids.length - 1].remove();
  if (toFlash.length) {
    flashRaf = requestAnimationFrame(() => {
      flashRaf = 0;
      for (const n of toFlash) { if (n.isConnected) n.classList.add('flash'); }
    });
  }
}

function setWord(i, node, v) {
  const s = segs[i]; s.out = v; node.textContent = v; node.classList.remove('low');
  if (S.learn && !s.src.includes(' ') && v !== s.src) { if (v !== s.alts?.[0]) prefs.put(S.lang, s.src, v); else prefs.remove(S.lang, s.src); }
}
function wordMenu(i, node, e) {
  const s = segs[i], list = [...new Set([s.out, ...(s.alts || [])])].slice(0, 8);
  const pinned = prefs.get(S.lang, s.src) === s.out;
  const r = node.getBoundingClientRect();
  const x = e && (e.clientX || e.clientY) ? e.clientX : r.left;
  const y = e && (e.clientX || e.clientY) ? e.clientY : r.bottom;
  openContext({ x, y, anchor: node,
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
function inMenu(e) {
  e.preventDefault(); const a = sin.selectionStart, b = sin.selectionEnd, has = a !== b;
  const put = (t) => { sin.focus(); sin.setRangeText(t, sin.selectionStart, sin.selectionEnd, 'end'); sin.dispatchEvent(new Event('input')); };
  openContext({ x: e.clientX, y: e.clientY, items: [
    { icon: 'cut', label: 'Cut', run: async () => { await copyText(sin.value.slice(a, b)); put(''); }, disabled: !has },
    { icon: 'copy', label: 'Copy', run: () => copyText(sin.value.slice(a, b)), disabled: !has },
    { icon: 'paste', label: 'Paste', run: async () => { try { put(await navigator.clipboard.readText()); } catch { toast('Clipboard unavailable'); } } },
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

function paintNotice(msg) {
  if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; }
  segs = [];
  sout.classList.add('is-notice');
  sout.replaceChildren(h('div', { class: 'out-notice', role: 'status' }, icon('alert', 'ic'), h('span', {}, msg)));
  $('s-stat').textContent = '';
}

export async function run() {
  if (!active) return;
  const d = S.dir || 'fwd';
  const local = d === 'rev' || d === 'preeti2uni' || d === 'uni2preeti';
  const text = sin.value, my = ++rseq, t0 = performance.now();
  if (!local && !core.T) {
    if (core.status === 'error') {
      paintNotice('Devanagari conversion is unavailable until the model loads. Switch to अ → A or Preeti conversion, or retry above.');
    } else if (text.trim()) {
      paintNotice('Loading model…');
    } else {
      if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; }
      segs = [];
      sout.classList.remove('is-notice');
      sout.replaceChildren();
      $('s-stat').textContent = '';
    }
    return;
  }
  if (sout.classList.contains('is-notice')) {
    sout.classList.remove('is-notice');
    sout.replaceChildren();
  }
  if (!text.trim()) { if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; } segs = []; sout.replaceChildren(); $('s-stat').textContent = ''; return; }
  const busyT = setTimeout(() => { if (my === rseq) $('s-stat').textContent = 'Converting…'; }, 120);
  let r, analyzedWords = 0;
  if (d === 'rev') r = [{ src: text, out: romanize(text), word: false }];
  else if (d === 'preeti2uni') r = [{ src: text, out: preetiToUnicode(text), word: false }];
  else if (d === 'uni2preeti') r = [{ src: text, out: unicodeToPreeti(text), word: false }];
  else { try { r = await core.T.analyze(text, { lang: S.lang, mode: S.mode, _ch: 'convert' }); } catch (e) { clearTimeout(busyT); console.error(e); return; } }
  clearTimeout(busyT);
  if (my !== rseq || !r || !r.length) return;
  segs = r;
  if (!local) applyPrefs();
  if (d === 'rom2preeti') {
    analyzedWords = segs.filter((s) => s.word).length;
    segs = [{ src: text, out: unicodeToPreeti(outText()), word: false }];
  }
  paint();
  const dt = performance.now() - t0;
  const nw = d === 'preeti2uni'
    ? (r[0].out.match(WORD_RE) || []).length
    : d === 'rom2preeti'
      ? analyzedWords
      : local
        ? (text.match(WORD_RE) || []).length
        : segs.filter((s) => s.word).length;
  $('s-stat').textContent = `${nw} words  ${dt.toFixed(1)} ms`;
}
export function activate(on) { active = on; if (on) run(); }

sin.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(run, 45); clearTimeout(saveT); saveT = setTimeout(() => doc.set('convert', sin.value), 300); });
$('s-clear').onclick = () => { sin.value = ''; doc.set('convert', ''); run(); sin.focus(); };
$('s-paste').onclick = async () => {
  try { const t = await navigator.clipboard.readText(); if (t) { sin.value = t; sin.dispatchEvent(new Event('input')); } } catch { toast('Clipboard unavailable'); sin.focus(); }
};
export const copyOut = async () => { if (!segs.length) return; toast((await copyText(outText())) ? 'Copied' : 'Copy failed'); };
$('s-copy').onclick = copyOut;
$('s-dl').onclick = () => { if (segs.length) { download(dlName(), outText()); toast('Downloaded'); } };
$('s-send').onclick = () => { if (!segs.length) return; document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })); };

registerCommand({ id: 'copy-out', label: 'Copy converted text', icon: 'copy', run: copyOut });
registerCommand({ id: 'mode-b', label: 'Mode: Byakaran', icon: 'spark', run: () => { mode.set('byakaran', true); } });
registerCommand({ id: 'mode-f', label: 'Mode: Fast', icon: 'zap', run: () => { mode.set('fast', true); } });

sin.value = doc.get('convert', ''); skin();
mountRecoveryBanner($('convert-recovery'), { contextHint: 'Reverse (अ → A) and Preeti conversion still work.' });
onStatus(() => { if (active) run(); });
whenReady(run);
document.addEventListener('tlm:model', () => { if (active) run(); });
onChange((p) => { if ('lang' in p) run(); });
