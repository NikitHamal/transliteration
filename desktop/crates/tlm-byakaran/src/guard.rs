//! Zero-false-positive post-processor (`byakaran_guard`) for Byakaran v0.1.
//!
//! Steps:
//! 1. Unicode NFC normalize, collapse whitespace (`\s+` -> `" "`), and strip leading/trailing whitespace.
//! 2. Replace trailing ASCII `|+` with `।` (preserving any space before `।`).
//! 3. Per whitespace token, strip trailing punctuation from `।,?!;:` and replace the bare word
//!    only if it appears in the 9-word `STRICT_GUARD_FIXES` table.

use unicode_normalization::UnicodeNormalization;

/// Zero-FP strict spelling fixes applied by `byakaran_guard`.
pub const STRICT_GUARD_FIXES: &[(&str, &str)] = &[
    ("राजनिती", "राजनीति"),
    ("राजनितिक", "राजनीतिक"),
    ("विध्यार्थी", "विद्यार्थी"),
    ("अन्तराष्ट्रिय", "अन्तर्राष्ट्रिय"),
    ("प्रतिकृया", "प्रतिक्रिया"),
    ("आवस्यक", "आवश्यक"),
    ("परिक्षा", "परीक्षा"),
    ("अध्यन", "अध्ययन"),
    ("राष्टिय", "राष्ट्रिय"),
];

const TRAILING_PUNCT: &[char] = &['।', ',', '?', '!', ';', ':'];

/// Normalize Nepali text: Unicode NFC, collapse whitespace (`\s+` -> `" "`), and trim.
pub fn normalize_ne(text: &str) -> String {
    let nfc: String = text.nfc().collect();
    let mut collapsed = String::with_capacity(nfc.len());
    let mut in_ws = false;
    for ch in nfc.chars() {
        if ch.is_whitespace() {
            if !collapsed.is_empty() {
                in_ws = true;
            }
        } else {
            if in_ws {
                collapsed.push(' ');
                in_ws = false;
            }
            collapsed.push(ch);
        }
    }
    collapsed
}

/// Apply the Byakaran v0.1 zero-FP guard to `text`.
pub fn byakaran_guard(text: &str) -> String {
    // 1. NFC normalize + collapse whitespace + strip
    let collapsed = normalize_ne(text);

    if collapsed.is_empty() {
        return collapsed;
    }

    // 2. Replace trailing ASCII `|+` with `।` (preserving any space before `।`)
    let mut normalized = if collapsed.ends_with('|') {
        let trimmed = collapsed.trim_end_matches('|');
        let mut s = String::with_capacity(trimmed.len() + '।'.len_utf8());
        s.push_str(trimmed);
        s.push('।');
        s
    } else {
        collapsed
    };

    // 3. Per whitespace token, strip trailing `।,?!;:` and apply 9-word strict fix map
    let mut out = String::with_capacity(normalized.len());
    for (idx, tok) in normalized.split(' ').enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let bare = tok.trim_end_matches(TRAILING_PUNCT);
        let suffix = &tok[bare.len()..];
        if let Some(&(_, replacement)) = STRICT_GUARD_FIXES.iter().find(|&&(k, _)| k == bare) {
            out.push_str(replacement);
            out.push_str(suffix);
        } else {
            out.push_str(tok);
        }
    }

    // Re-use capacity without extra work
    std::mem::swap(&mut normalized, &mut out);
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_fixes_all_9_strict_words_with_and_without_punct() {
        for &(bad, good) in STRICT_GUARD_FIXES {
            assert_eq!(byakaran_guard(bad), good);
            assert_eq!(byakaran_guard(&format!("{bad}।")), format!("{good}।"));
            assert_eq!(byakaran_guard(&format!("{bad},")), format!("{good},"));
            assert_eq!(byakaran_guard(&format!("{bad}?!")), format!("{good}?!"));
        }
    }

    #[test]
    fn guard_trailing_pipes_preserve_space() {
        assert_eq!(byakaran_guard("यो ठिक छ|"), "यो ठिक छ।");
        assert_eq!(byakaran_guard("यो ठिक छ |"), "यो ठिक छ ।");
        assert_eq!(byakaran_guard("यो ठिक छ |||"), "यो ठिक छ ।");
        assert_eq!(byakaran_guard("  आजको   परिक्षा  राम्रै  भयो | "), "आजको परीक्षा राम्रै भयो ।");
    }

    #[test]
    fn guard_zero_fp_preserves_valid_nepali_variants() {
        for &clean in &[
            "नेपाल एक सुन्दर देश हो।",
            "यो ठिक छ ।",
            "साथीहरु आए।",
            "शहर सफा छ।",
            "म काठमाण्डौ जान्छु।",
            "उनीहरू बिहानै विद्यालय गएका थिए।",
        ] {
            assert_eq!(byakaran_guard(clean), clean, "must not touch: {clean}");
        }
    }
}
