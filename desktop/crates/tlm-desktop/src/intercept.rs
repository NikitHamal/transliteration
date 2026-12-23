//! Key interception while the floating candidate overlay is visible.
//!
//! - On Linux X11: passively grabs only the active selection keys (`1`–`5`,
//!   arrow keys, `Space`, `Enter`, `Esc`) on the root window via `XGrabKey`
//!   while the bar is visible, releasing immediately on hide, focus change,
//!   quit, or drop/crash.
//! - On macOS and Windows: `rdev::grab` inspects `InterceptState` directly and
//!   suppresses matching keys by returning `None`, with a panic hook that
//!   always clears `InterceptState` so keys can never get stuck.

use rdev::Key;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterceptKey {
    Digit(usize),
    Up,
    Down,
    Left,
    Right,
    Space,
    Enter,
    Escape,
}

/// Shared lock-free state governing which keys are currently intercepted.
#[derive(Debug, Default)]
pub struct InterceptState {
    active: AtomicBool,
    cand_count: AtomicUsize,
}

impl InterceptState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, active: bool, cand_count: usize) {
        self.cand_count.store(if active { cand_count } else { 0 }, Ordering::Release);
        self.active.store(active && cand_count > 0, Ordering::Release);
    }

    pub fn clear(&self) {
        self.active.store(false, Ordering::Release);
        self.cand_count.store(0, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Maps an `rdev::Key` to an `InterceptKey` if interception is active and
    /// the key is one of the active overlay controls.
    pub fn matches_rdev_key(&self, k: Key, shift: bool) -> Option<InterceptKey> {
        if !self.is_active() {
            return None;
        }
        let count = self.cand_count.load(Ordering::Acquire);
        match k {
            Key::Num1 if !shift && count >= 1 => Some(InterceptKey::Digit(1)),
            Key::Num2 if !shift && count >= 2 => Some(InterceptKey::Digit(2)),
            Key::Num3 if !shift && count >= 3 => Some(InterceptKey::Digit(3)),
            Key::Num4 if !shift && count >= 4 => Some(InterceptKey::Digit(4)),
            Key::Num5 if !shift && count >= 5 => Some(InterceptKey::Digit(5)),
            Key::UpArrow => Some(InterceptKey::Up),
            Key::DownArrow => Some(InterceptKey::Down),
            Key::LeftArrow => Some(InterceptKey::Left),
            Key::RightArrow => Some(InterceptKey::Right),
            Key::Space => Some(InterceptKey::Space),
            Key::Return | Key::KpReturn => Some(InterceptKey::Enter),
            Key::Escape => Some(InterceptKey::Escape),
            _ => None,
        }
    }
}

/// Installs a panic hook that clears `InterceptState` so key suppression
/// always releases cleanly if a thread panics.
pub fn install_panic_release(state: Arc<InterceptState>) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        state.clear();
        prev(info);
    }));
}

#[cfg(target_os = "linux")]
pub struct KeyInterceptor {
    state: Arc<InterceptState>,
    tx: Option<std::sync::mpsc::Sender<GrabCmd>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
enum GrabCmd {
    Sync { active: bool, cand_count: usize },
    Quit,
}

#[cfg(target_os = "linux")]
impl KeyInterceptor {
    pub fn start<F, G>(
        state: Arc<InterceptState>,
        on_key: F,
        on_focus_lost: G,
    ) -> Self
    where
        F: Fn(InterceptKey) + Send + 'static,
        G: Fn() + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel::<GrabCmd>();
        let thread_state = state.clone();
        let handle = std::thread::Builder::new()
            .name("tlm-x11-grab".into())
            .spawn(move || x11_grab_loop(rx, thread_state, on_key, on_focus_lost))
            .ok();
        Self { state, tx: Some(tx), handle }
    }

    pub fn sync(&self, active: bool, cand_count: usize) {
        self.state.set(active, cand_count);
        if let Some(tx) = &self.tx {
            let _ = tx.send(GrabCmd::Sync { active, cand_count });
        }
    }

    pub fn shutdown(&mut self) {
        self.state.clear();
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(GrabCmd::Quit);
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for KeyInterceptor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(target_os = "linux")]
fn x11_grab_loop<F, G>(
    rx: std::sync::mpsc::Receiver<GrabCmd>,
    state: Arc<InterceptState>,
    on_key: F,
    on_focus_lost: G,
) where
    F: Fn(InterceptKey) + Send + 'static,
    G: Fn() + Send + 'static,
{
    use std::ffi::c_uint;
    use std::mem::zeroed;
    use std::ptr;
    use std::time::{Duration, Instant};
    use x11::keysym;
    use x11::xlib;

    unsafe {
        let dpy = xlib::XOpenDisplay(ptr::null());
        if dpy.is_null() {
            return;
        }
        let root = xlib::XDefaultRootWindow(dpy);
        let fd = xlib::XConnectionNumber(dpy);

        let grab_keysyms = |dpy: *mut xlib::Display, root: xlib::Window, cand_count: usize| {
            let mut syms: Vec<u32> = vec![
                keysym::XK_Up,
                keysym::XK_Down,
                keysym::XK_Left,
                keysym::XK_Right,
                keysym::XK_Escape,
                keysym::XK_Return,
                keysym::XK_KP_Enter,
                keysym::XK_space,
            ];
            let digit_syms = [
                keysym::XK_1,
                keysym::XK_2,
                keysym::XK_3,
                keysym::XK_4,
                keysym::XK_5,
            ];
            for &sym in digit_syms.iter().take(cand_count.min(5)) {
                syms.push(sym);
            }
            // Grab across CapsLock (LockMask) and NumLock (Mod2Mask) combinations.
            let mod_masks: [c_uint; 4] = [
                0,
                xlib::LockMask,
                xlib::Mod2Mask,
                xlib::LockMask | xlib::Mod2Mask,
            ];
            for sym in syms {
                let code = xlib::XKeysymToKeycode(dpy, sym as u64);
                if code == 0 {
                    continue;
                }
                for &mods in &mod_masks {
                    xlib::XGrabKey(
                        dpy,
                        code as i32,
                        mods,
                        root,
                        xlib::False,
                        xlib::GrabModeAsync,
                        xlib::GrabModeAsync,
                    );
                }
            }
            xlib::XFlush(dpy);
        };

        let ungrab_all = |dpy: *mut xlib::Display, root: xlib::Window| {
            xlib::XUngrabKey(dpy, xlib::AnyKey, xlib::AnyModifier, root);
            xlib::XFlush(dpy);
        };

        let current_focus = |dpy: *mut xlib::Display| -> xlib::Window {
            let mut win: xlib::Window = 0;
            let mut revert = 0;
            xlib::XGetInputFocus(dpy, &mut win, &mut revert);
            win
        };

        let mut grabbed = false;
        let mut grabbed_count: usize = 0;
        let mut anchor_focus: xlib::Window = 0;
        let mut last_focus_check = Instant::now();

        loop {
            if !grabbed {
                match rx.recv() {
                    Ok(GrabCmd::Quit) | Err(_) => break,
                    Ok(GrabCmd::Sync { active: true, cand_count }) if cand_count > 0 => {
                        grab_keysyms(dpy, root, cand_count);
                        grabbed = true;
                        grabbed_count = cand_count;
                        anchor_focus = current_focus(dpy);
                        last_focus_check = Instant::now();
                    }
                    Ok(GrabCmd::Sync { .. }) => continue,
                }
            }

            // Drain any pending control commands without blocking.
            let mut quit = false;
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    GrabCmd::Quit => {
                        quit = true;
                        break;
                    }
                    GrabCmd::Sync { active: false, .. } => {
                        if grabbed {
                            ungrab_all(dpy, root);
                            grabbed = false;
                            grabbed_count = 0;
                        }
                    }
                    GrabCmd::Sync { active: true, cand_count } => {
                        if cand_count == 0 {
                            if grabbed {
                                ungrab_all(dpy, root);
                                grabbed = false;
                                grabbed_count = 0;
                            }
                        } else if !grabbed || cand_count != grabbed_count {
                            if grabbed {
                                ungrab_all(dpy, root);
                            }
                            grab_keysyms(dpy, root, cand_count);
                            grabbed = true;
                            grabbed_count = cand_count;
                            anchor_focus = current_focus(dpy);
                            last_focus_check = Instant::now();
                        }
                    }
                }
            }
            if quit {
                break;
            }
            if !grabbed {
                continue;
            }

            // Poll the X11 fd briefly so we react immediately to grabbed keys and focus changes.
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let _ = libc::poll(&mut pfd, 1, 20);

            while xlib::XPending(dpy) > 0 {
                let mut ev: xlib::XEvent = zeroed();
                xlib::XNextEvent(dpy, &mut ev);
                if ev.get_type() == xlib::KeyPress {
                    let key_ev = ev.key;
                    // Strip Shift/Ctrl/Alt/Meta combos — we only grabbed unmodified keys.
                    let sym = xlib::XKeycodeToKeysym(dpy, key_ev.keycode as u8, 0) as u32;
                    let mapped = match sym {
                        keysym::XK_1 => Some(InterceptKey::Digit(1)),
                        keysym::XK_2 => Some(InterceptKey::Digit(2)),
                        keysym::XK_3 => Some(InterceptKey::Digit(3)),
                        keysym::XK_4 => Some(InterceptKey::Digit(4)),
                        keysym::XK_5 => Some(InterceptKey::Digit(5)),
                        keysym::XK_Up => Some(InterceptKey::Up),
                        keysym::XK_Down => Some(InterceptKey::Down),
                        keysym::XK_Left => Some(InterceptKey::Left),
                        keysym::XK_Right => Some(InterceptKey::Right),
                        keysym::XK_Escape => Some(InterceptKey::Escape),
                        keysym::XK_Return | keysym::XK_KP_Enter => Some(InterceptKey::Enter),
                        keysym::XK_space => Some(InterceptKey::Space),
                        _ => None,
                    };
                    if let Some(k) = mapped {
                        on_key(k);
                    }
                }
            }

            // Check if the focused X11 window changed while the popup is visible.
            if grabbed && last_focus_check.elapsed() >= Duration::from_millis(50) {
                last_focus_check = Instant::now();
                let now_focus = current_focus(dpy);
                if anchor_focus != 0 && now_focus != 0 && now_focus != anchor_focus {
                    ungrab_all(dpy, root);
                    grabbed = false;
                    grabbed_count = 0;
                    state.clear();
                    on_focus_lost();
                }
            }
        }

        if grabbed {
            ungrab_all(dpy, root);
        }
        xlib::XCloseDisplay(dpy);
    }
}

#[cfg(not(target_os = "linux"))]
pub struct KeyInterceptor {
    state: Arc<InterceptState>,
}

#[cfg(not(target_os = "linux"))]
impl KeyInterceptor {
    pub fn start<F, G>(
        state: Arc<InterceptState>,
        _on_key: F,
        _on_focus_lost: G,
    ) -> Self
    where
        F: Fn(InterceptKey) + Send + 'static,
        G: Fn() + Send + 'static,
    {
        Self { state }
    }

    pub fn sync(&self, active: bool, cand_count: usize) {
        self.state.set(active, cand_count);
    }

    pub fn shutdown(&mut self) {
        self.state.clear();
    }
}

#[cfg(not(target_os = "linux"))]
impl Drop for KeyInterceptor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intercept_state_matches_only_when_active_and_within_count() {
        let st = InterceptState::new();
        assert!(!st.is_active());
        assert_eq!(st.matches_rdev_key(Key::Num1, false), None);
        assert_eq!(st.matches_rdev_key(Key::Escape, false), None);

        st.set(true, 3);
        assert!(st.is_active());
        assert_eq!(st.matches_rdev_key(Key::Num1, false), Some(InterceptKey::Digit(1)));
        assert_eq!(st.matches_rdev_key(Key::Num3, false), Some(InterceptKey::Digit(3)));
        assert_eq!(st.matches_rdev_key(Key::Num4, false), None);
        // Shift+1 is '!' delimiter, never a candidate pick.
        assert_eq!(st.matches_rdev_key(Key::Num1, true), None);
        assert_eq!(st.matches_rdev_key(Key::Escape, false), Some(InterceptKey::Escape));
        assert_eq!(st.matches_rdev_key(Key::RightArrow, false), Some(InterceptKey::Right));
        assert_eq!(st.matches_rdev_key(Key::Space, false), Some(InterceptKey::Space));
        assert_eq!(st.matches_rdev_key(Key::Return, false), Some(InterceptKey::Enter));

        st.clear();
        assert!(!st.is_active());
        assert_eq!(st.matches_rdev_key(Key::Num1, false), None);
    }
}
