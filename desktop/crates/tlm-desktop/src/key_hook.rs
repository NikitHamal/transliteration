//! Cross-platform active conditional key grabber for `tlm-desktop`.
//!
//! - **Windows**: Low-level `WH_KEYBOARD_LL` + `WH_MOUSE_LL` hooks that suppress
//!   popup navigation/selection keys only when the callback returns `KeyDecision::Suppress`
//!   and immediately fail open via `CallNextHookEx` for all other events.
//! - **macOS**: Active `CGEventTapCreate` subscribed only to keyboard and mouse-down events;
//!   returns `NULL` to suppress popup keys, re-enables itself on timeout, and fails open on error.
//! - **Linux X11**: Passive `rdev::listen` (XRecord) paired with dynamic root-window
//!   `XGrabKey` via `x11rb` that grabs only `Up`, `Down`, `Escape`, and active candidate digits
//!   `1..=N` (without modifier chords) while the candidate popup is visible, and ungrabs
//!   immediately when hidden or on shutdown. Degrades gracefully on Wayland.

use rdev::Key;

/// Whether the active hook should let the OS deliver the event or suppress it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyDecision {
    Pass,
    Suppress,
}

/// Normalized input events delivered to the listener state machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    KeyPress(Key),
    KeyRelease(Key),
    ButtonPress(Option<(f64, f64)>),
}

/// Maps popup navigation and selection keys to distinct bit positions for lock-free
/// active-grab status queries on Linux X11.
#[cfg(target_os = "linux")]
fn key_grab_bit(key: Key) -> u32 {
    match key {
        Key::Escape => 1 << 0,
        Key::Return => 1 << 1,
        Key::KpReturn => 1 << 2,
        Key::UpArrow => 1 << 3,
        Key::DownArrow => 1 << 4,
        Key::Num1 => 1 << 5,
        Key::Num2 => 1 << 6,
        Key::Num3 => 1 << 7,
        Key::Num4 => 1 << 8,
        Key::Num5 => 1 << 9,
        Key::Kp1 => 1 << 10,
        Key::Kp2 => 1 << 11,
        Key::Kp3 => 1 << 12,
        Key::Kp4 => 1 << 13,
        Key::Kp5 => 1 << 14,
        Key::Tab => 1 << 15,
        Key::PageUp => 1 << 16,
        Key::PageDown => 1 << 17,
        _ => 0,
    }
}

/// Controls dynamic key grabbing for platforms that separate passive observation from active
/// key grabbing (Linux X11). On Windows and macOS, suppression happens inline in the hook
/// callback so this handle is a zero-cost no-op.
#[derive(Clone)]
pub struct GrabController {
    #[cfg(target_os = "linux")]
    inner: std::sync::Arc<std::sync::Mutex<linux_grab::X11GrabState>>,
    #[cfg(target_os = "linux")]
    grabbed_mask: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

impl GrabController {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            inner: std::sync::Arc::new(std::sync::Mutex::new(linux_grab::X11GrabState::new())),
            #[cfg(target_os = "linux")]
            grabbed_mask: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
        }
    }

    /// Updates the number of visible candidates (`0` = popup hidden, `1..=5` = popup visible).
    /// On Linux X11, grabs `Up`, `Down`, `Escape`, `Return`, `KpReturn`, and digits `1..=count`
    /// when `count > 0`, and ungrabs all keys when `count == 0`.
    pub fn set_active_candidates(&self, count: usize) {
        let clamped = count.min(5);
        #[cfg(target_os = "linux")]
        {
            let mask = if let Ok(mut guard) = self.inner.lock() {
                guard.set_active_candidates(clamped);
                guard.verified_mask
            } else {
                0
            };
            self.grabbed_mask.store(mask, std::sync::atomic::Ordering::Release);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = clamped;
        }
    }

    /// Reports whether `key` is currently suppressed by an active OS grab/hook.
    ///
    /// On Windows and macOS, active hooks suppress keys inline when `KeyDecision::Suppress` is
    /// returned, so this always returns `true`. On Linux, this performs a lock-free atomic check
    /// against the bitmask of keys whose X11 `grab_key` cookies succeeded.
    pub fn is_key_suppressed(&self, key: Key) -> bool {
        #[cfg(target_os = "linux")]
        {
            let bit = key_grab_bit(key);
            bit != 0 && (self.grabbed_mask.load(std::sync::atomic::Ordering::Acquire) & bit) != 0
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = key;
            true
        }
    }

    /// Releases any active OS key grabs immediately.
    pub fn release_all(&self) {
        self.set_active_candidates(0);
    }

    #[cfg(test)]
    pub(crate) fn set_verified_keys_for_test(&self, keys: &[Key]) {
        #[cfg(target_os = "linux")]
        {
            let mut mask = 0u32;
            for &k in keys {
                mask |= key_grab_bit(k);
            }
            self.grabbed_mask.store(mask, std::sync::atomic::Ordering::Release);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = keys;
        }
    }
}

impl Default for GrabController {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns true when Accessibility trust is granted for this process on macOS.
/// On non-macOS platforms this always returns true.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn is_accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_grab::is_accessibility_trusted()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Checks macOS Accessibility trust and displays the native system prompt when missing.
#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub fn prompt_accessibility_trust() -> bool {
    macos_grab::prompt_accessibility_trust()
}

/// Runs the platform active key grabber loop on the current thread until shutdown or fatal error.
///
/// The callback must be lock-light (< 2 ms). Returning `KeyDecision::Suppress` blocks OS delivery
/// of the event; returning `KeyDecision::Pass` forwards it unchanged.
pub fn run_grabber<F>(callback: F) -> Result<(), String>
where
    F: FnMut(InputEvent) -> KeyDecision + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        windows_grab::run(callback)
    }
    #[cfg(target_os = "macos")]
    {
        macos_grab::run(callback)
    }
    #[cfg(target_os = "linux")]
    {
        linux_grab::run(callback)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = callback;
        Err("active key grabber is not supported on this platform".into())
    }
}

// ---------------------------------------------------------------------------
// Linux X11 backend: rdev::listen (XRecord) + dynamic x11rb XGrabKey
// ---------------------------------------------------------------------------
#[cfg(target_os = "linux")]
mod linux_grab {
    use super::{key_grab_bit, InputEvent, KeyDecision};
    use rdev::{listen, EventType, Key};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
    use x11rb::rust_connection::RustConnection;

    // X11 keysyms for popup navigation & selection keys.
    const XK_TAB: u32 = 0xff09;
    const XK_ESCAPE: u32 = 0xff1b;
    const XK_RETURN: u32 = 0xff0d;
    const XK_KP_RETURN: u32 = 0xff8d;
    const XK_UP: u32 = 0xff52;
    const XK_DOWN: u32 = 0xff54;
    const XK_PAGE_UP: u32 = 0xff55;
    const XK_PAGE_DOWN: u32 = 0xff56;
    const XK_1: u32 = 0x0031;
    const XK_2: u32 = 0x0032;
    const XK_3: u32 = 0x0033;
    const XK_4: u32 = 0x0034;
    const XK_5: u32 = 0x0035;
    const XK_KP_1: u32 = 0xffb1;
    const XK_KP_2: u32 = 0xffb2;
    const XK_KP_3: u32 = 0xffb3;
    const XK_KP_4: u32 = 0xffb4;
    const XK_KP_5: u32 = 0xffb5;

    /// Modifier combinations to grab for normal keys: bare, CapsLock, NumLock, and both.
    /// Deliberately excludes Shift, Ctrl, Alt, and Super so chords like `Shift+1` (`!`)
    /// or `Ctrl+Down` are never intercepted.
    fn base_lock_masks() -> [ModMask; 4] {
        [
            ModMask::from(0u16),
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
        ]
    }

    /// Modifier combinations for Tab: bare and Shift (with lock masks), while still
    /// excluding Ctrl, Alt, and Super so `Ctrl+Tab` and `Alt+Tab` are never intercepted.
    fn tab_lock_masks() -> [ModMask; 8] {
        [
            ModMask::from(0u16),
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
            ModMask::SHIFT,
            ModMask::SHIFT | ModMask::LOCK,
            ModMask::SHIFT | ModMask::M2,
            ModMask::SHIFT | ModMask::LOCK | ModMask::M2,
        ]
    }

    /// Modifier combinations for numpad digits (only when NumLock / Mod2 is active).
    fn numlock_masks() -> [ModMask; 2] {
        [ModMask::M2, ModMask::LOCK | ModMask::M2]
    }

    const DIGIT_KEYS: [Key; 5] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];
    const KP_DIGIT_KEYS: [Key; 5] = [Key::Kp1, Key::Kp2, Key::Kp3, Key::Kp4, Key::Kp5];

    struct X11GrabConn {
        conn: RustConnection,
        root: u32,
        nav_keycodes: Vec<(Key, u8)>,
        digit_keycodes: [Option<u8>; 5],
        kp_digit_keycodes: [Option<u8>; 5],
    }

    pub struct X11GrabState {
        conn: Option<X11GrabConn>,
        pub(super) unavailable: bool,
        pub(super) active_candidates: usize,
        pub(super) grabbed_keycodes: Vec<u8>,
        pub(super) verified_mask: u32,
    }

    impl X11GrabState {
        pub fn new() -> Self {
            Self {
                conn: None,
                unavailable: false,
                active_candidates: 0,
                grabbed_keycodes: Vec::new(),
                verified_mask: 0,
            }
        }

        fn ensure_conn(&mut self) -> Option<&mut X11GrabConn> {
            if self.conn.is_some() {
                return self.conn.as_mut();
            }
            if self.unavailable || std::env::var_os("DISPLAY").is_none() {
                self.unavailable = true;
                return None;
            }
            let Ok((conn, screen_num)) = RustConnection::connect(None) else {
                self.unavailable = true;
                return None;
            };
            let Some(screen) = conn.setup().roots.get(screen_num) else {
                self.unavailable = true;
                return None;
            };
            let root = screen.root;
            let min_kc = conn.setup().min_keycode;
            let max_kc = conn.setup().max_keycode;
            let count = max_kc.saturating_sub(min_kc).saturating_add(1);
            let Ok(reply) = conn
                .get_keyboard_mapping(min_kc, count)
                .ok()
                .and_then(|c| c.reply().ok())
                .ok_or(())
            else {
                self.unavailable = true;
                return None;
            };
            let per = reply.keysyms_per_keycode as usize;
            if per == 0 {
                self.unavailable = true;
                return None;
            }

            let find_keycode = |target: u32| -> Option<u8> {
                for (idx, chunk) in reply.keysyms.chunks(per).enumerate() {
                    if chunk.contains(&target) {
                        return Some(min_kc.saturating_add(idx as u8));
                    }
                }
                None
            };

            let mut nav_keycodes = Vec::with_capacity(8);
            for (key, sym) in [
                (Key::Escape, XK_ESCAPE),
                (Key::Return, XK_RETURN),
                (Key::KpReturn, XK_KP_RETURN),
                (Key::UpArrow, XK_UP),
                (Key::DownArrow, XK_DOWN),
                (Key::Tab, XK_TAB),
                (Key::PageUp, XK_PAGE_UP),
                (Key::PageDown, XK_PAGE_DOWN),
            ] {
                if let Some(kc) = find_keycode(sym) {
                    nav_keycodes.push((key, kc));
                }
            }
            let digit_keycodes = [
                find_keycode(XK_1),
                find_keycode(XK_2),
                find_keycode(XK_3),
                find_keycode(XK_4),
                find_keycode(XK_5),
            ];
            let kp_digit_keycodes = [
                find_keycode(XK_KP_1),
                find_keycode(XK_KP_2),
                find_keycode(XK_KP_3),
                find_keycode(XK_KP_4),
                find_keycode(XK_KP_5),
            ];

            self.conn = Some(X11GrabConn {
                conn,
                root,
                nav_keycodes,
                digit_keycodes,
                kp_digit_keycodes,
            });
            self.conn.as_mut()
        }

        pub fn set_active_candidates(&mut self, count: usize) {
            let count = count.min(5);
            if count == self.active_candidates {
                if let Some(ref c) = self.conn {
                    while let Ok(Some(_)) = c.conn.poll_for_event() {}
                }
                return;
            }
            let prev_grabbed = std::mem::take(&mut self.grabbed_keycodes);
            self.verified_mask = 0;
            let Some(c) = self.ensure_conn() else {
                self.active_candidates = 0;
                return;
            };

            // Release all previously grabbed keycodes first to avoid stale grabs.
            for kc in prev_grabbed {
                let _ = c.conn.ungrab_key(kc, c.root, ModMask::ANY);
            }

            let mut next_grabbed = Vec::new();
            let mut verified_mask = 0u32;
            if count > 0 {
                let base_masks = base_lock_masks();
                let tab_masks = tab_lock_masks();
                let num_masks = numlock_masks();
                let mut pending = Vec::new();

                let mut queue_grab = |key: Key, kc: u8, masks: &[ModMask]| {
                    let mut cookies = Vec::with_capacity(masks.len());
                    let mut send_failed = false;
                    for &mask in masks {
                        match c.conn.grab_key(
                            false,
                            c.root,
                            mask,
                            kc,
                            GrabMode::ASYNC,
                            GrabMode::ASYNC,
                        ) {
                            Ok(cookie) => cookies.push(cookie),
                            Err(_) => send_failed = true,
                        }
                    }
                    pending.push((key, kc, cookies, send_failed));
                };

                for &(key, kc) in &c.nav_keycodes {
                    if key == Key::Tab {
                        queue_grab(key, kc, &tab_masks);
                    } else {
                        queue_grab(key, kc, &base_masks);
                    }
                }
                for (i, &opt_kc) in c.digit_keycodes[..count].iter().enumerate() {
                    if let Some(kc) = opt_kc {
                        queue_grab(DIGIT_KEYS[i], kc, &base_masks);
                    }
                }
                for (i, &opt_kc) in c.kp_digit_keycodes[..count].iter().enumerate() {
                    if let Some(kc) = opt_kc {
                        queue_grab(KP_DIGIT_KEYS[i], kc, &num_masks);
                    }
                }

                let _ = c.conn.flush();
                for (key, kc, cookies, send_failed) in pending {
                    let mut any_ok = false;
                    let mut all_ok = !send_failed && !cookies.is_empty();
                    for cookie in cookies {
                        match cookie.check() {
                            Ok(()) => any_ok = true,
                            Err(_) => all_ok = false,
                        }
                    }
                    if any_ok && !next_grabbed.contains(&kc) {
                        next_grabbed.push(kc);
                    }
                    if all_ok {
                        verified_mask |= key_grab_bit(key);
                    }
                }
            } else {
                let _ = c.conn.flush();
            }

            while let Ok(Some(_)) = c.conn.poll_for_event() {}
            self.grabbed_keycodes = next_grabbed;
            self.verified_mask = verified_mask;
            self.active_candidates = count;
        }
    }

    impl Drop for X11GrabState {
        fn drop(&mut self) {
            self.set_active_candidates(0);
        }
    }

    pub fn run<F>(mut callback: F) -> Result<(), String>
    where
        F: FnMut(InputEvent) -> KeyDecision + Send + 'static,
    {
        let mut last_mouse_pos: Option<(f64, f64)> = None;
        listen(move |event| {
            let input = match event.event_type {
                EventType::KeyPress(k) => InputEvent::KeyPress(k),
                EventType::KeyRelease(k) => InputEvent::KeyRelease(k),
                EventType::MouseMove { x, y } => {
                    last_mouse_pos = Some((x, y));
                    return;
                }
                EventType::ButtonPress(_) => InputEvent::ButtonPress(last_mouse_pos),
                _ => return,
            };
            let _ = callback(input);
        })
        .map_err(|e| format!("{e:?}"))
    }
}

// ---------------------------------------------------------------------------
// Windows backend: WH_KEYBOARD_LL + WH_MOUSE_LL active conditional hook
// ---------------------------------------------------------------------------
#[cfg(target_os = "windows")]
mod windows_grab {
    use super::{InputEvent, KeyDecision};
    use rdev::Key;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type HHOOK = *mut c_void;
    type HINSTANCE = *mut c_void;
    type HWND = *mut c_void;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type BOOL = i32;
    type HookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

    const WH_KEYBOARD_LL: i32 = 13;
    const WH_MOUSE_LL: i32 = 14;
    const HC_ACTION: i32 = 0;
    const WM_KEYDOWN: WPARAM = 0x0100;
    const WM_KEYUP: WPARAM = 0x0101;
    const WM_SYSKEYDOWN: WPARAM = 0x0104;
    const WM_SYSKEYUP: WPARAM = 0x0105;
    const WM_LBUTTONDOWN: WPARAM = 0x0201;
    const WM_RBUTTONDOWN: WPARAM = 0x0204;
    const WM_MBUTTONDOWN: WPARAM = 0x0207;
    const LLKHF_EXTENDED: u32 = 0x01;
    const LLKHF_INJECTED: u32 = 0x10;

    #[repr(C)]
    struct KBDLLHOOKSTRUCT {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowsHookExW(
            id_hook: i32,
            lpfn: HookProc,
            hmod: HINSTANCE,
            dw_thread_id: u32,
        ) -> HHOOK;
        fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
        fn CallNextHookEx(hhk: HHOOK, n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn GetMessageW(
            lp_msg: *mut MSG,
            hwnd: HWND,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> BOOL;
        fn TranslateMessage(lp_msg: *const MSG) -> BOOL;
        fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
    }

    thread_local! {
        static HOOK_CALLBACK: RefCell<Option<Box<dyn FnMut(InputEvent) -> KeyDecision>>> =
            RefCell::new(None);
    }

    pub(crate) fn vk_to_key(vk: u32, extended: bool) -> Key {
        match vk {
            0x41 => Key::KeyA, 0x42 => Key::KeyB, 0x43 => Key::KeyC, 0x44 => Key::KeyD,
            0x45 => Key::KeyE, 0x46 => Key::KeyF, 0x47 => Key::KeyG, 0x48 => Key::KeyH,
            0x49 => Key::KeyI, 0x4A => Key::KeyJ, 0x4B => Key::KeyK, 0x4C => Key::KeyL,
            0x4D => Key::KeyM, 0x4E => Key::KeyN, 0x4F => Key::KeyO, 0x50 => Key::KeyP,
            0x51 => Key::KeyQ, 0x52 => Key::KeyR, 0x53 => Key::KeyS, 0x54 => Key::KeyT,
            0x55 => Key::KeyU, 0x56 => Key::KeyV, 0x57 => Key::KeyW, 0x58 => Key::KeyX,
            0x59 => Key::KeyY, 0x5A => Key::KeyZ,
            0x30 => Key::Num0, 0x31 => Key::Num1, 0x32 => Key::Num2, 0x33 => Key::Num3,
            0x34 => Key::Num4, 0x35 => Key::Num5, 0x36 => Key::Num6, 0x37 => Key::Num7,
            0x38 => Key::Num8, 0x39 => Key::Num9,
            0x60 => Key::Kp0, 0x61 => Key::Kp1, 0x62 => Key::Kp2, 0x63 => Key::Kp3,
            0x64 => Key::Kp4, 0x65 => Key::Kp5, 0x66 => Key::Kp6, 0x67 => Key::Kp7,
            0x68 => Key::Kp8, 0x69 => Key::Kp9,
            0x20 => Key::Space,
            0x08 => Key::Backspace,
            0x09 => Key::Tab,
            0x0D => if extended { Key::KpReturn } else { Key::Return },
            0x1B => Key::Escape,
            0x25 => Key::LeftArrow,
            0x26 => Key::UpArrow,
            0x27 => Key::RightArrow,
            0x28 => Key::DownArrow,
            0x21 => Key::PageUp,
            0x22 => Key::PageDown,
            0x23 => Key::End,
            0x24 => Key::Home,
            0x2D => Key::Insert,
            0x2E => Key::Delete,
            0x10 | 0xA0 => Key::ShiftLeft,
            0xA1 => Key::ShiftRight,
            0x11 | 0xA2 => Key::ControlLeft,
            0xA3 => Key::ControlRight,
            0x12 | 0xA4 => Key::Alt,
            0xA5 => Key::AltGr,
            0x5B => Key::MetaLeft,
            0x5C => Key::MetaRight,
            0x14 => Key::CapsLock,
            0xBC => Key::Comma,
            0xBE => Key::Dot,
            0xBF => Key::Slash,
            0xBA => Key::SemiColon,
            0xDE => Key::Quote,
            0xBD => Key::Minus,
            0xBB => Key::Equal,
            0xDB => Key::LeftBracket,
            0xDD => Key::RightBracket,
            0xDC => Key::BackSlash,
            0xC0 => Key::BackQuote,
            other => Key::Unknown(other),
        }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
        if code == HC_ACTION && l_param != 0 {
            let kbd = &*(l_param as *const KBDLLHOOKSTRUCT);
            // Fail open immediately for synthetic/injected keystrokes (e.g. from Enigo).
            if (kbd.flags & LLKHF_INJECTED) != 0 {
                return CallNextHookEx(null_mut(), code, w_param, l_param);
            }
            let extended = (kbd.flags & LLKHF_EXTENDED) != 0;
            let event = match w_param {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(InputEvent::KeyPress(vk_to_key(kbd.vk_code, extended))),
                WM_KEYUP | WM_SYSKEYUP => Some(InputEvent::KeyRelease(vk_to_key(kbd.vk_code, extended))),
                _ => None,
            };
            if let Some(ev) = event {
                let decision = HOOK_CALLBACK.with(|cell| {
                    if let Ok(mut borrow) = cell.try_borrow_mut() {
                        if let Some(cb) = borrow.as_mut() {
                            return std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb(ev)))
                                .unwrap_or(KeyDecision::Pass);
                        }
                    }
                    KeyDecision::Pass
                });
                if decision == KeyDecision::Suppress {
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), code, w_param, l_param)
    }

    #[repr(C)]
    struct MSLLHOOKSTRUCT {
        pt: POINT,
        mouse_data: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    unsafe extern "system" fn mouse_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
        if code == HC_ACTION
            && matches!(w_param, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
        {
            let pos = if l_param != 0 {
                let ms = &*(l_param as *const MSLLHOOKSTRUCT);
                Some((ms.pt.x as f64, ms.pt.y as f64))
            } else {
                None
            };
            HOOK_CALLBACK.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(cb) = borrow.as_mut() {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            cb(InputEvent::ButtonPress(pos))
                        }));
                    }
                }
            });
        }
        // Always pass mouse events through to the OS.
        CallNextHookEx(null_mut(), code, w_param, l_param)
    }

    pub fn run<F>(callback: F) -> Result<(), String>
    where
        F: FnMut(InputEvent) -> KeyDecision + Send + 'static,
    {
        HOOK_CALLBACK.with(|cell| {
            *cell.borrow_mut() = Some(Box::new(callback));
        });

        // SAFETY: Hooks are installed on this thread and unhooked before returning.
        unsafe {
            let key_hook = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard_proc, null_mut(), 0);
            if key_hook.is_null() {
                HOOK_CALLBACK.with(|cell| *cell.borrow_mut() = None);
                return Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".into());
            }
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, mouse_proc, null_mut(), 0);
            if mouse_hook.is_null() {
                UnhookWindowsHookEx(key_hook);
                HOOK_CALLBACK.with(|cell| *cell.borrow_mut() = None);
                return Err("SetWindowsHookExW(WH_MOUSE_LL) failed".into());
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            UnhookWindowsHookEx(mouse_hook);
            UnhookWindowsHookEx(key_hook);
        }

        HOOK_CALLBACK.with(|cell| *cell.borrow_mut() = None);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// macOS backend: active CGEventTapCreate with timeout fail-open re-enabling
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod macos_grab {
    use super::{InputEvent, KeyDecision};
    use rdev::Key;
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type CGEventTapProxy = *mut c_void;
    type CGEventRef = *mut c_void;
    type CFMachPortRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CGEventType = u32;
    type CGEventMask = u64;
    type CGEventFlags = u64;

    static ACCESSIBILITY_PROMPTED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;

    const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
    const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
    const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
    const K_CG_EVENT_KEY_DOWN: CGEventType = 10;
    const K_CG_EVENT_KEY_UP: CGEventType = 11;
    const K_CG_EVENT_FLAGS_CHANGED: CGEventType = 12;
    const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: CGEventType = 0xFFFF_FFFE;
    const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: CGEventType = 0xFFFF_FFFF;

    const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
    const K_CG_EVENT_FLAG_MASK_SHIFT: CGEventFlags = 1 << 17;
    const K_CG_EVENT_FLAG_MASK_CONTROL: CGEventFlags = 1 << 18;
    const K_CG_EVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 1 << 19;
    const K_CG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 1 << 20;

    type TapCallback = unsafe extern "C" fn(
        CGEventTapProxy,
        CGEventType,
        CGEventRef,
        *mut c_void,
    ) -> CGEventRef;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: CGEventMask,
            callback: TapCallback,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
        fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopCommonModes: CFStringRef;
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    }

    pub fn is_accessibility_trusted() -> bool {
        // SAFETY: `AXIsProcessTrusted` takes no arguments and returns a C Boolean (`u8`).
        unsafe { AXIsProcessTrusted() != 0 }
    }

    pub fn prompt_accessibility_trust() -> bool {
        // SAFETY: All CoreFoundation symbols are immutable static framework constants;
        // the created dictionary is released immediately after the synchronous trust check.
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt as *const c_void];
            let values = [kCFBooleanTrue];
            let options = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
            );
            if options.is_null() {
                return AXIsProcessTrusted() != 0;
            }
            let trusted = AXIsProcessTrustedWithOptions(options) != 0;
            CFRelease(options);
            trusted
        }
    }

    struct TapContext {
        tap: CFMachPortRef,
        callback: Box<dyn FnMut(InputEvent) -> KeyDecision>,
    }

    fn keycode_to_key(code: u16) -> Key {
        match code {
            0 => Key::KeyA, 1 => Key::KeyS, 2 => Key::KeyD, 3 => Key::KeyF,
            4 => Key::KeyH, 5 => Key::KeyG, 6 => Key::KeyZ, 7 => Key::KeyX,
            8 => Key::KeyC, 9 => Key::KeyV, 11 => Key::KeyB, 12 => Key::KeyQ,
            13 => Key::KeyW, 14 => Key::KeyE, 15 => Key::KeyR, 16 => Key::KeyY,
            17 => Key::KeyT, 18 => Key::Num1, 19 => Key::Num2, 20 => Key::Num3,
            21 => Key::Num4, 22 => Key::Num6, 23 => Key::Num5, 24 => Key::Equal,
            25 => Key::Num9, 26 => Key::Num7, 27 => Key::Minus, 28 => Key::Num8,
            29 => Key::Num0, 30 => Key::RightBracket, 31 => Key::KeyO, 32 => Key::KeyU,
            33 => Key::LeftBracket, 34 => Key::KeyI, 35 => Key::KeyP, 36 => Key::Return,
            37 => Key::KeyL, 38 => Key::KeyJ, 39 => Key::Quote, 40 => Key::KeyK,
            41 => Key::SemiColon, 42 => Key::BackSlash, 43 => Key::Comma, 44 => Key::Slash,
            45 => Key::KeyN, 46 => Key::KeyM, 47 => Key::Dot, 48 => Key::Tab,
            49 => Key::Space, 50 => Key::BackQuote, 51 => Key::Backspace, 53 => Key::Escape,
            54 => Key::MetaRight, 55 => Key::MetaLeft, 56 => Key::ShiftLeft, 57 => Key::CapsLock,
            58 => Key::Alt, 59 => Key::ControlLeft, 60 => Key::ShiftRight, 61 => Key::AltGr,
            62 => Key::ControlRight,
            76 => Key::KpReturn,
            82 => Key::Kp0, 83 => Key::Kp1, 84 => Key::Kp2, 85 => Key::Kp3,
            86 => Key::Kp4, 87 => Key::Kp5, 88 => Key::Kp6, 89 => Key::Kp7,
            91 => Key::Kp8, 92 => Key::Kp9,
            115 => Key::Home, 116 => Key::PageUp, 117 => Key::Delete,
            119 => Key::End, 121 => Key::PageDown,
            123 => Key::LeftArrow, 124 => Key::RightArrow,
            125 => Key::DownArrow, 126 => Key::UpArrow,
            other => Key::Unknown(other as u32),
        }
    }

    unsafe extern "C" fn tap_callback(
        _proxy: CGEventTapProxy,
        event_type: CGEventType,
        cg_event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef {
        if user_info.is_null() {
            return cg_event;
        }
        let ctx = &mut *(user_info as *mut TapContext);

        // Fail open and re-enable immediately if macOS disabled the tap due to timeout.
        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
            || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            if !ctx.tap.is_null() {
                CGEventTapEnable(ctx.tap, true);
            }
            return cg_event;
        }

        let input = match event_type {
            K_CG_EVENT_KEY_DOWN => {
                let code = CGEventGetIntegerValueField(cg_event, K_CG_KEYBOARD_EVENT_KEYCODE) as u16;
                Some(InputEvent::KeyPress(keycode_to_key(code)))
            }
            K_CG_EVENT_KEY_UP => {
                let code = CGEventGetIntegerValueField(cg_event, K_CG_KEYBOARD_EVENT_KEYCODE) as u16;
                Some(InputEvent::KeyRelease(keycode_to_key(code)))
            }
            K_CG_EVENT_FLAGS_CHANGED => {
                let code = CGEventGetIntegerValueField(cg_event, K_CG_KEYBOARD_EVENT_KEYCODE) as u16;
                let flags = CGEventGetFlags(cg_event);
                let key = keycode_to_key(code);
                let is_down = match key {
                    Key::ShiftLeft | Key::ShiftRight => (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0,
                    Key::ControlLeft | Key::ControlRight => (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0,
                    Key::Alt | Key::AltGr => (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0,
                    Key::MetaLeft | Key::MetaRight => (flags & K_CG_EVENT_FLAG_MASK_COMMAND) != 0,
                    _ => return cg_event,
                };
                Some(if is_down {
                    InputEvent::KeyPress(key)
                } else {
                    InputEvent::KeyRelease(key)
                })
            }
            K_CG_EVENT_LEFT_MOUSE_DOWN | K_CG_EVENT_RIGHT_MOUSE_DOWN | K_CG_EVENT_OTHER_MOUSE_DOWN => {
                let pt = CGEventGetLocation(cg_event);
                Some(InputEvent::ButtonPress(Some((pt.x, pt.y))))
            }
            _ => None,
        };

        if let Some(ev) = input {
            let decision = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (ctx.callback)(ev)
            }))
            .unwrap_or(KeyDecision::Pass);
            if decision == KeyDecision::Suppress
                && matches!(event_type, K_CG_EVENT_KEY_DOWN | K_CG_EVENT_KEY_UP)
            {
                return null_mut();
            }
        }
        cg_event
    }

    pub fn run<F>(callback: F) -> Result<(), String>
    where
        F: FnMut(InputEvent) -> KeyDecision + Send + 'static,
    {
        let mask: CGEventMask = (1u64 << K_CG_EVENT_KEY_DOWN)
            | (1u64 << K_CG_EVENT_KEY_UP)
            | (1u64 << K_CG_EVENT_FLAGS_CHANGED)
            | (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN);

        let mut ctx = Box::new(TapContext {
            tap: null_mut(),
            callback: Box::new(callback),
        });
        let ctx_ptr: *mut TapContext = &mut *ctx;

        // Prompt once for macOS Accessibility trust before the initial event tap attempt so
        // the native system permission dialog appears immediately instead of failing silently.
        if !is_accessibility_trusted()
            && !ACCESSIBILITY_PROMPTED.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let _ = prompt_accessibility_trust();
        }

        // SAFETY: `ctx` stays pinned on the heap for the entire lifetime of `CFRunLoopRun`.
        unsafe {
            let tap = CGEventTapCreate(
                K_CG_HID_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_DEFAULT,
                mask,
                tap_callback,
                ctx_ptr as *mut c_void,
            );
            if tap.is_null() {
                return Err("CGEventTapCreate failed (Accessibility/Input Monitoring permission required)".into());
            }
            ctx.tap = tap;

            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            if source.is_null() {
                CFRelease(tap);
                return Err("CFMachPortCreateRunLoopSource failed".into());
            }

            let rl = CFRunLoopGetCurrent();
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            CFRunLoopRun();

            CFRelease(source);
            CFRelease(tap);
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt, CreateWindowAux, EventMask, InputFocus, PropMode, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    static X11_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn x11_grab_controller_grabs_and_releases_keys_and_active_window_anchors() {
        let _x11_guard = X11_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let Ok((conn, screen_num)) = RustConnection::connect(None) else {
            return;
        };
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;

        // Create and map a test window positioned at (300, 200) of size 500x400.
        let win = conn.generate_id().unwrap();
        let aux = CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            300,
            200,
            500,
            400,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .unwrap();
        conn.map_window(win).unwrap();
        conn.set_input_focus(InputFocus::POINTER_ROOT, win, x11rb::CURRENT_TIME)
            .unwrap();

        // Set _NET_ACTIVE_WINDOW on root so caret::caret_anchor() can resolve it.
        let active_atom = conn
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        conn.change_property(
            PropMode::REPLACE,
            root,
            active_atom,
            AtomEnum::WINDOW,
            32,
            1,
            &win.to_ne_bytes(),
        )
        .unwrap();
        conn.flush().unwrap();

        // Verify GrabController grabs 3 candidates + nav keys and releases them cleanly.
        let grab = GrabController::new();
        assert!(!grab.is_key_suppressed(Key::Return));
        assert!(!grab.is_key_suppressed(Key::Num1));

        grab.set_active_candidates(3);
        {
            let st = grab.inner.lock().unwrap();
            assert_eq!(st.active_candidates, 3);
            assert!(
                st.grabbed_keycodes.len() >= 6,
                "expected Escape, Up, Down, and 1-3 grabbed, got {:?}",
                st.grabbed_keycodes
            );
        }
        assert!(grab.is_key_suppressed(Key::Return));
        assert!(grab.is_key_suppressed(Key::Escape));
        assert!(grab.is_key_suppressed(Key::UpArrow));
        assert!(grab.is_key_suppressed(Key::DownArrow));
        assert!(grab.is_key_suppressed(Key::Tab));
        assert!(grab.is_key_suppressed(Key::PageUp));
        assert!(grab.is_key_suppressed(Key::PageDown));
        assert!(grab.is_key_suppressed(Key::Num1));
        assert!(grab.is_key_suppressed(Key::Num2));
        assert!(grab.is_key_suppressed(Key::Num3));
        assert!(!grab.is_key_suppressed(Key::Num4));
        assert!(!grab.is_key_suppressed(Key::Num5));

        grab.release_all();
        {
            let st = grab.inner.lock().unwrap();
            assert_eq!(st.active_candidates, 0);
            assert!(st.grabbed_keycodes.is_empty());
            assert_eq!(st.verified_mask, 0);
        }
        assert!(!grab.is_key_suppressed(Key::Return));
        assert!(!grab.is_key_suppressed(Key::Tab));
        assert!(!grab.is_key_suppressed(Key::PageUp));
        assert!(!grab.is_key_suppressed(Key::PageDown));
        assert!(!grab.is_key_suppressed(Key::Num1));

        // Verify caret::caret_anchor() resolves the active X11 window bounds rather than (0, 0) pointer.
        let anchor = crate::caret::caret_anchor().expect("expected X11 active window anchor");
        assert!(
            anchor.x >= 300 && anchor.x <= 800 && anchor.y >= 200 && anchor.y <= 600,
            "expected anchor inside active window (300..800, 200..600), got {anchor:?}"
        );

        let _ = conn.destroy_window(win);
        let _ = conn.flush();
    }

    #[test]
    fn x11_grab_controller_reports_failed_grab_on_conflict_and_unavailable() {
        let _x11_guard = X11_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 1. Unavailable X11 state always reports false for all keys.
        let unavailable_grab = GrabController::new();
        {
            let mut st = unavailable_grab.inner.lock().unwrap();
            st.unavailable = true;
        }
        unavailable_grab.set_active_candidates(5);
        assert!(!unavailable_grab.is_key_suppressed(Key::Return));
        assert!(!unavailable_grab.is_key_suppressed(Key::Num1));
        assert!(!unavailable_grab.is_key_suppressed(Key::Escape));

        // 2. Real X11 BadAccess conflict: another client holds Return, so Return fails while
        //    non-conflicting keys (Num1..=Num3) succeed.
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let Ok((other_conn, screen_num)) = RustConnection::connect(None) else {
            return;
        };
        let root = other_conn.setup().roots[screen_num].root;
        let min_kc = other_conn.setup().min_keycode;
        let max_kc = other_conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let Ok(reply) = other_conn
            .get_keyboard_mapping(min_kc, count)
            .ok()
            .and_then(|c| c.reply().ok())
            .ok_or(())
        else {
            return;
        };
        let per = reply.keysyms_per_keycode as usize;
        let return_kc = reply
            .keysyms
            .chunks(per)
            .enumerate()
            .find_map(|(idx, chunk)| {
                if chunk.contains(&0xff0d) {
                    Some(min_kc.saturating_add(idx as u8))
                } else {
                    None
                }
            });
        let Some(return_kc) = return_kc else {
            return;
        };

        // Hold a conflicting grab on Return (bare mask) from the second X11 client.
        other_conn
            .grab_key(
                false,
                root,
                x11rb::protocol::xproto::ModMask::from(0u16),
                return_kc,
                x11rb::protocol::xproto::GrabMode::ASYNC,
                x11rb::protocol::xproto::GrabMode::ASYNC,
            )
            .unwrap()
            .check()
            .unwrap();

        let grab = GrabController::new();
        grab.set_active_candidates(3);
        assert!(
            !grab.is_key_suppressed(Key::Return),
            "Return must be reported unsuppressed when another X11 client holds the grab"
        );
        assert!(grab.is_key_suppressed(Key::Num1));
        assert!(grab.is_key_suppressed(Key::Num2));
        assert!(grab.is_key_suppressed(Key::Num3));
        assert!(!grab.is_key_suppressed(Key::Num4));

        grab.release_all();
        let _ = other_conn.ungrab_key(return_kc, root, x11rb::protocol::xproto::ModMask::ANY);
        let _ = other_conn.flush();
    }
}
