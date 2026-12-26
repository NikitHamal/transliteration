// Shared Devanagari virtual keyboard layout dataset (zero dependencies).
// Single source of truth for docs/ (ES module) and extension/engine/keyboard-data.js (IIFE via scripts/build_package.mjs).

export const VKB_TABS = [
  { id: 'traditional', label: 'Traditional' },
  { id: 'phonetic', label: 'Phonetic' },
  { id: 'symbols', label: 'Matras & Symbols' },
];

export const MATRA_STRIP = [
  { dev: '\u093e', label: 'aa matra' },
  { dev: '\u093f', label: 'i matra' },
  { dev: '\u0940', label: 'ee matra' },
  { dev: '\u0941', label: 'u matra' },
  { dev: '\u0942', label: 'oo matra' },
  { dev: '\u0947', label: 'e matra' },
  { dev: '\u0948', label: 'ai matra' },
  { dev: '\u094b', label: 'o matra' },
  { dev: '\u094c', label: 'au matra' },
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
      { dev: 'श', hint: 'sh' }, { dev: 'ष', hint: 'shh' }, { dev: 'क्ष', hint: 'ksh', ariaLabel: 'ksha' },
    ],
    [
      { dev: 'त्र', hint: 'tr', ariaLabel: 'tra' }, { dev: 'ज्ञ', hint: 'gy', ariaLabel: 'gya' }, { dev: 'श्र', hint: 'shr', ariaLabel: 'shra' },
      { dev: 'अ', hint: 'a' }, { dev: 'आ', hint: 'aa' }, { dev: 'इ', hint: 'i' },
      { dev: 'ई', hint: 'ee' }, { dev: 'उ', hint: 'u' }, { dev: 'ऊ', hint: 'oo' },
    ],
    [
      { dev: 'ऋ', hint: 'ri' }, { dev: 'ए', hint: 'e' }, { dev: 'ऐ', hint: 'ai' },
      { dev: 'ओ', hint: 'o' }, { dev: 'औ', hint: 'au' }, { dev: '\u0903', hint: 'H', ariaLabel: 'visarga' },
      { dev: '\u0943', hint: 'ri', ariaLabel: 'ri matra' },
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
    { dev: '\u093e', hint: 'aa', ariaLabel: 'aa matra' },
    { dev: '\u093f', hint: 'i', ariaLabel: 'i matra' },
    { dev: '\u0940', hint: 'ee', ariaLabel: 'ee matra' },
    { dev: '\u0941', hint: 'u', ariaLabel: 'u matra' },
    { dev: '\u0942', hint: 'oo', ariaLabel: 'oo matra' },
    { dev: '\u0943', hint: 'ri', ariaLabel: 'ri matra' },
    { dev: '\u0947', hint: 'e', ariaLabel: 'e matra' },
    { dev: '\u0948', hint: 'ai', ariaLabel: 'ai matra' },
    { dev: '\u094b', hint: 'o', ariaLabel: 'o matra' },
    { dev: '\u094c', hint: 'au', ariaLabel: 'au matra' },
    { dev: '\u094d', hint: 'hal', ariaLabel: 'halanta' },
    { dev: '\u0903', hint: 'H', ariaLabel: 'visarga' },
  ],
  [
    { dev: 'क्ष', hint: 'ksh', ariaLabel: 'ksha' },
    { dev: 'त्र', hint: 'tr', ariaLabel: 'tra' },
    { dev: 'ज्ञ', hint: 'gy', ariaLabel: 'gya' },
    { dev: 'श्र', hint: 'shr', ariaLabel: 'shra' },
    { dev: '\u0901', hint: 'M', ariaLabel: 'chandrabindu' },
    { dev: '\u0902', hint: 'n', ariaLabel: 'anusvara' },
    { dev: '\u0964', hint: '.', ariaLabel: 'purna biram' },
    { dev: '\u0965', hint: '..', ariaLabel: 'double danda' },
    { dev: 'ॐ', hint: 'om', ariaLabel: 'om' },
  ],
  [
    { dev: '०', hint: '0', ariaLabel: 'Nepali digit 0' },
    { dev: '१', hint: '1', ariaLabel: 'Nepali digit 1' },
    { dev: '२', hint: '2', ariaLabel: 'Nepali digit 2' },
    { dev: '३', hint: '3', ariaLabel: 'Nepali digit 3' },
    { dev: '४', hint: '4', ariaLabel: 'Nepali digit 4' },
    { dev: '५', hint: '5', ariaLabel: 'Nepali digit 5' },
    { dev: '६', hint: '6', ariaLabel: 'Nepali digit 6' },
    { dev: '७', hint: '7', ariaLabel: 'Nepali digit 7' },
    { dev: '८', hint: '8', ariaLabel: 'Nepali digit 8' },
    { dev: '९', hint: '9', ariaLabel: 'Nepali digit 9' },
  ],
];
