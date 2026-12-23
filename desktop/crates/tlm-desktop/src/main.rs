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
mod candidate;
mod caret;
mod config;
mod data;
mod icons;
mod intercept;
mod notify;
mod overlay;

use candidate::{CandidateState, CommitOutcome, NavDir};
use enigo::{Direction, Enigo, Key as EKey, Keyboard, Settings};
use icons::TrayState;
use intercept::{InterceptKey, InterceptState, KeyInterceptor};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use notify::ErrorGate;
use overlay::{CandidateOverlay, SharedBounds};
use rdev::{EventType, Key};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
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
    SuggestionsReady { seq: u64, roman: String, cands: Vec<String> },
    SyncOverlay { reposition: bool },
    HideOverlay,
    ChipClicked(usize),
    OverlayDismissKeepRoman,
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
    Suggest { seq: u64, roman: String },
    Convert { roman: String, delimiter: char, typed: Arc<Mutex<Typed>> },
    Commit {
        roman: String,
        word: String,
        cands: Vec<String>,
        idx: usize,
        delimiter: Option<char>,
        delim_typed: bool,
        learn: bool,
        typed: Option<Arc<Mutex<Typed>>>,
    },
    InjectSpace,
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

fn with_delim(word: &str, d: char, danda: bool) -> String {
    let mut s = word.to_string();
    s.push(if d == '.' && danda && word.chars().last().is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c)) { '।' } else { d });
    s
}

fn with_opt_delim(word: &str, d: Option<char>, danda: bool) -> String {
    match d {
        Some(ch) => with_delim(word, ch, danda),
        None => word.to_string(),
    }
}

fn format_committed_opt(word: &str, delimiter: Option<char>, danda: bool, preeti: bool) -> String {
    let text = with_opt_delim(word, delimiter, danda);
    if preeti {
        tlm_core::unicode_to_preeti(&text)
    } else {
        text
    }
}

fn format_committed_word(word: &str, delimiter: char, danda: bool, preeti: bool) -> String {
    format_committed_opt(word, Some(delimiter), danda, preeti)
}

fn learn_choice(state: &mut WorkerState, roman: &str, word: &str) {
    state.used = Instant::now();
    let key = roman.to_ascii_lowercase();
    state.user.retain(|(r, _)| *r != key);
    state.user.push((key, word.to_string()));
    if let Some(e) = state.engine.as_mut() {
        e.learn(roman, word);
    }
    config::save_user(&state.user);
}

const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(12);
const SUGGEST_MAX_WAIT: Duration = Duration::from_millis(18);

fn handle_intercept_key(
    key: InterceptKey,
    cand_state: &Arc<Mutex<CandidateState>>,
    intercept_state: &Arc<InterceptState>,
    tx: &Sender<Job>,
    proxy: &EventLoopProxy<AppEvent>,
    fresh: &Arc<AtomicBool>,
) {
    match key {
        InterceptKey::Up | InterceptKey::Left => {
            if let Ok(mut st) = cand_state.lock() {
                if st.navigate(NavDir::Prev) {
                    let _ = proxy.send_event(AppEvent::SyncOverlay { reposition: false });
                }
            }
        }
        InterceptKey::Down | InterceptKey::Right => {
            if let Ok(mut st) = cand_state.lock() {
                if st.navigate(NavDir::Next) {
                    let _ = proxy.send_event(AppEvent::SyncOverlay { reposition: false });
                }
            }
        }
        InterceptKey::Escape => {
            if let Ok(mut st) = cand_state.lock() {
                st.dismiss_keep_roman();
            }
            intercept_state.clear();
            fresh.store(false, Ordering::SeqCst);
            let _ = proxy.send_event(AppEvent::HideOverlay);
        }
        InterceptKey::Digit(d) => {
            let outcome = cand_state.lock().ok().and_then(|mut st| st.pick_digit(d));
            if let Some(CommitOutcome::Replace { roman, word, cands, idx, delimiter, learn }) = outcome {
                intercept_state.clear();
                fresh.store(true, Ordering::SeqCst);
                let _ = tx.send(Job::Commit {
                    roman,
                    word,
                    cands,
                    idx,
                    delimiter,
                    delim_typed: false,
                    learn,
                    typed: None,
                });
                let _ = proxy.send_event(AppEvent::HideOverlay);
            }
        }
        InterceptKey::Enter => {
            let outcome = cand_state.lock().ok().and_then(|mut st| st.commit_selected(None));
            intercept_state.clear();
            match outcome {
                Some(CommitOutcome::Replace { roman, word, cands, idx, delimiter, learn }) => {
                    fresh.store(true, Ordering::SeqCst);
                    let _ = tx.send(Job::Commit {
                        roman,
                        word,
                        cands,
                        idx,
                        delimiter,
                        delim_typed: false,
                        learn,
                        typed: None,
                    });
                }
                Some(CommitOutcome::KeepRoman { .. }) | None => {
                    fresh.store(false, Ordering::SeqCst);
                }
            }
            let _ = proxy.send_event(AppEvent::HideOverlay);
        }
        InterceptKey::Space => {
            let outcome = cand_state.lock().ok().and_then(|mut st| st.commit_selected(Some(' ')));
            intercept_state.clear();
            match outcome {
                Some(CommitOutcome::Replace { roman, word, cands, idx, delimiter, learn }) => {
                    fresh.store(true, Ordering::SeqCst);
                    let _ = tx.send(Job::Commit {
                        roman,
                        word,
                        cands,
                        idx,
                        delimiter,
                        delim_typed: false,
                        learn,
                        typed: None,
                    });
                }
                Some(CommitOutcome::KeepRoman { .. }) => {
                    fresh.store(false, Ordering::SeqCst);
                    let _ = tx.send(Job::InjectSpace);
                }
                None => {}
            }
            let _ = proxy.send_event(AppEvent::HideOverlay);
        }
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
    let mut deferred: Option<Job> = None;
    loop {
        let job = match deferred.take() {
            Some(j) => j,
            None => match recv_job_with_idle(&rx, &mut state, || {
                Duration::from_secs(idle_secs.load(Ordering::SeqCst))
            }) {
                Some(j) => j,
                None => break,
            },
        };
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
            Job::Suggest { mut seq, mut roman } => {
                // Debounce rapid keystrokes and coalesce to the latest buffer.
                let start = Instant::now();
                let mut superseded = false;
                loop {
                    let left = SUGGEST_MAX_WAIT.saturating_sub(start.elapsed());
                    if left.is_zero() {
                        break;
                    }
                    match rx.recv_timeout(left.min(SUGGEST_DEBOUNCE)) {
                        Ok(Job::Suggest { seq: s2, roman: r2 }) => {
                            seq = s2;
                            roman = r2;
                        }
                        Ok(other) => {
                            deferred = Some(other);
                            superseded = true;
                            break;
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                if superseded || QUITTING.load(Ordering::SeqCst) {
                    continue;
                }
                let Some(engine) = state.engine() else { continue };
                if !engine.is_word(&roman) {
                    state.send_event(AppEvent::HideOverlay);
                    continue;
                }
                let cands = engine.suggest(&roman, 5);
                state.send_event(AppEvent::SuggestionsReady { seq, roman, cands });
            }
            Job::InjectSpace => {
                INJECTING.store(true, Ordering::SeqCst);
                let _ = enigo.key(EKey::Space, Direction::Click);
                std::thread::sleep(Duration::from_millis(8));
                INJECTING.store(false, Ordering::SeqCst);
            }
            Job::Tool(tool) => {
                last = None;
                run_tool(&mut enigo, &mut state, tool);
            }
            Job::Commit { roman, word, cands, idx, delimiter, delim_typed, learn, typed } => {
                last = None;
                let (extra, abort) = match typed {
                    Some(ref t_arc) => {
                        let mut t = t_arc.lock().unwrap();
                        t.started = true;
                        (std::mem::take(&mut t.extra), t.abort)
                    }
                    None => (String::new(), false),
                };
                if abort {
                    continue;
                }
                let text = format_committed_opt(&word, delimiter, use_danda, use_preeti && idx < cands.len());
                let shown = text.chars().count();
                let erase = roman.chars().count() + usize::from(delim_typed) + extra.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() {
                    eprintln!("commit {roman:?} -> {text:?} idx={idx} learn={learn} erase={erase}");
                }
                replace(&mut enigo, erase, &format!("{text}{extra}"));
                if learn && idx < cands.len() {
                    learn_choice(&mut state, &roman, &word);
                }
                last = Some(Last { roman, cands, idx, delimiter, shown });
            }
            Job::Convert { roman, delimiter, typed } => {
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
                let text = format_committed_word(&word, delimiter, use_danda, use_preeti);
                let shown = text.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("convert {roman:?} -> {text:?} extra={extra:?}"); }
                replace(&mut enigo, roman.chars().count() + 1 + extra.chars().count(), &format!("{text}{extra}"));
                last = Some(Last { roman, cands, idx: 0, delimiter: Some(delimiter), shown });
            }
            Job::Cycle | Job::Revert => {
                let Some(l) = last.as_mut() else { continue };
                let cycle = matches!(job, Job::Cycle);
                l.idx = if cycle { (l.idx + 1) % (l.cands.len() + 1) } else { l.cands.len() };
                let is_cand = l.idx < l.cands.len();
                let word = l.cands.get(l.idx).cloned().unwrap_or_else(|| l.roman.clone());
                let text = format_committed_opt(&word, l.delimiter, use_danda, use_preeti && is_cand);
                replace(&mut enigo, l.shown, &text);
                l.shown = text.chars().count();
                if cycle && is_cand {
                    learn_choice(&mut state, &l.roman, &word);
                }
            }
        }
    }
}

struct TrayMenuHandles {
    menu: Menu,
    toggle_item: CheckMenuItem,
    preeti_item: CheckMenuItem,
    danda_item: CheckMenuItem,
    candidate_bar_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    idle_items: Vec<(u64, CheckMenuItem)>,
    quit_id: MenuId,
}

fn build_tray_menu(cfg: &config::Config) -> TrayMenuHandles {
    let menu = Menu::new();

    let toggle_item = CheckMenuItem::new("Nepali Typing (Ctrl+Alt+Space)", true, cfg.enabled, None);
    let preeti_item = CheckMenuItem::new("Preeti Output", true, cfg.output_format.is_preeti(), None);
    let danda_item = CheckMenuItem::new("Convert '.' to Danda (।)", true, cfg.danda, None);
    let candidate_bar_item = CheckMenuItem::new("Show Candidate Bar", true, cfg.candidate_bar, None);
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
        &MenuItem::new("1–5 / Arrows    —  Pick candidate in bar", false, None),
        &MenuItem::new("Esc             —  Keep Roman word", false, None),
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
        &PredefinedMenuItem::separator(),
        &preeti_item,
        &danda_item,
        &candidate_bar_item,
        &autostart_item,
        &idle_submenu,
        &PredefinedMenuItem::separator(),
        &shortcuts_submenu,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    TrayMenuHandles { menu, toggle_item, preeti_item, danda_item, candidate_bar_item, autostart_item, idle_items, quit_id }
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
    let candidate_bar_flag = Arc::new(AtomicBool::new(cfg.candidate_bar));
    let idle_secs_flag = Arc::new(AtomicU64::new(cfg.idle_secs));
    let reset_buf = Arc::new(AtomicBool::new(false));
    let fresh_flag = Arc::new(AtomicBool::new(false));
    let cand_state = Arc::new(Mutex::new(CandidateState::new()));
    let intercept_state = Arc::new(InterceptState::new());
    intercept::install_panic_release(intercept_state.clone());
    let overlay_bounds: SharedBounds = Arc::new(Mutex::new(None));

    let state = WorkerState::new(config::load_user(), dir, errors.clone(), Some(proxy.clone()));
    let (tx, rx) = channel::<Job>();

    let w_danda = danda_flag.clone();
    let w_preeti = preeti_flag.clone();
    let w_idle_secs = idle_secs_flag.clone();
    let mut worker_handle = Some(
        std::thread::Builder::new()
            .name("tlm-worker".into())
            .spawn(move || worker(rx, state, w_danda, w_preeti, w_idle_secs))
            .expect("spawn worker thread"),
    );

    let grab_cand = cand_state.clone();
    let grab_intercept = intercept_state.clone();
    let grab_tx = tx.clone();
    let grab_proxy = proxy.clone();
    let grab_fresh = fresh_flag.clone();
    let focus_cand = cand_state.clone();
    let focus_proxy = proxy.clone();
    let mut interceptor = KeyInterceptor::start(
        intercept_state.clone(),
        move |key| {
            handle_intercept_key(
                key,
                &grab_cand,
                &grab_intercept,
                &grab_tx,
                &grab_proxy,
                &grab_fresh,
            );
        },
        move || {
            if let Ok(mut st) = focus_cand.lock() {
                st.clear();
            }
            let _ = focus_proxy.send_event(AppEvent::HideOverlay);
        },
    );

    // Move rdev listener/grabber to a dedicated thread so the main thread runs the native UI event loop.
    let listener_tx = tx.clone();
    let listener_enabled = enabled_flag.clone();
    let listener_bar = candidate_bar_flag.clone();
    let listener_reset = reset_buf.clone();
    let listener_fresh = fresh_flag.clone();
    let listener_cand = cand_state.clone();
    let listener_intercept = intercept_state.clone();
    let listener_bounds = overlay_bounds.clone();
    let listener_errors = errors.clone();
    let listener_proxy = proxy.clone();
    let _ = std::thread::Builder::new().name("tlm-listener".into()).spawn(move || {
        struct ListenerLocal {
            shift: bool,
            ctrl: bool,
            alt: bool,
            meta: bool,
            mouse_pos: (i32, i32),
            pending: Option<Arc<Mutex<Typed>>>,
        }
        let local = Mutex::new(ListenerLocal {
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
            mouse_pos: (0, 0),
            pending: None,
        });

        let cb_proxy = listener_proxy.clone();
        // Returns `true` to pass the event through to the host app, `false` to suppress it.
        let process = move |event: rdev::Event| -> bool {
            if QUITTING.load(Ordering::SeqCst) || INJECTING.load(Ordering::SeqCst) {
                return true;
            }
            let Ok(mut loc) = local.lock() else { return true };
            if listener_reset.swap(false, Ordering::SeqCst) {
                if let Ok(mut st) = listener_cand.lock() {
                    st.clear();
                }
                listener_intercept.clear();
                listener_fresh.store(false, Ordering::SeqCst);
                let _ = cb_proxy.send_event(AppEvent::HideOverlay);
            }
            match event.event_type {
                EventType::MouseMove { x, y } => {
                    loc.mouse_pos = (x.round() as i32, y.round() as i32);
                }
                EventType::ButtonPress(_) => {
                    let inside = overlay::bounds_contain(
                        &listener_bounds,
                        loc.mouse_pos.0,
                        loc.mouse_pos.1,
                    );
                    if !inside {
                        let was_active = listener_cand
                            .lock()
                            .map(|mut st| {
                                let active = !st.is_empty() || st.is_visible();
                                st.clear();
                                active
                            })
                            .unwrap_or(false);
                        if was_active {
                            listener_intercept.clear();
                            listener_fresh.store(false, Ordering::SeqCst);
                            let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                        }
                    }
                }
                EventType::KeyRelease(k) => match k {
                    Key::ShiftLeft | Key::ShiftRight => loc.shift = false,
                    Key::ControlLeft | Key::ControlRight => {
                        loc.ctrl = false;
                        MODS_DOWN.store(loc.alt, Ordering::SeqCst);
                    }
                    Key::Alt | Key::AltGr => {
                        loc.alt = false;
                        MODS_DOWN.store(loc.ctrl, Ordering::SeqCst);
                    }
                    Key::MetaLeft | Key::MetaRight => loc.meta = false,
                    _ => {}
                },
                EventType::KeyPress(k) => {
                    match k {
                        Key::ShiftLeft | Key::ShiftRight => {
                            loc.shift = true;
                            return true;
                        }
                        Key::ControlLeft | Key::ControlRight => {
                            MODS_DOWN.store(true, Ordering::SeqCst);
                            loc.ctrl = true;
                            return true;
                        }
                        Key::Alt | Key::AltGr => {
                            MODS_DOWN.store(true, Ordering::SeqCst);
                            loc.alt = true;
                            return true;
                        }
                        Key::MetaLeft | Key::MetaRight => {
                            loc.meta = true;
                            return true;
                        }
                        _ => {}
                    }
                    if let Some(t) = &loc.pending {
                        let mut t = t.lock().unwrap();
                        if !t.started {
                            if loc.ctrl || loc.alt || loc.meta {
                                t.abort = true;
                            } else if let Some(c) = letter(k, loc.shift) {
                                t.extra.push(c);
                            } else if let Some(d) = delimiter(k, loc.shift) {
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
                    if loc.ctrl && loc.alt {
                        match k {
                            Key::Space => {
                                let next = !listener_enabled.load(Ordering::SeqCst);
                                listener_enabled.store(next, Ordering::SeqCst);
                                if let Ok(mut st) = listener_cand.lock() {
                                    st.clear();
                                }
                                listener_intercept.clear();
                                listener_fresh.store(false, Ordering::SeqCst);
                                let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                                let _ = cb_proxy.send_event(AppEvent::ToggleChanged(next));
                            }
                            Key::KeyJ if listener_enabled.load(Ordering::SeqCst) && listener_fresh.load(Ordering::SeqCst) => {
                                let _ = listener_tx.send(Job::Cycle);
                            }
                            Key::KeyZ if listener_enabled.load(Ordering::SeqCst) && listener_fresh.load(Ordering::SeqCst) => {
                                let _ = listener_tx.send(Job::Revert);
                                listener_fresh.store(false, Ordering::SeqCst);
                            }
                            Key::KeyF | Key::KeyH | Key::KeyS | Key::KeyU | Key::KeyP => {
                                if let Ok(mut st) = listener_cand.lock() {
                                    st.clear();
                                }
                                listener_intercept.clear();
                                listener_fresh.store(false, Ordering::SeqCst);
                                let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                                let _ = listener_tx.send(Job::Tool(match k {
                                    Key::KeyF => "fix",
                                    Key::KeyH => "formal",
                                    Key::KeyS => "summary",
                                    Key::KeyU => "preeti2uni",
                                    _ => "uni2preeti",
                                }));
                            }
                            _ => {}
                        }
                        return true;
                    }
                    if !listener_enabled.load(Ordering::SeqCst) {
                        return true;
                    }
                    if loc.ctrl || loc.alt || loc.meta {
                        let was_active = listener_cand
                            .lock()
                            .map(|mut st| {
                                let active = !st.is_empty() || st.is_visible();
                                st.clear();
                                active
                            })
                            .unwrap_or(false);
                        if was_active {
                            listener_intercept.clear();
                            let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                        }
                        listener_fresh.store(false, Ordering::SeqCst);
                        return true;
                    }

                    // Active candidate bar key interception:
                    // - On macOS & Windows (rdev::grab), handle and suppress here by returning false.
                    // - On Linux (XGrabKey), X11 grabber handles these keys; skip them here to avoid double-handling.
                    if let Some(ikey) = listener_intercept.matches_rdev_key(k, loc.shift) {
                        #[cfg(not(target_os = "linux"))]
                        {
                            handle_intercept_key(
                                ikey,
                                &listener_cand,
                                &listener_intercept,
                                &listener_tx,
                                &cb_proxy,
                                &listener_fresh,
                            );
                            return false;
                        }
                        #[cfg(target_os = "linux")]
                        {
                            let _ = ikey;
                            return true;
                        }
                    }

                    listener_fresh.store(false, Ordering::SeqCst);
                    let bar_on = listener_bar.load(Ordering::SeqCst);

                    if let Some(c) = letter(k, loc.shift) {
                        let was_empty = listener_cand.lock().map(|st| st.is_empty()).unwrap_or(true);
                        if was_empty && should_queue_warm(&ENGINE_LOADED, &WARM_PENDING) {
                            let _ = listener_tx.send(Job::Warm);
                        }
                        if let Ok(mut st) = listener_cand.lock() {
                            if let Some((seq, roman)) = st.push_char(c) {
                                if bar_on {
                                    let _ = listener_tx.send(Job::Suggest { seq, roman });
                                }
                            }
                        }
                    } else if k == Key::Backspace {
                        if let Ok(mut st) = listener_cand.lock() {
                            match st.pop_char() {
                                Some((seq, roman)) if bar_on => {
                                    let _ = listener_tx.send(Job::Suggest { seq, roman });
                                }
                                Some(_) => {}
                                None => {
                                    listener_intercept.clear();
                                    let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                                }
                            }
                        }
                    } else if let Some(d) = delimiter(k, loc.shift) {
                        let outcome = listener_cand.lock().ok().and_then(|mut st| {
                            if st.is_visible() {
                                st.commit_selected(Some(d))
                            } else {
                                None
                            }
                        });
                        listener_intercept.clear();
                        match outcome {
                            Some(CommitOutcome::Replace { roman, word, cands, idx, delimiter, learn }) => {
                                let typed = Arc::new(Mutex::new(Typed::default()));
                                loc.pending = Some(typed.clone());
                                let _ = listener_tx.send(Job::Commit {
                                    roman,
                                    word,
                                    cands,
                                    idx,
                                    delimiter,
                                    delim_typed: true,
                                    learn,
                                    typed: Some(typed),
                                });
                                listener_fresh.store(true, Ordering::SeqCst);
                                let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                            }
                            Some(CommitOutcome::KeepRoman { .. }) => {
                                let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                            }
                            None => {
                                // Fast touch-typing path or candidate bar disabled: silent top-1 commit.
                                if let Some(roman) = listener_cand.lock().ok().and_then(|mut st| st.take_roman()) {
                                    let typed = Arc::new(Mutex::new(Typed::default()));
                                    loc.pending = Some(typed.clone());
                                    let _ = listener_tx.send(Job::Convert { roman, delimiter: d, typed });
                                    listener_fresh.store(true, Ordering::SeqCst);
                                    let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                                }
                            }
                        }
                    } else {
                        let was_active = listener_cand
                            .lock()
                            .map(|mut st| {
                                let active = !st.is_empty() || st.is_visible();
                                st.clear();
                                active
                            })
                            .unwrap_or(false);
                        if was_active {
                            listener_intercept.clear();
                            let _ = cb_proxy.send_event(AppEvent::HideOverlay);
                        }
                    }
                }
                _ => {}
            }
            true
        };

        #[cfg(target_os = "linux")]
        let result = rdev::listen(move |event| {
            let _ = process(event);
        })
        .map_err(|e| format!("{e:?}"));

        #[cfg(not(target_os = "linux"))]
        let result = rdev::grab(move |event| if process(event.clone()) { Some(event) } else { None })
            .map_err(|e| format!("{e:?}"));

        if let Err(e) = result {
            if !QUITTING.load(Ordering::SeqCst) {
                listener_errors.notify_listener(&e);
                let _ = listener_proxy.send_event(AppEvent::ErrorState("Keyboard listener unavailable".into()));
            }
        }
    });

    let mut tray_icon: Option<TrayIcon> = None;
    let mut handles: Option<TrayMenuHandles> = None;
    let mut overlay: Option<CandidateOverlay> = None;
    let mut anchor_win: Option<u64> = None;
    let mut error_reason = initial_error;
    let mut job_tx = Some(tx);
    let mut tcp_lock = Some(tcp_lock);

    event_loop.run(move |event, target, control_flow| {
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

                match CandidateOverlay::new(target, proxy.clone(), overlay_bounds.clone()) {
                    Ok(ov) => overlay = Some(ov),
                    Err(e) => eprintln!("tlm-desktop: {e}"),
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if overlay.as_ref().is_some_and(|ov| ov.is_visible()) {
                    if let (Some(prev), Some(now)) = (anchor_win, caret::active_window_id()) {
                        if now != prev {
                            if let Ok(mut st) = cand_state.lock() {
                                st.clear();
                            }
                            interceptor.sync(false, 0);
                            if let Some(ov) = overlay.as_mut() {
                                ov.hide();
                            }
                            anchor_win = None;
                        }
                    }
                }
            }
            Event::WindowEvent { event: win_ev, .. } => {
                if let Some(ov) = overlay.as_mut() {
                    ov.handle_window_event(&win_ev);
                }
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::ToggleChanged(is_on) => {
                    cfg.enabled = is_on;
                    if let Some(ref h) = handles {
                        h.toggle_item.set_checked(is_on);
                    }
                    if !is_on {
                        interceptor.sync(false, 0);
                        if let Some(ov) = overlay.as_mut() {
                            ov.hide();
                        }
                        anchor_win = None;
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
                AppEvent::SuggestionsReady { seq, roman, cands } => {
                    if !enabled_flag.load(Ordering::SeqCst) || !candidate_bar_flag.load(Ordering::SeqCst) {
                        continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                    } else {
                        let snap = cand_state.lock().ok().and_then(|mut st| {
                            if st.apply_suggestions(seq, &roman, cands) {
                                Some(st.snapshot())
                            } else {
                                None
                            }
                        });
                        if let Some(snap) = snap {
                            if snap.visible {
                                let was_visible = overlay.as_ref().is_some_and(|ov| ov.is_visible());
                                if !was_visible {
                                    anchor_win = caret::active_window_id();
                                }
                                interceptor.sync(true, snap.candidates.len());
                                if let Some(ov) = overlay.as_mut() {
                                    ov.show_or_update(&snap.roman, &snap.candidates, snap.selected, !was_visible);
                                }
                            } else {
                                continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                            }
                        }
                    }
                }
                AppEvent::SyncOverlay { reposition } => {
                    let snap = cand_state.lock().ok().map(|st| st.snapshot());
                    if let Some(snap) = snap {
                        if snap.visible {
                            interceptor.sync(true, snap.candidates.len());
                            if let Some(ov) = overlay.as_mut() {
                                ov.show_or_update(&snap.roman, &snap.candidates, snap.selected, reposition);
                            }
                        } else {
                            continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                        }
                    }
                }
                AppEvent::HideOverlay => {
                    continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                }
                AppEvent::ChipClicked(idx) => {
                    let outcome = cand_state.lock().ok().and_then(|mut st| st.pick_chip(idx));
                    continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                    match outcome {
                        Some(CommitOutcome::Replace { roman, word, cands, idx, delimiter, learn }) => {
                            fresh_flag.store(true, Ordering::SeqCst);
                            if let Some(ref tx) = job_tx {
                                let _ = tx.send(Job::Commit {
                                    roman,
                                    word,
                                    cands,
                                    idx,
                                    delimiter,
                                    delim_typed: false,
                                    learn,
                                    typed: None,
                                });
                            }
                        }
                        Some(CommitOutcome::KeepRoman { .. }) | None => {
                            fresh_flag.store(false, Ordering::SeqCst);
                        }
                    }
                }
                AppEvent::OverlayDismissKeepRoman => {
                    if let Ok(mut st) = cand_state.lock() {
                        st.dismiss_keep_roman();
                    }
                    fresh_flag.store(false, Ordering::SeqCst);
                    continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                }
                AppEvent::Menu(ev) => {
                    let Some(ref h) = handles else { return };
                    if ev.id == *h.toggle_item.id() {
                        let next = h.toggle_item.is_checked();
                        enabled_flag.store(next, Ordering::SeqCst);
                        reset_buf.store(true, Ordering::SeqCst);
                        if !next {
                            if let Ok(mut st) = cand_state.lock() {
                                st.clear();
                            }
                            continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                        }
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
                    } else if ev.id == *h.candidate_bar_item.id() {
                        let next = h.candidate_bar_item.is_checked();
                        candidate_bar_flag.store(next, Ordering::SeqCst);
                        if !next {
                            if let Ok(mut st) = cand_state.lock() {
                                st.clear();
                            }
                            continue_or_hide(&mut overlay, &interceptor, &mut anchor_win);
                        }
                        cfg.candidate_bar = next;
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
                        interceptor.shutdown();
                        if let Some(ov) = overlay.as_mut() {
                            ov.hide();
                        }
                        if let Some(tx) = job_tx.take() {
                            let _ = tx.send(Job::Quit);
                        }
                        if let Some(wh) = worker_handle.take() {
                            let _ = wh.join();
                        }
                        tcp_lock.take();
                        tray_icon.take();
                        *control_flow = ControlFlow::Exit;
                        return;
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

        if overlay.as_ref().is_some_and(|ov| ov.is_visible()) {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100));
        } else {
            *control_flow = ControlFlow::Wait;
        }
    });
}

fn continue_or_hide(
    overlay: &mut Option<CandidateOverlay>,
    interceptor: &KeyInterceptor,
    anchor_win: &mut Option<u64>,
) {
    interceptor.sync(false, 0);
    if let Some(ov) = overlay.as_mut() {
        ov.hide();
    }
    *anchor_win = None;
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
    fn with_opt_delim_handles_danda_and_none() {
        assert_eq!(with_opt_delim("नमस्ते", None, true), "नमस्ते");
        assert_eq!(with_opt_delim("नमस्ते", Some('.'), true), "नमस्ते।");
        assert_eq!(with_opt_delim("नमस्ते", Some('.'), false), "नमस्ते.");
        assert_eq!(with_opt_delim("hello", Some('.'), true), "hello.");
    }

    #[test]
    fn manual_non_top1_selection_learns_and_ranks_first() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let src_dir = data_dir();
        if !src_dir.join("s2s.tlmw").is_file() {
            return;
        }
        let cfg_dir = std::env::temp_dir().join(format!("tlm-learn-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cfg_dir);
        std::env::set_var("XDG_CONFIG_HOME", &cfg_dir);

        let mut state = WorkerState::new(
            Vec::new(),
            Some(src_dir),
            Arc::new(ErrorGate::new()),
            None,
        );
        let cands = state.engine().expect("engine loads").suggest("namaste", 5);
        assert!(cands.len() >= 2, "expected multiple candidates for namaste");
        let second = cands[1].clone();

        // Simulate picking candidate #2 from the candidate bar.
        learn_choice(&mut state, "namaste", &second);
        let after = state.engine().unwrap().suggest("namaste", 5);
        assert_eq!(after.first().map(String::as_str), Some(second.as_str()));

        // Verify persistence in learned.tsv.
        let saved = config::load_user();
        assert_eq!(saved, vec![("namaste".to_string(), second)]);

        state.reclaim();
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn format_committed_word_handles_unicode_preeti_and_revert() {
        assert_eq!(format_committed_word("राष्ट्रिय", ' ', true, false), "राष्ट्रिय ");
        assert_eq!(format_committed_word("राष्ट्रिय", ' ', true, true), "/fli^«o ");
        assert_eq!(format_committed_word("ट्रक", '.', true, true), "^«s.");
        assert_eq!(format_committed_word("ट्रक", '.', false, true), "^«s=");
        // Revert to Roman keeps ASCII untouched (preeti=false for non-candidate)
        assert_eq!(format_committed_word("rastriya", '.', true, false), "rastriya.");
        // Optional delimiter (e.g. Enter / digit pick from candidate bar) also converts to Preeti
        assert_eq!(format_committed_opt("राष्ट्रिय", None, true, true), "/fli^«o");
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
