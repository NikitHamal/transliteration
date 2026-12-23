//! System-wide Nepali typing.
//!
//! Type a roman word in any app. When you press Space or punctuation the word is replaced by its Devanagari
//! spelling. The model is only in memory while you type and is released after a short idle period.
//!
//! Ctrl+Alt+Space  turn conversion on or off
//! Ctrl+Alt+J      swap the last word for the next candidate (and remember the choice)
//! Ctrl+Alt+Z      put the last word back as typed
//!
//! Writing tools on the selected Devanagari text (copied, rewritten on this machine, pasted back):
//! Ctrl+Alt+F      fix spelling and spacing
//! Ctrl+Alt+H      make it formal (तपाईं / उहाँ)
//! Ctrl+Alt+S      summarize
//!
//! Preeti <-> Unicode conversion on selected text (instant, no model load):
//! Ctrl+Alt+U      convert Preeti to Unicode
//! Ctrl+Alt+P      convert Unicode to Preeti

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod config;
mod context;
mod data;
mod guard;
mod icons;
mod notify;

use context::{can_inject, CachedContext, ContextProvider, SystemContextProvider};
use enigo::{Direction, Enigo, Key as EKey, Keyboard, Settings};
use guard::{is_guarded_span, should_skip_delimiter, span_char};
use icons::TrayState;
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use notify::ErrorGate;
use rdev::{listen, EventType, Key};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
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

const RETURN_COMMIT_TIMEOUT: Duration = Duration::from_millis(150);
const MAX_SPAN_LEN: usize = 128;

enum AppEvent {
    Menu(MenuEvent),
    ToggleChanged(bool),
    ActiveAppChanged(Option<String>),
    ErrorState(String),
    ClearError,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReturnOutcome {
    Swallowed,
    PassThrough,
}

enum Job {
    Convert {
        roman: String,
        delimiter: char,
        window_id: u64,
        typed: Arc<Mutex<Typed>>,
    },
    ConvertReturn {
        roman: String,
        window_id: u64,
        reply: Sender<ReturnOutcome>,
        claimed: Arc<AtomicBool>,
    },
    Reset,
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
    delimiter: char,
    shown: usize,
    window_id: u64,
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

fn replace_inner(enigo: &mut Enigo, erase: usize, text: &str, trailing_return: bool) {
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
    if trailing_return {
        std::thread::sleep(Duration::from_millis(12));
        let _ = enigo.key(EKey::Return, Direction::Click);
    }
    std::thread::sleep(Duration::from_millis(15));
    INJECTING.store(false, Ordering::SeqCst);
    if std::env::var_os("TLM_DEBUG").is_some() {
        eprintln!("replace took {:?}", t0.elapsed());
    }
}

fn replace(enigo: &mut Enigo, erase: usize, text: &str) {
    replace_inner(enigo, erase, text, false);
}

fn replace_and_return(enigo: &mut Enigo, erase: usize, text: &str) {
    replace_inner(enigo, erase, text, true);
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

fn with_delim(word: &str, d: char, danda: bool) -> String {
    let mut s = word.to_string();
    s.push(if d == '.' && danda && word.chars().last().is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c)) { '।' } else { d });
    s
}

fn format_committed_word(word: &str, delimiter: char, danda: bool, preeti: bool) -> String {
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

fn check_safe_to_inject(
    ctx_provider: &mut impl ContextProvider,
    expected_window_id: u64,
    excluded_apps: &RwLock<Vec<String>>,
) -> bool {
    let fresh = ctx_provider.query();
    let excluded = excluded_apps.read().unwrap();
    can_inject(&fresh, expected_window_id, &excluded)
}

fn worker(
    rx: Receiver<Job>,
    mut state: WorkerState,
    danda: Arc<AtomicBool>,
    preeti: Arc<AtomicBool>,
    idle_secs: Arc<AtomicU64>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
) {
    let Ok(mut enigo) = Enigo::new(&Settings { linux_delay: 1, ..Settings::default() }) else {
        state.errors.notify_injector();
        state.send_event(AppEvent::ErrorState("Input injector unavailable".into()));
        return;
    };
    let mut ctx_provider = SystemContextProvider::new();
    let mut last: Option<Last> = None;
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
            Job::Reset => {
                last = None;
            }
            Job::Warm => {
                let _ = state.engine();
                WARM_PENDING.store(false, Ordering::Release);
            }
            Job::Tool(tool) => {
                last = None;
                run_tool(&mut enigo, &mut state, tool);
            }
            Job::Convert { roman, delimiter, window_id, typed } => {
                last = None;
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    continue;
                }
                let cands = engine.suggest(&roman, 5);
                let Some(word) = cands.first().cloned() else { continue };
                // keys typed while the model was working are still on screen after the word: put them back
                let (extra, abort) = {
                    let mut t = typed.lock().unwrap();
                    t.started = true;
                    (std::mem::take(&mut t.extra), t.abort)
                };
                if abort {
                    continue;
                }
                if !check_safe_to_inject(&mut ctx_provider, window_id, &excluded_apps) {
                    continue;
                }
                let text = format_committed_word(&word, delimiter, use_danda, use_preeti);
                let shown = text.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("convert {roman:?} -> {text:?} extra={extra:?}"); }
                replace(&mut enigo, roman.chars().count() + 1 + extra.chars().count(), &format!("{text}{extra}"));
                last = Some(Last { roman, cands, idx: 0, delimiter, shown, window_id });
            }
            Job::ConvertReturn { roman, window_id, reply, claimed } => {
                last = None;
                if claimed.load(Ordering::Acquire) {
                    continue;
                }
                let Some(engine) = state.engine() else {
                    let _ = reply.send(ReturnOutcome::PassThrough);
                    continue;
                };
                if !engine.is_word(&roman) {
                    let _ = reply.send(ReturnOutcome::PassThrough);
                    continue;
                }
                let cands = engine.suggest(&roman, 5);
                let Some(word) = cands.first().cloned() else {
                    let _ = reply.send(ReturnOutcome::PassThrough);
                    continue;
                };
                if !check_safe_to_inject(&mut ctx_provider, window_id, &excluded_apps) {
                    let _ = reply.send(ReturnOutcome::PassThrough);
                    continue;
                }
                if claimed
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    // Hook already timed out and forwarded Key::Return untouched.
                    continue;
                }
                let _ = reply.send(ReturnOutcome::Swallowed);
                let output = if use_preeti { tlm_core::unicode_to_preeti(&word) } else { word };
                if std::env::var_os("TLM_DEBUG").is_some() {
                    eprintln!("convert-return {roman:?} -> {output:?}");
                }
                replace_and_return(&mut enigo, roman.chars().count(), &output);
            }
            Job::Cycle | Job::Revert => {
                let Some(l) = last.as_mut() else { continue };
                if !check_safe_to_inject(&mut ctx_provider, l.window_id, &excluded_apps) {
                    last = None;
                    continue;
                }
                let cycle = matches!(job, Job::Cycle);
                l.idx = if cycle { (l.idx + 1) % (l.cands.len() + 1) } else { l.cands.len() };
                let is_cand = l.idx < l.cands.len();
                let word = l.cands.get(l.idx).cloned().unwrap_or_else(|| l.roman.clone());
                let text = format_committed_word(&word, l.delimiter, use_danda, use_preeti && is_cand);
                replace(&mut enigo, l.shown, &text);
                l.shown = text.chars().count();
                if cycle && is_cand {
                    state.used = Instant::now();
                    state.user.retain(|(r, _)| *r != l.roman);
                    state.user.push((l.roman.to_ascii_lowercase(), word.clone()));
                    if let Some(e) = state.engine.as_mut() {
                        e.learn(&l.roman, &word);
                    }
                    config::save_user(&state.user);
                }
            }
        }
    }
}

struct TrayMenuHandles {
    menu: Menu,
    toggle_item: CheckMenuItem,
    pause_app_item: CheckMenuItem,
    preeti_item: CheckMenuItem,
    danda_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    idle_items: Vec<(u64, CheckMenuItem)>,
    quit_id: MenuId,
}

fn build_tray_menu(cfg: &config::Config) -> TrayMenuHandles {
    let menu = Menu::new();

    let toggle_item = CheckMenuItem::new("Nepali Typing (Ctrl+Alt+Space)", true, cfg.enabled, None);
    let pause_app_item = CheckMenuItem::new("Pause in Current App", false, false, None);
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
    let _ = shortcuts_submenu.append_items(&[
        &MenuItem::new("Ctrl+Alt+Space  —  Toggle Nepali typing", false, None),
        &MenuItem::new("Ctrl+Alt+J      —  Next candidate", false, None),
        &MenuItem::new("Ctrl+Alt+Z      —  Undo last word", false, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::new("Ctrl+Alt+F      —  Fix spelling & spacing", false, None),
        &MenuItem::new("Ctrl+Alt+H      —  Make formal (तपाईं / उहाँ)", false, None),
        &MenuItem::new("Ctrl+Alt+S      —  Summarize selection", false, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::new("Ctrl+Alt+U      —  Preeti → Unicode (selection)", false, None),
        &MenuItem::new("Ctrl+Alt+P      —  Unicode → Preeti (selection)", false, None),
    ]);

    let quit_item = MenuItem::new("Quit", true, None);
    let quit_id = quit_item.id().clone();

    let _ = menu.append_items(&[
        &toggle_item,
        &pause_app_item,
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

    TrayMenuHandles { menu, toggle_item, pause_app_item, preeti_item, danda_item, autostart_item, idle_items, quit_id }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookDecision {
    Forward,
    Swallow,
}

struct HookState<P: ContextProvider> {
    shift: bool,
    ctrl: bool,
    alt: bool,
    meta: bool,
    buf: String,
    span: String,
    fresh: bool,
    pending: Option<Arc<Mutex<Typed>>>,
    last_window_id: u64,
    last_app_name: Option<String>,
    grab_mode: bool,
    return_timeout: Duration,
    ctx: CachedContext<P>,
    tx: Sender<Job>,
    enabled: Arc<AtomicBool>,
    reset_buf: Arc<AtomicBool>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
    proxy: Option<EventLoopProxy<AppEvent>>,
}

impl<P: ContextProvider> HookState<P> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        provider: P,
        tx: Sender<Job>,
        enabled: Arc<AtomicBool>,
        reset_buf: Arc<AtomicBool>,
        excluded_apps: Arc<RwLock<Vec<String>>>,
        proxy: Option<EventLoopProxy<AppEvent>>,
        grab_mode: bool,
    ) -> Self {
        Self {
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
            buf: String::new(),
            span: String::new(),
            fresh: false,
            pending: None,
            last_window_id: 0,
            last_app_name: None,
            grab_mode,
            return_timeout: RETURN_COMMIT_TIMEOUT,
            ctx: CachedContext::new(provider),
            tx,
            enabled,
            reset_buf,
            excluded_apps,
            proxy,
        }
    }

    fn reset_session(&mut self) {
        self.buf.clear();
        self.span.clear();
        self.fresh = false;
        if let Some(t) = self.pending.take() {
            t.lock().unwrap().abort = true;
        }
        let _ = self.tx.send(Job::Reset);
    }

    fn handle_event(&mut self, event_type: EventType) -> HookDecision {
        if self.reset_buf.swap(false, Ordering::SeqCst) {
            self.reset_session();
        }
        match event_type {
            EventType::ButtonPress(_) => {
                self.ctx.invalidate();
                self.reset_session();
                HookDecision::Forward
            }
            EventType::KeyRelease(k) => {
                match k {
                    Key::ShiftLeft | Key::ShiftRight => self.shift = false,
                    Key::ControlLeft | Key::ControlRight => {
                        self.ctrl = false;
                        MODS_DOWN.store(self.alt, Ordering::SeqCst);
                    }
                    Key::Alt | Key::AltGr => {
                        self.alt = false;
                        MODS_DOWN.store(self.ctrl, Ordering::SeqCst);
                    }
                    Key::MetaLeft | Key::MetaRight => self.meta = false,
                    _ => {}
                }
                HookDecision::Forward
            }
            EventType::KeyPress(k) => {
                match k {
                    Key::ShiftLeft | Key::ShiftRight => {
                        self.shift = true;
                        return HookDecision::Forward;
                    }
                    Key::ControlLeft | Key::ControlRight => {
                        MODS_DOWN.store(true, Ordering::SeqCst);
                        self.ctrl = true;
                        return HookDecision::Forward;
                    }
                    Key::Alt | Key::AltGr => {
                        MODS_DOWN.store(true, Ordering::SeqCst);
                        self.alt = true;
                        self.ctx.invalidate();
                        return HookDecision::Forward;
                    }
                    Key::MetaLeft | Key::MetaRight => {
                        self.meta = true;
                        self.ctx.invalidate();
                        return HookDecision::Forward;
                    }
                    _ => {}
                }

                if matches!(k, Key::Tab | Key::Escape) || self.alt || self.meta {
                    self.ctx.invalidate();
                }

                let focus = self.ctx.get();
                if focus.window_id != 0 {
                    if self.last_window_id != 0 && focus.window_id != self.last_window_id {
                        self.reset_session();
                    }
                    self.last_window_id = focus.window_id;
                }
                if let Some(ref app) = focus.app_name {
                    if !app.eq_ignore_ascii_case("tlm-desktop")
                        && self.last_app_name.as_deref() != Some(app.as_str())
                    {
                        self.last_app_name = Some(app.clone());
                        if let Some(ref p) = self.proxy {
                            let _ = p.send_event(AppEvent::ActiveAppChanged(Some(app.clone())));
                        }
                    }
                }

                // Global toggle shortcut always works, even in excluded apps or secure fields.
                if self.ctrl && self.alt && k == Key::Space {
                    let next = !self.enabled.load(Ordering::SeqCst);
                    self.enabled.store(next, Ordering::SeqCst);
                    self.reset_session();
                    if let Some(ref p) = self.proxy {
                        let _ = p.send_event(AppEvent::ToggleChanged(next));
                    }
                    return HookDecision::Forward;
                }

                // Never accumulate, convert, or log keystrokes in secure fields or excluded apps.
                let is_excluded = {
                    let excluded = self.excluded_apps.read().unwrap();
                    focus.matches_excluded(&excluded)
                };
                if focus.is_secure || is_excluded {
                    if !self.buf.is_empty()
                        || !self.span.is_empty()
                        || self.fresh
                        || self.pending.is_some()
                    {
                        self.reset_session();
                    }
                    return HookDecision::Forward;
                }

                if let Some(t) = &self.pending {
                    let mut t = t.lock().unwrap();
                    if !t.started {
                        if self.ctrl || self.alt || self.meta || k == Key::Return {
                            t.abort = true;
                        } else if let Some(c) = letter(k, self.shift) {
                            t.extra.push(c);
                        } else if let Some(d) = delimiter(k, self.shift) {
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

                if self.ctrl && self.alt {
                    match k {
                        Key::KeyJ if self.enabled.load(Ordering::SeqCst) && self.fresh => {
                            let _ = self.tx.send(Job::Cycle);
                        }
                        Key::KeyZ if self.enabled.load(Ordering::SeqCst) && self.fresh => {
                            let _ = self.tx.send(Job::Revert);
                            self.fresh = false;
                        }
                        Key::KeyF | Key::KeyH | Key::KeyS | Key::KeyU | Key::KeyP => {
                            self.buf.clear();
                            self.span.clear();
                            self.fresh = false;
                            let _ = self.tx.send(Job::Tool(match k {
                                Key::KeyF => "fix",
                                Key::KeyH => "formal",
                                Key::KeyS => "summary",
                                Key::KeyU => "preeti2uni",
                                _ => "uni2preeti",
                            }));
                        }
                        _ => {}
                    }
                    return HookDecision::Forward;
                }

                if !self.enabled.load(Ordering::SeqCst) {
                    return HookDecision::Forward;
                }

                self.fresh = false;
                if self.ctrl || self.alt || self.meta {
                    self.buf.clear();
                    self.span.clear();
                    return HookDecision::Forward;
                }

                if k == Key::Return {
                    let roman = std::mem::take(&mut self.buf);
                    let guarded = is_guarded_span(&self.span);
                    self.span.clear();
                    if !self.grab_mode || roman.is_empty() || guarded {
                        return HookDecision::Forward;
                    }
                    let (reply_tx, reply_rx) = channel();
                    let claimed = Arc::new(AtomicBool::new(false));
                    if self
                        .tx
                        .send(Job::ConvertReturn {
                            roman,
                            window_id: focus.window_id,
                            reply: reply_tx,
                            claimed: claimed.clone(),
                        })
                        .is_err()
                    {
                        return HookDecision::Forward;
                    }
                    return match reply_rx.recv_timeout(self.return_timeout) {
                        Ok(ReturnOutcome::Swallowed) => HookDecision::Swallow,
                        Ok(ReturnOutcome::PassThrough) => HookDecision::Forward,
                        Err(_) => {
                            // Timeout exceeded: cancel if worker has not claimed injection yet.
                            if claimed
                                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                                .is_ok()
                            {
                                HookDecision::Forward
                            } else {
                                HookDecision::Swallow
                            }
                        }
                    };
                }

                if let Some(c) = letter(k, self.shift) {
                    if self.buf.is_empty() && should_queue_warm(&ENGINE_LOADED, &WARM_PENDING) {
                        let _ = self.tx.send(Job::Warm);
                    }
                    if self.buf.len() < 40 {
                        self.buf.push(c);
                    }
                    if self.span.len() < MAX_SPAN_LEN {
                        self.span.push(c);
                    }
                } else if k == Key::Backspace {
                    self.buf.pop();
                    self.span.pop();
                } else if let Some(d) = delimiter(k, self.shift) {
                    if should_skip_delimiter(&self.span, d) {
                        self.buf.clear();
                    } else if !self.buf.is_empty() {
                        let typed = Arc::new(Mutex::new(Typed::default()));
                        self.pending = Some(typed.clone());
                        let _ = self.tx.send(Job::Convert {
                            roman: std::mem::take(&mut self.buf),
                            delimiter: d,
                            window_id: focus.window_id,
                            typed,
                        });
                        self.fresh = true;
                    }
                    if d == ' ' {
                        self.span.clear();
                    } else if self.span.len() < MAX_SPAN_LEN {
                        self.span.push(d);
                    }
                } else if let Some(ch) = span_char(k, self.shift) {
                    self.buf.clear();
                    if self.span.len() < MAX_SPAN_LEN {
                        self.span.push(ch);
                    }
                } else {
                    self.buf.clear();
                    self.span.clear();
                }
                HookDecision::Forward
            }
            _ => HookDecision::Forward,
        }
    }
}

fn run_hook_loop(
    tx: Sender<Job>,
    enabled: Arc<AtomicBool>,
    reset_buf: Arc<AtomicBool>,
    excluded_apps: Arc<RwLock<Vec<String>>>,
    errors: Arc<ErrorGate>,
    proxy: EventLoopProxy<AppEvent>,
) {
    #[cfg(not(target_os = "linux"))]
    {
        let grab_state = Arc::new(Mutex::new(HookState::new(
            SystemContextProvider::new(),
            tx.clone(),
            enabled.clone(),
            reset_buf.clone(),
            excluded_apps.clone(),
            Some(proxy.clone()),
            true,
        )));
        let cb_state = grab_state.clone();
        match rdev::grab(move |event| {
            if QUITTING.load(Ordering::SeqCst) || INJECTING.load(Ordering::SeqCst) {
                return Some(event);
            }
            let decision = cb_state.lock().unwrap().handle_event(event.event_type);
            match decision {
                HookDecision::Forward => Some(event),
                HookDecision::Swallow => None,
            }
        }) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("tlm-desktop: rdev::grab unavailable ({e:?}), falling back to rdev::listen");
            }
        }
    }

    let listen_state = Arc::new(Mutex::new(HookState::new(
        SystemContextProvider::new(),
        tx,
        enabled,
        reset_buf,
        excluded_apps,
        Some(proxy.clone()),
        false,
    )));
    let cb_state = listen_state.clone();
    let result = listen(move |event| {
        if QUITTING.load(Ordering::SeqCst) || INJECTING.load(Ordering::SeqCst) {
            return;
        }
        let _ = cb_state.lock().unwrap().handle_event(event.event_type);
    });
    if let Err(e) = result {
        if !QUITTING.load(Ordering::SeqCst) {
            errors.notify_listener(&format!("{e:?}"));
            let _ = proxy.send_event(AppEvent::ErrorState("Keyboard listener unavailable".into()));
        }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    utf8_locale();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("tlm-desktop {}\nType roman Nepali anywhere.\n\n  Ctrl+Alt+Space  turn on or off\n  Ctrl+Alt+J      next candidate for the last word\n  Ctrl+Alt+Z      undo the last conversion\n\n  On selected Nepali text:\n  Ctrl+Alt+F      fix spelling and spacing\n  Ctrl+Alt+H      make formal (तपाईं)\n  Ctrl+Alt+S      summarize\n  Ctrl+Alt+U      convert Preeti to Unicode\n  Ctrl+Alt+P      convert Unicode to Preeti\n\n  --install       start at login\n  --uninstall     do not start at login\n\nConfig: {}", env!("CARGO_PKG_VERSION"), config::path().display());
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
    let excluded_apps_shared = Arc::new(RwLock::new(cfg.excluded_apps.clone()));

    let state = WorkerState::new(config::load_user(), dir, errors.clone(), Some(proxy.clone()));
    let (tx, rx) = channel::<Job>();

    let w_danda = danda_flag.clone();
    let w_preeti = preeti_flag.clone();
    let w_idle_secs = idle_secs_flag.clone();
    let w_excluded = excluded_apps_shared.clone();
    let mut worker_handle = Some(
        std::thread::Builder::new()
            .name("tlm-worker".into())
            .spawn(move || worker(rx, state, w_danda, w_preeti, w_idle_secs, w_excluded))
            .expect("spawn worker thread"),
    );

    // Move keyboard hook to a dedicated listener thread so the main thread runs the native UI event loop.
    let listener_tx = tx.clone();
    let listener_enabled = enabled_flag.clone();
    let listener_reset = reset_buf.clone();
    let listener_excluded = excluded_apps_shared.clone();
    let listener_errors = errors.clone();
    let listener_proxy = proxy.clone();
    let _ = std::thread::Builder::new().name("tlm-listener".into()).spawn(move || {
        run_hook_loop(
            listener_tx,
            listener_enabled,
            listener_reset,
            listener_excluded,
            listener_errors,
            listener_proxy,
        );
    });

    let mut tray_icon: Option<TrayIcon> = None;
    let mut handles: Option<TrayMenuHandles> = None;
    let mut active_app: Option<String> = None;
    let mut error_reason = initial_error;
    let mut job_tx = Some(tx);
    let mut tcp_lock = Some(tcp_lock);

    event_loop.run(move |event, _, control_flow| {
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
                handles = Some(built);
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::ToggleChanged(is_on) => {
                    cfg.enabled = is_on;
                    if let Some(ref h) = handles {
                        h.toggle_item.set_checked(is_on);
                    }
                    update_tray(tray_icon.as_ref(), is_on, error_reason.as_deref());
                }
                AppEvent::ActiveAppChanged(app) => {
                    active_app = app;
                    if let Some(ref h) = handles {
                        if let Some(ref name) = active_app {
                            h.pause_app_item.set_text(format!("Pause in {name}"));
                            h.pause_app_item.set_checked(cfg.is_app_excluded(name));
                            h.pause_app_item.set_enabled(true);
                        } else {
                            h.pause_app_item.set_text("Pause in Current App");
                            h.pause_app_item.set_checked(false);
                            h.pause_app_item.set_enabled(false);
                        }
                    }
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
                        if let Some(ref tx) = job_tx {
                            let _ = tx.send(Job::Reset);
                        }
                        cfg.enabled = next;
                        let _ = config::save(&cfg);
                        update_tray(tray_icon.as_ref(), next, error_reason.as_deref());
                    } else if ev.id == *h.pause_app_item.id() {
                        if let Some(ref name) = active_app {
                            let paused = cfg.toggle_excluded_app(name);
                            h.pause_app_item.set_checked(paused);
                            *excluded_apps_shared.write().unwrap() = cfg.excluded_apps.clone();
                            reset_buf.store(true, Ordering::SeqCst);
                            if let Some(ref tx) = job_tx {
                                let _ = tx.send(Job::Reset);
                            }
                            let _ = config::save(&cfg);
                        }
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

    #[derive(Clone)]
    struct MockContext(Arc<Mutex<context::FocusContext>>);

    impl MockContext {
        fn new(window_id: u64, app: &str, is_secure: bool) -> Self {
            Self(Arc::new(Mutex::new(context::FocusContext {
                window_id,
                app_name: Some(app.into()),
                app_ids: vec![context::normalize_app_name(app)],
                is_secure,
            })))
        }

        fn set(&self, window_id: u64, app: &str, is_secure: bool) {
            let mut g = self.0.lock().unwrap();
            g.window_id = window_id;
            g.app_name = Some(app.into());
            g.app_ids = vec![context::normalize_app_name(app)];
            g.is_secure = is_secure;
        }
    }

    impl ContextProvider for MockContext {
        fn query(&mut self) -> context::FocusContext {
            self.0.lock().unwrap().clone()
        }
    }

    fn key_for_char(c: char) -> (Key, bool) {
        match c {
            'a' => (Key::KeyA, false), 'b' => (Key::KeyB, false), 'c' => (Key::KeyC, false),
            'd' => (Key::KeyD, false), 'e' => (Key::KeyE, false), 'f' => (Key::KeyF, false),
            'g' => (Key::KeyG, false), 'h' => (Key::KeyH, false), 'i' => (Key::KeyI, false),
            'j' => (Key::KeyJ, false), 'k' => (Key::KeyK, false), 'l' => (Key::KeyL, false),
            'm' => (Key::KeyM, false), 'n' => (Key::KeyN, false), 'o' => (Key::KeyO, false),
            'p' => (Key::KeyP, false), 'q' => (Key::KeyQ, false), 'r' => (Key::KeyR, false),
            's' => (Key::KeyS, false), 't' => (Key::KeyT, false), 'u' => (Key::KeyU, false),
            'v' => (Key::KeyV, false), 'w' => (Key::KeyW, false), 'x' => (Key::KeyX, false),
            'y' => (Key::KeyY, false), 'z' => (Key::KeyZ, false),
            ' ' => (Key::Space, false),
            '.' => (Key::Dot, false),
            ':' => (Key::SemiColon, true),
            '/' => (Key::Slash, false),
            '@' => (Key::Num2, true),
            '#' => (Key::Num3, true),
            _ => panic!("unsupported test char: {c:?}"),
        }
    }

    fn type_str<P: ContextProvider>(hook: &mut HookState<P>, s: &str) {
        for c in s.chars() {
            let (k, shift) = key_for_char(c);
            if shift {
                hook.handle_event(EventType::KeyPress(Key::ShiftLeft));
            }
            hook.handle_event(EventType::KeyPress(k));
            hook.handle_event(EventType::KeyRelease(k));
            if shift {
                hook.handle_event(EventType::KeyRelease(Key::ShiftLeft));
            }
        }
    }

    fn drain_jobs(rx: &Receiver<Job>) -> Vec<Job> {
        let mut out = Vec::new();
        while let Ok(j) = rx.try_recv() {
            out.push(j);
        }
        out
    }

    #[test]
    fn hook_guards_urls_emails_and_handles() {
        let (tx, rx) = channel();
        let ctx = MockContext::new(10, "Firefox", false);
        let mut hook = HookState::new(
            ctx,
            tx,
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(config::Config::default().excluded_apps)),
            None,
            true,
        );

        for token in [
            "https://example.com ",
            "www.nepal.gov.np ",
            "user@example.com ",
            "@handle ",
            "https://example.com. ",
            "www.nepal.gov.np: ",
            "@handle. ",
            "user@example.com: ",
        ] {
            type_str(&mut hook, token);
        }

        let jobs = drain_jobs(&rx);
        let converts: Vec<_> = jobs
            .iter()
            .filter(|j| matches!(j, Job::Convert { .. } | Job::ConvertReturn { .. }))
            .collect();
        assert!(converts.is_empty(), "expected zero conversions for guarded tokens, got {}", converts.len());

        // Normal Nepali word followed by space still converts.
        type_str(&mut hook, "namaste ");
        let jobs = drain_jobs(&rx);
        assert!(
            jobs.iter().any(|j| matches!(j, Job::Convert { roman, delimiter: ' ', .. } if roman == "namaste")),
            "expected namaste to convert"
        );
    }

    #[test]
    fn hook_return_commits_before_forwarding_and_falls_back_on_timeout() {
        // Case 1: Worker responds within timeout -> Return is swallowed so worker replaces & injects Return.
        let (tx, rx) = channel();
        let ctx = MockContext::new(10, "Slack", false);
        let mut hook = HookState::new(
            ctx,
            tx,
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(Vec::new())),
            None,
            true,
        );
        hook.return_timeout = Duration::from_millis(150);

        type_str(&mut hook, "namaste");
        let responder = std::thread::spawn(move || {
            loop {
                match rx.recv().unwrap() {
                    Job::ConvertReturn { roman, reply, claimed, .. } => {
                        assert_eq!(roman, "namaste");
                        assert!(claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok());
                        let _ = reply.send(ReturnOutcome::Swallowed);
                        break;
                    }
                    Job::Warm => {}
                    _ => panic!("unexpected job"),
                }
            }
        });

        let decision = hook.handle_event(EventType::KeyPress(Key::Return));
        assert_eq!(decision, HookDecision::Swallow);
        assert!(hook.buf.is_empty());
        responder.join().unwrap();

        // Case 2: Worker exceeds timeout -> Return is forwarded untouched, buf cleared, claimed set.
        let (tx2, rx2) = channel();
        let ctx2 = MockContext::new(10, "Slack", false);
        let mut hook2 = HookState::new(
            ctx2,
            tx2,
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(Vec::new())),
            None,
            true,
        );
        hook2.return_timeout = Duration::from_millis(20);

        type_str(&mut hook2, "nepal");
        let decision2 = hook2.handle_event(EventType::KeyPress(Key::Return));
        assert_eq!(decision2, HookDecision::Forward);
        assert!(hook2.buf.is_empty());

        let jobs = drain_jobs(&rx2);
        let cr = jobs.into_iter().find_map(|j| match j {
            Job::ConvertReturn { roman, claimed, .. } => Some((roman, claimed)),
            _ => None,
        });
        let (roman, claimed) = cr.expect("expected ConvertReturn job");
        assert_eq!(roman, "nepal");
        assert!(claimed.load(Ordering::Acquire), "hook timeout must mark job claimed/canceled");
    }

    #[test]
    fn hook_button_press_and_window_change_reset_all_state() {
        let (tx, rx) = channel();
        let ctx = MockContext::new(100, "Firefox", false);
        let mut hook = HookState::new(
            ctx.clone(),
            tx,
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(Vec::new())),
            None,
            true,
        );

        // Type a word and commit with space -> creates pending + sets fresh = true
        type_str(&mut hook, "namaste ");
        let pending_arc = hook.pending.clone().expect("pending should be set");
        assert!(hook.fresh);
        // Start typing a second word mid-way
        type_str(&mut hook, "nep");
        assert_eq!(hook.buf, "nep");
        let _ = drain_jobs(&rx);

        // Mouse click anywhere must clear buf, span, fresh, abort pending, and send Job::Reset
        hook.handle_event(EventType::ButtonPress(rdev::Button::Left));
        assert!(hook.buf.is_empty());
        assert!(hook.span.is_empty());
        assert!(!hook.fresh);
        assert!(hook.pending.is_none());
        assert!(pending_arc.lock().unwrap().abort);
        let jobs = drain_jobs(&rx);
        assert!(jobs.iter().any(|j| matches!(j, Job::Reset)));

        // Subsequent Space or Ctrl+Alt+Z in the new target must emit no Convert or Revert
        type_str(&mut hook, " ");
        hook.handle_event(EventType::KeyPress(Key::ControlLeft));
        hook.handle_event(EventType::KeyPress(Key::Alt));
        hook.handle_event(EventType::KeyPress(Key::KeyZ));
        hook.handle_event(EventType::KeyRelease(Key::KeyZ));
        hook.handle_event(EventType::KeyRelease(Key::Alt));
        hook.handle_event(EventType::KeyRelease(Key::ControlLeft));
        let jobs = drain_jobs(&rx);
        assert!(!jobs.iter().any(|j| matches!(j, Job::Convert { .. } | Job::Revert)));

        // Now test active window ID change mid-word (e.g. Alt+Tab)
        type_str(&mut hook, "kasto");
        assert_eq!(hook.buf, "kasto");
        let _ = drain_jobs(&rx);

        // Simulate window switch to window 200
        ctx.set(200, "Slack", false);
        hook.ctx.invalidate();
        type_str(&mut hook, " ");
        let jobs = drain_jobs(&rx);
        assert!(jobs.iter().any(|j| matches!(j, Job::Reset)));
        assert!(!jobs.iter().any(|j| matches!(j, Job::Convert { .. })));
    }

    #[test]
    fn hook_bypasses_secure_fields_and_excluded_apps() {
        let (tx, rx) = channel();
        let ctx = MockContext::new(300, "Firefox", true); // password field
        let mut hook = HookState::new(
            ctx.clone(),
            tx,
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(config::Config::default().excluded_apps)),
            None,
            true,
        );

        type_str(&mut hook, "secretpass ");
        hook.handle_event(EventType::KeyPress(Key::Return));
        assert!(hook.buf.is_empty());
        assert!(hook.span.is_empty());
        let jobs = drain_jobs(&rx);
        assert!(!jobs.iter().any(|j| matches!(j, Job::Convert { .. } | Job::ConvertReturn { .. })));

        // Excluded terminal app
        ctx.set(301, "Alacritty", false);
        hook.ctx.invalidate();
        type_str(&mut hook, "ls ");
        type_str(&mut hook, "namaste ");
        hook.handle_event(EventType::KeyPress(Key::Return));
        assert!(hook.buf.is_empty());
        assert!(hook.span.is_empty());
        let jobs = drain_jobs(&rx);
        assert!(!jobs.iter().any(|j| matches!(j, Job::Convert { .. } | Job::ConvertReturn { .. })));
    }

    #[test]
    fn format_committed_word_handles_unicode_preeti_and_revert() {
        assert_eq!(format_committed_word("राष्ट्रिय", ' ', true, false), "राष्ट्रिय ");
        assert_eq!(format_committed_word("राष्ट्रिय", ' ', true, true), "/fli^«o ");
        assert_eq!(format_committed_word("ट्रक", '.', true, true), "^«s.");
        assert_eq!(format_committed_word("ट्रक", '.', false, true), "^«s=");
        // Revert to Roman keeps ASCII untouched (preeti=false for non-candidate)
        assert_eq!(format_committed_word("rastriya", '.', true, false), "rastriya.");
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
