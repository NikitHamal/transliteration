// Non-blocking docked Devanagari virtual keyboard for Write mode.
import { h } from './ui.js';
import {
  VKB_TABS,
  MATRA_STRIP,
  TRADITIONAL_LAYOUT,
  PHONETIC_LAYOUT,
  SYMBOLS_LAYOUT,
} from './keyboard-data.js';

export function mountVirtualKeyboard(host, {
  onChar,
  onBackspace,
  onSpace,
  onEnter,
  onClose,
  initialTab = 'traditional',
} = {}) {
  let tab = VKB_TABS.some((t) => t.id === initialTab) ? initialTab : 'traditional';
  let shift = false;

  // Prevent any click inside the virtual keyboard from stealing focus or moving the editor caret.
  host.addEventListener('mousedown', (e) => e.preventDefault());

  const tabsEl = h('div', { class: 'vkb-tabs', role: 'tablist', 'aria-label': 'Keyboard layout' });
  const tabBtns = VKB_TABS.map((t) => {
    const b = h('button', {
      type: 'button',
      role: 'tab',
      tabindex: '-1',
      class: 'vkb-tab',
      'data-tab': t.id,
      'aria-selected': String(t.id === tab),
      onclick: () => setTab(t.id),
    }, t.label);
    tabsEl.append(b);
    return b;
  });

  const closeBtn = h('button', {
    type: 'button',
    tabindex: '-1',
    class: 'vkb-close',
    'aria-label': 'Close virtual keyboard',
    title: 'Close virtual keyboard',
    onclick: () => onClose?.(),
  }, '×');

  const headEl = h('div', { class: 'vkb-head' }, tabsEl, closeBtn);

  const matraEl = h('div', { class: 'vkb-matras', role: 'group', 'aria-label': 'Matras and marks' },
    MATRA_STRIP.map((m) => h('button', {
      type: 'button',
      tabindex: '-1',
      class: 'vkb-matra',
      'data-dev': m.dev,
      title: m.label,
      'aria-label': m.label,
      onclick: () => onChar?.(m.dev),
    }, m.dev)));

  const rowsEl = h('div', { class: 'vkb-rows', role: 'tabpanel' });

  const shiftBtn = h('button', {
    type: 'button',
    tabindex: '-1',
    class: 'vkb-act vkb-shift',
    'aria-pressed': 'false',
    onclick: () => setShift(!shift),
  }, 'Shift');

  const spaceBtn = h('button', {
    type: 'button',
    tabindex: '-1',
    class: 'vkb-act vkb-space',
    onclick: () => onSpace?.(),
  }, 'Space');

  const bkspBtn = h('button', {
    type: 'button',
    tabindex: '-1',
    class: 'vkb-act vkb-bksp',
    'aria-label': 'Backspace',
    onclick: () => onBackspace?.(),
  }, 'Backspace');

  const enterBtn = h('button', {
    type: 'button',
    tabindex: '-1',
    class: 'vkb-act vkb-enter',
    onclick: () => onEnter?.(),
  }, 'Enter');

  const actionsEl = h('div', { class: 'vkb-actions' }, shiftBtn, spaceBtn, bkspBtn, enterBtn);

  host.replaceChildren(headEl, matraEl, rowsEl, actionsEl);

  function getRows() {
    if (tab === 'traditional') return shift ? TRADITIONAL_LAYOUT.shift : TRADITIONAL_LAYOUT.base;
    if (tab === 'phonetic') return PHONETIC_LAYOUT;
    return SYMBOLS_LAYOUT;
  }

  function render() {
    tabBtns.forEach((b) => {
      const on = b.dataset.tab === tab;
      b.classList.toggle('on', on);
      b.setAttribute('aria-selected', String(on));
    });
    const isTrad = tab === 'traditional';
    matraEl.hidden = tab === 'symbols';
    shiftBtn.hidden = !isTrad;
    shiftBtn.classList.toggle('on', isTrad && shift);
    shiftBtn.setAttribute('aria-pressed', String(isTrad && shift));

    const rows = getRows();
    rowsEl.replaceChildren(...rows.map((row) => {
      const isNarrow = isTrad && row.length === 7;
      return h('div', {
        class: 'vkb-row' + (isNarrow ? ' narrow' : ''),
        style: `--cols:${row.length}`,
      }, row.map((k) => h('button', {
        type: 'button',
        tabindex: '-1',
        class: 'vkb-key',
        'data-dev': k.dev,
        title: k.hint ? `${k.dev} (${k.hint})` : k.dev,
        onclick: () => onChar?.(k.dev),
      },
      h('span', { class: 'vkb-dev' }, k.dev),
      k.hint ? h('span', { class: 'vkb-hint' }, k.hint) : null)));
    }));
  }

  function setTab(nextTab) {
    if (!VKB_TABS.some((t) => t.id === nextTab)) return;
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
