// Roman-to-Devanagari phonetic cheatsheet renderer for the Shortcuts & Guide dialog.
import { h } from './ui.js';
import { VOWELS, CONSONANTS, SPECIALS } from './cheatsheet-data.js';

export { VOWELS, CONSONANTS, SPECIALS };

export function renderCheatsheet(tab) {
  if (tab === 'vowels') {
    return h('div', { class: 'cs-grid' }, VOWELS.map((v) =>
      h('div', { class: 'cs-cell' },
        h('div', { class: 'cs-glyph' },
          h('span', { class: 'cs-dev' }, v.dev),
          v.matra ? h('span', { class: 'cs-matra' }, v.matra) : null),
        h('span', { class: 'cs-rom' }, v.rom))));
  }
  if (tab === 'consonants') {
    return h('div', { class: 'cs-grid' }, CONSONANTS.map((c) =>
      h('div', { class: 'cs-cell' },
        h('span', { class: 'cs-dev' }, c.dev),
        h('span', { class: 'cs-rom' }, c.rom))));
  }
  return h('div', { class: 'cs-list' }, SPECIALS.map((s) =>
    h('div', { class: 'cs-row' },
      h('span', { class: 'cs-dev' }, s.dev),
      h('div', { class: 'cs-meta' },
        h('div', { class: 'cs-label' }, s.label),
        h('div', { class: 'cs-ex' }, s.example)),
      h('kbd', {}, s.rom))));
}
