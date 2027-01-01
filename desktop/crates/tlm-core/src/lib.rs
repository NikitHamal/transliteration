//! tlm-core: Romanized Nepali to Devanagari.
//!
//! A lexicon with phonetic keys and morphology proposes candidates, a small int8 transformer scores them and
//! beam-searches unknown words, and spelling rules pick the final form. No runtime dependencies.

mod freqtab;
mod hybrid;
mod keys;
mod lex;
mod lm;
mod net;
mod post;
pub mod preeti;
pub mod span;
mod texttools;

pub use freqtab::FreqTab;
pub use hybrid::{Hybrid, Kind, Ranked};
pub use keys::{alt_roman, dkey, norm_roman, norm_roman2, rkey};
pub use lex::Lex;
pub use lm::CompactLM;
pub use preeti::{preeti_to_unicode, unicode_to_preeti};
pub use texttools::TextTools;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const DEV_DIGITS: [char; 10] = ['०', '१', '२', '३', '४', '५', '६', '७', '८', '९'];
const NE_ABBREV: &[&str] = &["डा", "प्रा", "ई", "रू", "रु", "सं", "पं", "नं", "पृ", "स्व"];

fn is_devl(c: char) -> bool {
    matches!(c, '\u{0900}'..='\u{0963}' | '\u{0971}'..='\u{097F}')
}

fn prev_nonws_run(segs: &[post::Seg]) -> String {
    let mut start = segs.len();
    while start > 0 && !segs[start - 1].out.is_empty() && !segs[start - 1].out.chars().all(|c| c.is_whitespace()) {
        start -= 1;
    }
    let mut run = String::new();
    for g in &segs[start..] {
        run.push_str(&g.out);
    }
    run
}

fn is_nepali_abbrev(run: &str) -> bool {
    if run.is_empty() {
        return false;
    }
    if NE_ABBREV.contains(&run) {
        return true;
    }
    let mut parts = 0usize;
    for part in run.split('.') {
        if part.is_empty() || !part.chars().all(is_devl) {
            return false;
        }
        parts += 1;
    }
    parts >= 2
}

/// Converts an ASCII digit (`'0'`..=`'9'`) to its Devanagari numeral (`'०'`..=`'९'`).
pub const fn ascii_digit_to_devanagari(c: char) -> Option<char> {
    if c.is_ascii_digit() {
        Some(DEV_DIGITS[(c as u8 - b'0') as usize])
    } else {
        None
    }
}

pub struct Engine {
    h: Hybrid,
    user: HashMap<String, String>,
}

impl Engine {
    /// Engine with the model embedded in the binary (feature `bundled`).
    #[cfg(feature = "bundled")]
    pub fn bundled() -> Engine {
        let mut e = Engine::from_parts(
            include_str!("../../../data/lex_ne.tsv"),
            include_str!("../../../data/direct_ne.tsv"),
            include_str!("../../../data/model.meta"),
            include_bytes!("../../../data/s2s.tlmw").to_vec(),
        )
        .expect("bundled model is valid");
        let lm_raw = include_str!("../../../data/subword_lm.tsv");
        if !lm_raw.is_empty() {
            e.h = e.h.with_lm(Some(CompactLM::parse(lm_raw)));
        }
        let ft_raw = include_bytes!("../../../data/freq_ne.bin");
        if !ft_raw.is_empty() {
            if let Ok(ft) = FreqTab::parse(ft_raw) {
                e.h = e.h.with_freq_tab(Some(ft));
            }
        }
        e
    }

    pub fn from_parts(lex: &str, direct: &str, meta: &str, weights: Vec<u8>) -> Result<Engine, String> {
        Ok(Engine { h: Hybrid::new(lex, direct, meta, weights)?, user: HashMap::new() })
    }

    /// Loads `lex_ne.tsv`, `direct_ne.tsv`, `model.meta` and `s2s.tlmw` from a directory.
    pub fn load_dir(dir: &Path) -> Result<Engine, String> {
        let lex_path = dir.join("lex_ne.tsv");
        // the lexicon text is parsed and dropped before the weights are read, which keeps the peak low
        let lex = Arc::new(Lex::parse(
            &std::fs::read_to_string(&lex_path).map_err(|e| format!("{}: {e}", lex_path.display()))?,
        ));
        Engine::load_dir_with_lex(dir, lex)
    }

    /// Loads `direct_ne.tsv`, `model.meta`, `s2s.tlmw`, optional `subword_lm.tsv`, and optional `freq_ne.bin` from a directory using an already parsed lexicon.
    pub fn load_dir_with_lex(dir: &Path, lex: Arc<Lex>) -> Result<Engine, String> {
        let text = |n: &str| std::fs::read_to_string(dir.join(n)).map_err(|e| format!("{}: {e}", dir.join(n).display()));
        let weights = std::fs::read(dir.join("s2s.tlmw")).map_err(|e| format!("s2s.tlmw: {e}"))?;
        let lm = std::fs::read_to_string(dir.join("subword_lm.tsv"))
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| CompactLM::parse(&s));
        let ft = load_freq_tab(dir);
        let h = Hybrid::with_lex(lex, &text("direct_ne.tsv")?, &text("model.meta")?, weights)?
            .with_lm(lm)
            .with_freq_tab(ft);
        Ok(Engine { h, user: HashMap::new() })
    }

    pub fn model_name(&self) -> Option<&str> {
        self.h.model_name()
    }

    pub fn has_context_lm(&self) -> bool {
        self.h.has_lm()
    }

    pub fn has_freq_tab(&self) -> bool {
        self.h.has_freq_tab()
    }

    pub fn lex(&self) -> Arc<Lex> {
        self.h.lex()
    }

    pub fn word_count(&self) -> usize {
        self.h.word_count()
    }

    /// Remember the word the user chose for this roman spelling.
    pub fn learn(&mut self, roman: &str, word: &str) {
        self.user.insert(roman.to_ascii_lowercase(), word.to_string());
    }

    pub fn forget(&mut self, roman: &str) {
        self.user.remove(&roman.to_ascii_lowercase());
    }

    pub fn clear_learned(&mut self) {
        self.user.clear();
    }

    pub fn learned(&self) -> impl Iterator<Item = (&String, &String)> {
        self.user.iter()
    }

    /// True when a typed token should be converted (not an acronym, number or known English word).
    pub fn is_word(&self, token: &str) -> bool {
        self.h.is_word(token)
    }

    /// True when the token should stay in Latin script (base keep, active chat keep tier, or acronym).
    pub fn keeps_latin(&self, token: &str) -> bool {
        self.h.keeps_latin(token)
    }

    /// Whether the chat slang keep tier (`keep_tiers.chat`) is currently enabled (enabled by default).
    pub fn chat_keep(&self) -> bool {
        self.h.chat_keep()
    }

    /// Toggle the chat slang keep tier at runtime without reloading the model.
    pub fn set_chat_keep(&self, enabled: bool) {
        self.h.set_chat_keep(enabled);
    }

    pub fn is_definitive(&self, roman: &str) -> bool {
        self.h.is_definitive(&roman.to_ascii_lowercase())
    }

    /// Up to `n` Devanagari candidates, best first.
    pub fn suggest(&self, roman: &str, n: usize) -> Vec<String> {
        self.suggest_with_context(roman, None, n)
    }

    /// Up to `n` Devanagari candidates, optionally reranked using the previous Devanagari word.
    pub fn suggest_with_context(&self, roman: &str, prev_word: Option<&str>, n: usize) -> Vec<String> {
        self.suggest_in_with_context(roman, prev_word, n, false)
    }

    /// Like [`suggest`](Self::suggest); `sentence` ranks the way multi-word input is ranked.
    pub fn suggest_in(&self, roman: &str, n: usize, sentence: bool) -> Vec<String> {
        self.suggest_in_with_context(roman, None, n, sentence)
    }

    fn suggest_in_with_context(&self, roman: &str, prev_word: Option<&str>, n: usize, sentence: bool) -> Vec<String> {
        if !roman.chars().any(|c| c.is_ascii_alphabetic()) {
            return vec![roman.to_string()];
        }
        let mut out: Vec<String> = Vec::with_capacity(n + 1);
        if let Some(w) = self.user.get(&roman.to_ascii_lowercase()) {
            out.push(w.clone());
        }
        for r in self.h.rank_with_context(roman, prev_word, sentence) {
            if !out.contains(&r.word) {
                out.push(r.word);
            }
        }
        out.truncate(n.max(1));
        out
    }

    /// Single best conversion of one roman word.
    pub fn best(&self, roman: &str) -> String {
        self.suggest(roman, 1).into_iter().next().unwrap_or_else(|| roman.to_string())
    }

    /// Tokenizes running text into `(token, is_roman_candidate)` pairs.
    pub fn tokenize_text(text: &str) -> Vec<(String, bool)> {
        let cs: Vec<char> = text.chars().collect();
        let mut raw_toks: Vec<(String, bool)> = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            let starts_digit_word = cs[i].is_ascii_digit() && {
                let mut k = i + 1;
                while k < cs.len() && cs[k].is_ascii_digit() {
                    k += 1;
                }
                cs.get(k).is_some_and(|c| c.is_ascii_alphabetic())
            };
            if cs[i].is_ascii_alphabetic() || starts_digit_word {
                let mut j = i;
                while j < cs.len() {
                    if cs[j].is_ascii_alphanumeric()
                        || cs[j] == '_'
                        || ((cs[j] == '\'' || cs[j] == '\u{2019}')
                            && cs.get(j + 1).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_'))
                        || (cs[j] == '-'
                            && j > i
                            && cs[j - 1] != '-'
                            && cs.get(j + 1).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_'))
                    {
                        j += 1;
                    } else {
                        break;
                    }
                }
                raw_toks.push((cs[i..j].iter().collect(), true));
                i = j;
            } else if cs[i].is_whitespace() {
                let mut j = i;
                while j < cs.len() && cs[j].is_whitespace() {
                    j += 1;
                }
                raw_toks.push((cs[i..j].iter().collect(), false));
                i = j;
            } else if cs[i].is_ascii_digit() {
                let mut j = i;
                while j < cs.len() && (cs[j].is_ascii_digit() || ((cs[j] == '.' || cs[j] == ',') && cs.get(j + 1).is_some_and(|c| c.is_ascii_digit()))) {
                    j += 1;
                }
                raw_toks.push((cs[i..j].iter().collect(), false));
                i = j;
            } else {
                raw_toks.push((cs[i].to_string(), false));
                i += 1;
            }
        }
        raw_toks
    }

    /// Expands any non-kept hyphenated Latin token back into `[part, "-", part, ...]`.
    pub fn expand_tokens_with<F>(raw_toks: Vec<(String, bool)>, keeps_latin: F) -> Vec<(String, bool)>
    where
        F: Fn(&str) -> bool,
    {
        let mut out = Vec::with_capacity(raw_toks.len());
        for (tok, is_alpha) in raw_toks {
            if is_alpha && tok.contains('-') && !keeps_latin(&tok) {
                for (pi, part) in tok.split('-').enumerate() {
                    if pi > 0 {
                        out.push(("-".to_string(), false));
                    }
                    let part_alpha = part.chars().any(|c| c.is_ascii_alphabetic());
                    out.push((part.to_string(), part_alpha));
                }
            } else {
                out.push((tok, is_alpha));
            }
        }
        out
    }

    /// Converts running text with Nepali grammar (Byakaran) agreement and Padayog/Padabiyog joining.
    /// Roman words are converted, digits become Devanagari digits, and a full stop after Devanagari becomes a danda.
    pub fn convert_text(&self, text: &str) -> String {
        let raw_toks = Self::expand_tokens_with(Self::tokenize_text(text), |tok| self.h.keeps_latin(tok));
        let en_mask = self.h.english_clause_mask(&raw_toks);
        let has_ft = self.h.has_freq_tab();
        let sentence = raw_toks
            .iter()
            .enumerate()
            .filter(|(idx, (t, is_alpha))| {
                (*is_alpha && !en_mask[*idx] && self.is_word(t))
                    || (has_ft && t.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric()))
            })
            .count()
            >= 2;
        let mut segs: Vec<post::Seg> = Vec::with_capacity(raw_toks.len());
        for (idx, (tok, is_alpha)) in raw_toks.iter().enumerate() {
            if *is_alpha && !en_mask[idx] && self.is_word(tok) {
                let out = self.suggest_in(tok, 1, sentence).into_iter().next().unwrap_or_else(|| tok.clone());
                segs.push(post::Seg { src: tok.clone(), out, word: true });
            } else if !*is_alpha && tok.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                let out: String = tok.chars().map(|c| ascii_digit_to_devanagari(c).unwrap_or(c)).collect();
                segs.push(post::Seg { src: tok.clone(), out, word: false });
            } else if tok == "." {
                let nxt_ws = raw_toks.get(idx + 1).is_none_or(|(n, _)| n.chars().all(|c| c.is_whitespace()));
                let prev_devl = segs
                    .iter()
                    .rev()
                    .take_while(|g| !g.out.contains('\n'))
                    .find(|g| !g.out.chars().all(|c| c.is_whitespace()))
                    .is_some_and(|g| g.out.chars().last().is_some_and(is_devl));
                let out = if nxt_ws && prev_devl && !is_nepali_abbrev(&prev_nonws_run(&segs)) {
                    "।".to_string()
                } else {
                    ".".to_string()
                };
                segs.push(post::Seg { src: tok.clone(), out, word: false });
            } else {
                segs.push(post::Seg { src: tok.clone(), out: tok.clone(), word: false });
            }
        }
        post::postprocess(&mut segs, &self.h)
    }
}

fn load_freq_tab(dir: &Path) -> Option<FreqTab> {
    load_freq_tab_with_warn(dir, |msg| eprintln!("{msg}"))
}

fn load_freq_tab_with_warn<F: FnMut(&str)>(dir: &Path, mut warn: F) -> Option<FreqTab> {
    let freq_path = dir.join("freq_ne.bin");
    match std::fs::read(&freq_path) {
        Ok(bytes) if bytes.is_empty() => {
            warn(&format!(
                "tlm-core: warning: {} is empty; falling back to legacy v10 ranking without v11 frequency table",
                freq_path.display()
            ));
            None
        }
        Ok(bytes) => match FreqTab::parse(&bytes) {
            Ok(ft) => Some(ft),
            Err(err) => {
                warn(&format!(
                    "tlm-core: warning: failed to parse {} ({err}); falling back to legacy v10 ranking without v11 frequency table",
                    freq_path.display()
                ));
                None
            }
        },
        Err(err) => {
            warn(&format!(
                "tlm-core: warning: could not read {} ({err}); falling back to legacy v10 ranking without v11 frequency table",
                freq_path.display()
            ));
            None
        }
    }
}

#[cfg(test)]
mod freq_tab_load_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tlm_core_freq_test_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn minimal_valid_freq_tab_bytes() -> Vec<u8> {
        let mut bytes = Vec::with_capacity(28 + 12 * 2);
        bytes.extend_from_slice(&0x3146_4c54u32.to_le_bytes()); // "TLF1"
        bytes.extend_from_slice(&0u32.to_le_bytes()); // seed
        bytes.extend_from_slice(&0u32.to_le_bytes()); // word_count
        bytes.extend_from_slice(&4u32.to_le_bytes()); // seg_len (power of two)
        bytes.extend_from_slice(&1u32.to_le_bytes()); // segs -> (1 + 2) * 4 = 12 slots
        bytes.extend_from_slice(&0.0f32.to_le_bytes()); // base
        bytes.extend_from_slice(&1.0f32.to_le_bytes()); // step
        bytes.resize(28 + 12 * 2, 0);
        bytes
    }

    #[test]
    fn missing_freq_ne_bin_warns_and_returns_none() {
        let dir = make_temp_dir("missing");
        let mut warnings = Vec::new();
        let ft = load_freq_tab_with_warn(&dir, |msg| warnings.push(msg.to_string()));
        assert!(ft.is_none());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("freq_ne.bin"), "got: {}", warnings[0]);
        assert!(warnings[0].contains("v10"), "got: {}", warnings[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_freq_ne_bin_warns_and_returns_none() {
        let dir = make_temp_dir("empty");
        std::fs::write(dir.join("freq_ne.bin"), b"").unwrap();
        let mut warnings = Vec::new();
        let ft = load_freq_tab_with_warn(&dir, |msg| warnings.push(msg.to_string()));
        assert!(ft.is_none());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("empty"), "got: {}", warnings[0]);
        assert!(warnings[0].contains("v10"), "got: {}", warnings[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_freq_ne_bin_warns_and_returns_none() {
        let dir = make_temp_dir("corrupt");
        std::fs::write(dir.join("freq_ne.bin"), b"not-a-valid-freq-table-payload-1234567890").unwrap();
        let mut warnings = Vec::new();
        let ft = load_freq_tab_with_warn(&dir, |msg| warnings.push(msg.to_string()));
        assert!(ft.is_none());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("failed to parse"), "got: {}", warnings[0]);
        assert!(warnings[0].contains("v10"), "got: {}", warnings[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_freq_ne_bin_loads_without_warning() {
        let dir = make_temp_dir("valid");
        std::fs::write(dir.join("freq_ne.bin"), minimal_valid_freq_tab_bytes()).unwrap();
        let mut warnings = Vec::new();
        let ft = load_freq_tab_with_warn(&dir, |msg| warnings.push(msg.to_string()));
        assert!(ft.is_some());
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod digit_tests {
    use super::*;

    #[test]
    fn ascii_digit_to_devanagari_maps_all_digits_and_rejects_non_digits() {
        let expected = [
            ('0', '०'),
            ('1', '१'),
            ('2', '२'),
            ('3', '३'),
            ('4', '४'),
            ('5', '५'),
            ('6', '६'),
            ('7', '७'),
            ('8', '८'),
            ('9', '९'),
        ];
        for (ascii, dev) in expected {
            assert_eq!(ascii_digit_to_devanagari(ascii), Some(dev));
        }
        for non_digit in ['a', 'Z', '!', '.', '/', ' ', '०', '९'] {
            assert_eq!(ascii_digit_to_devanagari(non_digit), None);
        }
    }
}

#[cfg(all(test, feature = "bundled"))]
mod tests {
    use super::*;

    #[test]
    fn common_words() {
        let e = Engine::bundled();
        assert!(e.word_count() > 100_000);
        assert!(e.has_freq_tab(), "v11 bundled engine should load freq_ne.bin");
        assert_eq!(e.convert_text("ma"), "म");
        assert!(e.suggest("ma", 5).contains(&"म".to_string()));
        assert_eq!(e.best("nepal"), "नेपाल");
        assert!(e.suggest("namaste", 5).contains(&"नमस्ते".to_string()));
        assert_eq!(e.best("ramro"), "राम्रो");
        assert_eq!(e.best("ali"), "अलि");
        assert_eq!(e.best("baje"), "बजे");
        assert_eq!(e.best("ki"), "कि");
        assert_eq!(e.convert_text("ki"), "कि");
    }

    #[test]
    fn unknown_words_use_the_model() {
        let e = Engine::bundled();
        assert!(!e.best("kathmandubasi").is_empty());
        assert_eq!(e.convert_text("2080 sal"), "२०८० साल");
    }

    #[test]
    fn learning_wins() {
        let mut e = Engine::bundled();
        e.learn("kam", "कम");
        assert_eq!(e.best("kam"), "कम");
    }
}

/// Hands freed heap pages back to the OS (glibc only). Call after dropping an engine.
pub fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: plain libc call without pointers.
        unsafe {
            malloc_trim(0);
        }
    }
}
