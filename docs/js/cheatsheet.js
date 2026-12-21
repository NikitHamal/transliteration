// Roman-to-Devanagari phonetic cheatsheet data and renderer for the Shortcuts & Guide dialog.
import { h } from './ui.js';

export const VOWELS = [
  { dev: 'अ', rom: 'a', matra: '' },
  { dev: 'आ', rom: 'aa', matra: 'ा' },
  { dev: 'इ', rom: 'i', matra: 'ि' },
  { dev: 'ई', rom: 'ee', matra: 'ी' },
  { dev: 'उ', rom: 'u', matra: 'ु' },
  { dev: 'ऊ', rom: 'oo', matra: 'ू' },
  { dev: 'ऋ', rom: 'ri', matra: 'ृ' },
  { dev: 'ए', rom: 'e', matra: 'े' },
  { dev: 'ऐ', rom: 'ai', matra: 'ै' },
  { dev: 'ओ', rom: 'o', matra: 'ो' },
  { dev: 'औ', rom: 'au', matra: 'ौ' },
  { dev: 'अं', rom: 'aM', matra: 'ं' },
];

export const CONSONANTS = [
  { dev: 'क', rom: 'ka' }, { dev: 'ख', rom: 'kha' }, { dev: 'ग', rom: 'ga' }, { dev: 'घ', rom: 'gha' }, { dev: 'ङ', rom: 'nga' },
  { dev: 'च', rom: 'cha' }, { dev: 'छ', rom: 'chha' }, { dev: 'ज', rom: 'ja' }, { dev: 'झ', rom: 'jha' }, { dev: 'ञ', rom: 'yna' },
  { dev: 'ट', rom: 'Ta' }, { dev: 'ठ', rom: 'Tha' }, { dev: 'ड', rom: 'Da' }, { dev: 'ढ', rom: 'Dha' }, { dev: 'ण', rom: 'Na' },
  { dev: 'त', rom: 'ta' }, { dev: 'थ', rom: 'tha' }, { dev: 'द', rom: 'da' }, { dev: 'ध', rom: 'dha' }, { dev: 'न', rom: 'na' },
  { dev: 'प', rom: 'pa' }, { dev: 'फ', rom: 'pha' }, { dev: 'ब', rom: 'ba' }, { dev: 'भ', rom: 'bha' }, { dev: 'म', rom: 'ma' },
  { dev: 'य', rom: 'ya' }, { dev: 'र', rom: 'ra' }, { dev: 'ल', rom: 'la' }, { dev: 'व', rom: 'wa / va' },
  { dev: 'श', rom: 'sha' }, { dev: 'ष', rom: 'shha' }, { dev: 'स', rom: 'sa' }, { dev: 'ह', rom: 'ha' },
];

export const SPECIALS = [
  { dev: 'क्ष', rom: 'ksha', label: 'Conjunct ksha', example: 'kshya → क्ष्य' },
  { dev: 'त्र', rom: 'tra', label: 'Conjunct tra', example: 'patra → पत्र' },
  { dev: 'ज्ञ', rom: 'gya', label: 'Conjunct gya', example: 'gyaan → ज्ञान' },
  { dev: 'श्र', rom: 'shra', label: 'Conjunct shra', example: 'shram → श्रम' },
  { dev: 'ऋ', rom: 'ri', label: 'Vocalic ri', example: 'rishi → ऋषि' },
  { dev: '्', rom: 'c + c', label: 'Halanta (half-letter)', example: 'namaste → नमस्ते' },
  { dev: 'ँ', rom: 'nasal', label: 'Chandrabindu', example: 'gaun → गाउँ' },
  { dev: 'ं', rom: 'n / M', label: 'Anusvara', example: 'sanga → संग' },
  { dev: '।', rom: '.', label: 'Purna biram', example: 'namaste. → नमस्ते।' },
];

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
