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
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tlm_core::{Engine, TextTools};

static INJECTING: AtomicBool = AtomicBool::new(false);
/// Ctrl or Alt still physically down (the tools wait for them so the synthetic copy is a plain Ctrl+C).
static MODS_DOWN: AtomicBool = AtomicBool::new(false);

struct Shared {
    engine: Option<Engine>,
    used: Instant,
    user: Vec<(String, String)>,
    dir: Option<PathBuf>,
    warned: bool,
    tools: Option<TextTools>,
}

impl Shared {
    fn engine(&mut self) -> Option<&Engine> {
        self.used = Instant::now();
        if self.engine.is_none() {
            let dir = self.dir.clone()?;
            match Engine::load_dir(&dir) {
                Ok(mut e) => {
                    for (r, w) in &self.user {
                        e.learn(r, w);
                    }
                    self.engine = Some(e);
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
            let lex = std::fs::read_to_string(self.dir.clone()?.join("lex_ne.tsv")).ok()?;
            self.tools = TextTools::new(&lex).ok();
        }
        self.tools.as_ref()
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
    ClearContext,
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
fn run_tool(enigo: &mut Enigo, shared: &Arc<Mutex<Shared>>, tool: &str) {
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
    let out = if src.trim().is_empty() { None } else { shared.lock().unwrap().tools().and_then(|t| t.run(tool, &src)) };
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
    s.push(if d == '.' && danda && word.chars().last().map_or(false, |c| ('\u{0900}'..='\u{097F}').contains(&c)) { '।' } else { d });
    s
}

fn worker(rx: Receiver<Job>, shared: Arc<Mutex<Shared>>, danda: bool) {
    let Ok(mut enigo) = Enigo::new(&Settings { linux_delay: 1, ..Settings::default() }) else {
        eprintln!("tlm-desktop: cannot create the input injector");
        return;
    };
    let mut last: Option<Last> = None;
    let mut recent: Vec<String> = Vec::with_capacity(5);
    for job in rx {
        match job {
            Job::Warm => {
                let _ = shared.lock().unwrap().engine();
            }
            Job::ClearContext => {
                recent.clear();
            }
            Job::Tool(tool) => {
                last = None;
                recent.clear();
                run_tool(&mut enigo, &shared, tool);
            }
            Job::Convert { roman, delimiter, typed } => {
                last = None;
                let mut g = shared.lock().unwrap();
                let Some(engine) = g.engine() else { continue };
                if !engine.is_word(&roman) {
                    recent.clear();
                    continue;
                }
                let cands = engine.suggest_with_context(&roman, &recent, 5);
                drop(g);
                let Some(word) = cands.first().cloned() else { continue };
                // keys typed while the model was working are still on screen after the word: put them back
                let (extra, abort) = {
                    let mut t = typed.lock().unwrap();
                    t.started = true;
                    (std::mem::take(&mut t.extra), t.abort)
                };
                if abort {
                    recent.clear();
                    continue;
                }
                let text = with_delim(&word, delimiter, danda);
                let shown = text.chars().count();
                if std::env::var_os("TLM_DEBUG").is_some() { eprintln!("convert {roman:?} -> {text:?} extra={extra:?}"); }
                replace(&mut enigo, roman.chars().count() + 1 + extra.chars().count(), &format!("{text}{extra}"));
                if matches!(delimiter, '.' | '?' | '!') {
                    recent.clear();
                } else {
                    recent.push(word);
                    if recent.len() > 5 {
                        recent.remove(0);
                    }
                }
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
                if !matches!(l.delimiter, '.' | '?' | '!') {
                    if cycle && l.idx < l.cands.len() {
                        if let Some(prev) = recent.last_mut() {
                            *prev = word.clone();
                        }
                    } else {
                        recent.pop();
                    }
                }
                if cycle && l.idx < l.cands.len() {
                    let mut g = shared.lock().unwrap();
                    g.user.retain(|(r, _)| *r != l.roman);
                    g.user.push((l.roman.to_ascii_lowercase(), word.clone()));
                    if let Some(e) = g.engine.as_mut() {
                        e.learn(&l.roman, &word);
                    }
                    config::save_user(&g.user);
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
    let env_utf8 = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty()).map_or(false, |v| v.to_lowercase().contains("utf"));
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
    let shared = Arc::new(Mutex::new(Shared { engine: None, used: Instant::now(), user: config::load_user(), dir, warned: false, tools: None }));
    let (tx, rx) = channel::<Job>();

    let w = shared.clone();
    let danda = cfg.danda;
    std::thread::spawn(move || worker(rx, w, danda));

    let s = shared.clone();
    let idle = Duration::from_secs(cfg.idle_secs);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3));
        let mut g = s.lock().unwrap();
        if (g.engine.is_some() || g.tools.is_some()) && g.used.elapsed() > idle {
            g.engine = None;
            g.tools = None;
            tlm_core::release_memory();
        }
    });

    let mut enabled = cfg.enabled;
    let (mut shift, mut ctrl, mut alt, mut meta) = (false, false, false, false);
    let mut buf = String::new();
    let mut fresh = false;
    let mut pending: Option<Arc<Mutex<Typed>>> = None;
    let warm_shared = shared.clone();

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
                            let _ = tx.send(Job::ClearContext);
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
                    if buf.is_empty() && warm_shared.try_lock().map_or(false, |g| g.engine.is_none()) {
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
                    let _ = tx.send(Job::ClearContext);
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
