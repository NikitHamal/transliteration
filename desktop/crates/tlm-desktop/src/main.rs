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
//!
//! Preeti <-> Unicode conversion on selected text (instant, no model load):
//! Ctrl+Alt+U      convert Preeti to Unicode
//! Ctrl+Alt+P      convert Unicode to Preeti

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod caret;
mod config;
mod data;
mod icons;
mod notify;
mod popup;

use enigo::{Direction, Enigo, Key as EKey, Keyboard, Settings};
use icons::TrayState;
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use notify::ErrorGate;
use popup::{CandidatePopup, PopupModel};
use rdev::{listen, EventType, Key};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tlm_core::{Engine, Lex, TextTools};
use tray_icon::{TrayIcon, TrayIconBuilder};

static INJECTING: AtomicBool = AtomicBool::new(false);
/// Ctrl or Alt still physically down (the tools wait for them so the synthetic copy is a plain Ctrl+C).
static MODS_DOWN: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
/// True while the worker has an active `Engine` loaded in memory.
static ENGINE_LOADED: AtomicBool = AtomicBool::new(false);
/// True while a `Job::Warm` request is queued or running on the worker.
static WARM_PENDING: AtomicBool = AtomicBool::new(false);

const IDLE_PRESETS: &[(&str, u64)] = &[
    ("15 seconds", 15),
    ("30 seconds", 30),
    ("1 minute", 60),
    ("5 minutes", 300),
    ("15 minutes", 900),
];

enum AppEvent {
    Menu(MenuEvent),
    ToggleChanged(bool),
    ErrorState(String),
    ClearError,
    ShowPopup(PopupModel),
    HidePopup,
}

/// Shared state for the active live candidate popup.
#[derive(Default)]
struct LiveState {
    roman: String,
    candidates: Vec<String>,
    selected: usize,
    seq: u64,
}

impl LiveState {
    fn clear(&mut self) {
        self.roman.clear();
        self.candidates.clear();
        self.selected = 0;
        self.seq = self.seq.wrapping_add(1);
    }

    fn move_selection(&mut self, delta: isize) -> Option<PopupModel> {
        if self.candidates.is_empty() {
            return None;
        }
        let len = self.candidates.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
        Some(PopupModel::new(
            self.roman.clone(),
            self.candidates.clone(),
            self.selected,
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
    dir: Option<PathBuf>,
    errors: Arc<ErrorGate>,
    proxy: Option<EventLoopProxy<AppEvent>>,
}

impl WorkerState {
    fn new(
        user: Vec<(String, String)>,
        dir: Option<PathBuf>,
        errors: Arc<ErrorGate>,
        proxy: Option<EventLoopProxy<AppEvent>>,
    ) -> Self {
        Self {
            engine: None,
            lex: None,
            tools: None,
            used: Instant::now(),
            user,
            dir,
            errors,
            proxy,
        }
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
                return None;
            };
            match std::fs::read_to_string(dir.join("lex_ne.tsv")) {
                Ok(raw) => self.lex = Some(Arc::new(Lex::parse(&raw))),
                Err(err) => {
                    self.errors.notify_model_load(&err.to_string());
                    self.send_event(AppEvent::ErrorState("Cannot load lexicon".into()));
                    return None;
                }
            }
        }
        self.lex.as_ref().map(Arc::clone)
    }

    fn engine(&mut self) -> Option<&Engine> {
        self.used = Instant::now();
        if self.engine.is_none() {
            let Some(dir) = self.dir.clone() else {
                self.errors.notify_missing_model();
                return None;
            };
            let loaded = match &self.lex {
                Some(lex) => Engine::load_dir_with_lex(&dir, Arc::clone(lex)),
                None => Engine::load_dir(&dir),
            };
            match loaded {
                Ok(mut e) => {
                    for (r, w) in &self.user {
                        e.learn(r, w);
                    }
                    if self.lex.is_none() {
                        self.lex = Some(e.lex());
                    }
                    self.engine = Some(e);
                    ENGINE_LOADED.store(true, Ordering::Release);
                    self.errors.clear_model_load();
                    self.send_event(AppEvent::ClearError);
                }
                Err(err) => {
                    self.errors.notify_model_load(&err.to_string());
                    self.send_event(AppEvent::ErrorState("Cannot load model".into()));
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
                    self.send_event(AppEvent::ErrorState("Cannot load lexicon".into()));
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
    Convert { roman: String, delimiter: char, selected: usize, typed: Arc<Mutex<Typed>> },
    CommitPick { roman: String, idx: usize, extra_erase: usize },
    Cycle,
    Revert,
    Warm,
    Tool(&'static str),
    IdleUpdated,
    Quit,
}

struct Last {
    roman: String,
    cands: Vec<String>,
    idx: usize,
    delimiter: Option<char>,
    shown: usize,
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

fn replace(enigo: &mut Enigo, erase: usize, text: &str) {
    let t0 = Instant::now();
    INJECTING.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(2));
    for _ in 0..erase {
        let _ = enigo.key(EKey::Backspace, Direction::Click);
    }
    // ASCII goes out as plain key presses (libxdo drops a trailing space), everything else as text
    let mut run = String::new();
    for c in text.chars() {
        if c.is_ascii() {
            if !run.is_empty() {
                let _ = enigo.text(&std::mem::take(&mut run));
                std::thread::sleep(Duration::from_millis(12));
            }
            let _ = enigo.key(if c == ' ' { EKey::Space } else { EKey::Unicode(c) }, Direction::Click);
        } else {
            run.push(c);
        }
    }
    if !run.is_empty() {
        let _ = enigo.text(&run);
    }
    std::thread::sleep(Duration::from_millis(15));
    INJECTING.store(false, Ordering::SeqCst);
    if std::env::var_os("TLM_DEBUG").is_some() {
        eprintln!("replace took {:?}", t0.elapsed());
    }
}

#[cfg(target_os = "macos")]
const COPY_MOD: EKey = EKey::Meta;
#[cfg(not(target_os = "macos"))]
const COPY_MOD: EKey = EKey::Control;

fn chord(enigo: &mut Enigo, c: char) {
    let _ = enigo.key(COPY_MOD, Direction::Press);
    let _ = enigo.key(EKey::Unicode(c), Direction::Click);
    let _ = enigo.key(COPY_MOD, Direction::Release);
}

fn run_tool_transform(state: &mut WorkerState, tool: &str, src: &str) -> Option<String> {
    match tool {
        "preeti2uni" => Some(tlm_core::preeti_to_unicode(src)),
        "uni2preeti" => Some(tlm_core::unicode_to_preeti(src)),
        _ => state.tools()?.run(tool, src),
    }
}

/// Copies the selection, runs a writing or Preeti tool on it and pastes the result over it. The clipboard is restored afterwards.
fn run_tool(enigo: &mut Enigo, state: &mut WorkerState, tool: &str) {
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
    chord(enigo, 'c');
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
                chord(enigo, 'v');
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

fn with_delim(word: &str, d: Option<char>, danda: bool) -> String {
    let mut s = word.to_string();
    if let Some(d) = d {
        s.push(if d == '.' && danda && word.chars().last().is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c)) { '।' } else { d });
    }
    s
}

fn record_learned(state: &mut WorkerState, roman: &str, word: &str) {
    let key = roman.to_ascii_lowercase();
    state.used = Instant::now();
    state.user.retain(|(r, _)| *r != key);
    state.user.push((key, word.to_string()));
    if let Some(e) = state.engine.as_mut() {
        e.learn(roman, word);
    }
    config::save_user(&state.user);
}

fn format_committed_word(word: &str, delimiter: Option<char>, danda: bool, preeti: bool) -> String {
    let text = with_delim(word, delimiter, danda);
    if preeti {
        tlm_core::unicode_to_preeti(&text)
    } else {
        text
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

fn worker(
    rx: Receiver<Job>,
    mut state: WorkerState,
    live: Arc<Mutex<LiveState>>,
    danda: Arc<AtomicBool>,
    preeti: Arc<AtomicBool>,
    idle_secs: Arc<AtomicU64>,
) {
    let Ok(mut enigo) = Enigo::new(&Settings { linux_delay: 1, ..Settings::default() }) else {
        state.errors.notify_injector();
        state.send_event(AppEvent::ErrorState("Input injector unavailable".into()));
        return;
    };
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
            Job::Quit => break,
            Job::Warm => {
                let _ = state.engine();
                WARM_PENDING.store(false, Ordering::Release);
            }
            Job::Tool(tool) => {
                last = None;
                prev_word = None;
                run_tool(&mut enigo, &mut state, tool);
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
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), 5);
                let model = {
                    let mut st = live.lock().unwrap();
                    if st.seq != seq {
                        continue;
                    }
                    st.roman = roman.clone();
                    st.candidates = cands.clone();
                    st.selected = 0;
                    PopupModel::new(roman, cands, 0)
                };
                state.send_event(AppEvent::ShowPopup(model));
            }
            Job::CommitPick { roman, idx, extra_erase } => {
                last = None;
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), 5);
                let picked_idx = idx.min(cands.len().saturating_sub(1));
                let Some(word) = cands.get(picked_idx).cloned() else { continue };
                let text = format_committed_word(&word, None, use_danda, use_preeti);
                let shown = text.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() {
                    eprintln!("pick {roman:?}[{picked_idx}] -> {text:?}");
                }
                replace(&mut enigo, roman.chars().count() + extra_erase, &text);
                record_learned(&mut state, &roman, &word);
                prev_word = Some(word);
                last = Some(Last { roman, cands, idx: picked_idx, delimiter: None, shown });
            }
            Job::Convert { roman, delimiter, selected, typed } => {
                last = None;
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    prev_word = None;
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, prev_word.as_deref(), 5);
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
                if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("convert {roman:?} -> {text:?} extra={extra:?}"); }
                replace(&mut enigo, roman.chars().count() + 1 + extra.chars().count(), &format!("{text}{extra}"));
                if picked_idx > 0 {
                    record_learned(&mut state, &roman, &word);
                }
                prev_word = if matches!(delimiter, '.' | '?' | '!' | ';' | ':') {
                    None
                } else {
                    Some(word)
                };
                last = Some(Last { roman, cands, idx: picked_idx, delimiter: Some(delimiter), shown });
            }
            Job::Cycle | Job::Revert => {
                let Some(l) = last.as_mut() else { continue };
                let cycle = matches!(job, Job::Cycle);
                l.idx = if cycle { (l.idx + 1) % (l.cands.len() + 1) } else { l.cands.len() };
                let is_cand = l.idx < l.cands.len();
                let word = l.cands.get(l.idx).cloned().unwrap_or_else(|| l.roman.clone());
                let text = format_committed_word(&word, l.delimiter, use_danda, use_preeti && is_cand);
                replace(&mut enigo, l.shown, &text);
                l.shown = text.chars().count();
                if cycle && is_cand {
                    record_learned(&mut state, &l.roman, &word);
                    prev_word = Some(word);
                } else {
                    prev_word = None;
                }
            }
        }
    }
}

fn shortcut_labels() -> &'static [&'static str] {
    &[
        "Ctrl+Alt+Space  —  Toggle Nepali typing",
        "1-5 / Arrows    —  Pick candidate from popup",
        "Space / Esc     —  Commit candidate / Keep Roman",
        "Ctrl+Alt+J      —  Next candidate",
        "Ctrl+Alt+Z      —  Undo last word",
        "Ctrl+Alt+F      —  Fix spelling & spacing",
        "Ctrl+Alt+U      —  Preeti → Unicode (selection)",
        "Ctrl+Alt+P      —  Unicode → Preeti (selection)",
    ]
}

fn help_text() -> String {
    format!(
        "tlm-desktop {}\nType roman Nepali anywhere with inline candidate suggestions.\n\n  1-5 / Arrows    pick a candidate from the popup\n  Space / Esc     commit selected candidate / keep raw Roman text\n  Ctrl+Alt+Space  turn on or off\n  Ctrl+Alt+J      next candidate for the last word\n  Ctrl+Alt+Z      undo the last conversion\n\n  On selected Nepali text:\n  Ctrl+Alt+F      fix spelling and spacing\n  Ctrl+Alt+U      convert Preeti to Unicode\n  Ctrl+Alt+P      convert Unicode to Preeti\n\n  --install       start at login\n  --uninstall     do not start at login\n\nConfig: {}",
        env!("CARGO_PKG_VERSION"),
        config::path().display()
    )
}

struct TrayMenuHandles {
    menu: Menu,
    toggle_item: CheckMenuItem,
    preeti_item: CheckMenuItem,
    danda_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    idle_items: Vec<(u64, CheckMenuItem)>,
    quit_id: MenuId,
}

fn build_tray_menu(cfg: &config::Config) -> TrayMenuHandles {
    let menu = Menu::new();

    let toggle_item = CheckMenuItem::new("Nepali Typing (Ctrl+Alt+Space)", true, cfg.enabled, None);
    let preeti_item = CheckMenuItem::new("Preeti Output", true, cfg.output_format.is_preeti(), None);
    let danda_item = CheckMenuItem::new("Convert '.' to Danda (।)", true, cfg.danda, None);
    let autostart_item = CheckMenuItem::new("Start at Login", true, autostart::is_installed(), None);

    let idle_submenu = Submenu::new("Unload Model After", true);
    let mut idle_items = Vec::with_capacity(IDLE_PRESETS.len());
    for &(label, secs) in IDLE_PRESETS {
        let item = CheckMenuItem::new(label, true, cfg.idle_secs == secs, None);
        let _ = idle_submenu.append(&item);
        idle_items.push((secs, item));
    }

    let shortcuts_submenu = Submenu::new("Shortcuts", true);
    let labels = shortcut_labels();
    let _ = shortcuts_submenu.append_items(&[
        &MenuItem::new(labels[0], false, None),
        &MenuItem::new(labels[1], false, None),
        &MenuItem::new(labels[2], false, None),
        &MenuItem::new(labels[3], false, None),
        &MenuItem::new(labels[4], false, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::new(labels[5], false, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::new(labels[6], false, None),
        &MenuItem::new(labels[7], false, None),
    ]);

    let quit_item = MenuItem::new("Quit", true, None);
    let quit_id = quit_item.id().clone();

    let _ = menu.append_items(&[
        &toggle_item,
        &PredefinedMenuItem::separator(),
        &preeti_item,
        &danda_item,
        &autostart_item,
        &idle_submenu,
        &PredefinedMenuItem::separator(),
        &shortcuts_submenu,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    TrayMenuHandles { menu, toggle_item, preeti_item, danda_item, autostart_item, idle_items, quit_id }
}

fn tray_state_and_tooltip(enabled: bool, error_reason: Option<&str>) -> (TrayState, String) {
    if let Some(reason) = error_reason {
        (TrayState::Error, format!("TransliterationLM — Error: {reason}"))
    } else if enabled {
        (TrayState::On, "TransliterationLM — Nepali ON (Ctrl+Alt+Space)".into())
    } else {
        (TrayState::Off, "TransliterationLM — Nepali OFF (Ctrl+Alt+Space)".into())
    }
}

fn update_tray(tray: Option<&TrayIcon>, enabled: bool, error_reason: Option<&str>) {
    let Some(tray) = tray else { return };
    let (state, tooltip) = tray_state_and_tooltip(enabled, error_reason);
    if let Ok(icon) = icons::build(state) {
        let _ = tray.set_icon(Some(icon));
    }
    let _ = tray.set_tooltip(Some(tooltip));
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

fn main() {
    #[cfg(target_os = "linux")]
    utf8_locale();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", help_text());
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

    let mut cfg = config::load();
    let dir = data::find();
    let errors = Arc::new(ErrorGate::new());
    let mut initial_error: Option<String> = None;
    if dir.is_none() {
        errors.notify_missing_model();
        initial_error = Some("Model files not found".into());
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
    let idle_secs_flag = Arc::new(AtomicU64::new(cfg.idle_secs));
    let reset_buf = Arc::new(AtomicBool::new(false));
    let live_state = Arc::new(Mutex::new(LiveState::default()));

    let state = WorkerState::new(config::load_user(), dir, errors.clone(), Some(proxy.clone()));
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

    // Move rdev::listen to a dedicated listener thread so the main thread runs the native UI event loop.
    let listener_tx = tx.clone();
    let listener_enabled = enabled_flag.clone();
    let listener_reset = reset_buf.clone();
    let listener_live = live_state.clone();
    let listener_errors = errors.clone();
    let listener_proxy = proxy.clone();
    let _ = std::thread::Builder::new().name("tlm-listener".into()).spawn(move || {
        let (mut shift, mut ctrl, mut alt, mut meta) = (false, false, false, false);
        let mut buf = String::new();
        let mut fresh = false;
        let mut pending: Option<Arc<Mutex<Typed>>> = None;

        let cb_proxy = listener_proxy.clone();
        let result = listen(move |event| {
            if QUITTING.load(Ordering::SeqCst) || INJECTING.load(Ordering::SeqCst) {
                return;
            }
            if listener_reset.swap(false, Ordering::SeqCst) {
                buf.clear();
                fresh = false;
                listener_live.lock().unwrap().clear();
                let _ = cb_proxy.send_event(AppEvent::HidePopup);
            }
            match event.event_type {
                EventType::KeyRelease(k) => match k {
                    Key::ShiftLeft | Key::ShiftRight => shift = false,
                    Key::ControlLeft | Key::ControlRight => { ctrl = false; MODS_DOWN.store(alt, Ordering::SeqCst); }
                    Key::Alt | Key::AltGr => { alt = false; MODS_DOWN.store(ctrl, Ordering::SeqCst); }
                    Key::MetaLeft | Key::MetaRight => meta = false,
                    _ => {}
                },
                EventType::KeyPress(k) => {
                    match k {
                        Key::ShiftLeft | Key::ShiftRight => return shift = true,
                        Key::ControlLeft | Key::ControlRight => { MODS_DOWN.store(true, Ordering::SeqCst); return ctrl = true; }
                        Key::Alt | Key::AltGr => { MODS_DOWN.store(true, Ordering::SeqCst); return alt = true; }
                        Key::MetaLeft | Key::MetaRight => return meta = true,
                        _ => {}
                    }
                    if let Some(t) = &pending {
                        let mut t = t.lock().unwrap();
                        if !t.started {
                            if ctrl || alt || meta {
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
                    if ctrl && alt {
                        match k {
                            Key::Space => {
                                let next = !listener_enabled.load(Ordering::SeqCst);
                                listener_enabled.store(next, Ordering::SeqCst);
                                buf.clear();
                                fresh = false;
                                listener_live.lock().unwrap().clear();
                                let _ = cb_proxy.send_event(AppEvent::HidePopup);
                                let _ = cb_proxy.send_event(AppEvent::ToggleChanged(next));
                            }
                            Key::KeyJ if listener_enabled.load(Ordering::SeqCst) && fresh => {
                                let _ = listener_tx.send(Job::Cycle);
                            }
                            Key::KeyZ if listener_enabled.load(Ordering::SeqCst) && fresh => {
                                let _ = listener_tx.send(Job::Revert);
                                fresh = false;
                            }
                            Key::KeyF | Key::KeyU | Key::KeyP => {
                                buf.clear();
                                fresh = false;
                                listener_live.lock().unwrap().clear();
                                let _ = cb_proxy.send_event(AppEvent::HidePopup);
                                let _ = listener_tx.send(Job::Tool(match k {
                                    Key::KeyF => "fix",
                                    Key::KeyU => "preeti2uni",
                                    _ => "uni2preeti",
                                }));
                            }
                            _ => {}
                        }
                        return;
                    }
                    if !listener_enabled.load(Ordering::SeqCst) {
                        return;
                    }
                    fresh = false;
                    if ctrl || alt || meta {
                        if !buf.is_empty() {
                            buf.clear();
                            listener_live.lock().unwrap().clear();
                            let _ = cb_proxy.send_event(AppEvent::HidePopup);
                        }
                        return;
                    }
                    if let Some(c) = letter(k, shift) {
                        if buf.is_empty() && should_queue_warm(&ENGINE_LOADED, &WARM_PENDING) {
                            let _ = listener_tx.send(Job::Warm);
                        }
                        if buf.len() < 40 {
                            buf.push(c);
                        }
                        let seq = {
                            let mut st = listener_live.lock().unwrap();
                            st.seq = st.seq.wrapping_add(1);
                            st.seq
                        };
                        let _ = listener_tx.send(Job::Preview { roman: buf.clone(), seq });
                    } else if k == Key::Backspace {
                        buf.pop();
                        if buf.is_empty() {
                            listener_live.lock().unwrap().clear();
                            let _ = cb_proxy.send_event(AppEvent::HidePopup);
                        } else {
                            let seq = {
                                let mut st = listener_live.lock().unwrap();
                                st.seq = st.seq.wrapping_add(1);
                                st.seq
                            };
                            let _ = listener_tx.send(Job::Preview { roman: buf.clone(), seq });
                        }
                    } else if k == Key::Escape && !buf.is_empty() {
                        buf.clear();
                        listener_live.lock().unwrap().clear();
                        let _ = cb_proxy.send_event(AppEvent::HidePopup);
                    } else if k == Key::DownArrow && !buf.is_empty() {
                        if let Some(model) = listener_live.lock().unwrap().move_selection(1) {
                            let _ = cb_proxy.send_event(AppEvent::ShowPopup(model));
                        }
                    } else if k == Key::UpArrow && !buf.is_empty() {
                        if let Some(model) = listener_live.lock().unwrap().move_selection(-1) {
                            let _ = cb_proxy.send_event(AppEvent::ShowPopup(model));
                        }
                    } else if let Some(idx) = candidate_digit(k, shift) {
                        if !buf.is_empty() {
                            let can_pick = {
                                let st = listener_live.lock().unwrap();
                                idx < st.candidates.len()
                            };
                            if can_pick {
                                let roman = std::mem::take(&mut buf);
                                listener_live.lock().unwrap().clear();
                                let _ = cb_proxy.send_event(AppEvent::HidePopup);
                                let _ = listener_tx.send(Job::CommitPick { roman, idx, extra_erase: 1 });
                                fresh = true;
                            } else {
                                buf.clear();
                                listener_live.lock().unwrap().clear();
                                let _ = cb_proxy.send_event(AppEvent::HidePopup);
                            }
                        }
                    } else if let Some(d) = delimiter(k, shift) {
                        if !buf.is_empty() {
                            let selected = {
                                let mut st = listener_live.lock().unwrap();
                                let s = st.selected;
                                st.clear();
                                s
                            };
                            let _ = cb_proxy.send_event(AppEvent::HidePopup);
                            let typed = Arc::new(Mutex::new(Typed::default()));
                            pending = Some(typed.clone());
                            let _ = listener_tx.send(Job::Convert {
                                roman: std::mem::take(&mut buf),
                                delimiter: d,
                                selected,
                                typed,
                            });
                            fresh = true;
                        }
                    } else if !buf.is_empty() {
                        buf.clear();
                        listener_live.lock().unwrap().clear();
                        let _ = cb_proxy.send_event(AppEvent::HidePopup);
                    }
                }
                _ => {}
            }
        });
        if let Err(e) = result {
            if !QUITTING.load(Ordering::SeqCst) {
                listener_errors.notify_listener(&format!("{e:?}"));
                let _ = listener_proxy.send_event(AppEvent::ErrorState("Keyboard listener unavailable".into()));
            }
        }
    });

    let mut tray_icon: Option<TrayIcon> = None;
    let mut handles: Option<TrayMenuHandles> = None;
    let mut candidate_popup: Option<CandidatePopup> = None;
    let mut error_reason = initial_error;
    let mut job_tx = Some(tx);
    let mut tcp_lock = Some(tcp_lock);

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                let built = build_tray_menu(&cfg);
                let (state, tooltip) = tray_state_and_tooltip(cfg.enabled, error_reason.as_deref());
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
                match CandidatePopup::new(target) {
                    Ok(p) => candidate_popup = Some(p),
                    Err(e) => eprintln!("tlm-desktop: cannot create candidate popup: {e}"),
                }
                handles = Some(built);
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::ShowPopup(model) => {
                    if let Some(ref mut p) = candidate_popup {
                        p.show(&model);
                    }
                }
                AppEvent::HidePopup => {
                    if let Some(ref mut p) = candidate_popup {
                        p.hide();
                    }
                }
                AppEvent::ToggleChanged(is_on) => {
                    cfg.enabled = is_on;
                    if !is_on {
                        if let Some(ref mut p) = candidate_popup {
                            p.hide();
                        }
                    }
                    if let Some(ref h) = handles {
                        h.toggle_item.set_checked(is_on);
                    }
                    update_tray(tray_icon.as_ref(), is_on, error_reason.as_deref());
                }
                AppEvent::ErrorState(reason) => {
                    error_reason = Some(reason);
                    update_tray(tray_icon.as_ref(), enabled_flag.load(Ordering::SeqCst), error_reason.as_deref());
                }
                AppEvent::ClearError => {
                    error_reason = None;
                    update_tray(tray_icon.as_ref(), enabled_flag.load(Ordering::SeqCst), None);
                }
                AppEvent::Menu(ev) => {
                    let Some(ref h) = handles else { return };
                    if ev.id == *h.toggle_item.id() {
                        let next = h.toggle_item.is_checked();
                        enabled_flag.store(next, Ordering::SeqCst);
                        reset_buf.store(true, Ordering::SeqCst);
                        cfg.enabled = next;
                        let _ = config::save(&cfg);
                        update_tray(tray_icon.as_ref(), next, error_reason.as_deref());
                    } else if ev.id == *h.preeti_item.id() {
                        let next = h.preeti_item.is_checked();
                        preeti_flag.store(next, Ordering::SeqCst);
                        cfg.output_format = if next { config::OutputFormat::Preeti } else { config::OutputFormat::Unicode };
                        let _ = config::save(&cfg);
                    } else if ev.id == *h.danda_item.id() {
                        let next = h.danda_item.is_checked();
                        danda_flag.store(next, Ordering::SeqCst);
                        cfg.danda = next;
                        let _ = config::save(&cfg);
                    } else if ev.id == *h.autostart_item.id() {
                        let want = h.autostart_item.is_checked();
                        let res = if want { autostart::install() } else { autostart::uninstall() };
                        if let Err(err) = res {
                            h.autostart_item.set_checked(!want);
                            notify::notify_error("TransliterationLM: Start at Login failed", &err);
                        }
                    } else if ev.id == h.quit_id {
                        QUITTING.store(true, Ordering::SeqCst);
                        if let Some(tx) = job_tx.take() {
                            let _ = tx.send(Job::Quit);
                        }
                        if let Some(wh) = worker_handle.take() {
                            let _ = wh.join();
                        }
                        tcp_lock.take();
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
        let (st, tip) = tray_state_and_tooltip(true, None);
        assert_eq!(st, TrayState::On);
        assert!(tip.contains("ON"));

        let (st, tip) = tray_state_and_tooltip(false, None);
        assert_eq!(st, TrayState::Off);
        assert!(tip.contains("OFF"));

        let (st, tip) = tray_state_and_tooltip(true, Some("Model files not found"));
        assert_eq!(st, TrayState::Error);
        assert!(tip.contains("Error"));
        assert!(tip.contains("Model files not found"));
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
    fn deprecated_formal_and_summarize_shortcuts_are_removed() {
        let help = help_text();
        assert!(help.contains("Ctrl+Alt+F"));
        assert!(help.contains("Ctrl+Alt+U"));
        assert!(help.contains("Ctrl+Alt+P"));
        assert!(!help.contains("Ctrl+Alt+H"));
        assert!(!help.contains("Ctrl+Alt+S "));
        assert!(!help.to_lowercase().contains("summarize"));
        assert!(!help.to_lowercase().contains("formal"));

        let labels = shortcut_labels().join("\n");
        assert!(labels.contains("Ctrl+Alt+F"));
        assert!(labels.contains("Ctrl+Alt+U"));
        assert!(labels.contains("Ctrl+Alt+P"));
        assert!(!labels.contains("Ctrl+Alt+H"));
        assert!(!labels.contains("Ctrl+Alt+S "));
        assert!(!labels.to_lowercase().contains("summarize"));
        assert!(!labels.to_lowercase().contains("formal"));
    }

    #[test]
    fn live_state_navigation_and_digit_mapping() {
        let mut live = LiveState {
            roman: "kam".into(),
            candidates: vec!["काम".into(), "कम".into(), "कम्".into()],
            selected: 0,
            seq: 1,
        };
        let m = live.move_selection(1).unwrap();
        assert_eq!(m.selected, 1);
        let m = live.move_selection(-2).unwrap();
        assert_eq!(m.selected, 2);
        live.clear();
        assert!(live.candidates.is_empty());
        assert_eq!(live.selected, 0);

        assert_eq!(candidate_digit(Key::Num1, false), Some(0));
        assert_eq!(candidate_digit(Key::Num3, false), Some(2));
        assert_eq!(candidate_digit(Key::Num5, false), Some(4));
        assert_eq!(candidate_digit(Key::Num1, true), None);
    }

    #[test]
    fn format_committed_word_handles_unicode_preeti_and_revert() {
        assert_eq!(format_committed_word("राष्ट्रिय", Some(' '), true, false), "राष्ट्रिय ");
        assert_eq!(format_committed_word("राष्ट्रिय", Some(' '), true, true), "/fli^«o ");
        assert_eq!(format_committed_word("राष्ट्रिय", None, true, true), "/fli^«o");
        assert_eq!(format_committed_word("ट्रक", Some('.'), true, true), "^«s.");
        assert_eq!(format_committed_word("ट्रक", Some('.'), false, true), "^«s=");
        // Revert to Roman keeps ASCII untouched (preeti=false for non-candidate)
        assert_eq!(format_committed_word("rastriya", Some('.'), true, false), "rastriya.");
    }

    #[test]
    fn preeti_clipboard_tools_never_load_engine_or_lex() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let mut state = WorkerState::new(Vec::new(), None, Arc::new(ErrorGate::new()), None);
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
}
