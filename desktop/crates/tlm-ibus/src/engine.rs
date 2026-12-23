//! Pure-Rust IBus transliteration state machine linked directly to `tlm-core`.
//!
//! Handles underlined preedit composition, 5-item candidate lookup table, number-key (`1`-`5`)
//! and arrow-key selection, Escape raw-Roman fallback, previous-word context scoring,
//! and `learned.tsv` persistence.

use crate::config;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tlm_core::Engine;

/// X11 / IBus keysym constants.
pub const KEY_BACKSPACE: u32 = 0xff08;
pub const KEY_TAB: u32 = 0xff09;
pub const KEY_RETURN: u32 = 0xff0d;
pub const KEY_ESCAPE: u32 = 0xff1b;
pub const KEY_SPACE: u32 = 0x0020;
pub const KEY_UP: u32 = 0xff52;
pub const KEY_DOWN: u32 = 0xff54;
pub const KEY_LEFT: u32 = 0xff51;
pub const KEY_RIGHT: u32 = 0xff53;
pub const KEY_PAGE_UP: u32 = 0xff55;
pub const KEY_PAGE_DOWN: u32 = 0xff56;

/// IBus modifier state masks.
pub const MOD_CONTROL_MASK: u32 = 1 << 2;
pub const MOD_MOD1_MASK: u32 = 1 << 3; // Alt
pub const MOD_SUPER_MASK: u32 = 1 << 26;
pub const MOD_RELEASE_MASK: u32 = 1 << 30;

pub const MAX_CANDIDATES: usize = 5;

/// Side effects to emit back to the IBus daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    CommitText(String),
    UpdatePreedit { text: String, cursor: u32 },
    HidePreedit,
    UpdateLookupTable { candidates: Vec<String>, cursor: u32 },
    HideLookupTable,
}

pub struct IbusEngineState {
    engine: Option<Engine>,
    data_dir: Option<PathBuf>,
    learned_path: PathBuf,
    user: Vec<(String, String)>,
    danda: bool,
    idle_secs: u64,
    last_used: Instant,
    preedit: String,
    candidates: Vec<String>,
    cursor: usize,
    prev_word: Option<String>,
}

impl IbusEngineState {
    pub fn new(data_dir: Option<PathBuf>, learned_path: PathBuf, danda: bool, idle_secs: u64) -> Self {
        let user = config::load_user_from(&learned_path);
        Self {
            engine: None,
            data_dir,
            learned_path,
            user,
            danda,
            idle_secs,
            last_used: Instant::now(),
            preedit: String::new(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
        }
    }

    #[cfg(test)]
    pub fn with_engine(engine: Engine, learned_path: PathBuf, danda: bool) -> Self {
        let user = config::load_user_from(&learned_path);
        let mut engine = engine;
        for (r, w) in &user {
            engine.learn(r, w);
        }
        Self {
            engine: Some(engine),
            data_dir: None,
            learned_path,
            user,
            danda,
            idle_secs: 30,
            last_used: Instant::now(),
            preedit: String::new(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
        }
    }

    #[cfg(test)]
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    #[cfg(test)]
    pub fn candidates(&self) -> &[String] {
        &self.candidates
    }

    #[cfg(test)]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Release model memory if idle for longer than `idle_secs` and no preedit is active.
    pub fn reclaim_if_idle(&mut self) -> bool {
        if self.engine.is_some()
            && self.preedit.is_empty()
            && self.last_used.elapsed() >= Duration::from_secs(self.idle_secs)
        {
            self.engine = None;
            tlm_core::release_memory();
            return true;
        }
        false
    }

    fn ensure_engine(&mut self) -> Option<&mut Engine> {
        self.last_used = Instant::now();
        if self.engine.is_none() {
            let dir = self.data_dir.as_ref()?;
            match Engine::load_dir(dir) {
                Ok(mut e) => {
                    for (r, w) in &self.user {
                        e.learn(r, w);
                    }
                    self.engine = Some(e);
                }
                Err(err) => {
                    eprintln!("tlm-ibus: failed to load model from {}: {err}", dir.display());
                    return None;
                }
            }
        }
        self.engine.as_mut()
    }

    fn refresh_candidates(&mut self) -> Vec<Action> {
        if self.preedit.is_empty() {
            self.candidates.clear();
            self.cursor = 0;
            return vec![Action::HidePreedit, Action::HideLookupTable];
        }
        let pre = self.preedit.clone();
        let prev = self.prev_word.clone();
        let cands = if let Some(engine) = self.ensure_engine() {
            if engine.is_word(&pre) {
                engine.suggest_with_context(&pre, prev.as_deref(), MAX_CANDIDATES)
            } else {
                vec![pre.clone()]
            }
        } else {
            vec![pre.clone()]
        };
        self.candidates = cands;
        self.cursor = 0;
        let mut actions = vec![Action::UpdatePreedit {
            text: self.preedit.clone(),
            cursor: self.preedit.chars().count() as u32,
        }];
        if !self.candidates.is_empty() {
            actions.push(Action::UpdateLookupTable {
                candidates: self.candidates.clone(),
                cursor: self.cursor as u32,
            });
        } else {
            actions.push(Action::HideLookupTable);
        }
        actions
    }

    fn record_pick(&mut self, roman: &str, chosen: &str) {
        let key = roman.to_ascii_lowercase();
        self.user.retain(|(r, _)| *r != key);
        self.user.push((key, chosen.to_string()));
        if let Some(e) = self.engine.as_mut() {
            e.learn(roman, chosen);
        }
        config::save_user_to(&self.learned_path, &self.user);
    }

    fn commit_index(&mut self, idx: usize, suffix: Option<char>, learn: bool) -> Vec<Action> {
        let roman = std::mem::take(&mut self.preedit);
        let chosen = self
            .candidates
            .get(idx)
            .cloned()
            .unwrap_or_else(|| roman.clone());
        self.candidates.clear();
        self.cursor = 0;

        if learn && !roman.is_empty() && chosen != roman {
            self.record_pick(&roman, &chosen);
        }

        let mut out = chosen.clone();
        if let Some(ch) = suffix {
            let mapped = if ch == '.'
                && self.danda
                && chosen
                    .chars()
                    .last()
                    .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
            {
                '।'
            } else {
                ch
            };
            out.push(mapped);
            if matches!(mapped, '।' | '.' | '?' | '!' | ';' | ':') {
                self.prev_word = None;
            } else {
                self.prev_word = Some(chosen);
            }
        } else {
            self.prev_word = Some(chosen);
        }

        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(out),
        ]
    }

    /// Process a key event. Returns `(handled, actions)`.
    pub fn process_key_event(&mut self, keyval: u32, state: u32) -> (bool, Vec<Action>) {
        // Ignore key releases
        if (state & MOD_RELEASE_MASK) != 0 {
            return (false, Vec::new());
        }

        // Ignore Ctrl / Alt / Super shortcuts; if preedit is active, commit raw/reset cleanly
        if (state & (MOD_CONTROL_MASK | MOD_MOD1_MASK | MOD_SUPER_MASK)) != 0 {
            return (false, Vec::new());
        }

        // ASCII letters: append to preedit and update candidates
        if (b'a' as u32..=b'z' as u32).contains(&keyval) || (b'A' as u32..=b'Z' as u32).contains(&keyval) {
            if self.preedit.len() < 40 {
                self.preedit.push(char::from_u32(keyval).unwrap());
            }
            return (true, self.refresh_candidates());
        }

        // When no preedit is active, handle standalone danda or pass through
        if self.preedit.is_empty() {
            if keyval == '.' as u32 && self.danda {
                if self
                    .prev_word
                    .as_deref()
                    .and_then(|w| w.chars().last())
                    .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
                {
                    self.prev_word = None;
                    return (true, vec![Action::CommitText("।".to_string())]);
                }
            }
            if matches!(keyval, KEY_RETURN | KEY_ESCAPE) {
                self.prev_word = None;
            }
            return (false, Vec::new());
        }

        // Active preedit handling:
        match keyval {
            KEY_BACKSPACE => {
                self.preedit.pop();
                (true, self.refresh_candidates())
            }
            KEY_ESCAPE => {
                let raw = std::mem::take(&mut self.preedit);
                self.candidates.clear();
                self.cursor = 0;
                self.prev_word = None;
                (
                    true,
                    vec![
                        Action::HidePreedit,
                        Action::HideLookupTable,
                        Action::CommitText(raw),
                    ],
                )
            }
            KEY_SPACE => {
                let learn = self.cursor > 0;
                (true, self.commit_index(self.cursor, Some(' '), learn))
            }
            KEY_RETURN => {
                let learn = self.cursor > 0;
                (true, self.commit_index(self.cursor, None, learn))
            }
            KEY_DOWN | KEY_PAGE_DOWN | KEY_TAB => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            KEY_UP | KEY_PAGE_UP => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + self.candidates.len() - 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            // Number keys '1'..'5' pick that candidate and learn the choice
            0x0031..=0x0035 => {
                let idx = (keyval - 0x0031) as usize;
                if idx < self.candidates.len() {
                    (true, self.commit_index(idx, None, true))
                } else {
                    (true, Vec::new())
                }
            }
            // Common punctuation commits the current candidate + punctuation
            0x002c | 0x002e | 0x003f | 0x0021 | 0x003b | 0x003a => {
                let ch = char::from_u32(keyval).unwrap();
                let learn = self.cursor > 0;
                (true, self.commit_index(self.cursor, Some(ch), learn))
            }
            KEY_LEFT | KEY_RIGHT => {
                // Keep preedit stable while arrowing
                (true, Vec::new())
            }
            _ => {
                // Any other printable key: commit current candidate and pass key through
                let actions = self.commit_index(self.cursor, None, self.cursor > 0);
                (false, actions)
            }
        }
    }

    pub fn candidate_clicked(&mut self, index: u32) -> Vec<Action> {
        let idx = index as usize;
        if self.preedit.is_empty() || idx >= self.candidates.len() {
            return Vec::new();
        }
        self.commit_index(idx, None, true)
    }

    pub fn cursor_up(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_UP, 0).1
    }

    pub fn cursor_down(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_DOWN, 0).1
    }

    pub fn reset(&mut self) -> Vec<Action> {
        self.prev_word = None;
        if self.preedit.is_empty() && self.candidates.is_empty() {
            return Vec::new();
        }
        self.preedit.clear();
        self.candidates.clear();
        self.cursor = 0;
        vec![Action::HidePreedit, Action::HideLookupTable]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn test_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    fn load_test_engine() -> Option<Engine> {
        let dir = test_data_dir();
        if !dir.join("s2s.tlmw").is_file() {
            return None;
        }
        Engine::load_dir(&dir).ok()
    }

    fn temp_learned(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tlm-ibus-{tag}-{}.tsv", std::process::id()))
    }

    #[test]
    fn preedit_lookup_and_space_commit() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("space");
        let _ = std::fs::remove_file(&lp);
        let mut st = IbusEngineState::with_engine(engine, lp.clone(), true);

        for ch in "namaste".chars() {
            let (handled, actions) = st.process_key_event(ch as u32, 0);
            assert!(handled);
            assert!(actions.iter().any(|a| matches!(a, Action::UpdatePreedit { .. })));
            assert!(actions.iter().any(|a| matches!(a, Action::UpdateLookupTable { .. })));
        }
        assert_eq!(st.preedit(), "namaste");
        assert!(!st.candidates().is_empty() && st.candidates().len() <= 5);
        assert_eq!(st.candidates()[0], "नमस्ते");

        // Key release must be ignored
        let (handled, actions) = st.process_key_event(KEY_SPACE, MOD_RELEASE_MASK);
        assert!(!handled);
        assert!(actions.is_empty());

        // Space commits candidate #1 + space
        let (handled, actions) = st.process_key_event(KEY_SPACE, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("नमस्ते ".to_string())));
        assert!(actions.contains(&Action::HidePreedit));
        assert!(actions.contains(&Action::HideLookupTable));
        assert!(st.preedit().is_empty());

        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn number_key_selection_persists_to_learned_tsv_and_promotes() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("learn");
        let _ = std::fs::remove_file(&lp);
        let mut st = IbusEngineState::with_engine(engine, lp.clone(), true);

        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert!(st.candidates().len() >= 3, "expected >=3 candidates for 'kam', got {:?}", st.candidates());
        let third = st.candidates()[2].clone();

        // Press '3' to commit candidate #3 and persist in learned.tsv
        let (handled, actions) = st.process_key_event('3' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText(third.clone())));
        assert!(Path::new(&lp).is_file(), "learned.tsv must be written");

        // Re-type 'kam': candidate #3 is now promoted to #1
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], third);

        // Fresh engine state loading the same learned.tsv also promotes it to #1
        let engine2 = load_test_engine().unwrap();
        let mut st2 = IbusEngineState::with_engine(engine2, lp.clone(), true);
        for ch in "kam".chars() {
            st2.process_key_event(ch as u32, 0);
        }
        assert_eq!(st2.candidates()[0], third);

        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn escape_commits_raw_roman_text_and_period_becomes_danda() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("esc");
        let _ = std::fs::remove_file(&lp);
        let mut st = IbusEngineState::with_engine(engine, lp.clone(), true);

        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (handled, actions) = st.process_key_event(KEY_ESCAPE, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("nepal".to_string())));

        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (handled, actions) = st.process_key_event('.' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("नेपाल।".to_string())));

        // Arrow navigation cycles through candidates
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.cursor(), 0);
        let (handled, _) = st.process_key_event(KEY_DOWN, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 1);
        let (handled, _) = st.process_key_event(KEY_UP, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 0);

        let _ = std::fs::remove_file(&lp);
    }
}
