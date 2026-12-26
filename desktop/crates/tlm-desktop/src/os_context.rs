//! Focused application and OS password-field / Secure Input detection.
//!
//! - macOS: Carbon `IsSecureEventInputEnabled` + AppKit `NSWorkspace.frontmostApplication.bundleIdentifier`.
//! - Windows: Win32 foreground process name + `ES_PASSWORD` / `EM_GETPASSWORDCHAR` + UI Automation `CurrentIsPassword`.
//! - Linux: X11 `_NET_ACTIVE_WINDOW` + `WM_CLASS` via `x11rb`; degrades gracefully on Wayland.
//!
//! Results are queried on the background `tlm-focus-watch` thread using `FocusCache` and
//! shared in memory via `SharedFocusState`, so keystroke callbacks stay well under 2 ms.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[allow(dead_code)]
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_millis(120);

/// Snapshot of the currently focused OS application and password-input status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusContext {
    /// Normalized lowercase app identifier (bundle ID on macOS, exe name on Windows, WM_CLASS on Linux X11).
    pub app_id: Option<String>,
    /// Human-readable application name resolved from OS metadata or curated lookup.
    pub display_name: Option<String>,
    /// True when OS Secure Event Input or a password control is active.
    pub is_password_field: bool,
}

impl FocusContext {
    /// Returns a human-readable display name for the focused app, if an app is detected.
    pub fn app_display_name(&self) -> Option<String> {
        let app_id = self.app_id.as_deref()?;
        Some(crate::config::resolve_app_display_name(
            app_id,
            self.display_name.as_deref(),
        ))
    }
}

/// Normalizes an application identifier for case-insensitive matching and storage.
pub fn normalize_app_id(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Returns true if `app_id` refers to `tlm-desktop` itself (so clicking the tray won't pause self).
pub fn is_self_app(app_id: &str) -> bool {
    let norm = normalize_app_id(app_id);
    norm == "tlm-desktop" || norm == "tlm-desktop.exe" || norm.ends_with(".tlm-desktop")
}

/// Cached focus query helper to avoid repeated OS IPC calls on every keystroke.
pub struct FocusCache<F = fn(&mut PlatformState) -> FocusContext> {
    ttl: Duration,
    cached: Option<(Instant, FocusContext)>,
    platform: PlatformState,
    query_fn: F,
}

impl FocusCache<fn(&mut PlatformState) -> FocusContext> {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self::with_ttl(DEFAULT_CACHE_TTL)
    }

    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            cached: None,
            platform: PlatformState::default(),
            query_fn: query_platform_focus,
        }
    }
}

impl<F> FocusCache<F>
where
    F: FnMut(&mut PlatformState) -> FocusContext,
{
    #[cfg(test)]
    pub(crate) fn with_query(ttl: Duration, query_fn: F) -> Self {
        Self {
            ttl,
            cached: None,
            platform: PlatformState::default(),
            query_fn,
        }
    }

    /// Invalidates the cached focus snapshot so the next `get()` refreshes from the OS.
    pub fn invalidate(&mut self) {
        self.cached = None;
    }

    /// Returns the cached `FocusContext` if still fresh, otherwise refreshes from the OS.
    pub fn get(&mut self) -> FocusContext {
        let now = Instant::now();
        if let Some((at, ref ctx)) = self.cached {
            if now.saturating_duration_since(at) < self.ttl {
                return ctx.clone();
            }
        }
        let ctx = (self.query_fn)(&mut self.platform);
        self.cached = Some((now, ctx.clone()));
        ctx
    }
}

/// Thread-safe shared snapshot of the latest OS `FocusContext`, paired with a bounded
/// coalescing refresh channel (`capacity = 1`) to wake the background focus watcher
/// without blocking the OS key hook callback.
#[derive(Clone)]
pub struct SharedFocusState {
    current: Arc<RwLock<FocusContext>>,
    refresh_tx: SyncSender<()>,
}

impl SharedFocusState {
    /// Creates a new `SharedFocusState` initialized with `FocusContext::default()` and
    /// returns the paired refresh receiver for the background focus watcher.
    pub fn new() -> (Self, Receiver<()>) {
        Self::with_initial(FocusContext::default())
    }

    /// Creates a new `SharedFocusState` seeded with `initial` and returns the paired
    /// refresh receiver.
    pub fn with_initial(initial: FocusContext) -> (Self, Receiver<()>) {
        let (refresh_tx, refresh_rx) = mpsc::sync_channel(1);
        (
            Self {
                current: Arc::new(RwLock::new(initial)),
                refresh_tx,
            },
            refresh_rx,
        )
    }

    /// Returns a cloned snapshot of the latest `FocusContext` from memory without OS IPC.
    pub fn snapshot(&self) -> FocusContext {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces the cached `FocusContext` snapshot in memory.
    pub fn update(&self, focus: FocusContext) {
        let mut guard = self.current.write().unwrap_or_else(|e| e.into_inner());
        *guard = focus;
    }

    /// Signals the background focus watcher to refresh immediately.
    ///
    /// Never blocks: repeated signals coalesce into the single bounded slot, and
    /// disconnected channels during shutdown are ignored.
    pub fn request_refresh(&self) {
        let _ = self.refresh_tx.try_send(());
    }
}

/// One-shot focus query (used e.g. from the UI thread when toggling `Pause in Current App`).
pub fn query_focus_once() -> FocusContext {
    let mut state = PlatformState::default();
    query_platform_focus(&mut state)
}

/// Parses an X11 `WM_CLASS` property (`instance\0class\0`) into `(normalized_app_id, raw_class)`.
/// Prefers the class name when present, falling back to the instance name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_wm_class_with_raw(bytes: &[u8]) -> Option<(String, String)> {
    let parts: Vec<&str> = bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    // WM_CLASS is `<instance>\0<class>\0`; prefer `<class>` (second element) for stable matching.
    let chosen = parts.get(1).or_else(|| parts.first())?;
    let norm = normalize_app_id(chosen);
    if norm.is_empty() {
        None
    } else {
        Some((norm, (*chosen).to_string()))
    }
}

/// Parses an X11 `WM_CLASS` property (`instance\0class\0`) into a normalized app identifier.
#[cfg(test)]
pub(crate) fn parse_wm_class(bytes: &[u8]) -> Option<String> {
    parse_wm_class_with_raw(bytes).map(|(norm, _)| norm)
}

// ---------------------------------------------------------------------------
// macOS backend: Carbon IsSecureEventInputEnabled + AppKit NSWorkspace
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
#[derive(Default)]
pub struct PlatformState;

#[cfg(target_os = "macos")]
fn query_platform_focus(_state: &mut PlatformState) -> FocusContext {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn IsSecureEventInputEnabled() -> u8;
    }

    #[link(name = "AppKit", kind = "framework")]
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    // SAFETY: IsSecureEventInputEnabled is a thread-safe C function returning Boolean (u8).
    let is_password_field = unsafe { IsSecureEventInputEnabled() != 0 };

    let (app_id, native_name) = unsafe {
        let pool = objc_autoreleasePoolPush();
        let send0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());

        let mut bundle_result = None;
        let mut name_result = None;
        let cls = objc_getClass(b"NSWorkspace\0".as_ptr().cast());
        if !cls.is_null() {
            let sel_shared = sel_registerName(b"sharedWorkspace\0".as_ptr().cast());
            let ws = send0(cls, sel_shared);
            if !ws.is_null() {
                let sel_front = sel_registerName(b"frontmostApplication\0".as_ptr().cast());
                let app = send0(ws, sel_front);
                if !app.is_null() {
                    let sel_utf8 = sel_registerName(b"UTF8String\0".as_ptr().cast());

                    let sel_bundle = sel_registerName(b"bundleIdentifier\0".as_ptr().cast());
                    let ns_str = send0(app, sel_bundle);
                    if !ns_str.is_null() {
                        let c_ptr = send0(ns_str, sel_utf8) as *const c_char;
                        if !c_ptr.is_null() {
                            if let Ok(s) = CStr::from_ptr(c_ptr).to_str() {
                                let norm = normalize_app_id(s);
                                if !norm.is_empty() {
                                    bundle_result = Some(norm);
                                }
                            }
                        }
                    }

                    let sel_name = sel_registerName(b"localizedName\0".as_ptr().cast());
                    let ns_name = send0(app, sel_name);
                    if !ns_name.is_null() {
                        let c_ptr = send0(ns_name, sel_utf8) as *const c_char;
                        if !c_ptr.is_null() {
                            if let Ok(s) = CStr::from_ptr(c_ptr).to_str() {
                                let trimmed = s.trim();
                                if !trimmed.is_empty() {
                                    name_result = Some(trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
        objc_autoreleasePoolPop(pool);
        (bundle_result, name_result)
    };

    let display_name = app_id
        .as_deref()
        .map(|id| crate::config::resolve_app_display_name(id, native_name.as_deref()));

    FocusContext {
        app_id,
        display_name,
        is_password_field,
    }
}

// ---------------------------------------------------------------------------
// Windows backend: Win32 process name + ES_PASSWORD + UI Automation IsPassword
// ---------------------------------------------------------------------------
#[cfg(target_os = "windows")]
#[derive(Default)]
pub struct PlatformState {
    com_initialized: bool,
    uia: Option<windows::Win32::UI::Accessibility::IUIAutomation>,
}

#[cfg(target_os = "windows")]
fn query_platform_focus(state: &mut PlatformState) -> FocusContext {
    use std::path::Path;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowThreadProcessId,
        SendMessageTimeoutW, GUITHREADINFO, GWL_STYLE, SMTO_ABORTIFHUNG,
    };

    const ES_PASSWORD: u32 = 0x0020;
    const EM_GETPASSWORDCHAR: u32 = 0x00D2;

    let mut ctx = FocusContext::default();

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return ctx;
        }

        let mut pid: u32 = 0;
        let thread_id = GetWindowThreadProcessId(hwnd, Some(&mut pid));

        if pid != 0 {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                {
                    let full = String::from_utf16_lossy(&buf[..len as usize]);
                    if let Some(name) = Path::new(&full).file_name().and_then(|n| n.to_str()) {
                        let norm = normalize_app_id(name);
                        if !norm.is_empty() {
                            ctx.display_name =
                                Some(crate::config::resolve_app_display_name(&norm, None));
                            ctx.app_id = Some(norm);
                        }
                    }
                }
                let _ = CloseHandle(handle);
            }
        }

        // 1. Classic Win32 edit control password detection (ES_PASSWORD / EM_GETPASSWORDCHAR).
        if thread_id != 0 {
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(thread_id, &mut gui).is_ok() && !gui.hwndFocus.is_invalid() {
                let style = GetWindowLongW(gui.hwndFocus, GWL_STYLE) as u32;
                if (style & ES_PASSWORD) != 0 {
                    ctx.is_password_field = true;
                } else {
                    let mut pwd_char: usize = 0;
                    let res = SendMessageTimeoutW(
                        gui.hwndFocus,
                        EM_GETPASSWORDCHAR,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG,
                        50,
                        Some(&mut pwd_char),
                    );
                    if res.0 != 0 && pwd_char != 0 {
                        ctx.is_password_field = true;
                    }
                }
            }
        }

        // 2. Modern WinUI / Electron / browser / WPF password detection via UI Automation.
        if !ctx.is_password_field {
            if !state.com_initialized {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                state.com_initialized = true;
            }
            if state.uia.is_none() {
                state.uia =
                    CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                        .ok();
            }
            if let Some(ref uia) = state.uia {
                if let Ok(el) = uia.GetFocusedElement() {
                    if let Ok(is_pwd) = el.CurrentIsPassword() {
                        if is_pwd.as_bool() {
                            ctx.is_password_field = true;
                        }
                    }
                }
            }
        }
    }

    ctx
}

// ---------------------------------------------------------------------------
// Linux backend: X11 _NET_ACTIVE_WINDOW + WM_CLASS via x11rb (Wayland-safe)
// ---------------------------------------------------------------------------
#[cfg(target_os = "linux")]
struct X11Conn {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
    atom_active_window: u32,
    atom_wm_class: u32,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct PlatformState {
    x11: Option<X11Conn>,
    x11_unavailable: bool,
}

#[cfg(target_os = "linux")]
impl PlatformState {
    fn connect_x11(&mut self) -> Option<&X11Conn> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

        if self.x11.is_some() {
            return self.x11.as_ref();
        }
        if self.x11_unavailable {
            return None;
        }
        // Degrade gracefully on pure Wayland sessions without an X11 display.
        if std::env::var_os("DISPLAY").is_none() {
            self.x11_unavailable = true;
            return None;
        }
        let Ok((conn, screen_num)) = x11rb::rust_connection::RustConnection::connect(None) else {
            self.x11_unavailable = true;
            return None;
        };
        let Some(screen) = conn.setup().roots.get(screen_num) else {
            self.x11_unavailable = true;
            return None;
        };
        let root = screen.root;
        let Ok(cookie) = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW") else {
            self.x11_unavailable = true;
            return None;
        };
        let Ok(reply) = cookie.reply() else {
            self.x11_unavailable = true;
            return None;
        };
        self.x11 = Some(X11Conn {
            conn,
            root,
            atom_active_window: reply.atom,
            atom_wm_class: u32::from(AtomEnum::WM_CLASS),
        });
        self.x11.as_ref()
    }
}

#[cfg(target_os = "linux")]
fn query_platform_focus(state: &mut PlatformState) -> FocusContext {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    let Some(x11) = state.connect_x11() else {
        return FocusContext::default();
    };

    let active_win = match x11
        .conn
        .get_property(false, x11.root, x11.atom_active_window, AtomEnum::WINDOW, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
    {
        Some(reply) if reply.value.len() >= 4 => {
            u32::from_ne_bytes([reply.value[0], reply.value[1], reply.value[2], reply.value[3]])
        }
        _ => return FocusContext::default(),
    };

    if active_win == 0 {
        return FocusContext::default();
    }

    let (app_id, display_name) = match x11
        .conn
        .get_property(false, active_win, x11.atom_wm_class, AtomEnum::STRING, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|reply| parse_wm_class_with_raw(&reply.value))
    {
        Some((norm, raw)) => {
            let friendly = crate::config::resolve_app_display_name(&norm, Some(&raw));
            (Some(norm), Some(friendly))
        }
        None => (None, None),
    };

    FocusContext {
        app_id,
        display_name,
        is_password_field: false,
    }
}

// ---------------------------------------------------------------------------
// Fallback for other OS targets
// ---------------------------------------------------------------------------
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
#[derive(Default)]
pub struct PlatformState;

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn query_platform_focus(_state: &mut PlatformState) -> FocusContext {
    FocusContext::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn parse_wm_class_extracts_class_then_instance() {
        assert_eq!(
            parse_wm_class(b"gnome-terminal-server\0Gnome-terminal\0"),
            Some("gnome-terminal".into())
        );
        assert_eq!(parse_wm_class(b"code\0Code\0"), Some("code".into()));
        assert_eq!(parse_wm_class(b"kitty\0"), Some("kitty".into()));
        assert_eq!(parse_wm_class(b"\0\0"), None);
        assert_eq!(parse_wm_class(b""), None);
    }

    #[test]
    fn focus_cache_respects_ttl_and_invalidation() {
        let calls = Rc::new(Cell::new(0usize));
        let calls_ref = calls.clone();
        let mut cache = FocusCache::with_query(Duration::from_millis(80), move |_| {
            let n = calls_ref.get() + 1;
            calls_ref.set(n);
            FocusContext {
                app_id: Some(format!("app-{n}")),
                display_name: None,
                is_password_field: false,
            }
        });

        let a = cache.get();
        let b = cache.get();
        assert_eq!(a.app_id.as_deref(), Some("app-1"));
        assert_eq!(b.app_id.as_deref(), Some("app-1"));
        assert_eq!(calls.get(), 1);

        cache.invalidate();
        let c = cache.get();
        assert_eq!(c.app_id.as_deref(), Some("app-2"));
        assert_eq!(calls.get(), 2);

        std::thread::sleep(Duration::from_millis(90));
        let d = cache.get();
        assert_eq!(d.app_id.as_deref(), Some("app-3"));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn is_self_app_matches_tlm_desktop_variants() {
        assert!(is_self_app("tlm-desktop"));
        assert!(is_self_app("TLM-Desktop.exe"));
        assert!(is_self_app("com.nikithamal.tlm-desktop"));
        assert!(!is_self_app("code"));
        assert!(!is_self_app("com.apple.Terminal"));
    }

    #[test]
    fn focus_context_resolves_friendly_display_name() {
        let cursor = FocusContext {
            app_id: Some("com.todesktop.230313mzl4w4u92".into()),
            display_name: None,
            is_password_field: false,
        };
        assert_eq!(cursor.app_display_name().as_deref(), Some("Cursor"));

        let custom = FocusContext {
            app_id: Some("com.example.notes".into()),
            display_name: Some("Notes".into()),
            is_password_field: false,
        };
        assert_eq!(custom.app_display_name().as_deref(), Some("Notes"));

        let empty = FocusContext::default();
        assert_eq!(empty.app_display_name(), None);
    }

    #[test]
    fn shared_focus_state_snapshot_update_and_coalesced_refresh() {
        let (shared, rx) = SharedFocusState::new();
        assert_eq!(shared.snapshot(), FocusContext::default());

        let updated = FocusContext {
            app_id: Some("slack".into()),
            display_name: Some("Slack".into()),
            is_password_field: true,
        };
        shared.update(updated.clone());
        assert_eq!(shared.snapshot(), updated);

        // Multiple rapid refresh requests must not block and must coalesce to 1 signal.
        for _ in 0..16 {
            shared.request_refresh();
        }
        assert_eq!(rx.try_recv(), Ok(()));
        assert!(rx.try_recv().is_err());

        // Dropping the receiver must not panic or block subsequent refresh requests.
        drop(rx);
        shared.request_refresh();
    }
}
