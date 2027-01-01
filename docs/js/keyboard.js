// Non-blocking docked Devanagari virtual keyboard for Write mode.
import { h, icon } from './ui.js';
import {
  VKB_TABS,
  MATRA_STRIP,
  TRADITIONAL_LAYOUT,
  PHONETIC_LAYOUT,
  SYMBOLS_LAYOUT,
} from './keyboard-data.js';
import { createKeyboardController } from './keyboard-controller.js';

export function mountVirtualKeyboard(host, {
  onChar,
  onBackspace,
  onSpace,
  onEnter,
  onClose,
  onDeviceKeyboard,
  initialTab = 'traditional',
} = {}) {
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

  const matraEl = h('div', {
    class: 'vkb-matras',
    role: 'group',
    'aria-label': 'Matras and marks',
  });
  const matraWrapEl = h('div', { class: 'vkb-matras-wrap' }, matraEl);

  const rowsEl = h('div', {
    class: 'vkb-rows',
    role: 'tabpanel',
  });

  const shiftBtn = h('button', {
    type: 'button',
    class: 'vkb-act vkb-shift',
    'aria-pressed': 'false',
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

  const ctrl = createKeyboardController({
    data: { VKB_TABS, MATRA_STRIP, TRADITIONAL_LAYOUT, PHONETIC_LAYOUT, SYMBOLS_LAYOUT },
    elements: { tabsEl, matrasEl: matraEl, matraWrapEl, rowsEl, shiftBtn },
    classes: {
      tab: 'vkb-tab',
      active: 'on',
      matra: 'vkb-matra',
      row: 'vkb-row',
      narrow: 'narrow',
      key: 'vkb-key',
      dev: 'vkb-dev',
      hint: 'vkb-hint',
    },
    initialTab,
    rovingTabindex: true,
    mobileMediaQuery: '(max-width: 640px)',
    mobileCols: 6,
    onChar,
  });

  return {
    setTab: ctrl.setTab,
    setShift: ctrl.setShift,
    getState: ctrl.getState,
  };
}
