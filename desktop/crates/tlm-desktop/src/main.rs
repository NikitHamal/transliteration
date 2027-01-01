//! System-wide Nepali typing.
//!
//! Type a roman word in any app. A non-focus-stealing candidate popup shows up to five ranked
//! Devanagari suggestions near the caret. Press Space to commit the selected candidate, `1`-`5`
//! to pick a specific candidate (and remember the choice), arrows to move selection, or Escape
//! to keep the raw Roman text. The model is only in memory while you type and is released after
//! a short idle period.
//!
//! Ctrl+Alt+Space  turn conversion on or off
//! Ctrl+Alt+J      swap the last word for the next candidate (and remember the choice)
//! Ctrl+Alt+Z      put the last word back as typed
//!
//! Writing tool on selected Devanagari text (copied, rewritten on this machine, pasted back):
//! Ctrl+Alt+F      fix spelling and spacing
//! Preeti <-> Unicode conversion on selected text (instant, no model load):
//! Ctrl+Alt+U      convert Preeti to Unicode
//! Ctrl+Alt+P      convert Unicode to Preeti

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod caret;
mod config;
mod dict_editor;
mod hotkey_editor;
mod hotkeys;
mod icons;
mod key_hook;
mod notify;
mod os_context;
mod platform_ffi;
mod popup;
mod span;
mod welcome_dialog;

use dict_editor::{
    DictCommand, DictEditorState, DictEditorWindow, DictMutation, DictOutcome,
};
use enigo::{Direction, Enigo, Key as EKey, Keyboard, Settings};
use hotkey_editor::{EditorCommand, EditorOutcome, ShortcutEditorState, ShortcutEditorWindow};
use hotkeys::{
    format_optional_chord, HotkeyAction, HotkeyChord, HotkeyModifiers, HotkeyPreset, Hotkeys,
    ModifierTracker,
};
use icons::TrayState;
use key_hook::{GrabController, InputEvent, KeyDecision};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use notify::ErrorGate;
use popup::{CandidatePopup, PopupModel, SharedPopupBounds};
use rdev::Key;
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tao::event::{ElementState, Event, MouseButton, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tlm_core::{Engine, Lex, TextTools};
use tray_icon::{TrayIcon, TrayIconBuilder};
use welcome_dialog::{WelcomeCommand, WelcomeState, WelcomeWindow};

static INJECTING: AtomicBool = AtomicBool::new(false);
/// Any modifier (Shift, Ctrl, Alt, or Meta) still physically down
/// (the tools wait for them so the synthetic copy is a plain Ctrl+C / Cmd+C).
static MODS_DOWN: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
/// True while the worker has an active `Engine` loaded in memory.
static ENGINE_LOADED: AtomicBool = AtomicBool::new(false);
/// True while a `Job::Warm` request is queued or running on the worker.
static WARM_PENDING: AtomicBool = AtomicBool::new(false);

const IDLE_SUBMENU_TITLE: &str = "Save Memory After";
const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(350);
const MAX_RECENT_APPS: usize = 8;
const MAX_PAUSED_SUBMENU_APPS: usize = 12;
const MAX_LEARNED_SUBMENU_WORDS: usize = 15;

const IDLE_PRESETS: &[(&str, u64)] = &[
    ("15 seconds", 15),
    ("30 seconds", 30),
    ("1 minute", 60),
    ("5 minutes", 300),
    ("15 minutes", 900),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorKind {
    MissingData,
    ModelLoad,
    Injector,
    Listener,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct ActiveErrors {
    missing_data: bool,
    model_load: bool,
    injector: bool,
    listener: bool,
}

impl ActiveErrors {
    fn set(&mut self, kind: ErrorKind) {
        match kind {
            ErrorKind::MissingData => {
                self.missing_data = true;
                self.model_load = false;
            }
            ErrorKind::ModelLoad => {
                self.model_load = true;
                self.missing_data = false;
            }
            ErrorKind::Injector => self.injector = true,
            ErrorKind::Listener => self.listener = true,
        }
    }

    fn clear(&mut self, kind: ErrorKind) {
        match kind {
            ErrorKind::MissingData => self.missing_data = false,
            ErrorKind::ModelLoad => self.model_load = false,
            ErrorKind::Injector => self.injector = false,
            ErrorKind::Listener => self.listener = false,
        }
    }

    fn clear_data(&mut self) {
        self.missing_data = false;
        self.model_load = false;
    }

    fn has_any(&self) -> bool {
        self.missing_data || self.model_load || self.injector || self.listener
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn has_permission_error(&self) -> bool {
        self.injector || self.listener
    }

    fn summary(&self) -> Option<&'static str> {
        self.summary_for(cfg!(target_os = "macos"))
    }

    fn permission_summary_for(&self, is_macos: bool) -> Option<&'static str> {
        if self.injector {
            Some(if is_macos {
                "Accessibility permission needed"
            } else {
                "Cannot type Nepali text"
            })
        } else if self.listener {
            Some(if is_macos {
                "Keyboard permission needed"
            } else {
                "Cannot listen for shortcuts"
            })
        } else {
            None
        }
    }

    fn summary_for(&self, is_macos: bool) -> Option<&'static str> {
        if self.missing_data {
            Some("Language data missing")
        } else if self.model_load {
            Some("Could not load language data")
        } else if self.injector {
            Some(if is_macos {
                "Accessibility permission needed"
            } else {
                "Cannot type Nepali text"
            })
        } else if self.listener {
            Some(if is_macos {
                "Keyboard permission needed"
            } else {
                "Cannot listen for shortcuts"
            })
        } else {
            None
        }
    }
}

enum AppEvent {
    Menu(MenuEvent),
    ToggleChanged {
        enabled: bool,
        per_app_recorded: bool,
    },
    FocusChanged {
        app_id: Option<String>,
        display_name: Option<String>,
        paused_reason: Option<String>,
    },
    ErrorState(ErrorKind),
    ClearError(ErrorKind),
    ClearDataError,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    PermissionsGranted,
    LearnedWordsChanged(Vec<(String, String)>),
    ShowPopup(PopupModel),
    HidePopup,
    CaretUpdated,
    PopupClicked(usize),
    EditorCommand(EditorCommand),
    WelcomeCommand(WelcomeCommand),
    DictCommand(DictCommand),
    RecorderKeyCaptured {
        mods: HotkeyModifiers,
        key: Key,
    },
}

/// In-memory per-app Nepali/English input mode state shared between the key listener and UI loop.
struct PerAppInputState {
    remember_per_app: bool,
    default_enabled: bool,
    active_app: Option<String>,
    states: HashMap<String, bool>,
}

impl PerAppInputState {
    fn new(default_enabled: bool, remember_per_app: bool) -> Self {
        Self {
            remember_per_app,
            default_enabled,
            active_app: None,
            states: HashMap::new(),
        }
    }

    fn set_remember_per_app(&mut self, remember_per_app: bool) {
        self.remember_per_app = remember_per_app;
    }

    fn set_default_enabled(&mut self, default_enabled: bool) {
        self.default_enabled = default_enabled;
    }

    fn normalize_non_self(app_id: Option<&str>) -> Option<String> {
        let norm = os_context::normalize_app_id(app_id?);
        if norm.is_empty() || os_context::is_self_app(&norm) {
            None
        } else {
            Some(norm)
        }
    }

    /// Fast read-only check for whether a focus event requires switching the active per-app state.
    fn needs_focus_sync(&self, app_id: Option<&str>) -> bool {
        if !self.remember_per_app {
            return false;
        }
        let Some(norm) = Self::normalize_non_self(app_id) else {
            return false;
        };
        self.active_app.as_deref() != Some(norm.as_str())
    }

    /// Restores the remembered enabled state (or startup default for unseen apps) on a non-self app switch.
    /// Returns `None` when per-app memory is off, `app_id` is missing/self, or the focused app is unchanged.
    fn sync_focus(&mut self, app_id: Option<&str>) -> Option<bool> {
        if !self.remember_per_app {
            return None;
        }
        let norm = Self::normalize_non_self(app_id)?;
        if self.active_app.as_deref() == Some(norm.as_str()) {
            return None;
        }
        let restored = self.states.get(&norm).copied().unwrap_or(self.default_enabled);
        self.active_app = Some(norm);
        Some(restored)
    }

    /// Records a user toggle for the active non-self app when per-app memory is enabled.
    /// Returns `true` if the toggle was stored per-app, or `false` if it should be treated as global.
    fn record_toggle(&mut self, app_id: Option<&str>, enabled: bool) -> bool {
        if !self.remember_per_app {
            return false;
        }
        let Some(norm) = Self::normalize_non_self(app_id) else {
            return false;
        };
        self.states.insert(norm.clone(), enabled);
        self.active_app = Some(norm);
        true
    }
}

/// Restores `enabled_flag` from `per_app` when focus switches to a different non-self app.
/// Uses a read-lock fast path so steady-state typing never takes a write lock.
fn sync_enabled_for_focus(
    per_app: &RwLock<PerAppInputState>,
    app_id: Option<&str>,
    enabled_flag: &AtomicBool,
) -> Option<bool> {
    {
        let guard = per_app.read().unwrap_or_else(|e| e.into_inner());
        if !guard.needs_focus_sync(app_id) {
            return None;
        }
    }
    let restored = per_app
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .sync_focus(app_id);
    if let Some(next) = restored {
        enabled_flag.store(next, Ordering::SeqCst);
    }
    restored
}

/// Shared state for the active live candidate popup.
#[derive(Default)]
struct LiveState {
    roman: String,
    candidates: Vec<String>,
    selected: usize,
    forward_erase: usize,
    seq: u64,
}

impl LiveState {
    fn clear(&mut self) {
        self.roman.clear();
        self.candidates.clear();
        self.selected = 0;
        self.forward_erase = 0;
        self.seq = self.seq.wrapping_add(1);
    }

    fn page_start(&self) -> usize {
        (self.selected / popup::PAGE_SIZE) * popup::PAGE_SIZE
    }

    fn visible_count(&self) -> usize {
        self.candidates
            .len()
            .saturating_sub(self.page_start())
            .min(popup::PAGE_SIZE)
    }

    fn global_index_for_slot(&self, slot: usize) -> Option<usize> {
        if slot < self.visible_count() {
            Some(self.page_start() + slot)
        } else {
            None
        }
    }

    fn move_selection(&mut self, delta: isize, preeti: bool) -> Option<PopupModel> {
        if self.candidates.is_empty() {
            return None;
        }
        let len = self.candidates.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
        Some(PopupModel::new(
            self.roman.clone(),
            self.candidates.clone(),
            self.selected,
            preeti,
        ))
    }

    fn move_page(&mut self, delta_pages: isize, preeti: bool) -> Option<PopupModel> {
        if self.candidates.is_empty() {
            return None;
        }
        let page_count = self.candidates.len().div_ceil(popup::PAGE_SIZE);
        let cur_page = self.selected / popup::PAGE_SIZE;
        let next_page = (cur_page as isize + delta_pages).rem_euclid(page_count as isize) as usize;
        self.selected = next_page * popup::PAGE_SIZE;
        Some(PopupModel::new(
            self.roman.clone(),
            self.candidates.clone(),
            self.selected,
            preeti,
        ))
    }

    fn current_popup(&self, preeti: bool) -> Option<PopupModel> {
        if self.candidates.is_empty() {
            return None;
        }
        Some(PopupModel::new(
            self.roman.clone(),
            self.candidates.clone(),
            self.selected,
            preeti,
        ))
    }
}

fn should_queue_warm(loaded: &AtomicBool, warm_pending: &AtomicBool) -> bool {
    !loaded.load(Ordering::Acquire) && !warm_pending.swap(true, Ordering::AcqRel)
}

struct WorkerState {
    engine: Option<Engine>,
    lex: Option<Arc<Lex>>,
    tools: Option<TextTools>,
    used: Instant,
    user: Vec<(String, String)>,
    learned_path: PathBuf,
    learned_stamp: Option<tlm_common::config::FileStamp>,
    dir: Option<PathBuf>,
    errors: Arc<ErrorGate>,
    proxy: Option<EventLoopProxy<AppEvent>>,
    chat_keep: Arc<AtomicBool>,
}

impl WorkerState {
    fn new(
        user: Vec<(String, String)>,
        dir: Option<PathBuf>,
        errors: Arc<ErrorGate>,
        proxy: Option<EventLoopProxy<AppEvent>>,
        chat_keep: Arc<AtomicBool>,
    ) -> Self {
        let learned_path = tlm_common::config::learned_path();
        let learned_stamp = tlm_common::config::file_stamp(&learned_path);
        Self {
            engine: None,
            lex: None,
            tools: None,
            used: Instant::now(),
            user,
            learned_path,
            learned_stamp,
            dir,
            errors,
            proxy,
            chat_keep,
        }
    }

    #[cfg(test)]
    fn with_learned_path(mut self, path: PathBuf) -> Self {
        self.learned_stamp = tlm_common::config::file_stamp(&path);
        self.learned_path = path;
        self
    }

    fn sync_engine_learned(&mut self) {
        if let Some(ref mut e) = self.engine {
            e.clear_learned();
            for (r, w) in &self.user {
                e.learn(r, w);
            }
        }
    }

    fn sync_learned_from_disk(&mut self) -> bool {
        if tlm_common::config::reload_user_if_changed(
            &self.learned_path,
            &mut self.learned_stamp,
            &mut self.user,
        ) {
            self.sync_engine_learned();
            self.send_event(AppEvent::LearnedWordsChanged(self.user.clone()));
            true
        } else {
            false
        }
    }

    fn force_reload_learned(&mut self) {
        let _ = tlm_common::config::force_reload_user(
            &self.learned_path,
            &mut self.learned_stamp,
            &mut self.user,
        );
        self.sync_engine_learned();
        self.send_event(AppEvent::LearnedWordsChanged(self.user.clone()));
    }

    fn send_event(&self, ev: AppEvent) {
        if let Some(proxy) = &self.proxy {
            let _ = proxy.send_event(ev);
        }
    }

    fn is_loaded(&self) -> bool {
        self.engine.is_some() || self.tools.is_some() || self.lex.is_some()
    }

    fn lex(&mut self) -> Option<Arc<Lex>> {
        if self.lex.is_none() {
            let Some(dir) = self.dir.as_ref() else {
                self.errors.notify_missing_model();
                self.send_event(AppEvent::ErrorState(ErrorKind::MissingData));
                return None;
            };
            match std::fs::read_to_string(dir.join("lex_ne.tsv")) {
                Ok(raw) => self.lex = Some(Arc::new(Lex::parse(&raw))),
                Err(err) => {
                    self.errors.notify_model_load(&err.to_string());
                    self.send_event(AppEvent::ErrorState(ErrorKind::ModelLoad));
                    return None;
                }
            }
        }
        self.lex.as_ref().map(Arc::clone)
    }

    fn engine(&mut self) -> Option<&Engine> {
        self.used = Instant::now();
        self.sync_learned_from_disk();
        if self.engine.is_none() {
            let Some(dir) = self.dir.clone() else {
                self.errors.notify_missing_model();
                self.send_event(AppEvent::ErrorState(ErrorKind::MissingData));
                return None;
            };
            let loaded = match &self.lex {
                Some(lex) => Engine::load_dir_with_lex(&dir, Arc::clone(lex)),
                None => Engine::load_dir(&dir),
            };
            match loaded {
                Ok(mut e) => {
                    e.set_chat_keep(self.chat_keep.load(Ordering::SeqCst));
                    for (r, w) in &self.user {
                        e.learn(r, w);
                    }
                    if self.lex.is_none() {
                        self.lex = Some(e.lex());
                    }
                    self.engine = Some(e);
                    ENGINE_LOADED.store(true, Ordering::Release);
                    self.errors.clear_missing_model();
                    self.errors.clear_model_load();
                    self.send_event(AppEvent::ClearDataError);
                }
                Err(err) => {
                    self.errors.notify_model_load(&err.to_string());
                    self.send_event(AppEvent::ErrorState(ErrorKind::ModelLoad));
                    return None;
                }
            }
        }
        self.engine.as_ref()
    }

    fn tools(&mut self) -> Option<&TextTools> {
        self.used = Instant::now();
        if self.tools.is_none() {
            let lex = self.lex()?;
            match TextTools::from_lex(lex) {
                Ok(t) => self.tools = Some(t),
                Err(err) => {
                    self.errors.notify_model_load(&err.to_string());
                    self.send_event(AppEvent::ErrorState(ErrorKind::ModelLoad));
                    return None;
                }
            }
        }
        self.tools.as_ref()
    }

    fn reclaim(&mut self) {
        self.engine = None;
        self.tools = None;
        self.lex = None;
        ENGINE_LOADED.store(false, Ordering::Release);
        tlm_core::release_memory();
    }
}

/// What happened between the delimiter and the moment the conversion is ready to be applied.
#[derive(Default)]
struct Typed {
    started: bool,
    abort: bool,
    extra: String,
}

enum Job {
    Preview { roman: String, seq: u64 },
    Convert { roman: String, delimiter: char, selected: usize, forward_erase: usize, typed: Arc<Mutex<Typed>> },
    CommitPick { roman: String, idx: usize, extra_erase: usize, forward_erase: usize },
    Numeral(char),
    Cycle,
    Revert,
    ForgetLearned(String),
    ClearLearned,
    UpsertLearned { roman: String, word: String },
    EditLearned { old_roman: String, new_roman: String, word: String },
    ImportLearned(Vec<(String, String)>),
    ReloadLearned,
    Warm,
    Tool(&'static str),
    RetrySetup,
    IdleUpdated,
    SetChatKeep(bool),
    Quit,
}

struct Last {
    roman: String,
    cands: Vec<String>,
    idx: usize,
    delimiter: Option<char>,
    shown: usize,
    learned: bool,
}

fn candidate_digit(k: Key, shift: bool) -> Option<usize> {
    if shift {
        return None;
    }
    match k {
        Key::Num1 | Key::Kp1 => Some(0),
        Key::Num2 | Key::Kp2 => Some(1),
        Key::Num3 | Key::Kp3 => Some(2),
        Key::Num4 | Key::Kp4 => Some(3),
        Key::Num5 | Key::Kp5 => Some(4),
        _ => None,
    }
}

fn letter(k: Key, shift: bool) -> Option<char> {
    let c = match k {
        Key::KeyA => 'a', Key::KeyB => 'b', Key::KeyC => 'c', Key::KeyD => 'd', Key::KeyE => 'e',
        Key::KeyF => 'f', Key::KeyG => 'g', Key::KeyH => 'h', Key::KeyI => 'i', Key::KeyJ => 'j',
        Key::KeyK => 'k', Key::KeyL => 'l', Key::KeyM => 'm', Key::KeyN => 'n', Key::KeyO => 'o',
        Key::KeyP => 'p', Key::KeyQ => 'q', Key::KeyR => 'r', Key::KeyS => 's', Key::KeyT => 't',
        Key::KeyU => 'u', Key::KeyV => 'v', Key::KeyW => 'w', Key::KeyX => 'x', Key::KeyY => 'y',
        Key::KeyZ => 'z',
        _ => return None,
    };
    Some(if shift { c.to_ascii_uppercase() } else { c })
}

fn digit(k: Key, shift: bool) -> Option<char> {
    if shift {
        return None;
    }
    Some(match k {
        Key::Num0 | Key::Kp0 => '0',
        Key::Num1 | Key::Kp1 => '1',
        Key::Num2 | Key::Kp2 => '2',
        Key::Num3 | Key::Kp3 => '3',
        Key::Num4 | Key::Kp4 => '4',
        Key::Num5 | Key::Kp5 => '5',
        Key::Num6 | Key::Kp6 => '6',
        Key::Num7 | Key::Kp7 => '7',
        Key::Num8 | Key::Kp8 => '8',
        Key::Num9 | Key::Kp9 => '9',
        _ => return None,
    })
}

/// Punctuation that ends a word, as the character the app receives on a US layout.
fn delimiter(k: Key, shift: bool) -> Option<char> {
    Some(match (k, shift) {
        (Key::Space, _) => ' ',
        (Key::Comma, false) => ',',
        (Key::Dot, false) => '.',
        (Key::Slash, true) => '?',
        (Key::Num1, true) => '!',
        (Key::SemiColon, false) => ';',
        (Key::SemiColon, true) => ':',
        _ => return None,
    })
}

trait TextInjector {
    fn replace(&mut self, erase: usize, forward_erase: usize, text: &str);
    fn chord(&mut self, c: char);
}

impl TextInjector for Enigo {
    fn replace(&mut self, erase: usize, forward_erase: usize, text: &str) {
        let t0 = Instant::now();
        INJECTING.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(2));
        for _ in 0..erase {
            let _ = self.key(EKey::Backspace, Direction::Click);
        }
        for _ in 0..forward_erase {
            let _ = self.key(EKey::Delete, Direction::Click);
        }
        // ASCII goes out as plain key presses (libxdo drops a trailing space), everything else as text
        let mut run = String::new();
        for c in text.chars() {
            if c.is_ascii() {
                if !run.is_empty() {
                    let _ = self.text(&std::mem::take(&mut run));
                    std::thread::sleep(Duration::from_millis(12));
                }
                let _ = self.key(if c == ' ' { EKey::Space } else { EKey::Unicode(c) }, Direction::Click);
            } else {
                run.push(c);
            }
        }
        if !run.is_empty() {
            let _ = self.text(&run);
        }
        std::thread::sleep(Duration::from_millis(15));
        INJECTING.store(false, Ordering::SeqCst);
        if std::env::var_os("TLM_DEBUG").is_some() {
            eprintln!("replace took {:?}", t0.elapsed());
        }
    }

    fn chord(&mut self, c: char) {
        let _ = self.key(COPY_MOD, Direction::Press);
        let _ = self.key(EKey::Unicode(c), Direction::Click);
        let _ = self.key(COPY_MOD, Direction::Release);
    }
}

#[cfg(target_os = "macos")]
const COPY_MOD: EKey = EKey::Meta;
#[cfg(not(target_os = "macos"))]
const COPY_MOD: EKey = EKey::Control;

fn run_tool_transform(state: &mut WorkerState, tool: &str, src: &str) -> Option<String> {
    match tool {
        "preeti2uni" => Some(tlm_core::preeti_to_unicode(src)),
        "uni2preeti" => Some(tlm_core::unicode_to_preeti(src)),
        _ => state.tools()?.run(tool, src),
    }
}

/// Copies the selection, runs a writing or Preeti tool on it and pastes the result over it. The clipboard is restored afterwards.
fn run_tool<I: TextInjector>(enigo: &mut I, state: &mut WorkerState, tool: &str) {
    let t0 = Instant::now();
    while MODS_DOWN.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(15));
    }
    let Ok(mut cb) = arboard::Clipboard::new() else {
        notify::notify_tool_clipboard_error();
        return;
    };
    let saved = cb.get_text().ok();
    let _ = cb.set_text(String::new());
    INJECTING.store(true, Ordering::SeqCst);
    enigo.chord('c');
    std::thread::sleep(Duration::from_millis(30));
    INJECTING.store(false, Ordering::SeqCst);
    let mut src = String::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(15));
        src = cb.get_text().unwrap_or_default();
        if !src.is_empty() { break; }
    }
    if src.trim().is_empty() {
        notify::notify_tool_empty(tool);
    } else {
        match run_tool_transform(state, tool, &src) {
            Some(out) if out != src => {
                let _ = cb.set_text(out);
                INJECTING.store(true, Ordering::SeqCst);
                enigo.chord('v');
                std::thread::sleep(Duration::from_millis(250));   // let the app read the clipboard before it is restored
                INJECTING.store(false, Ordering::SeqCst);
            }
            Some(_) => {
                notify::notify_tool_no_change(tool);
            }
            None => {}
        }
    }
    match saved {
        Some(s) => { let _ = cb.set_text(s); }
        None => { let _ = cb.clear(); }
    }
    if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("{tool} took {:?}", t0.elapsed()); }
}

fn with_delim(word: &str, d: Option<char>, danda: bool, guarded: bool) -> String {
    let mut s = word.to_string();
    if let Some(d) = d {
        let use_danda = d == '.'
            && danda
            && !guarded
            && !span::is_guarded_span(word)
            && word.chars().last().is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c));
        s.push(if use_danda { '।' } else { d });
    }
    s
}

fn format_committed_word(word: &str, delimiter: Option<char>, danda: bool, preeti: bool) -> String {
    let text = with_delim(word, delimiter, danda, false);
    if preeti {
        tlm_core::unicode_to_preeti(&text)
    } else {
        text
    }
}

fn apply_learned_mutation(
    state: &mut WorkerState,
    mutation: tlm_common::config::UserDictMutation,
) {
    state.used = Instant::now();
    if tlm_common::config::merge_and_save_user_to(
        &state.learned_path,
        &mut state.learned_stamp,
        &mut state.user,
        &[mutation.clone()],
    )
    .is_err()
    {
        tlm_common::config::apply_user_mutation(&mut state.user, &mutation);
    }
    state.sync_engine_learned();
    state.send_event(AppEvent::LearnedWordsChanged(state.user.clone()));
}

fn record_learned(state: &mut WorkerState, roman: &str, word: &str) {
    apply_learned_mutation(
        state,
        tlm_common::config::UserDictMutation::Upsert {
            roman: roman.to_string(),
            word: word.to_string(),
        },
    );
}

fn forget_learned(state: &mut WorkerState, roman: &str) -> bool {
    let key = roman.trim().to_ascii_lowercase();
    if key.is_empty() {
        return false;
    }
    state.sync_learned_from_disk();
    let existed = state.user.iter().any(|(r, _)| r.to_ascii_lowercase() == key);
    if !existed {
        if let Some(e) = state.engine.as_mut() {
            e.forget(&key);
        }
        return false;
    }
    apply_learned_mutation(state, tlm_common::config::UserDictMutation::Delete(key));
    true
}

fn clear_learned(state: &mut WorkerState) -> usize {
    let cleared = state.user.len();
    apply_learned_mutation(state, tlm_common::config::UserDictMutation::Clear);
    cleared
}

fn apply_cycle_or_revert<I: TextInjector>(
    inj: &mut I,
    state: &mut WorkerState,
    l: &mut Last,
    prev_word: &mut Option<String>,
    cycle: bool,
    use_danda: bool,
    use_preeti: bool,
) {
    l.idx = if cycle { (l.idx + 1) % (l.cands.len() + 1) } else { l.cands.len() };
    let is_cand = l.idx < l.cands.len();
    let word = l.cands.get(l.idx).cloned().unwrap_or_else(|| l.roman.clone());
    let text = format_committed_word(&word, l.delimiter, use_danda, use_preeti && is_cand);
    inj.replace(l.shown, 0, &text);
    l.shown = text.chars().count();
    if cycle && is_cand {
        record_learned(state, &l.roman, &word);
        l.learned = true;
        *prev_word = Some(word);
    } else {
        if !cycle && l.learned {
            forget_learned(state, &l.roman);
            l.learned = false;
        }
        *prev_word = None;
    }
}

enum KeyAction {
    None,
    Warm,
    CursorMoved,
    Numeral(char),
    Convert {
        roman: String,
        delimiter: char,
        forward_erase: usize,
        typed: Arc<Mutex<Typed>>,
    },
}

fn insert_char_at(s: &mut String, char_idx: usize, c: char) {
    let byte_idx = s
        .char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s.insert(byte_idx, c);
}

fn remove_char_at(s: &mut String, char_idx: usize) -> Option<char> {
    let (byte_idx, _) = s.char_indices().nth(char_idx)?;
    Some(s.remove(byte_idx))
}

#[derive(Default)]
struct InputGuard {
    buf: String,
    cursor: usize,
    span: span::SpanBuffer,
    fresh: bool,
    pending: Option<Arc<Mutex<Typed>>>,
    last_app_id: Option<String>,
    last_paused_reason: Option<String>,
}

impl InputGuard {
    fn reset_buffers(&mut self) {
        self.buf.clear();
        self.cursor = 0;
        self.span.clear();
        self.fresh = false;
        if let Some(ref pending) = self.pending {
            if let Ok(mut t) = pending.lock() {
                if !t.started {
                    t.abort = true;
                }
            }
        }
        self.pending = None;
    }

    fn forward_erase(&self) -> usize {
        self.buf.chars().count().saturating_sub(self.cursor)
    }

    fn span_base(&self) -> usize {
        self.span.char_len().saturating_sub(self.buf.chars().count())
    }

    /// Updates focus and auto-pause state. Clears buffers on focus change or auto-pause entry.
    /// Ignores self-focus (`tlm-desktop`) so clicking the tray does not overwrite the active app.
    /// Returns `(paused_reason, state_changed)`.
    fn update_focus(
        &mut self,
        focus: &os_context::FocusContext,
        excluded_apps: &[String],
    ) -> (Option<String>, bool) {
        if focus
            .app_id
            .as_deref()
            .is_some_and(os_context::is_self_app)
        {
            return (self.last_paused_reason.clone(), false);
        }

        let paused_reason = paused_reason_for_focus(focus, excluded_apps);

        let app_changed = focus.app_id != self.last_app_id;
        let pause_changed = paused_reason != self.last_paused_reason;

        if app_changed || paused_reason.is_some() {
            self.reset_buffers();
        }

        if app_changed {
            self.last_app_id = focus.app_id.clone();
        }
        if pause_changed {
            self.last_paused_reason = paused_reason.clone();
        }

        (paused_reason, app_changed || pause_changed)
    }

    #[cfg(test)]
    fn handle_key_press(
        &mut self,
        k: Key,
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
    ) -> KeyAction {
        self.handle_key_press_with_digits(k, shift, ctrl, alt, meta, false)
    }

    fn handle_key_press_with_digits(
        &mut self,
        k: Key,
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
        convert_digits: bool,
    ) -> KeyAction {
        if ctrl || alt || meta {
            self.reset_buffers();
            return KeyAction::None;
        }
        if k == Key::LeftArrow {
            if !shift && !self.buf.is_empty() && !self.span.is_guarded() && self.cursor > 0 {
                self.cursor -= 1;
                self.fresh = false;
                return KeyAction::CursorMoved;
            }
            self.reset_buffers();
            return KeyAction::None;
        }
        if k == Key::RightArrow {
            let len = self.buf.chars().count();
            if !shift && !self.buf.is_empty() && !self.span.is_guarded() && self.cursor < len {
                self.cursor += 1;
                self.fresh = false;
                return KeyAction::CursorMoved;
            }
            self.reset_buffers();
            return KeyAction::None;
        }
        if k == Key::Backspace {
            if !self.buf.is_empty() {
                if self.cursor > 0 {
                    let remove_pos = self.cursor.min(self.buf.chars().count()) - 1;
                    let span_idx = self.span_base() + remove_pos;
                    remove_char_at(&mut self.buf, remove_pos);
                    self.span.remove_char_at(span_idx);
                    self.cursor = remove_pos;
                    self.fresh = false;
                    return KeyAction::None;
                }
                self.reset_buffers();
                return KeyAction::None;
            }
            self.span.pop();
            self.cursor = 0;
            self.fresh = false;
            return KeyAction::None;
        }
        if k == Key::Delete {
            let len = self.buf.chars().count();
            if !shift && !self.buf.is_empty() && !self.span.is_guarded() && self.cursor < len {
                let span_idx = self.span_base() + self.cursor;
                remove_char_at(&mut self.buf, self.cursor);
                self.span.remove_char_at(span_idx);
                self.fresh = false;
                return KeyAction::None;
            }
            self.reset_buffers();
            return KeyAction::None;
        }
        if let Some(d) = delimiter(k, shift) {
            let skip = self.span.should_skip_delimiter(d);
            let forward_erase = self.forward_erase();
            let roman = std::mem::take(&mut self.buf);
            self.cursor = 0;
            if d.is_whitespace() {
                self.span.clear();
            } else {
                self.span.push(d);
            }
            if !skip && !roman.is_empty() {
                let typed = Arc::new(Mutex::new(Typed::default()));
                self.pending = Some(typed.clone());
                self.fresh = true;
                return KeyAction::Convert { roman, delimiter: d, forward_erase, typed };
            }
            self.fresh = false;
            return KeyAction::None;
        }
        if let Some(c) = letter(k, shift) {
            let warm = self.buf.is_empty() && !self.span.is_guarded();
            let len = self.buf.chars().count();
            let pos = self.cursor.min(len);
            let span_idx = self.span_base() + pos;
            if self.buf.len() < 40 {
                insert_char_at(&mut self.buf, pos, c);
                self.cursor = pos + 1;
            }
            self.span.insert_char_at(span_idx, c);
            self.fresh = false;
            return if warm { KeyAction::Warm } else { KeyAction::None };
        }
        if span::is_navigation_or_boundary_key(k) {
            self.reset_buffers();
            return KeyAction::None;
        }
        if let Some(d) = digit(k, shift) {
            let skip = self.span.should_skip_numeral_conversion();
            self.buf.clear();
            self.cursor = 0;
            self.span.push(d);
            self.fresh = false;
            if convert_digits && !skip {
                if let Some(dev) = tlm_core::ascii_digit_to_devanagari(d) {
                    return KeyAction::Numeral(dev);
                }
            }
            return KeyAction::None;
        }
        if let Some(c) = span::key_to_span_char(k, shift) {
            self.buf.clear();
            self.cursor = 0;
            self.span.push(c);
            self.fresh = false;
            return KeyAction::None;
        }
        self.reset_buffers();
        KeyAction::None
    }
}

fn recv_job_with_idle<F: Fn() -> Duration>(
    rx: &Receiver<Job>,
    state: &mut WorkerState,
    idle_fn: F,
) -> Option<Job> {
    loop {
        if QUITTING.load(Ordering::SeqCst) {
            return None;
        }
        if state.is_loaded() {
            let idle = idle_fn();
            let remaining = idle.saturating_sub(state.used.elapsed());
            if remaining.is_zero() {
                state.reclaim();
                continue;
            }
            match rx.recv_timeout(remaining) {
                Ok(Job::IdleUpdated) => continue,
                Ok(Job::Quit) => return None,
                Ok(job) => return Some(job),
                Err(RecvTimeoutError::Timeout) => {
                    if state.used.elapsed() >= idle_fn() {
                        state.reclaim();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        } else {
            match rx.recv() {
                Ok(Job::IdleUpdated) => continue,
                Ok(Job::Quit) => return None,
                Ok(job) => return Some(job),
                Err(_) => return None,
            }
        }
    }
}

fn ensure_injector<'a, I, FInit>(
    enigo: &'a mut Option<I>,
    init_injector: &mut FInit,
    state: &WorkerState,
) -> Option<&'a mut I>
where
    FInit: FnMut() -> Result<I, String>,
{
    if enigo.is_none() {
        match init_injector() {
            Ok(inj) => {
                *enigo = Some(inj);
                state.errors.clear_injector();
                state.send_event(AppEvent::ClearError(ErrorKind::Injector));
            }
            Err(err) => {
                state.errors.notify_injector(&err);
                state.send_event(AppEvent::ErrorState(ErrorKind::Injector));
                return None;
            }
        }
    }
    enigo.as_mut()
}

fn worker(
    rx: Receiver<Job>,
    state: WorkerState,
    live: Arc<Mutex<LiveState>>,
    danda: Arc<AtomicBool>,
    preeti: Arc<AtomicBool>,
    idle_secs: Arc<AtomicU64>,
) {
    worker_with_deps(
        rx,
        state,
        live,
        danda,
        preeti,
        idle_secs,
        || Enigo::new(&Settings { linux_delay: 1, ..Settings::default() }).map_err(|e| format!("{e:?}")),
        tlm_common::data::find,
    );
}

fn worker_with_deps<I, FInit, FFind>(
    rx: Receiver<Job>,
    mut state: WorkerState,
    live: Arc<Mutex<LiveState>>,
    danda: Arc<AtomicBool>,
    preeti: Arc<AtomicBool>,
    idle_secs: Arc<AtomicU64>,
    mut init_injector: FInit,
    mut find_data: FFind,
) where
    I: TextInjector,
    FInit: FnMut() -> Result<I, String>,
    FFind: FnMut() -> Option<PathBuf>,
{
    let mut enigo: Option<I> = None;
    let _ = ensure_injector(&mut enigo, &mut init_injector, &state);
    let mut last: Option<Last> = None;
    let mut prev_word: Option<String> = None;
    while let Some(job) = recv_job_with_idle(&rx, &mut state, || {
        Duration::from_secs(idle_secs.load(Ordering::SeqCst))
    }) {
        if QUITTING.load(Ordering::SeqCst) {
            break;
        }
        let use_danda = danda.load(Ordering::SeqCst);
        let use_preeti = preeti.load(Ordering::SeqCst);
        match job {
            Job::IdleUpdated => {}
            Job::SetChatKeep(enabled) => {
                state.chat_keep.store(enabled, Ordering::SeqCst);
                if let Some(ref e) = state.engine {
                    e.set_chat_keep(enabled);
                }
            }
            Job::Quit => break,
            Job::Warm => {
                let _ = state.engine();
                WARM_PENDING.store(false, Ordering::Release);
            }
            Job::RetrySetup => {
                if state.engine.is_none() {
                    if let Some(dir) = find_data() {
                        state.dir = Some(dir);
                        state.errors.clear_missing_model();
                        let _ = state.engine();
                    } else {
                        state.dir = None;
                        state.errors.notify_missing_model();
                        state.send_event(AppEvent::ErrorState(ErrorKind::MissingData));
                    }
                }
                if enigo.is_none() {
                    let _ = ensure_injector(&mut enigo, &mut init_injector, &state);
                }
            }
            Job::Tool(tool) => {
                last = None;
                prev_word = None;
                let Some(inj) = ensure_injector(&mut enigo, &mut init_injector, &state) else { continue };
                run_tool(inj, &mut state, tool);
            }
            Job::Preview { roman, seq } => {
                // Drop stale preview jobs if newer keystrokes arrived
                if live.lock().unwrap().seq != seq {
                    continue;
                }
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    state.send_event(AppEvent::HidePopup);
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), popup::MAX_CANDIDATES);
                let model = {
                    let mut st = live.lock().unwrap();
                    if st.seq != seq {
                        continue;
                    }
                    st.roman = roman.clone();
                    st.candidates = cands.clone();
                    st.selected = 0;
                    PopupModel::new(roman, cands, 0, use_preeti)
                };
                state.send_event(AppEvent::ShowPopup(model));
            }
            Job::Numeral(ch) => {
                last = None;
                prev_word = None;
                if use_preeti {
                    continue;
                }
                let Some(inj) = ensure_injector(&mut enigo, &mut init_injector, &state) else { continue };
                let mut buf = [0u8; 4];
                inj.replace(1, 0, ch.encode_utf8(&mut buf));
            }
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                last = None;
                let Some(inj) = ensure_injector(&mut enigo, &mut init_injector, &state) else { continue };
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), popup::MAX_CANDIDATES);
                let picked_idx = idx.min(cands.len().saturating_sub(1));
                let Some(word) = cands.get(picked_idx).cloned() else { continue };
                let text = format_committed_word(&word, None, use_danda, use_preeti);
                let shown = text.chars().count();
                let backward_erase = roman.chars().count().saturating_sub(forward_erase) + extra_erase;
                if std::env::var_os("TLM_DEBUG").is_some() {
                    eprintln!(
                        "pick len={} back={backward_erase} fwd={forward_erase} idx={picked_idx} -> len={shown}",
                        roman.chars().count()
                    );
                }
                inj.replace(backward_erase, forward_erase, &text);
                record_learned(&mut state, &roman, &word);
                prev_word = Some(word);
                last = Some(Last { roman, cands, idx: picked_idx, delimiter: None, shown, learned: true });
            }
            Job::Convert { roman, delimiter, selected, forward_erase, typed } => {
                last = None;
                let Some(inj) = ensure_injector(&mut enigo, &mut init_injector, &state) else { continue };
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    prev_word = None;
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), popup::MAX_CANDIDATES);
                let picked_idx = selected.min(cands.len().saturating_sub(1));
                let Some(word) = cands.get(picked_idx).cloned() else { continue };
                // keys typed while the model was working are still on screen after the word: put them back
                let (extra, abort) = {
                    let mut t = typed.lock().unwrap();
                    t.started = true;
                    (std::mem::take(&mut t.extra), t.abort)
                };
                if abort {
                    continue;
                }
                let text = format_committed_word(&word, Some(delimiter), use_danda, use_preeti);
                let shown = text.chars().count();
                let backward_erase =
                    roman.chars().count().saturating_sub(forward_erase) + 1 + extra.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() {
                    eprintln!(
                        "convert len={} back={backward_erase} fwd={forward_erase} -> len={} extra_len={}",
                        roman.chars().count(),
                        shown,
                        extra.chars().count()
                    );
                }
                inj.replace(backward_erase, forward_erase, &format!("{text}{extra}"));
                let learned = picked_idx > 0;
                if learned {
                    record_learned(&mut state, &roman, &word);
                }
                prev_word = if matches!(delimiter, '.' | '?' | '!' | ';' | ':') {
                    None
                } else {
                    Some(word)
                };
                last = Some(Last { roman, cands, idx: picked_idx, delimiter: Some(delimiter), shown, learned });
            }
            Job::Cycle | Job::Revert => {
                let Some(l) = last.as_mut() else { continue };
                let Some(inj) = ensure_injector(&mut enigo, &mut init_injector, &state) else { continue };
                apply_cycle_or_revert(
                    inj,
                    &mut state,
                    l,
                    &mut prev_word,
                    matches!(job, Job::Cycle),
                    use_danda,
                    use_preeti,
                );
            }
            Job::ForgetLearned(roman) => {
                forget_learned(&mut state, &roman);
                if let Some(ref mut l) = last {
                    if l.roman.eq_ignore_ascii_case(&roman) {
                        l.learned = false;
                    }
                }
            }
            Job::ClearLearned => {
                clear_learned(&mut state);
                if let Some(ref mut l) = last {
                    l.learned = false;
                }
            }
            Job::UpsertLearned { roman, word } => {
                apply_learned_mutation(
                    &mut state,
                    tlm_common::config::UserDictMutation::Upsert { roman, word },
                );
            }
            Job::EditLearned {
                old_roman,
                new_roman,
                word,
            } => {
                if let Some(ref mut l) = last {
                    if l.roman.eq_ignore_ascii_case(&old_roman) {
                        l.learned = false;
                    }
                }
                apply_learned_mutation(
                    &mut state,
                    tlm_common::config::UserDictMutation::Rename {
                        old_roman,
                        new_roman,
                        word,
                    },
                );
            }
            Job::ImportLearned(entries) => {
                apply_learned_mutation(
                    &mut state,
                    tlm_common::config::UserDictMutation::Import(entries),
                );
            }
            Job::ReloadLearned => {
                state.force_reload_learned();
            }
        }
    }
}

fn format_shortcut_for(chord: Option<HotkeyChord>, is_macos: bool) -> String {
    format_optional_chord(chord, is_macos)
}

fn toggle_menu_label_for(hotkeys: &Hotkeys, is_macos: bool) -> String {
    format!("Nepali Typing ({})", format_shortcut_for(hotkeys.toggle, is_macos))
}

fn shortcut_menu_labels(hotkeys: &Hotkeys, is_macos: bool) -> [String; 8] {
    [
        format!(
            "{}  —  {}",
            format_shortcut_for(hotkeys.toggle, is_macos),
            HotkeyAction::Toggle.label()
        ),
        "1-5 / Arrows         —  Pick candidate from popup".to_string(),
        "Enter / Space / Esc  —  Commit candidate / Keep Roman".to_string(),
        format!(
            "{}      —  {}",
            format_shortcut_for(hotkeys.cycle, is_macos),
            HotkeyAction::Cycle.label()
        ),
        format!(
            "{}      —  {}",
            format_shortcut_for(hotkeys.revert, is_macos),
            HotkeyAction::Revert.label()
        ),
        format!(
            "{}      —  {}",
            format_shortcut_for(hotkeys.fix, is_macos),
            HotkeyAction::Fix.label()
        ),
        format!(
            "{}      —  {}",
            format_shortcut_for(hotkeys.preeti2uni, is_macos),
            HotkeyAction::Preeti2Uni.label()
        ),
        format!(
            "{}      —  {}",
            format_shortcut_for(hotkeys.uni2preeti, is_macos),
            HotkeyAction::Uni2Preeti.label()
        ),
    ]
}

fn help_text_for(hotkeys: &Hotkeys, is_macos: bool) -> String {
    let toggle = format_shortcut_for(hotkeys.toggle, is_macos);
    let cycle = format_shortcut_for(hotkeys.cycle, is_macos);
    let revert = format_shortcut_for(hotkeys.revert, is_macos);
    let fix = format_shortcut_for(hotkeys.fix, is_macos);
    let preeti2uni = format_shortcut_for(hotkeys.preeti2uni, is_macos);
    let uni2preeti = format_shortcut_for(hotkeys.uni2preeti, is_macos);
    format!(
        "tlm-desktop {}\nType roman Nepali anywhere with inline candidate suggestions.\n\n  1-5 / Arrows         pick a candidate from the popup\n  Enter / Space / Esc  commit selected candidate / keep raw Roman text\n  {toggle:<19}  turn on or off\n  {cycle:<19}  next candidate for the last word\n  {revert:<19}  undo the last conversion\n\n  On selected Nepali text:\n  {fix:<19}  fix spelling and spacing\n  {preeti2uni:<19}  convert Preeti to Unicode\n  {uni2preeti:<19}  convert Unicode to Preeti\n\n  --install            start at login\n  --uninstall          do not start at login\n\nConfig: {}",
        env!("CARGO_PKG_VERSION"),
        tlm_common::config::config_path().display()
    )
}

fn paused_reason_for_focus(
    focus: &os_context::FocusContext,
    excluded_apps: &[String],
) -> Option<String> {
    if focus.is_password_field {
        Some("Password field".to_string())
    } else if let Some(ref app) = focus.app_id {
        if config::is_app_in_list(excluded_apps, app) {
            let name = focus
                .app_display_name()
                .unwrap_or_else(|| config::resolve_app_display_name(app, None));
            Some(format!("Paused in {name}"))
        } else {
            None
        }
    } else {
        None
    }
}

fn text_tool_menu_items(hotkeys: &Hotkeys, is_macos: bool) -> [(&'static str, String); 3] {
    [
        (
            "fix",
            format!("Fix Spelling & Spacing ({})", format_shortcut_for(hotkeys.fix, is_macos)),
        ),
        (
            "preeti2uni",
            format!("Preeti → Unicode ({})", format_shortcut_for(hotkeys.preeti2uni, is_macos)),
        ),
        (
            "uni2preeti",
            format!("Unicode → Preeti ({})", format_shortcut_for(hotkeys.uni2preeti, is_macos)),
        ),
    ]
}

fn pause_app_item_state(
    app_id: Option<&str>,
    display_name: Option<&str>,
    excluded: bool,
) -> (String, bool, bool) {
    match app_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            let name = config::resolve_app_display_name(id, display_name);
            if excluded {
                (format!("Resume in {name}"), true, true)
            } else {
                (format!("Pause in {name}"), true, false)
            }
        }
        None => ("Pause in Current App (No App Detected)".to_string(), false, false),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PausedAppEntry {
    app_id: String,
    display_name: String,
    paused: bool,
}

fn record_app_entry(
    list: &mut Vec<(String, String)>,
    app_id: &str,
    display_name: Option<&str>,
    max_len: usize,
) {
    let norm = os_context::normalize_app_id(app_id);
    if norm.is_empty() || os_context::is_self_app(&norm) {
        return;
    }
    let name = config::resolve_app_display_name(&norm, display_name);
    list.retain(|(id, _)| id != &norm);
    list.insert(0, (norm, name));
    list.truncate(max_len);
}

fn paused_submenu_entries(
    cfg: &config::Config,
    recent_apps: &[(String, String)],
    session_toggled: &[(String, String)],
    max_entries: usize,
) -> Vec<PausedAppEntry> {
    let mut entries = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    let mut push_entry = |app_id: &str, native_name: Option<&str>, paused: bool| {
        if entries.len() >= max_entries {
            return;
        }
        let norm = os_context::normalize_app_id(app_id);
        if norm.is_empty() || os_context::is_self_app(&norm) || seen.contains(&norm) {
            return;
        }
        seen.push(norm.clone());
        let display_name = config::resolve_app_display_name(&norm, native_name);
        entries.push(PausedAppEntry {
            app_id: norm,
            display_name,
            paused,
        });
    };

    // 1. Custom user-added exclusions (not part of the 90+ default list), sorted alphabetically.
    let mut custom: Vec<(String, String)> = cfg
        .excluded_apps
        .iter()
        .filter(|id| !config::is_default_excluded_app(id))
        .map(|id| {
            let norm = os_context::normalize_app_id(id);
            let name = recent_apps
                .iter()
                .chain(session_toggled.iter())
                .find(|(r, _)| r == &norm)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| config::resolve_app_display_name(&norm, None));
            (norm, name)
        })
        .collect();
    custom.sort_by(|a, b| {
        a.1.to_ascii_lowercase()
            .cmp(&b.1.to_ascii_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    for (id, name) in custom {
        push_entry(&id, Some(&name), true);
    }

    // 2. Apps toggled in this session (so unchecking an app keeps it visible to re-enable).
    for (id, name) in session_toggled {
        push_entry(id, Some(name), cfg.is_app_excluded(id));
    }

    // 3. Recently focused apps that are excluded or in the default excluded set.
    for (id, name) in recent_apps {
        let excluded = cfg.is_app_excluded(id);
        if excluded || config::is_default_excluded_app(id) {
            push_entry(id, Some(name), excluded);
        }
    }

    entries
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LearnedWordEntry {
    roman: String,
    word: String,
    label: String,
}

fn learned_submenu_entries(
    user: &[(String, String)],
    max_entries: usize,
) -> Vec<LearnedWordEntry> {
    let mut entries = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (roman, word) in user.iter().rev() {
        if entries.len() >= max_entries {
            break;
        }
        let key = roman.trim().to_ascii_lowercase();
        if key.is_empty() || word.is_empty() || seen.contains(&key) {
            continue;
        }
        seen.push(key.clone());
        let label = format!("{key} → {word}");
        entries.push(LearnedWordEntry {
            roman: key,
            word: word.clone(),
            label,
        });
    }
    entries
}

fn open_path_in_os(path: &std::path::Path, description: &str) {
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "linux")]
    let res = std::process::Command::new("xdg-open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let res: std::io::Result<std::process::Child> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported OS",
    ));

    if let Err(err) = res {
        eprintln!("tlm-desktop: failed to open {description} {}: {err}", path.display());
    }
}

fn open_config_file(cfg: &config::Config) {
    let path = tlm_common::config::config_path();
    if !path.exists() {
        let _ = config::save(cfg);
    }
    open_path_in_os(&path, "config file");
}

fn open_learned_words_file() {
    let path = tlm_common::config::learned_path();
    if !path.exists() {
        tlm_common::config::save_user_to(&path, &[]);
    }
    open_path_in_os(&path, "learned words file");
}

fn tray_status_label(
    enabled: bool,
    preeti: bool,
    paused_reason: Option<&str>,
    error_reason: Option<&str>,
) -> String {
    if let Some(reason) = error_reason {
        format!("Status: {reason}")
    } else if !enabled {
        "Status: Nepali typing is OFF".into()
    } else if let Some(reason) = paused_reason {
        format!("Status: {reason}")
    } else if preeti {
        "Status: Nepali typing is ON (Preeti)".into()
    } else {
        "Status: Nepali typing is ON".into()
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

#[cfg(target_os = "macos")]
fn open_accessibility_settings() {
    if let Err(err) = std::process::Command::new("open")
        .arg(ACCESSIBILITY_SETTINGS_URL)
        .spawn()
    {
        eprintln!("tlm-desktop: failed to open Accessibility Settings: {err}");
    }
}

struct TrayMenuHandles {
    menu: Menu,
    status_item: MenuItem,
    retry_item: MenuItem,
    #[cfg(target_os = "macos")]
    accessibility_item: MenuItem,
    toggle_item: CheckMenuItem,
    remember_per_app_item: CheckMenuItem,
    pause_app_item: CheckMenuItem,
    paused_apps_submenu: Submenu,
    paused_app_items: Vec<(String, CheckMenuItem)>,
    paused_app_entries: Vec<PausedAppEntry>,
    reset_paused_apps_id: MenuId,
    open_config_id: MenuId,
    learned_words_submenu: Submenu,
    learned_word_items: Vec<(String, MenuItem)>,
    learned_word_entries: Vec<LearnedWordEntry>,
    manage_dictionary_id: MenuId,
    clear_learned_words_id: MenuId,
    open_learned_file_id: MenuId,
    preeti_item: CheckMenuItem,
    danda_item: CheckMenuItem,
    nepali_digits_item: CheckMenuItem,
    chat_keep_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    idle_items: Vec<(u64, CheckMenuItem)>,
    text_tool_items: Vec<(&'static str, MenuItem)>,
    shortcut_items: [MenuItem; 8],
    preset_items: Vec<(HotkeyPreset, CheckMenuItem)>,
    reset_hotkeys_item: MenuItem,
    customize_hotkeys_item: MenuItem,
    welcome_item: MenuItem,
    quit_id: MenuId,
}

impl TrayMenuHandles {
    fn is_accessibility_id(&self, id: &MenuId) -> bool {
        #[cfg(target_os = "macos")]
        {
            *id == *self.accessibility_item.id()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            false
        }
    }

    fn sync_pause_app_item(
        &self,
        app_id: Option<&str>,
        display_name: Option<&str>,
        excluded: bool,
    ) {
        let (label, enabled, checked) = pause_app_item_state(app_id, display_name, excluded);
        self.pause_app_item.set_text(label);
        self.pause_app_item.set_enabled(enabled);
        self.pause_app_item.set_checked(checked);
    }

    fn rebuild_paused_apps_submenu(&mut self, entries: Vec<PausedAppEntry>) {
        if self.paused_app_entries == entries && !self.paused_apps_submenu.items().is_empty() {
            return;
        }
        while self.paused_apps_submenu.remove_at(0).is_some() {}
        self.paused_app_items.clear();

        if entries.is_empty() {
            let empty = MenuItem::new("No custom or recent paused apps", false, None);
            let _ = self.paused_apps_submenu.append(&empty);
        } else {
            for entry in &entries {
                let item = CheckMenuItem::new(&entry.display_name, true, entry.paused, None);
                let _ = self.paused_apps_submenu.append(&item);
                self.paused_app_items.push((entry.app_id.clone(), item));
            }
        }

        let reset_item = MenuItem::new("Reset Default Paused Apps", true, None);
        let open_cfg_item = MenuItem::new("Open Config File", true, None);
        self.reset_paused_apps_id = reset_item.id().clone();
        self.open_config_id = open_cfg_item.id().clone();

        let _ = self.paused_apps_submenu.append_items(&[
            &PredefinedMenuItem::separator(),
            &reset_item,
            &open_cfg_item,
        ]);
        self.paused_app_entries = entries;
    }

    fn rebuild_learned_words_submenu(&mut self, entries: Vec<LearnedWordEntry>) {
        if self.learned_word_entries == entries && !self.learned_words_submenu.items().is_empty() {
            return;
        }
        while self.learned_words_submenu.remove_at(0).is_some() {}
        self.learned_word_items.clear();

        let manage_item = MenuItem::new("Manage User Dictionary...", true, None);
        self.manage_dictionary_id = manage_item.id().clone();
        let _ = self.learned_words_submenu.append_items(&[
            &manage_item,
            &PredefinedMenuItem::separator(),
        ]);

        if entries.is_empty() {
            let empty = MenuItem::new("No learned words yet", false, None);
            let _ = self.learned_words_submenu.append(&empty);
        } else {
            for entry in &entries {
                let item = MenuItem::new(&entry.label, true, None);
                let _ = self.learned_words_submenu.append(&item);
                self.learned_word_items.push((entry.roman.clone(), item));
            }
        }

        let clear_item = MenuItem::new("Clear All Learned Words", !entries.is_empty(), None);
        let open_file_item = MenuItem::new("Open Learned Words File", true, None);
        self.clear_learned_words_id = clear_item.id().clone();
        self.open_learned_file_id = open_file_item.id().clone();

        let _ = self.learned_words_submenu.append_items(&[
            &PredefinedMenuItem::separator(),
            &clear_item,
            &open_file_item,
        ]);
        self.learned_word_entries = entries;
    }
}

fn build_tray_menu(
    cfg: &config::Config,
    errors: &ActiveErrors,
    paused_reason: Option<&str>,
    current_app_id: Option<&str>,
    current_display_name: Option<&str>,
    paused_entries: Vec<PausedAppEntry>,
    learned_entries: Vec<LearnedWordEntry>,
) -> TrayMenuHandles {
    let menu = Menu::new();
    let is_preeti = cfg.output_format.is_preeti();

    let status_item = MenuItem::new(
        tray_status_label(cfg.enabled, is_preeti, paused_reason, errors.summary()),
        false,
        None,
    );
    let retry_item = MenuItem::new("Retry Setup", errors.has_any(), None);
    #[cfg(target_os = "macos")]
    let accessibility_item =
        MenuItem::new("Open Accessibility Settings", errors.has_permission_error(), None);

    let is_macos = cfg!(target_os = "macos");
    let toggle_label = toggle_menu_label_for(&cfg.hotkeys, is_macos);
    let toggle_item = CheckMenuItem::new(toggle_label, true, cfg.enabled, None);
    let remember_per_app_item =
        CheckMenuItem::new("Remember Input Mode Per App", true, cfg.remember_per_app, None);
    let current_excluded = current_app_id.is_some_and(|id| cfg.is_app_excluded(id));
    let (pause_label, pause_enabled, pause_checked) =
        pause_app_item_state(current_app_id, current_display_name, current_excluded);
    let pause_app_item = CheckMenuItem::new(pause_label, pause_enabled, pause_checked, None);

    let paused_apps_submenu = Submenu::new("Paused Apps", true);
    let learned_words_submenu = Submenu::new("Learned Words", true);

    let preeti_item = CheckMenuItem::new("Preeti Output", true, is_preeti, None);
    let danda_item = CheckMenuItem::new("Convert '.' to Danda (।)", true, cfg.danda, None);
    let nepali_digits_item =
        CheckMenuItem::new("Nepali Numerals (०-९)", true, cfg.nepali_digits, None);
    let chat_keep_item = CheckMenuItem::new("Keep English Chat Slang", true, cfg.chat_keep, None);
    let autostart_item = CheckMenuItem::new("Start at Login", true, autostart::is_installed(), None);

    let idle_submenu = Submenu::new(IDLE_SUBMENU_TITLE, true);
    let mut idle_items = Vec::with_capacity(IDLE_PRESETS.len());
    for &(label, secs) in IDLE_PRESETS {
        let item = CheckMenuItem::new(label, true, cfg.idle_secs == secs, None);
        let _ = idle_submenu.append(&item);
        idle_items.push((secs, item));
    }

    let text_tools_submenu = Submenu::new("Text Tools", true);
    let mut text_tool_items = Vec::with_capacity(3);
    for (idx, (tool_key, label)) in text_tool_menu_items(&cfg.hotkeys, is_macos)
        .into_iter()
        .enumerate()
    {
        if idx == 1 {
            let _ = text_tools_submenu.append(&PredefinedMenuItem::separator());
        }
        let item = MenuItem::new(label, true, None);
        let _ = text_tools_submenu.append(&item);
        text_tool_items.push((tool_key, item));
    }

    let labels = shortcut_menu_labels(&cfg.hotkeys, is_macos);
    let shortcut_items = std::array::from_fn(|i| MenuItem::new(&labels[i], false, None));
    let mut preset_items = Vec::with_capacity(HotkeyPreset::BUILTIN.len());
    for preset in HotkeyPreset::BUILTIN {
        let label = format!("Preset: {}", preset.display_name(is_macos));
        let item = CheckMenuItem::new(label, true, cfg.hotkey_preset == preset, None);
        preset_items.push((preset, item));
    }
    let reset_hotkeys_item = MenuItem::new("Reset Shortcuts to Defaults", true, None);
    let customize_hotkeys_item = MenuItem::new("Customize Shortcuts...", true, None);

    let shortcuts_submenu = Submenu::new("Shortcuts", true);
    let _ = shortcuts_submenu.append_items(&[
        &shortcut_items[0],
        &shortcut_items[1],
        &shortcut_items[2],
        &shortcut_items[3],
        &shortcut_items[4],
        &PredefinedMenuItem::separator(),
        &shortcut_items[5],
        &PredefinedMenuItem::separator(),
        &shortcut_items[6],
        &shortcut_items[7],
        &PredefinedMenuItem::separator(),
    ]);
    for (_, item) in &preset_items {
        let _ = shortcuts_submenu.append(item);
    }
    let _ = shortcuts_submenu.append_items(&[
        &reset_hotkeys_item,
        &PredefinedMenuItem::separator(),
        &customize_hotkeys_item,
    ]);

    let welcome_item = MenuItem::new("Welcome Guide...", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let quit_id = quit_item.id().clone();

    let _ = menu.append(&status_item);
    #[cfg(target_os = "macos")]
    let _ = menu.append(&accessibility_item);
    let _ = menu.append_items(&[
        &retry_item,
        &PredefinedMenuItem::separator(),
        &toggle_item,
        &remember_per_app_item,
        &pause_app_item,
        &paused_apps_submenu,
        &learned_words_submenu,
        &PredefinedMenuItem::separator(),
        &preeti_item,
        &danda_item,
        &nepali_digits_item,
        &chat_keep_item,
        &autostart_item,
        &idle_submenu,
        &PredefinedMenuItem::separator(),
        &text_tools_submenu,
        &shortcuts_submenu,
        &welcome_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    let mut handles = TrayMenuHandles {
        menu,
        status_item,
        retry_item,
        #[cfg(target_os = "macos")]
        accessibility_item,
        toggle_item,
        remember_per_app_item,
        pause_app_item,
        paused_apps_submenu,
        paused_app_items: Vec::new(),
        paused_app_entries: Vec::new(),
        reset_paused_apps_id: MenuId::new("reset-paused-apps"),
        open_config_id: MenuId::new("open-config"),
        learned_words_submenu,
        learned_word_items: Vec::new(),
        learned_word_entries: Vec::new(),
        manage_dictionary_id: MenuId::new("manage-user-dictionary"),
        clear_learned_words_id: MenuId::new("clear-learned-words"),
        open_learned_file_id: MenuId::new("open-learned-file"),
        preeti_item,
        danda_item,
        nepali_digits_item,
        chat_keep_item,
        autostart_item,
        idle_items,
        text_tool_items,
        shortcut_items,
        preset_items,
        reset_hotkeys_item,
        customize_hotkeys_item,
        welcome_item,
        quit_id,
    };
    handles.rebuild_paused_apps_submenu(paused_entries);
    handles.rebuild_learned_words_submenu(learned_entries);
    handles
}

fn tray_state_and_tooltip_for(
    enabled: bool,
    preeti: bool,
    paused_reason: Option<&str>,
    error_reason: Option<&str>,
    hotkeys: &Hotkeys,
    is_macos: bool,
) -> (TrayState, String) {
    let toggle = format_shortcut_for(hotkeys.toggle, is_macos);
    if let Some(reason) = error_reason {
        (TrayState::Error, format!("Nepali Typing — Error: {reason}"))
    } else if !enabled {
        (TrayState::Off, format!("Nepali Typing — OFF ({toggle})"))
    } else if let Some(reason) = paused_reason {
        let tooltip = if reason.starts_with("Paused") {
            format!("Nepali Typing — {reason}")
        } else {
            format!("Nepali Typing — Paused ({reason})")
        };
        (TrayState::Paused, tooltip)
    } else if preeti {
        (TrayState::OnPreeti, format!("Nepali Typing — ON (Preeti) ({toggle})"))
    } else {
        (TrayState::On, format!("Nepali Typing — ON ({toggle})"))
    }
}

fn tray_state_and_tooltip(
    enabled: bool,
    preeti: bool,
    paused_reason: Option<&str>,
    error_reason: Option<&str>,
    hotkeys: &Hotkeys,
) -> (TrayState, String) {
    tray_state_and_tooltip_for(
        enabled,
        preeti,
        paused_reason,
        error_reason,
        hotkeys,
        cfg!(target_os = "macos"),
    )
}

fn update_tray_ui(
    tray: Option<&TrayIcon>,
    handles: Option<&TrayMenuHandles>,
    enabled: bool,
    preeti: bool,
    paused_reason: Option<&str>,
    errors: &ActiveErrors,
    hotkeys: &Hotkeys,
    hotkey_preset: HotkeyPreset,
) {
    let error_reason = errors.summary();
    let is_macos = cfg!(target_os = "macos");
    if let Some(h) = handles {
        h.status_item
            .set_text(tray_status_label(enabled, preeti, paused_reason, error_reason));
        h.retry_item.set_enabled(errors.has_any());
        #[cfg(target_os = "macos")]
        h.accessibility_item.set_enabled(errors.has_permission_error());
        h.toggle_item.set_text(toggle_menu_label_for(hotkeys, is_macos));
        h.toggle_item.set_checked(enabled);
        for (tool_key, label) in text_tool_menu_items(hotkeys, is_macos) {
            if let Some((_, item)) = h.text_tool_items.iter().find(|(k, _)| *k == tool_key) {
                item.set_text(label);
            }
        }
        let labels = shortcut_menu_labels(hotkeys, is_macos);
        for (item, label) in h.shortcut_items.iter().zip(labels.iter()) {
            item.set_text(label);
        }
        for (preset, item) in &h.preset_items {
            item.set_checked(*preset == hotkey_preset);
        }
    }
    let Some(tray) = tray else { return };
    let (state, tooltip) = tray_state_and_tooltip(enabled, preeti, paused_reason, error_reason, hotkeys);
    if let Ok(icon) = icons::build(state) {
        let _ = tray.set_icon(Some(icon));
    }
    let _ = tray.set_tooltip(Some(tooltip));
}

fn run_focus_watcher_loop<F>(
    mut focus_cache: os_context::FocusCache<F>,
    shared_focus: os_context::SharedFocusState,
    refresh_rx: Receiver<()>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
    poll_interval: Duration,
    quitting: &AtomicBool,
    mut send_ui: impl FnMut(AppEvent),
) where
    F: FnMut(&mut os_context::PlatformState) -> os_context::FocusContext,
{
    let mut last_app_id: Option<String> = None;
    let mut last_paused_reason: Option<String> = None;

    let mut publish = |focus: os_context::FocusContext| {
        if focus
            .app_id
            .as_deref()
            .is_some_and(os_context::is_self_app)
        {
            return;
        }
        shared_focus.update(focus.clone());
        let paused_reason = {
            let list = excluded_apps.read().unwrap_or_else(|e| e.into_inner());
            paused_reason_for_focus(&focus, &list)
        };
        if focus.app_id != last_app_id || paused_reason != last_paused_reason {
            last_app_id = focus.app_id.clone();
            last_paused_reason = paused_reason.clone();
            send_ui(AppEvent::FocusChanged {
                app_id: focus.app_id.clone(),
                display_name: focus.app_display_name(),
                paused_reason,
            });
        }
    };

    // Seed SharedFocusState immediately before entering the event-driven poll loop.
    if !quitting.load(Ordering::SeqCst) {
        publish(focus_cache.get());
    }

    while !quitting.load(Ordering::SeqCst) {
        match refresh_rx.recv_timeout(poll_interval) {
            Ok(()) => {
                if quitting.load(Ordering::SeqCst) {
                    break;
                }
                focus_cache.invalidate();
                publish(focus_cache.get());
            }
            Err(RecvTimeoutError::Timeout) => {
                if quitting.load(Ordering::SeqCst) {
                    break;
                }
                publish(focus_cache.get());
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn spawn_focus_watcher(
    shared_focus: os_context::SharedFocusState,
    refresh_rx: Receiver<()>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
    proxy: EventLoopProxy<AppEvent>,
) {
    let _ = std::thread::Builder::new()
        .name("tlm-focus-watch".into())
        .spawn(move || {
            let focus_cache = os_context::FocusCache::with_ttl(Duration::from_millis(200));
            run_focus_watcher_loop(
                focus_cache,
                shared_focus,
                refresh_rx,
                excluded_apps,
                FOCUS_POLL_INTERVAL,
                &QUITTING,
                |ev| {
                    let _ = proxy.send_event(ev);
                },
            );
        });
}

fn spawn_caret_watcher(
    shared_caret: caret::SharedCaretState,
    refresh_rx: Receiver<()>,
    proxy: EventLoopProxy<AppEvent>,
) {
    let _ = std::thread::Builder::new()
        .name("tlm-caret-watch".into())
        .spawn(move || {
            let mut backend = caret::PlatformCaretBackend::default();
            caret::run_caret_watcher_loop(
                shared_caret,
                refresh_rx,
                &QUITTING,
                || backend.query_raw(),
                || {
                    let _ = proxy.send_event(AppEvent::CaretUpdated);
                },
            );
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HotkeyDispatch {
    None,
    Toggle,
    Cycle,
    Revert,
    Tool(&'static str),
}

fn dispatch_hotkey(
    hotkeys: &Hotkeys,
    mods: HotkeyModifiers,
    key: Key,
    enabled: bool,
    paused: bool,
    fresh: bool,
) -> HotkeyDispatch {
    let Some(action) = hotkeys.match_action(mods, key) else {
        return HotkeyDispatch::None;
    };
    match action {
        HotkeyAction::Toggle => HotkeyDispatch::Toggle,
        HotkeyAction::Cycle if enabled && !paused && fresh => HotkeyDispatch::Cycle,
        HotkeyAction::Revert if enabled && !paused && fresh => HotkeyDispatch::Revert,
        HotkeyAction::Fix | HotkeyAction::Preeti2Uni | HotkeyAction::Uni2Preeti if !paused => {
            HotkeyDispatch::Tool(action.tool_name().unwrap())
        }
        _ => HotkeyDispatch::None,
    }
}

struct ListenerState {
    mod_tracker: ModifierTracker,
    guard: InputGuard,
    shared_focus: os_context::SharedFocusState,
    shared_caret: caret::SharedCaretState,
    welcome_focused: Arc<AtomicBool>,
    suppressed_keys: Vec<Key>,
}

impl ListenerState {
    #[cfg_attr(not(test), allow(dead_code))]
    fn new(shared_focus: os_context::SharedFocusState) -> Self {
        Self::new_with_welcome(shared_focus, Arc::new(AtomicBool::new(false)))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn new_with_welcome(
        shared_focus: os_context::SharedFocusState,
        welcome_focused: Arc<AtomicBool>,
    ) -> Self {
        let (shared_caret, _rx) = caret::SharedCaretState::new();
        Self::new_with_welcome_and_caret(shared_focus, shared_caret, welcome_focused)
    }

    fn new_with_welcome_and_caret(
        shared_focus: os_context::SharedFocusState,
        shared_caret: caret::SharedCaretState,
        welcome_focused: Arc<AtomicBool>,
    ) -> Self {
        Self {
            mod_tracker: ModifierTracker::default(),
            guard: InputGuard::default(),
            shared_focus,
            shared_caret,
            welcome_focused,
            suppressed_keys: Vec::with_capacity(4),
        }
    }

    fn mark_suppressed(&mut self, k: Key) {
        if !self.suppressed_keys.contains(&k) {
            self.suppressed_keys.push(k);
        }
    }

    fn take_suppressed(&mut self, k: Key) -> bool {
        if let Some(pos) = self.suppressed_keys.iter().position(|&x| x == k) {
            self.suppressed_keys.swap_remove(pos);
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_event(
        &mut self,
        event: InputEvent,
        tx: &Sender<Job>,
        enabled: &AtomicBool,
        preeti: &AtomicBool,
        nepali_digits: &AtomicBool,
        reset_buf: &AtomicBool,
        commit_picked: &AtomicBool,
        excluded_apps: &RwLock<Vec<String>>,
        per_app: &RwLock<PerAppInputState>,
        hotkeys: &RwLock<Hotkeys>,
        recording_hotkeys: &AtomicBool,
        live: &Mutex<LiveState>,
        popup_bounds: &SharedPopupBounds,
        grab: &GrabController,
        send_ui: &mut impl FnMut(AppEvent),
    ) -> KeyDecision {
        if QUITTING.load(Ordering::SeqCst) || INJECTING.load(Ordering::SeqCst) {
            return KeyDecision::Pass;
        }
        if commit_picked.swap(false, Ordering::SeqCst) {
            self.guard.buf.clear();
            self.guard.span.clear();
            self.guard.fresh = true;
            grab.release_all();
        }
        if reset_buf.swap(false, Ordering::SeqCst) {
            self.guard.reset_buffers();
            self.shared_focus.request_refresh();
            self.shared_caret.invalidate();
            live.lock().unwrap().clear();
            grab.release_all();
            send_ui(AppEvent::HidePopup);
        }
        match event {
            InputEvent::ButtonPress(pos) => {
                if let Some((mx, my)) = pos {
                    let inside_popup = popup_bounds
                        .lock()
                        .ok()
                        .and_then(|b| *b)
                        .is_some_and(|b| b.contains(mx, my));
                    if inside_popup {
                        return KeyDecision::Pass;
                    }
                }
                self.shared_focus.request_refresh();
                self.shared_caret.invalidate();
                self.guard.reset_buffers();
                live.lock().unwrap().clear();
                grab.release_all();
                send_ui(AppEvent::HidePopup);
                let in_welcome = self.welcome_focused.load(Ordering::Acquire);
                if !in_welcome {
                    let focus = self.shared_focus.snapshot();
                    let (paused_reason, focus_changed) = {
                        let list = excluded_apps.read().unwrap_or_else(|e| e.into_inner());
                        self.guard.update_focus(&focus, &list)
                    };
                    let restored_enabled =
                        sync_enabled_for_focus(per_app, focus.app_id.as_deref(), enabled);
                    if focus_changed || restored_enabled.is_some() {
                        send_ui(AppEvent::FocusChanged {
                            app_id: focus.app_id.clone(),
                            display_name: focus.app_display_name(),
                            paused_reason,
                        });
                    }
                }
                KeyDecision::Pass
            }
            InputEvent::KeyRelease(k) => {
                if self.mod_tracker.on_release(k) {
                    MODS_DOWN.store(self.mod_tracker.any(), Ordering::SeqCst);
                }
                if self.take_suppressed(k) {
                    KeyDecision::Suppress
                } else {
                    KeyDecision::Pass
                }
            }
            InputEvent::KeyPress(k) => {
                if self.mod_tracker.on_press(k) {
                    MODS_DOWN.store(self.mod_tracker.any(), Ordering::SeqCst);
                    return KeyDecision::Pass;
                }
                let mods = self.mod_tracker.modifiers();
                let (shift, ctrl, alt, meta) = (mods.shift, mods.ctrl, mods.alt, mods.meta);

                if recording_hotkeys.load(Ordering::Acquire) {
                    self.guard.reset_buffers();
                    live.lock().unwrap().clear();
                    grab.release_all();
                    send_ui(AppEvent::HidePopup);
                    send_ui(AppEvent::RecorderKeyCaptured { mods, key: k });
                    self.mark_suppressed(k);
                    return KeyDecision::Suppress;
                }

                let in_welcome = self.welcome_focused.load(Ordering::Acquire);
                let paused_reason = if in_welcome {
                    None
                } else {
                    if ctrl || alt || meta || matches!(k, Key::Tab | Key::Return | Key::KpReturn) {
                        self.shared_focus.request_refresh();
                    }
                    let focus = self.shared_focus.snapshot();
                    let (paused_reason, focus_changed) = {
                        let list = excluded_apps.read().unwrap_or_else(|e| e.into_inner());
                        self.guard.update_focus(&focus, &list)
                    };
                    let restored_enabled =
                        sync_enabled_for_focus(per_app, focus.app_id.as_deref(), enabled);
                    if focus_changed || restored_enabled.is_some() {
                        self.shared_caret.invalidate();
                        live.lock().unwrap().clear();
                        grab.release_all();
                        send_ui(AppEvent::HidePopup);
                        send_ui(AppEvent::FocusChanged {
                            app_id: focus.app_id.clone(),
                            display_name: focus.app_display_name(),
                            paused_reason: paused_reason.clone(),
                        });
                    }
                    paused_reason
                };
                let effective_paused_reason = paused_reason;
                if let Some(t) = &self.guard.pending {
                    let mut t = t.lock().unwrap();
                    if !t.started {
                        if effective_paused_reason.is_some() || ctrl || alt || meta {
                            t.abort = true;
                        } else if let Some(c) = letter(k, shift) {
                            t.extra.push(c);
                        } else if let Some(d) = delimiter(k, shift) {
                            t.extra.push(d);
                        } else if k == Key::Backspace {
                            if t.extra.pop().is_none() {
                                t.abort = true;
                            }
                        } else {
                            t.abort = true;
                        }
                    }
                }
                if mods.has_non_shift() {
                    let matched_action = {
                        let hk = hotkeys.read().unwrap_or_else(|e| e.into_inner());
                        let is_enabled = enabled.load(Ordering::SeqCst);
                        let action = hk.match_action(mods, k);
                        let dispatch = dispatch_hotkey(
                            &hk,
                            mods,
                            k,
                            is_enabled,
                            effective_paused_reason.is_some(),
                            self.guard.fresh,
                        );
                        (action, dispatch)
                    };
                    if let (Some(_), dispatch) = matched_action {
                        match dispatch {
                            HotkeyDispatch::Toggle => {
                                let next = !enabled.load(Ordering::SeqCst);
                                enabled.store(next, Ordering::SeqCst);
                                let app_for_toggle = if in_welcome {
                                    None
                                } else {
                                    self.guard.last_app_id.as_deref()
                                };
                                let per_app_recorded = per_app
                                    .write()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .record_toggle(app_for_toggle, next);
                                self.guard.reset_buffers();
                                live.lock().unwrap().clear();
                                grab.release_all();
                                send_ui(AppEvent::HidePopup);
                                send_ui(AppEvent::ToggleChanged {
                                    enabled: next,
                                    per_app_recorded,
                                });
                            }
                            HotkeyDispatch::Cycle => {
                                let _ = tx.send(Job::Cycle);
                            }
                            HotkeyDispatch::Revert => {
                                let _ = tx.send(Job::Revert);
                                self.guard.fresh = false;
                            }
                            HotkeyDispatch::Tool(tool) => {
                                self.guard.reset_buffers();
                                live.lock().unwrap().clear();
                                grab.release_all();
                                send_ui(AppEvent::HidePopup);
                                let _ = tx.send(Job::Tool(tool));
                            }
                            HotkeyDispatch::None => {}
                        }
                        return KeyDecision::Pass;
                    }
                }
                if !enabled.load(Ordering::SeqCst) || effective_paused_reason.is_some() {
                    return KeyDecision::Pass;
                }
                if !ctrl
                    && !alt
                    && !meta
                    && !self.guard.buf.is_empty()
                    && !self.guard.span.is_guarded()
                {
                    if k == Key::Escape {
                        let had_candidates = {
                            let mut st = live.lock().unwrap();
                            let had = !st.candidates.is_empty();
                            if had {
                                st.clear();
                            }
                            had
                        };
                        if had_candidates {
                            self.guard.reset_buffers();
                            grab.release_all();
                            send_ui(AppEvent::HidePopup);
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if k == Key::Tab {
                        let use_preeti = preeti.load(Ordering::SeqCst);
                        let delta = if shift { -1 } else { 1 };
                        if let Some(model) = live.lock().unwrap().move_selection(delta, use_preeti) {
                            send_ui(AppEvent::ShowPopup(model));
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if k == Key::PageDown && !shift {
                        let use_preeti = preeti.load(Ordering::SeqCst);
                        if let Some(model) = live.lock().unwrap().move_page(1, use_preeti) {
                            send_ui(AppEvent::ShowPopup(model));
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if k == Key::PageUp && !shift {
                        let use_preeti = preeti.load(Ordering::SeqCst);
                        if let Some(model) = live.lock().unwrap().move_page(-1, use_preeti) {
                            send_ui(AppEvent::ShowPopup(model));
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if k == Key::DownArrow {
                        let use_preeti = preeti.load(Ordering::SeqCst);
                        if let Some(model) = live.lock().unwrap().move_selection(1, use_preeti) {
                            send_ui(AppEvent::ShowPopup(model));
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if k == Key::UpArrow {
                        let use_preeti = preeti.load(Ordering::SeqCst);
                        if let Some(model) = live.lock().unwrap().move_selection(-1, use_preeti) {
                            send_ui(AppEvent::ShowPopup(model));
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if matches!(k, Key::Return | Key::KpReturn) {
                        let picked = {
                            let mut st = live.lock().unwrap();
                            if !st.candidates.is_empty() {
                                let sel = st.selected;
                                st.clear();
                                Some(sel)
                            } else {
                                None
                            }
                        };
                        if let Some(idx) = picked {
                            let extra_erase = if grab.is_key_suppressed(k) { 0 } else { 1 };
                            let forward_erase = self.guard.forward_erase();
                            let roman = std::mem::take(&mut self.guard.buf);
                            self.guard.cursor = 0;
                            self.guard.span.clear();
                            self.guard.fresh = true;
                            grab.release_all();
                            send_ui(AppEvent::HidePopup);
                            let _ = tx.send(Job::CommitPick { roman, idx, extra_erase, forward_erase });
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                    if let Some(slot) = candidate_digit(k, shift) {
                        let picked = {
                            let mut st = live.lock().unwrap();
                            if let Some(idx) = st.global_index_for_slot(slot) {
                                st.clear();
                                Some(idx)
                            } else {
                                None
                            }
                        };
                        if let Some(idx) = picked {
                            let extra_erase = if grab.is_key_suppressed(k) { 0 } else { 1 };
                            let forward_erase = self.guard.forward_erase();
                            let roman = std::mem::take(&mut self.guard.buf);
                            self.guard.cursor = 0;
                            self.guard.span.clear();
                            self.guard.fresh = true;
                            grab.release_all();
                            send_ui(AppEvent::HidePopup);
                            let _ = tx.send(Job::CommitPick { roman, idx, extra_erase, forward_erase });
                            self.mark_suppressed(k);
                            return KeyDecision::Suppress;
                        }
                    }
                }
                let convert_digits =
                    nepali_digits.load(Ordering::SeqCst) && !preeti.load(Ordering::SeqCst);
                match self
                    .guard
                    .handle_key_press_with_digits(k, shift, ctrl, alt, meta, convert_digits)
                {
                    KeyAction::Warm => {
                        if should_queue_warm(&ENGINE_LOADED, &WARM_PENDING) {
                            let _ = tx.send(Job::Warm);
                        }
                        if !self.guard.buf.is_empty() && !self.guard.span.is_guarded() {
                            // Kick off async caret lookup in parallel with transliteration preview
                            // so the fresh anchor is often ready before ShowPopup reaches the UI thread.
                            self.shared_caret.request_refresh();
                            let seq = {
                                let mut st = live.lock().unwrap();
                                st.forward_erase = self.guard.forward_erase();
                                st.seq = st.seq.wrapping_add(1);
                                st.seq
                            };
                            let _ = tx.send(Job::Preview { roman: self.guard.buf.clone(), seq });
                        }
                    }
                    KeyAction::CursorMoved => {
                        live.lock().unwrap().forward_erase = self.guard.forward_erase();
                    }
                    KeyAction::Numeral(ch) => {
                        let had_live = {
                            let mut st = live.lock().unwrap();
                            let had = !st.roman.is_empty() || !st.candidates.is_empty();
                            st.clear();
                            had
                        };
                        if had_live {
                            grab.release_all();
                            send_ui(AppEvent::HidePopup);
                        }
                        let _ = tx.send(Job::Numeral(ch));
                    }
                    KeyAction::Convert { roman, delimiter, forward_erase, typed } => {
                        let selected = {
                            let mut st = live.lock().unwrap();
                            let s = st.selected;
                            st.clear();
                            s
                        };
                        grab.release_all();
                        send_ui(AppEvent::HidePopup);
                        let _ = tx.send(Job::Convert { roman, delimiter, selected, forward_erase, typed });
                    }
                    KeyAction::None => {
                        if !self.guard.buf.is_empty()
                            && !self.guard.span.is_guarded()
                            && (letter(k, shift).is_some() || matches!(k, Key::Backspace | Key::Delete))
                        {
                            let seq = {
                                let mut st = live.lock().unwrap();
                                st.forward_erase = self.guard.forward_erase();
                                st.seq = st.seq.wrapping_add(1);
                                st.seq
                            };
                            let _ = tx.send(Job::Preview { roman: self.guard.buf.clone(), seq });
                        } else {
                            let had_live = {
                                let mut st = live.lock().unwrap();
                                let had = !st.roman.is_empty() || !st.candidates.is_empty();
                                st.clear();
                                had
                            };
                            if had_live {
                                grab.release_all();
                                send_ui(AppEvent::HidePopup);
                            }
                        }
                    }
                }
                KeyDecision::Pass
            }
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PERMISSION_POLL_INTERVAL: Duration = Duration::from_secs(1);
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const MAX_AUTO_PERMISSION_RETRIES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
enum PermissionPollOutcome {
    AlreadyRunning,
    RetryLimitReached,
    Granted,
    Cancelled,
    Quitting,
}

/// Coordinates the macOS background Accessibility trust poller so at most one poll runs at a
/// time, manual retries cancel any in-flight poll, and repeated failures (e.g. missing Input
/// Monitoring after Accessibility is granted) back off and stop after a bounded cap.
#[derive(Clone)]
struct PermissionPollController {
    active: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    auto_retries: Arc<AtomicU32>,
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
struct PermissionPollLease {
    active: Arc<AtomicBool>,
}

impl Drop for PermissionPollLease {
    fn drop(&mut self) {
        self.active.store(false, Ordering::SeqCst);
    }
}

impl PermissionPollController {
    fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            auto_retries: Arc::new(AtomicU32::new(0)),
        }
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn try_begin_poll(&self) -> Result<PermissionPollLease, PermissionPollOutcome> {
        if self.auto_retries.load(Ordering::SeqCst) >= MAX_AUTO_PERMISSION_RETRIES {
            return Err(PermissionPollOutcome::RetryLimitReached);
        }
        if self.active.swap(true, Ordering::SeqCst) {
            return Err(PermissionPollOutcome::AlreadyRunning);
        }
        self.cancel.store(false, Ordering::SeqCst);
        Ok(PermissionPollLease {
            active: self.active.clone(),
        })
    }

    fn cancel_active_poll(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn record_auto_retry(&self) -> u32 {
        self.auto_retries.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn reset_auto_retries(&self) {
        self.auto_retries.store(0, Ordering::SeqCst);
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn poll_interval_for_current_attempt(&self, base: Duration) -> Duration {
        let shift = self.auto_retries.load(Ordering::SeqCst).min(2);
        base.saturating_mul(1u32 << shift)
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn run_permission_poll_loop<F, S, G>(
    controller: &PermissionPollController,
    quitting: &AtomicBool,
    base_interval: Duration,
    mut is_trusted: F,
    mut sleep_step: S,
    mut on_granted: G,
) -> PermissionPollOutcome
where
    F: FnMut() -> bool,
    S: FnMut(Duration),
    G: FnMut(),
{
    let _lease = match controller.try_begin_poll() {
        Ok(lease) => lease,
        Err(outcome) => return outcome,
    };
    let interval = controller.poll_interval_for_current_attempt(base_interval);
    loop {
        if quitting.load(Ordering::SeqCst) {
            return PermissionPollOutcome::Quitting;
        }
        if controller.is_cancelled() {
            return PermissionPollOutcome::Cancelled;
        }
        if is_trusted() {
            if quitting.load(Ordering::SeqCst) {
                return PermissionPollOutcome::Quitting;
            }
            if controller.is_cancelled() {
                return PermissionPollOutcome::Cancelled;
            }
            controller.record_auto_retry();
            on_granted();
            return PermissionPollOutcome::Granted;
        }
        sleep_step(interval);
    }
}

#[cfg(target_os = "macos")]
fn spawn_macos_permission_poll(
    controller: PermissionPollController,
    proxy: EventLoopProxy<AppEvent>,
) {
    if controller.is_active()
        || controller.auto_retries.load(Ordering::SeqCst) >= MAX_AUTO_PERMISSION_RETRIES
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("tlm-perm-poll".into())
        .spawn(move || {
            let cancel_check = controller.clone();
            let _ = run_permission_poll_loop(
                &controller,
                &QUITTING,
                PERMISSION_POLL_INTERVAL,
                key_hook::is_accessibility_trusted,
                move |total| {
                    let slice = Duration::from_millis(100);
                    let mut remaining = total;
                    while !remaining.is_zero() {
                        if QUITTING.load(Ordering::SeqCst) || cancel_check.is_cancelled() {
                            break;
                        }
                        let step = remaining.min(slice);
                        std::thread::sleep(step);
                        remaining = remaining.saturating_sub(step);
                    }
                },
                || {
                    let _ = proxy.send_event(AppEvent::PermissionsGranted);
                },
            );
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_listener(
    tx: Sender<Job>,
    enabled: Arc<AtomicBool>,
    preeti: Arc<AtomicBool>,
    nepali_digits: Arc<AtomicBool>,
    reset_buf: Arc<AtomicBool>,
    commit_picked: Arc<AtomicBool>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
    per_app: Arc<RwLock<PerAppInputState>>,
    shared_focus: os_context::SharedFocusState,
    shared_caret: caret::SharedCaretState,
    hotkeys: Arc<RwLock<Hotkeys>>,
    recording_hotkeys: Arc<AtomicBool>,
    welcome_focused: Arc<AtomicBool>,
    live: Arc<Mutex<LiveState>>,
    popup_bounds: SharedPopupBounds,
    grab: GrabController,
    errors: Arc<ErrorGate>,
    proxy: EventLoopProxy<AppEvent>,
    running: Arc<AtomicBool>,
) {
    if running.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("tlm-listener".into()).spawn(move || {
        let mut listener_state =
            ListenerState::new_with_welcome_and_caret(shared_focus, shared_caret, welcome_focused);
        let cb_proxy = proxy.clone();
        let cb_grab = grab.clone();
        let result = key_hook::run_grabber(move |event| {
            listener_state.handle_event(
                event,
                &tx,
                &enabled,
                &preeti,
                &nepali_digits,
                &reset_buf,
                &commit_picked,
                &excluded_apps,
                &per_app,
                &hotkeys,
                &recording_hotkeys,
                &live,
                &popup_bounds,
                &cb_grab,
                &mut |ev| {
                    let _ = cb_proxy.send_event(ev);
                },
            )
        });
        grab.release_all();
        running.store(false, Ordering::SeqCst);
        if let Err(e) = result {
            if !QUITTING.load(Ordering::SeqCst) {
                errors.notify_listener(&e);
                let _ = proxy.send_event(AppEvent::ErrorState(ErrorKind::Listener));
            }
        }
    });
}

/// libxdo converts text with the C library, which needs a UTF-8 locale.
#[cfg(target_os = "linux")]
fn utf8_locale() {
    use std::ffi::{c_char, c_int, CString};
    extern "C" {
        fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
    }
    const LC_ALL: c_int = 6;
    let empty = CString::new("").unwrap();
    let c_utf8 = CString::new("C.UTF-8").unwrap();
    let env_utf8 = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty()).is_some_and(|v| v.to_lowercase().contains("utf"));
    // SAFETY: both strings outlive the calls.
    unsafe {
        if !env_utf8 || setlocale(LC_ALL, empty.as_ptr()).is_null() {
            setlocale(LC_ALL, c_utf8.as_ptr());
        }
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinuxStartupAction {
    Proceed,
    NotifyAndExitWayland,
    NotifyAndDisableTyping { wayland: bool },
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn evaluate_linux_startup(
    wayland_display: Option<&str>,
    xdg_session_type: Option<&str>,
    x11_display: Option<&str>,
    ibus_active: bool,
) -> LinuxStartupAction {
    let is_wayland = xdg_session_type
        .is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
        || wayland_display.is_some_and(|s| !s.trim().is_empty());
    let has_x11 = x11_display.is_some_and(|s| !s.trim().is_empty());

    if is_wayland && !has_x11 {
        LinuxStartupAction::NotifyAndExitWayland
    } else if ibus_active {
        LinuxStartupAction::NotifyAndDisableTyping { wayland: false }
    } else if is_wayland {
        LinuxStartupAction::NotifyAndDisableTyping { wayland: true }
    } else {
        LinuxStartupAction::Proceed
    }
}

#[cfg(target_os = "linux")]
fn is_tlm_ibus_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) {
            if comm.trim() == "tlm-ibus" {
                return true;
            }
        }
    }
    false
}

fn main() {
    #[cfg(target_os = "linux")]
    utf8_locale();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        let cfg = config::load();
        println!("{}", help_text_for(&cfg.hotkeys, cfg!(target_os = "macos")));
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("tlm-desktop {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    for (flag, f) in [("--install", autostart::install as fn() -> Result<String, String>), ("--uninstall", autostart::uninstall)] {
        if args.iter().any(|a| a == flag) {
            match f() {
                Ok(m) => println!("{m}"),
                Err(e) => {
                    eprintln!("tlm-desktop: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
    }
    // one running copy is enough
    let tcp_lock = match TcpListener::bind("127.0.0.1:47651") {
        Ok(l) => l,
        Err(_) => {
            notify::notify_duplicate_instance();
            return;
        }
    };

    #[cfg(target_os = "linux")]
    let force_disable_typing = {
        let action = evaluate_linux_startup(
            std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var("DISPLAY").ok().as_deref(),
            is_tlm_ibus_running(),
        );
        match action {
            LinuxStartupAction::NotifyAndExitWayland => {
                notify::notify_linux_use_native_input_source(true, true);
                return;
            }
            LinuxStartupAction::NotifyAndDisableTyping { wayland } => {
                notify::notify_linux_use_native_input_source(wayland, false);
                true
            }
            LinuxStartupAction::Proceed => false,
        }
    };
    #[cfg(not(target_os = "linux"))]
    let force_disable_typing = false;

    let mut cfg = config::load();
    if force_disable_typing {
        cfg.enabled = false;
    }
    let dir = tlm_common::data::find();
    let errors = Arc::new(ErrorGate::new());
    let mut initial_errors = ActiveErrors::default();
    if dir.is_none() {
        errors.notify_missing_model();
        initial_errors.set(ErrorKind::MissingData);
    }
    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = event_loop.create_proxy();

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(AppEvent::Menu(event));
    })));

    let enabled_flag = Arc::new(AtomicBool::new(cfg.enabled));
    let preeti_flag = Arc::new(AtomicBool::new(cfg.output_format.is_preeti()));
    let danda_flag = Arc::new(AtomicBool::new(cfg.danda));
    let nepali_digits_flag = Arc::new(AtomicBool::new(cfg.nepali_digits));
    let chat_keep_flag = Arc::new(AtomicBool::new(cfg.chat_keep));
    let idle_secs_flag = Arc::new(AtomicU64::new(cfg.idle_secs));
    let reset_buf = Arc::new(AtomicBool::new(false));
    let commit_picked = Arc::new(AtomicBool::new(false));
    let excluded_apps = Arc::new(RwLock::new(cfg.excluded_apps.clone()));
    let per_app_state = Arc::new(RwLock::new(PerAppInputState::new(
        cfg.enabled,
        cfg.remember_per_app,
    )));
    let hotkeys_shared = Arc::new(RwLock::new(cfg.hotkeys.clone()));
    let recording_hotkeys = Arc::new(AtomicBool::new(false));
    let welcome_focused = Arc::new(AtomicBool::new(false));
    let listener_running = Arc::new(AtomicBool::new(false));
    let permission_poll = PermissionPollController::new();
    let live_state = Arc::new(Mutex::new(LiveState::default()));
    let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
    let grab_controller = GrabController::new();

    let (initial_user, _) =
        tlm_common::config::load_user_normalized_from(&tlm_common::config::learned_path());
    let state = WorkerState::new(
        initial_user.clone(),
        dir,
        errors.clone(),
        Some(proxy.clone()),
        chat_keep_flag.clone(),
    );
    let (tx, rx) = channel::<Job>();

    let w_danda = danda_flag.clone();
    let w_preeti = preeti_flag.clone();
    let w_idle_secs = idle_secs_flag.clone();
    let w_live = live_state.clone();
    let mut worker_handle = Some(
        std::thread::Builder::new()
            .name("tlm-worker".into())
            .spawn(move || worker(rx, state, w_live, w_danda, w_preeti, w_idle_secs))
            .expect("spawn worker thread"),
    );

    let (shared_focus, focus_refresh_rx) = os_context::SharedFocusState::new();
    let (shared_caret, caret_refresh_rx) = caret::SharedCaretState::new();

    // Run the active conditional key grabber on a dedicated thread so the main thread runs the native UI event loop.
    spawn_listener(
        tx.clone(),
        enabled_flag.clone(),
        preeti_flag.clone(),
        nepali_digits_flag.clone(),
        reset_buf.clone(),
        commit_picked.clone(),
        excluded_apps.clone(),
        per_app_state.clone(),
        shared_focus.clone(),
        shared_caret.clone(),
        hotkeys_shared.clone(),
        recording_hotkeys.clone(),
        welcome_focused.clone(),
        live_state.clone(),
        popup_bounds.clone(),
        grab_controller.clone(),
        errors.clone(),
        proxy.clone(),
        listener_running.clone(),
    );
    // Dedicated focus watcher owns all OS focus IPC and shares snapshots with ListenerState.
    spawn_focus_watcher(
        shared_focus.clone(),
        focus_refresh_rx,
        excluded_apps.clone(),
        proxy.clone(),
    );
    // Dedicated caret watcher owns all slow OS caret IPC (AT-SPI2 / X11 / macOS AX / Win32)
    // so CandidatePopup::show never blocks the UI event loop.
    spawn_caret_watcher(
        shared_caret.clone(),
        caret_refresh_rx,
        proxy.clone(),
    );

    let mut tray_icon: Option<TrayIcon> = None;
    let mut handles: Option<TrayMenuHandles> = None;
    let mut candidate_popup: Option<CandidatePopup> = None;
    let mut shortcut_editor: Option<ShortcutEditorWindow> = None;
    let mut welcome_window: Option<WelcomeWindow> = None;
    let mut editor_state = ShortcutEditorState::new(
        cfg.hotkeys.clone(),
        cfg.hotkey_preset,
        cfg!(target_os = "macos"),
    );
    let mut welcome_state = WelcomeState::from_hotkeys(
        &cfg.hotkeys,
        cfg!(target_os = "macos"),
        initial_errors.permission_summary_for(cfg!(target_os = "macos")),
    );
    let mut dict_editor: Option<DictEditorWindow> = None;
    let mut dict_state = DictEditorState::new(initial_user.clone());
    let mut active_errors = initial_errors;
    let mut current_app_id: Option<String> = None;
    let mut current_display_name: Option<String> = None;
    let mut recent_apps: Vec<(String, String)> = Vec::new();
    let mut session_toggled_apps: Vec<(String, String)> = Vec::new();
    let mut learned_words: Vec<(String, String)> = initial_user;
    let mut paused_reason: Option<String> = None;
    let mut job_tx = Some(tx);
    let mut tcp_lock = Some(tcp_lock);

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                let initial_focus = os_context::query_focus_once();
                if let Some(id) = initial_focus
                    .app_id
                    .as_deref()
                    .filter(|id| !os_context::is_self_app(id))
                {
                    let name = initial_focus
                        .app_display_name()
                        .unwrap_or_else(|| config::resolve_app_display_name(id, None));
                    record_app_entry(&mut recent_apps, id, Some(&name), MAX_RECENT_APPS);
                    current_app_id = Some(id.to_string());
                    current_display_name = Some(name);
                    paused_reason = paused_reason_for_focus(&initial_focus, &cfg.excluded_apps);
                    sync_enabled_for_focus(&per_app_state, Some(id), &enabled_flag);
                } else if initial_focus.is_password_field {
                    paused_reason = Some("Password field".to_string());
                }

                let entries = paused_submenu_entries(
                    &cfg,
                    &recent_apps,
                    &session_toggled_apps,
                    MAX_PAUSED_SUBMENU_APPS,
                );
                let learned_entries =
                    learned_submenu_entries(&learned_words, MAX_LEARNED_SUBMENU_WORDS);
                let built = build_tray_menu(
                    &cfg,
                    &active_errors,
                    paused_reason.as_deref(),
                    current_app_id.as_deref(),
                    current_display_name.as_deref(),
                    entries,
                    learned_entries,
                );
                let (state, tooltip) = tray_state_and_tooltip(
                    cfg.enabled,
                    cfg.output_format.is_preeti(),
                    paused_reason.as_deref(),
                    active_errors.summary(),
                    &cfg.hotkeys,
                );
                let mut builder = TrayIconBuilder::new()
                    .with_menu(Box::new(built.menu.clone()))
                    .with_tooltip(tooltip);
                if let Ok(icon) = icons::build(state) {
                    builder = builder.with_icon(icon);
                }
                match builder.build() {
                    Ok(t) => tray_icon = Some(t),
                    Err(e) => eprintln!("tlm-desktop: cannot create tray icon: {e}"),
                }
                let popup_proxy = proxy.clone();
                match CandidatePopup::new(
                    target,
                    popup_bounds.clone(),
                    shared_caret.clone(),
                    Arc::new(move |idx| {
                        let _ = popup_proxy.send_event(AppEvent::PopupClicked(idx));
                    }),
                ) {
                    Ok(p) => candidate_popup = Some(p),
                    Err(e) => eprintln!("tlm-desktop: cannot create candidate popup: {e}"),
                }
                let editor_proxy = proxy.clone();
                match ShortcutEditorWindow::new(target, recording_hotkeys.clone(), move |cmd| {
                    let _ = editor_proxy.send_event(AppEvent::EditorCommand(cmd));
                }) {
                    Ok(ed) => shortcut_editor = Some(ed),
                    Err(e) => eprintln!("tlm-desktop: cannot create shortcut editor: {e}"),
                }
                let welcome_proxy = proxy.clone();
                match WelcomeWindow::new(target, welcome_focused.clone(), move |cmd| {
                    let _ = welcome_proxy.send_event(AppEvent::WelcomeCommand(cmd));
                }) {
                    Ok(mut w) => {
                        if !cfg.onboarding_completed {
                            welcome_state.sync(
                                &cfg.hotkeys,
                                active_errors.permission_summary_for(cfg!(target_os = "macos")),
                            );
                            w.show(&welcome_state);
                        }
                        welcome_window = Some(w);
                    }
                    Err(e) => eprintln!("tlm-desktop: cannot create welcome window: {e}"),
                }
                let dict_proxy = proxy.clone();
                match DictEditorWindow::new(target, move |cmd| {
                    let _ = dict_proxy.send_event(AppEvent::DictCommand(cmd));
                }) {
                    Ok(de) => dict_editor = Some(de),
                    Err(e) => eprintln!("tlm-desktop: cannot create user dictionary window: {e}"),
                }
                handles = Some(built);
            }
            Event::WindowEvent { window_id, event: win_event, .. } => {
                let is_editor = shortcut_editor
                    .as_ref()
                    .is_some_and(|ed| ed.window_id() == window_id);
                let is_welcome = welcome_window
                    .as_ref()
                    .is_some_and(|w| w.window_id() == window_id);
                if is_editor {
                    match win_event {
                        WindowEvent::CloseRequested => {
                            editor_state.cancel_recording();
                            recording_hotkeys.store(false, Ordering::Release);
                            if let Some(ref mut ed) = shortcut_editor {
                                ed.hide();
                            }
                        }
                        WindowEvent::CursorMoved { position, .. } => {
                            if let Some(ref mut ed) = shortcut_editor {
                                ed.on_cursor_moved(position.x, position.y);
                            }
                        }
                        WindowEvent::MouseInput {
                            state: ElementState::Released,
                            button: MouseButton::Left,
                            ..
                        } => {
                            if let Some(cmd) =
                                shortcut_editor.as_ref().and_then(|ed| ed.on_mouse_click())
                            {
                                let _ = proxy.send_event(AppEvent::EditorCommand(cmd));
                            }
                        }
                        WindowEvent::ScaleFactorChanged { .. } => {
                            if let Some(ref mut ed) = shortcut_editor {
                                if ed.is_visible() {
                                    ed.refresh(&editor_state);
                                }
                            }
                        }
                        _ => {}
                    }
                } else if is_welcome {
                    match win_event {
                        WindowEvent::Focused(focused) => {
                            welcome_focused.store(focused, Ordering::Release);
                        }
                        WindowEvent::CloseRequested => {
                            welcome_focused.store(false, Ordering::Release);
                            if let Some(ref mut w) = welcome_window {
                                w.hide();
                            }
                            if !cfg.onboarding_completed {
                                cfg.onboarding_completed = true;
                                let _ = config::save(&cfg);
                            }
                        }
                        WindowEvent::CursorMoved { position, .. } => {
                            if let Some(ref mut w) = welcome_window {
                                w.on_cursor_moved(position.x, position.y);
                            }
                        }
                        WindowEvent::MouseInput {
                            state: ElementState::Released,
                            button: MouseButton::Left,
                            ..
                        } => {
                            if let Some(cmd) =
                                welcome_window.as_ref().and_then(|w| w.on_mouse_click())
                            {
                                let _ = proxy.send_event(AppEvent::WelcomeCommand(cmd));
                            }
                        }
                        WindowEvent::ScaleFactorChanged { .. } => {
                            if let Some(ref mut w) = welcome_window {
                                if w.is_visible() {
                                    w.refresh(&welcome_state);
                                }
                            }
                        }
                        _ => {}
                    }
                } else if dict_editor
                    .as_ref()
                    .is_some_and(|de| de.window_id() == window_id)
                {
                    match win_event {
                        WindowEvent::CloseRequested => {
                            dict_state.confirm_clear = false;
                            if let Some(ref mut de) = dict_editor {
                                de.hide();
                            }
                        }
                        WindowEvent::ScaleFactorChanged { .. } => {
                            if let Some(ref mut de) = dict_editor {
                                if de.is_visible() {
                                    de.refresh(&dict_state);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::RedrawRequested(window_id) => {
                if let Some(ref mut ed) = shortcut_editor {
                    if ed.window_id() == window_id && ed.is_visible() {
                        ed.on_redraw(&editor_state);
                    }
                }
                if let Some(ref mut w) = welcome_window {
                    if w.window_id() == window_id && w.is_visible() {
                        w.on_redraw(&welcome_state);
                    }
                }
                if let Some(ref mut de) = dict_editor {
                    if de.window_id() == window_id && de.is_visible() {
                        de.on_redraw(&dict_state);
                    }
                }
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::ShowPopup(model) => {
                    grab_controller.set_active_candidates(model.visible_candidates().len());
                    if let Some(ref mut p) = candidate_popup {
                        p.show(&model);
                    }
                }
                AppEvent::HidePopup => {
                    grab_controller.release_all();
                    if let Some(ref mut p) = candidate_popup {
                        p.hide();
                    }
                }
                AppEvent::CaretUpdated => {
                    if let Some(ref mut p) = candidate_popup {
                        p.on_caret_updated();
                    }
                }
                AppEvent::PopupClicked(slot) => {
                    let picked = {
                        let mut st = live_state.lock().unwrap();
                        if !st.roman.is_empty() {
                            if let Some(idx) = st.global_index_for_slot(slot) {
                                let roman = st.roman.clone();
                                let forward_erase = st.forward_erase;
                                st.clear();
                                Some((roman, idx, forward_erase))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some((roman, idx, forward_erase)) = picked {
                        commit_picked.store(true, Ordering::SeqCst);
                        grab_controller.release_all();
                        if let Some(ref mut p) = candidate_popup {
                            p.hide();
                        }
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::CommitPick { roman, idx, extra_erase: 0, forward_erase });
                        }
                    }
                }
                AppEvent::EditorCommand(cmd) => {
                    let mut changed = false;
                    match cmd {
                        EditorCommand::StartRecord(action) => {
                            editor_state.start_recording(action);
                            recording_hotkeys.store(true, Ordering::Release);
                        }
                        EditorCommand::ClearAction(action) => {
                            editor_state.clear_action(action);
                            recording_hotkeys.store(false, Ordering::Release);
                            changed = true;
                        }
                        EditorCommand::SelectPreset(preset) => {
                            editor_state.apply_preset(preset);
                            recording_hotkeys.store(false, Ordering::Release);
                            changed = true;
                        }
                        EditorCommand::ResetDefaults => {
                            editor_state.reset_defaults();
                            recording_hotkeys.store(false, Ordering::Release);
                            changed = true;
                        }
                        EditorCommand::Close => {
                            editor_state.cancel_recording();
                            recording_hotkeys.store(false, Ordering::Release);
                            if let Some(ref mut ed) = shortcut_editor {
                                ed.hide();
                            }
                        }
                    }
                    if changed {
                        cfg.hotkeys = editor_state.hotkeys.clone();
                        cfg.hotkey_preset = editor_state.preset;
                        if let Ok(mut hk) = hotkeys_shared.write() {
                            *hk = cfg.hotkeys.clone();
                        }
                        let _ = config::save(&cfg);
                        update_tray_ui(
                            tray_icon.as_ref(),
                            handles.as_ref(),
                            enabled_flag.load(Ordering::SeqCst),
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    }
                    if let Some(ref mut ed) = shortcut_editor {
                        if ed.is_visible() {
                            ed.refresh(&editor_state);
                        }
                    }
                    if changed {
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            if w.is_visible() {
                                w.refresh(&welcome_state);
                            }
                        }
                    }
                }
                AppEvent::WelcomeCommand(cmd) => match cmd {
                    WelcomeCommand::OpenAccessibilitySettings => {
                        #[cfg(target_os = "macos")]
                        open_accessibility_settings();
                    }
                    WelcomeCommand::Done => {
                        welcome_focused.store(false, Ordering::Release);
                        if let Some(ref mut w) = welcome_window {
                            w.hide();
                        }
                        if !cfg.onboarding_completed {
                            cfg.onboarding_completed = true;
                            let _ = config::save(&cfg);
                        }
                    }
                },
                AppEvent::DictCommand(cmd) => {
                    match dict_state.apply_command(cmd) {
                        DictOutcome::None => {}
                        DictOutcome::Close => {
                            if let Some(ref mut de) = dict_editor {
                                de.hide();
                            }
                        }
                        DictOutcome::Mutate(mutation) => {
                            if let Some(ref tx) = job_tx {
                                let job = match mutation {
                                    DictMutation::Upsert { roman, word } => {
                                        Job::UpsertLearned { roman, word }
                                    }
                                    DictMutation::Edit {
                                        old_roman,
                                        new_roman,
                                        word,
                                    } => Job::EditLearned {
                                        old_roman,
                                        new_roman,
                                        word,
                                    },
                                    DictMutation::Delete(roman) => Job::ForgetLearned(roman),
                                    DictMutation::ClearAll => Job::ClearLearned,
                                    DictMutation::Import(entries) => Job::ImportLearned(entries),
                                };
                                let _ = tx.send(job);
                            }
                        }
                    }
                    if let Some(ref mut de) = dict_editor {
                        if de.is_visible() {
                            de.refresh(&dict_state);
                        }
                    }
                }
                AppEvent::RecorderKeyCaptured { mods, key } => {
                    let mut hotkeys_updated = false;
                    match editor_state.handle_captured_key(mods, key) {
                        EditorOutcome::Updated => {
                            hotkeys_updated = true;
                            recording_hotkeys.store(false, Ordering::Release);
                            cfg.hotkeys = editor_state.hotkeys.clone();
                            cfg.hotkey_preset = editor_state.preset;
                            if let Ok(mut hk) = hotkeys_shared.write() {
                                *hk = cfg.hotkeys.clone();
                            }
                            let _ = config::save(&cfg);
                            update_tray_ui(
                                tray_icon.as_ref(),
                                handles.as_ref(),
                                enabled_flag.load(Ordering::SeqCst),
                                preeti_flag.load(Ordering::SeqCst),
                                paused_reason.as_deref(),
                                &active_errors,
                                &cfg.hotkeys,
                                cfg.hotkey_preset,
                            );
                        }
                        EditorOutcome::Cancelled => {
                            recording_hotkeys.store(false, Ordering::Release);
                        }
                        EditorOutcome::ValidationError(_) => {
                            // Keep recording active so the user can press a valid chord immediately.
                        }
                        EditorOutcome::Ignored => {
                            recording_hotkeys.store(false, Ordering::Release);
                        }
                    }
                    if let Some(ref mut ed) = shortcut_editor {
                        if ed.is_visible() {
                            ed.refresh(&editor_state);
                        }
                    }
                    if hotkeys_updated {
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            if w.is_visible() {
                                w.refresh(&welcome_state);
                            }
                        }
                    }
                }
                AppEvent::ToggleChanged {
                    enabled: is_on,
                    per_app_recorded,
                } => {
                    if !per_app_recorded {
                        cfg.enabled = is_on;
                        per_app_state
                            .write()
                            .unwrap_or_else(|e| e.into_inner())
                            .set_default_enabled(is_on);
                        let _ = config::save(&cfg);
                    }
                    if !is_on {
                        grab_controller.release_all();
                        if let Some(ref mut p) = candidate_popup {
                            p.hide();
                        }
                    }
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        is_on,
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                }
                AppEvent::FocusChanged {
                    app_id,
                    display_name,
                    paused_reason: next_paused,
                } => {
                    if app_id.as_deref().is_some_and(os_context::is_self_app) {
                        return;
                    }
                    shared_caret.invalidate();
                    if let Some(id) = app_id {
                        let resolved = config::resolve_app_display_name(&id, display_name.as_deref());
                        record_app_entry(&mut recent_apps, &id, Some(&resolved), MAX_RECENT_APPS);
                        if let Some(restored) =
                            sync_enabled_for_focus(&per_app_state, Some(&id), &enabled_flag)
                        {
                            if !restored {
                                grab_controller.release_all();
                                if let Some(ref mut p) = candidate_popup {
                                    p.hide();
                                }
                            }
                        }
                        current_app_id = Some(id);
                        current_display_name = Some(resolved);
                    }
                    paused_reason = next_paused;
                    if let Some(ref mut h) = handles {
                        let excluded = current_app_id
                            .as_deref()
                            .is_some_and(|id| cfg.is_app_excluded(id));
                        h.sync_pause_app_item(
                            current_app_id.as_deref(),
                            current_display_name.as_deref(),
                            excluded,
                        );
                        let entries = paused_submenu_entries(
                            &cfg,
                            &recent_apps,
                            &session_toggled_apps,
                            MAX_PAUSED_SUBMENU_APPS,
                        );
                        h.rebuild_paused_apps_submenu(entries);
                    }
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        enabled_flag.load(Ordering::SeqCst),
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                }
                AppEvent::ErrorState(kind) => {
                    active_errors.set(kind);
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        enabled_flag.load(Ordering::SeqCst),
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                    welcome_state.sync(
                        &cfg.hotkeys,
                        active_errors.permission_summary_for(cfg!(target_os = "macos")),
                    );
                    if let Some(ref mut w) = welcome_window {
                        if w.is_visible() {
                            w.refresh(&welcome_state);
                        }
                    }
                    #[cfg(target_os = "macos")]
                    if kind == ErrorKind::Listener {
                        spawn_macos_permission_poll(permission_poll.clone(), proxy.clone());
                    }
                }
                AppEvent::ClearError(kind) => {
                    active_errors.clear(kind);
                    if kind == ErrorKind::Listener {
                        permission_poll.reset_auto_retries();
                    }
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        enabled_flag.load(Ordering::SeqCst),
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                    welcome_state.sync(
                        &cfg.hotkeys,
                        active_errors.permission_summary_for(cfg!(target_os = "macos")),
                    );
                    if let Some(ref mut w) = welcome_window {
                        if w.is_visible() {
                            w.refresh(&welcome_state);
                        }
                    }
                }
                AppEvent::PermissionsGranted => {
                    if active_errors.injector {
                        errors.clear_injector();
                        active_errors.clear(ErrorKind::Injector);
                    }
                    if active_errors.listener {
                        errors.clear_listener();
                    }
                    if !listener_running.load(Ordering::SeqCst) {
                        active_errors.clear(ErrorKind::Listener);
                        if let Some(ref tx) = job_tx {
                            spawn_listener(
                                tx.clone(),
                                enabled_flag.clone(),
                                preeti_flag.clone(),
                                nepali_digits_flag.clone(),
                                reset_buf.clone(),
                                commit_picked.clone(),
                                excluded_apps.clone(),
                                per_app_state.clone(),
                                shared_focus.clone(),
                                shared_caret.clone(),
                                hotkeys_shared.clone(),
                                recording_hotkeys.clone(),
                                welcome_focused.clone(),
                                live_state.clone(),
                                popup_bounds.clone(),
                                grab_controller.clone(),
                                errors.clone(),
                                proxy.clone(),
                                listener_running.clone(),
                            );
                        }
                    }
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        enabled_flag.load(Ordering::SeqCst),
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                    welcome_state.sync(
                        &cfg.hotkeys,
                        active_errors.permission_summary_for(cfg!(target_os = "macos")),
                    );
                    if let Some(ref mut w) = welcome_window {
                        if w.is_visible() {
                            w.refresh(&welcome_state);
                        }
                    }
                    if let Some(ref tx) = job_tx {
                        let _ = tx.send(Job::RetrySetup);
                    }
                }
                AppEvent::ClearDataError => {
                    active_errors.clear_data();
                    update_tray_ui(
                        tray_icon.as_ref(),
                        handles.as_ref(),
                        enabled_flag.load(Ordering::SeqCst),
                        preeti_flag.load(Ordering::SeqCst),
                        paused_reason.as_deref(),
                        &active_errors,
                        &cfg.hotkeys,
                        cfg.hotkey_preset,
                    );
                }
                AppEvent::LearnedWordsChanged(next_user) => {
                    learned_words = next_user;
                    if let Some(ref mut h) = handles {
                        let entries =
                            learned_submenu_entries(&learned_words, MAX_LEARNED_SUBMENU_WORDS);
                        h.rebuild_learned_words_submenu(entries);
                    }
                    dict_state.sync_entries(learned_words.clone());
                    if let Some(ref mut de) = dict_editor {
                        if de.is_visible() {
                            de.refresh(&dict_state);
                        }
                    }
                }
                AppEvent::Menu(ev) => {
                    let Some(ref mut h) = handles else { return };
                    if ev.id == *h.retry_item.id() {
                        permission_poll.cancel_active_poll();
                        permission_poll.reset_auto_retries();
                        if active_errors.missing_data {
                            errors.clear_missing_model();
                        }
                        if active_errors.model_load {
                            errors.clear_model_load();
                        }
                        if active_errors.injector {
                            errors.clear_injector();
                            active_errors.clear(ErrorKind::Injector);
                        }
                        if active_errors.listener {
                            errors.clear_listener();
                        }
                        if !listener_running.load(Ordering::SeqCst) {
                            active_errors.clear(ErrorKind::Listener);
                            update_tray_ui(
                                tray_icon.as_ref(),
                                Some(h),
                                enabled_flag.load(Ordering::SeqCst),
                                preeti_flag.load(Ordering::SeqCst),
                                paused_reason.as_deref(),
                                &active_errors,
                                &cfg.hotkeys,
                                cfg.hotkey_preset,
                            );
                            if let Some(ref tx) = job_tx {
                                spawn_listener(
                                    tx.clone(),
                                    enabled_flag.clone(),
                                    preeti_flag.clone(),
                                    nepali_digits_flag.clone(),
                                    reset_buf.clone(),
                                    commit_picked.clone(),
                                    excluded_apps.clone(),
                                    per_app_state.clone(),
                                    shared_focus.clone(),
                                    shared_caret.clone(),
                                    hotkeys_shared.clone(),
                                    recording_hotkeys.clone(),
                                    welcome_focused.clone(),
                                    live_state.clone(),
                                    popup_bounds.clone(),
                                    grab_controller.clone(),
                                    errors.clone(),
                                    proxy.clone(),
                                    listener_running.clone(),
                                );
                            }
                        }
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            if w.is_visible() {
                                w.refresh(&welcome_state);
                            }
                        }
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::RetrySetup);
                        }
                    } else if h.is_accessibility_id(&ev.id) {
                        #[cfg(target_os = "macos")]
                        open_accessibility_settings();
                    } else if ev.id == *h.toggle_item.id() {
                        let next = h.toggle_item.is_checked();
                        enabled_flag.store(next, Ordering::SeqCst);
                        reset_buf.store(true, Ordering::SeqCst);
                        let per_app_recorded = per_app_state
                            .write()
                            .unwrap_or_else(|e| e.into_inner())
                            .record_toggle(current_app_id.as_deref(), next);
                        if !per_app_recorded {
                            cfg.enabled = next;
                            per_app_state
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .set_default_enabled(next);
                            let _ = config::save(&cfg);
                        }
                        if !next {
                            grab_controller.release_all();
                            if let Some(ref mut p) = candidate_popup {
                                p.hide();
                            }
                        }
                        update_tray_ui(
                            tray_icon.as_ref(),
                            Some(h),
                            next,
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    } else if ev.id == *h.remember_per_app_item.id() {
                        let next = h.remember_per_app_item.is_checked();
                        cfg.remember_per_app = next;
                        let current_enabled = enabled_flag.load(Ordering::SeqCst);
                        {
                            let mut state = per_app_state.write().unwrap_or_else(|e| e.into_inner());
                            state.set_remember_per_app(next);
                            if next {
                                state.record_toggle(current_app_id.as_deref(), current_enabled);
                            } else {
                                cfg.enabled = current_enabled;
                                state.set_default_enabled(current_enabled);
                            }
                        }
                        let _ = config::save(&cfg);
                    } else if ev.id == *h.pause_app_item.id() {
                        let target = if let Some(ref id) = current_app_id {
                            Some((id.clone(), current_display_name.clone()))
                        } else {
                            let focus = os_context::query_focus_once();
                            focus
                                .app_id
                                .as_deref()
                                .filter(|id| !os_context::is_self_app(id))
                                .map(|id| (id.to_string(), focus.app_display_name()))
                        };
                        if let Some((app, native_name)) = target {
                            let want_pause = h.pause_app_item.is_checked();
                            let friendly =
                                config::resolve_app_display_name(&app, native_name.as_deref());
                            cfg.set_app_excluded(&app, want_pause);
                            if let Ok(mut list) = excluded_apps.write() {
                                *list = cfg.excluded_apps.clone();
                            }
                            let _ = config::save(&cfg);
                            reset_buf.store(true, Ordering::SeqCst);
                            record_app_entry(&mut recent_apps, &app, Some(&friendly), MAX_RECENT_APPS);
                            record_app_entry(
                                &mut session_toggled_apps,
                                &app,
                                Some(&friendly),
                                MAX_PAUSED_SUBMENU_APPS,
                            );
                            current_app_id = Some(app.clone());
                            current_display_name = Some(friendly.clone());
                            paused_reason = if want_pause {
                                Some(format!("Paused in {friendly}"))
                            } else {
                                None
                            };
                            h.sync_pause_app_item(Some(&app), Some(&friendly), want_pause);
                            let entries = paused_submenu_entries(
                                &cfg,
                                &recent_apps,
                                &session_toggled_apps,
                                MAX_PAUSED_SUBMENU_APPS,
                            );
                            h.rebuild_paused_apps_submenu(entries);
                            update_tray_ui(
                                tray_icon.as_ref(),
                                Some(h),
                                enabled_flag.load(Ordering::SeqCst),
                                preeti_flag.load(Ordering::SeqCst),
                                paused_reason.as_deref(),
                                &active_errors,
                                &cfg.hotkeys,
                                cfg.hotkey_preset,
                            );
                        } else {
                            h.sync_pause_app_item(None, None, false);
                        }
                    } else if ev.id == h.reset_paused_apps_id {
                        cfg.excluded_apps = config::default_excluded_apps();
                        if let Ok(mut list) = excluded_apps.write() {
                            *list = cfg.excluded_apps.clone();
                        }
                        let _ = config::save(&cfg);
                        session_toggled_apps.clear();
                        reset_buf.store(true, Ordering::SeqCst);
                        let current_excluded = current_app_id
                            .as_deref()
                            .is_some_and(|id| cfg.is_app_excluded(id));
                        paused_reason = if current_excluded {
                            let name = current_app_id.as_deref().map(|id| {
                                config::resolve_app_display_name(id, current_display_name.as_deref())
                            });
                            name.map(|n| format!("Paused in {n}"))
                        } else if paused_reason.as_deref() == Some("Password field") {
                            Some("Password field".to_string())
                        } else {
                            None
                        };
                        h.sync_pause_app_item(
                            current_app_id.as_deref(),
                            current_display_name.as_deref(),
                            current_excluded,
                        );
                        let entries = paused_submenu_entries(
                            &cfg,
                            &recent_apps,
                            &session_toggled_apps,
                            MAX_PAUSED_SUBMENU_APPS,
                        );
                        h.rebuild_paused_apps_submenu(entries);
                        update_tray_ui(
                            tray_icon.as_ref(),
                            Some(h),
                            enabled_flag.load(Ordering::SeqCst),
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    } else if ev.id == h.open_config_id {
                        open_config_file(&cfg);
                    } else if ev.id == h.manage_dictionary_id {
                        dict_state.sync_entries(learned_words.clone());
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::ReloadLearned);
                        }
                        if let Some(ref mut de) = dict_editor {
                            de.show(&dict_state);
                        }
                    } else if ev.id == h.clear_learned_words_id {
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::ClearLearned);
                        }
                    } else if ev.id == h.open_learned_file_id {
                        open_learned_words_file();
                    } else if let Some(roman) = h
                        .learned_word_items
                        .iter()
                        .find(|(_, item)| ev.id == *item.id())
                        .map(|(r, _)| r.clone())
                    {
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::ForgetLearned(roman));
                        }
                    } else if let Some((app_id, want_pause)) = h
                        .paused_app_items
                        .iter()
                        .find(|(_, item)| ev.id == *item.id())
                        .map(|(id, item)| (id.clone(), item.is_checked()))
                    {
                        let friendly = h
                            .paused_app_entries
                            .iter()
                            .find(|e| e.app_id == app_id)
                            .map(|e| e.display_name.clone())
                            .unwrap_or_else(|| config::resolve_app_display_name(&app_id, None));
                        cfg.set_app_excluded(&app_id, want_pause);
                        if let Ok(mut list) = excluded_apps.write() {
                            *list = cfg.excluded_apps.clone();
                        }
                        let _ = config::save(&cfg);
                        reset_buf.store(true, Ordering::SeqCst);
                        record_app_entry(
                            &mut session_toggled_apps,
                            &app_id,
                            Some(&friendly),
                            MAX_PAUSED_SUBMENU_APPS,
                        );
                        if current_app_id.as_deref() == Some(app_id.as_str()) {
                            paused_reason = if want_pause {
                                Some(format!("Paused in {friendly}"))
                            } else {
                                None
                            };
                            h.sync_pause_app_item(
                                current_app_id.as_deref(),
                                current_display_name.as_deref(),
                                want_pause,
                            );
                        }
                        if let Some(entry) =
                            h.paused_app_entries.iter_mut().find(|e| e.app_id == app_id)
                        {
                            entry.paused = want_pause;
                        }
                        update_tray_ui(
                            tray_icon.as_ref(),
                            Some(h),
                            enabled_flag.load(Ordering::SeqCst),
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    } else if ev.id == *h.preeti_item.id() {
                        let next = h.preeti_item.is_checked();
                        preeti_flag.store(next, Ordering::SeqCst);
                        cfg.output_format = if next {
                            tlm_common::config::OutputFormat::Preeti
                        } else {
                            tlm_common::config::OutputFormat::Unicode
                        };
                        let _ = config::save(&cfg);
                        update_tray_ui(
                            tray_icon.as_ref(),
                            Some(h),
                            enabled_flag.load(Ordering::SeqCst),
                            next,
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                        if let Some(model) = live_state.lock().unwrap().current_popup(next) {
                            if let Some(ref mut p) = candidate_popup {
                                p.show(&model);
                            }
                        }
                    } else if ev.id == *h.danda_item.id() {
                        let next = h.danda_item.is_checked();
                        danda_flag.store(next, Ordering::SeqCst);
                        cfg.danda = next;
                        let _ = config::save(&cfg);
                    } else if ev.id == *h.nepali_digits_item.id() {
                        let next = h.nepali_digits_item.is_checked();
                        nepali_digits_flag.store(next, Ordering::SeqCst);
                        cfg.nepali_digits = next;
                        let _ = config::save(&cfg);
                    } else if ev.id == *h.chat_keep_item.id() {
                        let next = h.chat_keep_item.is_checked();
                        chat_keep_flag.store(next, Ordering::SeqCst);
                        cfg.chat_keep = next;
                        let _ = config::save(&cfg);
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::SetChatKeep(next));
                        }
                    } else if ev.id == *h.autostart_item.id() {
                        let want = h.autostart_item.is_checked();
                        let res = if want { autostart::install() } else { autostart::uninstall() };
                        if let Err(err) = res {
                            h.autostart_item.set_checked(!want);
                            notify::notify_autostart_error(&err);
                        }
                    } else if let Some((tool, _)) =
                        h.text_tool_items.iter().find(|(_, item)| ev.id == *item.id())
                    {
                        let tool = *tool;
                        reset_buf.store(true, Ordering::SeqCst);
                        live_state.lock().unwrap().clear();
                        if let Some(ref mut p) = candidate_popup {
                            p.hide();
                        }
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::Tool(tool));
                        }
                    } else if ev.id == *h.welcome_item.id() {
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            w.show(&welcome_state);
                        }
                    } else if ev.id == *h.customize_hotkeys_item.id() {
                        editor_state.sync(cfg.hotkeys.clone(), cfg.hotkey_preset);
                        recording_hotkeys.store(false, Ordering::Release);
                        if let Some(ref mut ed) = shortcut_editor {
                            ed.show(&editor_state);
                        }
                    } else if ev.id == *h.reset_hotkeys_item.id() {
                        let default_preset = HotkeyPreset::platform_default();
                        cfg.hotkey_preset = default_preset;
                        cfg.hotkeys = Hotkeys::from_preset(default_preset);
                        if let Ok(mut hk) = hotkeys_shared.write() {
                            *hk = cfg.hotkeys.clone();
                        }
                        let _ = config::save(&cfg);
                        recording_hotkeys.store(false, Ordering::Release);
                        editor_state.sync(cfg.hotkeys.clone(), cfg.hotkey_preset);
                        if let Some(ref mut ed) = shortcut_editor {
                            if ed.is_visible() {
                                ed.refresh(&editor_state);
                            }
                        }
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            if w.is_visible() {
                                w.refresh(&welcome_state);
                            }
                        }
                        update_tray_ui(
                            tray_icon.as_ref(),
                            handles.as_ref(),
                            enabled_flag.load(Ordering::SeqCst),
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    } else if let Some(&(preset, _)) =
                        h.preset_items.iter().find(|(_, item)| ev.id == *item.id())
                    {
                        cfg.hotkey_preset = preset;
                        cfg.hotkeys = Hotkeys::from_preset(preset);
                        if let Ok(mut hk) = hotkeys_shared.write() {
                            *hk = cfg.hotkeys.clone();
                        }
                        let _ = config::save(&cfg);
                        recording_hotkeys.store(false, Ordering::Release);
                        editor_state.sync(cfg.hotkeys.clone(), cfg.hotkey_preset);
                        if let Some(ref mut ed) = shortcut_editor {
                            if ed.is_visible() {
                                ed.refresh(&editor_state);
                            }
                        }
                        welcome_state.sync(
                            &cfg.hotkeys,
                            active_errors.permission_summary_for(cfg!(target_os = "macos")),
                        );
                        if let Some(ref mut w) = welcome_window {
                            if w.is_visible() {
                                w.refresh(&welcome_state);
                            }
                        }
                        update_tray_ui(
                            tray_icon.as_ref(),
                            handles.as_ref(),
                            enabled_flag.load(Ordering::SeqCst),
                            preeti_flag.load(Ordering::SeqCst),
                            paused_reason.as_deref(),
                            &active_errors,
                            &cfg.hotkeys,
                            cfg.hotkey_preset,
                        );
                    } else if ev.id == h.quit_id {
                        QUITTING.store(true, Ordering::SeqCst);
                        permission_poll.cancel_active_poll();
                        shared_focus.request_refresh();
                        recording_hotkeys.store(false, Ordering::Release);
                        welcome_focused.store(false, Ordering::Release);
                        grab_controller.release_all();
                        if let Some(tx) = job_tx.take() {
                            let _ = tx.send(Job::Quit);
                        }
                        if let Some(wh) = worker_handle.take() {
                            let _ = wh.join();
                        }
                        tcp_lock.take();
                        welcome_window.take();
                        shortcut_editor.take();
                        candidate_popup.take();
                        tray_icon.take();
                        *control_flow = ControlFlow::Exit;
                    } else if let Some(&(secs, _)) = h.idle_items.iter().find(|(_, item)| ev.id == *item.id()) {
                        for (s, item) in &h.idle_items {
                            item.set_checked(*s == secs);
                        }
                        idle_secs_flag.store(secs, Ordering::SeqCst);
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::IdleUpdated);
                        }
                        cfg.idle_secs = secs;
                        let _ = config::save(&cfg);
                    }
                }
            },
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    #[test]
    fn tray_state_and_tooltip_reflects_mode_and_error() {
        let hk = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let (st, tip) = tray_state_and_tooltip(true, false, None, None, &hk);
        assert_eq!(st, TrayState::On);
        assert!(tip.contains("ON"));
        assert!(!tip.contains("Preeti"));

        let (st, tip) = tray_state_and_tooltip(true, true, None, None, &hk);
        assert_eq!(st, TrayState::OnPreeti);
        assert!(tip.contains("ON (Preeti)"));

        let (st, tip) = tray_state_and_tooltip(false, false, None, None, &hk);
        assert_eq!(st, TrayState::Off);
        assert!(tip.contains("OFF"));

        let (st, tip) = tray_state_and_tooltip(true, false, Some("Password field"), None, &hk);
        assert_eq!(st, TrayState::Paused);
        assert!(tip.contains("Paused"));
        assert!(tip.contains("Password field"));

        let (st, tip) = tray_state_and_tooltip(true, true, Some("Paused in Terminal"), None, &hk);
        assert_eq!(st, TrayState::Paused);
        assert_eq!(tip, "Nepali Typing — Paused in Terminal");

        let (st, tip) =
            tray_state_and_tooltip(true, true, None, Some("Model files not found"), &hk);
        assert_eq!(st, TrayState::Error);
        assert!(tip.contains("Error"));
        assert!(tip.contains("Model files not found"));
    }

    #[test]
    fn with_delim_suppresses_danda_for_guarded_and_ascii() {
        // Devanagari word in normal context converts '.' to danda.
        assert_eq!(with_delim("नमस्ते", Some('.'), true, false), "नमस्ते।");
        // Danda disabled keeps '.'.
        assert_eq!(with_delim("नमस्ते", Some('.'), false, false), "नमस्ते.");
        // Guarded context suppresses danda even for Devanagari text.
        assert_eq!(with_delim("नमस्ते", Some('.'), true, true), "नमस्ते.");
        // ASCII text always keeps '.' instead of danda.
        assert_eq!(with_delim("nepal", Some('.'), true, false), "nepal.");
        assert_eq!(with_delim("example.com", Some('.'), true, false), "example.com.");
        assert_eq!(with_delim("https://example", Some('.'), true, false), "https://example.");
        // Non-period delimiters stay unchanged.
        assert_eq!(with_delim("नमस्ते", Some(' '), true, false), "नमस्ते ");
        // None delimiter appends nothing.
        assert_eq!(with_delim("नमस्ते", None, true, false), "नमस्ते");
    }

    fn key_for_char(c: char) -> (Key, bool) {
        match c {
            'a'..='z' => {
                let k = match c {
                    'a' => Key::KeyA, 'b' => Key::KeyB, 'c' => Key::KeyC, 'd' => Key::KeyD,
                    'e' => Key::KeyE, 'f' => Key::KeyF, 'g' => Key::KeyG, 'h' => Key::KeyH,
                    'i' => Key::KeyI, 'j' => Key::KeyJ, 'k' => Key::KeyK, 'l' => Key::KeyL,
                    'm' => Key::KeyM, 'n' => Key::KeyN, 'o' => Key::KeyO, 'p' => Key::KeyP,
                    'q' => Key::KeyQ, 'r' => Key::KeyR, 's' => Key::KeyS, 't' => Key::KeyT,
                    'u' => Key::KeyU, 'v' => Key::KeyV, 'w' => Key::KeyW, 'x' => Key::KeyX,
                    'y' => Key::KeyY, _ => Key::KeyZ,
                };
                (k, false)
            }
            ' ' => (Key::Space, false),
            '.' => (Key::Dot, false),
            ':' => (Key::SemiColon, true),
            '/' => (Key::Slash, false),
            '@' => (Key::Num2, true),
            _ => panic!("unsupported test char: {c:?}"),
        }
    }

    #[test]
    fn input_guard_skips_urls_emails_mentions_paths_and_converts_normal_words() {
        let mut guard = InputGuard::default();

        for guarded_input in [
            "https://example.com ",
            "www.nepal.gov.np ",
            "name@example.com ",
            "@handle ",
            "/usr/local/bin ",
        ] {
            let mut conversions = Vec::new();
            for c in guarded_input.chars() {
                let (k, shift) = key_for_char(c);
                if let KeyAction::Convert { roman, delimiter, .. } =
                    guard.handle_key_press(k, shift, false, false, false)
                {
                    conversions.push((roman, delimiter));
                }
            }
            assert!(
                conversions.is_empty(),
                "expected zero conversions for {guarded_input:?}, got {conversions:?}"
            );
        }

        // Normal Nepali word after guarded spans still converts properly.
        let mut normal_conversions = Vec::new();
        for c in "namaste.".chars() {
            let (k, shift) = key_for_char(c);
            if let KeyAction::Convert { roman, delimiter, .. } =
                guard.handle_key_press(k, shift, false, false, false)
            {
                normal_conversions.push((roman, delimiter));
            }
        }
        assert_eq!(normal_conversions, vec![("namaste".to_string(), '.')]);
    }

    #[test]
    fn input_guard_clears_buffers_on_focus_change_password_and_nav_keys() {
        let mut guard = InputGuard::default();
        let excluded = config::default_excluded_apps();

        // Type partial word in normal chat app
        let chat = os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        };
        let (paused, changed) = guard.update_focus(&chat, &excluded);
        assert!(paused.is_none());
        assert!(changed);
        for c in "namas".chars() {
            let (k, shift) = key_for_char(c);
            guard.handle_key_press(k, shift, false, false, false);
        }
        assert_eq!(guard.buf, "namas");
        assert_eq!(guard.span.as_str(), "namas");

        // Switching to password field pauses and clears buffers
        let pwd = os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: true,
        };
        let (paused, changed) = guard.update_focus(&pwd, &excluded);
        assert_eq!(paused.as_deref(), Some("Password field"));
        assert!(changed);
        assert!(guard.buf.is_empty());
        assert!(guard.span.as_str().is_empty());

        // Switching to an excluded terminal pauses with friendly display name and clears buffers
        let term = os_context::FocusContext {
            app_id: Some("com.apple.terminal".into()),
            display_name: None,
            is_password_field: false,
        };
        let (paused, changed) = guard.update_focus(&term, &excluded);
        assert_eq!(paused.as_deref(), Some("Paused in Terminal"));
        assert!(changed);

        // Self-focus (clicking the tray) is ignored and keeps the prior paused state
        let self_focus = os_context::FocusContext {
            app_id: Some("tlm-desktop".into()),
            display_name: Some("tlm-desktop".into()),
            is_password_field: false,
        };
        let (paused, changed) = guard.update_focus(&self_focus, &excluded);
        assert_eq!(paused.as_deref(), Some("Paused in Terminal"));
        assert!(!changed);

        // Returning to chat resumes
        let (paused, changed) = guard.update_focus(&chat, &excluded);
        assert!(paused.is_none());
        assert!(changed);

        // Out-of-bounds navigation key clears both buffers; in-bounds LeftArrow moves cursor
        for c in "nepal".chars() {
            let (k, shift) = key_for_char(c);
            guard.handle_key_press(k, shift, false, false, false);
        }
        guard.handle_key_press(Key::LeftArrow, false, false, false, false);
        assert_eq!(guard.buf, "nepal");
        assert_eq!(guard.cursor, 4);
        guard.handle_key_press(Key::Home, false, false, false, false);
        assert!(guard.buf.is_empty());
        assert_eq!(guard.cursor, 0);
        assert!(guard.span.as_str().is_empty());
    }

    #[test]
    fn keystroke_guard_overhead_is_under_2ms() {
        let mut guard = InputGuard::default();
        let excluded = config::default_excluded_apps();
        let focus = os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        };
        guard.update_focus(&focus, &excluded);

        let iterations = 1000;
        let t0 = Instant::now();
        for _ in 0..iterations {
            for c in "https://example.com namaste.".chars() {
                let (k, shift) = key_for_char(c);
                let _ = guard.update_focus(&focus, &excluded);
                let _ = guard.handle_key_press(k, shift, false, false, false);
            }
        }
        let per_keystroke = t0.elapsed() / (iterations * 28);
        assert!(
            per_keystroke < Duration::from_millis(2),
            "expected < 2ms per keystroke, got {per_keystroke:?}"
        );
    }

    #[test]
    fn atomic_warm_queue_deduplicates_until_cleared() {
        let loaded = AtomicBool::new(false);
        let pending = AtomicBool::new(false);

        assert!(should_queue_warm(&loaded, &pending));
        assert!(!should_queue_warm(&loaded, &pending));

        loaded.store(true, Ordering::Release);
        pending.store(false, Ordering::Release);
        assert!(!should_queue_warm(&loaded, &pending));

        // After idle reclaim resets loaded to false, warm-up queues again.
        loaded.store(false, Ordering::Release);
        assert!(should_queue_warm(&loaded, &pending));
    }

    #[test]
    fn worker_state_shares_lex_and_reclaims_on_idle() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let src_dir = data_dir();
        if !src_dir.join("s2s.tlmw").is_file() {
            return;
        }

        // Copy model files into a temp dir so we can remove lex_ne.tsv after first load
        // and prove the second initialization performs zero reads of lex_ne.tsv.
        let tmp = std::env::temp_dir().join(format!("tlm-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        for f in ["lex_ne.tsv", "direct_ne.tsv", "model.meta", "s2s.tlmw"] {
            std::fs::copy(src_dir.join(f), tmp.join(f)).unwrap();
        }

        // Order 1: engine() first, then remove lex_ne.tsv, then tools()
        let mut state = WorkerState::new(
            vec![("kam".into(), "कम".into())],
            Some(tmp.clone()),
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        );
        assert_eq!(state.engine().expect("engine loads").best("kam"), "कम");
        assert!(ENGINE_LOADED.load(Ordering::Acquire));

        let lex_arc = state.lex.as_ref().expect("lex cached").clone();
        let lex_weak = Arc::downgrade(&lex_arc);
        drop(lex_arc);

        std::fs::remove_file(tmp.join("lex_ne.tsv")).unwrap();
        let tools = state.tools().expect("tools reuses cached Arc<Lex> without reading lex_ne.tsv");
        assert_eq!(tools.fix("नेपाल को राजधानी काठमाडौं हो |"), "नेपालको राजधानी काठमाडौं हो।");
        assert_eq!(Arc::strong_count(state.lex.as_ref().unwrap()), 3); // state.lex + engine + tools

        // Idle timeout in recv_job_with_idle drops engine, tools, and lex, and resets ENGINE_LOADED
        let (tx, rx) = channel::<Job>();
        let idle = Duration::from_millis(20);
        drop(tx);
        // Wait for idle to elapse, then recv_job_with_idle should reclaim and see Disconnected -> None.
        std::thread::sleep(Duration::from_millis(25));
        assert!(recv_job_with_idle(&rx, &mut state, || idle).is_none());
        assert!(!state.is_loaded());
        assert!(!ENGINE_LOADED.load(Ordering::Acquire));
        assert!(lex_weak.upgrade().is_none(), "Arc<Lex> must be freed on idle reclaim");

        // Order 2: tools() first, then remove lex_ne.tsv, then engine()
        std::fs::copy(src_dir.join("lex_ne.tsv"), tmp.join("lex_ne.tsv")).unwrap();
        let mut state2 = WorkerState::new(
            Vec::new(),
            Some(tmp.clone()),
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        );
        assert!(state2.tools().is_some());
        std::fs::remove_file(tmp.join("lex_ne.tsv")).unwrap();
        assert_eq!(state2.engine().expect("engine reuses cached Arc<Lex>").best("nepal"), "नेपाल");
        state2.reclaim();
        assert!(!state2.is_loaded());
        assert!(!ENGINE_LOADED.load(Ordering::Acquire));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn format_committed_word_handles_unicode_preeti_and_revert() {
        assert_eq!(format_committed_word("राष्ट्रिय", Some(' '), true, false), "राष्ट्रिय ");
        assert_eq!(format_committed_word("राष्ट्रिय", Some(' '), true, true), "/fli^«o ");
        assert_eq!(format_committed_word("ट्रक", Some('.'), true, true), "^«s.");
        assert_eq!(format_committed_word("ट्रक", Some('.'), false, true), "^«s=");
        assert_eq!(format_committed_word("ट्रक", None, true, true), "^«s");
        // Revert to Roman keeps ASCII untouched (preeti=false for non-candidate)
        assert_eq!(format_committed_word("rastriya", Some('.'), true, false), "rastriya.");
    }

    #[test]
    fn preeti_clipboard_tools_never_load_engine_or_lex() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let mut state = WorkerState::new(
            Vec::new(),
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        );
        assert!(!state.is_loaded());

        assert_eq!(
            run_tool_transform(&mut state, "preeti2uni", "/fli^«o *«fOe/"),
            Some("राष्ट्रिय ड्राइभर".to_string())
        );
        assert_eq!(
            run_tool_transform(&mut state, "uni2preeti", "राष्ट्रिय ट्रक"),
            Some("/fli^«o ^«s".to_string())
        );
        assert!(!state.is_loaded(), "Preeti clipboard tools must not load engine, tools, or lex");
    }

    #[test]
    fn platform_shortcut_formatting_and_status_labels() {
        let classic = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        assert_eq!(format_shortcut_for(classic.toggle, true), "⌃⌥Space");
        assert_eq!(format_shortcut_for(classic.cycle, true), "⌃⌥J");
        assert_eq!(format_shortcut_for(classic.revert, true), "⌃⌥Z");
        assert_eq!(format_shortcut_for(classic.fix, true), "⌃⌥F");
        assert_eq!(format_shortcut_for(classic.preeti2uni, true), "⌃⌥U");
        assert_eq!(format_shortcut_for(classic.uni2preeti, true), "⌃⌥P");

        assert_eq!(format_shortcut_for(classic.toggle, false), "Ctrl+Alt+Space");
        assert_eq!(format_shortcut_for(classic.cycle, false), "Ctrl+Alt+J");
        assert_eq!(format_shortcut_for(classic.revert, false), "Ctrl+Alt+Z");
        assert_eq!(format_shortcut_for(classic.fix, false), "Ctrl+Alt+F");
        assert_eq!(format_shortcut_for(classic.preeti2uni, false), "Ctrl+Alt+U");
        assert_eq!(format_shortcut_for(classic.uni2preeti, false), "Ctrl+Alt+P");

        let mac_labels = shortcut_menu_labels(&classic, true);
        assert!(mac_labels[0].starts_with("⌃⌥Space"));
        assert!(mac_labels[1].starts_with("1-5 / Arrows"));
        assert!(mac_labels[2].starts_with("Enter / Space / Esc"));
        assert!(mac_labels[3].starts_with("⌃⌥J"));
        assert!(mac_labels[4].starts_with("⌃⌥Z"));
        assert!(mac_labels[5].starts_with("⌃⌥F"));
        assert!(mac_labels[6].starts_with("⌃⌥U"));
        assert!(mac_labels[7].starts_with("⌃⌥P"));

        let other_labels = shortcut_menu_labels(&classic, false);
        assert!(other_labels[0].starts_with("Ctrl+Alt+Space"));
        assert!(other_labels[5].starts_with("Ctrl+Alt+F"));
        assert!(other_labels[7].starts_with("Ctrl+Alt+P"));

        let (st_mac, tip_mac) = tray_state_and_tooltip_for(true, false, None, None, &classic, true);
        assert_eq!(st_mac, TrayState::On);
        assert!(tip_mac.contains("⌃⌥Space"));
        assert!(!tip_mac.contains("TransliterationLM"));

        let (st_mac_preeti, tip_mac_preeti) =
            tray_state_and_tooltip_for(true, true, None, None, &classic, true);
        assert_eq!(st_mac_preeti, TrayState::OnPreeti);
        assert!(tip_mac_preeti.contains("ON (Preeti)"));
        assert!(tip_mac_preeti.contains("⌃⌥Space"));

        let (st_lin, tip_lin) = tray_state_and_tooltip_for(false, false, None, None, &classic, false);
        assert_eq!(st_lin, TrayState::Off);
        assert!(tip_lin.contains("Ctrl+Alt+Space"));
        assert!(!tip_lin.contains("TransliterationLM"));

        // Dynamic updates with AltGr-safe Ctrl+Shift preset and custom Meta+Shift chord
        let mut altgr = Hotkeys::from_preset(HotkeyPreset::CtrlShift);
        let altgr_labels = shortcut_menu_labels(&altgr, false);
        assert!(altgr_labels[0].starts_with("Ctrl+Shift+Space"));
        assert!(altgr_labels[5].starts_with("Ctrl+Shift+F"));
        let (_, tip_altgr) = tray_state_and_tooltip_for(true, false, None, None, &altgr, false);
        assert!(tip_altgr.contains("Ctrl+Shift+Space"));
        assert_eq!(toggle_menu_label_for(&altgr, false), "Nepali Typing (Ctrl+Shift+Space)");

        altgr
            .set(HotkeyAction::Toggle, Some(HotkeyChord::parse("Super+Shift+K").unwrap()))
            .unwrap();
        let (_, tip_meta_mac) = tray_state_and_tooltip_for(true, false, None, None, &altgr, true);
        assert!(tip_meta_mac.contains("⇧⌘K"));
        assert_eq!(toggle_menu_label_for(&altgr, false), "Nepali Typing (Shift+Super+K)");

        assert_eq!(tray_status_label(true, false, None, None), "Status: Nepali typing is ON");
        assert_eq!(
            tray_status_label(true, true, None, None),
            "Status: Nepali typing is ON (Preeti)"
        );
        assert_eq!(tray_status_label(false, false, None, None), "Status: Nepali typing is OFF");
        assert_eq!(tray_status_label(false, true, None, None), "Status: Nepali typing is OFF");
        assert_eq!(
            tray_status_label(true, false, Some("Password field"), None),
            "Status: Password field"
        );
        assert_eq!(
            tray_status_label(true, true, Some("Paused in Cursor"), None),
            "Status: Paused in Cursor"
        );
        assert_eq!(
            tray_status_label(true, false, None, Some("Language data missing")),
            "Status: Language data missing"
        );
        assert!(ACCESSIBILITY_SETTINGS_URL.contains("Privacy_Accessibility"));
    }

    #[test]
    fn active_errors_tracks_independent_subsystems() {
        let mut errs = ActiveErrors::default();
        assert!(!errs.has_any());
        assert!(!errs.has_permission_error());
        assert_eq!(errs.summary_for(true), None);

        errs.set(ErrorKind::Injector);
        assert!(errs.has_any());
        assert!(errs.has_permission_error());
        assert_eq!(errs.summary_for(true), Some("Accessibility permission needed"));
        assert_eq!(errs.summary_for(false), Some("Cannot type Nepali text"));

        errs.set(ErrorKind::MissingData);
        assert_eq!(errs.summary_for(true), Some("Language data missing"));

        // Clearing data error must not clear the still-active injector error
        errs.clear_data();
        assert!(errs.has_any());
        assert!(errs.has_permission_error());
        assert_eq!(errs.summary_for(true), Some("Accessibility permission needed"));

        errs.clear(ErrorKind::Injector);
        assert!(!errs.has_any());
        assert_eq!(errs.summary_for(true), None);
    }

    struct MockInjector {
        replaced: Arc<Mutex<Vec<(usize, String)>>>,
    }

    impl TextInjector for MockInjector {
        fn replace(&mut self, erase: usize, _forward_erase: usize, text: &str) {
            self.replaced.lock().unwrap().push((erase, text.to_string()));
        }

        fn chord(&mut self, _c: char) {}
    }

    #[test]
    fn worker_stays_alive_when_injector_fails_and_recovers_on_retry() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        QUITTING.store(false, Ordering::SeqCst);

        let injector_ready = Arc::new(AtomicBool::new(false));
        let init_attempts = Arc::new(AtomicU64::new(0));
        let replaced = Arc::new(Mutex::new(Vec::new()));

        let data_ready = Arc::new(AtomicBool::new(false));
        let real_data = data_dir();
        let has_real_data = real_data.join("s2s.tlmw").is_file();

        let (tx, rx) = channel::<Job>();
        let errors = Arc::new(ErrorGate::new());
        let state = WorkerState::new(
            Vec::new(),
            None,
            errors.clone(),
            None,
            Arc::new(AtomicBool::new(true)),
        );
        let live = Arc::new(Mutex::new(LiveState::default()));
        let danda = Arc::new(AtomicBool::new(true));
        let preeti = Arc::new(AtomicBool::new(false));
        let idle_secs = Arc::new(AtomicU64::new(60));

        let inj_ready_w = injector_ready.clone();
        let attempts_w = init_attempts.clone();
        let replaced_w = replaced.clone();
        let data_ready_w = data_ready.clone();
        let real_data_w = real_data.clone();

        let handle = std::thread::spawn(move || {
            worker_with_deps(
                rx,
                state,
                live,
                danda,
                preeti,
                idle_secs,
                move || {
                    attempts_w.fetch_add(1, Ordering::SeqCst);
                    if inj_ready_w.load(Ordering::SeqCst) {
                        Ok(MockInjector { replaced: replaced_w.clone() })
                    } else {
                        Err("Accessibility permission denied".into())
                    }
                },
                move || {
                    if data_ready_w.load(Ordering::SeqCst) && real_data_w.join("s2s.tlmw").is_file() {
                        Some(real_data_w.clone())
                    } else {
                        None
                    }
                },
            );
        });

        // Wait briefly for initial startup attempt to fail without killing the worker thread
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(init_attempts.load(Ordering::SeqCst), 1);

        // Grant permission and restore data, then send RetrySetup
        injector_ready.store(true, Ordering::SeqCst);
        data_ready.store(true, Ordering::SeqCst);
        tx.send(Job::RetrySetup).expect("worker must still be alive after startup injector failure");

        if has_real_data {
            let typed = Arc::new(Mutex::new(Typed::default()));
            tx.send(Job::Convert { roman: "nepal".into(), delimiter: ' ', selected: 0, forward_erase: 0, typed })
                .expect("worker accepts conversion after recovery");
        }

        tx.send(Job::Quit).expect("worker accepts Quit");
        handle.join().expect("worker joins cleanly");

        // Startup attempt (failed) + RetrySetup attempt (succeeded) = 2
        assert_eq!(init_attempts.load(Ordering::SeqCst), 2);
        if has_real_data {
            let calls = replaced.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].1, "नेपाल ");
        }
    }

    #[test]
    fn deprecated_formal_and_summarize_shortcuts_are_removed() {
        let classic = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let help = help_text_for(&classic, false);
        assert!(help.contains("Enter / Space / Esc"));
        assert!(help.contains("Ctrl+Alt+F"));
        assert!(!help.contains("Ctrl+Alt+H"));
        assert!(!help.contains("Ctrl+Alt+S "));
        assert!(!help.to_lowercase().contains("summarize"));
        assert!(!help.to_lowercase().contains("formal"));

        let labels = shortcut_menu_labels(&classic, false).join("\n");
        assert!(labels.contains("Ctrl+Alt+F"));
        assert!(!labels.contains("Ctrl+Alt+H"));
        assert!(!labels.contains("Ctrl+Alt+S "));
        assert!(!labels.to_lowercase().contains("summarize"));
        assert!(!labels.to_lowercase().contains("formal"));

        // Help text reflects rebound shortcuts immediately
        let altgr = Hotkeys::from_preset(HotkeyPreset::CtrlShift);
        let altgr_help = help_text_for(&altgr, false);
        assert!(altgr_help.contains("Ctrl+Shift+Space"));
        assert!(altgr_help.contains("Ctrl+Shift+F"));
        assert!(!altgr_help.contains("Ctrl+Alt+F"));
    }

    #[test]
    fn listener_dispatch_matches_custom_shift_and_meta_bindings_and_ignores_old_chords() {
        let mut hk = Hotkeys::from_preset(HotkeyPreset::CtrlShift);
        hk.set(
            HotkeyAction::Fix,
            Some(HotkeyChord::parse("Super+Shift+F").unwrap()),
        )
        .unwrap();
        hk.set(HotkeyAction::Uni2Preeti, None).unwrap();

        // Old Ctrl+Alt chords no longer trigger anything
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_ALT, Key::Space, true, false, true),
            HotkeyDispatch::None
        );
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_ALT, Key::KeyF, true, false, true),
            HotkeyDispatch::None
        );

        // Ctrl+Shift preset triggers toggle, cycle, revert, preeti2uni
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::Space, true, false, false),
            HotkeyDispatch::Toggle
        );
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::KeyJ, true, false, true),
            HotkeyDispatch::Cycle
        );
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::KeyZ, true, false, true),
            HotkeyDispatch::Revert
        );
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::KeyU, true, false, false),
            HotkeyDispatch::Tool("preeti2uni")
        );

        // Custom Meta+Shift chord triggers fix
        let meta_shift = HotkeyModifiers { meta: true, shift: true, ctrl: false, alt: false };
        assert_eq!(
            dispatch_hotkey(&hk, meta_shift, Key::KeyF, true, false, false),
            HotkeyDispatch::Tool("fix")
        );

        // Disabled action does not trigger
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::KeyP, true, false, false),
            HotkeyDispatch::None
        );

        // Paused context blocks tools and cycle/revert, while toggle still works
        assert_eq!(
            dispatch_hotkey(&hk, meta_shift, Key::KeyF, true, true, true),
            HotkeyDispatch::None
        );
        assert_eq!(
            dispatch_hotkey(&hk, HotkeyModifiers::CTRL_SHIFT, Key::Space, true, true, false),
            HotkeyDispatch::Toggle
        );
    }

    #[test]
    fn live_state_navigation_and_digit_mapping() {
        let mut live = LiveState {
            roman: "kam".into(),
            candidates: vec!["काम".into(), "कम".into(), "कम्".into()],
            selected: 0,
            forward_erase: 0,
            seq: 1,
        };
        let m = live.move_selection(1, true).unwrap();
        assert_eq!(m.selected, 1);
        assert!(m.preeti);
        let m = live.move_selection(-2, false).unwrap();
        assert_eq!(m.selected, 2);
        assert!(!m.preeti);
        live.clear();
        assert!(live.candidates.is_empty());
        assert_eq!(live.selected, 0);

        assert_eq!(candidate_digit(Key::Num1, false), Some(0));
        assert_eq!(candidate_digit(Key::Num3, false), Some(2));
        assert_eq!(candidate_digit(Key::Num5, false), Some(4));
        assert_eq!(candidate_digit(Key::Num1, true), None);
    }

    #[test]
    fn linux_startup_directs_wayland_and_ibus_sessions_to_native_input_source() {
        assert_eq!(
            evaluate_linux_startup(Some("wayland-0"), Some("wayland"), None, false),
            LinuxStartupAction::NotifyAndExitWayland
        );
        assert_eq!(
            evaluate_linux_startup(None, Some("wayland"), Some(""), false),
            LinuxStartupAction::NotifyAndExitWayland
        );
        assert_eq!(
            evaluate_linux_startup(Some("wayland-0"), Some("wayland"), Some(":0"), false),
            LinuxStartupAction::NotifyAndDisableTyping { wayland: true }
        );
        assert_eq!(
            evaluate_linux_startup(None, Some("x11"), Some(":0"), true),
            LinuxStartupAction::NotifyAndDisableTyping { wayland: false }
        );
        assert_eq!(
            evaluate_linux_startup(None, Some("x11"), Some(":0"), false),
            LinuxStartupAction::Proceed
        );
    }

    #[test]
    fn pause_app_item_state_formats_dynamic_app_labels() {
        assert_eq!(
            pause_app_item_state(Some("com.todesktop.230313mzl4w4u92"), None, false),
            ("Pause in Cursor".into(), true, false)
        );
        assert_eq!(
            pause_app_item_state(Some("com.apple.terminal"), None, true),
            ("Resume in Terminal".into(), true, true)
        );
        assert_eq!(
            pause_app_item_state(Some("windowsterminal.exe"), None, true),
            ("Resume in Windows Terminal".into(), true, true)
        );
        assert_eq!(
            pause_app_item_state(Some("com.example.chat"), Some("My Chat"), false),
            ("Pause in My Chat".into(), true, false)
        );
        assert_eq!(
            pause_app_item_state(None, None, false),
            ("Pause in Current App (No App Detected)".into(), false, false)
        );
    }

    #[test]
    fn paused_submenu_entries_stays_concise_with_custom_and_recent_apps() {
        let mut cfg = config::Config::default();
        // Fresh default config with no recent or custom apps yields an empty list (never 90+ defaults).
        assert!(paused_submenu_entries(&cfg, &[], &[], MAX_PAUSED_SUBMENU_APPS).is_empty());

        // Adding a custom app and visiting a default excluded app surfaces only those concise items.
        cfg.set_app_excluded("com.example.my-editor", true);
        let mut recent = Vec::new();
        record_app_entry(&mut recent, "slack", Some("Slack"), MAX_RECENT_APPS);
        record_app_entry(&mut recent, "gnome-terminal-server", None, MAX_RECENT_APPS);
        record_app_entry(&mut recent, "tlm-desktop", None, MAX_RECENT_APPS); // self-app ignored

        let entries = paused_submenu_entries(&cfg, &recent, &[], MAX_PAUSED_SUBMENU_APPS);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].app_id, "com.example.my-editor");
        assert_eq!(entries[0].display_name, "My Editor");
        assert!(entries[0].paused);
        assert_eq!(entries[1].app_id, "gnome-terminal-server");
        assert_eq!(entries[1].display_name, "GNOME Terminal");
        assert!(entries[1].paused);

        // Unpausing a custom app that was toggled in this session keeps it visible with paused=false.
        cfg.set_app_excluded("com.example.my-editor", false);
        let toggled = vec![("com.example.my-editor".into(), "My Editor".into())];
        let entries = paused_submenu_entries(&cfg, &recent, &toggled, MAX_PAUSED_SUBMENU_APPS);
        assert_eq!(entries[0].app_id, "com.example.my-editor");
        assert!(!entries[0].paused);
    }

    #[test]
    fn idle_submenu_uses_plain_copy_and_text_tools_map_to_worker_jobs() {
        assert_eq!(IDLE_SUBMENU_TITLE, "Save Memory After");
        let classic = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let tools_lin = text_tool_menu_items(&classic, false);
        assert_eq!(tools_lin[0].0, "fix");
        assert!(tools_lin[0].1.contains("Ctrl+Alt+F"));
        assert_eq!(tools_lin[1].0, "preeti2uni");
        assert!(tools_lin[1].1.contains("Ctrl+Alt+U"));
        assert_eq!(tools_lin[2].0, "uni2preeti");
        assert!(tools_lin[2].1.contains("Ctrl+Alt+P"));

        let tools_mac = text_tool_menu_items(&classic, true);
        assert!(tools_mac[0].1.contains("⌃⌥F"));
        assert!(tools_mac[1].1.contains("⌃⌥U"));
        assert!(tools_mac[2].1.contains("⌃⌥P"));
    }

    #[test]
    fn active_key_grabber_suppresses_only_visible_popup_keys_and_uses_zero_extra_erase() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _focus_rx) = os_context::SharedFocusState::with_initial(
            os_context::FocusContext {
                app_id: Some("slack".into()),
                display_name: Some("Slack".into()),
                is_password_field: false,
            },
        );
        let mut listener = ListenerState::new(shared_focus.clone());

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // 1. Before any word is typed, arrows/Escape/Enter/digits pass through to the OS.
        for k in [Key::DownArrow, Key::UpArrow, Key::Escape, Key::Return, Key::KpReturn, Key::Num1] {
            let dec = feed!(InputEvent::KeyPress(k));
            assert_eq!(dec, KeyDecision::Pass, "expected Pass when buffer empty for {k:?}");
        }

        // 2. Type "kam" — letters always pass through.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            assert_eq!(feed!(InputEvent::KeyPress(k)), KeyDecision::Pass);
        }
        assert_eq!(listener.guard.buf, "kam");

        // 3. Before candidates are populated (popup not visible), DownArrow passes through.
        assert_eq!(feed!(InputEvent::KeyPress(Key::DownArrow)), KeyDecision::Pass);

        // Retype "kam" and populate 3 visible candidates in LiveState.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into(), "कम्".into()];
            st.selected = 0;
        }

        // 4. DownArrow and UpArrow are suppressed (both press and release) and move selection.
        assert_eq!(feed!(InputEvent::KeyPress(Key::DownArrow)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::DownArrow)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 1);

        // 4b. Enter commits the currently selected candidate (idx 1) with extra_erase == 0 and is suppressed.
        grab.set_verified_keys_for_test(&[Key::Return, Key::KpReturn, Key::Num1, Key::Num2, Key::Num3]);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Return)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::Return)), KeyDecision::Suppress);
        assert!(listener.guard.buf.is_empty());
        assert!(listener.guard.fresh);
        match rx.try_recv().expect("expected CommitPick from Return") {
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                assert_eq!(roman, "kam");
                assert_eq!(idx, 1);
                assert_eq!(extra_erase, 0);
                assert_eq!(forward_erase, 0);
            }
            _ => panic!("expected Job::CommitPick"),
        }

        // 4c. KpReturn also commits the selected candidate and is suppressed.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into(), "कम्".into()];
            st.selected = 2;
        }
        grab.set_verified_keys_for_test(&[Key::Return, Key::KpReturn, Key::Num1, Key::Num2, Key::Num3]);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::KpReturn)), KeyDecision::Suppress);
        match rx.try_recv().expect("expected CommitPick from KpReturn") {
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                assert_eq!(roman, "kam");
                assert_eq!(idx, 2);
                assert_eq!(extra_erase, 0);
                assert_eq!(forward_erase, 0);
            }
            _ => panic!("expected Job::CommitPick"),
        }

        // 5. Out-of-range digit '5' (only 3 candidates) is NOT suppressed.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into(), "कम्".into()];
            st.selected = 0;
        }
        assert_eq!(feed!(InputEvent::KeyPress(Key::UpArrow)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 2);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num5)), KeyDecision::Pass);

        // 6. Retype "kam", populate 3 candidates, and press '2' -> suppressed + CommitPick extra_erase == 0.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into(), "कम्".into()];
            st.selected = 0;
        }
        grab.set_verified_keys_for_test(&[Key::Return, Key::KpReturn, Key::Num1, Key::Num2, Key::Num3]);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num2)), KeyDecision::Suppress);
        match rx.try_recv().expect("expected CommitPick job") {
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                assert_eq!(roman, "kam");
                assert_eq!(idx, 1);
                assert_eq!(extra_erase, 0);
                assert_eq!(forward_erase, 0);
            }
            _ => panic!("expected Job::CommitPick"),
        }

        // 6b. ButtonPress inside popup bounds preserves buffer/live candidates; outside clears them.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into()];
            st.selected = 0;
        }
        *popup_bounds.lock().unwrap() = Some(popup::PopupBounds {
            x: 100,
            y: 200,
            width: 240,
            height: 94,
            candidate_count: 2,
        });
        assert_eq!(feed!(InputEvent::ButtonPress(Some((150.0, 240.0)))), KeyDecision::Pass);
        assert_eq!(listener.guard.buf, "kam", "click inside popup must not clear buffer");
        assert_eq!(live.lock().unwrap().candidates.len(), 2);

        // Simulating commit_picked set by AppEvent::PopupClicked clears buffer on next event.
        commit_picked.store(true, Ordering::SeqCst);
        assert_eq!(feed!(InputEvent::ButtonPress(Some((150.0, 240.0)))), KeyDecision::Pass);
        assert!(listener.guard.buf.is_empty());
        assert!(listener.guard.fresh);

        // Click outside popup bounds resets buffer and clears candidates.
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into()];
        }
        assert_eq!(feed!(InputEvent::ButtonPress(Some((10.0, 10.0)))), KeyDecision::Pass);
        assert!(listener.guard.buf.is_empty());
        assert!(live.lock().unwrap().candidates.is_empty());
        *popup_bounds.lock().unwrap() = None;

        // 7. Escape while popup is visible is suppressed and clears the buffer.
        for k in [Key::KeyN, Key::KeyE, Key::KeyP] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "nep".into();
            st.candidates = vec!["नेप".into()];
            st.selected = 0;
        }
        assert_eq!(feed!(InputEvent::KeyPress(Key::Escape)), KeyDecision::Suppress);
        assert!(listener.guard.buf.is_empty());
        assert!(live.lock().unwrap().candidates.is_empty());

        // 8. When disabled or in a password field, Escape and arrows pass through.
        for k in [Key::KeyN, Key::KeyE] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "ne".into();
            st.candidates = vec!["ने".into()];
        }
        enabled.store(false, Ordering::SeqCst);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Escape)), KeyDecision::Pass);
        enabled.store(true, Ordering::SeqCst);
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: true,
        });
        assert_eq!(feed!(InputEvent::KeyPress(Key::DownArrow)), KeyDecision::Pass);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn commit_pick_uses_extra_erase_one_on_passive_fallback() {
        let (tx, rx) = std::sync::mpsc::channel();
        let enabled = Arc::new(AtomicBool::new(true));
        let preeti = Arc::new(AtomicBool::new(false));
        let nepali_digits = Arc::new(AtomicBool::new(false));
        let reset_buf = Arc::new(AtomicBool::new(false));
        let commit_picked = Arc::new(AtomicBool::new(false));
        let excluded = Arc::new(RwLock::new(Vec::new()));
        let per_app = Arc::new(RwLock::new(PerAppInputState::new(true, true)));
        let hotkeys = Arc::new(RwLock::new(Hotkeys::default()));
        let recording = Arc::new(AtomicBool::new(false));
        let live = Arc::new(Mutex::new(LiveState::default()));
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        // Fresh GrabController has no verified X11 grabs (passive fallback).
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _refresh_rx) = os_context::SharedFocusState::new();
        shared_focus.update(os_context::FocusContext {
            app_id: Some("gedit".into()),
            display_name: Some("Text Editor".into()),
            is_password_field: false,
        });
        let mut listener = ListenerState::new(shared_focus);

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        for (commit_key, selected, expected_idx) in [
            (Key::Return, 1usize, 1usize),
            (Key::KpReturn, 2usize, 2usize),
            (Key::Num2, 0usize, 1usize),
        ] {
            for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
                let _ = feed!(InputEvent::KeyPress(k));
            }
            {
                let mut st = live.lock().unwrap();
                st.roman = "kam".into();
                st.candidates = vec!["काम".into(), "कम".into(), "कम्".into()];
                st.selected = selected;
            }
            while rx.try_recv().is_ok() {}
            assert_eq!(feed!(InputEvent::KeyPress(commit_key)), KeyDecision::Suppress);
            match rx.try_recv().expect("expected CommitPick job") {
                Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                    assert_eq!(roman, "kam");
                    assert_eq!(idx, expected_idx);
                    assert_eq!(
                        extra_erase, 1,
                        "expected extra_erase == 1 on passive fallback for {commit_key:?}"
                    );
                    assert_eq!(forward_erase, 0);
                }
                _ => panic!("expected Job::CommitPick"),
            }
        }
    }

    #[test]
    fn recording_hotkeys_suppresses_press_and_release_and_emits_capture_event() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, _rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(true);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _refresh_rx) = os_context::SharedFocusState::new();
        shared_focus.update(os_context::FocusContext {
            app_id: Some("firefox".into()),
            display_name: Some("Firefox".into()),
            is_password_field: false,
        });
        let mut listener = ListenerState::new(shared_focus);

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // Pressing Cmd+W while recording: Meta passes through to keep OS modifier state clean,
        // while W press + release are both suppressed and captured.
        assert_eq!(feed!(InputEvent::KeyPress(Key::MetaLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyW)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::KeyW)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::MetaLeft)), KeyDecision::Pass);

        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::RecorderKeyCaptured {
                mods,
                key: Key::KeyW
            } if mods.meta && !mods.ctrl && !mods.alt && !mods.shift
        )));

        // Pressing Ctrl+Shift+Q while recording: Q press + release are both suppressed.
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::ControlLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::ShiftLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyQ)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::KeyQ)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ShiftLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ControlLeft)), KeyDecision::Pass);

        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::RecorderKeyCaptured {
                mods,
                key: Key::KeyQ
            } if mods.ctrl && mods.shift && !mods.alt && !mods.meta
        )));

        // Once recording ends, keys pass through normally again.
        recording.store(false, Ordering::Release);
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyW)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::KeyW)), KeyDecision::Pass);
    }

    #[test]
    fn text_tool_menu_items_reflect_preset_switches_and_custom_edits() {
        let mut hk = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let initial = text_tool_menu_items(&hk, false);
        assert!(initial[0].1.contains("Ctrl+Alt+F"));
        assert!(initial[1].1.contains("Ctrl+Alt+U"));
        assert!(initial[2].1.contains("Ctrl+Alt+P"));

        // Switch preset to Ctrl+Shift
        hk = Hotkeys::from_preset(HotkeyPreset::CtrlShift);
        let switched = text_tool_menu_items(&hk, false);
        assert!(switched[0].1.contains("Ctrl+Shift+F"));
        assert!(switched[1].1.contains("Ctrl+Shift+U"));
        assert!(switched[2].1.contains("Ctrl+Shift+P"));

        // Edit one binding and clear another
        hk.set(
            HotkeyAction::Fix,
            Some(HotkeyChord::new(HotkeyModifiers::ALT_SHIFT, Key::KeyK)),
        )
        .unwrap();
        hk.set(HotkeyAction::Uni2Preeti, None).unwrap();

        let edited_lin = text_tool_menu_items(&hk, false);
        assert!(edited_lin[0].1.contains("Alt+Shift+K"));
        assert!(edited_lin[1].1.contains("Ctrl+Shift+U"));
        assert!(edited_lin[2].1.contains("Unassigned"));

        let edited_mac = text_tool_menu_items(&hk, true);
        assert!(edited_mac[0].1.contains("⌥⇧K"));
        assert!(edited_mac[1].1.contains("⌃⇧U"));
        assert!(edited_mac[2].1.contains("Unassigned"));
    }

    #[test]
    fn per_app_state_lookup_self_filtering_wayland_and_toggle_off() {
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let enabled = AtomicBool::new(true);

        // Unseen App A defaults to configured startup state (true).
        assert_eq!(sync_enabled_for_focus(&per_app, Some("Slack"), &enabled), Some(true));
        assert!(enabled.load(Ordering::SeqCst));

        // Same app (case/whitespace variant) is a fast no-op.
        assert_eq!(sync_enabled_for_focus(&per_app, Some("  slack "), &enabled), None);

        // Switch to unseen App B -> defaults to true, then toggle OFF in App B.
        assert_eq!(sync_enabled_for_focus(&per_app, Some("Firefox"), &enabled), Some(true));
        assert!(per_app.write().unwrap().record_toggle(Some("firefox"), false));
        enabled.store(false, Ordering::SeqCst);

        // Self-app focus is ignored and never overwrites active app or stores a self entry.
        assert_eq!(sync_enabled_for_focus(&per_app, Some("tlm-desktop"), &enabled), None);
        assert_eq!(sync_enabled_for_focus(&per_app, Some("TLM-Desktop.exe"), &enabled), None);
        assert_eq!(
            sync_enabled_for_focus(&per_app, Some("com.nikithamal.tlm-desktop"), &enabled),
            None
        );
        assert!(!per_app.write().unwrap().record_toggle(Some("tlm-desktop"), true));
        assert!(!enabled.load(Ordering::SeqCst));

        // Switching back to App A restores ON; switching back to App B restores OFF.
        assert_eq!(sync_enabled_for_focus(&per_app, Some("slack"), &enabled), Some(true));
        assert!(enabled.load(Ordering::SeqCst));
        assert_eq!(sync_enabled_for_focus(&per_app, Some("firefox"), &enabled), Some(false));
        assert!(!enabled.load(Ordering::SeqCst));

        // Unseen App C still defaults to configured startup state (true), not App B's OFF state.
        assert_eq!(sync_enabled_for_focus(&per_app, Some("notes"), &enabled), Some(true));
        assert!(enabled.load(Ordering::SeqCst));

        // Wayland (app_id: None) falls back cleanly to global enabled_flag.
        enabled.store(false, Ordering::SeqCst);
        assert_eq!(sync_enabled_for_focus(&per_app, None, &enabled), None);
        assert!(!enabled.load(Ordering::SeqCst));
        assert!(!per_app.write().unwrap().record_toggle(None, true));

        // Disabling remember_per_app reverts to global toggle behavior.
        per_app.write().unwrap().set_remember_per_app(false);
        enabled.store(true, Ordering::SeqCst);
        assert_eq!(sync_enabled_for_focus(&per_app, Some("firefox"), &enabled), None);
        assert!(enabled.load(Ordering::SeqCst));
        assert!(!per_app.write().unwrap().record_toggle(Some("firefox"), false));
    }

    #[test]
    fn listener_restores_per_app_state_on_first_keystroke_and_preserves_precedence() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, _rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _refresh_rx) = os_context::SharedFocusState::new();
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        });
        let mut listener = ListenerState::new(shared_focus.clone());

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // 1. App A (Slack): starts ON, typing buffers letters.
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyK)), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert_eq!(listener.guard.buf, "k");

        // 2. Switch to App B (Firefox) and toggle OFF via Ctrl+Alt+Space.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("firefox".into()),
            display_name: Some("Firefox".into()),
            is_password_field: false,
        });
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::ControlLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Alt)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Space)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::Space)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::Alt)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ControlLeft)), KeyDecision::Pass);

        assert!(!enabled.load(Ordering::SeqCst));
        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::ToggleChanged {
                enabled: false,
                per_app_recorded: true
            }
        )));

        // Typing in App B does not buffer because App B is OFF.
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyA)), KeyDecision::Pass);
        assert!(listener.guard.buf.is_empty());

        // 3. Switch back to App A (Slack): the VERY FIRST keystroke restores ON immediately.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        });
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyN)), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert_eq!(listener.guard.buf, "n");
        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::FocusChanged { app_id: Some(id), .. } if id == "slack"
        )));

        // 4. Self-app focus does not overwrite Slack's active state.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("tlm-desktop".into()),
            display_name: Some("TLM Desktop".into()),
            is_password_field: false,
        });
        ui_events.clear();
        assert_eq!(feed!(InputEvent::ButtonPress(Some((5.0, 5.0)))), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert!(!ui_events.iter().any(|ev| matches!(ev, AppEvent::FocusChanged { .. })));

        // 5. Switch back to App B (Firefox): the VERY FIRST keystroke restores OFF immediately.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("firefox".into()),
            display_name: Some("Firefox".into()),
            is_password_field: false,
        });
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyE)), KeyDecision::Pass);
        assert!(!enabled.load(Ordering::SeqCst));
        assert!(listener.guard.buf.is_empty());

        // 6. Excluded app precedence: Terminal is in excluded_apps, so typing stays paused even if enabled=true.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("com.apple.terminal".into()),
            display_name: Some("Terminal".into()),
            is_password_field: false,
        });
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyL)), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert!(listener.guard.buf.is_empty(), "excluded app must override per-app enabled state");

        // 7. Password-field precedence: even in App A (enabled=true), password field pauses conversion.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: true,
        });
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyP)), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert!(listener.guard.buf.is_empty(), "password field must override per-app enabled state");

        // 8. Focus-watcher desync recovery: if UI thread switched active_app to Firefox (OFF)
        // while listener still had last_app_id == Slack, first keystroke in Slack restores ON.
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        });
        assert_eq!(sync_enabled_for_focus(&per_app, Some("firefox"), &enabled), Some(false));
        assert!(!enabled.load(Ordering::SeqCst));
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyM)), KeyDecision::Pass);
        assert!(enabled.load(Ordering::SeqCst));
        assert_eq!(listener.guard.buf, "m");
        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::FocusChanged { app_id: Some(id), .. } if id == "slack"
        )));

        // 9. Wayland fallback (app_id: None) uses global enabled_flag and records global toggle.
        shared_focus.update(os_context::FocusContext::default());
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::ControlLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Alt)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Space)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::Space)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::Alt)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ControlLeft)), KeyDecision::Pass);
        assert!(!enabled.load(Ordering::SeqCst));
        assert!(ui_events.iter().any(|ev| matches!(
            ev,
            AppEvent::ToggleChanged {
                enabled: false,
                per_app_recorded: false
            }
        )));
    }

    #[test]
    fn nepali_digits_input_guard_listener_and_worker_behave_correctly() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        // 1. InputGuard: unshifted top-row & numpad digits emit KeyAction::Numeral when enabled,
        //    keep Nepali dates and decimals working, and skip guarded / alphanumeric spans.
        let mut guard = InputGuard::default();
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num2, false, false, false, false, true),
            KeyAction::Numeral('२')
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Kp0, false, false, false, false, true),
            KeyAction::Numeral('०')
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Slash, false, false, false, false, true),
            KeyAction::None
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num1, false, false, false, false, true),
            KeyAction::Numeral('१')
        ));
        // Decimal point after digits does not trigger Convert (no danda) and next digit converts.
        guard.handle_key_press_with_digits(Key::Space, false, false, false, false, true);
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num1, false, false, false, false, true),
            KeyAction::Numeral('१')
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Dot, false, false, false, false, true),
            KeyAction::None
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num5, false, false, false, false, true),
            KeyAction::Numeral('५')
        ));
        // Shifted digit ('@') never converts and guards following digits in an email/handle.
        guard.handle_key_press_with_digits(Key::Space, false, false, false, false, true);
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num2, true, false, false, false, true),
            KeyAction::None
        ));
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num9, false, false, false, false, true),
            KeyAction::None
        ));
        // Alphanumeric identifier `v2` and `abc123` keep ASCII digits.
        guard.handle_key_press_with_digits(Key::Space, false, false, false, false, true);
        guard.handle_key_press_with_digits(Key::KeyV, false, false, false, false, true);
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num2, false, false, false, false, true),
            KeyAction::None
        ));
        // Filesystem path `/2082` keeps ASCII digits.
        guard.handle_key_press_with_digits(Key::Space, false, false, false, false, true);
        guard.handle_key_press_with_digits(Key::Slash, false, false, false, false, true);
        assert!(matches!(
            guard.handle_key_press_with_digits(Key::Num2, false, false, false, false, true),
            KeyAction::None
        ));

        // 2. ListenerState: respects nepali_digits flag, Preeti mode, password/excluded apps,
        //    and candidate selection precedence.
        let (tx, rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(true);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _refresh_rx) = os_context::SharedFocusState::new();
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        });
        let mut listener = ListenerState::new(shared_focus.clone());

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // Unicode mode + nepali_digits enabled -> queues Job::Numeral('८')
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num8)), KeyDecision::Pass);
        assert!(matches!(rx.try_recv(), Ok(Job::Numeral('८'))));

        // Preeti mode -> stays ASCII (no Job::Numeral)
        preeti.store(true, Ordering::SeqCst);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num8)), KeyDecision::Pass);
        assert!(rx.try_recv().is_err());
        preeti.store(false, Ordering::SeqCst);

        // Password field -> stays ASCII
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: true,
        });
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num8)), KeyDecision::Pass);
        assert!(rx.try_recv().is_err());
        shared_focus.update(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        });

        // Visible candidate popup: pressing '2' selects candidate #2 instead of inserting '२'
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into(), "कम".into()];
            st.selected = 0;
        }
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num2)), KeyDecision::Suppress);
        assert!(matches!(rx.try_recv(), Ok(Job::CommitPick { idx: 1, .. })));

        // 3. Worker: Job::Numeral replaces 1 ASCII char with the Devanagari numeral in Unicode mode,
        //    skips in Preeti mode, and never loads the ML model.
        let (w_tx, w_rx) = channel::<Job>();
        let replaced = Arc::new(Mutex::new(Vec::new()));
        let replaced_w = replaced.clone();
        let w_preeti = Arc::new(AtomicBool::new(false));
        let w_preeti_thread = w_preeti.clone();
        let state = WorkerState::new(
            Vec::new(),
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        );
        let handle = std::thread::spawn(move || {
            worker_with_deps(
                w_rx,
                state,
                Arc::new(Mutex::new(LiveState::default())),
                Arc::new(AtomicBool::new(true)),
                w_preeti_thread,
                Arc::new(AtomicU64::new(60)),
                move || Ok(MockInjector { replaced: replaced_w.clone() }),
                || None,
            );
        });
        w_tx.send(Job::Numeral('२')).unwrap();
        w_tx.send(Job::Numeral('०')).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        w_preeti.store(true, Ordering::SeqCst);
        w_tx.send(Job::Numeral('८')).unwrap();
        w_tx.send(Job::Quit).unwrap();
        handle.join().unwrap();

        let calls = replaced.lock().unwrap();
        assert_eq!(*calls, vec![(1, "२".to_string()), (1, "०".to_string())]);
    }

    #[test]
    fn revert_unlearns_newly_learned_commit_and_cycle_but_preserves_prior_learned_mapping() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let dir = std::env::temp_dir().join(format!("tlm-desktop-revert-{}", std::process::id()));
        let lp = dir.join("learned.tsv");
        let _ = std::fs::remove_dir_all(&dir);

        let replaced = Arc::new(Mutex::new(Vec::new()));
        let mut inj = MockInjector { replaced: replaced.clone() };

        // 1. Reverting a newly learned CommitPick / non-default Convert forgets the word
        let mut state = WorkerState::new(
            Vec::new(),
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        )
        .with_learned_path(lp.clone());
        record_learned(&mut state, "kam", "कम");
        assert_eq!(tlm_common::config::load_user_from(&lp), vec![("kam".into(), "कम".into())]);

        let mut prev_word = Some("कम".to_string());
        let mut last = Last {
            roman: "kam".into(),
            cands: vec!["काम".into(), "कम".into(), "कम्".into()],
            idx: 1,
            delimiter: Some(' '),
            shown: "कम ".chars().count(),
            learned: true,
        };
        apply_cycle_or_revert(&mut inj, &mut state, &mut last, &mut prev_word, false, true, false);
        assert_eq!(replaced.lock().unwrap().last().unwrap().1, "kam ");
        assert!(prev_word.is_none());
        assert!(!last.learned);
        assert!(state.user.is_empty());
        assert!(tlm_common::config::load_user_from(&lp).is_empty());

        // 2. Reverting a default Convert (learned == false) must NOT erase an earlier learned mapping
        record_learned(&mut state, "kam", "कम");
        let mut prev_word = Some("कम".to_string());
        let mut last_unlearned = Last {
            roman: "kam".into(),
            cands: vec!["कम".into(), "काम".into()],
            idx: 0,
            delimiter: Some(' '),
            shown: "कम ".chars().count(),
            learned: false,
        };
        apply_cycle_or_revert(&mut inj, &mut state, &mut last_unlearned, &mut prev_word, false, true, false);
        assert_eq!(replaced.lock().unwrap().last().unwrap().1, "kam ");
        assert_eq!(state.user, vec![("kam".into(), "कम".into())]);
        assert_eq!(tlm_common::config::load_user_from(&lp), vec![("kam".into(), "कम".into())]);

        // 3. Cycling to a candidate learns it, and then reverting forgets it
        let mut last_cycle = Last {
            roman: "nepal".into(),
            cands: vec!["नेपाल".into(), "नेपाल्".into()],
            idx: 0,
            delimiter: Some(' '),
            shown: "नेपाल ".chars().count(),
            learned: false,
        };
        apply_cycle_or_revert(&mut inj, &mut state, &mut last_cycle, &mut prev_word, true, true, false);
        assert!(last_cycle.learned);
        assert_eq!(prev_word.as_deref(), Some("नेपाल्"));
        assert!(tlm_common::config::load_user_from(&lp)
            .iter()
            .any(|(r, w)| r == "nepal" && w == "नेपाल्"));

        apply_cycle_or_revert(&mut inj, &mut state, &mut last_cycle, &mut prev_word, false, true, false);
        assert!(!last_cycle.learned);
        assert_eq!(replaced.lock().unwrap().last().unwrap().1, "nepal ");
        assert_eq!(state.user, vec![("kam".into(), "कम".into())]);
        assert_eq!(tlm_common::config::load_user_from(&lp), vec![("kam".into(), "कम".into())]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_forget_and_clear_learned_preserve_lazy_model_loading() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        QUITTING.store(false, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tlm-desktop-lazy-forget-{}", std::process::id()));
        let lp = dir.join("learned.tsv");
        let _ = std::fs::remove_dir_all(&dir);

        let initial = vec![
            ("kam".to_string(), "कम".to_string()),
            ("nepal".to_string(), "नेपाल्".to_string()),
        ];
        tlm_common::config::save_user_to(&lp, &initial);

        let find_calls = Arc::new(AtomicU64::new(0));
        let find_calls_w = find_calls.clone();
        let replaced = Arc::new(Mutex::new(Vec::new()));
        let replaced_w = replaced.clone();

        let (tx, rx) = channel::<Job>();
        let state = WorkerState::new(
            initial,
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        )
        .with_learned_path(lp.clone());
        assert!(!state.is_loaded());

        let live = Arc::new(Mutex::new(LiveState::default()));
        let danda = Arc::new(AtomicBool::new(true));
        let preeti = Arc::new(AtomicBool::new(false));
        let idle_secs = Arc::new(AtomicU64::new(60));

        let handle = std::thread::spawn(move || {
            worker_with_deps(
                rx,
                state,
                live,
                danda,
                preeti,
                idle_secs,
                move || Ok(MockInjector { replaced: replaced_w.clone() }),
                move || {
                    find_calls_w.fetch_add(1, Ordering::SeqCst);
                    None
                },
            );
        });

        tx.send(Job::ForgetLearned("KAM".into())).unwrap();
        // Wait briefly for ForgetLearned to flush to disk
        for _ in 0..50 {
            if tlm_common::config::load_user_from(&lp).len() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            tlm_common::config::load_user_from(&lp),
            vec![("nepal".to_string(), "नेपाल्".to_string())]
        );

        tx.send(Job::ClearLearned).unwrap();
        tx.send(Job::Quit).unwrap();
        handle.join().expect("worker joins cleanly");

        assert!(tlm_common::config::load_user_from(&lp).is_empty());
        assert_eq!(find_calls.load(Ordering::SeqCst), 0, "must not load model data");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn learned_submenu_entries_orders_most_recent_first_deduplicates_and_caps_at_15() {
        assert!(learned_submenu_entries(&[], MAX_LEARNED_SUBMENU_WORDS).is_empty());

        let mut user = Vec::new();
        for i in 1..=20 {
            user.push((format!("word{i}"), format!("शब्द{i}")));
        }
        // Add a duplicate of an older word in mixed case as the most recent entry
        user.push(("Word2".to_string(), "नयाँ२".to_string()));

        let entries = learned_submenu_entries(&user, MAX_LEARNED_SUBMENU_WORDS);
        assert_eq!(entries.len(), 15);
        assert_eq!(entries[0].roman, "word2");
        assert_eq!(entries[0].word, "नयाँ२");
        assert_eq!(entries[0].label, "word2 → नयाँ२");
        assert_eq!(entries[1].roman, "word20");
        assert_eq!(entries[14].roman, "word7");
        // Ensure no duplicate "word2" appears later in the list
        assert_eq!(entries.iter().filter(|e| e.roman == "word2").count(), 1);
    }

    #[test]
    fn handle_event_is_nonblocking_with_slow_focus_watcher_and_coalesces_refreshes() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, _rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = Arc::new(RwLock::new(config::default_excluded_apps()));
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, refresh_rx) = os_context::SharedFocusState::new();
        let mut listener = ListenerState::new(shared_focus.clone());

        let query_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let next_focus = Arc::new(Mutex::new(os_context::FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: false,
        }));
        let watcher_quitting = Arc::new(AtomicBool::new(false));
        let watcher_events = Arc::new(Mutex::new(Vec::<AppEvent>::new()));

        let watcher_handle = {
            let shared_focus = shared_focus.clone();
            let excluded = excluded.clone();
            let query_calls = query_calls.clone();
            let next_focus = next_focus.clone();
            let watcher_quitting = watcher_quitting.clone();
            let watcher_events = watcher_events.clone();
            std::thread::spawn(move || {
                let focus_cache =
                    os_context::FocusCache::with_query(Duration::from_millis(200), move |_| {
                        query_calls.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(50));
                        next_focus.lock().unwrap().clone()
                    });
                run_focus_watcher_loop(
                    focus_cache,
                    shared_focus,
                    refresh_rx,
                    excluded,
                    Duration::from_secs(5),
                    &watcher_quitting,
                    |ev| watcher_events.lock().unwrap().push(ev),
                );
            })
        };

        // Wait for the initial seed query (50 ms) to complete.
        let seed_deadline = Instant::now() + Duration::from_secs(2);
        while shared_focus.snapshot().app_id.as_deref() != Some("slack") {
            assert!(
                Instant::now() < seed_deadline,
                "timed out waiting for initial focus seed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(query_calls.load(Ordering::SeqCst), 1);

        // Prepare a new focus target (excluded app) for the next refresh.
        *next_focus.lock().unwrap() = os_context::FocusContext {
            app_id: Some("code".into()),
            display_name: Some("VS Code".into()),
            is_password_field: false,
        };

        // Fire a burst of focus-refresh-triggering events through ListenerState::handle_event.
        // Every single callback must return well under 1 ms despite the 50 ms query delay.
        let burst_events = [
            InputEvent::ButtonPress(Some((10.0, 10.0))),
            InputEvent::KeyPress(Key::Tab),
            InputEvent::KeyPress(Key::Return),
            InputEvent::KeyPress(Key::KpReturn),
            InputEvent::KeyPress(Key::ControlLeft),
            InputEvent::KeyPress(Key::Tab),
            InputEvent::KeyRelease(Key::ControlLeft),
            InputEvent::ButtonPress(Some((20.0, 20.0))),
            InputEvent::KeyPress(Key::Tab),
            InputEvent::KeyPress(Key::Return),
        ];
        reset_buf.store(true, Ordering::SeqCst);
        let excluded_ref = excluded.as_ref();
        for ev in burst_events {
            let started = Instant::now();
            let _ = listener.handle_event(
                ev,
                &tx,
                &enabled,
                &preeti,
                &nepali_digits,
                &reset_buf,
                &commit_picked,
                excluded_ref,
                &per_app,
                &hotkeys,
                &recording,
                &live,
                &popup_bounds,
                &grab,
                &mut |ui_ev| ui_events.push(ui_ev),
            );
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_millis(1),
                "handle_event took {elapsed:?} for {ev:?}, expected < 1 ms"
            );
        }

        // Wait for the background watcher to finish refreshing and update SharedFocusState.
        let update_deadline = Instant::now() + Duration::from_secs(2);
        while shared_focus.snapshot().app_id.as_deref() != Some("code") {
            assert!(
                Instant::now() < update_deadline,
                "timed out waiting for async focus refresh"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Allow any single coalesced follow-up refresh to settle.
        std::thread::sleep(Duration::from_millis(75));

        // 10+ refresh triggers must coalesce into at most 2 background queries (+1 initial seed).
        let total_calls = query_calls.load(Ordering::SeqCst);
        assert!(
            total_calls <= 3,
            "expected refresh signals to coalesce (<= 3 queries including seed), got {total_calls}"
        );

        // Self-app focus must not overwrite SharedFocusState.
        *next_focus.lock().unwrap() = os_context::FocusContext {
            app_id: Some("tlm-desktop".into()),
            display_name: Some("tlm-desktop".into()),
            is_password_field: false,
        };
        shared_focus.request_refresh();
        let before_self_calls = query_calls.load(Ordering::SeqCst);
        let self_deadline = Instant::now() + Duration::from_secs(2);
        while query_calls.load(Ordering::SeqCst) == before_self_calls {
            assert!(
                Instant::now() < self_deadline,
                "timed out waiting for self-app refresh"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(
            shared_focus.snapshot().app_id.as_deref(),
            Some("code"),
            "is_self_app focus must not overwrite shared snapshot"
        );

        // Clean shutdown via quitting flag + refresh wake-up.
        watcher_quitting.store(true, Ordering::SeqCst);
        shared_focus.request_refresh();
        watcher_handle.join().expect("focus watcher exited cleanly");

        let events = watcher_events.lock().unwrap();
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                AppEvent::FocusChanged {
                    app_id: Some(id),
                    paused_reason: Some(_),
                    ..
                } if id == "code"
            )),
            "expected FocusChanged event for excluded app 'code'"
        );
    }

    #[test]
    fn multi_page_navigation_tab_page_keys_and_page_relative_digit_selection() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _focus_rx) = os_context::SharedFocusState::with_initial(
            os_context::FocusContext {
                app_id: Some("slack".into()),
                display_name: Some("Slack".into()),
                is_password_field: false,
            },
        );
        let mut listener = ListenerState::new(shared_focus);

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // Before typing, Tab/PageUp/PageDown pass through
        for k in [Key::Tab, Key::PageUp, Key::PageDown] {
            assert_eq!(feed!(InputEvent::KeyPress(k)), KeyDecision::Pass);
        }

        // Type "bahu" and populate 12 candidates (3 pages: 5, 5, 2)
        for k in [Key::KeyB, Key::KeyA, Key::KeyH, Key::KeyU] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "bahu".into();
            st.candidates = (1..=12).map(|i| format!("बहु{i}")).collect();
            st.selected = 0;
        }

        // PageDown jumps 0 -> 5 -> 10 -> 0 without clearing guard.buf
        assert_eq!(feed!(InputEvent::KeyPress(Key::PageDown)), KeyDecision::Suppress);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::PageDown)), KeyDecision::Suppress);
        assert_eq!(listener.guard.buf, "bahu");
        assert_eq!(live.lock().unwrap().selected, 5);
        assert!(matches!(
            ui_events.last(),
            Some(AppEvent::ShowPopup(m)) if m.page_badge().as_deref() == Some("2/3") && m.selected == 5
        ));

        assert_eq!(feed!(InputEvent::KeyPress(Key::PageDown)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 10);
        assert!(matches!(
            ui_events.last(),
            Some(AppEvent::ShowPopup(m)) if m.page_badge().as_deref() == Some("3/3") && m.visible_candidates().len() == 2
        ));

        // On page 3 (2 visible items), slot 1 maps to global index 11, slot 2 is out of range
        assert_eq!(live.lock().unwrap().global_index_for_slot(1), Some(11));
        assert_eq!(live.lock().unwrap().global_index_for_slot(2), None);

        // PageDown wraps back to page 1 (index 0)
        assert_eq!(feed!(InputEvent::KeyPress(Key::PageDown)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 0);

        // PageUp wraps backwards to page 3 (index 10), then page 2 (index 5)
        assert_eq!(feed!(InputEvent::KeyPress(Key::PageUp)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 10);
        assert_eq!(feed!(InputEvent::KeyPress(Key::PageUp)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 5);

        // Tab advances +1 (5 -> 6) and Shift+Tab steps back -1 (6 -> 5 -> 4)
        assert_eq!(feed!(InputEvent::KeyPress(Key::Tab)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 6);
        assert_eq!(feed!(InputEvent::KeyPress(Key::ShiftLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Tab)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 5);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Tab)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 4);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ShiftLeft)), KeyDecision::Pass);

        // Jump to page 2 (index 5) and press '2' -> commits global index 6
        assert_eq!(feed!(InputEvent::KeyPress(Key::PageDown)), KeyDecision::Suppress);
        assert_eq!(live.lock().unwrap().selected, 5);
        grab.set_verified_keys_for_test(&[Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Num2)), KeyDecision::Suppress);
        match rx.try_recv().expect("expected page-relative CommitPick") {
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                assert_eq!(roman, "bahu");
                assert_eq!(idx, 6);
                assert_eq!(extra_erase, 0);
                assert_eq!(forward_erase, 0);
            }
            _ => panic!("expected Job::CommitPick"),
        }

        // Ctrl+Tab must NOT be suppressed even when popup is active
        for k in [Key::KeyB, Key::KeyA, Key::KeyH, Key::KeyU] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "bahu".into();
            st.candidates = (1..=12).map(|i| format!("बहु{i}")).collect();
            st.selected = 0;
        }
        assert_eq!(feed!(InputEvent::KeyPress(Key::ControlLeft)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyPress(Key::Tab)), KeyDecision::Pass);
        assert_eq!(feed!(InputEvent::KeyRelease(Key::ControlLeft)), KeyDecision::Pass);
    }

    #[test]
    fn mid_word_cursor_editing_forward_erase_and_boundary_reset() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (tx, rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(config::default_excluded_apps());
        let per_app = RwLock::new(PerAppInputState::new(true, true));
        let hotkeys = RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt));
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        let (shared_focus, _focus_rx) = os_context::SharedFocusState::with_initial(
            os_context::FocusContext {
                app_id: Some("slack".into()),
                display_name: Some("Slack".into()),
                is_password_field: false,
            },
        );
        let mut listener = ListenerState::new(shared_focus);

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |ev| ui_events.push(ev),
                )
            };
        }

        // Type "(nmaste" (leading wrapper + typo missing 'a')
        let _ = feed!(InputEvent::KeyPress(Key::ShiftLeft));
        let _ = feed!(InputEvent::KeyPress(Key::Num9)); // '('
        let _ = feed!(InputEvent::KeyRelease(Key::ShiftLeft));
        for k in [Key::KeyN, Key::KeyM, Key::KeyA, Key::KeyS, Key::KeyT, Key::KeyE] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        assert_eq!(listener.guard.buf, "nmaste");
        assert_eq!(listener.guard.cursor, 6);
        assert_eq!(listener.guard.span.as_str(), "(nmaste");
        {
            let mut st = live.lock().unwrap();
            st.roman = "nmaste".into();
            st.candidates = vec!["नमस्ते".into()];
            st.selected = 0;
        }

        // Arrow left 5 times to index 1 (between 'n' and 'm'): popup stays alive
        ui_events.clear();
        for _ in 0..5 {
            assert_eq!(feed!(InputEvent::KeyPress(Key::LeftArrow)), KeyDecision::Pass);
        }
        assert_eq!(listener.guard.cursor, 1);
        assert_eq!(listener.guard.forward_erase(), 5);
        assert_eq!(live.lock().unwrap().forward_erase, 5);
        assert!(
            !ui_events.iter().any(|e| matches!(e, AppEvent::HidePopup)),
            "in-bounds LeftArrow must not hide popup"
        );

        // Insert 'a' at cursor=1 -> "namaste", cursor=2, span="(namaste", Preview refreshed
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyA)), KeyDecision::Pass);
        assert_eq!(listener.guard.buf, "namaste");
        assert_eq!(listener.guard.cursor, 2);
        assert_eq!(listener.guard.span.as_str(), "(namaste");
        assert!(matches!(
            rx.try_recv(),
            Ok(Job::Preview { roman, .. }) if roman == "namaste"
        ));

        // Delete removes 'm' at cursor=2 -> "naaste", re-insert 'm' -> "namaste" (cursor=3, forward_erase=4)
        assert_eq!(feed!(InputEvent::KeyPress(Key::Delete)), KeyDecision::Pass);
        assert_eq!(listener.guard.buf, "naaste");
        assert_eq!(listener.guard.cursor, 2);
        assert_eq!(listener.guard.span.as_str(), "(naaste");
        assert!(matches!(
            rx.try_recv(),
            Ok(Job::Preview { roman, .. }) if roman == "naaste"
        ));

        assert_eq!(feed!(InputEvent::KeyPress(Key::KeyM)), KeyDecision::Pass);
        assert_eq!(listener.guard.buf, "namaste");
        assert_eq!(listener.guard.cursor, 3);
        assert_eq!(listener.guard.span.as_str(), "(namaste");
        assert_eq!(listener.guard.forward_erase(), 4);

        // Committing mid-word with Return carries forward_erase = 4
        {
            let mut st = live.lock().unwrap();
            st.roman = "namaste".into();
            st.candidates = vec!["नमस्ते".into(), "नमस्तै".into()];
            st.selected = 0;
        }
        grab.set_verified_keys_for_test(&[Key::Return]);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Return)), KeyDecision::Suppress);
        match rx.try_recv().expect("expected mid-word CommitPick") {
            Job::CommitPick { roman, idx, extra_erase, forward_erase } => {
                assert_eq!(roman, "namaste");
                assert_eq!(idx, 0);
                assert_eq!(extra_erase, 0);
                assert_eq!(forward_erase, 4);
            }
            _ => panic!("expected Job::CommitPick"),
        }

        // Committing mid-word with Space carries forward_erase = 3
        for k in [Key::KeyN, Key::KeyE, Key::KeyP, Key::KeyA, Key::KeyL] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        for _ in 0..3 {
            let _ = feed!(InputEvent::KeyPress(Key::LeftArrow));
        }
        assert_eq!(listener.guard.cursor, 2);
        while rx.try_recv().is_ok() {}
        assert_eq!(feed!(InputEvent::KeyPress(Key::Space)), KeyDecision::Pass);
        match rx.try_recv().expect("expected mid-word Convert") {
            Job::Convert { roman, delimiter, forward_erase, .. } => {
                assert_eq!(roman, "nepal");
                assert_eq!(delimiter, ' ');
                assert_eq!(forward_erase, 3);
            }
            _ => panic!("expected Job::Convert"),
        }

        // Out-of-bounds RightArrow at end of word resets buffers and hides popup
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into()];
        }
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::RightArrow)), KeyDecision::Pass);
        assert!(listener.guard.buf.is_empty());
        assert_eq!(listener.guard.cursor, 0);
        assert!(ui_events.iter().any(|e| matches!(e, AppEvent::HidePopup)));

        // Out-of-bounds LeftArrow past index 0 resets buffers and hides popup
        for k in [Key::KeyK, Key::KeyA, Key::KeyM] {
            let _ = feed!(InputEvent::KeyPress(k));
        }
        {
            let mut st = live.lock().unwrap();
            st.roman = "kam".into();
            st.candidates = vec!["काम".into()];
        }
        for _ in 0..3 {
            let _ = feed!(InputEvent::KeyPress(Key::LeftArrow));
        }
        assert_eq!(listener.guard.cursor, 0);
        assert_eq!(listener.guard.buf, "kam");
        ui_events.clear();
        assert_eq!(feed!(InputEvent::KeyPress(Key::LeftArrow)), KeyDecision::Pass);
        assert!(listener.guard.buf.is_empty());
        assert_eq!(listener.guard.cursor, 0);
        assert!(ui_events.iter().any(|e| matches!(e, AppEvent::HidePopup)));
    }

    #[test]
    fn permission_poll_guards_single_runner_exits_on_quit_and_respects_retry_cap() {
        let controller = PermissionPollController::new();
        let quitting = AtomicBool::new(false);

        // 1. Only one recovery poll can run at a time.
        let lease = controller.try_begin_poll().expect("first poll should acquire lease");
        assert!(controller.is_active());
        assert_eq!(
            controller.try_begin_poll().err(),
            Some(PermissionPollOutcome::AlreadyRunning),
            "second concurrent poll must be rejected while first is active"
        );
        drop(lease);
        assert!(!controller.is_active(), "dropping lease must clear active flag");

        // 2. Exits cleanly when quitting is set before trust is granted.
        quitting.store(true, Ordering::SeqCst);
        let mut granted_calls = 0usize;
        let outcome = run_permission_poll_loop(
            &controller,
            &quitting,
            Duration::from_millis(1),
            || false,
            |_| {},
            || granted_calls += 1,
        );
        assert_eq!(outcome, PermissionPollOutcome::Quitting);
        assert_eq!(granted_calls, 0);
        assert!(!controller.is_active());

        // 3. Exits cleanly if manual Retry Setup cancels the active poll.
        quitting.store(false, Ordering::SeqCst);
        let cancel_ctrl = controller.clone();
        let outcome = run_permission_poll_loop(
            &controller,
            &quitting,
            Duration::from_millis(1),
            || false,
            move |_| cancel_ctrl.cancel_active_poll(),
            || granted_calls += 1,
        );
        assert_eq!(outcome, PermissionPollOutcome::Cancelled);
        assert_eq!(granted_calls, 0);
        assert!(!controller.is_active());

        // 4. Polls until trusted, emits granted, backs off, and caps consecutive auto-retries.
        let mut observed_intervals = Vec::new();
        for expected_attempt in 1..=MAX_AUTO_PERMISSION_RETRIES {
            let mut ticks = 0u32;
            let outcome = run_permission_poll_loop(
                &controller,
                &quitting,
                Duration::from_secs(1),
                || {
                    ticks += 1;
                    ticks >= 2
                },
                |d| observed_intervals.push(d),
                || granted_calls += 1,
            );
            assert_eq!(outcome, PermissionPollOutcome::Granted);
            assert_eq!(granted_calls, expected_attempt as usize);
        }
        assert_eq!(
            observed_intervals,
            vec![Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)]
        );
        // Once retry cap is reached (e.g. Input Monitoring still blocking), poll stops auto-retrying.
        let capped = run_permission_poll_loop(
            &controller,
            &quitting,
            Duration::from_secs(1),
            || true,
            |_| {},
            || granted_calls += 1,
        );
        assert_eq!(capped, PermissionPollOutcome::RetryLimitReached);
        assert_eq!(granted_calls, MAX_AUTO_PERMISSION_RETRIES as usize);

        // Manual retry resets the retry counter so automatic recovery can run again if needed.
        controller.reset_auto_retries();
        let after_reset = run_permission_poll_loop(
            &controller,
            &quitting,
            Duration::from_secs(1),
            || true,
            |_| {},
            || granted_calls += 1,
        );
        assert_eq!(after_reset, PermissionPollOutcome::Granted);
        assert_eq!(granted_calls, MAX_AUTO_PERMISSION_RETRIES as usize + 1);
    }

    #[test]
    fn welcome_focused_allows_live_transliteration_even_when_excluded_app_is_in_focus_cache() {
        let (shared_focus, _rx) = os_context::SharedFocusState::with_initial(os_context::FocusContext {
            app_id: Some("com.apple.terminal".into()),
            display_name: Some("Terminal".into()),
            is_password_field: false,
        });
        let welcome_focused = Arc::new(AtomicBool::new(true));
        let mut listener = ListenerState::new_with_welcome(shared_focus.clone(), welcome_focused.clone());
        let (tx, rx) = channel::<Job>();
        let enabled = Arc::new(AtomicBool::new(true));
        let preeti = Arc::new(AtomicBool::new(false));
        let nepali_digits = Arc::new(AtomicBool::new(false));
        let reset_buf = Arc::new(AtomicBool::new(false));
        let commit_picked = Arc::new(AtomicBool::new(false));
        let excluded_apps = Arc::new(RwLock::new(vec!["com.apple.terminal".into()]));
        let per_app = Arc::new(RwLock::new(PerAppInputState::new(true, true)));
        let hotkeys = Arc::new(RwLock::new(Hotkeys::from_preset(HotkeyPreset::CtrlAlt)));
        let recording = Arc::new(AtomicBool::new(false));
        let live = Arc::new(Mutex::new(LiveState::default()));
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(None));
        let grab = GrabController::new();

        for key in [Key::KeyN, Key::KeyA, Key::KeyM, Key::KeyA, Key::KeyS, Key::KeyT, Key::KeyE, Key::Space] {
            listener.handle_event(
                InputEvent::KeyPress(key),
                &tx,
                &enabled,
                &preeti,
                &nepali_digits,
                &reset_buf,
                &commit_picked,
                &excluded_apps,
                &per_app,
                &hotkeys,
                &recording,
                &live,
                &popup_bounds,
                &grab,
                &mut |_| {},
            );
        }

        let jobs: Vec<Job> = rx.try_iter().collect();
        assert!(
            jobs.iter().any(|j| matches!(j, Job::Convert { roman, .. } if roman == "namaste")),
            "expected live conversion job while welcome dialog is focused despite excluded background app (received {} jobs)",
            jobs.len()
        );
        assert_eq!(
            shared_focus.snapshot().app_id.as_deref(),
            Some("com.apple.terminal"),
            "welcome dialog focus must not overwrite shared external focus snapshot"
        );
    }

    #[test]
    fn worker_state_hot_reloads_external_edits_and_merges_on_save() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let dir = std::env::temp_dir().join(format!("tlm-desktop-hot-reload-{}", std::process::id()));
        let lp = dir.join("learned.tsv");
        let _ = std::fs::remove_dir_all(&dir);

        tlm_common::config::save_user_to(&lp, &[("nepal".to_string(), "नेपाल".to_string())]);
        let (initial, _) = tlm_common::config::load_user_normalized_from(&lp);
        let mut state = WorkerState::new(
            initial,
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        )
        .with_learned_path(lp.clone());

        assert!(!state.sync_learned_from_disk());

        // External edit adds a new mapping
        std::fs::write(&lp, "nepal\tनेपाल\nPOKHARA\tपोखरा\n").unwrap();
        assert!(state.sync_learned_from_disk());
        assert_eq!(
            state.user,
            vec![
                ("nepal".to_string(), "नेपाल".to_string()),
                ("pokhara".to_string(), "पोखरा".to_string()),
            ]
        );

        // External edit adds another mapping right before a candidate pick
        std::fs::write(&lp, "nepal\tनेपाल\npokhara\tपोखरा\nlalitpur\tललितपुर\n").unwrap();
        record_learned(&mut state, "Kathmandu", "काठमाडौँ");

        let on_disk = tlm_common::config::load_user_normalized_from(&lp).0;
        assert!(on_disk.iter().any(|(r, w)| r == "pokhara" && w == "पोखरा"));
        assert!(on_disk.iter().any(|(r, w)| r == "lalitpur" && w == "ललितपुर"));
        assert!(on_disk.iter().any(|(r, w)| r == "kathmandu" && w == "काठमाडौँ"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_handles_upsert_edit_import_and_reload_learned_jobs() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        QUITTING.store(false, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tlm-desktop-dict-jobs-{}", std::process::id()));
        let lp = dir.join("learned.tsv");
        let _ = std::fs::remove_dir_all(&dir);

        let replaced = Arc::new(Mutex::new(Vec::new()));
        let replaced_w = replaced.clone();
        let (tx, rx) = channel::<Job>();
        let state = WorkerState::new(
            Vec::new(),
            None,
            Arc::new(ErrorGate::new()),
            None,
            Arc::new(AtomicBool::new(true)),
        )
        .with_learned_path(lp.clone());

        let handle = std::thread::spawn(move || {
            worker_with_deps(
                rx,
                state,
                Arc::new(Mutex::new(LiveState::default())),
                Arc::new(AtomicBool::new(true)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(30)),
                move || Ok(MockInjector { replaced: replaced_w.clone() }),
                || None,
            );
        });

        tx.send(Job::UpsertLearned {
            roman: "Kathmandu".into(),
            word: "काठमाडौँ".into(),
        })
        .unwrap();
        tx.send(Job::EditLearned {
            old_roman: "kathmandu".into(),
            new_roman: "ktm".into(),
            word: "काठमाडौँ".into(),
        })
        .unwrap();
        tx.send(Job::ImportLearned(vec![
            ("pokhara".into(), "पोखरा".into()),
            ("biratnagar".into(), "विराटनगर".into()),
        ]))
        .unwrap();
        tx.send(Job::ReloadLearned).unwrap();
        tx.send(Job::Quit).unwrap();
        handle.join().unwrap();

        let on_disk = tlm_common::config::load_user_normalized_from(&lp).0;
        assert_eq!(
            on_disk,
            vec![
                ("ktm".to_string(), "काठमाडौँ".to_string()),
                ("pokhara".to_string(), "पोखरा".to_string()),
                ("biratnagar".to_string(), "विराटनगर".to_string()),
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn listener_caret_prefetch_and_invalidation_rules() {
        QUITTING.store(false, Ordering::SeqCst);
        INJECTING.store(false, Ordering::SeqCst);

        let (shared_focus, _focus_rx) = os_context::SharedFocusState::with_initial(
            os_context::FocusContext {
                app_id: Some("notes".into()),
                display_name: Some("Notes".into()),
                is_password_field: false,
            },
        );
        let (shared_caret, caret_rx) = caret::SharedCaretState::new();
        let mut listener = ListenerState::new_with_welcome_and_caret(
            shared_focus.clone(),
            shared_caret.clone(),
            Arc::new(AtomicBool::new(false)),
        );

        let (tx, _rx) = channel::<Job>();
        let enabled = AtomicBool::new(true);
        let preeti = AtomicBool::new(false);
        let nepali_digits = AtomicBool::new(false);
        let reset_buf = AtomicBool::new(false);
        let commit_picked = AtomicBool::new(false);
        let excluded = RwLock::new(Vec::<String>::new());
        let per_app = RwLock::new(PerAppInputState::new(true, false));
        let hotkeys = RwLock::new(Hotkeys::default());
        let recording = AtomicBool::new(false);
        let live = Mutex::new(LiveState::default());
        let popup_bounds: SharedPopupBounds = Arc::new(Mutex::new(Some(popup::PopupBounds {
            x: 100,
            y: 200,
            width: 240,
            height: 150,
            candidate_count: 3,
        })));
        let grab = GrabController::new();
        let mut ui_events = Vec::new();

        macro_rules! feed {
            ($ev:expr) => {
                listener.handle_event(
                    $ev,
                    &tx,
                    &enabled,
                    &preeti,
                    &nepali_digits,
                    &reset_buf,
                    &commit_picked,
                    &excluded,
                    &per_app,
                    &hotkeys,
                    &recording,
                    &live,
                    &popup_bounds,
                    &grab,
                    &mut |e| ui_events.push(e),
                )
            };
        }

        // First letter of word (KeyAction::Warm) triggers async caret refresh.
        let _ = feed!(InputEvent::KeyPress(Key::KeyN));
        assert_eq!(caret_rx.try_recv(), Ok(()));

        // Simulate watcher publishing anchor; subsequent letters & arrow keys must NOT re-trigger refresh.
        assert!(shared_caret.publish(
            2,
            1,
            Some(caret::RawCaretAnchor::Logical(caret::CaretAnchor {
                x: 320,
                y: 240,
                line_height: 22,
            })),
        ));
        {
            let mut st = live.lock().unwrap();
            st.roman = "n".into();
            st.candidates = vec!["न".into(), "ना".into(), "ने".into()];
        }
        let _ = feed!(InputEvent::KeyPress(Key::KeyA));
        let _ = feed!(InputEvent::KeyPress(Key::DownArrow));
        let _ = feed!(InputEvent::KeyPress(Key::UpArrow));
        assert!(caret_rx.try_recv().is_err());
        assert!(shared_caret.snapshot().raw.is_some());

        // Click INSIDE popup bounds must NOT invalidate cached caret anchor.
        let _ = feed!(InputEvent::ButtonPress(Some((150.0, 240.0))));
        assert!(shared_caret.snapshot().raw.is_some());

        // Click OUTSIDE popup bounds MUST hard-invalidate cached caret anchor.
        let _ = feed!(InputEvent::ButtonPress(Some((10.0, 10.0))));
        assert_eq!(shared_caret.snapshot().raw, None);

        // Seed anchor again, then switch focus to another app -> MUST hard-invalidate.
        let _ = feed!(InputEvent::KeyPress(Key::KeyK));
        let _ = caret_rx.try_recv();
        assert!(shared_caret.publish(
            4,
            2,
            Some(caret::RawCaretAnchor::Logical(caret::CaretAnchor {
                x: 400,
                y: 300,
                line_height: 22,
            })),
        ));
        assert!(shared_caret.snapshot().raw.is_some());

        shared_focus.update(os_context::FocusContext {
            app_id: Some("browser".into()),
            display_name: Some("Browser".into()),
            is_password_field: false,
        });
        let _ = feed!(InputEvent::KeyPress(Key::KeyA));
        assert_eq!(shared_caret.snapshot().raw, None);
    }
}
