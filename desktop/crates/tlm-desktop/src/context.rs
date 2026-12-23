//! Platform focus, active window identity, and secure/password field detection.
//!
//! - macOS: `IsSecureEventInputEnabled()` (Carbon) + `AXSecureTextField` role/subrole (ApplicationServices)
//!   + focused app/window ID via Accessibility and `proc_pidpath`.
//! - Windows: `GetForegroundWindow`, `QueryFullProcessImageNameW`, and UI Automation
//!   `UIA_IsPasswordPropertyId` (`IUIAutomationElement::CurrentIsPassword`).
//! - Linux (X11): `_NET_ACTIVE_WINDOW`, `WM_CLASS`, and `_NET_WM_PID` via `x11rb`.

use std::time::{Duration, Instant};

/// Short-lived cache TTL so hook callbacks stay well within the <5 ms latency budget.
const CACHE_TTL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FocusContext {
    /// Opaque active window identifier (X11 Window, Windows HWND, macOS pid+window hash).
    /// Zero when unavailable.
    pub window_id: u64,
    /// Human-readable active application name for tray menu display (e.g. "Alacritty", "Code").
    pub app_name: Option<String>,
    /// Normalized lowercase identifiers for exclusion matching (e.g. WM_CLASS res_name & res_class).
    pub app_ids: Vec<String>,
    /// True when the OS reports a secure/password input field is focused.
    pub is_secure: bool,
}

impl FocusContext {
    /// Returns true if any identifier of the active application matches `excluded`.
    pub fn matches_excluded(&self, excluded: &[String]) -> bool {
        if excluded.is_empty() {
            return false;
        }
        let mut candidates: Vec<String> = self.app_ids.iter().map(|s| normalize_app_name(s)).collect();
        if let Some(name) = &self.app_name {
            let norm = normalize_app_name(name);
            if !norm.is_empty() && !candidates.contains(&norm) {
                candidates.push(norm);
            }
        }
        for cand in &candidates {
            if cand.is_empty() {
                continue;
            }
            let last_segment = cand.rsplit('.').next().unwrap_or(cand.as_str());
            for ex in excluded {
                let norm_ex = normalize_app_name(ex);
                if norm_ex.is_empty() {
                    continue;
                }
                if cand == &norm_ex || last_segment == norm_ex {
                    return true;
                }
            }
        }
        false
    }
}

/// Normalizes an application name or executable stem for case-insensitive matching.
pub fn normalize_app_name(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let trimmed = trimmed.strip_suffix(".exe").unwrap_or(&trimmed);
    let trimmed = trimmed.strip_suffix(".app").unwrap_or(trimmed);
    trimmed.trim().to_string()
}

/// Returns true when it is safe to inject synthetic Backspaces and Devanagari text.
pub fn can_inject(ctx: &FocusContext, expected_window_id: u64, excluded: &[String]) -> bool {
    if ctx.is_secure || ctx.matches_excluded(excluded) {
        return false;
    }
    if expected_window_id != 0 && ctx.window_id != 0 && ctx.window_id != expected_window_id {
        return false;
    }
    true
}

/// Trait abstracting OS focus/security queries for unit testing.
pub trait ContextProvider {
    fn query(&mut self) -> FocusContext;

    /// Fast-path secure-input check that can run on every keystroke (<1 ms).
    fn is_secure_fast(&mut self) -> bool {
        false
    }
}

/// Short-lived cache around a `ContextProvider`, invalidated on clicks and window shifts.
pub struct CachedContext<P: ContextProvider> {
    provider: P,
    ttl: Duration,
    cached: Option<(Instant, FocusContext)>,
}

impl<P: ContextProvider> CachedContext<P> {
    pub fn new(provider: P) -> Self {
        Self::with_ttl(provider, CACHE_TTL)
    }

    pub fn with_ttl(provider: P, ttl: Duration) -> Self {
        Self { provider, ttl, cached: None }
    }

    /// Invalidates the cached focus snapshot so the next `get()` queries the OS fresh.
    pub fn invalidate(&mut self) {
        self.cached = None;
    }

    /// Returns the cached focus context if still fresh, otherwise queries the provider.
    pub fn get(&mut self) -> FocusContext {
        if let Some((at, ref ctx)) = self.cached {
            if at.elapsed() < self.ttl {
                let mut out = ctx.clone();
                if !out.is_secure && self.provider.is_secure_fast() {
                    out.is_secure = true;
                }
                return out;
            }
        }
        self.query_fresh()
    }

    /// Bypasses the cache, queries the provider immediately, and updates the cache.
    pub fn query_fresh(&mut self) -> FocusContext {
        let ctx = self.provider.query();
        self.cached = Some((Instant::now(), ctx.clone()));
        ctx
    }
}

/// Native platform focus and secure-input provider.
pub struct SystemContextProvider {
    #[cfg(target_os = "linux")]
    x11: Option<linux::X11State>,
    #[cfg(target_os = "windows")]
    win: windows_impl::WinState,
}

impl SystemContextProvider {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            x11: linux::X11State::connect(),
            #[cfg(target_os = "windows")]
            win: windows_impl::WinState::new(),
        }
    }
}

impl Default for SystemContextProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextProvider for SystemContextProvider {
    fn query(&mut self) -> FocusContext {
        #[cfg(target_os = "linux")]
        {
            if self.x11.is_none() {
                self.x11 = linux::X11State::connect();
            }
            if let Some(ref x11) = self.x11 {
                return x11.query();
            }
            FocusContext::default()
        }
        #[cfg(target_os = "macos")]
        {
            macos::query()
        }
        #[cfg(target_os = "windows")]
        {
            self.win.query()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            FocusContext::default()
        }
    }

    fn is_secure_fast(&mut self) -> bool {
        #[cfg(target_os = "macos")]
        {
            macos::is_secure_event_input_enabled()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Linux (X11) implementation using x11rb
// ---------------------------------------------------------------------------
#[cfg(target_os = "linux")]
mod linux {
    use super::{normalize_app_name, FocusContext};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
    use x11rb::rust_connection::RustConnection;

    pub struct X11State {
        conn: RustConnection,
        root: Window,
        atom_active_window: Atom,
        atom_wm_pid: Atom,
    }

    impl X11State {
        pub fn connect() -> Option<Self> {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen_num)?.root;
            let atom_active_window = conn
                .intern_atom(false, b"_NET_ACTIVE_WINDOW")
                .ok()?
                .reply()
                .ok()?
                .atom;
            let atom_wm_pid = conn
                .intern_atom(false, b"_NET_WM_PID")
                .ok()?
                .reply()
                .ok()?
                .atom;
            Some(Self { conn, root, atom_active_window, atom_wm_pid })
        }

        pub fn query(&self) -> FocusContext {
            let win = self.active_window().unwrap_or(0);
            if win == 0 {
                return FocusContext::default();
            }
            let (app_name, mut app_ids) = self.wm_class(win);
            if let Some(comm) = self.pid_comm(win) {
                let norm = normalize_app_name(&comm);
                if !norm.is_empty() && !app_ids.contains(&norm) {
                    app_ids.push(norm);
                }
            }
            let app_name = app_name.or_else(|| app_ids.first().cloned());
            FocusContext {
                window_id: win as u64,
                app_name,
                app_ids,
                is_secure: false,
            }
        }

        fn active_window(&self) -> Option<Window> {
            if let Ok(cookie) = self.conn.get_property(
                false,
                self.root,
                self.atom_active_window,
                AtomEnum::WINDOW,
                0,
                1,
            ) {
                if let Ok(reply) = cookie.reply() {
                    if let Some(mut vals) = reply.value32() {
                        if let Some(w) = vals.next() {
                            if w != 0 {
                                return Some(w);
                            }
                        }
                    }
                }
            }
            // Fallback to XGetInputFocus when the WM does not set _NET_ACTIVE_WINDOW.
            self.conn
                .get_input_focus()
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.focus)
                .filter(|&w| w != 0 && w != 1)
        }

        fn wm_class(&self, win: Window) -> (Option<String>, Vec<String>) {
            let mut ids = Vec::new();
            let mut display = None;
            if let Ok(cookie) = self.conn.get_property(
                false,
                win,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                0,
                256,
            ) {
                if let Ok(reply) = cookie.reply() {
                    let parts: Vec<&str> = reply
                        .value
                        .split(|&b| b == 0)
                        .filter_map(|s| std::str::from_utf8(s).ok())
                        .filter(|s| !s.is_empty())
                        .collect();
                    // WM_CLASS contains [instance_name, class_name]. Prefer class_name for display.
                    if let Some(&class_name) = parts.get(1).or_else(|| parts.first()) {
                        display = Some(class_name.to_string());
                    }
                    for part in parts {
                        let norm = normalize_app_name(part);
                        if !norm.is_empty() && !ids.contains(&norm) {
                            ids.push(norm);
                        }
                    }
                }
            }
            (display, ids)
        }

        fn pid_comm(&self, win: Window) -> Option<String> {
            let reply = self
                .conn
                .get_property(false, win, self.atom_wm_pid, AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            let pid = reply.value32()?.next()?;
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            let trimmed = comm.trim();
            if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
        }
    }
}

// ---------------------------------------------------------------------------
// macOS implementation: Carbon IsSecureEventInputEnabled + AXUIElement
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod macos {
    use super::{normalize_app_name, FocusContext};
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type AXError = i32;
    const K_AX_ERROR_SUCCESS: AXError = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn IsSecureEventInputEnabled() -> u8;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AXError;
        fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFHash(cf: CFTypeRef) -> usize;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFStringCreateWithCString(
            alloc: CFTypeRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
    }

    extern "C" {
        fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
    }

    struct CfGuard(CFTypeRef);
    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(s: &str) -> Option<CfGuard> {
        let c = CString::new(s).ok()?;
        let r = unsafe { CFStringCreateWithCString(ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8) };
        if r.is_null() { None } else { Some(CfGuard(r)) }
    }

    fn copy_attr(elem: AXUIElementRef, attr: &str) -> Option<CfGuard> {
        let key = cf_string(attr)?;
        let mut val: CFTypeRef = ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(elem, key.0, &mut val) };
        if err == K_AX_ERROR_SUCCESS && !val.is_null() {
            Some(CfGuard(val))
        } else {
            None
        }
    }

    fn cf_to_string(cf: CFTypeRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        unsafe {
            if CFGetTypeID(cf) != CFStringGetTypeID() {
                return None;
            }
            let mut buf = [0u8; 512];
            if CFStringGetCString(
                cf,
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
            ) != 0
            {
                let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
                return cstr.to_str().ok().map(|s| s.to_string());
            }
        }
        None
    }

    pub fn is_secure_event_input_enabled() -> bool {
        unsafe { IsSecureEventInputEnabled() != 0 }
    }

    pub fn query() -> FocusContext {
        let mut is_secure = is_secure_event_input_enabled();
        let mut window_id = 0u64;
        let mut app_name: Option<String> = None;
        let mut app_ids: Vec<String> = Vec::new();

        let sys_raw = unsafe { AXUIElementCreateSystemWide() };
        if sys_raw.is_null() {
            return FocusContext { window_id, app_name, app_ids, is_secure };
        }
        let sys = CfGuard(sys_raw);

        // Check focused UI element for AXSecureTextField (both role and subrole).
        if !is_secure {
            if let Some(focused) = copy_attr(sys.0, "AXFocusedUIElement") {
                for attr in ["AXSubrole", "AXRole"] {
                    if let Some(val) = copy_attr(focused.0, attr) {
                        if let Some(s) = cf_to_string(val.0) {
                            if s == "AXSecureTextField" {
                                is_secure = true;
                                break;
                            }
                        }
                    }
                }
            }
        }

        // Focused application & window identity.
        if let Some(app) = copy_attr(sys.0, "AXFocusedApplication") {
            let mut pid: i32 = 0;
            if unsafe { AXUIElementGetPid(app.0, &mut pid) } == K_AX_ERROR_SUCCESS && pid > 0 {
                let win_hash = copy_attr(app.0, "AXFocusedWindow")
                    .map(|w| unsafe { CFHash(w.0) as u32 })
                    .unwrap_or(0);
                window_id = ((pid as u64) << 32) | (win_hash as u64);

                let mut path_buf = [0u8; 4096];
                let len = unsafe {
                    proc_pidpath(pid, path_buf.as_mut_ptr() as *mut c_void, path_buf.len() as u32)
                };
                if len > 0 {
                    if let Ok(path_str) = std::str::from_utf8(&path_buf[..len as usize]) {
                        let p = Path::new(path_str);
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            let norm = normalize_app_name(stem);
                            if !norm.is_empty() && !app_ids.contains(&norm) {
                                app_ids.push(norm);
                            }
                        }
                        // Extract `.app` bundle name if running inside a macOS app bundle.
                        for comp in p.components() {
                            if let Some(s) = comp.as_os_str().to_str() {
                                if let Some(bundle) = s.strip_suffix(".app") {
                                    app_name = Some(bundle.to_string());
                                    let norm = normalize_app_name(bundle);
                                    if !norm.is_empty() && !app_ids.contains(&norm) {
                                        app_ids.push(norm);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(title_val) = copy_attr(app.0, "AXTitle") {
                if let Some(title) = cf_to_string(title_val.0) {
                    if !title.is_empty() {
                        let norm = normalize_app_name(&title);
                        if !norm.is_empty() && !app_ids.contains(&norm) {
                            app_ids.push(norm);
                        }
                        if app_name.is_none() {
                            app_name = Some(title);
                        }
                    }
                }
            }
        }

        FocusContext { window_id, app_name, app_ids, is_secure }
    }
}

// ---------------------------------------------------------------------------
// Windows implementation: GetForegroundWindow + UI Automation UIA_IsPasswordPropertyId
// ---------------------------------------------------------------------------
#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{normalize_app_name, FocusContext};
    use std::path::Path;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, UIA_IsPasswordPropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    pub struct WinState {
        uia: Option<IUIAutomation>,
        com_attempted: bool,
    }

    impl WinState {
        pub fn new() -> Self {
            Self { uia: None, com_attempted: false }
        }

        fn ensure_uia(&mut self) -> Option<&IUIAutomation> {
            if !self.com_attempted {
                self.com_attempted = true;
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    self.uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
                }
            }
            self.uia.as_ref()
        }

        pub fn query(&mut self) -> FocusContext {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd.is_invalid() {
                return FocusContext::default();
            }
            let window_id = hwnd.0 as usize as u64;
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }

            let mut app_name = None;
            let mut app_ids = Vec::new();
            if pid != 0 {
                if let Some(stem) = process_stem(pid) {
                    let norm = normalize_app_name(&stem);
                    if !norm.is_empty() {
                        app_ids.push(norm);
                    }
                    app_name = Some(stem);
                }
            }

            // Query UI Automation focused element for UIA_IsPasswordPropertyId (CurrentIsPassword).
            let _ = UIA_IsPasswordPropertyId;
            let is_secure = self
                .ensure_uia()
                .and_then(|uia| unsafe { uia.GetFocusedElement().ok() })
                .and_then(|elem| unsafe { elem.CurrentIsPassword().ok() })
                .map(|b| b.as_bool())
                .unwrap_or(false);

            FocusContext { window_id, app_name, app_ids, is_secure }
        }
    }

    fn process_stem(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let res = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            res.ok()?;
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            Path::new(&full)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    struct FakeProvider {
        calls: Rc<Cell<usize>>,
        ctx: FocusContext,
        fast_secure: bool,
    }

    impl ContextProvider for FakeProvider {
        fn query(&mut self) -> FocusContext {
            self.calls.set(self.calls.get() + 1);
            self.ctx.clone()
        }

        fn is_secure_fast(&mut self) -> bool {
            self.fast_secure
        }
    }

    #[test]
    fn matches_excluded_normalizes_extensions_case_and_bundle_ids() {
        let excluded = vec!["alacritty".into(), "1password".into(), "wezterm".into(), "code".into()];

        let ctx1 = FocusContext {
            window_id: 1,
            app_name: Some("Alacritty.exe".into()),
            app_ids: vec![],
            is_secure: false,
        };
        assert!(ctx1.matches_excluded(&excluded));

        let ctx2 = FocusContext {
            window_id: 2,
            app_name: Some("org.wezfurlong.wezterm".into()),
            app_ids: vec!["org.wezfurlong.wezterm".into()],
            is_secure: false,
        };
        assert!(ctx2.matches_excluded(&excluded));

        let ctx3 = FocusContext {
            window_id: 3,
            app_name: Some("1Password.app".into()),
            app_ids: vec![],
            is_secure: false,
        };
        assert!(ctx3.matches_excluded(&excluded));

        let ctx4 = FocusContext {
            window_id: 4,
            app_name: Some("Firefox".into()),
            app_ids: vec!["firefox".into()],
            is_secure: false,
        };
        assert!(!ctx4.matches_excluded(&excluded));
    }

    #[test]
    fn cached_context_reuses_within_ttl_and_invalidates_immediately() {
        let calls = Rc::new(Cell::new(0));
        let provider = FakeProvider {
            calls: calls.clone(),
            ctx: FocusContext {
                window_id: 42,
                app_name: Some("Slack".into()),
                app_ids: vec!["slack".into()],
                is_secure: false,
            },
            fast_secure: false,
        };
        let mut cache = CachedContext::with_ttl(provider, Duration::from_secs(5));
        assert_eq!(cache.get().window_id, 42);
        assert_eq!(cache.get().window_id, 42);
        assert_eq!(calls.get(), 1);

        cache.invalidate();
        assert_eq!(cache.get().window_id, 42);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn can_inject_blocks_secure_excluded_and_window_mismatch() {
        let excluded = vec!["alacritty".into()];
        let ok = FocusContext {
            window_id: 100,
            app_name: Some("Firefox".into()),
            app_ids: vec!["firefox".into()],
            is_secure: false,
        };
        assert!(can_inject(&ok, 100, &excluded));
        assert!(!can_inject(&ok, 200, &excluded));

        let secure = FocusContext { is_secure: true, ..ok.clone() };
        assert!(!can_inject(&secure, 100, &excluded));

        let term = FocusContext {
            window_id: 100,
            app_name: Some("Alacritty".into()),
            app_ids: vec!["alacritty".into()],
            is_secure: false,
        };
        assert!(!can_inject(&term, 100, &excluded));
    }
}
