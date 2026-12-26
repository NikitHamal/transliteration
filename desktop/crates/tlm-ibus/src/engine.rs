//! Pure-Rust IBus transliteration state machine linked directly to `tlm-core`.
//!
//! Handles underlined preedit composition, 5-item candidate lookup table, number-key (`1`-`5`)
//! and arrow-key selection, Escape raw-Roman fallback, URL/email/path span guards,
//! Preeti output conversion, panel property toggles, previous-word context scoring,
//! per-context state isolation, and `learned.tsv` persistence.

use crate::config::{self, Config, OutputFormat};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tlm_core::span::{is_guarded_span, SpanBuffer};
use tlm_core::Engine;

/// X11 / IBus keysym constants.
pub const KEY_BACKSPACE: u32 = 0xff08;
pub const KEY_TAB: u32 = 0xff09;
pub const KEY_RETURN: u32 = 0xff0d;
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
pub const KEY_DELETE: u32 = 0xffff;

/// IBus modifier state masks.
pub const MOD_CONTROL_MASK: u32 = 1 << 2;
pub const MOD_MOD1_MASK: u32 = 1 << 3; // Alt
pub const MOD_SUPER_MASK: u32 = 1 << 26;
pub const MOD_RELEASE_MASK: u32 = 1 << 30;

/// IBus panel property keys, types, and states.
pub const PROP_PREETI: &str = "tlm.preeti";
pub const PROP_DANDA: &str = "tlm.danda";
pub const PROP_CLEAR_LEARNED: &str = "tlm.clear_learned";
pub const PROP_TYPE_NORMAL: u32 = 0;
pub const PROP_TYPE_TOGGLE: u32 = 1;
pub const PROP_STATE_UNCHECKED: u32 = 0;
pub const PROP_STATE_CHECKED: u32 = 1;

pub const MAX_CANDIDATES: usize = 5;

/// Descriptor for an IBus panel property (toggle or normal action).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelProperty {
    pub key: &'static str,
    pub prop_type: u32,
    pub label: &'static str,
    pub tooltip: &'static str,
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
    Notify { title: String, body: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelLoadError {
    Missing,
    LoadFailed,
    AlreadyNotified,
}

fn missing_model_notification() -> (&'static str, &'static str) {
    (
        "Language data missing",
        "Nepali language files could not be found. Reinstall Nepali typing or restore the language data folder, then restart your input method.",
    )
}

fn model_load_notification() -> (&'static str, &'static str) {
    (
        "Could not load language data",
        "Nepali language files could not be loaded. Reinstall Nepali typing or restore the language data folder, then restart your input method.",
    )
}

fn is_modifier_keysym(keyval: u32) -> bool {
    (0xffe1..=0xffee).contains(&keyval) || matches!(keyval, 0xfe03 | 0xfe08 | 0xfe0a | 0xfe0c)
}

fn is_ascii_printable(keyval: u32) -> Option<char> {
    if (0x0021..=0x007e).contains(&keyval) {
        char::from_u32(keyval)
    } else {
        None
    }
}

enum EngineBackend {
    Real(Engine),
    #[cfg(test)]
    Mock(tests::MockEngine),
}

impl EngineBackend {
    fn is_word(&self, token: &str) -> bool {
        match self {
            Self::Real(e) => e.is_word(token),
            #[cfg(test)]
            Self::Mock(m) => m.is_word(token),
        }
    }

    fn suggest_with_context(&self, roman: &str, prev_word: Option<&str>, n: usize) -> Vec<String> {
        match self {
            Self::Real(e) => e.suggest_with_context(roman, prev_word, n),
            #[cfg(test)]
            Self::Mock(m) => m.suggest_with_context(roman, prev_word, n),
        }
    }

    fn learn(&mut self, roman: &str, word: &str) {
        match self {
            Self::Real(e) => e.learn(roman, word),
            #[cfg(test)]
            Self::Mock(m) => m.learn(roman, word),
        }
    }

    fn forget(&mut self, roman: &str) {
        match self {
            Self::Real(e) => e.forget(roman),
            #[cfg(test)]
            Self::Mock(m) => m.forget(roman),
        }
    }

    fn clear_learned(&mut self) {
        match self {
            Self::Real(e) => e.clear_learned(),
            #[cfg(test)]
            Self::Mock(m) => m.clear_learned(),
        }
    }
}

/// Shared engine resources (lazy-loaded model, learned words, settings, and idle timer)
/// shared across all per-window `IbusEngineState` instances.
pub struct SharedEngine {
    backend: Option<EngineBackend>,
    data_dir: Option<PathBuf>,
    config_path: PathBuf,
    learned_path: PathBuf,
    user: Vec<(String, String)>,
    config: Config,
    last_used: Instant,
    active_preedits: usize,
    model_error_notified: bool,
}

impl SharedEngine {
    pub fn new(
        data_dir: Option<PathBuf>,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
    ) -> Self {
        let user = config::load_user_from(&learned_path);
        Self {
            backend: None,
            data_dir,
            config_path,
            learned_path,
            user,
            config: cfg,
            last_used: Instant::now(),
            active_preedits: 0,
            model_error_notified: false,
        }
    }

    #[cfg(test)]
    fn with_backend(
        backend: EngineBackend,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
    ) -> Self {
        let user = config::load_user_from(&learned_path);
        let mut backend = backend;
        for (r, w) in &user {
            backend.learn(r, w);
        }
        Self {
            backend: Some(backend),
            data_dir: None,
            config_path,
            learned_path,
            user,
            config: cfg,
            last_used: Instant::now(),
            active_preedits: 0,
            model_error_notified: false,
        }
    }

    /// Release model memory if idle for longer than `idle_secs` and no context has an active preedit.
    pub fn reclaim_if_idle(&mut self) -> bool {
        if self.backend.is_some()
            && self.active_preedits == 0
            && self.last_used.elapsed() >= Duration::from_secs(self.config.idle_secs)
        {
            self.backend = None;
            tlm_core::release_memory();
            return true;
        }
        false
    }

    fn ensure_engine(&mut self) -> Result<&mut EngineBackend, ModelLoadError> {
        self.last_used = Instant::now();
        if self.backend.is_none() {
            let Some(dir) = self.data_dir.as_ref() else {
                eprintln!("tlm-ibus: language data directory not found");
                return if !self.model_error_notified {
                    self.model_error_notified = true;
                    Err(ModelLoadError::Missing)
                } else {
                    Err(ModelLoadError::AlreadyNotified)
                };
            };
            match Engine::load_dir(dir) {
                Ok(mut e) => {
                    for (r, w) in &self.user {
                        e.learn(r, w);
                    }
                    self.backend = Some(EngineBackend::Real(e));
                    self.model_error_notified = false;
                }
                Err(err) => {
                    eprintln!("tlm-ibus: failed to load model from {}: {err}", dir.display());
                    return if !self.model_error_notified {
                        self.model_error_notified = true;
                        Err(ModelLoadError::LoadFailed)
                    } else {
                        Err(ModelLoadError::AlreadyNotified)
                    };
                }
            }
        }
        Ok(self.backend.as_mut().unwrap())
    }

    fn record_pick(&mut self, roman: &str, chosen: &str) {
        let key = roman.to_ascii_lowercase();
        self.user.retain(|(r, _)| r.to_ascii_lowercase() != key);
        self.user.push((key, chosen.to_string()));
        if let Some(e) = self.backend.as_mut() {
            e.learn(roman, chosen);
        }
        config::save_user_to(&self.learned_path, &self.user);
    }

    #[allow(dead_code)]
    pub fn forget(&mut self, roman: &str) -> bool {
        let removed = config::forget_user_to(&self.learned_path, &mut self.user, roman);
        if let Some(e) = self.backend.as_mut() {
            e.forget(roman);
        }
        removed
    }

    pub fn clear_learned(&mut self) -> usize {
        let cleared = config::clear_user_to(&self.learned_path, &mut self.user);
        if let Some(e) = self.backend.as_mut() {
            e.clear_learned();
        }
        cleared
    }

    pub fn panel_properties(&self) -> Vec<PanelProperty> {
        vec![
            PanelProperty {
                key: PROP_PREETI,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Preeti Output",
                tooltip: "Output Nepali text in Preeti encoding instead of Unicode",
                checked: self.config.output_format.is_preeti(),
            },
            PanelProperty {
                key: PROP_DANDA,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Convert '.' to Danda (।)",
                tooltip: "Convert period to Nepali danda after Devanagari words",
                checked: self.config.danda,
            },
            PanelProperty {
                key: PROP_CLEAR_LEARNED,
                prop_type: PROP_TYPE_NORMAL,
                label: "Clear Learned Words",
                tooltip: "Forget all learned Nepali word choices",
                checked: false,
            },
        ]
    }

    pub fn activate_property(
        &mut self,
        prop_name: &str,
        prop_state: u32,
    ) -> (Option<PanelProperty>, Vec<Action>) {
        let checked = prop_state == PROP_STATE_CHECKED;
        match prop_name {
            PROP_PREETI => {
                self.config.output_format = if checked {
                    OutputFormat::Preeti
                } else {
                    OutputFormat::Unicode
                };
            }
            PROP_DANDA => {
                self.config.danda = checked;
            }
            PROP_CLEAR_LEARNED => {
                let cleared = self.clear_learned();
                let body = if cleared == 0 {
                    "No learned words were saved.".to_string()
                } else if cleared == 1 {
                    "Removed 1 learned word.".to_string()
                } else {
                    format!("Removed {cleared} learned words.")
                };
                return (
                    None,
                    vec![Action::Notify {
                        title: "Learned words cleared".to_string(),
                        body,
                    }],
                );
            }
            _ => return (None, Vec::new()),
        }
        let _ = config::save_to(&self.config_path, &self.config);
        let updated = self
            .panel_properties()
            .into_iter()
            .find(|p| p.key == prop_name);
        (updated, Vec::new())
    }

    #[cfg(test)]
    pub fn config(&self) -> &Config {
        &self.config
    }

    #[cfg(test)]
    pub fn is_loaded(&self) -> bool {
        self.backend.is_some()
    }
}

/// Isolated per-input-context state owned by a single `IbusEngineObject`.
pub struct IbusEngineState {
    shared: Arc<Mutex<SharedEngine>>,
    preedit: String,
    span: SpanBuffer,
    candidates: Vec<String>,
    cursor: usize,
    prev_word: Option<String>,
    has_active_preedit: bool,
}

impl Drop for IbusEngineState {
    fn drop(&mut self) {
        if self.has_active_preedit {
            if let Ok(mut shared) = self.shared.lock() {
                shared.active_preedits = shared.active_preedits.saturating_sub(1);
            }
            self.has_active_preedit = false;
        }
    }
}

impl IbusEngineState {
    pub fn new(shared: Arc<Mutex<SharedEngine>>) -> Self {
        Self {
            shared,
            preedit: String::new(),
            span: SpanBuffer::default(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
            has_active_preedit: false,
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
    pub fn prev_word(&self) -> Option<&str> {
        self.prev_word.as_deref()
    }

    pub fn panel_properties(&self) -> Vec<PanelProperty> {
        self.shared.lock().unwrap().panel_properties()
    }

    pub fn activate_property(
        &self,
        prop_name: &str,
        prop_state: u32,
    ) -> (Option<PanelProperty>, Vec<Action>) {
        self.shared
            .lock()
            .unwrap()
            .activate_property(prop_name, prop_state)
    }

    fn sync_preedit_active(&mut self) {
        let now_active = !self.preedit.is_empty();
        if now_active != self.has_active_preedit {
            if let Ok(mut shared) = self.shared.lock() {
                if now_active {
                    shared.active_preedits += 1;
                } else {
                    shared.active_preedits = shared.active_preedits.saturating_sub(1);
                }
            }
            self.has_active_preedit = now_active;
        }
    }

    fn refresh_candidates(&mut self) -> Vec<Action> {
        self.sync_preedit_active();
        if self.preedit.is_empty() {
            self.candidates.clear();
            self.cursor = 0;
            return vec![Action::HidePreedit, Action::HideLookupTable];
        }
        let pre = self.preedit.clone();
        let prev = self.prev_word.clone();
        let mut notify_action = None;
        let cands = {
            let mut shared = self.shared.lock().unwrap();
            match shared.ensure_engine() {
                Ok(engine) => {
                    if engine.is_word(&pre) {
                        engine.suggest_with_context(&pre, prev.as_deref(), MAX_CANDIDATES)
                    } else {
                        vec![pre.clone()]
                    }
                }
                Err(ModelLoadError::Missing) => {
                    let (title, body) = missing_model_notification();
                    notify_action = Some(Action::Notify {
                        title: title.to_string(),
                        body: body.to_string(),
                    });
                    vec![pre.clone()]
                }
                Err(ModelLoadError::LoadFailed) => {
                    let (title, body) = model_load_notification();
                    notify_action = Some(Action::Notify {
                        title: title.to_string(),
                        body: body.to_string(),
                    });
                    vec![pre.clone()]
                }
                Err(ModelLoadError::AlreadyNotified) => vec![pre.clone()],
            }
        };
        self.candidates = cands;
        self.cursor = 0;
        let mut actions = Vec::with_capacity(3);
        if let Some(note) = notify_action {
            actions.push(note);
        }
        actions.push(Action::UpdatePreedit {
            text: self.preedit.clone(),
            cursor: self.preedit.chars().count() as u32,
        });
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

    fn commit_raw(&mut self, suffix: Option<char>) -> Vec<Action> {
        let mut raw = std::mem::take(&mut self.preedit);
        self.candidates.clear();
        self.cursor = 0;
        self.prev_word = None;
        self.sync_preedit_active();
        if let Some(ch) = suffix {
            raw.push(ch);
        }
        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(raw),
        ]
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
        self.sync_preedit_active();

        let (danda, output_format) = {
            let mut shared = self.shared.lock().unwrap();
            if learn && !roman.is_empty() && chosen != roman {
                shared.record_pick(&roman, &chosen);
            }
            (shared.config.danda, shared.config.output_format)
        };

        let mut out = chosen.clone();
        if let Some(ch) = suffix {
            let mapped = if ch == '.'
                && danda
                && chosen
                    .chars()
                    .last()
                    .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
            {
                '।'
            } else {
                ch
            };
            if mapped == '।' {
                self.span.clear();
            }
            out.push(mapped);
            if matches!(mapped, '।' | '.' | '?' | '!' | ';' | ':') {
                self.prev_word = None;
            } else {
                self.prev_word = Some(chosen.clone());
            }
        } else {
            self.prev_word = Some(chosen.clone());
        }

        if output_format.is_preeti() && chosen != roman {
            out = tlm_core::unicode_to_preeti(&out);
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

        // Ignore standalone modifier keys (Shift, Control, Alt, Super, CapsLock, etc.)
        if is_modifier_keysym(keyval) {
            return (false, Vec::new());
        }

        // On Ctrl / Alt / Super shortcuts, clear any active preedit and hide lookup table before passing through
        if (state & (MOD_CONTROL_MASK | MOD_MOD1_MASK | MOD_SUPER_MASK)) != 0 {
            let actions = self.reset();
            return (false, actions);
        }

        // ASCII letters: track span; bypass transliteration when inside a guarded span
        if (b'a' as u32..=b'z' as u32).contains(&keyval)
            || (b'A' as u32..=b'Z' as u32).contains(&keyval)
        {
            let ch = char::from_u32(keyval).unwrap();
            self.span.push(ch);
            if self.span.is_guarded() {
                let actions = if !self.preedit.is_empty() {
                    self.commit_raw(None)
                } else {
                    Vec::new()
                };
                return (false, actions);
            }
            if self.preedit.len() < 40 {
                self.preedit.push(ch);
            }
            return (true, self.refresh_candidates());
        }

        // When no preedit is active, track span, handle standalone danda, or pass through
        if self.preedit.is_empty() {
            if keyval == '.' as u32 {
                let (danda, output_format) = {
                    let shared = self.shared.lock().unwrap();
                    (shared.config.danda, shared.config.output_format)
                };
                let skip = self.span.should_skip_delimiter('.');
                self.span.push('.');
                if danda
                    && !skip
                    && self
                        .prev_word
                        .as_deref()
                        .and_then(|w| w.chars().last())
                        .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
                {
                    self.prev_word = None;
                    let text = if output_format.is_preeti() {
                        tlm_core::unicode_to_preeti("।")
                    } else {
                        "।".to_string()
                    };
                    return (true, vec![Action::CommitText(text)]);
                }
                return (false, Vec::new());
            }
            if keyval == KEY_BACKSPACE {
                self.span.pop();
                return (false, Vec::new());
            }
            if matches!(
                keyval,
                KEY_SPACE
                    | KEY_RETURN
                    | KEY_TAB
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
            ) {
                self.span.clear();
                if matches!(keyval, KEY_RETURN | KEY_ESCAPE) {
                    self.prev_word = None;
                }
                return (false, Vec::new());
            }
            if let Some(ch) = is_ascii_printable(keyval) {
                self.span.push(ch);
                if matches!(ch, '?' | '!' | ';' | ':') {
                    self.prev_word = None;
                }
            }
            return (false, Vec::new());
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
            KEY_RETURN => {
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
                if let Some(ch) = is_ascii_printable(keyval) {
                    let mut next_span = self.span.as_str().to_string();
                    next_span.push(ch);
                    let guard_now = self.span.is_guarded() || is_guarded_span(&next_span);
                    self.span.push(ch);
                    let actions = if guard_now {
                        self.commit_raw(None)
                    } else {
                        self.commit_index(self.cursor, None, self.cursor > 0)
                    };
                    (false, actions)
                } else {
                    self.span.clear();
                    let actions = self.commit_index(self.cursor, None, self.cursor > 0);
                    (false, actions)
                }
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
        self.sync_preedit_active();
        vec![Action::HidePreedit, Action::HideLookupTable]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;

    pub(super) struct MockEngine {
        dict: HashMap<String, Vec<String>>,
        learned: HashMap<String, String>,
    }

    impl MockEngine {
        fn new() -> Self {
            let mut dict = HashMap::new();
            dict.insert("namaste".into(), vec!["नमस्ते".into(), "नमस्तै".into()]);
            dict.insert("nepal".into(), vec!["नेपाल".into(), "नेपाल्".into()]);
            dict.insert("kam".into(), vec!["काम".into(), "कम".into(), "कम्".into()]);
            dict.insert("ram".into(), vec!["राम".into(), "रम".into()]);
            dict.insert("rastriya".into(), vec!["राष्ट्रिय".into()]);
            dict.insert("trak".into(), vec!["ट्रक".into()]);
            dict.insert("foo".into(), vec!["फु".into()]);
            dict.insert("bar".into(), vec!["बार".into()]);
            dict.insert("com".into(), vec!["कम".into()]);
            dict.insert("gov".into(), vec!["गोभ".into()]);
            dict.insert("np".into(), vec!["एनपी".into()]);
            dict.insert("https".into(), vec!["एचटिटिपिएस".into()]);
            dict.insert("www".into(), vec!["डब्ल्यु".into()]);
            dict.insert("handle".into(), vec!["ह्यान्डल".into()]);
            dict.insert("usr".into(), vec!["युएसआर".into()]);
            dict.insert("local".into(), vec!["लोकल".into()]);
            dict.insert("bin".into(), vec!["बिन".into()]);
            Self {
                dict,
                learned: HashMap::new(),
            }
        }

        pub(super) fn is_word(&self, token: &str) -> bool {
            self.dict.contains_key(&token.to_ascii_lowercase())
        }

        pub(super) fn suggest_with_context(
            &self,
            roman: &str,
            _prev_word: Option<&str>,
            n: usize,
        ) -> Vec<String> {
            let key = roman.to_ascii_lowercase();
            let mut out = Vec::new();
            if let Some(w) = self.learned.get(&key) {
                out.push(w.clone());
            }
            if let Some(cands) = self.dict.get(&key) {
                for c in cands {
                    if !out.contains(c) {
                        out.push(c.clone());
                    }
                }
            }
            if out.is_empty() {
                out.push(roman.to_string());
            }
            out.truncate(n.max(1));
            out
        }

        pub(super) fn learn(&mut self, roman: &str, word: &str) {
            self.learned.insert(roman.to_ascii_lowercase(), word.to_string());
        }

        pub(super) fn forget(&mut self, roman: &str) {
            self.learned.remove(&roman.to_ascii_lowercase());
        }

        pub(super) fn clear_learned(&mut self) {
            self.learned.clear();
        }
    }

    fn temp_path(tag: &str, ext: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tlm-ibus-{tag}-{}.{ext}", std::process::id()))
    }

    fn mock_shared(tag: &str, cfg: Config) -> (Arc<Mutex<SharedEngine>>, PathBuf, PathBuf) {
        let cp = temp_path(tag, "cfg");
        let lp = temp_path(tag, "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
        let shared = Arc::new(Mutex::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            cfg,
        )));
        (shared, cp, lp)
    }

    fn type_str(st: &mut IbusEngineState, s: &str) -> String {
        let mut out = String::new();
        for ch in s.chars() {
            let (handled, actions) = st.process_key_event(ch as u32, 0);
            for a in actions {
                if let Action::CommitText(t) = a {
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
        let (shared, cp, lp) = mock_shared("space", Config::default());
        let mut st = IbusEngineState::new(shared);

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

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn number_key_selection_persists_to_learned_tsv_and_promotes() {
        let (shared, cp, lp) = mock_shared("learn", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert!(st.candidates().len() >= 3);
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

        // Fresh shared engine loading the same learned.tsv also promotes it to #1
        let shared2 = Arc::new(Mutex::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            Config::default(),
        )));
        let mut st2 = IbusEngineState::new(shared2);
        for ch in "kam".chars() {
            st2.process_key_event(ch as u32, 0);
        }
        assert_eq!(st2.candidates()[0], third);

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn escape_commits_raw_roman_text_and_period_becomes_danda() {
        let (shared, cp, lp) = mock_shared("esc", Config::default());
        let mut st = IbusEngineState::new(shared);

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

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn ctrl_alt_super_shortcuts_clear_preedit_and_hide_lookup_table() {
        let (shared, cp, lp) = mock_shared("shortcuts", Config::default());
        let mut st = IbusEngineState::new(shared);

        for (mod_mask, key) in [
            (MOD_CONTROL_MASK, 'c' as u32),
            (MOD_MOD1_MASK, KEY_TAB),
            (MOD_SUPER_MASK, KEY_SPACE),
        ] {
            for ch in "namaste".chars() {
                st.process_key_event(ch as u32, 0);
            }
            assert_eq!(st.preedit(), "namaste");
            assert!(!st.candidates().is_empty());

            let (handled, actions) = st.process_key_event(key, mod_mask);
            assert!(!handled, "shortcut key must pass through unhandled");
            assert!(actions.contains(&Action::HidePreedit));
            assert!(actions.contains(&Action::HideLookupTable));
            assert!(st.preedit().is_empty());
            assert!(st.candidates().is_empty());
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn urls_emails_handles_hashtags_and_paths_bypass_transliteration_and_danda() {
        let (shared, cp, lp) = mock_shared("guards", Config::default());
        let mut st = IbusEngineState::new(shared);

        for input in [
            "https://example.com ",
            "www.nepal.gov.np ",
            "ram@nepal.com ",
            "@handle ",
            "#nepal ",
            "/usr/local/bin ",
            "foo/bar ",
        ] {
            let emitted = type_str(&mut st, input);
            assert_eq!(emitted, input, "guarded span must stay raw ASCII: {input:?}");
        }

        // Normal Nepali word after guarded spans still transliterates and converts '.' to danda
        let normal = type_str(&mut st, "namaste.");
        assert_eq!(normal, "नमस्ते।");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn preeti_output_converts_committed_devanagari_and_leaves_raw_ascii_untouched() {
        let cfg = Config {
            danda: true,
            idle_secs: 30,
            output_format: OutputFormat::Preeti,
        };
        let (shared, cp, lp) = mock_shared("preeti", cfg);
        let mut st = IbusEngineState::new(shared);

        assert_eq!(type_str(&mut st, "rastriya "), "/fli^«o ");
        assert_eq!(type_str(&mut st, "trak."), "^«s.");
        // Guarded URL stays raw ASCII even in Preeti mode
        assert_eq!(type_str(&mut st, "https://example.com "), "https://example.com ");
        // Escape raw fallback stays raw ASCII even in Preeti mode
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (_, actions) = st.process_key_event(KEY_ESCAPE, 0);
        assert!(actions.contains(&Action::CommitText("nepal".to_string())));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn property_activate_updates_and_persists_settings() {
        let (shared, cp, lp) = mock_shared("props", Config::default());
        let st = IbusEngineState::new(Arc::clone(&shared));

        let props = st.panel_properties();
        assert_eq!(props.len(), 3);
        assert_eq!(props[0].prop_type, PROP_TYPE_TOGGLE);
        assert!(!props[0].checked); // Preeti off
        assert_eq!(props[1].prop_type, PROP_TYPE_TOGGLE);
        assert!(props[1].checked); // Danda on
        assert_eq!(props[2].key, PROP_CLEAR_LEARNED);
        assert_eq!(props[2].prop_type, PROP_TYPE_NORMAL);
        assert!(!props[2].checked);

        // Enable Preeti via PropertyActivate
        let (updated, actions) = st.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        let updated = updated.expect("preeti property should update");
        assert!(updated.checked);
        assert!(actions.is_empty());
        assert_eq!(shared.lock().unwrap().config().output_format, OutputFormat::Preeti);

        // Disable Danda via PropertyActivate
        let (updated, actions) = st.activate_property(PROP_DANDA, PROP_STATE_UNCHECKED);
        let updated = updated.expect("danda property should update");
        assert!(!updated.checked);
        assert!(actions.is_empty());
        assert!(!shared.lock().unwrap().config().danda);

        // Persisted to config file
        let reloaded = config::load_from(&cp);
        assert_eq!(reloaded.output_format, OutputFormat::Preeti);
        assert!(!reloaded.danda);

        // Verify plain-language panel labels contain no internal names
        for p in st.panel_properties() {
            for forbidden in ["tlm-ibus", "tlm-desktop", "s2s.tlmw", "TransliterationLM"] {
                assert!(!p.label.contains(forbidden));
                assert!(!p.tooltip.contains(forbidden));
            }
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn clear_learned_property_resets_loaded_engine_disk_and_notifies() {
        let (shared, cp, lp) = mock_shared("clear-loaded", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Learn candidate #3 ("कम्") for "kam"
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");
        let third = st.candidates()[2].clone();
        let (handled, _) = st.process_key_event('3' as u32, 0);
        assert!(handled);

        // Confirm it is promoted in memory and persisted on disk
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], third);
        st.reset();
        assert_eq!(config::load_user_from(&lp), vec![("kam".into(), third.clone())]);

        // Activate "Clear Learned Words" from the IBus panel
        let (updated, actions) = st.activate_property(PROP_CLEAR_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            Action::Notify { title, body } => {
                assert_eq!(title, "Learned words cleared");
                assert!(body.contains("1"));
                for forbidden in ["tlm-ibus", "learned.tsv", "TransliterationLM"] {
                    assert!(!title.contains(forbidden) && !body.contains(forbidden));
                }
            }
            other => panic!("expected Notify action, got {other:?}"),
        }

        // Disk and in-memory engine are both cleared; default ranking is restored
        assert!(config::load_user_from(&lp).is_empty());
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn forget_and_clear_learned_work_while_backend_is_unloaded() {
        let cp = temp_path("clear-unloaded", "cfg");
        let lp = temp_path("clear-unloaded", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        config::save_user_to(
            &lp,
            &[
                ("kam".to_string(), "कम".to_string()),
                ("nepal".to_string(), "नेपाल्".to_string()),
            ],
        );

        let shared = Arc::new(Mutex::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            Config::default(),
        )));
        assert!(!shared.lock().unwrap().is_loaded());

        // Single-word forget updates memory and disk without loading the backend
        assert!(shared.lock().unwrap().forget("KAM"));
        assert!(!shared.lock().unwrap().is_loaded());
        assert_eq!(
            config::load_user_from(&lp),
            vec![("nepal".to_string(), "नेपाल्".to_string())]
        );

        // Panel Clear Learned Words clears remaining entries without loading the backend
        let st = IbusEngineState::new(Arc::clone(&shared));
        let (updated, actions) = st.activate_property(PROP_CLEAR_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        assert!(!shared.lock().unwrap().is_loaded());
        assert!(config::load_user_from(&lp).is_empty());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn per_context_isolation_and_idle_reclamation() {
        let cfg = Config {
            danda: true,
            idle_secs: 0,
            output_format: OutputFormat::Unicode,
        };
        let (shared, cp, lp) = mock_shared("ctx", cfg);
        let mut ctx_a = IbusEngineState::new(Arc::clone(&shared));
        let mut ctx_b = IbusEngineState::new(Arc::clone(&shared));

        for ch in "namas".chars() {
            ctx_a.process_key_event(ch as u32, 0);
        }
        for ch in "nepal".chars() {
            ctx_b.process_key_event(ch as u32, 0);
        }
        assert_eq!(ctx_a.preedit(), "namas");
        assert_eq!(ctx_b.preedit(), "nepal");

        // Idle reclaim must NOT unload while any context has an active preedit
        assert!(!shared.lock().unwrap().reclaim_if_idle());
        assert!(shared.lock().unwrap().is_loaded());

        // Resetting ctx_a leaves ctx_b completely untouched
        let actions_a = ctx_a.reset();
        assert!(actions_a.contains(&Action::HidePreedit));
        assert!(ctx_a.preedit().is_empty());
        assert_eq!(ctx_b.preedit(), "nepal");
        assert_eq!(ctx_b.candidates()[0], "नेपाल");

        // Still active in ctx_b, so reclaim still holds off
        assert!(!shared.lock().unwrap().reclaim_if_idle());

        // Commit ctx_b and verify prev_word is isolated to ctx_b
        let (_, actions_b) = ctx_b.process_key_event(KEY_SPACE, 0);
        assert!(actions_b.contains(&Action::CommitText("नेपाल ".to_string())));
        assert_eq!(ctx_b.prev_word(), Some("नेपाल"));
        assert_eq!(ctx_a.prev_word(), None);

        // Now all contexts have empty preedit, so idle reclaim succeeds
        assert!(shared.lock().unwrap().reclaim_if_idle());
        assert!(!shared.lock().unwrap().is_loaded());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn missing_or_unreadable_model_emits_single_plain_language_notification() {
        let cp = temp_path("missing-model", "cfg");
        let lp = temp_path("missing-model", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        // Missing data_dir
        let shared = Arc::new(Mutex::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            Config::default(),
        )));
        let mut st = IbusEngineState::new(shared);

        let (_, actions1) = st.process_key_event('n' as u32, 0);
        let notes1: Vec<_> = actions1
            .iter()
            .filter(|a| matches!(a, Action::Notify { .. }))
            .collect();
        assert_eq!(notes1.len(), 1, "first failure must emit one notification");
        if let Action::Notify { title, body } = &notes1[0] {
            for forbidden in ["tlm-ibus", "s2s.tlmw", "TLM_DATA", "TransliterationLM"] {
                assert!(!title.contains(forbidden) && !body.contains(forbidden));
            }
        }

        // Subsequent keystrokes must not spam additional notifications
        let (_, actions2) = st.process_key_event('e' as u32, 0);
        assert!(
            !actions2.iter().any(|a| matches!(a, Action::Notify { .. })),
            "notification must be rate-limited"
        );

        // Unreadable / nonexistent directory also emits one notification
        let bad_dir = std::env::temp_dir().join(format!("tlm-nonexistent-{}", std::process::id()));
        let shared_bad = Arc::new(Mutex::new(SharedEngine::new(
            Some(bad_dir),
            cp.clone(),
            lp.clone(),
            Config::default(),
        )));
        let mut st_bad = IbusEngineState::new(shared_bad);
        let (_, bad_actions) = st_bad.process_key_event('a' as u32, 0);
        assert_eq!(
            bad_actions
                .iter()
                .filter(|a| matches!(a, Action::Notify { .. }))
                .count(),
            1
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }
}
