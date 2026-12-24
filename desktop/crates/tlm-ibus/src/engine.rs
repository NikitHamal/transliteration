//! Pure-Rust IBus transliteration state machine linked directly to `tlm-core`.
//!
//! Handles underlined preedit composition, 5-item candidate lookup table, number-key (`1`-`5`)
//! and arrow-key selection, Escape raw-Roman fallback, previous-word context scoring,
//! and `learned.tsv` persistence.

use crate::config::{self, OutputFormat};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tlm_core::span::SpanBuffer;
use tlm_core::Engine;

/// X11 / IBus keysym constants.
pub const KEY_BACKSPACE: u32 = 0xff08;
pub const KEY_TAB: u32 = 0xff09;
pub const KEY_RETURN: u32 = 0xff0d;
pub const KEY_KP_ENTER: u32 = 0xff8d;
pub const KEY_ESCAPE: u32 = 0xff1b;
pub const KEY_SPACE: u32 = 0x0020;
pub const KEY_HOME: u32 = 0xff50;
pub const KEY_LEFT: u32 = 0xff51;
pub const KEY_UP: u32 = 0xff52;
pub const KEY_RIGHT: u32 = 0xff53;
pub const KEY_DOWN: u32 = 0xff54;
pub const KEY_PAGE_UP: u32 = 0xff55;
pub const KEY_PAGE_DOWN: u32 = 0xff56;
pub const KEY_END: u32 = 0xff57;
pub const KEY_INSERT: u32 = 0xff63;
pub const KEY_DELETE: u32 = 0xffff;

/// IBus modifier state masks.
pub const MOD_CONTROL_MASK: u32 = 1 << 2;
pub const MOD_MOD1_MASK: u32 = 1 << 3; // Alt
pub const MOD_SUPER_MASK: u32 = 1 << 26;
pub const MOD_RELEASE_MASK: u32 = 1 << 30;

/// IBus panel property keys and constants.
pub const PROP_OUTPUT_FORMAT: &str = "tlm.output_format";
pub const PROP_DANDA: &str = "tlm.danda";
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const PROP_TYPE_TOGGLE: u32 = 1;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const PROP_STATE_UNCHECKED: u32 = 0;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const PROP_STATE_CHECKED: u32 = 1;

pub const MAX_CANDIDATES: usize = 5;

/// State of a toggleable IBus panel property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelProperty {
    pub key: String,
    pub label: String,
    pub symbol: String,
    pub tooltip: String,
    pub checked: bool,
}

/// Side effects to emit back to the IBus daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    CommitText(String),
    UpdatePreedit { text: String, cursor: u32 },
    HidePreedit,
    UpdateLookupTable { candidates: Vec<String>, cursor: u32 },
    HideLookupTable,
    RegisterProperties(Vec<PanelProperty>),
    UpdateProperty(PanelProperty),
}

pub struct IbusEngineState {
    engine: Option<Engine>,
    data_dir: Option<PathBuf>,
    config_path: PathBuf,
    learned_path: PathBuf,
    user: Vec<(String, String)>,
    danda: bool,
    output_format: OutputFormat,
    idle_secs: u64,
    last_used: Instant,
    preedit: String,
    candidates: Vec<String>,
    cursor: usize,
    prev_word: Option<String>,
    span: SpanBuffer,
}

impl IbusEngineState {
    pub fn new(
        data_dir: Option<PathBuf>,
        config_path: PathBuf,
        learned_path: PathBuf,
        danda: bool,
        output_format: OutputFormat,
        idle_secs: u64,
    ) -> Self {
        let user = config::load_user_from(&learned_path);
        Self {
            engine: None,
            data_dir,
            config_path,
            learned_path,
            user,
            danda,
            output_format,
            idle_secs,
            last_used: Instant::now(),
            preedit: String::new(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
            span: SpanBuffer::default(),
        }
    }

    #[cfg(test)]
    pub fn with_engine(engine: Engine, learned_path: PathBuf, danda: bool) -> Self {
        let config_path = learned_path.with_file_name("config");
        Self::with_engine_and_config(engine, config_path, learned_path, danda, OutputFormat::Unicode)
    }

    #[cfg(test)]
    pub fn with_engine_and_config(
        engine: Engine,
        config_path: PathBuf,
        learned_path: PathBuf,
        danda: bool,
        output_format: OutputFormat,
    ) -> Self {
        let user = config::load_user_from(&learned_path);
        let mut engine = engine;
        for (r, w) in &user {
            engine.learn(r, w);
        }
        Self {
            engine: Some(engine),
            data_dir: None,
            config_path,
            learned_path,
            user,
            danda,
            output_format,
            idle_secs: 30,
            last_used: Instant::now(),
            preedit: String::new(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
            span: SpanBuffer::default(),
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

    #[cfg(test)]
    pub fn danda(&self) -> bool {
        self.danda
    }

    #[cfg(test)]
    pub fn output_format(&self) -> OutputFormat {
        self.output_format
    }

    #[cfg(test)]
    pub fn prev_word(&self) -> Option<&str> {
        self.prev_word.as_deref()
    }

    fn output_format_property(&self) -> PanelProperty {
        PanelProperty {
            key: PROP_OUTPUT_FORMAT.to_string(),
            label: "Preeti Output".to_string(),
            symbol: if self.output_format.is_preeti() {
                "P".to_string()
            } else {
                "ने".to_string()
            },
            tooltip: "Switch between Unicode Devanagari and Preeti output".to_string(),
            checked: self.output_format.is_preeti(),
        }
    }

    fn danda_property(&self) -> PanelProperty {
        PanelProperty {
            key: PROP_DANDA.to_string(),
            label: "Danda (।) on Period".to_string(),
            symbol: "।".to_string(),
            tooltip: "Convert period (.) to Devanagari danda (।)".to_string(),
            checked: self.danda,
        }
    }

    pub fn register_properties(&self) -> Vec<Action> {
        vec![Action::RegisterProperties(vec![
            self.output_format_property(),
            self.danda_property(),
        ])]
    }

    pub fn focus_in(&mut self) -> Vec<Action> {
        self.span.clear();
        self.register_properties()
    }

    pub fn property_activate(&mut self, prop_name: &str, _prop_state: u32) -> Vec<Action> {
        let updated = match prop_name {
            PROP_OUTPUT_FORMAT => {
                self.output_format = if self.output_format.is_preeti() {
                    OutputFormat::Unicode
                } else {
                    OutputFormat::Preeti
                };
                self.output_format_property()
            }
            PROP_DANDA => {
                self.danda = !self.danda;
                self.danda_property()
            }
            _ => return Vec::new(),
        };

        if let Err(err) = config::update_settings_at(&self.config_path, self.danda, self.output_format) {
            eprintln!("tlm-ibus: failed to save config to {}: {err}", self.config_path.display());
        }

        vec![Action::UpdateProperty(updated)]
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

    fn format_output(&self, text: String) -> String {
        if self.output_format.is_preeti() {
            tlm_core::unicode_to_preeti(&text)
        } else {
            text
        }
    }

    fn commit_raw(&mut self, suffix: Option<char>) -> Vec<Action> {
        let mut raw = std::mem::take(&mut self.preedit);
        self.candidates.clear();
        self.cursor = 0;
        self.prev_word = None;
        if let Some(ch) = suffix {
            raw.push(ch);
        }
        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(raw),
        ]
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
            if mapped == '।' {
                self.span.clear();
            }
        } else {
            self.prev_word = Some(chosen);
        }

        let committed = self.format_output(out);
        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(committed),
        ]
    }

    /// Process a key event. Returns `(handled, actions)`.
    pub fn process_key_event(&mut self, keyval: u32, state: u32) -> (bool, Vec<Action>) {
        // Ignore key releases
        if (state & MOD_RELEASE_MASK) != 0 {
            return (false, Vec::new());
        }

        // Ignore Ctrl / Alt / Super shortcuts; clear span tracking cleanly
        if (state & (MOD_CONTROL_MASK | MOD_MOD1_MASK | MOD_SUPER_MASK)) != 0 {
            self.span.clear();
            return (false, Vec::new());
        }

        // ASCII letters: track span and append to preedit unless inside a guarded span
        if (b'a' as u32..=b'z' as u32).contains(&keyval) || (b'A' as u32..=b'Z' as u32).contains(&keyval) {
            let ch = char::from_u32(keyval).unwrap();
            self.span.push(ch);
            if self.span.is_guarded() {
                if !self.preedit.is_empty() {
                    let actions = self.commit_raw(None);
                    return (false, actions);
                }
                return (false, Vec::new());
            }
            if self.preedit.len() < 40 {
                self.preedit.push(ch);
            }
            return (true, self.refresh_candidates());
        }

        // When no preedit is active, handle standalone danda, span tracking, or pass through
        if self.preedit.is_empty() {
            match keyval {
                KEY_BACKSPACE => {
                    self.span.pop();
                    return (false, Vec::new());
                }
                KEY_SPACE
                | KEY_TAB
                | KEY_RETURN
                | KEY_KP_ENTER
                | KEY_ESCAPE
                | KEY_LEFT
                | KEY_RIGHT
                | KEY_UP
                | KEY_DOWN
                | KEY_PAGE_UP
                | KEY_PAGE_DOWN
                | KEY_HOME
                | KEY_END
                | KEY_DELETE
                | KEY_INSERT => {
                    self.span.clear();
                    if matches!(keyval, KEY_RETURN | KEY_KP_ENTER | KEY_ESCAPE) {
                        self.prev_word = None;
                    }
                    return (false, Vec::new());
                }
                0x0021..=0x007e => {
                    let ch = char::from_u32(keyval).unwrap();
                    if ch == '.' && self.danda && !self.span.should_skip_delimiter('.') {
                        if self
                            .prev_word
                            .as_deref()
                            .and_then(|w| w.chars().last())
                            .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
                        {
                            self.prev_word = None;
                            self.span.clear();
                            let danda = self.format_output("।".to_string());
                            return (true, vec![Action::CommitText(danda)]);
                        }
                    }
                    self.span.push(ch);
                    return (false, Vec::new());
                }
                _ => return (false, Vec::new()),
            }
        }

        // Active preedit handling:
        match keyval {
            KEY_BACKSPACE => {
                self.preedit.pop();
                self.span.pop();
                (true, self.refresh_candidates())
            }
            KEY_ESCAPE => {
                self.span.clear();
                (true, self.commit_raw(None))
            }
            KEY_SPACE => {
                let skip = self.span.should_skip_delimiter(' ');
                self.span.clear();
                if skip {
                    (true, self.commit_raw(Some(' ')))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, Some(' '), learn))
                }
            }
            KEY_RETURN | KEY_KP_ENTER => {
                let skip = self.span.is_guarded();
                self.span.clear();
                if skip {
                    (true, self.commit_raw(None))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, None, learn))
                }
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
                    self.span.clear();
                    (true, self.commit_index(idx, None, true))
                } else {
                    (true, Vec::new())
                }
            }
            // Common punctuation commits the current candidate + punctuation (unless guarded)
            0x002c | 0x002e | 0x003f | 0x0021 | 0x003b | 0x003a => {
                let ch = char::from_u32(keyval).unwrap();
                let skip = self.span.should_skip_delimiter(ch);
                self.span.push(ch);
                if skip {
                    (true, self.commit_raw(Some(ch)))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, Some(ch), learn))
                }
            }
            KEY_LEFT | KEY_RIGHT => {
                // Keep preedit stable while arrowing
                (true, Vec::new())
            }
            _ => {
                // Any other printable key: track span and skip transliteration if span becomes guarded
                if (0x0021..=0x007e).contains(&keyval) {
                    let ch = char::from_u32(keyval).unwrap();
                    self.span.push(ch);
                    if self.span.is_guarded() {
                        let actions = self.commit_raw(None);
                        return (false, actions);
                    }
                } else {
                    self.span.clear();
                }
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
        self.span.clear();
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
        self.span.clear();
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

    fn temp_config(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tlm-ibus-{tag}-{}.cfg", std::process::id()))
    }

    /// Simulates typing ASCII characters through IBus: handled keys emit `CommitText` actions,
    /// while unhandled keys are forwarded directly to the client application.
    fn simulate_typing(st: &mut IbusEngineState, input: &str) -> String {
        let mut out = String::new();
        for ch in input.chars() {
            let keyval = if ch == ' ' { KEY_SPACE } else { ch as u32 };
            let (handled, actions) = st.process_key_event(keyval, 0);
            for action in actions {
                if let Action::CommitText(t) = action {
                    out.push_str(&t);
                }
            }
            if !handled {
                out.push(ch);
            }
        }
        out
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

    #[test]
    fn guarded_spans_preserve_urls_domains_emails_mentions_and_paths() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("span");
        let _ = std::fs::remove_file(&lp);
        let mut st = IbusEngineState::with_engine(engine, lp.clone(), true);

        for sample in [
            "https://example.com ",
            "www.nepal.gov.np ",
            "user@example.com ",
            "/usr/local/bin ",
            "@nepal ",
            "#namaste ",
        ] {
            let typed = simulate_typing(&mut st, sample);
            assert_eq!(typed, sample, "guarded span should stay raw ASCII for {sample:?}");
            assert!(st.preedit().is_empty());
        }

        // Normal Nepali typing still works right after guarded spans
        let normal = simulate_typing(&mut st, "nepal. ");
        assert_eq!(normal, "नेपाल। ");

        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn preeti_config_converts_committed_words_and_standalone_danda() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("preeti");
        let cp = temp_config("preeti");
        let _ = std::fs::remove_file(&lp);
        let _ = std::fs::remove_file(&cp);

        std::fs::write(&cp, "danda=1\noutput_format=preeti\n").unwrap();
        let cfg = config::load_from(&cp);
        assert_eq!(cfg.output_format, OutputFormat::Preeti);

        let mut st = IbusEngineState::with_engine_and_config(
            engine,
            cp.clone(),
            lp.clone(),
            cfg.danda,
            cfg.output_format,
        );

        // Word + space commits Preeti while keeping prev_word in Unicode Devanagari
        let committed_word = simulate_typing(&mut st, "nepal ");
        assert_eq!(committed_word, tlm_core::unicode_to_preeti("नेपाल "));
        assert_eq!(st.prev_word(), Some("नेपाल"));

        // Standalone period after Unicode prev_word converts danda through unicode_to_preeti
        let (handled, actions) = st.process_key_event('.' as u32, 0);
        assert!(handled);
        assert_eq!(
            actions,
            vec![Action::CommitText(tlm_core::unicode_to_preeti("।"))]
        );

        // Word + period converts both word and danda through unicode_to_preeti
        let committed_sentence = simulate_typing(&mut st, "namaste.");
        assert_eq!(committed_sentence, tlm_core::unicode_to_preeti("नमस्ते।"));

        // Learning still stores Unicode Devanagari in learned.tsv
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let chosen_unicode = st.candidates()[1].clone();
        let (handled, actions) = st.process_key_event('2' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText(tlm_core::unicode_to_preeti(&chosen_unicode))));
        let learned = config::load_user_from(&lp);
        assert!(learned.iter().any(|(r, w)| r == "kam" && w == &chosen_unicode));

        let _ = std::fs::remove_file(&lp);
        let _ = std::fs::remove_file(&cp);
    }

    #[test]
    fn property_activate_toggles_settings_emits_update_and_preserves_config_keys() {
        let Some(engine) = load_test_engine() else {
            return;
        };
        let lp = temp_learned("props");
        let cp = temp_config("props");
        let _ = std::fs::remove_file(&lp);
        let _ = std::fs::remove_file(&cp);

        std::fs::write(
            &cp,
            "enabled=1\ndanda=1\nidle_secs=45\noutput_format=unicode\nexcluded_apps=code,kitty\n",
        )
        .unwrap();

        let mut st = IbusEngineState::with_engine_and_config(
            engine,
            cp.clone(),
            lp.clone(),
            true,
            OutputFormat::Unicode,
        );

        // Register properties returns both toggle controls
        let reg = st.register_properties();
        assert_eq!(reg.len(), 1);
        let Action::RegisterProperties(props) = &reg[0] else {
            panic!("expected RegisterProperties action");
        };
        assert_eq!(props.len(), 2);
        assert_eq!(props[0].key, PROP_OUTPUT_FORMAT);
        assert!(!props[0].checked);
        assert_eq!(props[1].key, PROP_DANDA);
        assert!(props[1].checked);

        // Toggle Preeti output on
        let actions = st.property_activate(PROP_OUTPUT_FORMAT, PROP_STATE_CHECKED);
        assert_eq!(st.output_format(), OutputFormat::Preeti);
        assert!(matches!(
            actions.as_slice(),
            [Action::UpdateProperty(p)] if p.key == PROP_OUTPUT_FORMAT && p.checked
        ));

        // Toggle danda off
        let actions = st.property_activate(PROP_DANDA, PROP_STATE_UNCHECKED);
        assert!(!st.danda());
        assert!(matches!(
            actions.as_slice(),
            [Action::UpdateProperty(p)] if p.key == PROP_DANDA && !p.checked
        ));

        // Verify config file updated danda and output_format while keeping unrelated keys
        let raw = std::fs::read_to_string(&cp).unwrap();
        assert!(raw.contains("enabled=1\n"));
        assert!(raw.contains("idle_secs=45\n"));
        assert!(raw.contains("excluded_apps=code,kitty\n"));
        assert!(raw.contains("danda=0\n"));
        assert!(raw.contains("output_format=preeti\n"));

        // Idle memory reclamation must preserve toggled settings
        st.last_used = Instant::now() - Duration::from_secs(60);
        assert!(st.reclaim_if_idle());
        assert!(!st.danda());
        assert_eq!(st.output_format(), OutputFormat::Preeti);

        let _ = std::fs::remove_file(&lp);
        let _ = std::fs::remove_file(&cp);
    }
}
