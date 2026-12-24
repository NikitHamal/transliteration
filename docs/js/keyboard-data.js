// Shared Devanagari virtual keyboard layout dataset (zero dependencies).
// Single source of truth for docs/ (ES module) and extension/engine/keyboard-data.js (IIFE via scripts/build_package.mjs).

export const VKB_TABS = [
  { id: 'traditional', label: 'Traditional' },
  { id: 'phonetic', label: 'Phonetic' },
  { id: 'symbols', label: 'Matras & Symbols' },
];

export const MATRA_STRIP = [
  { dev: '\u093e', label: 'aa' },
  { dev: '\u093f', label: 'i' },
  { dev: '\u0940', label: 'ee' },
  { dev: '\u0941', label: 'u' },
  { dev: '\u0942', label: 'oo' },
  { dev: '\u0947', label: 'e' },
  { dev: '\u0948', label: 'ai' },
  { dev: '\u094b', label: 'o' },
  { dev: '\u094c', label: 'au' },
  { dev: '\u094d', label: 'halanta' },
  { dev: '\u0901', label: 'chandrabindu' },
  { dev: '\u0902', label: 'anusvara' },
  { dev: '\u0964', label: 'purna biram' },
];

export const TRADITIONAL_LAYOUT = {
  base: [
    [
      { dev: 'क', hint: 'k' }, { dev: 'ख', hint: 'kh' }, { dev: 'ग', hint: 'g' },
      { dev: 'घ', hint: 'gh' }, { dev: 'ङ', hint: 'ng' }, { dev: 'च', hint: 'c' },
      { dev: 'छ', hint: 'ch' }, { dev: 'ज', hint: 'j' }, { dev: 'झ', hint: 'jh' },
    ],
    [
      { dev: 'त', hint: 't' }, { dev: 'थ', hint: 'th' }, { dev: 'द', hint: 'd' },
      { dev: 'ध', hint: 'dh' }, { dev: 'न', hint: 'n' }, { dev: 'प', hint: 'p' },
      { dev: 'फ', hint: 'ph' }, { dev: 'ब', hint: 'b' }, { dev: 'भ', hint: 'bh' },
    ],
    [
      { dev: 'म', hint: 'm' }, { dev: 'य', hint: 'y' }, { dev: 'र', hint: 'r' },
      { dev: 'ल', hint: 'l' }, { dev: 'व', hint: 'w' }, { dev: 'स', hint: 's' },
      { dev: 'ह', hint: 'h' },
    ],
  ],
  shift: [
    [
      { dev: 'ट', hint: 'T' }, { dev: 'ठ', hint: 'Th' }, { dev: 'ड', hint: 'D' },
      { dev: 'ढ', hint: 'Dh' }, { dev: 'ण', hint: 'N' }, { dev: 'ञ', hint: 'yn' },
      { dev: 'श', hint: 'sh' }, { dev: 'ष', hint: 'shh' }, { dev: 'क्ष', hint: 'ksh' },
    ],
    [
      { dev: 'त्र', hint: 'tr' }, { dev: 'ज्ञ', hint: 'gy' }, { dev: 'श्र', hint: 'shr' },
      { dev: 'अ', hint: 'a' }, { dev: 'आ', hint: 'aa' }, { dev: 'इ', hint: 'i' },
      { dev: 'ई', hint: 'ee' }, { dev: 'उ', hint: 'u' }, { dev: 'ऊ', hint: 'oo' },
    ],
    [
      { dev: 'ऋ', hint: 'ri' }, { dev: 'ए', hint: 'e' }, { dev: 'ऐ', hint: 'ai' },
      { dev: 'ओ', hint: 'o' }, { dev: 'औ', hint: 'au' }, { dev: '\u0903', hint: 'H' },
      { dev: '\u0943', hint: 'ri' },
    ],
  ],
};

export const PHONETIC_LAYOUT = [
  [
    { dev: 'अ', hint: 'a' }, { dev: 'आ', hint: 'aa' }, { dev: 'इ', hint: 'i' },
    { dev: 'ई', hint: 'ee' }, { dev: 'उ', hint: 'u' }, { dev: 'ऊ', hint: 'oo' },
    { dev: 'ऋ', hint: 'ri' }, { dev: 'ए', hint: 'e' }, { dev: 'ऐ', hint: 'ai' },
    { dev: 'ओ', hint: 'o' }, { dev: 'औ', hint: 'au' },
  ],
  [
    { dev: 'क', hint: 'ka' }, { dev: 'ख', hint: 'kha' }, { dev: 'ग', hint: 'ga' },
    { dev: 'घ', hint: 'gha' }, { dev: 'ङ', hint: 'nga' }, { dev: 'च', hint: 'cha' },
    { dev: 'छ', hint: 'chha' }, { dev: 'ज', hint: 'ja' }, { dev: 'झ', hint: 'jha' },
    { dev: 'ञ', hint: 'yna' }, { dev: 'ट', hint: 'Ta' },
  ],
  [
    { dev: 'ठ', hint: 'Tha' }, { dev: 'ड', hint: 'Da' }, { dev: 'ढ', hint: 'Dha' },
    { dev: 'ण', hint: 'Na' }, { dev: 'त', hint: 'ta' }, { dev: 'थ', hint: 'tha' },
    { dev: 'द', hint: 'da' }, { dev: 'ध', hint: 'dha' }, { dev: 'न', hint: 'na' },
    { dev: 'प', hint: 'pa' }, { dev: 'फ', hint: 'pha' },
  ],
  [
    { dev: 'ब', hint: 'ba' }, { dev: 'भ', hint: 'bha' }, { dev: 'म', hint: 'ma' },
    { dev: 'य', hint: 'ya' }, { dev: 'र', hint: 'ra' }, { dev: 'ल', hint: 'la' },
    { dev: 'व', hint: 'wa' }, { dev: 'श', hint: 'sha' }, { dev: 'ष', hint: 'shha' },
    { dev: 'स', hint: 'sa' }, { dev: 'ह', hint: 'ha' },
  ],
];

export const SYMBOLS_LAYOUT = [
  [
    { dev: '\u093e', hint: 'aa' }, { dev: '\u093f', hint: 'i' }, { dev: '\u0940', hint: 'ee' },
    { dev: '\u0941', hint: 'u' }, { dev: '\u0942', hint: 'oo' }, { dev: '\u0943', hint: 'ri' },
    { dev: '\u0947', hint: 'e' }, { dev: '\u0948', hint: 'ai' }, { dev: '\u094b', hint: 'o' },
    { dev: '\u094c', hint: 'au' }, { dev: '\u094d', hint: 'hal' }, { dev: '\u0903', hint: 'H' },
  ],
  [
    { dev: 'क्ष', hint: 'ksh' }, { dev: 'त्र', hint: 'tr' }, { dev: 'ज्ञ', hint: 'gy' },
    { dev: 'श्र', hint: 'shr' }, { dev: '\u0901', hint: 'M' }, { dev: '\u0902', hint: 'n' },
    { dev: '\u0964', hint: '.' }, { dev: '\u0965', hint: '..' }, { dev: 'ॐ', hint: 'om' },
  ],
  [
    { dev: '०', hint: '0' }, { dev: '१', hint: '1' }, { dev: '२', hint: '2' },
    { dev: '३', hint: '3' }, { dev: '४', hint: '4' }, { dev: '५', hint: '5' },
    { dev: '६', hint: '6' }, { dev: '७', hint: '7' }, { dev: '८', hint: '8' },
    { dev: '९', hint: '9' },
  ],
];
