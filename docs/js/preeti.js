// Bidirectional Preeti <-> Unicode (Devanagari) converter. Zero dependencies, 100% client-side.

const SHORT_I = '\uE001';
const REPH = '\uE002';

/* ---------- Preeti -> Unicode ---------- */

// Multi-character Preeti sequences matched longest-first before single-char lookup.
const P2U_MULTI = [
  ['cf]', 'ओ'],
  ['cf}', 'औ'],
  ['cf', 'आ'],
  ['O{', 'ई'],
  ['pm', 'ऊ'],
  ['P]', 'ऐ'],
  ['km', 'फ'],
  ['Km', 'फ्'],
  ['em', 'झ'],
  ['Em', 'झ्'],
  ['If', 'क्ष'],
  ['if', 'ष'],
  [')f', 'ण'],
  ['~f', 'ञ'],
  ['£f', 'घ'],
  ['ˆf', 'फ'],
  ['‰f', 'झ'],
  ['f]', 'ो'],
  ['f}', 'ौ'],
];

const P2U_CHAR = {
  // Digits
  '0': '०', '1': '१', '2': '२', '3': '३', '4': '४',
  '5': '५', '6': '६', '7': '७', '8': '८', '9': '९',

  // Independent vowels
  'c': 'अ', 'O': 'इ', 'p': 'उ', 'P': 'ए', 'C': 'ऋ',

  // Full consonants
  's': 'क', 'v': 'ख', 'u': 'ग', '#': 'घ', 'ª': 'ङ',
  'r': 'च', '%': 'छ', 'h': 'ज', '`': 'ञ',
  '^': 'ट', '&': 'ठ', '*': 'ड', '(': 'ढ',
  't': 'त', 'y': 'थ', 'b': 'द', 'w': 'ध', 'g': 'न',
  'k': 'प', 'a': 'ब', 'e': 'भ', 'd': 'म',
  'o': 'य', '/': 'र', 'n': 'ल', 'j': 'व',
  'z': 'श', ';': 'स', 'x': 'ह',

  // Half consonants
  'S': 'क्', 'V': 'ख्', 'U': 'ग्', '£': 'घ्',
  'R': 'च्', 'H': 'ज्', '‰': 'झ्', '~': 'ञ्', '˜': 'ञ्',
  ')': 'ण्',
  'T': 'त्', 'Y': 'थ्', 'W': 'ध्', 'G': 'न्',
  'K': 'प्', 'ˆ': 'फ्', 'A': 'ब्', 'E': 'भ्', 'D': 'म्',
  'N': 'ल्', 'J': 'व्',
  'Z': 'श्', 'i': 'ष्', ':': 'स्', 'X': 'ह्',

  // Conjuncts & special ligatures
  'I': 'क्ष्', 'q': 'त्र', '!': 'ज्ञ', 'Q': 'त्त',
  'B': 'द्य', '$': 'द्ध', '@': 'द्द', '>': 'श्र',
  '?': 'रु', '¿': 'रू',
  'å': 'द्व', 'ß': 'द्व', '°': 'ङ्क', 'Í': 'ङ्क',
  'Î': 'ङ्ग', 'Ð': 'ङ्ग', 'Ï': 'ङ्ख', 'Ñ': 'ङ्घ',
  'Ý': 'ट्ट', '§': 'ट्ट', '»': 'ट्ट',
  'Þ': 'ट्ठ', '¨': 'ट्ठ', '¼': 'ट्ठ',
  'é': 'ड्ड', '©': 'ड्ड', '½': 'ड्ड',
  'ê': 'ड्ढ', '®': 'ड्ढ', '¾': 'ड्ढ',
  'í': 'द्भ', '±': 'द्भ', '™': 'द्म', '¸': 'द्म',
  'ô': 'क्त', 'Š': 'क्त', '·': 'क्त',
  '‹': 'क्क', 'õ': 'क्र', '›': 'क्र',
  'ï': 'ह्म', 'ð': 'ह्य', 'ñ': 'हृ', 'º': 'हृ',
  'ò': 'ह्ल', 'ó': 'ह्व', '¯': 'ह्र', 'µ': 'स्र',
  'Ø': '्य', 'î': '्य', 'ø': '्य', 'ý': '्य',
  'ç': 'ॐ',

  // Vowel signs (matras), virama, modifiers
  'f': 'ा',
  'l': SHORT_I,
  'L': 'ी',
  "'": 'ु', 'û': 'ु',
  '"': 'ू', 'ú': 'ू',
  '[': 'ृ',
  ']': 'े',
  '}': 'ै',
  '\\': '्', 'ü': '्',
  '|': '्र', '¥': '्र', 'þ': '्र', '«': '्र',
  '{': REPH,
  '+': 'ं',
  'F': 'ँ',
  'M': 'ः', 'ù': 'ः',

  // Punctuation
  '.': '।',
  ',': ',',
  '<': '?',
  '-': '(',
  '_': ')',
  '=': '.',
  '¦': ':',
  '÷': '/',
  'Ù': ';',
  'Û': '!',
  'Ü': '%',
};

const P2U_MAX_MULTI = 3;
const P2U_MULTI_MAP = new Map(P2U_MULTI);

function normalizeDecomposedVowels(text) {
  return text
    .replace(/अाे/g, 'ओ')
    .replace(/अाै/g, 'औ')
    .replace(/अा/g, 'आ')
    .replace(/आे/g, 'ओ')
    .replace(/अो/g, 'ओ')
    .replace(/आै/g, 'औ')
    .replace(/अौ/g, 'औ')
    .replace(/एे/g, 'ऐ')
    .replace(/र्इ/g, 'ई')
    .replace(/ाे/g, 'ो')
    .replace(/ाै/g, 'ौ')
    .replace(/([क-ह])्ा/g, '$1');
}

function convertWithTables(text, multiMap, maxMulti, charMap) {
  if (!text) return '';
  let out = '';
  const n = text.length;
  for (let i = 0; i < n;) {
    let matched = false;
    for (let len = maxMulti; len >= 2; len--) {
      if (i + len <= n) {
        const sub = text.slice(i, i + len);
        const mapped = multiMap.get(sub);
        if (mapped !== undefined) {
          out += mapped;
          i += len;
          matched = true;
          break;
        }
      }
    }
    if (!matched) {
      const ch = text[i];
      out += charMap[ch] !== undefined ? charMap[ch] : ch;
      i++;
    }
  }

  // Reorder pre-base short-i past consonant clusters: (C + halanta)* + C
  out = out.replace(/\uE001((?:[क-ह]्)*[क-ह])/g, '$1ि').replace(/\uE001/g, 'ि');

  // Reorder reph before the base syllable (including any attached matras/signs)
  out = out.replace(/((?:[क-ह]्)*[क-ह][ा-ौैोौँंः]*)\uE002/g, 'र्$1').replace(/\uE002/g, 'र्');

  return normalizeDecomposedVowels(out);
}

export function preetiToUnicode(text) {
  return convertWithTables(text, P2U_MULTI_MAP, P2U_MAX_MULTI, P2U_CHAR);
}

/* ---------- Pluggable legacy font registry ---------- */

const LEGACY_FONTS = [];
const LEGACY_FONTS_BY_ID = new Map();

function buildFontMatcher(match) {
  if (typeof match === 'function') return match;
  if (match instanceof RegExp) {
    return (name) => {
      match.lastIndex = 0;
      return match.test(name);
    };
  }
  throw new TypeError('registerLegacyFont: match must be a RegExp or function');
}

/**
 * Register a legacy Nepali TTF font over the shared Preeti base tables and Devanagari reordering pipeline.
 * @param {{
 *   id: string,
 *   label: string,
 *   match: RegExp | ((fontName: string) => boolean),
 *   multiOverrides?: Array<[string, string]> | Record<string, string>,
 *   charOverrides?: Record<string, string>,
 * }} def
 */
export function registerLegacyFont(def) {
  if (!def || typeof def.id !== 'string' || !def.id.trim()) {
    throw new TypeError('registerLegacyFont: id is required');
  }
  const id = def.id.trim();
  const label = (def.label || id).trim();
  const matcher = buildFontMatcher(def.match);

  const hasMultiOverrides = def.multiOverrides && (Array.isArray(def.multiOverrides)
    ? def.multiOverrides.length > 0
    : Object.keys(def.multiOverrides).length > 0);
  const hasCharOverrides = def.charOverrides && Object.keys(def.charOverrides).length > 0;

  let multiMap = P2U_MULTI_MAP;
  let maxMulti = P2U_MAX_MULTI;
  if (hasMultiOverrides) {
    const entries = Array.isArray(def.multiOverrides)
      ? def.multiOverrides
      : Object.entries(def.multiOverrides);
    multiMap = new Map(P2U_MULTI);
    for (const [k, v] of entries) {
      if (v == null) {
        multiMap.delete(k);
      } else {
        multiMap.set(k, v);
        if (k.length > maxMulti) maxMulti = k.length;
      }
    }
  }

  const charMap = hasCharOverrides ? { ...P2U_CHAR, ...def.charOverrides } : P2U_CHAR;
  const toUnicode = (!hasMultiOverrides && !hasCharOverrides)
    ? preetiToUnicode
    : (text) => convertWithTables(text, multiMap, maxMulti, charMap);

  const entry = {
    id,
    label,
    match: matcher,
    toUnicode,
  };

  const existingIdx = LEGACY_FONTS.findIndex((f) => f.id === id);
  if (existingIdx >= 0) {
    LEGACY_FONTS[existingIdx] = entry;
  } else {
    LEGACY_FONTS.push(entry);
  }
  LEGACY_FONTS_BY_ID.set(id, entry);
  return entry;
}

export function getLegacyFonts() {
  return LEGACY_FONTS.slice();
}

export function getLegacyFont(id) {
  if (typeof id !== 'string') return null;
  return LEGACY_FONTS_BY_ID.get(id.trim()) || null;
}

export function matchLegacyFont(fontName) {
  if (typeof fontName !== 'string') return null;
  const trimmed = fontName.trim();
  if (!trimmed) return null;
  for (let i = 0; i < LEGACY_FONTS.length; i++) {
    if (LEGACY_FONTS[i].match(trimmed)) return LEGACY_FONTS[i];
  }
  return null;
}

export function isLegacyFont(fontName) {
  return matchLegacyFont(fontName) !== null;
}

export function legacyToUnicode(text, fontId = 'preeti') {
  if (!text) return '';
  if (!fontId || fontId === 'auto' || fontId === 'preeti') {
    return preetiToUnicode(text);
  }
  const font = getLegacyFont(fontId);
  return font ? font.toUnicode(text) : preetiToUnicode(text);
}

// Built-in Nepali legacy TTF font registrations
registerLegacyFont({
  id: 'preeti',
  label: 'Preeti',
  match: /^preeti(?:\b|[\s_-]|bold|italic|regular|normal)/i,
});

registerLegacyFont({
  id: 'kantipur',
  label: 'Kantipur',
  match: /^kantipur(?:\b|[\s_-]|bold|italic|regular|normal)/i,
  multiOverrides: [
    ['k|m', 'फ्र'],
    ['´f', 'झ'],
  ],
  charOverrides: {
    '¬': 'ॐ',
    '¤': 'घ',
    '´': 'झ्',
    'æ': '“',
    'Æ': '”',
    'Ú': '’',
    'Ö': '=',
    '×': '×',
  },
});

registerLegacyFont({
  id: 'pcs_nepali',
  label: 'PCS Nepali',
  match: /^pcs[\s_-]*nepali(?:\b|[\s_-]|bold|italic|regular|normal)/i,
  multiOverrides: [
    ['k|m', 'फ्र'],
    ['´f', 'झ'],
  ],
  charOverrides: {
    '¢': 'द्व',
    '¤': 'द्ध',
    '²': 'द्म',
    '³': 'हृ',
    '´': 'झ्',
    '¶': 'क्र',
    '¹': 'ह्म',
    'æ': '“',
    'Æ': '”',
    'Ö': '=',
  },
});

registerLegacyFont({
  id: 'fontasy_himali',
  label: 'Fontasy Himali',
  match: /^(?:fontasy[\s_-]*himali|himali)(?:\b|[\s_-]|bold|italic|regular|normal)/i,
  multiOverrides: [
    ['k|m', 'फ्र'],
    ['´f', 'झ'],
  ],
  charOverrides: {
    '¬': 'ॐ',
    '´': 'झ्',
    '¶': 'क्र',
    'À': 'ह्य',
    'Á': 'ह्म',
    'Â': 'ह्ल',
    'Ã': 'ह्व',
    'Ä': 'द्म',
    'Å': 'द्व',
    'É': 'ट्ट',
    'Ê': 'ट्ठ',
    'Ë': 'ड्ड',
    'Ì': 'ड्ढ',
    'Ò': 'क्त',
    'Ó': 'क्क',
    'Ô': 'क्र',
    'Ö': '=',
    'æ': '“',
    'Æ': '”',
    'Ú': '’',
  },
});

registerLegacyFont({
  id: 'sagarmatha',
  label: 'Sagarmatha',
  match: /^sagarmatha(?:\b|[\s_-]|bold|italic|regular|normal)/i,
  multiOverrides: [
    ['k|m', 'फ्र'],
    ['´f', 'झ'],
  ],
  charOverrides: {
    '¬': 'ॐ',
    '´': 'झ्',
    '¶': 'क्र',
    'À': 'ह्य',
    'Á': 'ह्म',
    'Å': 'द्व',
    'Ò': 'क्त',
    'Ö': '=',
    'æ': '“',
    'Æ': '”',
    'Ú': '’',
  },
});

/* ---------- Unicode -> Preeti ---------- */

const CONSONANT_RE = /[क-ह]/;

// Half-consonant keys used only when followed by another Devanagari consonant.
const U2P_HALF = {
  'क': 'S', 'ख': 'V', 'ग': 'U',
  'च': 'R', 'ज': 'H', 'ञ': '~',
  'ण': ')',
  'त': 'T', 'थ': 'Y', 'ध': 'W', 'न': 'G',
  'प': 'K', 'ब': 'A', 'भ': 'E', 'म': 'D',
  'ल': 'N', 'व': 'J',
  'श': 'Z', 'ष': 'i', 'स': ':', 'ह': 'X',
};

// Multi-codepoint Unicode sequences matched longest-first.
const U2P_MULTI = [
  ['क्ष्', 'I'],
  ['क्ष', 'If'],
  ['त्र', 'q'],
  ['ज्ञ', '!'],
  ['त्त्', 'TT'],
  ['त्त', 'Q'],
  ['द्य', 'B'],
  ['द्ध', '$'],
  ['द्द', '@'],
  ['श्र', '>'],
  ['रु', '?'],
  ['रू', '¿'],
  ['ट्र', '^«'],
  ['ठ्र', '&«'],
  ['ड्र', '*«'],
  ['ढ्र', '(«'],
  ['छ्र', '%«'],
  ['ङ्र', 'ª«'],
  ['्र', '|'],
];

const U2P_CHAR = {
  // Sentinels
  [SHORT_I]: 'l',
  [REPH]: '{',

  // Digits
  '०': '0', '१': '1', '२': '2', '३': '3', '४': '4',
  '५': '5', '६': '6', '७': '7', '८': '8', '९': '9',

  // Independent vowels
  'अ': 'c', 'आ': 'cf', 'इ': 'O', 'ई': 'O{',
  'उ': 'p', 'ऊ': 'pm', 'ऋ': 'C',
  'ए': 'P', 'ऐ': 'P]', 'ओ': 'cf]', 'औ': 'cf}',

  // Consonants
  'क': 's', 'ख': 'v', 'ग': 'u', 'घ': '#', 'ङ': 'ª',
  'च': 'r', 'छ': '%', 'ज': 'h', 'झ': 'em', 'ञ': '`',
  'ट': '^', 'ठ': '&', 'ड': '*', 'ढ': '(', 'ण': ')f',
  'त': 't', 'थ': 'y', 'द': 'b', 'ध': 'w', 'न': 'g',
  'प': 'k', 'फ': 'km', 'ब': 'a', 'भ': 'e', 'म': 'd',
  'य': 'o', 'र': '/', 'ल': 'n', 'व': 'j',
  'श': 'z', 'ष': 'if', 'स': ';', 'ह': 'x',

  // Vowel signs & modifiers
  'ा': 'f', 'ि': 'l', 'ी': 'L',
  'ु': "'", 'ू': '"', 'ृ': '[',
  'े': ']', 'ै': '}', 'ो': 'f]', 'ौ': 'f}',
  '्': '\\', 'ं': '+', 'ँ': 'F', 'ः': 'M',
  'ॐ': 'ç',

  // Punctuation
  '।': '.',
  '॥': '..',
  '?': '<',
  '(': '-',
  ')': '_',
  '.': '=',
  ',': ',',
  ':': '¦',
  '/': '÷',
  ';': 'Ù',
  '!': 'Û',
  '%': 'Ü',
};

const U2P_MULTI_MAP = new Map(U2P_MULTI);
const U2P_MAX_MULTI = 4;

export function unicodeToPreeti(text) {
  if (!text) return '';

  // 1. Normalize any decomposed vowels in input
  let s = normalizeDecomposedVowels(text);

  // 2. Move reph (र् before a consonant cluster, not preceded by halanta) after the syllable's matras
  s = s.replace(/(?<![्])र्((?:[क-ह]्)*[क-ह][ा-ौ]*)/g, `$1${REPH}`);

  // 3. Move short-i (ि) before its consonant cluster
  s = s.replace(/((?:[क-ह]्)*[क-ह])ि/g, `${SHORT_I}$1`);

  // 4. Single-pass mapping to Preeti
  let out = '';
  const n = s.length;
  for (let i = 0; i < n;) {
    let matched = false;
    for (let len = U2P_MAX_MULTI; len >= 2; len--) {
      if (i + len <= n) {
        const sub = s.slice(i, i + len);
        const mapped = U2P_MULTI_MAP.get(sub);
        if (mapped !== undefined) {
          out += mapped;
          i += len;
          matched = true;
          break;
        }
      }
    }
    if (matched) continue;

    // Half consonant (C + ्) before another consonant (except र, which uses post-consonant rakar |) -> dedicated half-form key
    if (i + 2 < n && s[i + 1] === '्' && s[i + 2] !== 'र' && CONSONANT_RE.test(s[i + 2]) && U2P_HALF[s[i]] !== undefined) {
      out += U2P_HALF[s[i]];
      i += 2;
      continue;
    }

    const ch = s[i];
    out += U2P_CHAR[ch] !== undefined ? U2P_CHAR[ch] : ch;
    i++;
  }

  return out;
}
