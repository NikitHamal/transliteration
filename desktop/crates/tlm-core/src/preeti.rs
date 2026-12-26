//! Bidirectional Preeti <-> Unicode (Devanagari) converter.
//!
//! Zero dependencies; mirrors `docs/js/preeti.js` and is verified against the shared
//! `tests/preeti_vectors.json` golden suite.

const SHORT_I: char = '\u{E001}';
const REPH: char = '\u{E002}';

#[inline]
fn is_consonant(c: char) -> bool {
    matches!(c, 'क'..='ह')
}

#[inline]
fn is_matra(c: char) -> bool {
    matches!(c, '\u{093E}'..='\u{094C}')
}

#[inline]
fn is_reph_trailing(c: char) -> bool {
    is_matra(c) || matches!(c, 'ँ' | 'ं' | 'ः')
}

fn p2u_multi(sub: &[char]) -> Option<&'static str> {
    match sub {
        ['c', 'f', ']'] => Some("ओ"),
        ['c', 'f', '}'] => Some("औ"),
        ['c', 'f'] => Some("आ"),
        ['O', '{'] => Some("ई"),
        ['p', 'm'] => Some("ऊ"),
        ['P', ']'] => Some("ऐ"),
        ['k', 'm'] => Some("फ"),
        ['K', 'm'] => Some("फ्"),
        ['e', 'm'] => Some("झ"),
        ['E', 'm'] => Some("झ्"),
        ['I', 'f'] => Some("क्ष"),
        ['i', 'f'] => Some("ष"),
        [')', 'f'] => Some("ण"),
        ['~', 'f'] => Some("ञ"),
        ['£', 'f'] => Some("घ"),
        ['ˆ', 'f'] => Some("फ"),
        ['‰', 'f'] => Some("झ"),
        ['f', ']'] => Some("ो"),
        ['f', '}'] => Some("ौ"),
        _ => None,
    }
}

fn p2u_char(ch: char) -> Option<&'static str> {
    Some(match ch {
        // Digits
        '0' => "०",
        '1' => "१",
        '2' => "२",
        '3' => "३",
        '4' => "४",
        '5' => "५",
        '6' => "६",
        '7' => "७",
        '8' => "८",
        '9' => "९",

        // Independent vowels
        'c' => "अ",
        'O' => "इ",
        'p' => "उ",
        'P' => "ए",
        'C' => "ऋ",

        // Full consonants
        's' => "क",
        'v' => "ख",
        'u' => "ग",
        '#' => "घ",
        'ª' => "ङ",
        'r' => "च",
        '%' => "छ",
        'h' => "ज",
        '`' => "ञ",
        '^' => "ट",
        '&' => "ठ",
        '*' => "ड",
        '(' => "ढ",
        't' => "त",
        'y' => "थ",
        'b' => "द",
        'w' => "ध",
        'g' => "न",
        'k' => "प",
        'a' => "ब",
        'e' => "भ",
        'd' => "म",
        'o' => "य",
        '/' => "र",
        'n' => "ल",
        'j' => "व",
        'z' => "श",
        ';' => "स",
        'x' => "ह",

        // Half consonants
        'S' => "क्",
        'V' => "ख्",
        'U' => "ग्",
        '£' => "घ्",
        'R' => "च्",
        'H' => "ज्",
        '‰' => "झ्",
        '~' | '˜' => "ञ्",
        ')' => "ण्",
        'T' => "त्",
        'Y' => "थ्",
        'W' => "ध्",
        'G' => "न्",
        'K' => "प्",
        'ˆ' => "फ्",
        'A' => "ब्",
        'E' => "भ्",
        'D' => "म्",
        'N' => "ल्",
        'J' => "व्",
        'Z' => "श्",
        'i' => "ष्",
        ':' => "स्",
        'X' => "ह्",

        // Conjuncts & special ligatures
        'I' => "क्ष्",
        'q' => "त्र",
        '!' => "ज्ञ",
        'Q' => "त्त",
        'B' => "द्य",
        '$' => "द्ध",
        '@' => "द्द",
        '>' => "श्र",
        '?' => "रु",
        '¿' => "रू",
        'å' | 'ß' => "द्व",
        '°' | 'Í' => "ङ्क",
        'Î' | 'Ð' => "ङ्ग",
        'Ï' => "ङ्ख",
        'Ñ' => "ङ्घ",
        'Ý' | '§' | '»' => "ट्ट",
        'Þ' | '¨' | '¼' => "ट्ठ",
        'é' | '©' | '½' => "ड्ड",
        'ê' | '®' | '¾' => "ड्ढ",
        'í' | '±' => "द्भ",
        '™' | '¸' => "द्म",
        'ô' | 'Š' | '·' => "क्त",
        '‹' => "क्क",
        'õ' | '›' => "क्र",
        'ï' => "ह्म",
        'ð' => "ह्य",
        'ñ' | 'º' => "हृ",
        'ò' => "ह्ल",
        'ó' => "ह्व",
        '¯' => "ह्र",
        'µ' => "स्र",
        'Ø' | 'î' | 'ø' | 'ý' => "्य",
        'ç' => "ॐ",

        // Vowel signs (matras), virama, modifiers
        'f' => "ा",
        'l' => "\u{E001}",
        'L' => "ी",
        '\'' | 'û' => "ु",
        '"' | 'ú' => "ू",
        '[' => "ृ",
        ']' => "े",
        '}' => "ै",
        '\\' | 'ü' => "्",
        '|' | '¥' | 'þ' | '«' => "्र",
        '{' => "\u{E002}",
        '+' => "ं",
        'F' => "ँ",
        'M' | 'ù' => "ः",

        // Punctuation
        '.' => "।",
        ',' => ",",
        '<' => "?",
        '-' => "(",
        '_' => ")",
        '=' => ".",
        '¦' => ":",
        '÷' => "/",
        'Ù' => ";",
        'Û' => "!",
        'Ü' => "%",

        _ => return None,
    })
}

fn normalize_decomposed_vowels(text: &str) -> String {
    let s = text
        .replace("अाे", "ओ")
        .replace("अाै", "औ")
        .replace("अा", "आ")
        .replace("आे", "ओ")
        .replace("अो", "ओ")
        .replace("आै", "औ")
        .replace("अौ", "औ")
        .replace("एे", "ऐ")
        .replace("र्इ", "ई")
        .replace("ाे", "ो")
        .replace("ाै", "ौ");

    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < cs.len() {
        if i + 2 < cs.len() && is_consonant(cs[i]) && cs[i + 1] == '्' && cs[i + 2] == 'ा' {
            out.push(cs[i]);
            i += 3;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// Converts Preeti-encoded ASCII/extended-Latin text to Unicode Devanagari.
pub fn preeti_to_unicode(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let cs: Vec<char> = text.chars().collect();
    let n = cs.len();
    let mut mapped = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < n {
        let mut matched = false;
        for len in (2..=3).rev() {
            if i + len <= n {
                if let Some(m) = p2u_multi(&cs[i..i + len]) {
                    mapped.push_str(m);
                    i += len;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            if let Some(m) = p2u_char(cs[i]) {
                mapped.push_str(m);
            } else {
                mapped.push(cs[i]);
            }
            i += 1;
        }
    }

    // Reorder pre-base short-i past consonant clusters: (C + halanta)* + C
    let step1: Vec<char> = mapped.chars().collect();
    let mut after_i: Vec<char> = Vec::with_capacity(step1.len());
    let mut idx = 0;
    while idx < step1.len() {
        if step1[idx] == SHORT_I {
            let start = idx + 1;
            if start < step1.len() && is_consonant(step1[start]) {
                let mut end = start + 1;
                while end + 1 < step1.len() && step1[end] == '्' && is_consonant(step1[end + 1]) {
                    end += 2;
                }
                after_i.extend_from_slice(&step1[start..end]);
                after_i.push('ि');
                idx = end;
            } else {
                after_i.push('ि');
                idx += 1;
            }
        } else {
            after_i.push(step1[idx]);
            idx += 1;
        }
    }

    // Reorder reph before the base syllable (including any attached matras/signs)
    let mut after_reph: Vec<char> = Vec::with_capacity(after_i.len() + 4);
    let mut boundary = 0usize;
    for ch in after_i {
        if ch == REPH {
            let mut pos = after_reph.len();
            while pos > boundary && is_reph_trailing(after_reph[pos - 1]) {
                pos -= 1;
            }
            if pos > boundary && is_consonant(after_reph[pos - 1]) {
                pos -= 1;
                while pos >= boundary + 2
                    && after_reph[pos - 1] == '्'
                    && is_consonant(after_reph[pos - 2])
                {
                    pos -= 2;
                }
                after_reph.insert(pos, '्');
                after_reph.insert(pos, 'र');
                boundary = after_reph.len();
            } else {
                after_reph.push('र');
                after_reph.push('्');
                boundary = after_reph.len();
            }
        } else {
            after_reph.push(ch);
        }
    }

    let out: String = after_reph.into_iter().collect();
    normalize_decomposed_vowels(&out)
}

fn u2p_half(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "S",
        'ख' => "V",
        'ग' => "U",
        'च' => "R",
        'ज' => "H",
        'ञ' => "~",
        'ण' => ")",
        'त' => "T",
        'थ' => "Y",
        'ध' => "W",
        'न' => "G",
        'प' => "K",
        'ब' => "A",
        'भ' => "E",
        'म' => "D",
        'ल' => "N",
        'व' => "J",
        'श' => "Z",
        'ष' => "i",
        'स' => ":",
        'ह' => "X",
        _ => return None,
    })
}

fn u2p_multi(sub: &[char]) -> Option<&'static str> {
    match sub {
        ['क', '्', 'ष', '्'] => Some("I"),
        ['क', '्', 'ष'] => Some("If"),
        ['त', '्', 'र'] => Some("q"),
        ['ज', '्', 'ञ'] => Some("!"),
        ['त', '्', 'त', '्'] => Some("TT"),
        ['त', '्', 'त'] => Some("Q"),
        ['द', '्', 'य'] => Some("B"),
        ['द', '्', 'ध'] => Some("$"),
        ['द', '्', 'द'] => Some("@"),
        ['श', '्', 'र'] => Some(">"),
        ['र', 'ु'] => Some("?"),
        ['र', 'ू'] => Some("¿"),
        ['ट', '्', 'र'] => Some("^«"),
        ['ठ', '्', 'र'] => Some("&«"),
        ['ड', '्', 'र'] => Some("*«"),
        ['ढ', '्', 'र'] => Some("(«"),
        ['छ', '्', 'र'] => Some("%«"),
        ['ङ', '्', 'र'] => Some("ª«"),
        ['्', 'र'] => Some("|"),
        _ => None,
    }
}

fn u2p_char(ch: char) -> Option<&'static str> {
    Some(match ch {
        // Sentinels
        SHORT_I => "l",
        REPH => "{",

        // Digits
        '०' => "0",
        '१' => "1",
        '२' => "2",
        '३' => "3",
        '४' => "4",
        '५' => "5",
        '६' => "6",
        '७' => "7",
        '८' => "8",
        '९' => "9",

        // Independent vowels
        'अ' => "c",
        'आ' => "cf",
        'इ' => "O",
        'ई' => "O{",
        'उ' => "p",
        'ऊ' => "pm",
        'ऋ' => "C",
        'ए' => "P",
        'ऐ' => "P]",
        'ओ' => "cf]",
        'औ' => "cf}",

        // Consonants
        'क' => "s",
        'ख' => "v",
        'ग' => "u",
        'घ' => "#",
        'ङ' => "ª",
        'च' => "r",
        'छ' => "%",
        'ज' => "h",
        'झ' => "em",
        'ञ' => "`",
        'ट' => "^",
        'ठ' => "&",
        'ड' => "*",
        'ढ' => "(",
        'ण' => ")f",
        'त' => "t",
        'थ' => "y",
        'द' => "b",
        'ध' => "w",
        'न' => "g",
        'प' => "k",
        'फ' => "km",
        'ब' => "a",
        'भ' => "e",
        'म' => "d",
        'य' => "o",
        'र' => "/",
        'ल' => "n",
        'व' => "j",
        'श' => "z",
        'ष' => "if",
        'स' => ";",
        'ह' => "x",

        // Vowel signs & modifiers
        'ा' => "f",
        'ि' => "l",
        'ी' => "L",
        'ु' => "'",
        'ू' => "\"",
        'ृ' => "[",
        'े' => "]",
        'ै' => "}",
        'ो' => "f]",
        'ौ' => "f}",
        '्' => "\\",
        'ं' => "+",
        'ँ' => "F",
        'ः' => "M",
        'ॐ' => "ç",

        // Punctuation
        '।' => ".",
        '?' => "<",
        '(' => "-",
        ')' => "_",
        '.' => "=",
        ',' => ",",
        '॥' => "..",
        ':' => "¦",
        '/' => "÷",
        ';' => "Ù",
        '!' => "Û",
        '%' => "Ü",

        _ => return None,
    })
}

/// Converts Unicode Devanagari text to Preeti-encoded text.
pub fn unicode_to_preeti(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }

    // 1. Normalize any decomposed vowels in input
    let norm = normalize_decomposed_vowels(text);
    let cs: Vec<char> = norm.chars().collect();

    // 2. Move reph (र् before a consonant cluster, not preceded by halanta) after the syllable's matras
    let mut after_reph: Vec<char> = Vec::with_capacity(cs.len());
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == 'र'
            && i + 1 < cs.len()
            && cs[i + 1] == '्'
            && (i == 0 || cs[i - 1] != '्')
            && i + 2 < cs.len()
            && is_consonant(cs[i + 2])
        {
            let start = i + 2;
            let mut end = start + 1;
            while end + 1 < cs.len() && cs[end] == '्' && is_consonant(cs[end + 1]) {
                end += 2;
            }
            while end < cs.len() && is_matra(cs[end]) {
                end += 1;
            }
            after_reph.extend_from_slice(&cs[start..end]);
            after_reph.push(REPH);
            i = end;
        } else {
            after_reph.push(cs[i]);
            i += 1;
        }
    }

    // 3. Move short-i (ि) before its consonant cluster
    let mut after_i: Vec<char> = Vec::with_capacity(after_reph.len());
    let mut boundary = 0usize;
    for ch in after_reph {
        if ch == 'ि' {
            if after_i.len() > boundary && is_consonant(*after_i.last().unwrap()) {
                let mut pos = after_i.len() - 1;
                while pos >= boundary + 2
                    && after_i[pos - 1] == '्'
                    && is_consonant(after_i[pos - 2])
                {
                    pos -= 2;
                }
                after_i.insert(pos, SHORT_I);
                boundary = after_i.len();
            } else {
                after_i.push('ि');
            }
        } else {
            after_i.push(ch);
        }
    }

    // 4. Single-pass mapping to Preeti
    let mut out = String::with_capacity(text.len());
    let n = after_i.len();
    let mut idx = 0;
    while idx < n {
        let mut matched = false;
        for len in (2..=4).rev() {
            if idx + len <= n {
                if let Some(m) = u2p_multi(&after_i[idx..idx + len]) {
                    out.push_str(m);
                    idx += len;
                    matched = true;
                    break;
                }
            }
        }
        if matched {
            continue;
        }

        // Half consonant (C + ्) before another consonant (except र, which uses post-consonant rakar |)
        if idx + 2 < n
            && after_i[idx + 1] == '्'
            && after_i[idx + 2] != 'र'
            && is_consonant(after_i[idx + 2])
        {
            if let Some(h) = u2p_half(after_i[idx]) {
                out.push_str(h);
                idx += 2;
                continue;
            }
        }

        if let Some(m) = u2p_char(after_i[idx]) {
            out.push_str(m);
        } else {
            out.push(after_i[idx]);
        }
        idx += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_letter_rakar_cases() {
        assert_eq!(preeti_to_unicode("/fli^«o"), "राष्ट्रिय");
        assert_eq!(preeti_to_unicode("*«fOe/"), "ड्राइभर");
        assert_eq!(preeti_to_unicode("^«s"), "ट्रक");
        assert_eq!(preeti_to_unicode("k[i&"), "पृष्ठ");

        assert_eq!(unicode_to_preeti("राष्ट्रिय"), "/fli^«o");
        assert_eq!(unicode_to_preeti("ट्रक"), "^«s");
        assert_eq!(unicode_to_preeti("ड्राइभर"), "*«fOe/");
        assert_eq!(unicode_to_preeti("पृष्ठ"), "k[i&");
    }
}
