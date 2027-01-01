// Write view: caret-anchored IME. Context-aware candidates, learned choices, backspace-to-roman, autosave.
import { JOIN_DEFAULT, DEVA_RE, contextWordsBefore, analyzedCandidates, mergeContextCandidates, shouldAutoJoin } from './compose-context.js';
import { core, whenReady, onStatus, registerCommand, $, MOD } from './core.js';
import { S, set, prefs, enWords, library, onChange } from './store.js';
import { h, icon, seg, toast, copyText, download, openMenu, closeMenu, openContext, openDialog, closeDialog, mountRecoveryBanner } from './ui.js';
import * as X from './tools.js';
import { preetiToUnicode, unicodeToPreeti } from './preeti.js';
import { buildDocxFromText, DOCX_MIME } from './docx.js';
import { isGuardedSpan, isSchemePrefix, isWwwPrefix } from './guard.js';
import { mountVirtualKeyboard } from './keyboard.js';
import { createVoiceController, voiceLangForTyping, voiceLabelForTyping, UNSUPPORTED_VOICE_MSG } from './voice.js';

const JOIN = new Set(JOIN_DEFAULT);
const DEVA = DEVA_RE;
const DIG = '०१२३४५६७८९';
const ta = $('ime'), mirror = $('mirror'), hit = $('hit'), box = $('cands'), editor = $('editor');
const origMap = new Map();
let ctxMark = null;
const F = { open: false, q: '', cs: false, ranges: [], cur: 0 };

let cands = [], candsFor = '', nextMode = false, rawFirst = '', sel = 0, selMoved = false, seq = 0, pending = Promise.resolve(), last = null, freshT = 0, saveT = 0, countT = 0;
let mirrorCache = null, frameRaf = 0, fitDirty = false, fitForceShrink = false, paintDirty = false, paintTok = null;
let lastFitLen = -1, lastFitHeight = 0, lastCountLabel = '';
function invalidateMirror() { mirrorCache = null; }

/* ---------- helpers ---------- */
function isWsCode(c) {
  return c === 32 || c === 10 || c === 9 || c === 13 || c === 12 || c === 11
    || c === 0x00A0 || c === 0xFEFF || (c >= 0x2000 && c <= 0x200A)
    || c === 0x1680 || c === 0x2028 || c === 0x2029 || c === 0x202F || c === 0x205F || c === 0x3000;
}
function tailSpanBefore(val, c) {
  let i = c;
  while (i > 0 && !isWsCode(val.charCodeAt(i - 1))) i--;
  return i === c ? '' : val.slice(i, c);
}
function getTok() {
  if (S.typing !== 'ne' || ta.selectionStart !== ta.selectionEnd) return null;
  const c = ta.selectionStart;
  const span = tailSpanBefore(ta.value, c);
  if (!span || isGuardedSpan(span)) return null;
  const m = /[A-Za-z][A-Za-z0-9']*$/.exec(span);
  return m ? { tok: m[0], start: c - m[0].length, end: c } : null;
}
function replace(start, end, text) {
  ta.focus({ preventScroll: true }); ta.setSelectionRange(start, end);
  let ok = false; try { ok = document.execCommand('insertText', false, text); } catch { /* fall through */ }
  if (!ok) { ta.setRangeText(text, start, end, 'end'); ta.dispatchEvent(new Event('input', { bubbles: true })); }
}
function scheduleFrame() {
  if (frameRaf) return;
  frameRaf = requestAnimationFrame(() => {
    frameRaf = 0;
    if (fitDirty) {
      const force = fitForceShrink;
      fitDirty = false;
      fitForceShrink = false;
      fitNow(force);
    }
    if (paintDirty) {
      paintDirty = false;
      paintNow(paintTok);
    }
  });
}
function fitNow(forceShrink = false) {
  const len = ta.value.length;
  const mayShrink = forceShrink || len < lastFitLen;
  lastFitLen = len;
  if (!mayShrink || lastFitHeight === 0) {
    const sh = ta.scrollHeight;
    if (sh > ta.clientHeight && sh !== lastFitHeight) {
      ta.style.height = sh + 'px';
      lastFitHeight = sh;
    }
    return;
  }
  const y = scrollY;
  ta.style.height = 'auto';
  const sh = ta.scrollHeight;
  if (sh > ta.clientHeight) {
    ta.style.height = sh + 'px';
    lastFitHeight = sh;
  } else {
    lastFitHeight = 0;
  }
  if (scrollY !== y) scrollTo(scrollX, y);
}
function fit(forceShrink = true) {
  fitDirty = true;
  if (forceShrink) fitForceShrink = true;
  scheduleFrame();
}
function countWordsAndChars(s) {
  let words = 0, chars = 0, inWord = false;
  const len = s.length;
  for (let i = 0; i < len; i++) {
    const code = s.charCodeAt(i);
    if (code >= 0xD800 && code <= 0xDBFF && i + 1 < len) {
      const next = s.charCodeAt(i + 1);
      if (next >= 0xDC00 && next <= 0xDFFF) i++;
    }
    chars++;
    if (isWsCode(code)) {
      inWord = false;
    } else if (!inWord) {
      inWord = true;
      words++;
    }
  }
  return { words, chars };
}
function counts() {
  clearTimeout(countT);
  countT = 0;
  const { words: w, chars: c } = countWordsAndChars(ta.value);
  const label = `${w} ${w === 1 ? 'word' : 'words'}${c ? '  ' + c + ' chars' : ''}`;
  if (label !== lastCountLabel) {
    lastCountLabel = label;
    $('ime-count').textContent = label;
  }
}
function scheduleCounts() {
  clearTimeout(countT);
  countT = setTimeout(counts, 150);
}

/* ---------- candidates ---------- */
async function ctxCands(t, plain, beforeText = ta.value.slice(Math.max(0, t.start - 1024), t.start)) {
  const T = core.T, lang = S.lang;
  if (!S.ctx || lang !== 'ne') return null;
  const words = contextWordsBefore(beforeText, 6);
  if (!words.length) return null;
  try {
    if (typeof T.suggestWithContext === 'function') {
      const ctx = await T.suggestWithContext(t.tok, { leftContext: words, lang, n: 5, _ch: 'ime-ctx' });
      if (Array.isArray(ctx) && ctx.length) return mergeContextCandidates(ctx, plain, 5);
    }
    const segs = await T.analyze(words.join(' ') + ' ' + t.tok, { lang, mode: 'byakaran', _ch: 'ime-ctx' });
    return mergeContextCandidates(analyzedCandidates(segs, t.tok), plain, 5);
  } catch (e) {
    if (e?.canceled || e?.name === 'AbortError' || /cancel|supersed/i.test(String(e?.message || e))) return null;
    console.warn('context ranking failed', e);
    return null;
  }
}
const withPrefs = (list, t) => {
  list = list.slice(); rawFirst = list[0] || '';
  const p = prefs.get(S.lang, t.tok);
  if (p) {
    const i = list.indexOf(p);
    if (i > 0) { list.splice(i, 1); list.unshift(p); }
    else if (i === -1) { if (list.length >= 5) list.pop(); list.unshift(p); }
  }
  if (!list.includes(t.tok)) list.push(t.tok);
  return list;
};

async function refresh() {
  const my = ++seq, t = getTok();
  if (!t || !core.T) {
    cands = []; candsFor = ''; nextMode = false; sel = 0; selMoved = false;
    if (
      !t && core.T && typeof core.T.predictNext === 'function'
      && S.typing === 'ne' && S.lang === 'ne' && S.ctx
      && ta.selectionStart === ta.selectionEnd
      && ta.selectionStart > 0 && ta.value[ta.selectionStart - 1] === ' '
    ) {
      const pos = ta.selectionStart;
      const words = contextWordsBefore(ta.value.slice(Math.max(0, pos - 512), pos), 4);
      if (words.length) {
        const run = (async () => {
          try {
            const preds = await core.T.predictNext(words, { limit: 3, _ch: 'ime-next' });
            if (my !== seq || !Array.isArray(preds) || !preds.length || getTok() || ta.selectionStart !== pos) {
              if (my === seq) paint(null);
              return;
            }
            cands = preds.slice(0, 3); candsFor = ''; nextMode = true; sel = 0; selMoved = false;
            paint({ tok: '', start: pos, end: pos, nextWord: true });
          } catch {
            if (my === seq) paint(null);
          }
        })();
        pending = run; await run;
        return;
      }
    }
    paint(null);
    return;
  }
  nextMode = false;
  const isNewTok = candsFor !== t.tok;
  if (isNewTok) selMoved = false;
  const run = (async () => {
    const t0 = performance.now(); let plain = [];
    try {
      if (!core.T.isWord || core.T.isWord(t.tok)) {
        plain = await core.T.candidates(t.tok, { lang: S.lang, n: 5 });
      }
    } catch (e) {
      console.error(e);
      if (my !== seq) return;
      cands = []; candsFor = ''; sel = 0;
      $('ime-stat').textContent = '';
      syncEngineUi();
      if (core.status !== 'error' && !core.restarting) paint(null);
      return;
    }
    if (my !== seq) return;
    const hasCustom = !!prefs.get(S.lang, t.tok);
    cands = (plain.length || hasCustom) ? withPrefs(plain, t) : [];
    candsFor = cands.length ? t.tok : '';
    if (cands.length && enWords.has(t.tok) && !selMoved) {
      const enIdx = cands.lastIndexOf(t.tok);
      sel = enIdx >= 0 ? enIdx : 0;
    } else if (sel >= cands.length) {
      sel = 0;
    }
    paint(t);
    $('ime-stat').textContent = `${(performance.now() - t0).toFixed(1)} ms`;
    if (!plain.length) return;
    const better = await ctxCands(t, plain);
    if (my !== seq || !better) return;
    const next = withPrefs(better, t);
    if (next.join('|') !== cands.join('|')) {
      const wasRoman = cands.length > 0 && cands[sel] === t.tok;
      cands = next;
      if ((wasRoman || (enWords.has(t.tok) && !selMoved)) && next.lastIndexOf(t.tok) >= 0) {
        sel = next.lastIndexOf(t.tok);
      } else {
        sel = Math.min(sel, cands.length - 1);
      }
      paint(t);
    }
  })();
  pending = run; await run;
}

/* ---------- rendering ---------- */
function lineIndexForOffset(lineStarts, offset) {
  let lo = 0, hi = lineStarts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (lineStarts[mid] <= offset) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}
function setPlainLine(el, text, isLast) {
  el.textContent = text ? (isLast ? text + '\u200b' : text) : '\u200b';
}
function setMarkedLine(el, text, relS, relE, isLast) {
  const before = text.slice(0, relS);
  const tok = text.slice(relS, relE);
  const after = text.slice(relE) + (isLast ? '\u200b' : '');
  const beforeNode = document.createTextNode(before);
  const tokNode = document.createTextNode(tok);
  const mk = h('mark', { class: 'cm' });
  mk.appendChild(relS === relE ? document.createTextNode('\u200b') : tokNode);
  const afterNode = document.createTextNode(after);
  el.replaceChildren(beforeNode, mk, afterNode);
  return { mk, beforeNode, tokNode, afterNode };
}
function paintMirror(t) {
  const v = ta.value;
  const ts = t ? t.start : -1, te = t ? t.end : -1;
  const cs = ctxMark ? ctxMark[0] : -1, ce = ctxMark ? ctxMark[1] : -1;
  const fo = F.open, fc = F.cur, fr = F.ranges, frLen = fr.length;
  const c = mirrorCache;
  if (c
    && c.v === v
    && c.ts === ts && c.te === te
    && c.cs === cs && c.ce === ce
    && c.fo === fo && c.fc === fc
    && c.fr === fr && c.frLen === frLen
    && (!c.mk || c.mk.isConnected)) {
    return c.mk;
  }
  if (!v && !fo && !ctxMark && !t) {
    if (mirror.childNodes.length) mirror.replaceChildren();
    mirrorCache = null;
    return null;
  }
  // Incremental single-line fast path: no Find/context highlights active and cache is valid.
  if (c && !fo && !ctxMark && !c.fo && c.cs === -1 && c.lineEls.length > 0 && c.lineEls[0].isConnected) {
    const prevV = c.v;
    const targetOffset = ts >= 0 ? ts : Math.min(ta.selectionStart, prevV.length);
    const li = lineIndexForOffset(c.lineStarts, Math.min(targetOffset, prevV.length));
    const oldStart = c.lineStarts[li];
    const oldEnd = oldStart + c.lines[li].length;
    const tailLen = prevV.length - oldEnd;
    const newEnd = v.length - tailLen;
    if (newEnd >= oldStart) {
      const nextNl = v.indexOf('\n', oldStart);
      const noNlInRange = nextNl === -1 || nextNl >= newEnd;
      if (noNlInRange
        && (oldStart === 0 || v.slice(0, oldStart) === prevV.slice(0, oldStart))
        && (tailLen === 0 || v.slice(newEnd) === prevV.slice(oldEnd))) {
        const lastIdx = c.lines.length - 1;
        const delta = newEnd - oldEnd;
        const newLine = v.slice(oldStart, newEnd);
        if (c.markedLineIdx !== -1 && c.markedLineIdx !== li) {
          setPlainLine(c.lineEls[c.markedLineIdx], c.lines[c.markedLineIdx], c.markedLineIdx === lastIdx);
          c.markedLineIdx = -1;
          c.cmBefore = c.cmTok = c.cmAfter = null;
          c.mk = null;
        }
        c.lines[li] = newLine;
        if (delta !== 0) {
          for (let j = li + 1; j < c.lineStarts.length; j++) c.lineStarts[j] += delta;
        }
        const isLast = li === lastIdx;
        if (ts >= oldStart && te <= newEnd) {
          const relS = ts - oldStart, relE = te - oldStart;
          if (c.markedLineIdx === li && c.mk && c.mk.isConnected && c.cmBefore && c.cmTok && c.cmAfter) {
            const before = newLine.slice(0, relS);
            const tok = newLine.slice(relS, relE);
            const after = newLine.slice(relE) + (isLast ? '\u200b' : '');
            if (c.cmBefore.data !== before) c.cmBefore.data = before;
            if (c.cmTok.data !== tok) c.cmTok.data = tok;
            if (c.cmAfter.data !== after) c.cmAfter.data = after;
          } else {
            const built = setMarkedLine(c.lineEls[li], newLine, relS, relE, isLast);
            c.mk = built.mk;
            c.cmBefore = built.beforeNode;
            c.cmTok = built.tokNode;
            c.cmAfter = built.afterNode;
            c.markedLineIdx = li;
          }
        } else {
          setPlainLine(c.lineEls[li], newLine, isLast);
          c.markedLineIdx = -1;
          c.cmBefore = c.cmTok = c.cmAfter = null;
          c.mk = null;
        }
        c.v = v; c.ts = ts; c.te = te;
        return c.mk;
      }
    }
  }

  // Full paragraph-chunked rebuild (boot, invalidateMirror, Find/ctxMark, or multi-line edit).
  const marks = [];
  if (fo) fr.forEach((r, i) => marks.push({ s: r[0], e: r[1], c: i === fc ? 'fc' : 'fm' }));
  if (ctxMark) marks.push({ s: cs, e: ce, c: 'tg' });
  if (t) marks.push({ s: ts, e: te, c: 'cm' });
  marks.sort((a, b) => a.s - b.s);

  const lines = v.split('\n');
  const lineStarts = new Array(lines.length);
  const lineEls = new Array(lines.length);
  const frag = document.createDocumentFragment();
  let offset = 0, mi = 0, mk = null, markedLineIdx = -1, cmBefore = null, cmTok = null, cmAfter = null;
  const lastIdx = lines.length - 1;
  const simpleSingleCm = !fo && !ctxMark && !!t;

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const lineStart = offset;
    const lineEnd = offset + line.length;
    lineStarts[i] = lineStart;
    const div = document.createElement('div');
    const isLast = i === lastIdx;

    if (simpleSingleCm && ts >= lineStart && te <= lineEnd) {
      const built = setMarkedLine(div, line, ts - lineStart, te - lineStart, isLast);
      mk = built.mk;
      cmBefore = built.beforeNode;
      cmTok = built.tokNode;
      cmAfter = built.afterNode;
      markedLineIdx = i;
    } else {
      while (mi < marks.length && marks[mi].e <= lineStart) mi++;
      if (mi >= marks.length || marks[mi].s >= lineEnd) {
        setPlainLine(div, line, isLast);
      } else {
        let pos = lineStart;
        let k = mi;
        while (k < marks.length && marks[k].s < lineEnd) {
          const m = marks[k];
          const ms = m.s < pos ? pos : m.s;
          const me = m.e > lineEnd ? lineEnd : m.e;
          if (ms < me) {
            if (ms > pos) div.append(v.slice(pos, ms));
            const el = h('mark', { class: m.c }, v.slice(ms, me));
            div.append(el);
            if (m.c === 'cm' && !mk) mk = el;
            pos = me;
          }
          if (m.e <= lineEnd) k++;
          else break;
        }
        const tail = v.slice(pos, lineEnd) + (isLast ? '\u200b' : '');
        if (tail) div.append(tail);
        mi = k;
      }
    }
    lineEls[i] = div;
    frag.appendChild(div);
    offset = lineEnd + 1;
  }

  mirror.replaceChildren(frag);
  mirrorCache = { v, lines, lineStarts, lineEls, ts, te, cs, ce, fo, fc, fr, frLen, mk, markedLineIdx, cmBefore, cmTok, cmAfter };
  return mk;
}
function syncEngineUi() {
  const err = core.status === 'error';
  const restarting = core.restarting;
  const toolsBtn = $('ime-tools');
  if (toolsBtn) {
    toolsBtn.classList.toggle('degraded', err);
    toolsBtn.setAttribute('data-tip', err ? 'Tools (model tools unavailable)' : 'Tools');
  }
  if (err || restarting) {
    cands = []; candsFor = ''; sel = 0;
    paintMirror(null);
    $('ime-stat').textContent = '';
    box.classList.remove('show', 'docked', 'fresh');
    box.style.transform = '';
    box.classList.add('notice');
    box.textContent = err
      ? 'Devanagari suggestions are unavailable until the model loads.'
      : 'Restarting typing engine…';
  } else if (box.classList.contains('notice')) {
    box.classList.remove('notice');
    box.replaceChildren();
  }
}

function paintNow(t) {
  if (core.status === 'error' || core.restarting) {
    paintMirror(null);
    syncEngineUi();
    return;
  }
  const wasShown = box.classList.contains('show');
  const mk = paintMirror(t);
  if (!t || !cands.length) { box.classList.remove('show'); return; }
  if (t.nextWord) {
    box.replaceChildren();
    cands.forEach((w, i) => {
      box.append(h('button', { type: 'button', tabindex: '-1', class: 'cand' + (i === sel ? ' sel' : ''), style: `--k:${i}`, onmousedown: (e) => e.preventDefault(), onclick: () => { commitNext(i); refresh(); } },
        h('span', { class: 'n' }, String(i + 1)), w));
    });
  } else {
    box.replaceChildren(h('span', { class: 'compose' }, t.tok));
    cands.forEach((w, i) => {
      const isRoman = i === cands.length - 1 && w === t.tok;
      box.append(h('button', { type: 'button', tabindex: '-1', class: 'cand' + (i === sel ? ' sel' : '') + (isRoman ? ' rom' : ''), style: `--k:${i}`, onmousedown: (e) => e.preventDefault(), onclick: () => { commit(i, ''); if (!isRoman) refresh(); } },
        h('span', { class: 'n' }, String(isRoman ? 0 : i + 1)), w));
    });
  }
  if (!wasShown) { box.classList.add('fresh'); clearTimeout(freshT); freshT = setTimeout(() => box.classList.remove('fresh'), 500); }
  place(mk);
  box.classList.add('show');
  box.querySelector('.sel')?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
}
function paint(t) {
  paintTok = t;
  paintDirty = true;
  scheduleFrame();
}
function updateSel() {
  if (paintDirty) return;
  const btns = box.querySelectorAll('.cand');
  if (btns.length !== cands.length) { paint(getTok()); return; }
  btns.forEach((b, i) => b.classList.toggle('sel', i === sel));
  btns[sel]?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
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
function learn(tok, word, i) {
  if (!S.learn) return;
  if (word === tok) {
    if (tok.length >= 2) enWords.put(tok, S.lang);
    return;
  }
  enWords.remove(tok);
  if (word !== rawFirst) prefs.put(S.lang, tok, word); else prefs.remove(S.lang, tok);
}
function commitNext(i) {
  if (!nextMode || !cands.length) return false;
  const w = cands[i] ?? cands[0];
  if (!w) return false;
  const pos = ta.selectionStart, out = w + ' ';
  replace(pos, ta.selectionEnd, out);
  last = { from: pos, to: pos + out.length, out, orig: '' };
  sel = 0; cands = []; candsFor = ''; nextMode = false; seq++; paint(null);
  return true;
}
function commit(i, suffix) {
  const t = getTok(); if (!t || !cands.length || candsFor !== t.tok) return false;
  const w = cands[i] ?? cands[0]; let start = t.start;
  if (S.autojoin && shouldAutoJoin(ta.value.slice(0, start), w, S.lang)) start -= 1;
  const orig = ta.value.slice(start, t.end), out = w + suffix;
  learn(t.tok, w, i); if (w !== t.tok && DEVA.test(w)) origMap.set(w, t.tok);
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

/* ---------- events ---------- */
ta.addEventListener('keydown', async (e) => {
  if (e.isComposing) return;
  if ((e.ctrlKey || e.metaKey) && e.code === 'Space') { e.preventDefault(); typing.set(S.typing === 'ne' ? 'en' : 'ne', true); return; }
  if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key.toLowerCase() === 'f' || e.key.toLowerCase() === 'h')) { e.preventDefault(); openFind(); return; }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const t = getTok(), k = e.key;
  if (t && core.T) {
    const span = tailSpanBefore(ta.value, ta.selectionStart);
    if ((k === ':' && isSchemePrefix(span)) || (k === '.' && isWwwPrefix(span)) || k === '/') {
      cands = []; candsFor = ''; sel = 0; seq++; paint(null);
      return;
    }
    const sfx = suffixFor(k);
    if (sfx !== null) {
      e.preventDefault(); await pending;
      const chosen = cands[sel];
      const dotSfx = k === '.' && (!cands.length || (chosen && !DEVA.test(chosen))) ? '.' : sfx;
      if (!commit(sel, dotSfx)) replace(ta.selectionStart, ta.selectionEnd, k === '.' ? '.' : (sfx || ''));
      refresh(); return;
    }
    if (k === 'ArrowRight' || k === 'ArrowDown') { if (cands.length) { e.preventDefault(); sel = (sel + 1) % cands.length; selMoved = true; updateSel(); } return; }
    if (k === 'ArrowLeft' || k === 'ArrowUp') { if (cands.length) { e.preventDefault(); sel = (sel - 1 + cands.length) % cands.length; selMoved = true; updateSel(); } return; }
    if (k === 'Escape') { e.preventDefault(); cands = []; paint(null); return; }
    if (/^[0-9]$/.test(k)) {
      const idx = k === '0' ? cands.length - 1 : +k - 1;
      if (idx >= 0 && idx < cands.length) { e.preventDefault(); await pending; commit(idx, ''); if (k !== '0') refresh(); return; }
    }
  } else {
    if (nextMode && cands.length) {
      if (k === 'Tab') { e.preventDefault(); commitNext(sel); refresh(); return; }
      if (k === 'Escape') { e.preventDefault(); nextMode = false; cands = []; paint(null); return; }
      if (k === 'ArrowRight') { e.preventDefault(); sel = (sel + 1) % cands.length; updateSel(); return; }
      if (k === 'ArrowLeft') { e.preventDefault(); sel = (sel - 1 + cands.length) % cands.length; updateSel(); return; }
      nextMode = false; cands = []; paint(null);
    }
    if (k === 'Backspace' && revert()) { e.preventDefault(); return; }
    if (S.typing === 'ne' && S.lang === 'ne') {
      const span = tailSpanBefore(ta.value, ta.selectionStart);
      if (S.digits && /^[0-9]$/.test(k) && !isGuardedSpan(span)) { e.preventDefault(); replace(ta.selectionStart, ta.selectionEnd, DIG[+k]); return; }
      if (k === '.' && !isGuardedSpan(span) && DEVA.test(ta.value[ta.selectionStart - 1] || '')) { e.preventDefault(); replace(ta.selectionStart, ta.selectionEnd, '।'); return; }
    }
  }
});
ta.addEventListener('input', () => { last = null; sel = 0; selMoved = false; fit(false); scheduleCounts(); refresh(); clearTimeout(saveT); saveT = setTimeout(() => library.setText(ta.value), 300); if (F.open) findRun(false); });
ta.addEventListener('click', refresh);
ta.addEventListener('keyup', (e) => { if (e.key.startsWith('Arrow') && !(getTok() && cands.length)) refresh(); });
ta.addEventListener('blur', () => { setTimeout(() => { if (document.activeElement !== ta) { cands = []; paint(null); } }, 120); });
addEventListener('resize', () => { fit(true); const t = getTok(); if (t && cands.length) paint(t); });
if (window.visualViewport) {
  const kb = () => { const v = visualViewport, d = innerHeight - v.height - v.offsetTop; if (d > 80) document.documentElement.style.setProperty('--kb', d + 'px'); else document.documentElement.style.removeProperty('--kb'); };
  visualViewport.addEventListener('resize', kb); visualViewport.addEventListener('scroll', kb);
}

/* ---------- toolbar ---------- */
const typing = seg($('typing-seg'), [
  { value: 'ne', label: 'अ', ariaLabel: 'Nepali typing' },
  { value: 'en', label: 'A', ariaLabel: 'English typing' },
], S.typing, (v) => { set({ typing: v }); cands = []; paint(null); syncVoiceLang(); ta.focus(); });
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
export function downloadDoc() {
  if (!ta.value.trim()) { toast('Nothing to save'); return; }
  download(`nepali-${stamp()}.txt`, ta.value);
  toast('Downloaded .txt');
}
export async function downloadDocx() {
  if (!ta.value.trim()) { toast('Nothing to save'); return; }
  try {
    const bytes = await buildDocxFromText(ta.value);
    const blob = new Blob([bytes], { type: DOCX_MIME });
    download(`nepali-${stamp()}.docx`, blob, DOCX_MIME);
    toast('Downloaded .docx');
  } catch (e) {
    console.error(e);
    toast('Could not export .docx');
  }
}
export function printDoc() {
  if (!ta.value.trim()) { toast('Nothing to print'); return; }
  invalidateMirror();
  paintMirror(null);
  window.print();
}
export function clearDoc() {
  const prev = ta.value; if (!prev) return;
  ta.value = ''; sync(); ta.focus();
  toast('Cleared', { action: 'Undo', onAction: () => { ta.value = prev; sync(); ta.focus(); } });
}
export function appendToDoc(text) { const v = ta.value; ta.value = v && !/\s$/.test(v) ? v + '\n' + text : v + text; sync(); }
function loadDoc(d) {
  stopVoice();
  library.setText(ta.value); ta.value = d.text; last = null; cands = []; F.ranges = []; invalidateMirror(); fit(true); sync(); ta.focus({ preventScroll: true });
}
function newDoc() { library.setText(ta.value); loadDoc(library.create()); }

function modelUnavailableMsg() {
  if (core.status === 'error') return 'Model unavailable — retry or switch models to use this tool';
  return 'Model is still loading — please wait';
}

async function applyTx(label, fn) {
  let a = ta.selectionStart, b = ta.selectionEnd; if (a === b) { a = 0; b = ta.value.length; }
  const src = ta.value.slice(a, b); if (!src.trim()) { toast('Nothing to change'); return; }
  let out;
  try {
    out = await fn(src);
  } catch (e) {
    console.error(e);
    toast(e && e.userMessage ? e.userMessage : 'Failed');
    return;
  }
  if (out === src) { toast('No changes'); return; }
  replace(a, b, out); toast(label, { action: 'Undo', onAction: undo });
}
const requireModel = () => {
  if (!core.T) {
    const err = new Error('Engine not ready');
    err.userMessage = modelUnavailableMsg();
    throw err;
  }
};
const toNepali = async (s) => {
  requireModel();
  return (await core.T.analyze(s, { lang: S.lang, mode: 'byakaran' })).map((x) => x.out).join('');
};
const selOrAll = () => { const a = ta.selectionStart, b = ta.selectionEnd; return a === b ? ta.value : ta.value.slice(a, b); };
async function exportRoman(kind) {
  const t = X.romanize(selOrAll()); if (!t.trim()) return;
  if (kind === 'copy') toast((await copyText(t)) ? 'Copied' : 'Copy failed'); else { download(`roman-${stamp()}.txt`, t); toast('Downloaded'); }
}
const MAX_SHARE_URL_LEN = 2000;
function buildShareUrl(prefix, text) {
  const full = prefix + encodeURIComponent(text);
  if (full.length <= MAX_SHARE_URL_LEN) return { url: full, truncated: false };
  const chars = [...text];
  let lo = 0, hi = chars.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    const candidate = prefix + encodeURIComponent(chars.slice(0, mid).join('').trimEnd() + '…');
    if (candidate.length <= MAX_SHARE_URL_LEN) lo = mid;
    else hi = mid - 1;
  }
  const snippet = chars.slice(0, lo).join('').trimEnd();
  return {
    url: prefix + encodeURIComponent(snippet ? snippet + '…' : '…'),
    truncated: true,
  };
}
async function shareWeb() {
  const t = selOrAll(); if (!t.trim()) { toast('Nothing to share'); return; }
  if (typeof navigator.share !== 'function') return;
  try { await navigator.share({ text: t }); } catch { /* cancelled */ }
}
function shareWhatsApp() {
  const t = selOrAll(); if (!t.trim()) { toast('Nothing to share'); return; }
  const { url, truncated } = buildShareUrl('https://wa.me/?text=', t);
  if (truncated) toast('Text truncated for WhatsApp link — copy or download .docx for full text', { ms: 5000 });
  window.open(url, '_blank', 'noopener,noreferrer');
}
function shareEmail() {
  const t = selOrAll(); if (!t.trim()) { toast('Nothing to share'); return; }
  const { url, truncated } = buildShareUrl('mailto:?body=', t);
  if (truncated) toast('Text truncated for email link — copy or download .docx for full text', { ms: 5000 });
  const a = h('a', { href: url });
  document.body.append(a); a.click(); a.remove();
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
    core.T.candidates(q, { lang: S.lang, n: 2 }).then((c) => { if (my !== findSeq || !F.open || fq.value.toLowerCase() !== q || F.ranges.length) return; for (const alt of c) { scan(alt); if (F.ranges.length) break; } if (F.ranges.length) { F.cur = 0; $('f-n').textContent = `1/${F.ranges.length}`; fbar.classList.remove('none'); invalidateMirror(); paintMirror(getTok()); showCur(); } }).catch(() => {});
  }
  if (F.cur >= F.ranges.length) F.cur = 0;
  $('f-n').textContent = !q ? '' : F.ranges.length ? `${F.cur + 1}/${F.ranges.length}` : '0';
  fbar.classList.toggle('none', !!q && !F.ranges.length);
  invalidateMirror(); paintMirror(getTok()); if (jump) showCur();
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
  invalidateMirror(); paintMirror(getTok()); ta.focus({ preventScroll: true });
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
  const plain = await T.candidates(roman, { lang: S.lang, n: 6, force: true }).catch(() => []);
  const sentence = before.split(/[।?!\n]/).pop();
  const better = !sentence.trim() || /\s$/.test(sentence) ? await ctxCands({ tok: roman }, plain, before).catch(() => null) : null;
  return { plain, list: [...new Set([...(better || []), ...plain])] };
}
function replaceRange(a, b, text) { replace(a, b, text); ta.setSelectionRange(a + text.length, a + text.length); }
async function pasteAt() {
  try { const t = await navigator.clipboard.readText(); if (t) replace(ta.selectionStart, ta.selectionEnd, t); }
  catch { ta.focus(); toast(`Press ${MOD}+V`); }
}
const selText = () => ta.value.slice(ta.selectionStart, ta.selectionEnd);
async function copySel() { const t = selText(); if (t) toast((await copyText(t)) ? 'Copied' : 'Copy failed'); }
async function cutSel() { const t = selText(); if (!t) return; if (await copyText(t)) { replace(ta.selectionStart, ta.selectionEnd, ''); toast('Cut', { action: 'Undo', onAction: undo }); } }
const selectRange = (r) => { ta.focus({ preventScroll: true }); ta.setSelectionRange(r.start, r.end); };
const sub = (label, icon, items) => ({ label, icon, sub: items });
const textTool = (tool) => async (s) => {
  requireModel();
  if (!core.T.textTool) {
    const err = new Error('Writing tools unavailable');
    err.userMessage = 'Writing tools are not available for this engine';
    throw err;
  }
  const opts = tool === 'fix'
    ? { useByakaran: Boolean(S.byakaranEnabled), preset: S.byakaranPreset || 'balanced' }
    : undefined;
  return core.T.textTool(tool, s, opts);
};
const modelToolRun = (label, fn) => () => {
  if (!core.T) { toast(modelUnavailableMsg()); return; }
  applyTx(label, fn);
};
const txItems = {
  write: () => [
    { icon: 'spark', label: 'Fix spelling and spacing', unavailable: !core.T, run: modelToolRun('Fixed', textTool('fix')) },
    { icon: 'sentence', label: 'Make formal (तपाईं)', unavailable: !core.T, run: modelToolRun('Made formal', textTool('formal')) },
    { icon: 'lines', label: 'Summarize', unavailable: !core.T, run: modelToolRun('Summarized', textTool('summary')) },
  ],
  convert: () => [
    { icon: 'wand', label: 'Roman to Nepali', unavailable: !core.T, run: modelToolRun('Converted', toNepali) },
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
    { sep: true },
    { icon: 'file', label: 'Download Word (.docx)', run: downloadDocx },
    { icon: 'download', label: 'Download text (.txt)', run: downloadDoc },
    { icon: 'download', label: 'Download as Roman', run: () => exportRoman('dl') },
    { sep: true },
    { icon: 'print', label: 'Print', run: printDoc },
    typeof navigator.share === 'function' ? { icon: 'share', label: 'Share…', run: shareWeb } : null,
    { icon: 'send', label: 'Share on WhatsApp', run: shareWhatsApp },
    { icon: 'share', label: 'Share via Email', run: shareEmail },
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
  e.preventDefault(); ta.focus({ preventScroll: true });
  const v = ta.value, kb = e.clientX === 0 && e.clientY === 0 && e.button !== 2;
  let a = ta.selectionStart, b = ta.selectionEnd;
  const found = hitTest(kb ? { idx: a } : { x: e.clientX, y: e.clientY });
  const pos = kb && found ? { x: found.rect.left, y: found.rect.bottom } : { x: e.clientX || 80, y: e.clientY || 160 };
  const onClose = () => { ctxMark = null; invalidateMirror(); paintMirror(getTok()); };
  const mark = (s, t) => { ctxMark = [s, t]; invalidateMirror(); paintMirror(null); };
  cands = []; paint(null);
  if (a !== b && (!found || (found.r[0] >= a && found.r[1] <= b) || kb)) {
    const t = v.slice(a, b), nl = (t.match(X.WORD_RE) || []).length, hasLatin = /[A-Za-z]/.test(t), hasDeva = X.DEVA.test(t);
    mark(a, b);
    openContext({ ...pos, onClose, header: h('div', { class: 'ctx-head' }, h('span', { class: 'ch-w sm' }, t.length > 28 ? t.slice(0, 26) + '…' : t.replace(/\n/g, ' ')), h('span', { class: 'ch-r' }, `${nl} ${nl === 1 ? 'word' : 'words'}`)),
      items: [
        hasLatin ? { icon: 'wand', label: 'Convert to Nepali', unavailable: !core.T, run: modelToolRun('Converted', toNepali) } : null,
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
    const joinable = shouldAutoJoin(before, w, S.lang);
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
    const r = await altsFor(roman, before);
    if (!r || !r.list) { h1.setChips([]); return; }
    const list = [w, ...r.list.filter((x) => x !== w)].slice(0, 7);
    const chips = list.map((x, i) => ({ label: x, on: i === 0, run: () => { rawFirst = r.plain[0] || ''; learn(roman, x, 0); if (DEVA.test(x)) origMap.set(x, roman); replaceRange(s, t, x); refresh(); } }));
    if (isDeva && roman !== w) chips.push({ label: roman, rom: true, run: () => { replaceRange(s, t, roman); refresh(); } });
    h1.setChips(chips);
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
        h('button', { class: 'doc-main', type: 'button', onclick: () => { if (d.id !== act.id) loadDoc(library.open(d.id)); closeDialog(); } },
          h('span', { class: 'dt' }, first || 'Untitled'), h('span', { class: 'dm' }, `${wc} ${wc === 1 ? 'word' : 'words'}  ${X.ago(d.t)}`)),
        h('button', { class: 'icon-btn', type: 'button', 'aria-label': 'Delete', onclick: () => { const was = d.id === library.active().id; if (was) stopVoice(); const next = library.remove(d.id); if (was) { ta.value = next.text; last = null; sync(); } draw(); } }, icon('trash'))));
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
const vkbHost = $('vkb'), vkbBtn = $('ime-vkb');
let vkbApi = null;
let savedInputMode = null;
function runVkbEdit(opts, fn) {
  const keepBtn = opts?.keyboard && vkbHost?.contains(document.activeElement) ? document.activeElement : null;
  fn();
  if (keepBtn && keepBtn.isConnected) keepBtn.focus({ preventScroll: true });
}
function flushPendingForVkb() {
  const t = getTok();
  if (!t) return;
  if (cands.length && candsFor === t.tok) { commit(sel, ''); return; }
  cands = []; candsFor = ''; sel = 0; seq++; paint(null);
}
function insertVkbChar(ch, opts) {
  runVkbEdit(opts, () => {
    flushPendingForVkb();
    replace(ta.selectionStart, ta.selectionEnd, ch);
  });
}
function insertVkbSpace(opts) {
  runVkbEdit(opts, () => {
    const t = getTok();
    if (t && cands.length && candsFor === t.tok && commit(sel, ' ')) { refresh(); return; }
    cands = []; candsFor = ''; sel = 0; seq++; paint(null);
    replace(ta.selectionStart, ta.selectionEnd, ' ');
  });
}
function insertVkbEnter(opts) {
  runVkbEdit(opts, () => {
    const t = getTok();
    if (t && cands.length && candsFor === t.tok && commit(sel, '\n')) { refresh(); return; }
    cands = []; candsFor = ''; sel = 0; seq++; paint(null);
    replace(ta.selectionStart, ta.selectionEnd, '\n');
  });
}
function vkbBackspace(opts) {
  runVkbEdit(opts, () => {
    const a = ta.selectionStart, b = ta.selectionEnd;
    if (a !== b) { replace(a, b, ''); return; }
    if (revert()) return;
    if (a > 0) {
      const chars = [...ta.value.slice(0, a)];
      const delLen = chars.length ? chars[chars.length - 1].length : 1;
      replace(a - delLen, a, '');
    }
  });
}
export function toggleVkb(force, { restoreFocus = false } = {}) {
  if (!vkbHost) return false;
  const wasOpen = !vkbHost.hidden;
  const open = typeof force === 'boolean' ? force : vkbHost.hidden;
  if (open && !vkbApi) {
    vkbApi = mountVirtualKeyboard(vkbHost, {
      onChar: insertVkbChar,
      onBackspace: vkbBackspace,
      onSpace: insertVkbSpace,
      onEnter: insertVkbEnter,
      onClose: (opts) => toggleVkb(false, opts),
      onDeviceKeyboard: () => {
        toggleVkb(false);
        ta.focus({ preventScroll: true });
      },
    });
  }
  if (open && !wasOpen) {
    savedInputMode = ta.getAttribute('inputmode');
    ta.inputMode = 'none';
    ta.setAttribute('inputmode', 'none');
  } else if (!open && wasOpen) {
    if (savedInputMode !== null) {
      ta.inputMode = savedInputMode;
      ta.setAttribute('inputmode', savedInputMode);
    } else {
      ta.inputMode = '';
      ta.removeAttribute('inputmode');
    }
    savedInputMode = null;
  }
  vkbHost.hidden = !open;
  if (vkbBtn) vkbBtn.setAttribute('aria-pressed', String(open));
  if (editor) editor.classList.toggle('vkb-open', open);
  fit();
  if (!open && restoreFocus && vkbBtn) vkbBtn.focus({ preventScroll: true });
  return open;
}
if (vkbBtn) vkbBtn.onclick = () => toggleVkb();

/* ---------- voice typing ---------- */
const micBtn = $('ime-mic'), voiceBar = $('voice-bar'), voiceLabel = $('voice-label'), voiceInterim = $('voice-interim'), voiceStopBtn = $('voice-stop');
const syncVoiceUi = (listening) => {
  if (micBtn) {
    micBtn.setAttribute('aria-pressed', String(listening));
    micBtn.setAttribute('aria-label', listening ? 'Stop voice typing' : 'Voice typing');
    if (!micBtn.disabled) micBtn.setAttribute('data-tip', listening ? 'Stop voice typing' : 'Voice typing');
  }
  if (voiceLabel) voiceLabel.textContent = `Listening (${voiceLabelForTyping(S.typing)})`;
  if (voiceBar) {
    voiceBar.hidden = !listening;
    voiceBar.setAttribute('lang', S.typing === 'en' ? 'en' : 'ne');
  }
  if (!listening && voiceInterim) voiceInterim.textContent = '';
};
function insertFinalSpeech(text) {
  const clean = String(text || '').trim();
  if (!clean) return;
  flushPendingForVkb();
  const start = ta.selectionStart, end = ta.selectionEnd;
  const before = start > 0 ? ta.value[start - 1] : '';
  const after = end < ta.value.length ? ta.value[end] : '';
  const needLead = before && !/[\s([{'"“‘]/.test(before) && !/^[।,?!.;:)\]}"”’]/.test(clean);
  const needTrail = after && !/[\s।,?!.;:)\]}"”’]/.test(after);
  replace(start, end, (needLead ? ' ' : '') + clean + (needTrail ? ' ' : ''));
}
const voice = createVoiceController({
  getLang: () => voiceLangForTyping(S.typing),
  onStateChange: (listening) => syncVoiceUi(listening),
  onInterim: (text) => { if (voiceInterim) voiceInterim.textContent = text; },
  onFinal: insertFinalSpeech,
  onError: (_code, msg) => toast(msg, { ms: 4200 }),
});
function syncVoiceLang() {
  if (voiceLabel) voiceLabel.textContent = `Listening (${voiceLabelForTyping(S.typing)})`;
  if (voiceBar) voiceBar.setAttribute('lang', S.typing === 'en' ? 'en' : 'ne');
  voice.restartIfListening();
}
export function stopVoice() { return voice.stop(); }
export function toggleVoice(force) {
  if (!voice.isSupported()) {
    toast(UNSUPPORTED_VOICE_MSG, { ms: 4200 });
    return false;
  }
  if (typeof force === 'boolean') return force ? voice.start() : (voice.stop(), false);
  return voice.toggle();
}
if (micBtn) {
  if (!voice.isSupported()) {
    micBtn.disabled = true;
    micBtn.setAttribute('aria-pressed', 'false');
    micBtn.setAttribute('data-tip', UNSUPPORTED_VOICE_MSG);
    micBtn.setAttribute('title', UNSUPPORTED_VOICE_MSG);
  } else {
    micBtn.onclick = () => toggleVoice();
  }
}
if (voiceStopBtn) {
  voiceStopBtn.addEventListener('mousedown', (e) => e.preventDefault());
  voiceStopBtn.onclick = () => { stopVoice(); ta.focus({ preventScroll: true }); };
}
document.addEventListener('tlm:viewchange', (e) => { if (e.detail !== 'write') stopVoice(); });
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !e.defaultPrevented && voice.isListening()) {
    e.preventDefault();
    stopVoice();
  }
});
addEventListener('pagehide', () => stopVoice());
addEventListener('beforeunload', () => stopVoice());

$('ime-copy').onclick = copyDoc;
const dlBtn = $('ime-dl');
dlBtn.onclick = () => {
  if (!ta.value.trim()) { toast('Nothing to save'); return; }
  if (dlBtn.getAttribute('aria-expanded') === 'true') return closeMenu();
  openMenu(dlBtn, [
    { value: 'docx', label: 'Word (.docx)', icon: 'file' },
    { value: 'txt', label: 'Plain text (.txt)', icon: 'download' },
  ], {
    align: 'end',
    onPick: (fmt) => {
      if (fmt === 'docx') downloadDocx();
      else downloadDoc();
    },
  });
};
if ($('ime-print')) $('ime-print').onclick = printDoc;
const shareBtn = $('ime-share');
if (shareBtn) shareBtn.onclick = () => {
  if (!selOrAll().trim()) { toast('Nothing to share'); return; }
  if (shareBtn.getAttribute('aria-expanded') === 'true') return closeMenu();
  const items = [];
  if (typeof navigator.share === 'function') {
    items.push({ value: 'web', label: 'Share…', icon: 'share' }, { sep: true });
  }
  items.push(
    { value: 'whatsapp', label: 'WhatsApp', icon: 'send' },
    { value: 'email', label: 'Email', icon: 'share' },
  );
  openMenu(shareBtn, items, {
    align: 'end',
    onPick: (kind) => {
      if (kind === 'web') shareWeb();
      else if (kind === 'whatsapp') shareWhatsApp();
      else if (kind === 'email') shareEmail();
    },
  });
};
window.addEventListener('beforeprint', () => {
  if (ta.value) { invalidateMirror(); paintMirror(null); }
});
$('ime-undo').onclick = undo; $('ime-redo').onclick = redo;
$('ime-docs').onclick = openDocs; $('ime-count').onclick = openStats;
$('ime-tools').onclick = (e) => { const r = e.currentTarget.getBoundingClientRect(); openContext({ x: r.right - 244, y: r.bottom + 4, anchor: e.currentTarget, items: toolsItems() }); };
for (const b of document.querySelectorAll('.tools .icon-btn')) b.addEventListener('mousedown', (e) => e.preventDefault());

const C = (id, label, ic, run, kbd) => registerCommand({ id, label, icon: ic, run, kbd });
C('copy', 'Copy text', 'copy', copyDoc);
C('download-docx', 'Download Word (.docx)', 'file', downloadDocx);
C('download', 'Download text (.txt)', 'download', downloadDoc);
C('print', 'Print document', 'print', printDoc);
if (typeof navigator.share === 'function') C('share', 'Share document', 'share', shareWeb);
C('share-whatsapp', 'Share on WhatsApp', 'send', shareWhatsApp);
C('share-email', 'Share via Email', 'share', shareEmail);
C('clear', 'Clear editor', 'trash', clearDoc);
C('larger', 'Larger text', 'plus', () => bump(2)); C('smaller', 'Smaller text', 'minus', () => bump(-2));
C('typing', 'Toggle Nepali / English typing', 'keyboard', () => typing.set(S.typing === 'ne' ? 'en' : 'ne', true), [MOD, 'Space']);
C('voice', 'Voice typing', 'mic', () => { document.dispatchEvent(new CustomEvent('tlm:view', { detail: 'write' })); toggleVoice(); });
C('vkb', 'Toggle virtual keyboard', 'keyboard', () => { document.dispatchEvent(new CustomEvent('tlm:view', { detail: 'write' })); toggleVkb(); });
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
mountRecoveryBanner($('write-recovery'), {
  contextHint: 'Plain English typing and the offline Devanagari virtual keyboard still work.',
  action: {
    label: 'Open virtual keyboard',
    icon: 'keyboard',
    onClick: () => toggleVkb(true),
  },
});
syncEngineUi();
onStatus(() => {
  syncEngineUi();
  if (core.ready && core.status === 'ready') refresh();
});
whenReady(refresh);
onChange((p) => { if ('lang' in p || 'ctx' in p) refresh(); if ('fs' in p) applyFs(); });
export const focusEditor = () => ta.focus({ preventScroll: true });
export const refit = fit;
