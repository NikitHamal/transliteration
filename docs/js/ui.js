// Custom UI primitives: menu, dialog, toast, segmented control, switch, select, recovery banner.
import { core, onStatus, retryModel, openEngineSettings } from './core.js';
export const h = (tag, props = {}, ...kids) => {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2).toLowerCase(), v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...kids.flat().filter((x) => x != null && x !== false));
  return el;
};
export const icon = (name, cls = 'ic') => {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('class', cls); s.setAttribute('aria-hidden', 'true');
  const u = document.createElementNS('http://www.w3.org/2000/svg', 'use'); u.setAttribute('href', '#i-' + name);
  s.append(u); return s;
};
const layer = () => document.getElementById('layer');
const FOCUSABLE = 'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex="-1"])';
const isFocusable = (el) => !!el && el.isConnected && typeof el.focus === 'function' && el.tabIndex >= 0;

export async function copyText(t) {
  try { await navigator.clipboard.writeText(t); return true; } catch {
    const a = h('textarea', { style: 'position:fixed;opacity:0;pointer-events:none' }); a.value = t; document.body.append(a); a.select();
    let ok = false; try { ok = document.execCommand('copy'); } catch { /* ignore */ } a.remove(); return ok;
  }
}
export function download(name, data, mime = 'text/plain;charset=utf-8') {
  const blob = data instanceof Blob ? data : new Blob([data], { type: mime });
  const a = h('a', { href: URL.createObjectURL(blob), download: name });
  document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(a.href), 2000);
}

/* ---- menu ---- */
let openMenuState = null;
export function closeMenu(restore = true) {
  const s = openMenuState; if (!s) return; openMenuState = null;
  s.off(); s.el.classList.add('out'); setTimeout(() => s.el.remove(), 150);
  if (s.scrim) { s.scrim.classList.remove('in'); setTimeout(() => s.scrim.remove(), 250); }
  s.anchor?.setAttribute?.('aria-expanded', 'false');
  if (restore && isFocusable(s.anchor)) s.anchor.focus({ preventScroll: true });
}
export function openMenu(anchor, items, { selected, onPick, align = 'start' } = {}) {
  closeMenu(false);
  const m = h('div', { class: 'menu', role: 'listbox', tabindex: '-1' });
  items.forEach((it) => {
    if (it.sep) return m.append(h('div', { class: 'msep' }));
    const on = it.value === selected;
    m.append(h('button', { type: 'button', role: 'option', class: 'mi' + (on ? ' on' : ''), 'aria-selected': String(on), onclick: () => { closeMenu(); onPick?.(it.value, it); } },
      it.icon ? icon(it.icon, 'ic mi-ic') : null, h('span', { class: 'ml' + (it.dev ? ' dev' : '') }, it.label), icon('tick', 'ic tk')));
  });
  layer().append(m);
  const ar = anchor.getBoundingClientRect(), mw = m.offsetWidth, mh = m.offsetHeight, vw = innerWidth, vh = innerHeight;
  let left = align === 'end' ? ar.right - mw : ar.left; left = Math.max(8, Math.min(left, vw - mw - 8));
  let top = ar.bottom + 6, oy = 'top';
  if (top + mh > vh - 8 && ar.top - 6 - mh > 8) { top = ar.top - 6 - mh; oy = 'bottom'; }
  top = Math.max(8, top);
  Object.assign(m.style, { left: left + 'px', top: top + 'px', transformOrigin: `${Math.max(0, ar.left + ar.width / 2 - left)}px ${oy}` });
  anchor.setAttribute?.('aria-expanded', 'true');
  const onDown = (e) => { if (!m.contains(e.target) && !anchor.contains?.(e.target)) closeMenu(false); };
  const onKey = (e) => {
    const its = [...m.querySelectorAll('.mi')], i = its.indexOf(document.activeElement);
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeMenu(); }
    else if (e.key === 'Tab') { e.preventDefault(); closeMenu(); }
    else if (!its.length) return;
    else if (e.key === 'ArrowDown') { e.preventDefault(); its[(i + 1) % its.length]?.focus(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); its[(i - 1 + its.length) % its.length]?.focus(); }
    else if (e.key === 'Home') { e.preventDefault(); its[0]?.focus(); }
    else if (e.key === 'End') { e.preventDefault(); its[its.length - 1]?.focus(); }
  };
  const close = (e) => { if (e?.type === 'scroll' && m.contains(e.target)) return; closeMenu(false); };
  document.addEventListener('pointerdown', onDown, true); document.addEventListener('keydown', onKey, true);
  addEventListener('resize', close); addEventListener('scroll', close, true);
  openMenuState = { el: m, anchor, off: () => { document.removeEventListener('pointerdown', onDown, true); document.removeEventListener('keydown', onKey, true); removeEventListener('resize', close); removeEventListener('scroll', close, true); } };
  (m.querySelector('.mi.on') || m.querySelector('.mi'))?.focus({ preventScroll: true });
  return closeMenu;
}

/* ---- dialog ---- */
let dlg = null;
export function closeDialog() { dlg?.close(); }
export function openDialog({ title, body, cls = '', onClose, focus } = {}) {
  closeDialog(); closeMenu(false);
  const prev = document.activeElement;
  const appEl = document.querySelector('.app');
  const scrim = h('div', { class: 'scrim' });
  const sheet = h('div', { class: 'sheet ' + cls, role: 'dialog', 'aria-modal': 'true', 'aria-label': title || 'Dialog', tabindex: '-1' },
    title ? h('div', { class: 'sheet-h' }, h('h2', {}, title), h('button', { class: 'icon-btn', type: 'button', 'aria-label': 'Close', onclick: () => close() }, icon('x'))) : null,
    body);
  if (appEl) appEl.inert = true;
  layer().append(scrim, sheet);
  const scrollBody = body?.classList?.contains('sheet-b') ? body : sheet.querySelector('.sheet-b');
  let ro = null, mo = null;
  const syncScrollCue = () => {
    if (!scrollBody) return;
    const canDown = scrollBody.scrollHeight - scrollBody.clientHeight - scrollBody.scrollTop > 2;
    sheet.classList.toggle('has-scroll-cue', canDown);
    scrollBody.classList.toggle('can-scroll-down', canDown);
  };
  if (scrollBody) {
    scrollBody.addEventListener('scroll', syncScrollCue, { passive: true });
    addEventListener('resize', syncScrollCue);
    if (typeof ResizeObserver !== 'undefined') {
      ro = new ResizeObserver(syncScrollCue);
      ro.observe(scrollBody);
      ro.observe(sheet);
    }
    if (typeof MutationObserver !== 'undefined') {
      mo = new MutationObserver(syncScrollCue);
      mo.observe(scrollBody, { subtree: true, childList: true, attributes: true, attributeFilter: ['hidden', 'aria-expanded'] });
    }
  }
  let closed = false;
  function close() {
    if (closed) return; closed = true; dlg = null; closeMenu(false); document.removeEventListener('keydown', onKey, true);
    if (scrollBody) {
      scrollBody.removeEventListener('scroll', syncScrollCue);
      removeEventListener('resize', syncScrollCue);
      ro?.disconnect();
      mo?.disconnect();
    }
    if (appEl) appEl.inert = false;
    scrim.classList.remove('in'); sheet.classList.remove('in');
    setTimeout(() => { scrim.remove(); sheet.remove(); }, 320);
    onClose?.(); if (prev?.focus) prev.focus({ preventScroll: true });
  }
  function onKey(e) {
    if (e.key === 'Escape') { if (openMenuState) return; e.preventDefault(); e.stopPropagation(); close(); return; }
    if (e.key === 'Tab') {
      if (openMenuState) return;
      const f = [...sheet.querySelectorAll(FOCUSABLE)].filter((x) => x.offsetParent !== null);
      if (!f.length) { e.preventDefault(); sheet.focus(); return; }
      const first = f[0], last = f[f.length - 1], cur = document.activeElement;
      if (!sheet.contains(cur) || cur === sheet) { e.preventDefault(); (e.shiftKey ? last : first).focus(); }
      else if (e.shiftKey && cur === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && cur === last) { e.preventDefault(); first.focus(); }
    }
  }
  scrim.addEventListener('pointerdown', () => close());
  document.addEventListener('keydown', onKey, true);
  requestAnimationFrame(() => {
    scrim.classList.add('in'); sheet.classList.add('in');
    syncScrollCue();
    (focus ? sheet.querySelector(focus) : sheet.querySelector('input,textarea,.sw-row:not([disabled]),button:not([disabled])'))?.focus({ preventScroll: true });
  });
  dlg = { close, sheet, syncScrollCue };
  return dlg;
}

/* ---- toast ---- */
let toastEl = null, toastT = 0;
export function toast(msg, { action, onAction, ms = 3200 } = {}) {
  toastEl?.remove(); clearTimeout(toastT);
  const el = h('div', { class: 'toast', role: 'status' }, h('span', {}, msg),
    action ? h('button', { class: 'btn text', type: 'button', onclick: () => { onAction?.(); hide(); } }, action) : null);
  const hide = () => { el.classList.remove('in'); setTimeout(() => el.remove(), 400); };
  layer().append(el); toastEl = el; requestAnimationFrame(() => el.classList.add('in')); toastT = setTimeout(hide, ms);
}

/* ---- segmented control ---- */
export function seg(host, items, value, onChange) {
  host.style.setProperty('--n', items.length); host.setAttribute('role', 'radiogroup');
  const thumb = h('span', { class: 'thumb' });
  host.replaceChildren(thumb);
  const btns = items.map((it, idx) => {
    const b = h('button', {
      type: 'button',
      role: 'radio',
      'data-v': it.value,
      'aria-label': it.ariaLabel || null,
      onclick: () => api.set(it.value, true),
      onkeydown: (e) => {
        let next = -1;
        if (e.key === 'ArrowRight' || e.key === 'ArrowDown') next = (idx + 1) % btns.length;
        else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') next = (idx - 1 + btns.length) % btns.length;
        else if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = btns.length - 1;
        if (next >= 0) {
          e.preventDefault();
          api.set(items[next].value, true);
          btns[next].focus();
        }
      },
    }, it.icon ? icon(it.icon) : null, h('span', {}, it.label));
    host.append(b);
    return b;
  });
  const api = {
    value,
    set(v, emit) {
      api.value = v;
      const i = items.findIndex((x) => x.value === v);
      const focusIdx = i >= 0 ? i : 0;
      thumb.hidden = i < 0;
      if (i >= 0) host.style.setProperty('--i', i);
      btns.forEach((b, j) => {
        b.setAttribute('aria-checked', String(j === i));
        b.setAttribute('tabindex', j === focusIdx ? '0' : '-1');
      });
      if (i >= 0 && host.scrollWidth > host.clientWidth) {
        const b = btns[i];
        const pad = 12;
        const left = b.offsetLeft - pad;
        const right = b.offsetLeft + b.offsetWidth + pad;
        const behavior = matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth';
        if (left < host.scrollLeft) {
          host.scrollTo({ left: Math.max(0, left), behavior });
        } else if (right > host.scrollLeft + host.clientWidth) {
          host.scrollTo({ left: right - host.clientWidth, behavior });
        }
      }
      if (emit) onChange?.(v);
    },
  };
  api.set(value); return api;
}

/* ---- tabs ---- */
let tabUid = 0;
export function tabs(host, panel, items, value, onChange, { idPrefix = 'tab', label } = {}) {
  const uid = ++tabUid;
  const panelId = panel.id || `${idPrefix}-panel-${uid}`;
  host.style.setProperty('--n', items.length);
  host.setAttribute('role', 'tablist');
  if (label) host.setAttribute('aria-label', label);
  panel.setAttribute('role', 'tabpanel');
  panel.id = panelId;
  const thumb = h('span', { class: 'thumb' });
  host.replaceChildren(thumb);
  const btns = items.map((it, idx) => {
    const id = `${idPrefix}-${uid}-${it.value}`;
    const b = h('button', {
      type: 'button',
      role: 'tab',
      id,
      'data-v': it.value,
      'aria-controls': panelId,
      'aria-label': it.ariaLabel || null,
      onclick: () => api.set(it.value, true),
      onkeydown: (e) => {
        let next = -1;
        if (e.key === 'ArrowRight') next = (idx + 1) % btns.length;
        else if (e.key === 'ArrowLeft') next = (idx - 1 + btns.length) % btns.length;
        else if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = btns.length - 1;
        if (next >= 0) {
          e.preventDefault();
          api.set(items[next].value, true);
          btns[next].focus();
        }
      },
    }, it.icon ? icon(it.icon) : null, h('span', {}, it.label));
    host.append(b);
    return b;
  });
  const api = {
    value,
    set(v, emit) {
      api.value = v;
      const i = items.findIndex((x) => x.value === v);
      const activeIdx = i >= 0 ? i : 0;
      thumb.hidden = i < 0;
      if (i >= 0) host.style.setProperty('--i', i);
      btns.forEach((b, j) => {
        b.setAttribute('aria-selected', String(j === i));
        b.setAttribute('tabindex', j === activeIdx ? '0' : '-1');
      });
      if (btns[activeIdx]) panel.setAttribute('aria-labelledby', btns[activeIdx].id);
      if (emit) onChange?.(v);
    },
  };
  api.set(value); return api;
}

/* ---- switch row ---- */
export function switchRow(label, value, onChange, { subtitle = '', disabled = false, disabledReason = '' } = {}) {
  const labelEl = h('span', { class: 'sw-label' }, label);
  const subEl = h('span', { class: 'sw-sub' });
  const copyEl = h('span', { class: 'sw-copy' }, labelEl, subEl);
  const b = h('button', { type: 'button', role: 'switch', class: 'sw-row', 'aria-checked': String(!!value) }, copyEl, h('span', { class: 'sw' }, h('span', { class: 'sw-t' })));

  let isDisabled = !!disabled;
  let currentReason = disabledReason;

  const syncSub = () => {
    const text = isDisabled && currentReason ? currentReason : subtitle;
    subEl.textContent = text;
    subEl.hidden = !text;
    subEl.classList.toggle('is-note', Boolean(isDisabled && currentReason));
  };

  b.setChecked = (v) => {
    b.setAttribute('aria-checked', String(!!v));
  };

  b.setDisabled = (nextDisabled, reason = currentReason) => {
    isDisabled = !!nextDisabled;
    currentReason = reason || '';
    b.disabled = isDisabled;
    if (isDisabled) b.setAttribute('aria-disabled', 'true');
    else b.removeAttribute('aria-disabled');
    b.classList.toggle('is-disabled', isDisabled);
    syncSub();
  };

  b.onclick = () => {
    if (isDisabled) return;
    const v = b.getAttribute('aria-checked') !== 'true';
    b.setAttribute('aria-checked', String(v));
    onChange?.(v);
  };

  b.setDisabled(isDisabled, currentReason);
  return b;
}

/* ---- custom select (chip button that opens a menu) ---- */
export function select(host, { items, value, ic, label, onChange, placeholder = '' }) {
  const lab = h('span', { class: 'sel-l' });
  const b = h('button', { type: 'button', class: 'chip-btn', 'aria-haspopup': 'listbox', 'aria-expanded': 'false' }, ic ? icon(ic) : null, lab, icon('chev', 'ic chev'));
  const api = {
    value,
    set(v) {
      api.value = v;
      const cur = items.find((x) => x.value === v)?.label ?? placeholder;
      lab.textContent = cur;
      if (label) b.setAttribute('aria-label', cur && cur !== placeholder ? `${label}: ${cur}` : label);
    },
  };
  b.onclick = () => { if (b.getAttribute('aria-expanded') === 'true') return closeMenu(); openMenu(b, items, { selected: api.value, align: 'end', onPick: (v) => { api.set(v); onChange?.(v); } }); };
  api.set(value); host.replaceChildren(b); return api;
}

/* ---- context menu: chips row, grouped items, drill-in submenus, bottom sheet on small screens ---- */
export function openContext({ x = 0, y = 0, header, chips, items, anchor = null, onClose } = {}) {
  closeMenu(false);
  const small = matchMedia('(max-width: 600px)').matches;
  const m = h('div', { class: 'menu ctx' + (small ? ' sheetlike' : ''), role: 'menu', tabindex: '-1' });
  const body = h('div', { class: 'ctx-body' });
  const prev = document.activeElement;
  let scrim = null, stack = [], handle = null;
  const act = (fn) => () => { closeMenu(false); if (prev?.focus && prev !== document.body) prev.focus({ preventScroll: true }); setTimeout(() => fn?.(), 0); };
  const row = (it) => {
    if (it.sep) return h('div', { class: 'msep' });
    if (it.title) return h('div', { class: 'mgroup' }, it.title);
    const b = h('button', { type: 'button', role: 'menuitem', class: 'mi' + (it.danger ? ' danger' : '') + (it.sub ? ' has-sub' : '') + (it.unavailable ? ' unavailable' : ''), disabled: it.disabled || null, 'aria-disabled': it.unavailable ? 'true' : null,
      onclick: () => { if (it.sub) drill(it); else act(it.run)(); } },
    it.icon ? icon(it.icon, 'ic mi-ic') : null, h('span', { class: 'ml' }, it.label),
    it.kbd ? h('span', { class: 'keys' }, it.kbd.map((k) => h('kbd', {}, k))) : null, it.sub ? icon('chev', 'ic go') : null);
    return b;
  };
  const chipRow = (list, label) => {
    const wrap = h('div', { class: 'cx-wrap' });
    if (label) wrap.append(h('div', { class: 'mgroup' }, label));
    const rowEl = h('div', { class: 'cx-row' });
    if (list === 'loading') for (let i = 0; i < 4; i++) rowEl.append(h('span', { class: 'cx sk', style: `--k:${i}` }));
    else list.forEach((c, i) => rowEl.append(h('button', { type: 'button', class: 'cx' + (c.on ? ' on' : '') + (c.rom ? ' rom' : ''), style: `--k:${i}`, role: 'menuitem', onclick: act(c.run) }, c.label)));
    wrap.append(rowEl); return wrap;
  };
  const draw = (level) => {
    body.replaceChildren();
    if (level) {
      body.append(h('button', { type: 'button', class: 'mi back', onclick: () => { stack.pop(); draw(stack[stack.length - 1]); } }, icon('chev', 'ic mi-ic goback'), h('span', { class: 'ml' }, level.label)), h('div', { class: 'msep' }));
      level.sub.forEach((it) => body.append(row(it)));
    } else {
      if (header) body.append(header);
      if (chips) { body.append(chipRow(chips)); }
      items.forEach((it) => body.append(row(it)));
    }
    body.classList.remove('swap'); void body.offsetWidth; body.classList.add('swap');
    m.querySelector('.mi:not([disabled])')?.focus({ preventScroll: true });
  };
  const drill = (it) => { stack.push(it); draw(it); };
  m.append(body); draw();
  if (small) { scrim = h('div', { class: 'scrim in', onpointerdown: () => closeMenu(false) }); layer().append(scrim); }
  layer().append(m);
  if (!small) {
    const mw = m.offsetWidth, mh = m.offsetHeight, vw = innerWidth, vh = innerHeight;
    const left = Math.max(8, Math.min(x, vw - mw - 8)); let top = y + 4, oy = 'top';
    if (top + mh > vh - 8) { top = Math.max(8, y - mh - 4); oy = 'bottom'; }
    Object.assign(m.style, { left: left + 'px', top: top + 'px', transformOrigin: `${Math.min(mw, Math.max(0, x - left))}px ${oy}` });
  }
  const onDown = (e) => { if (!m.contains(e.target)) closeMenu(false); };
  const onKey = (e) => {
    const its = [...m.querySelectorAll('.mi:not([disabled]),.cx')], i = its.indexOf(document.activeElement);
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeMenu(); }
    else if (e.key === 'Tab') { e.preventDefault(); closeMenu(); }
    else if (!its.length) return;
    else if (e.key === 'ArrowDown' || e.key === 'ArrowRight') { e.preventDefault(); its[(i + 1) % its.length]?.focus(); }
    else if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') { e.preventDefault(); its[(i - 1 + its.length) % its.length]?.focus(); }
  };
  const close = (e) => { if (e?.type === 'scroll' && m.contains(e.target)) return; closeMenu(false); };
  document.addEventListener('pointerdown', onDown, true); document.addEventListener('keydown', onKey, true);
  addEventListener('resize', close); addEventListener('blur', close); addEventListener('scroll', close, true);
  const restoreAnchor = anchor || (prev && prev !== document.body && isFocusable(prev) ? prev : null);
  openMenuState = { el: m, anchor: restoreAnchor, scrim, off: () => { document.removeEventListener('pointerdown', onDown, true); document.removeEventListener('keydown', onKey, true); removeEventListener('resize', close); removeEventListener('blur', close); removeEventListener('scroll', close, true); onClose?.(); } };
  handle = { setChips(list) { if (openMenuState?.el !== m || stack.length) return; const old = body.querySelector('.cx-wrap'); const next = chipRow(list); if (old) old.replaceWith(next); else body.insertBefore(next, body.children[header ? 1 : 0] || null); } };
  return handle;
}

/* ---- inline model load recovery banner ---- */
export function mountRecoveryBanner(host, { contextHint = '', action = null } = {}) {
  if (!host) return () => {};
  const view = host.closest('.view');
  const render = () => {
    const viewActive = !view || view.classList.contains('on');
    if (core.status !== 'error' || !core.error || !viewActive) {
      host.hidden = true;
      host.replaceChildren();
      return;
    }
    const err = core.error;
    const subText = [err.cause || err.message, contextHint].filter(Boolean).join(' ');
    const detailsEl = h('div', { class: 'recovery-details', hidden: true },
      h('code', {}, err.detail || err.message || 'Unknown error'));
    const detailsBtn = h('button', {
      type: 'button',
      class: 'btn sm recovery-details-btn',
      'aria-expanded': 'false',
      onclick: () => {
        const open = detailsEl.hidden;
        detailsEl.hidden = !open;
        detailsBtn.setAttribute('aria-expanded', String(open));
      },
    }, 'Details');
    const actionBtn = action && action.label && typeof action.onClick === 'function'
      ? h('button', {
        type: 'button',
        class: `btn sm ${action.className || 'tonal'} recovery-action`,
        onclick: () => action.onClick(),
      }, action.icon ? icon(action.icon) : null, action.label)
      : null;

    const banner = h('div', { class: 'recovery-banner', role: 'alert' },
      h('div', { class: 'recovery-main' },
        h('div', { class: 'recovery-info' },
          icon('alert', 'ic recovery-ic'),
          h('div', { class: 'recovery-copy' },
            h('p', { class: 'recovery-title' }, err.title || 'Nepali model could not load'),
            h('p', { class: 'recovery-sub' }, subText))),
        h('div', { class: 'recovery-actions' },
          h('button', { type: 'button', class: 'btn filled sm', onclick: () => retryModel() }, 'Retry'),
          actionBtn,
          h('button', { type: 'button', class: 'btn sm recovery-switch', onclick: () => openEngineSettings() }, 'Switch model'),
          detailsBtn)),
      detailsEl);

    host.replaceChildren(banner);
    host.hidden = false;
  };
  render();
  const offStatus = onStatus(render);
  document.addEventListener('tlm:viewchange', render);
  return () => {
    offStatus();
    document.removeEventListener('tlm:viewchange', render);
  };
}
