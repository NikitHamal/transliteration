// Non-blocking docked Devanagari virtual keyboard for Write mode.
import { h, icon } from './ui.js';
import {
  VKB_TABS,
  MATRA_STRIP,
  TRADITIONAL_LAYOUT,
  PHONETIC_LAYOUT,
  SYMBOLS_LAYOUT,
} from './keyboard-data.js';

let vkbUid = 0;

export function mountVirtualKeyboard(host, {
  onChar,
  onBackspace,
  onSpace,
  onEnter,
  onClose,
  onDeviceKeyboard,
  initialTab = 'traditional',
} = {}) {
  const uid = ++vkbUid;
  const panelId = `vkb-panel-${uid}`;
  let tab = VKB_TABS.some((t) => t.id === initialTab) ? initialTab : 'traditional';
  let shift = false;
  let matraIdx = 0;
  let keyIdx = 0;
  let keyBtns = [];
  let rowLengths = [];

  // Prevent mouse clicks inside the virtual keyboard from stealing desktop editor focus,
  // while keeping keyboard Tab focus working normally.
  host.addEventListener('mousedown', (e) => e.preventDefault());
  host.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onClose?.({ restoreFocus: true });
    }
  });

  const tabsEl = h('div', { class: 'vkb-tabs', role: 'tablist', 'aria-label': 'Keyboard layout' });
  const tabBtns = VKB_TABS.map((t, idx) => {
    const id = `vkb-tab-${uid}-${t.id}`;
    const b = h('button', {
      type: 'button',
      role: 'tab',
      id,
      class: 'vkb-tab',
      'data-tab': t.id,
      'aria-controls': panelId,
      'aria-selected': String(t.id === tab),
      tabindex: t.id === tab ? '0' : '-1',
      title: t.label,
      onclick: () => setTab(t.id),
      onkeydown: (e) => {
        let next = -1;
        if (e.key === 'ArrowRight') next = (idx + 1) % tabBtns.length;
        else if (e.key === 'ArrowLeft') next = (idx - 1 + tabBtns.length) % tabBtns.length;
        else if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = tabBtns.length - 1;
        if (next >= 0) {
          e.preventDefault();
          setTab(VKB_TABS[next].id);
          tabBtns[next].focus();
        }
      },
    }, t.label);
    tabsEl.append(b);
    return b;
  });

  const deviceBtn = h('button', {
    type: 'button',
    class: 'vkb-device',
    'aria-label': 'Use device keyboard',
    title: 'Use device keyboard',
    onclick: () => onDeviceKeyboard?.(),
  }, icon('keyboard', 'ic vkb-device-ic'), h('span', {}, 'Device'));

  const closeBtn = h('button', {
    type: 'button',
    class: 'vkb-close',
    'aria-label': 'Close virtual keyboard',
    title: 'Close virtual keyboard',
    onclick: (e) => onClose?.({ restoreFocus: e?.detail === 0 }),
  }, '×');

  const headActionsEl = h('div', { class: 'vkb-head-actions' }, deviceBtn, closeBtn);
  const headEl = h('div', { class: 'vkb-head' }, tabsEl, headActionsEl);

  const matraBtns = MATRA_STRIP.map((m, idx) => h('button', {
    type: 'button',
    tabindex: idx === matraIdx ? '0' : '-1',
    class: 'vkb-matra',
    'data-dev': m.dev,
    title: m.label,
    'aria-label': m.label,
    onfocus: () => setRoving(matraBtns, idx, (i) => { matraIdx = i; }),
    onclick: (e) => onChar?.(m.dev, { keyboard: e?.detail === 0 }),
  }, m.dev));

  const matraEl = h('div', {
    class: 'vkb-matras',
    role: 'group',
    'aria-label': 'Matras and marks',
    onkeydown: (e) => {
      const idx = matraBtns.indexOf(e.target);
      if (idx < 0) return;
      let next = -1;
      if (e.key === 'ArrowRight') next = (idx + 1) % matraBtns.length;
      else if (e.key === 'ArrowLeft') next = (idx - 1 + matraBtns.length) % matraBtns.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = matraBtns.length - 1;
      if (next >= 0) {
        e.preventDefault();
        setRoving(matraBtns, next, (i) => { matraIdx = i; });
        matraBtns[next].focus();
      }
    },
  }, matraBtns);
  const matraWrapEl = h('div', { class: 'vkb-matras-wrap' }, matraEl);

  const rowsEl = h('div', {
    class: 'vkb-rows',
    id: panelId,
    role: 'tabpanel',
    onkeydown: (e) => {
      const idx = keyBtns.indexOf(e.target);
      if (idx < 0 || !keyBtns.length) return;
      let next = -1;
      if (e.key === 'ArrowRight') next = (idx + 1) % keyBtns.length;
      else if (e.key === 'ArrowLeft') next = (idx - 1 + keyBtns.length) % keyBtns.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = keyBtns.length - 1;
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        const dir = e.key === 'ArrowDown' ? 1 : -1;
        const isMobile = typeof matchMedia === 'function' && matchMedia('(max-width: 640px)').matches;
        if (isMobile) {
          next = Math.max(0, Math.min(keyBtns.length - 1, idx + dir * 6));
        } else {
          let r = 0, offset = idx;
          while (r < rowLengths.length && offset >= rowLengths[r]) { offset -= rowLengths[r]; r++; }
          const nr = r + dir;
          if (nr >= 0 && nr < rowLengths.length) {
            let base = 0;
            for (let k = 0; k < nr; k++) base += rowLengths[k];
            next = base + Math.min(offset, rowLengths[nr] - 1);
          }
        }
      }
      if (next >= 0 && next !== idx) {
        e.preventDefault();
        setRoving(keyBtns, next, (i) => { keyIdx = i; });
        keyBtns[next].focus();
      }
    },
  });

  const shiftBtn = h('button', {
    type: 'button',
    class: 'vkb-act vkb-shift',
    'aria-pressed': 'false',
    onclick: () => setShift(!shift),
  }, 'Shift');

  const spaceBtn = h('button', {
    type: 'button',
    class: 'vkb-act vkb-space',
    onclick: (e) => onSpace?.({ keyboard: e?.detail === 0 }),
  }, 'Space');

  const bkspBtn = h('button', {
    type: 'button',
    class: 'vkb-act vkb-bksp',
    'aria-label': 'Backspace',
    onclick: (e) => onBackspace?.({ keyboard: e?.detail === 0 }),
  }, 'Backspace');

  const enterBtn = h('button', {
    type: 'button',
    class: 'vkb-act vkb-enter',
    onclick: (e) => onEnter?.({ keyboard: e?.detail === 0 }),
  }, 'Enter');

  const actionsEl = h('div', { class: 'vkb-actions' }, shiftBtn, spaceBtn, bkspBtn, enterBtn);

  host.replaceChildren(headEl, matraWrapEl, rowsEl, actionsEl);

  function setRoving(list, nextIdx, assign) {
    assign(nextIdx);
    list.forEach((b, i) => b.setAttribute('tabindex', i === nextIdx ? '0' : '-1'));
  }

  function getRows() {
    if (tab === 'traditional') return shift ? TRADITIONAL_LAYOUT.shift : TRADITIONAL_LAYOUT.base;
    if (tab === 'phonetic') return PHONETIC_LAYOUT;
    return SYMBOLS_LAYOUT;
  }

  function render() {
    let activeTabBtn = tabBtns[0];
    tabBtns.forEach((b) => {
      const on = b.dataset.tab === tab;
      b.classList.toggle('on', on);
      b.setAttribute('aria-selected', String(on));
      b.setAttribute('tabindex', on ? '0' : '-1');
      if (on) activeTabBtn = b;
    });
    if (activeTabBtn) rowsEl.setAttribute('aria-labelledby', activeTabBtn.id);

    const isTrad = tab === 'traditional';
    matraWrapEl.hidden = tab === 'symbols';
    shiftBtn.hidden = !isTrad;
    shiftBtn.classList.toggle('on', isTrad && shift);
    shiftBtn.setAttribute('aria-pressed', String(isTrad && shift));

    const rows = getRows();
    rowLengths = rows.map((r) => r.length);
    const totalKeys = rowLengths.reduce((a, b) => a + b, 0);
    if (keyIdx >= totalKeys) keyIdx = 0;

    keyBtns = [];
    let flatIdx = 0;
    rowsEl.replaceChildren(...rows.map((row) => {
      const isNarrow = isTrad && row.length === 7;
      return h('div', {
        class: 'vkb-row' + (isNarrow ? ' narrow' : ''),
        style: `--cols:${row.length}`,
      }, row.map((k) => {
        const myIdx = flatIdx++;
        const ariaLabel = k.ariaLabel || (k.hint ? `${k.dev} (${k.hint})` : k.dev);
        const btn = h('button', {
          type: 'button',
          tabindex: myIdx === keyIdx ? '0' : '-1',
          class: 'vkb-key',
          'data-dev': k.dev,
          'aria-label': ariaLabel,
          title: k.ariaLabel ? `${k.dev} — ${k.ariaLabel}` : (k.hint ? `${k.dev} (${k.hint})` : k.dev),
          onfocus: () => setRoving(keyBtns, myIdx, (i) => { keyIdx = i; }),
          onclick: (e) => onChar?.(k.dev, { keyboard: e?.detail === 0 }),
        },
        h('span', { class: 'vkb-dev', 'aria-hidden': 'true' }, k.dev),
        k.hint ? h('span', { class: 'vkb-hint', 'aria-hidden': 'true' }, k.hint) : null);
        keyBtns.push(btn);
        return btn;
      }));
    }));
  }

  function setTab(nextTab) {
    if (!VKB_TABS.some((t) => t.id === nextTab)) return;
    if (tab !== nextTab) keyIdx = 0;
    tab = nextTab;
    render();
  }

  function setShift(nextShift) {
    shift = !!nextShift;
    render();
  }

  render();

  return {
    setTab,
    setShift,
    getState: () => ({ tab, shift }),
  };
}
