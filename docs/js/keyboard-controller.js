// Shared Devanagari virtual keyboard controller (zero dependencies).
// Single source of truth for docs/ (ES module) and extension/engine/keyboard-controller.js (IIFE via scripts/build_package.mjs).

let vkbControllerUid = 0;

export function keyAriaLabel(k) {
  return k.ariaLabel || (k.hint ? `${k.dev} (${k.hint})` : k.dev);
}

export function keyTitle(k) {
  return k.ariaLabel ? `${k.dev} — ${k.ariaLabel}` : (k.hint ? `${k.dev} (${k.hint})` : k.dev);
}

function setChildren(parent, nodes) {
  if (typeof parent.replaceChildren === 'function') {
    parent.replaceChildren(...nodes);
  } else {
    parent.textContent = '';
    parent.append(...nodes);
  }
}

export function createKeyboardController({
  data = globalThis.__tlmKeyboardData,
  elements = {},
  classes = {},
  idPrefix = 'vkb',
  initialTab = 'traditional',
  initialShift = false,
  rovingTabindex = true,
  inactiveTabIndex = -1,
  mobileMediaQuery = '(max-width: 640px)',
  mobileCols = 6,
  onChar,
  onTabChange,
  onShiftChange,
  onRender,
} = {}) {
  if (!data) throw new Error('keyboard-controller requires keyboard data');
  const {
    VKB_TABS,
    MATRA_STRIP,
    TRADITIONAL_LAYOUT,
    PHONETIC_LAYOUT,
    SYMBOLS_LAYOUT,
  } = data;

  const {
    tabsEl,
    matrasEl,
    matraWrapEl = matrasEl,
    rowsEl,
    shiftBtn,
  } = elements;

  const cls = {
    tab: classes.tab || 'vkb-tab',
    active: classes.active || 'on',
    matra: classes.matra || 'vkb-matra',
    row: classes.row || 'vkb-row',
    narrow: classes.narrow || 'narrow',
    key: classes.key || 'vkb-key',
    dev: classes.dev || 'vkb-dev',
    hint: classes.hint || 'vkb-hint',
  };

  const uid = ++vkbControllerUid;
  const panelId = `${idPrefix}-panel-${uid}`;
  const isValidTab = (t) => typeof t === 'string' && VKB_TABS.some((item) => item.id === t);
  let tab = isValidTab(initialTab) ? initialTab : (VKB_TABS[0] ? VKB_TABS[0].id : 'traditional');
  let shift = !!initialShift;
  let matraIdx = 0;
  let keyIdx = 0;
  let keyBtns = [];
  let rowLengths = [];

  const rovingTabValue = (isCurrent) => (rovingTabindex && isCurrent ? '0' : String(inactiveTabIndex));

  function setRoving(list, nextIdx, assign) {
    assign(nextIdx);
    if (!rovingTabindex) return;
    list.forEach((b, i) => b.setAttribute('tabindex', i === nextIdx ? '0' : String(inactiveTabIndex)));
  }

  function makeEl(tag, className) {
    const el = document.createElement(tag);
    if (className) el.className = className;
    return el;
  }

  if (tabsEl) {
    if (!tabsEl.getAttribute('role')) tabsEl.setAttribute('role', 'tablist');
    if (!tabsEl.getAttribute('aria-label')) tabsEl.setAttribute('aria-label', 'Keyboard layout');
  }
  if (matrasEl) {
    if (!matrasEl.getAttribute('role')) matrasEl.setAttribute('role', 'group');
    if (!matrasEl.getAttribute('aria-label')) matrasEl.setAttribute('aria-label', 'Matras and marks');
  }
  if (rowsEl) {
    rowsEl.setAttribute('id', panelId);
    rowsEl.id = panelId;
    if (!rowsEl.getAttribute('role')) rowsEl.setAttribute('role', 'tabpanel');
  }

  const tabBtns = VKB_TABS.map((t, idx) => {
    const id = `${idPrefix}-tab-${uid}-${t.id}`;
    const b = makeEl('button', cls.tab);
    b.type = 'button';
    b.setAttribute('type', 'button');
    b.setAttribute('role', 'tab');
    b.setAttribute('id', id);
    b.id = id;
    b.setAttribute('data-tab', t.id);
    b.setAttribute('aria-controls', panelId);
    b.setAttribute('aria-selected', String(t.id === tab));
    b.setAttribute('tabindex', rovingTabValue(t.id === tab));
    b.setAttribute('title', t.label);
    b.append(t.label);
    b.addEventListener('click', () => setTab(t.id, { user: true }));
    if (rovingTabindex) {
      b.addEventListener('keydown', (e) => {
        let next = -1;
        if (e.key === 'ArrowRight') next = (idx + 1) % tabBtns.length;
        else if (e.key === 'ArrowLeft') next = (idx - 1 + tabBtns.length) % tabBtns.length;
        else if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = tabBtns.length - 1;
        if (next >= 0) {
          e.preventDefault();
          setTab(VKB_TABS[next].id, { user: true });
          tabBtns[next].focus();
        }
      });
    }
    return b;
  });
  if (tabsEl) setChildren(tabsEl, tabBtns);

  const matraBtns = MATRA_STRIP.map((m, idx) => {
    const b = makeEl('button', cls.matra);
    b.type = 'button';
    b.setAttribute('type', 'button');
    b.setAttribute('tabindex', rovingTabValue(idx === matraIdx));
    b.setAttribute('data-dev', m.dev);
    b.setAttribute('title', m.label);
    b.setAttribute('aria-label', m.label);
    b.append(m.dev);
    if (rovingTabindex) {
      b.addEventListener('focus', () => setRoving(matraBtns, idx, (i) => { matraIdx = i; }));
    }
    b.addEventListener('click', (e) => onChar?.(m.dev, { keyboard: e?.detail === 0 }));
    return b;
  });
  if (matrasEl) {
    setChildren(matrasEl, matraBtns);
    if (rovingTabindex) {
      matrasEl.addEventListener('keydown', (e) => {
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
      });
    }
  }

  if (rowsEl && rovingTabindex) {
    rowsEl.addEventListener('keydown', (e) => {
      const idx = keyBtns.indexOf(e.target);
      if (idx < 0 || !keyBtns.length) return;
      let next = -1;
      if (e.key === 'ArrowRight') next = (idx + 1) % keyBtns.length;
      else if (e.key === 'ArrowLeft') next = (idx - 1 + keyBtns.length) % keyBtns.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = keyBtns.length - 1;
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        const dir = e.key === 'ArrowDown' ? 1 : -1;
        const isMobile = typeof matchMedia === 'function' && matchMedia(mobileMediaQuery).matches;
        if (isMobile) {
          next = Math.max(0, Math.min(keyBtns.length - 1, idx + dir * mobileCols));
        } else {
          let r = 0;
          let offset = idx;
          while (r < rowLengths.length && offset >= rowLengths[r]) {
            offset -= rowLengths[r];
            r++;
          }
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
    });
  }

  if (shiftBtn) {
    shiftBtn.addEventListener('click', () => toggleShift({ user: true }));
  }

  function getRows() {
    if (tab === 'traditional') return shift ? TRADITIONAL_LAYOUT.shift : TRADITIONAL_LAYOUT.base;
    if (tab === 'phonetic') return PHONETIC_LAYOUT;
    return SYMBOLS_LAYOUT;
  }

  function render() {
    let activeTabBtn = tabBtns[0] || null;
    tabBtns.forEach((b) => {
      const on = b.dataset.tab === tab;
      b.classList.toggle(cls.active, on);
      b.setAttribute('aria-selected', String(on));
      b.setAttribute('tabindex', rovingTabValue(on));
      if (on) activeTabBtn = b;
    });
    if (rowsEl && activeTabBtn) {
      rowsEl.setAttribute('aria-labelledby', activeTabBtn.id);
    }

    const isTrad = tab === 'traditional';
    if (matraWrapEl) matraWrapEl.hidden = tab === 'symbols';
    if (shiftBtn) {
      shiftBtn.hidden = !isTrad;
      shiftBtn.classList.toggle(cls.active, isTrad && shift);
      shiftBtn.setAttribute('aria-pressed', String(isTrad && shift));
    }

    const rows = getRows();
    rowLengths = rows.map((r) => r.length);
    const totalKeys = rowLengths.reduce((a, b) => a + b, 0);
    if (keyIdx >= totalKeys) keyIdx = 0;

    keyBtns = [];
    let flatIdx = 0;
    if (rowsEl) {
      const rowEls = rows.map((row) => {
        const isNarrow = isTrad && row.length === 7;
        const rEl = makeEl('div', cls.row + (isNarrow ? ` ${cls.narrow}` : ''));
        if (rEl.style && typeof rEl.style.setProperty === 'function') {
          rEl.style.setProperty('--cols', String(row.length));
        } else {
          rEl.setAttribute('style', `--cols:${row.length}`);
        }
        const btns = row.map((k) => {
          const myIdx = flatIdx++;
          const btn = makeEl('button', cls.key);
          btn.type = 'button';
          btn.setAttribute('type', 'button');
          btn.setAttribute('tabindex', rovingTabValue(myIdx === keyIdx));
          btn.setAttribute('data-dev', k.dev);
          btn.setAttribute('aria-label', keyAriaLabel(k));
          btn.setAttribute('title', keyTitle(k));
          if (rovingTabindex) {
            btn.addEventListener('focus', () => setRoving(keyBtns, myIdx, (i) => { keyIdx = i; }));
          }
          btn.addEventListener('click', (e) => onChar?.(k.dev, { keyboard: e?.detail === 0 }));

          const devSpan = makeEl('span', cls.dev);
          devSpan.setAttribute('aria-hidden', 'true');
          devSpan.append(k.dev);
          btn.append(devSpan);

          if (k.hint) {
            const hintSpan = makeEl('span', cls.hint);
            hintSpan.setAttribute('aria-hidden', 'true');
            hintSpan.append(k.hint);
            btn.append(hintSpan);
          }

          keyBtns.push(btn);
          return btn;
        });
        rEl.append(...btns);
        return rEl;
      });
      setChildren(rowsEl, rowEls);
    }

    onRender?.({ tab, shift });
  }

  function setTab(nextTab, opts = {}) {
    if (!isValidTab(nextTab)) return;
    const prevTab = tab;
    if (tab !== nextTab) keyIdx = 0;
    tab = nextTab;
    render();
    if (!opts.silent && prevTab !== tab) {
      onTabChange?.(tab, prevTab, { user: !!opts.user });
    }
  }

  function setShift(nextShift, opts = {}) {
    const prevShift = shift;
    shift = !!nextShift;
    render();
    if (!opts.silent && prevShift !== shift) {
      onShiftChange?.(shift, prevShift, { user: !!opts.user });
    }
  }

  function toggleShift(opts = {}) {
    setShift(!shift, opts);
  }

  render();

  return {
    panelId,
    tabBtns,
    matraBtns,
    isValidTab,
    getRows,
    render,
    setTab,
    setShift,
    toggleShift,
    getState: () => ({ tab, shift }),
  };
}
