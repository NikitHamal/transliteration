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

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod config;
mod data;

use enigo::{Direction, Enigo, Key as EKey, Keyboard, Settings};
use rdev::{listen, EventType, Key};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tlm_core::{Engine, Lex, TextTools};

static INJECTING: AtomicBool = AtomicBool::new(false);
/// Ctrl or Alt still physically down (the tools wait for them so the synthetic copy is a plain Ctrl+C).
static MODS_DOWN: AtomicBool = AtomicBool::new(false);
/// True while the worker has an active `Engine` loaded in memory.
static ENGINE_LOADED: AtomicBool = AtomicBool::new(false);
/// True while a `Job::Warm` request is queued or running on the worker.
static WARM_PENDING: AtomicBool = AtomicBool::new(false);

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
    warned: bool,
}

impl WorkerState {
    fn new(user: Vec<(String, String)>, dir: Option<PathBuf>) -> Self {
        Self {
            engine: None,
            lex: None,
            tools: None,
            used: Instant::now(),
            user,
            dir,
            warned: false,
        }
    }

    fn is_loaded(&self) -> bool {
        self.engine.is_some() || self.tools.is_some() || self.lex.is_some()
    }

    fn lex(&mut self) -> Option<Arc<Lex>> {
        if self.lex.is_none() {
            let raw = std::fs::read_to_string(self.dir.as_ref()?.join("lex_ne.tsv")).ok()?;
            self.lex = Some(Arc::new(Lex::parse(&raw)));
        }
        self.lex.as_ref().map(Arc::clone)
    }

    fn engine(&mut self) -> Option<&Engine> {
        self.used = Instant::now();
        if self.engine.is_none() {
            let dir = self.dir.clone()?;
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
                }
                Err(err) => {
                    if !self.warned {
                        eprintln!("tlm-desktop: cannot load the model: {err}");
                        self.warned = true;
                    }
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
            self.tools = TextTools::from_lex(lex).ok();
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
    Convert { roman: String, delimiter: char, typed: Arc<Mutex<Typed>> },
    Cycle,
    Revert,
    Warm,
    Tool(&'static str),
}

struct Last {
    roman: String,
    cands: Vec<String>,
    idx: usize,
    delimiter: char,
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

/// Copies the selection, runs a writing tool on it and pastes the result over it. The clipboard is restored afterwards.
fn run_tool(enigo: &mut Enigo, state: &mut WorkerState, tool: &str) {
    let t0 = Instant::now();
    while MODS_DOWN.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(15));
    }
    let Ok(mut cb) = arboard::Clipboard::new() else { return };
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
    let out = if src.trim().is_empty() { None } else { state.tools().and_then(|t| t.run(tool, &src)) };
    match out {
        Some(out) if out != src => {
            let _ = cb.set_text(out);
            INJECTING.store(true, Ordering::SeqCst);
            chord(enigo, 'v');
            std::thread::sleep(Duration::from_millis(250));   // let the app read the clipboard before it is restored
            INJECTING.store(false, Ordering::SeqCst);
        }
        _ => {}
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

fn recv_job(rx: &Receiver<Job>, state: &mut WorkerState, idle: Duration) -> Option<Job> {
    loop {
        if state.is_loaded() {
            let remaining = idle.saturating_sub(state.used.elapsed());
            if remaining.is_zero() {
                state.reclaim();
                continue;
            }
            match rx.recv_timeout(remaining) {
                Ok(job) => return Some(job),
                Err(RecvTimeoutError::Timeout) => {
                    if state.used.elapsed() >= idle {
                        state.reclaim();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        } else {
            return rx.recv().ok();
        }
    }
}

fn worker(rx: Receiver<Job>, mut state: WorkerState, danda: bool, idle: Duration) {
    let Ok(mut enigo) = Enigo::new(&Settings { linux_delay: 1, ..Settings::default() }) else {
        eprintln!("tlm-desktop: cannot create the input injector");
        return;
    };
    let mut last: Option<Last> = None;
    while let Some(job) = recv_job(&rx, &mut state, idle) {
        match job {
            Job::Warm => {
                let _ = state.engine();
                WARM_PENDING.store(false, Ordering::Release);
            }
            Job::Tool(tool) => {
                last = None;
                run_tool(&mut enigo, &mut state, tool);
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
                let text = with_delim(&word, delimiter, danda);
                let shown = text.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("convert {roman:?} -> {text:?} extra={extra:?}"); }
                replace(&mut enigo, roman.chars().count() + 1 + extra.chars().count(), &format!("{text}{extra}"));
                last = Some(Last { roman, cands, idx: 0, delimiter, shown });
            }
            Job::Cycle | Job::Revert => {
                let Some(l) = last.as_mut() else { continue };
                let cycle = matches!(job, Job::Cycle);
                l.idx = if cycle { (l.idx + 1) % (l.cands.len() + 1) } else { l.cands.len() };
                let word = l.cands.get(l.idx).cloned().unwrap_or_else(|| l.roman.clone());
                let text = with_delim(&word, l.delimiter, danda);
                replace(&mut enigo, l.shown, &text);
                l.shown = text.chars().count();
                if cycle && l.idx < l.cands.len() {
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
        println!("tlm-desktop {}\nType roman Nepali anywhere.\n\n  Ctrl+Alt+Space  turn on or off\n  Ctrl+Alt+J      next candidate for the last word\n  Ctrl+Alt+Z      undo the last conversion\n\n  On selected Nepali text:\n  Ctrl+Alt+F      fix spelling and spacing\n  Ctrl+Alt+H      make formal (तपाईं)\n  Ctrl+Alt+S      summarize\n\n  --install       start at login\n  --uninstall     do not start at login\n\nConfig: {}", env!("CARGO_PKG_VERSION"), config::path().display());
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
    let _lock = match TcpListener::bind("127.0.0.1:47651") {
        Ok(l) => l,
        Err(_) => return,
    };

    let cfg = config::load();
    let dir = data::find();
    if dir.is_none() {
        eprintln!("tlm-desktop: model files not found. Set TLM_DATA or reinstall.");
    }
    let state = WorkerState::new(config::load_user(), dir);
    let (tx, rx) = channel::<Job>();

    let danda = cfg.danda;
    let idle = Duration::from_secs(cfg.idle_secs);
    std::thread::spawn(move || worker(rx, state, danda, idle));

    let mut enabled = cfg.enabled;
    let (mut shift, mut ctrl, mut alt, mut meta) = (false, false, false, false);
    let mut buf = String::new();
    let mut fresh = false;
    let mut pending: Option<Arc<Mutex<Typed>>> = None;

    let result = listen(move |event| {
        if INJECTING.load(Ordering::SeqCst) {
            return;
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
                            enabled = !enabled;
                            buf.clear();
                            fresh = false;
                        }
                        Key::KeyJ if enabled && fresh => {
                            let _ = tx.send(Job::Cycle);
                        }
                        Key::KeyZ if enabled && fresh => {
                            let _ = tx.send(Job::Revert);
                            fresh = false;
                        }
                        Key::KeyF | Key::KeyH | Key::KeyS => {
                            buf.clear();
                            fresh = false;
                            let _ = tx.send(Job::Tool(match k { Key::KeyF => "fix", Key::KeyH => "formal", _ => "summary" }));
                        }
                        _ => {}
                    }
                    return;
                }
                if !enabled {
                    return;
                }
                fresh = false;
                if ctrl || alt || meta {
                    buf.clear();
                    return;
                }
                if let Some(c) = letter(k, shift) {
                    if buf.is_empty() && should_queue_warm(&ENGINE_LOADED, &WARM_PENDING) {
                        let _ = tx.send(Job::Warm);
                    }
                    if buf.len() < 40 {
                        buf.push(c);
                    }
                } else if k == Key::Backspace {
                    buf.pop();
                } else if let Some(d) = delimiter(k, shift) {
                    if !buf.is_empty() {
                        let typed = Arc::new(Mutex::new(Typed::default()));
                        pending = Some(typed.clone());
                        let _ = tx.send(Job::Convert { roman: std::mem::take(&mut buf), delimiter: d, typed });
                        fresh = true;
                    }
                } else {
                    buf.clear();
                }
            }
            _ => {}
        }
    });
    if let Err(e) = result {
        eprintln!("tlm-desktop: cannot listen for keys: {e:?}");
        eprintln!("macOS: allow this app in System Settings > Privacy & Security > Accessibility and Input Monitoring.");
        eprintln!("Linux: needs an X11 or XWayland session.");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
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
        let mut state = WorkerState::new(vec![("kam".into(), "कम".into())], Some(tmp.clone()));
        assert_eq!(state.engine().expect("engine loads").best("kam"), "कम");
        assert!(ENGINE_LOADED.load(Ordering::Acquire));

        let lex_arc = state.lex.as_ref().expect("lex cached").clone();
        let lex_weak = Arc::downgrade(&lex_arc);
        drop(lex_arc);

        std::fs::remove_file(tmp.join("lex_ne.tsv")).unwrap();
        let tools = state.tools().expect("tools reuses cached Arc<Lex> without reading lex_ne.tsv");
        assert_eq!(tools.fix("नेपाल को राजधानी काठमाडौं हो |"), "नेपालको राजधानी काठमाडौं हो।");
        assert_eq!(Arc::strong_count(state.lex.as_ref().unwrap()), 3); // state.lex + engine + tools

        // Idle timeout in recv_job drops engine, tools, and lex, and resets ENGINE_LOADED
        let (tx, rx) = channel::<Job>();
        let idle = Duration::from_millis(20);
        drop(tx);
        // Wait for idle to elapse, then recv_job should reclaim and see Disconnected -> None.
        std::thread::sleep(Duration::from_millis(25));
        assert!(recv_job(&rx, &mut state, idle).is_none());
        assert!(!state.is_loaded());
        assert!(!ENGINE_LOADED.load(Ordering::Acquire));
        assert!(lex_weak.upgrade().is_none(), "Arc<Lex> must be freed on idle reclaim");

        // Order 2: tools() first, then remove lex_ne.tsv, then engine()
        std::fs::copy(src_dir.join("lex_ne.tsv"), tmp.join("lex_ne.tsv")).unwrap();
        let mut state2 = WorkerState::new(Vec::new(), Some(tmp.clone()));
        assert!(state2.tools().is_some());
        std::fs::remove_file(tmp.join("lex_ne.tsv")).unwrap();
        assert_eq!(state2.engine().expect("engine reuses cached Arc<Lex>").best("nepal"), "नेपाल");
        state2.reclaim();
        assert!(!state2.is_loaded());
        assert!(!ENGINE_LOADED.load(Ordering::Acquire));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
