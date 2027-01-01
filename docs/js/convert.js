// Convert view: whole-sentence conversion with Byakaran, per-word alternatives menu, learned choices, .docx conversion, swap, HTML export, and Preeti preview.
import { core, whenReady, onStatus, registerCommand, $ } from './core.js';
import { S, set, prefs, doc, onChange } from './store.js';
import { h, icon, seg, select, openMenu, closeMenu, openContext, toast, copyText, download, mountRecoveryBanner } from './ui.js';
import { romanize, WORD_RE } from './tools.js';
import { preetiToUnicode, unicodeToPreeti, legacyToUnicode, getLegacyFonts, getLegacyFont } from './preeti.js';
import {
  convertDocx,
  buildDocxFromText,
  formatFontSummary,
  DOCX_MIME,
  MAX_DOCX_BYTES,
  stripHtmlTags,
  convertPreservingHtml,
  buildHtmlDocument,
} from './docx.js';

const sin = $('sin'), sout = $('sout');
const dropZone = $('s-drop-zone'), fileIn = $('s-file');
const fileBar = $('s-file-bar'), fileNameEl = $('s-file-name'), fileMetaEl = $('s-file-meta'), fileRestoreBtn = $('s-file-restore');
const sinPreview = $('sin-preview'), previewBtn = $('s-preview'), stripHtmlBtn = $('s-strip-html');
const legacyFontHost = $('legacy-font-host'), legacyTargetBadge = $('legacy-target-badge'), docxNoticeEl = $('s-docx-notice');

let segs = [], timer = 0, rseq = 0, active = false, saveT = 0, flashRaf = 0;
let docxState = null; // { name, buffer, blob, dir, legacyFont, convertedRuns, totalRuns, untouchedRuns, fontSummary, sourceText, outputText, detached }

const outText = () => segs.map((s) => s.out).join('');
const baseName = () => {
  if (docxState?.name) {
    const stem = docxState.name.replace(/\.docx$/i, '');
    const d = docxState.dir || S.dir;
    return d === 'uni2preeti' ? `${stem}-preeti` : `${stem}-unicode`;
  }
  if (S.dir === 'preeti2uni') return 'nepali-unicode';
  if (S.dir === 'uni2preeti' || S.dir === 'rom2preeti') return 'nepali-preeti';
  if (S.dir === 'rev') return 'nepali-roman';
  return 'nepali-converted';
};
const dlName = (ext = 'txt') => `${baseName()}.${ext}`;
const blocksLabel = (n) => `${n} text block${n === 1 ? '' : 's'}`;
const supportedFontsText = () => getLegacyFonts().map((f) => f.label).join(', ');
const activeLegacyFontId = () => (S.legacyFont && S.legacyFont !== 'auto' && getLegacyFont(S.legacyFont) ? S.legacyFont : 'preeti');
const activeLegacyFontLabel = () => {
  if (!S.legacyFont || S.legacyFont === 'auto') return 'Legacy Nepali';
  return getLegacyFont(S.legacyFont)?.label || 'Preeti';
};

function formatDetailedFontTooltip(summary, dirValue) {
  if (!summary || dirValue !== 'preeti2uni') return '';
  const parts = [];
  const convEntries = Object.entries(summary.converted || {});
  if (convEntries.length) {
    parts.push(`Converted: ${convEntries.map(([k, v]) => `${k} (${v})`).join(', ')}`);
  }
  const skipEntries = Object.entries(summary.skippedCounts || {});
  if (skipEntries.length) {
    parts.push(`Skipped: ${skipEntries.map(([k, v]) => `${k} (${v})`).join(', ')}`);
  }
  return parts.join(' · ');
}

function renderDocxNotice() {
  if (!docxNoticeEl) return;
  if (!docxState || docxState.detached || docxState.dir !== 'preeti2uni') {
    docxNoticeEl.hidden = true;
    docxNoticeEl.replaceChildren();
    return;
  }
  const unrecognized = docxState.fontSummary?.unrecognizedSkipped || [];
  if (docxState.convertedRuns > 0 && unrecognized.length > 0) {
    const label = unrecognized.length === 1 ? 'font' : 'fonts';
    docxNoticeEl.replaceChildren(
      icon('alert', 'ic'),
      h('span', {}, `Skipped unrecognized ${label}: ${unrecognized.join(', ')}. Choose a font from the Legacy font menu to convert skipped runs (auto-detected fonts: ${supportedFontsText()}).`),
    );
    docxNoticeEl.hidden = false;
    return;
  }
  docxNoticeEl.hidden = true;
  docxNoticeEl.replaceChildren();
}

function renderFileBar() {
  if (!docxState) {
    fileBar.hidden = true;
    fileBar.classList.remove('is-detached', 'is-warn');
    fileNameEl.textContent = '';
    fileMetaEl.textContent = '';
    fileMetaEl.removeAttribute('title');
    if (fileRestoreBtn) fileRestoreBtn.hidden = true;
    renderDocxNotice();
    return;
  }
  fileBar.hidden = false;
  const summary = docxState.fontSummary;
  const convertedFonts = Object.keys(summary?.converted || {});
  const skippedFonts = summary?.skipped || [];
  const unrecognized = summary?.unrecognizedSkipped || [];
  const isZeroLegacy = docxState.dir === 'preeti2uni' && docxState.convertedRuns === 0;
  const hasUnrecognized = docxState.dir === 'preeti2uni' && unrecognized.length > 0;

  fileBar.classList.toggle('is-detached', !!docxState.detached);
  fileBar.classList.toggle('is-warn', !docxState.detached && (isZeroLegacy || hasUnrecognized));
  fileNameEl.textContent = docxState.name;

  const blocks = `${docxState.convertedRuns}/${docxState.totalRuns} blocks`;
  let meta = blocks;
  if (docxState.dir === 'preeti2uni') {
    if (convertedFonts.length) {
      meta = `${convertedFonts.join(', ')} · ${blocks}`;
    } else if (skippedFonts.length) {
      meta = `${blocks} · Skipped: ${skippedFonts.join(', ')}`;
    }
  } else {
    meta = `Target: Preeti · ${blocks}`;
  }
  fileMetaEl.textContent = docxState.detached
    ? `Original .docx ready · ${meta}`
    : meta;
  const tip = formatDetailedFontTooltip(summary, docxState.dir);
  if (tip) fileMetaEl.title = tip;
  else fileMetaEl.removeAttribute('title');
  if (fileRestoreBtn) fileRestoreBtn.hidden = !docxState.detached;
  renderDocxNotice();
}

function clearDocxState() {
  docxState = null;
  if (fileIn) fileIn.value = '';
  renderFileBar();
}

function zeroBlocksNoticeMessage(summary, legacyFont = 'auto') {
  const detected = summary?.skipped || [];
  if (legacyFont && legacyFont !== 'auto') {
    return '0 text blocks converted. No convertible legacy runs were found (runs that already contain Unicode Devanagari are left unchanged).';
  }
  if (detected.length) {
    const plural = detected.length === 1 ? 'font' : 'fonts';
    return `0 text blocks converted. Detected skipped ${plural}: ${detected.join(', ')}. Choose a font from the Legacy font menu to convert skipped runs (auto-detected fonts: ${supportedFontsText()}).`;
  }
  return `0 text blocks converted. No supported legacy Nepali font runs were detected in Auto mode. Choose a font from the Legacy font menu to convert runs (auto-detected fonts: ${supportedFontsText()}).`;
}

function restoreDocxState() {
  if (!docxState) return;
  docxState.detached = false;
  let uiChanged = false;
  if ((S.dir || 'fwd') !== docxState.dir) {
    set({ dir: docxState.dir });
    dir.set(docxState.dir, false);
    uiChanged = true;
  }
  const targetLegacyFont = docxState.legacyFont || 'auto';
  if ((S.legacyFont || 'auto') !== targetLegacyFont) {
    set({ legacyFont: targetLegacyFont });
    if (legacyFontSel) legacyFontSel.set(targetLegacyFont);
    uiChanged = true;
  }
  if (uiChanged) skin();
  sin.value = docxState.sourceText;
  doc.set('convert', docxState.sourceText);
  updateInputPreview();
  renderFileBar();
  if (docxState.dir === 'preeti2uni' && docxState.convertedRuns === 0) {
    paintNotice(zeroBlocksNoticeMessage(docxState.fontSummary, docxState.legacyFont));
    const skipped = docxState.fontSummary?.skipped || [];
    $('s-stat').textContent = skipped.length
      ? `0 text blocks converted · Skipped: ${skipped.join(', ')}`
      : '0 text blocks converted';
  } else {
    clearNotice();
    segs = docxState.outputText ? [{ src: docxState.sourceText, out: docxState.outputText, word: false }] : [];
    paint();
    const nw = (docxState.outputText.match(WORD_RE) || []).length;
    const fontTag = docxState.dir === 'preeti2uni' ? formatFontSummary(docxState.fontSummary) : 'Preeti';
    $('s-stat').textContent = fontTag
      ? `${blocksLabel(docxState.convertedRuns)} converted (${fontTag}) · ${nw} words`
      : `${blocksLabel(docxState.convertedRuns)} converted · ${nw} words`;
  }
  toast(`Restored ${docxState.name}`);
}

const dir = seg($('dir-seg'), [
  { value: 'fwd', label: 'A → अ' },
  { value: 'rev', label: 'अ → A' },
  { value: 'preeti2uni', label: 'Legacy → अ' },
  { value: 'uni2preeti', label: 'अ → Preeti' },
  { value: 'rom2preeti', label: 'Roman → Preeti' },
], S.dir || 'fwd', (v) => {
  set({ dir: v });
  if (docxState && !docxState.detached && (v === 'preeti2uni' || v === 'uni2preeti')) {
    skin();
    processDocxBuffer(docxState.buffer, docxState.name, v, { legacyFont: S.legacyFont || 'auto' });
    return;
  }
  if (docxState && !docxState.detached) {
    docxState.detached = true;
    renderFileBar();
  }
  skin();
  run();
  sin.focus();
});

const initialLegacyFont = S.legacyFont === 'auto' || getLegacyFont(S.legacyFont) ? S.legacyFont : 'auto';
if (S.legacyFont !== initialLegacyFont) set({ legacyFont: initialLegacyFont });

const legacyFontSel = legacyFontHost ? select(legacyFontHost, {
  ic: 'case',
  label: 'Legacy font',
  value: initialLegacyFont,
  items: [
    { value: 'auto', label: 'Auto' },
    ...getLegacyFonts().map((f) => ({ value: f.id, label: f.label })),
  ],
  onChange: (v) => {
    set({ legacyFont: v });
    skin();
    if (docxState && !docxState.detached && (S.dir || 'fwd') === 'preeti2uni') {
      processDocxBuffer(docxState.buffer, docxState.name, 'preeti2uni', { legacyFont: v });
      return;
    }
    run();
  },
}) : null;

function updateInputPreview() {
  const showInPreview = (S.dir || 'fwd') === 'preeti2uni' && !!S.preetiPreview;
  sinPreview.hidden = !showInPreview;
  dropZone.classList.toggle('preview-on', showInPreview);
  if (!showInPreview) return;
  const raw = sin.value;
  const src = S.stripHtml ? stripHtmlTags(raw) : raw;
  const rendered = src ? legacyToUnicode(src, activeLegacyFontId()) : '';
  sinPreview.textContent = rendered;
  sinPreview.dataset.ph = 'नेपालमा शिक्षाको विकास';
}

function skin() {
  const d = S.dir || 'fwd';
  const devaIn = d === 'rev' || d === 'uni2preeti';
  const preetiIn = d === 'preeti2uni';
  const romOut = d === 'rev' || d === 'uni2preeti' || d === 'rom2preeti';
  const preetiOut = d === 'uni2preeti' || d === 'rom2preeti';
  const isPreetiMode = preetiIn || preetiOut;
  const previewOn = isPreetiMode && !!S.preetiPreview;

  $('mode-seg').hidden = d !== 'fwd' && d !== 'rom2preeti';
  if (legacyFontHost) legacyFontHost.hidden = !preetiIn;
  if (legacyTargetBadge) legacyTargetBadge.hidden = !preetiOut;
  sin.classList.toggle('rom-in', devaIn);
  sin.classList.toggle('dev-in', !devaIn);
  sin.classList.toggle('preeti-in', preetiIn);
  sout.classList.toggle('rom', romOut);
  sout.classList.toggle('preeti', preetiOut);
  sout.classList.toggle('preview', preetiOut && previewOn);

  previewBtn.hidden = !isPreetiMode;
  previewBtn.setAttribute('aria-pressed', String(!!S.preetiPreview));
  stripHtmlBtn.setAttribute('aria-pressed', String(!!S.stripHtml));

  if (d === 'rev') {
    sin.placeholder = 'नेपालमा शिक्षाको विकास';
    sout.dataset.ph = 'nepalma shiksha ko bikash';
    sin.setAttribute('aria-label', 'Devanagari text');
  } else if (d === 'preeti2uni') {
    sin.placeholder = 'g]kfndf lzIffsf] ljsf;';
    sout.dataset.ph = 'नेपालमा शिक्षाको विकास';
    sin.setAttribute('aria-label', `${activeLegacyFontLabel()} text`);
  } else if (d === 'uni2preeti') {
    sin.placeholder = 'नेपालमा शिक्षाको विकास';
    sout.dataset.ph = previewOn ? 'नेपालमा शिक्षाको विकास' : 'g]kfndf lzIffsf] ljsf;';
    sin.setAttribute('aria-label', 'Devanagari text');
  } else if (d === 'rom2preeti') {
    sin.placeholder = 'yo prashna ko uttar k xa? nepalma shiksha ko bikash';
    sout.dataset.ph = previewOn ? 'नेपालमा शिक्षाको विकास' : 'g]kfndf lzIffsf] ljsf;';
    sin.setAttribute('aria-label', 'Roman text');
  } else {
    sin.placeholder = 'yo prashna ko uttar k xa? nepalma shiksha ko bikash';
    sout.dataset.ph = 'नमस्ते';
    sin.setAttribute('aria-label', 'Roman text');
  }
  updateInputPreview();
}
const mode = seg($('mode-seg'), [{ value: 'byakaran', label: 'Byakaran', icon: 'spark' }, { value: 'fast', label: 'Fast', icon: 'zap' }], S.mode, (v) => { set({ mode: v }); run(); });

function applyPrefs() {
  for (const s of segs) {
    if (!s.word || s.src.includes(' ')) continue;
    const p = prefs.get(S.lang, s.src);
    if (p) {
      s.out = p;
      if (Array.isArray(s.alts)) {
        const i = s.alts.indexOf(p);
        if (i > 0) { s.alts.splice(i, 1); s.alts.unshift(p); }
        else if (i === -1) s.alts.unshift(p);
      } else {
        s.alts = [p];
      }
    }
  }
}

function displayText(s) {
  const d = S.dir || 'fwd';
  if ((d === 'uni2preeti' || d === 'rom2preeti') && S.preetiPreview) {
    return preetiToUnicode(s.out);
  }
  return s.out;
}

function paint() {
  if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; }
  const kids = sout.children, toFlash = [];
  segs.forEach((s, i) => {
    let n = kids[i], fresh = false;
    if (!n) { n = h('span'); sout.append(n); fresh = true; }
    const cls = s.word ? 'w' + (s.low ? ' low' : '') : '';
    const shown = displayText(s);
    let changed = false;
    if (n.textContent !== shown) {
      n.textContent = shown;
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
  const s = segs[i]; s.out = v; node.textContent = displayText(s); node.classList.remove('low');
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

async function downloadFormat(fmt) {
  if (fmt === 'docx') {
    if (docxState?.blob && !docxState.detached) {
      download(dlName('docx'), docxState.blob, DOCX_MIME);
      toast('Downloaded .docx');
      return;
    }
    const text = outText();
    if (!text) {
      if (docxState?.blob) {
        download(dlName('docx'), docxState.blob, DOCX_MIME);
        toast('Downloaded .docx');
      }
      return;
    }
    try {
      const d = S.dir || 'fwd';
      const font = (d === 'uni2preeti' || d === 'rom2preeti') ? 'Preeti' : 'Noto Sans Devanagari';
      const bytes = await buildDocxFromText(text, { font });
      const blob = new Blob([bytes], { type: DOCX_MIME });
      download(dlName('docx'), blob, DOCX_MIME);
      toast('Downloaded .docx');
    } catch (e) {
      console.error(e);
      toast('Could not export .docx');
    }
    return;
  }
  const text = outText();
  if (!text) return;
  if (fmt === 'html') {
    const html = buildHtmlDocument(text, { dir: S.dir || 'fwd', preserveHtml: !S.stripHtml });
    download(dlName('html'), html, 'text/html;charset=utf-8');
    toast('Downloaded .html');
    return;
  }
  download(dlName('txt'), text, 'text/plain;charset=utf-8');
  toast('Downloaded .txt');
}

function outMenu(e) {
  e.preventDefault(); const has = segs.length > 0;
  const hasDocx = has || !!docxState?.blob;
  const items = [
    { icon: 'copy', label: 'Copy all', run: copyOut, disabled: !has },
    { icon: 'send', label: 'Add to editor', run: () => document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })), disabled: !has },
    { sep: true },
    { icon: 'file', label: 'Download .docx', run: () => downloadFormat('docx'), disabled: !hasDocx },
    { icon: 'download', label: 'Download .txt', run: () => downloadFormat('txt'), disabled: !has },
    { icon: 'code', label: 'Download .html', run: () => downloadFormat('html'), disabled: !has },
  ];
  openContext({ x: e.clientX, y: e.clientY, items });
}
function inMenu(e) {
  e.preventDefault(); const a = sin.selectionStart, b = sin.selectionEnd, has = a !== b;
  const put = (t) => { sin.focus(); sin.setRangeText(t, sin.selectionStart, sin.selectionEnd, 'end'); sin.dispatchEvent(new Event('input')); };
  openContext({ x: e.clientX, y: e.clientY, items: [
    { icon: 'cut', label: 'Cut', run: async () => { await copyText(sin.value.slice(a, b)); put(''); }, disabled: !has },
    { icon: 'copy', label: 'Copy', run: () => copyText(sin.value.slice(a, b)), disabled: !has },
    { icon: 'paste', label: 'Paste', run: async () => { try { put(await navigator.clipboard.readText()); } catch { toast('Clipboard unavailable'); } } },
    { icon: 'select', label: 'Select all', run: () => { sin.focus(); sin.select(); } },
    { sep: true },
    { icon: 'file', label: 'Upload file…', run: () => fileIn.click() },
    { icon: 'x', label: 'Clear', danger: true, run: () => $('s-clear').click(), disabled: !sin.value && !docxState },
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

function clearNotice() {
  if (sout.classList.contains('is-notice')) {
    sout.classList.remove('is-notice');
    sout.replaceChildren();
  }
}

async function processDocxBuffer(buffer, name, targetDir, { switchedDir = false, legacyFont = 'auto' } = {}) {
  const my = ++rseq;
  const t0 = performance.now();
  const appliedLegacyFont = legacyFont === 'auto' || getLegacyFont(legacyFont) ? legacyFont : 'auto';
  clearNotice();
  $('s-stat').textContent = 'Converting .docx…';
  try {
    const res = await convertDocx(buffer, targetDir, { legacyFont: appliedLegacyFont });
    if (my !== rseq) return;
    docxState = {
      name,
      buffer,
      blob: res.blob,
      dir: targetDir,
      legacyFont: appliedLegacyFont,
      convertedRuns: res.convertedRuns,
      totalRuns: res.totalRuns,
      untouchedRuns: res.untouchedRuns,
      fontSummary: res.fontSummary,
      sourceText: res.sourceText,
      outputText: res.outputText,
      detached: false,
    };
    renderFileBar();
    sin.value = res.sourceText;
    doc.set('convert', res.sourceText);
    updateInputPreview();
    const dt = performance.now() - t0;
    if (targetDir === 'preeti2uni' && res.convertedRuns === 0) {
      paintNotice(zeroBlocksNoticeMessage(res.fontSummary, appliedLegacyFont));
      const skipped = res.fontSummary?.skipped || [];
      $('s-stat').textContent = skipped.length
        ? `0 text blocks converted · Skipped: ${skipped.join(', ')}  ${dt.toFixed(1)} ms`
        : `0 text blocks converted  ${dt.toFixed(1)} ms`;
      toast(skipped.length ? `No supported fonts converted (detected: ${skipped.join(', ')})` : `0 text blocks converted in ${name}`);
      return;
    }
    segs = res.outputText ? [{ src: res.sourceText, out: res.outputText, word: false }] : [];
    paint();
    const nw = (res.outputText.match(WORD_RE) || []).length;
    const fontTag = targetDir === 'preeti2uni' ? formatFontSummary(res.fontSummary) : 'Preeti';
    $('s-stat').textContent = fontTag
      ? `${blocksLabel(res.convertedRuns)} converted (${fontTag}) · ${nw} words  ${dt.toFixed(1)} ms`
      : `${blocksLabel(res.convertedRuns)} converted · ${nw} words  ${dt.toFixed(1)} ms`;
    const convertedMsg = fontTag
      ? `Converted ${blocksLabel(res.convertedRuns)} (${fontTag}) in ${name}`
      : `Converted ${blocksLabel(res.convertedRuns)} in ${name}`;
    toast(switchedDir ? `Switched to Legacy → अ · ${convertedMsg}` : convertedMsg);
  } catch (err) {
    if (my !== rseq) return;
    clearDocxState();
    paintNotice(err?.message || 'Could not process .docx file.');
  }
}

async function handleFile(file) {
  if (!file) return;
  const name = file.name || 'document';
  const lower = name.toLowerCase();

  if (file.size > MAX_DOCX_BYTES) {
    clearDocxState();
    paintNotice(`File exceeds the 25 MB browser limit (${(file.size / (1024 * 1024)).toFixed(1)} MB).`);
    return;
  }

  if (lower.endsWith('.doc')) {
    clearDocxState();
    paintNotice('Legacy binary .doc files are not supported. Save the file as .docx in Word or LibreOffice and upload again.');
    return;
  }

  if (lower.endsWith('.docx') || file.type === DOCX_MIME) {
    let targetDir = S.dir || 'fwd';
    let switchedDir = false;
    if (targetDir !== 'preeti2uni' && targetDir !== 'uni2preeti') {
      targetDir = 'preeti2uni';
      switchedDir = true;
      set({ dir: targetDir });
      dir.set(targetDir, false);
      skin();
      toast('Switched to Legacy → अ for .docx');
    }
    try {
      const buffer = await file.arrayBuffer();
      await processDocxBuffer(buffer, name, targetDir, { switchedDir, legacyFont: S.legacyFont || 'auto' });
    } catch (err) {
      clearDocxState();
      paintNotice(err?.message || 'Failed to read .docx file.');
    }
    return;
  }

  if (lower.endsWith('.txt') || lower.endsWith('.html') || lower.endsWith('.htm') || file.type.startsWith('text/')) {
    clearDocxState();
    try {
      const text = await file.text();
      sin.value = text;
      doc.set('convert', text);
      updateInputPreview();
      run();
      toast(`Loaded ${name}`);
    } catch {
      paintNotice(`Could not read ${name}.`);
    }
    return;
  }

  paintNotice('Unsupported file type. Upload a .docx, .txt, or .html file.');
}

export function swapDir() {
  const cur = S.dir || 'fwd';
  const pairs = { fwd: 'rev', rev: 'fwd', preeti2uni: 'uni2preeti', uni2preeti: 'preeti2uni', rom2preeti: 'preeti2uni' };
  const next = pairs[cur] || 'rev';
  const out = outText();
  clearDocxState();
  set({ dir: next });
  dir.set(next, false);
  if (out) {
    sin.value = out;
    doc.set('convert', out);
  }
  skin();
  run();
  if (cur === 'rom2preeti') {
    toast('Switched to Legacy → अ');
  }
  sin.focus();
}

export async function run() {
  if (!active) return;
  const d = S.dir || 'fwd';
  const local = d === 'rev' || d === 'preeti2uni' || d === 'uni2preeti';
  const raw = sin.value;
  const text = S.stripHtml ? stripHtmlTags(raw) : raw;
  const my = ++rseq, t0 = performance.now();
  updateInputPreview();

  if (!local && !core.T) {
    if (core.status === 'error') {
      paintNotice('Devanagari conversion is unavailable until the model loads. Switch to अ → A or Preeti conversion, or retry above.');
    } else if (text.trim()) {
      paintNotice(core.restarting ? 'Restarting typing engine… Your text will convert automatically.' : 'Loading model…');
    } else {
      if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; }
      segs = [];
      clearNotice();
      $('s-stat').textContent = '';
    }
    return;
  }
  clearNotice();
  if (!text.trim()) { if (flashRaf) { cancelAnimationFrame(flashRaf); flashRaf = 0; } segs = []; sout.replaceChildren(); $('s-stat').textContent = ''; return; }
  const busyT = setTimeout(() => { if (my === rseq) $('s-stat').textContent = 'Converting…'; }, 120);
  let r, analyzedWords = 0;
  if (d === 'rev') {
    const out = S.stripHtml ? romanize(text) : convertPreservingHtml(text, romanize);
    r = [{ src: text, out, word: false }];
  } else if (d === 'preeti2uni') {
    const fontId = activeLegacyFontId();
    const conv = (s) => legacyToUnicode(s, fontId);
    const out = S.stripHtml ? conv(text) : convertPreservingHtml(text, conv);
    r = [{ src: text, out, word: false }];
  } else if (d === 'uni2preeti') {
    const out = S.stripHtml ? unicodeToPreeti(text) : convertPreservingHtml(text, unicodeToPreeti);
    r = [{ src: text, out, word: false }];
  } else {
    try {
      r = await core.T.analyze(text, { lang: S.lang, mode: S.mode, _ch: 'convert' });
    } catch (e) {
      clearTimeout(busyT);
      console.error(e);
      if (my !== rseq) return;
      $('s-stat').textContent = '';
      if (core.restarting || e?.restarting) {
        paintNotice('Restarting typing engine… Your text will convert automatically.');
      } else if (core.status === 'error') {
        paintNotice('Devanagari conversion is unavailable until the model loads. Switch to अ → A or Preeti conversion, or retry above.');
      } else {
        paintNotice('Conversion failed. Edit text or switch conversion mode to try again.');
      }
      return;
    }
  }
  clearTimeout(busyT);
  if (my !== rseq || !r || !r.length) {
    if (my === rseq) $('s-stat').textContent = '';
    return;
  }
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
export function activate(on) {
  active = on;
  if (on) {
    dir.set(S.dir || 'fwd', false);
    if (legacyFontSel) legacyFontSel.set(S.legacyFont || 'auto');
    skin();
    run();
  }
}

sin.addEventListener('input', () => {
  if (docxState && !docxState.detached) {
    docxState.detached = true;
    renderFileBar();
  }
  updateInputPreview();
  clearTimeout(timer); timer = setTimeout(run, 45);
  clearTimeout(saveT); saveT = setTimeout(() => doc.set('convert', sin.value), 300);
});

$('s-swap').onclick = swapDir;
$('s-upload').onclick = () => fileIn.click();
fileIn.addEventListener('change', () => {
  const f = fileIn.files?.[0];
  fileIn.value = '';
  if (f) handleFile(f);
});
if (fileRestoreBtn) fileRestoreBtn.onclick = restoreDocxState;
$('s-file-clear').onclick = () => {
  if (!docxState) return;
  const prevDocx = { ...docxState };
  const prevStat = $('s-stat').textContent;
  clearDocxState();
  run();
  toast(`Removed ${prevDocx.name}`, {
    action: 'Undo',
    onAction: () => {
      docxState = prevDocx;
      if ((S.dir || 'fwd') !== docxState.dir || (docxState.dir === 'preeti2uni' && (S.legacyFont || 'auto') !== (docxState.legacyFont || 'auto')) || sin.value !== docxState.sourceText) {
        docxState.detached = true;
      }
      renderFileBar();
      if (!docxState.detached) {
        clearNotice();
        segs = docxState.outputText ? [{ src: docxState.sourceText, out: docxState.outputText, word: false }] : [];
        paint();
        $('s-stat').textContent = prevStat;
      } else {
        run();
      }
    },
  });
};

// Drag-and-drop support on input pane
let dragDepth = 0;
dropZone.addEventListener('dragenter', (e) => {
  if (!e.dataTransfer?.types?.includes('Files')) return;
  e.preventDefault();
  dragDepth++;
  dropZone.classList.add('drag-over');
});
dropZone.addEventListener('dragover', (e) => {
  if (!e.dataTransfer?.types?.includes('Files')) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = 'copy';
});
dropZone.addEventListener('dragleave', () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) dropZone.classList.remove('drag-over');
});
dropZone.addEventListener('drop', (e) => {
  e.preventDefault();
  dragDepth = 0;
  dropZone.classList.remove('drag-over');
  const f = e.dataTransfer?.files?.[0];
  if (f) handleFile(f);
});

stripHtmlBtn.onclick = () => {
  set({ stripHtml: !S.stripHtml });
  stripHtmlBtn.setAttribute('aria-pressed', String(!!S.stripHtml));
  updateInputPreview();
  run();
  toast(S.stripHtml ? 'Stripping HTML tags' : 'Preserving HTML tags');
};

previewBtn.onclick = () => {
  set({ preetiPreview: !S.preetiPreview });
  skin();
  paint();
};

$('s-clear').onclick = () => {
  const prevText = sin.value;
  const prevDocx = docxState ? { ...docxState } : null;
  const prevStat = $('s-stat').textContent;
  if (!prevText && !prevDocx) return;
  clearDocxState();
  sin.value = '';
  doc.set('convert', '');
  updateInputPreview();
  run();
  sin.focus();
  toast('Cleared', {
    action: 'Undo',
    onAction: () => {
      docxState = prevDocx;
      if (docxState && ((S.dir || 'fwd') !== docxState.dir || (docxState.dir === 'preeti2uni' && (S.legacyFont || 'auto') !== (docxState.legacyFont || 'auto')) || prevText !== docxState.sourceText)) {
        docxState.detached = true;
      }
      renderFileBar();
      sin.value = prevText;
      doc.set('convert', prevText);
      updateInputPreview();
      if (docxState && !docxState.detached) {
        clearNotice();
        segs = docxState.outputText ? [{ src: docxState.sourceText, out: docxState.outputText, word: false }] : [];
        paint();
        $('s-stat').textContent = prevStat;
      } else {
        run();
      }
      sin.focus();
    },
  });
};
$('s-paste').onclick = async () => {
  try { const t = await navigator.clipboard.readText(); if (t) { sin.value = t; sin.dispatchEvent(new Event('input')); } } catch { toast('Clipboard unavailable'); sin.focus(); }
};
export const copyOut = async () => { if (!segs.length) return; toast((await copyText(outText())) ? 'Copied' : 'Copy failed'); };
$('s-copy').onclick = copyOut;

const dlBtn = $('s-dl');
dlBtn.onclick = () => {
  if (!segs.length && !docxState?.blob) return;
  if (dlBtn.getAttribute('aria-expanded') === 'true') return closeMenu();
  const items = [
    { value: 'docx', label: 'Word (.docx)', icon: 'file' },
    { value: 'txt', label: 'Plain text (.txt)', icon: 'download' },
    { value: 'html', label: 'Web page (.html)', icon: 'code' },
  ];
  openMenu(dlBtn, items, { align: 'end', onPick: downloadFormat });
};

$('s-send').onclick = () => { if (!segs.length) return; document.dispatchEvent(new CustomEvent('tlm:send', { detail: outText() })); };

registerCommand({ id: 'copy-out', label: 'Copy converted text', icon: 'copy', run: copyOut });
registerCommand({ id: 'swap-dir', label: 'Swap conversion direction', icon: 'swap', run: swapDir });
registerCommand({ id: 'upload-doc', label: 'Upload .docx / .txt / .html file', icon: 'file', run: () => fileIn.click() });
registerCommand({ id: 'toggle-preeti-preview', label: 'Toggle Preeti preview', icon: 'eye', run: () => { set({ preetiPreview: !S.preetiPreview }); skin(); paint(); } });
registerCommand({ id: 'mode-b', label: 'Mode: Byakaran', icon: 'spark', run: () => { mode.set('byakaran', true); } });
registerCommand({ id: 'mode-f', label: 'Mode: Fast', icon: 'zap', run: () => { mode.set('fast', true); } });

sin.value = doc.get('convert', ''); skin();
mountRecoveryBanner($('convert-recovery'), { contextHint: 'Reverse (अ → A) and Preeti conversion still work.' });
onStatus(() => { if (active) run(); });
whenReady(run);
document.addEventListener('tlm:model', () => { if (active) run(); });
onChange((p) => { if ('lang' in p) run(); });

