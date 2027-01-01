//! Queries active text caret screen coordinates and target monitor work-area bounds
//! across Windows, macOS, and Linux, with active-window and pointer fallbacks.
//!
//! Slow remote-app IPC (Linux AT-SPI2 / X11, macOS Accessibility AX, Win32 foreground caret)
//! runs on a dedicated background watcher thread (`tlm-caret-watch`) using persistent platform
//! handles (`PlatformCaretBackend`) and publishes snapshots into `SharedCaretState`, so
//! `CandidatePopup::show` never blocks the UI thread on remote IPC.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretAnchor {
    pub x: i32,
    pub y: i32,
    pub line_height: i32,
}

/// Raw caret geometry produced by the background caret watcher thread.
///
/// On Linux, AT-SPI2 and X11 return physical screen pixels; converting them to logical
/// GTK/GDK coordinates is deferred to `RawCaretAnchor::resolve` on the UI thread so the
/// background thread never touches non-thread-safe GTK/GDK APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawCaretAnchor {
    /// Already in the platform's popup coordinate space (Windows physical px, macOS logical pt).
    #[cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
    Logical(CaretAnchor),
    /// Linux AT-SPI2 text character extents in physical screen pixels.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    PhysicalCaret { x: i32, y: i32, height: i32 },
    /// Linux AT-SPI2 focused component bounding box in physical screen pixels.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    PhysicalComponent { x: i32, y: i32, height: i32 },
    /// Linux X11 `_NET_ACTIVE_WINDOW` screen geometry in physical screen pixels.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    PhysicalWindow { x: i32, y: i32, height: i32 },
}

impl RawCaretAnchor {
    /// Resolves raw coordinates into a logical/platform-native `CaretAnchor`.
    /// Must be called on the UI thread on Linux (where it queries GDK monitor scale).
    pub fn resolve(self) -> CaretAnchor {
        match self {
            RawCaretAnchor::Logical(anchor) => anchor,
            RawCaretAnchor::PhysicalCaret { x, y, height } => {
                let sf = platform_scale_for_physical_point(x, y);
                Self::resolve_caret_with_scale(x, y, height, sf)
            }
            RawCaretAnchor::PhysicalComponent { x, y, height } => {
                let sf = platform_scale_for_physical_point(x, y);
                Self::resolve_component_with_scale(x, y, height, sf)
            }
            RawCaretAnchor::PhysicalWindow { x, y, height } => {
                let sf = platform_scale_for_physical_point(x, y);
                Self::resolve_window_with_scale(x, y, height, sf)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn resolve_with_scale(self, sf: i32) -> CaretAnchor {
        let sf = sf.max(1);
        match self {
            RawCaretAnchor::Logical(anchor) => anchor,
            RawCaretAnchor::PhysicalCaret { x, y, height } => {
                Self::resolve_caret_with_scale(x, y, height, sf)
            }
            RawCaretAnchor::PhysicalComponent { x, y, height } => {
                Self::resolve_component_with_scale(x, y, height, sf)
            }
            RawCaretAnchor::PhysicalWindow { x, y, height } => {
                Self::resolve_window_with_scale(x, y, height, sf)
            }
        }
    }

    fn resolve_caret_with_scale(x: i32, y: i32, height: i32, sf: i32) -> CaretAnchor {
        let sf = sf.max(1);
        let lh = (height / sf).max(18);
        CaretAnchor {
            x: x / sf,
            y: (y + height) / sf + 4,
            line_height: lh,
        }
    }

    fn resolve_component_with_scale(x: i32, y: i32, height: i32, sf: i32) -> CaretAnchor {
        let sf = sf.max(1);
        CaretAnchor {
            x: x / sf + 8,
            y: y / sf + (height / sf).min(40) + 4,
            line_height: 22,
        }
    }

    fn resolve_window_with_scale(x: i32, y: i32, height: i32, sf: i32) -> CaretAnchor {
        let sf = sf.max(1);
        let win_x = x / sf;
        let win_y = y / sf;
        let win_h = height / sf;
        CaretAnchor {
            x: win_x + 32,
            y: (win_y + win_h - 96).max(win_y + 48),
            line_height: 22,
        }
    }
}

fn platform_scale_for_physical_point(phys_x: i32, phys_y: i32) -> i32 {
    #[cfg(target_os = "linux")]
    {
        linux_impl::gdk_scale_for_physical_point(phys_x, phys_y)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (phys_x, phys_y);
        1
    }
}

/// Snapshot of the cached caret position read from memory without blocking on OS IPC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaretSnapshot {
    /// Last known raw anchor from the background watcher (`None` if invalidated or never queried).
    pub raw: Option<RawCaretAnchor>,
    /// True when the latest requested refresh has already completed (no newer invalidation or
    /// preedit-start refresh is still in flight).
    pub fresh: bool,
    /// Monotonic counter bumped whenever the background watcher publishes a result.
    pub revision: u64,
}

#[derive(Default)]
struct CaretInner {
    raw: Option<RawCaretAnchor>,
    requested_gen: u64,
    completed_gen: u64,
    hard_epoch: u64,
    revision: u64,
}

/// Thread-safe shared caret anchor cache paired with a bounded coalescing refresh channel
/// (`capacity = 1`) so keystroke hooks and `CandidatePopup::show` never block on OS IPC.
#[derive(Clone)]
pub struct SharedCaretState {
    inner: Arc<RwLock<CaretInner>>,
    refresh_tx: SyncSender<()>,
}

impl SharedCaretState {
    pub fn new() -> (Self, Receiver<()>) {
        let (refresh_tx, refresh_rx) = mpsc::sync_channel(1);
        (
            Self {
                inner: Arc::new(RwLock::new(CaretInner::default())),
                refresh_tx,
            },
            refresh_rx,
        )
    }

    /// Reads the latest cached caret snapshot from memory without performing any OS IPC.
    pub fn snapshot(&self) -> CaretSnapshot {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        CaretSnapshot {
            raw: guard.raw,
            fresh: guard.completed_gen == guard.requested_gen && guard.revision > 0,
            revision: guard.revision,
        }
    }

    /// Soft-invalidates freshness while keeping the last anchor as a provisional fallback for the
    /// same window, and wakes the background caret watcher to fetch a fresh position.
    ///
    /// Never blocks: repeated calls coalesce into the single bounded channel slot.
    pub fn request_refresh(&self) {
        {
            let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
            guard.requested_gen = guard.requested_gen.wrapping_add(1);
        }
        let _ = self.refresh_tx.try_send(());
    }

    /// Ensures a background refresh is queued if the current snapshot is not already fresh.
    /// Never blocks and avoids bumping `requested_gen` redundantly if a refresh is already pending.
    pub fn ensure_refresh_in_flight(&self) {
        let need_wake = {
            let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
            if guard.completed_gen == guard.requested_gen {
                if guard.revision == 0 || guard.raw.is_none() {
                    guard.requested_gen = guard.requested_gen.wrapping_add(1);
                    true
                } else {
                    false
                }
            } else {
                true
            }
        };
        if need_wake {
            let _ = self.refresh_tx.try_send(());
        }
    }

    /// Marks the cached anchor stale without waking the background watcher (used when a preedit
    /// session ends so the next session will refresh while retaining a provisional fallback).
    pub fn mark_stale(&self) {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if guard.completed_gen == guard.requested_gen {
            guard.requested_gen = guard.requested_gen.wrapping_add(1);
        }
    }

    /// Hard invalidation on focus/window change or outside mouse click: clears the cached anchor
    /// completely and advances `hard_epoch` so any in-flight IPC from the previous window is
    /// discarded when it finishes.
    pub fn invalidate(&self) {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.raw = None;
        guard.hard_epoch = guard.hard_epoch.wrapping_add(1);
        guard.requested_gen = guard.requested_gen.wrapping_add(1);
    }

    /// Captures `(requested_gen, hard_epoch)` before starting a background OS caret query.
    fn begin_query(&self) -> (u64, u64) {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        (guard.requested_gen, guard.hard_epoch)
    }

    /// Publishes a completed background query result if no hard invalidation occurred in the
    /// meantime. Returns `true` if the snapshot was updated.
    pub(crate) fn publish(&self, query_gen: u64, query_epoch: u64, raw: Option<RawCaretAnchor>) -> bool {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if guard.hard_epoch != query_epoch {
            // Focus changed or user clicked elsewhere while IPC was in flight; discard stale result.
            return false;
        }
        guard.raw = raw;
        guard.completed_gen = query_gen;
        guard.revision = guard.revision.wrapping_add(1);
        true
    }
}

/// Runs the background caret watcher loop, coalescing refresh signals and executing all slow
/// platform caret IPC off the UI thread.
pub fn run_caret_watcher_loop<F>(
    shared_caret: SharedCaretState,
    refresh_rx: Receiver<()>,
    quitting: &AtomicBool,
    mut query_fn: F,
    mut on_updated: impl FnMut(),
) where
    F: FnMut() -> Option<RawCaretAnchor>,
{
    let poll_timeout = Duration::from_millis(250);
    while !quitting.load(Ordering::SeqCst) {
        match refresh_rx.recv_timeout(poll_timeout) {
            Ok(()) => {
                if quitting.load(Ordering::SeqCst) {
                    break;
                }
                let (query_gen, query_epoch) = shared_caret.begin_query();
                let raw = query_fn();
                if quitting.load(Ordering::SeqCst) {
                    break;
                }
                if shared_caret.publish(query_gen, query_epoch, raw) {
                    on_updated();
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Usable monitor work-area rectangle `(left, top, right, bottom)` in the platform's
/// popup coordinate space (physical pixels on Windows, logical points on macOS and Linux/GTK).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Target monitor work-area bounds and DPI scale factor for a given caret anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorMetrics {
    pub work_area: WorkArea,
    /// Scale factor relative to 96 DPI (e.g. 1.0 at 100%, 1.25 at 125%, 1.5 at 150%, 2.0 at 200%).
    pub scale_factor: f64,
}

/// Computes a screen position for a popup of size `(popup_w, popup_h)` near `anchor`,
/// clamping inside the monitor's `(left, top, right, bottom)` work area and flipping above
/// the caret line if placing below would clip past `work_area.bottom`.
pub fn clamp_to_work_area(
    anchor: CaretAnchor,
    popup_w: i32,
    popup_h: i32,
    work_area: WorkArea,
) -> (i32, i32) {
    let margin = 8;
    let min_x = work_area.left + margin;
    let max_x = (work_area.right - popup_w - margin).max(min_x);
    let x = anchor.x.clamp(min_x, max_x);

    let min_y = work_area.top + margin;
    let max_y = (work_area.bottom - popup_h - margin).max(min_y);
    let below_y = anchor.y;
    let y = if below_y + popup_h + margin <= work_area.bottom {
        below_y.clamp(min_y, max_y)
    } else {
        // Flip above the caret line
        let above_y = anchor.y - anchor.line_height - popup_h - 8;
        above_y.clamp(min_y, max_y)
    };
    (x, y)
}

/// Returns the work-area bounds and DPI scale factor for the monitor containing `anchor`.
pub fn monitor_metrics_for(anchor: CaretAnchor) -> Option<MonitorMetrics> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::monitor_metrics_for(anchor)
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::monitor_metrics_for(anchor)
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::monitor_metrics_for(anchor)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = anchor;
        None
    }
}

/// Fast, local, non-blocking fallback anchor (pointer position) safe to call on the UI thread
/// when no cached OS caret anchor is available yet. Never performs remote-app accessibility IPC.
pub fn fast_fallback_anchor() -> Option<CaretAnchor> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::fast_fallback_anchor()
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::fast_fallback_anchor()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::fast_fallback_anchor()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Persistent per-thread platform caret query backend owned by `tlm-caret-watch`.
#[cfg(target_os = "windows")]
pub type PlatformCaretBackend = windows_impl::PlatformCaretBackend;
#[cfg(target_os = "macos")]
pub type PlatformCaretBackend = macos_impl::PlatformCaretBackend;
#[cfg(target_os = "linux")]
pub type PlatformCaretBackend = linux_impl::PlatformCaretBackend;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
#[derive(Default)]
pub struct PlatformCaretBackend;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
impl PlatformCaretBackend {
    pub fn query_raw(&mut self) -> Option<RawCaretAnchor> {
        None
    }
}

/// Returns the best available screen anchor for the active caret, falling back to
/// the active window or pointer position when the app does not expose caret coordinates.
///
/// Note: Prefer `SharedCaretState` + `run_caret_watcher_loop` on UI paths so remote IPC
/// never blocks the event loop.
#[cfg_attr(not(test), allow(dead_code))]
pub fn caret_anchor() -> Option<CaretAnchor> {
    let mut backend = PlatformCaretBackend::default();
    backend
        .query_raw()
        .map(RawCaretAnchor::resolve)
        .or_else(fast_fallback_anchor)
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{CaretAnchor, MonitorMetrics, RawCaretAnchor, WorkArea};
    use crate::platform_ffi::windows::{HWND, RECT};
    use std::ffi::c_void;

    type HMONITOR = *mut c_void;
    type HMODULE = *mut c_void;
    type DWORD = u32;
    type BOOL = i32;
    type HRESULT = i32;

    const MONITOR_DEFAULTTONEAREST: DWORD = 2;
    const MDT_EFFECTIVE_DPI: i32 = 0;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MONITORINFO {
        cb_size: DWORD,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: DWORD,
    }

    #[repr(C)]
    struct GUITHREADINFO {
        cb_size: DWORD,
        flags: DWORD,
        hwnd_active: HWND,
        hwnd_focus: HWND,
        hwnd_capture: HWND,
        hwnd_menu_owner: HWND,
        hwnd_move_size: HWND,
        hwnd_caret: HWND,
        rc_caret: RECT,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, process_id: *mut DWORD) -> DWORD;
        fn GetGUIThreadInfo(id_thread: DWORD, lpgui: *mut GUITHREADINFO) -> BOOL;
        fn ClientToScreen(hwnd: HWND, lp_point: *mut POINT) -> BOOL;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> BOOL;
        fn GetCursorPos(lp_point: *mut POINT) -> BOOL;
        fn MonitorFromPoint(pt: POINT, dw_flags: DWORD) -> HMONITOR;
        fn GetMonitorInfoW(h_monitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> HMODULE;
        fn GetProcAddress(h_module: HMODULE, lp_proc_name: *const u8) -> *const c_void;
    }

    /// Queries the effective DPI scale factor for `hmon` via `shcore.dll!GetDpiForMonitor`,
    /// falling back to `1.0` if unavailable.
    unsafe fn scale_for_monitor(hmon: HMONITOR) -> f64 {
        type GetDpiForMonitorFn =
            unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> HRESULT;

        static FN_PTR: std::sync::OnceLock<Option<GetDpiForMonitorFn>> =
            std::sync::OnceLock::new();

        let func = *FN_PTR.get_or_init(|| {
            let module = LoadLibraryA(b"shcore.dll\0".as_ptr());
            if module.is_null() {
                return None;
            }
            let proc = GetProcAddress(module, b"GetDpiForMonitor\0".as_ptr());
            if proc.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*const c_void, GetDpiForMonitorFn>(proc))
            }
        });

        if let Some(get_dpi) = func {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            if get_dpi(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 && dpi_x >= 48 {
                return (dpi_x as f64 / 96.0).clamp(1.0, 4.0);
            }
        }
        1.0
    }

    unsafe fn scale_at_point(x: i32, y: i32) -> f64 {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            1.0
        } else {
            scale_for_monitor(hmon)
        }
    }

    pub fn monitor_metrics_for(anchor: CaretAnchor) -> Option<MonitorMetrics> {
        // SAFETY: All Win32 structs are properly initialized and sized.
        unsafe {
            let hmon = MonitorFromPoint(
                POINT { x: anchor.x, y: anchor.y },
                MONITOR_DEFAULTTONEAREST,
            );
            if hmon.is_null() {
                return None;
            }
            let mut info = MONITORINFO {
                cb_size: std::mem::size_of::<MONITORINFO>() as DWORD,
                rc_monitor: RECT::default(),
                rc_work: RECT::default(),
                dw_flags: 0,
            };
            if GetMonitorInfoW(hmon, &mut info) == 0 {
                return None;
            }
            let scale_factor = scale_for_monitor(hmon);
            Some(MonitorMetrics {
                work_area: WorkArea {
                    left: info.rc_work.left,
                    top: info.rc_work.top,
                    right: info.rc_work.right,
                    bottom: info.rc_work.bottom,
                },
                scale_factor,
            })
        }
    }

    #[derive(Default)]
    pub struct PlatformCaretBackend;

    impl PlatformCaretBackend {
        pub fn query_raw(&mut self) -> Option<RawCaretAnchor> {
            caret_anchor().map(RawCaretAnchor::Logical)
        }
    }

    pub fn fast_fallback_anchor() -> Option<CaretAnchor> {
        // SAFETY: `POINT` is POD and `GetCursorPos` writes into it.
        unsafe {
            let mut cur = POINT::default();
            if GetCursorPos(&mut cur) != 0 {
                let scale = scale_at_point(cur.x, cur.y);
                let dx = (12.0 * scale).round() as i32;
                let dy = (22.0 * scale).round() as i32;
                return Some(CaretAnchor {
                    x: cur.x + dx,
                    y: cur.y + dy,
                    line_height: dy,
                });
            }
        }
        None
    }

    pub fn caret_anchor() -> Option<CaretAnchor> {
        // SAFETY: All Win32 structs are properly initialized and sized.
        // All coordinates returned by ClientToScreen, GetWindowRect, and GetCursorPos are
        // in physical pixels; fallback offsets are scaled by the target monitor DPI.
        unsafe {
            let fg = GetForegroundWindow();
            if !fg.is_null() {
                let mut pid: DWORD = 0;
                let tid = GetWindowThreadProcessId(fg, &mut pid);
                if tid != 0 {
                    let mut info = GUITHREADINFO {
                        cb_size: std::mem::size_of::<GUITHREADINFO>() as DWORD,
                        flags: 0,
                        hwnd_active: std::ptr::null_mut(),
                        hwnd_focus: std::ptr::null_mut(),
                        hwnd_capture: std::ptr::null_mut(),
                        hwnd_menu_owner: std::ptr::null_mut(),
                        hwnd_move_size: std::ptr::null_mut(),
                        hwnd_caret: std::ptr::null_mut(),
                        rc_caret: RECT::default(),
                    };
                    if GetGUIThreadInfo(tid, &mut info) != 0 && !info.hwnd_caret.is_null() {
                        let rc = info.rc_caret;
                        if rc.right > rc.left || rc.bottom > rc.top {
                            let mut pt = POINT { x: rc.left, y: rc.bottom };
                            if ClientToScreen(info.hwnd_caret, &mut pt) != 0 {
                                let scale = scale_at_point(pt.x, pt.y);
                                let min_lh = (18.0 * scale).round() as i32;
                                let gap = (4.0 * scale).round() as i32;
                                let lh = (rc.bottom - rc.top).max(min_lh);
                                return Some(CaretAnchor {
                                    x: pt.x,
                                    y: pt.y + gap,
                                    line_height: lh,
                                });
                            }
                        }
                    }
                }
                // Fallback 1: pointer if inside foreground window, else bottom-left of foreground window
                let mut wr = RECT::default();
                if GetWindowRect(fg, &mut wr) != 0 && wr.right > wr.left && wr.bottom > wr.top {
                    let mut cur = POINT::default();
                    if GetCursorPos(&mut cur) != 0
                        && cur.x >= wr.left
                        && cur.x <= wr.right
                        && cur.y >= wr.top
                        && cur.y <= wr.bottom
                    {
                        let scale = scale_at_point(cur.x, cur.y);
                        let dx = (12.0 * scale).round() as i32;
                        let dy = (22.0 * scale).round() as i32;
                        return Some(CaretAnchor {
                            x: cur.x + dx,
                            y: cur.y + dy,
                            line_height: dy,
                        });
                    }
                    let scale = scale_at_point(wr.left, wr.top);
                    let inset_x = (32.0 * scale).round() as i32;
                    let inset_bottom = (96.0 * scale).round() as i32;
                    let inset_top = (48.0 * scale).round() as i32;
                    let lh = (22.0 * scale).round() as i32;
                    return Some(CaretAnchor {
                        x: wr.left + inset_x,
                        y: (wr.bottom - inset_bottom).max(wr.top + inset_top),
                        line_height: lh,
                    });
                }
            }
            // Fallback 2: mouse pointer
            let mut cur = POINT::default();
            if GetCursorPos(&mut cur) != 0 {
                let scale = scale_at_point(cur.x, cur.y);
                let dx = (12.0 * scale).round() as i32;
                let dy = (22.0 * scale).round() as i32;
                return Some(CaretAnchor {
                    x: cur.x + dx,
                    y: cur.y + dy,
                    line_height: dy,
                });
            }
        }
        None
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::{CaretAnchor, MonitorMetrics, RawCaretAnchor, WorkArea};
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type AXValueRef = *const c_void;
    type CGEventRef = *const c_void;
    type CGDirectDisplayID = u32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_AX_ERROR_SUCCESS: i32 = 0;
    const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
    const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;
    const K_AX_VALUE_CGRECT_TYPE: i32 = 3;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external: u8,
        ) -> CFStringRef;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
        fn AXUIElementCopyParameterizedAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            parameter: CFTypeRef,
            result: *mut CFTypeRef,
        ) -> i32;
        fn AXValueGetValue(value: AXValueRef, value_type: i32, value_ptr: *mut c_void) -> u8;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const c_void) -> CGEventRef;
        fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
        fn CGGetDisplaysWithPoint(
            point: CGPoint,
            max_displays: u32,
            displays: *mut CGDirectDisplayID,
            matching_display_count: *mut u32,
        ) -> i32;
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    }

    unsafe fn cf_str(s: &str) -> CFStringRef {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    }

    pub fn monitor_metrics_for(anchor: CaretAnchor) -> Option<MonitorMetrics> {
        // SAFETY: CoreGraphics display queries take plain values and out-pointers.
        unsafe {
            let pt = CGPoint { x: anchor.x as f64, y: anchor.y as f64 };
            let mut display_id: CGDirectDisplayID = 0;
            let mut count: u32 = 0;
            let err = CGGetDisplaysWithPoint(pt, 1, &mut display_id, &mut count);
            let target = if err == 0 && count > 0 {
                display_id
            } else {
                CGMainDisplayID()
            };
            let bounds = CGDisplayBounds(target);
            if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
                return None;
            }
            // Reserve 24pt at the top for the menu bar on the primary display.
            let top_inset = if bounds.origin.y == 0.0 { 24 } else { 0 };
            Some(MonitorMetrics {
                work_area: WorkArea {
                    left: bounds.origin.x as i32,
                    top: bounds.origin.y as i32 + top_inset,
                    right: (bounds.origin.x + bounds.size.width) as i32,
                    bottom: (bounds.origin.y + bounds.size.height) as i32,
                },
                scale_factor: 1.0,
            })
        }
    }

    /// Persistent macOS Accessibility query backend owned by the background caret thread.
    /// Reuses `AXUIElementCreateSystemWide()` and interned `CFStringRef` attribute keys
    /// across queries instead of allocating/releasing them on every lookup.
    pub struct PlatformCaretBackend {
        sys: AXUIElementRef,
        k_focused: CFStringRef,
        k_range: CFStringRef,
        k_bounds: CFStringRef,
        k_pos: CFStringRef,
        k_size: CFStringRef,
        initialized: bool,
    }

    impl Default for PlatformCaretBackend {
        fn default() -> Self {
            Self {
                sys: std::ptr::null(),
                k_focused: std::ptr::null(),
                k_range: std::ptr::null(),
                k_bounds: std::ptr::null(),
                k_pos: std::ptr::null(),
                k_size: std::ptr::null(),
                initialized: false,
            }
        }
    }

    impl Drop for PlatformCaretBackend {
        fn drop(&mut self) {
            // SAFETY: Each non-null CF/AX ref was created by this backend and is released once.
            unsafe {
                for ptr in [
                    self.sys,
                    self.k_focused,
                    self.k_range,
                    self.k_bounds,
                    self.k_pos,
                    self.k_size,
                ] {
                    if !ptr.is_null() {
                        CFRelease(ptr);
                    }
                }
            }
        }
    }

    impl PlatformCaretBackend {
        unsafe fn ensure_init(&mut self) -> bool {
            if !self.initialized {
                self.sys = AXUIElementCreateSystemWide();
                self.k_focused = cf_str("AXFocusedUIElement");
                self.k_range = cf_str("AXSelectedTextRange");
                self.k_bounds = cf_str("AXBoundsForRange");
                self.k_pos = cf_str("AXPosition");
                self.k_size = cf_str("AXSize");
                self.initialized = true;
            }
            !self.sys.is_null()
                && !self.k_focused.is_null()
                && !self.k_range.is_null()
                && !self.k_bounds.is_null()
                && !self.k_pos.is_null()
                && !self.k_size.is_null()
        }

        pub fn query_raw(&mut self) -> Option<RawCaretAnchor> {
            // SAFETY: All CF/AX objects are checked for null and released before returning.
            unsafe {
                if !self.ensure_init() {
                    return None;
                }
                let mut focused: CFTypeRef = std::ptr::null();
                let err = AXUIElementCopyAttributeValue(self.sys, self.k_focused, &mut focused);
                if err == K_AX_ERROR_SUCCESS && !focused.is_null() {
                    // 1. Try exact caret bounds via AXSelectedTextRange + AXBoundsForRange
                    let mut range: CFTypeRef = std::ptr::null();
                    let r_err = AXUIElementCopyAttributeValue(focused, self.k_range, &mut range);
                    if r_err == K_AX_ERROR_SUCCESS && !range.is_null() {
                        let mut bounds: CFTypeRef = std::ptr::null();
                        let b_err = AXUIElementCopyParameterizedAttributeValue(
                            focused,
                            self.k_bounds,
                            range,
                            &mut bounds,
                        );
                        CFRelease(range);

                        if b_err == K_AX_ERROR_SUCCESS && !bounds.is_null() {
                            let mut rect = CGRect::default();
                            let ok = AXValueGetValue(
                                bounds,
                                K_AX_VALUE_CGRECT_TYPE,
                                &mut rect as *mut CGRect as *mut c_void,
                            );
                            CFRelease(bounds);
                            if ok != 0
                                && (rect.size.height > 0.0
                                    || rect.origin.x != 0.0
                                    || rect.origin.y != 0.0)
                            {
                                CFRelease(focused);
                                let lh = (rect.size.height as i32).max(18);
                                return Some(RawCaretAnchor::Logical(CaretAnchor {
                                    x: rect.origin.x as i32,
                                    y: (rect.origin.y + rect.size.height) as i32 + 4,
                                    line_height: lh,
                                }));
                            }
                        }
                    }

                    // 2. Fallback: focused UI element frame (AXPosition + AXSize)
                    let mut pos_val: CFTypeRef = std::ptr::null();
                    let mut size_val: CFTypeRef = std::ptr::null();
                    let p_ok = AXUIElementCopyAttributeValue(focused, self.k_pos, &mut pos_val)
                        == K_AX_ERROR_SUCCESS;
                    let s_ok = AXUIElementCopyAttributeValue(focused, self.k_size, &mut size_val)
                        == K_AX_ERROR_SUCCESS;
                    CFRelease(focused);

                    if p_ok && !pos_val.is_null() {
                        let mut pt = CGPoint::default();
                        let mut sz = CGSize::default();
                        let got_p = AXValueGetValue(
                            pos_val,
                            K_AX_VALUE_CGPOINT_TYPE,
                            &mut pt as *mut CGPoint as *mut c_void,
                        ) != 0;
                        CFRelease(pos_val);
                        if s_ok && !size_val.is_null() {
                            let _ = AXValueGetValue(
                                size_val,
                                K_AX_VALUE_CGSIZE_TYPE,
                                &mut sz as *mut CGSize as *mut c_void,
                            );
                            CFRelease(size_val);
                        }
                        if got_p {
                            return Some(RawCaretAnchor::Logical(CaretAnchor {
                                x: pt.x as i32 + 8,
                                y: (pt.y + sz.height.min(40.0)) as i32 + 4,
                                line_height: 22,
                            }));
                        }
                    } else if s_ok && !size_val.is_null() {
                        CFRelease(size_val);
                    }
                }
            }
            None
        }
    }

    pub fn fast_fallback_anchor() -> Option<CaretAnchor> {
        // SAFETY: CoreGraphics mouse location query is local and does not perform remote AX IPC.
        unsafe {
            let ev = CGEventCreate(std::ptr::null());
            if !ev.is_null() {
                let pt = CGEventGetLocation(ev);
                CFRelease(ev);
                return Some(CaretAnchor {
                    x: pt.x as i32 + 12,
                    y: pt.y as i32 + 22,
                    line_height: 22,
                });
            }
        }
        None
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{CaretAnchor, MonitorMetrics, RawCaretAnchor, WorkArea};
    use gtk::gdk::prelude::*;
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    pub fn monitor_metrics_for(anchor: CaretAnchor) -> Option<MonitorMetrics> {
        if !gtk::is_initialized() {
            return None;
        }
        let display = gtk::gdk::Display::default()?;
        let monitor = display
            .monitor_at_point(anchor.x, anchor.y)
            .or_else(|| display.primary_monitor())
            .or_else(|| display.monitor(0))?;
        let wa = monitor.workarea();
        Some(MonitorMetrics {
            work_area: WorkArea {
                left: wa.x(),
                top: wa.y(),
                right: wa.x() + wa.width(),
                bottom: wa.y() + wa.height(),
            },
            scale_factor: (monitor.scale_factor().max(1)) as f64,
        })
    }

    pub(super) fn gdk_scale_for_physical_point(phys_x: i32, phys_y: i32) -> i32 {
        if !gtk::is_initialized() {
            return 1;
        }
        let Some(display) = gtk::gdk::Display::default() else {
            return 1;
        };
        let n = display.n_monitors();
        for i in 0..n {
            if let Some(mon) = display.monitor(i) {
                let sf = mon.scale_factor().max(1);
                let g = mon.geometry();
                let left = g.x() * sf;
                let top = g.y() * sf;
                let right = (g.x() + g.width()) * sf;
                let bottom = (g.y() + g.height()) * sf;
                if phys_x >= left && phys_x < right && phys_y >= top && phys_y < bottom {
                    return sf;
                }
            }
        }
        display
            .primary_monitor()
            .or_else(|| display.monitor(0))
            .map(|m| m.scale_factor().max(1))
            .unwrap_or(1)
    }

    /// Tier 1: Query focused AT-SPI2 caret or text-object extents via dynamically loaded `libatspi.so.0`.
    /// Fails open silently if AT-SPI2 is unavailable or traversal exceeds its time/node budget.
    /// Returns physical screen pixels without touching GTK/GDK so it is safe to run off the UI thread.
    mod atspi {
        use super::{c_char, c_int, c_void, Duration, Instant, OnceLock, RawCaretAnchor};

        const RTLD_LAZY: c_int = 1;
        const ATSPI_COORD_TYPE_SCREEN: c_int = 0;
        const ATSPI_STATE_ACTIVE: c_int = 1;
        const ATSPI_STATE_FOCUSED: c_int = 13;
        const ATSPI_STATE_SHOWING: c_int = 29;
        const ATSPI_STATE_VISIBLE: c_int = 36;

        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct AtspiRect {
            x: c_int,
            y: c_int,
            width: c_int,
            height: c_int,
        }

        #[link(name = "dl")]
        extern "C" {
            fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
            fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        }

        struct AtspiApi {
            get_desktop: unsafe extern "C" fn(c_int) -> *mut c_void,
            get_child_count: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int,
            get_child_at_index: unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_void,
            get_state_set: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
            state_set_contains: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
            get_text_iface: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
            get_component_iface: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
            text_get_caret_offset: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int,
            text_get_character_extents:
                unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut *mut c_void) -> *mut AtspiRect,
            component_get_extents:
                unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut AtspiRect,
            g_object_unref: unsafe extern "C" fn(*mut c_void),
            g_free: unsafe extern "C" fn(*mut c_void),
            g_clear_error: unsafe extern "C" fn(*mut *mut c_void),
        }

        // SAFETY: All function pointers live in the process-wide loaded `libatspi.so.0`.
        unsafe impl Send for AtspiApi {}
        unsafe impl Sync for AtspiApi {}

        fn load_api() -> Option<&'static AtspiApi> {
            static API: OnceLock<Option<AtspiApi>> = OnceLock::new();
            API.get_or_init(|| unsafe {
                let handle = dlopen(c"libatspi.so.0".as_ptr(), RTLD_LAZY);
                if handle.is_null() {
                    return None;
                }
                let init_sym = dlsym(handle, c"atspi_init".as_ptr());
                if init_sym.is_null() {
                    return None;
                }
                let atspi_init = std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> c_int>(init_sym);
                // 0 = initialized, 1 = already initialized; other values indicate failure.
                let rc = atspi_init();
                if rc != 0 && rc != 1 {
                    return None;
                }

                macro_rules! sym {
                    ($name:literal, $ty:ty) => {{
                        let p = dlsym(handle, concat!($name, "\0").as_ptr().cast());
                        if p.is_null() {
                            return None;
                        }
                        std::mem::transmute::<*mut c_void, $ty>(p)
                    }};
                }

                Some(AtspiApi {
                    get_desktop: sym!("atspi_get_desktop", unsafe extern "C" fn(c_int) -> *mut c_void),
                    get_child_count: sym!("atspi_accessible_get_child_count", unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int),
                    get_child_at_index: sym!("atspi_accessible_get_child_at_index", unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_void),
                    get_state_set: sym!("atspi_accessible_get_state_set", unsafe extern "C" fn(*mut c_void) -> *mut c_void),
                    state_set_contains: sym!("atspi_state_set_contains", unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
                    get_text_iface: sym!("atspi_accessible_get_text_iface", unsafe extern "C" fn(*mut c_void) -> *mut c_void),
                    get_component_iface: sym!("atspi_accessible_get_component_iface", unsafe extern "C" fn(*mut c_void) -> *mut c_void),
                    text_get_caret_offset: sym!("atspi_text_get_caret_offset", unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int),
                    text_get_character_extents: sym!("atspi_text_get_character_extents", unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut *mut c_void) -> *mut AtspiRect),
                    component_get_extents: sym!("atspi_component_get_extents", unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut AtspiRect),
                    g_object_unref: sym!("g_object_unref", unsafe extern "C" fn(*mut c_void)),
                    g_free: sym!("g_free", unsafe extern "C" fn(*mut c_void)),
                    g_clear_error: sym!("g_clear_error", unsafe extern "C" fn(*mut *mut c_void)),
                })
            })
            .as_ref()
        }

        unsafe fn has_state(api: &AtspiApi, acc: *mut c_void, state: c_int) -> bool {
            let ss = (api.get_state_set)(acc);
            if ss.is_null() {
                return false;
            }
            let has = (api.state_set_contains)(ss, state) != 0;
            (api.g_object_unref)(ss);
            has
        }

        unsafe fn rect_from_focused(api: &AtspiApi, acc: *mut c_void) -> Option<RawCaretAnchor> {
            // 1. Try exact caret character extents via AtspiText.
            let text = (api.get_text_iface)(acc);
            if !text.is_null() {
                let mut err: *mut c_void = std::ptr::null_mut();
                let offset = (api.text_get_caret_offset)(text, &mut err);
                (api.g_clear_error)(&mut err);
                if offset >= 0 {
                    for probe in [offset, offset.saturating_sub(1)] {
                        let rect_ptr = (api.text_get_character_extents)(
                            text,
                            probe,
                            ATSPI_COORD_TYPE_SCREEN,
                            &mut err,
                        );
                        (api.g_clear_error)(&mut err);
                        if !rect_ptr.is_null() {
                            let r = *rect_ptr;
                            (api.g_free)(rect_ptr.cast());
                            if r.height > 0 && (r.x != 0 || r.y != 0) {
                                (api.g_object_unref)(text);
                                return Some(RawCaretAnchor::PhysicalCaret {
                                    x: r.x,
                                    y: r.y,
                                    height: r.height,
                                });
                            }
                        }
                        if probe == 0 {
                            break;
                        }
                    }
                }
                (api.g_object_unref)(text);
            }

            // 2. Fallback: focused text object bounding box via AtspiComponent.
            let comp = (api.get_component_iface)(acc);
            if !comp.is_null() {
                let mut err: *mut c_void = std::ptr::null_mut();
                let rect_ptr = (api.component_get_extents)(comp, ATSPI_COORD_TYPE_SCREEN, &mut err);
                (api.g_clear_error)(&mut err);
                (api.g_object_unref)(comp);
                if !rect_ptr.is_null() {
                    let r = *rect_ptr;
                    (api.g_free)(rect_ptr.cast());
                    if r.width > 0 && r.height > 0 && (r.x != 0 || r.y != 0) {
                        return Some(RawCaretAnchor::PhysicalComponent {
                            x: r.x,
                            y: r.y,
                            height: r.height,
                        });
                    }
                }
            }
            None
        }

        unsafe fn find_focused(
            api: &AtspiApi,
            node: *mut c_void,
            depth: usize,
            visited: &mut usize,
            deadline: Instant,
        ) -> Option<RawCaretAnchor> {
            if depth > 14 || *visited >= 200 || Instant::now() >= deadline {
                return None;
            }
            *visited += 1;

            if has_state(api, node, ATSPI_STATE_FOCUSED) {
                if let Some(anchor) = rect_from_focused(api, node) {
                    return Some(anchor);
                }
            }

            let mut err: *mut c_void = std::ptr::null_mut();
            let n = (api.get_child_count)(node, &mut err);
            (api.g_clear_error)(&mut err);
            if n <= 0 {
                return None;
            }
            let limit = n.min(64);
            for i in 0..limit {
                if *visited >= 200 || Instant::now() >= deadline {
                    break;
                }
                let child = (api.get_child_at_index)(node, i, &mut err);
                (api.g_clear_error)(&mut err);
                if child.is_null() {
                    continue;
                }
                let visible = has_state(api, child, ATSPI_STATE_SHOWING)
                    || has_state(api, child, ATSPI_STATE_VISIBLE);
                let res = if visible {
                    find_focused(api, child, depth + 1, visited, deadline)
                } else {
                    None
                };
                (api.g_object_unref)(child);
                if res.is_some() {
                    return res;
                }
            }
            None
        }

        pub fn focused_caret_anchor_raw() -> Option<RawCaretAnchor> {
            let api = load_api()?;
            let deadline = Instant::now() + Duration::from_millis(20);
            let mut visited = 0usize;

            // SAFETY: All GObject pointers returned by libatspi are unreffed before returning.
            unsafe {
                let desktop = (api.get_desktop)(0);
                if desktop.is_null() {
                    return None;
                }
                let mut err: *mut c_void = std::ptr::null_mut();
                let app_count = (api.get_child_count)(desktop, &mut err);
                (api.g_clear_error)(&mut err);

                let mut result = None;
                for i in 0..app_count.min(48) {
                    if Instant::now() >= deadline {
                        break;
                    }
                    let app = (api.get_child_at_index)(desktop, i, &mut err);
                    (api.g_clear_error)(&mut err);
                    if app.is_null() {
                        continue;
                    }
                    let win_count = (api.get_child_count)(app, &mut err);
                    (api.g_clear_error)(&mut err);
                    for j in 0..win_count.min(16) {
                        if Instant::now() >= deadline {
                            break;
                        }
                        let win = (api.get_child_at_index)(app, j, &mut err);
                        (api.g_clear_error)(&mut err);
                        if win.is_null() {
                            continue;
                        }
                        if has_state(api, win, ATSPI_STATE_ACTIVE) {
                            result = find_focused(api, win, 0, &mut visited, deadline);
                        }
                        (api.g_object_unref)(win);
                        if result.is_some() {
                            break;
                        }
                    }
                    (api.g_object_unref)(app);
                    if result.is_some() {
                        break;
                    }
                }
                (api.g_object_unref)(desktop);
                result
            }
        }
    }

    struct X11CaretConn {
        conn: x11rb::rust_connection::RustConnection,
        root: u32,
        atom_active_window: u32,
    }

    impl X11CaretConn {
        /// Queries `_NET_ACTIVE_WINDOW` physical screen geometry over the persistent connection.
        /// Returns `Err(())` only on transport/connection failure (signaling the caller to drop
        /// and reconnect), and `Ok(None)` when no active window is available.
        fn query_active_window(&self) -> Result<Option<RawCaretAnchor>, ()> {
            use x11rb::errors::ReplyError;
            use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

            let reply = match self
                .conn
                .get_property(false, self.root, self.atom_active_window, AtomEnum::WINDOW, 0, 1)
                .map_err(|_| ())?
                .reply()
            {
                Ok(r) => r,
                Err(ReplyError::ConnectionError(_)) => return Err(()),
                Err(ReplyError::X11Error(_)) => return Ok(None),
            };
            if reply.value.len() < 4 {
                return Ok(None);
            }
            let active_win = u32::from_ne_bytes([
                reply.value[0],
                reply.value[1],
                reply.value[2],
                reply.value[3],
            ]);
            if active_win == 0 {
                return Ok(None);
            }
            let geom = match self
                .conn
                .get_geometry(active_win)
                .map_err(|_| ())?
                .reply()
            {
                Ok(g) => g,
                Err(ReplyError::ConnectionError(_)) => return Err(()),
                Err(ReplyError::X11Error(_)) => return Ok(None),
            };
            if geom.width == 0 || geom.height == 0 {
                return Ok(None);
            }
            let translated = match self
                .conn
                .translate_coordinates(active_win, self.root, 0, 0)
                .map_err(|_| ())?
                .reply()
            {
                Ok(t) => t,
                Err(ReplyError::ConnectionError(_)) => return Err(()),
                Err(ReplyError::X11Error(_)) => return Ok(None),
            };
            Ok(Some(RawCaretAnchor::PhysicalWindow {
                x: translated.dst_x as i32,
                y: translated.dst_y as i32,
                height: geom.height as i32,
            }))
        }
    }

    /// Persistent Linux caret query backend owned by the background caret thread.
    /// Reuses a single X11 socket and `_NET_ACTIVE_WINDOW` atom across queries, and
    /// reconnects automatically if the X11 connection drops.
    #[derive(Default)]
    pub struct PlatformCaretBackend {
        x11: Option<X11CaretConn>,
    }

    impl PlatformCaretBackend {
        fn connect_x11(&mut self) -> Option<&X11CaretConn> {
            use x11rb::connection::Connection;
            use x11rb::protocol::xproto::ConnectionExt;

            if self.x11.is_some() {
                return self.x11.as_ref();
            }
            std::env::var_os("DISPLAY")?;
            let (conn, screen_num) = x11rb::rust_connection::RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen_num)?.root;
            let active_atom = conn
                .intern_atom(false, b"_NET_ACTIVE_WINDOW")
                .ok()?
                .reply()
                .ok()?
                .atom;
            self.x11 = Some(X11CaretConn {
                conn,
                root,
                atom_active_window: active_atom,
            });
            self.x11.as_ref()
        }

        /// Tier 2: Query the focused X11 `_NET_ACTIVE_WINDOW` physical screen geometry
        /// over the persistent `x11rb` connection without touching GTK/GDK.
        pub(super) fn x11_active_window_raw(&mut self) -> Option<RawCaretAnchor> {
            let res = self.connect_x11()?.query_active_window();
            match res {
                Ok(anchor) => anchor,
                Err(()) => {
                    self.x11 = None;
                    None
                }
            }
        }

        pub fn query_raw(&mut self) -> Option<RawCaretAnchor> {
            atspi::focused_caret_anchor_raw().or_else(|| self.x11_active_window_raw())
        }

        #[cfg(test)]
        pub(super) fn has_x11_connection(&self) -> bool {
            self.x11.is_some()
        }
    }

    /// Tier 3: Fast local pointer fallback via GDK seat (must be called on the UI thread).
    pub fn fast_fallback_anchor() -> Option<CaretAnchor> {
        if !gtk::is_initialized() {
            return None;
        }
        let display = gtk::gdk::Display::default()?;
        let seat = display.default_seat()?;
        let pointer = seat.pointer()?;
        let (_, x, y) = pointer.position();
        Some(CaretAnchor { x: x + 12, y: y + 22, line_height: 22 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_popup_on_primary_screen_and_flips_near_bottom() {
        let primary = WorkArea { left: 0, top: 0, right: 1920, bottom: 1080 };

        // Normal placement below caret
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 200, y: 300, line_height: 20 },
            240,
            120,
            primary,
        );
        assert_eq!((x, y), (200, 300));

        // Clamps right edge
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 1850, y: 300, line_height: 20 },
            240,
            120,
            primary,
        );
        assert_eq!((x, y), (1920 - 240 - 8, 300));

        // Flips above caret near bottom edge
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 200, y: 1020, line_height: 20 },
            240,
            120,
            primary,
        );
        assert_eq!(x, 200);
        assert_eq!(y, 1020 - 20 - 120 - 8);
    }

    #[test]
    fn clamp_supports_negative_origin_left_secondary_monitor() {
        let left_monitor = WorkArea { left: -1920, top: 0, right: 0, bottom: 1080 };

        // Normal placement stays on the left-hand negative-origin monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: -1000, y: 300, line_height: 20 },
            240,
            120,
            left_monitor,
        );
        assert_eq!((x, y), (-1000, 300));

        // Clamps near left edge of negative-origin monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: -1918, y: 300, line_height: 20 },
            240,
            120,
            left_monitor,
        );
        assert_eq!((x, y), (-1920 + 8, 300));

        // Clamps near right edge (x = 0) of negative-origin monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: -50, y: 300, line_height: 20 },
            240,
            120,
            left_monitor,
        );
        assert_eq!((x, y), (0 - 240 - 8, 300));

        // Flips above caret near bottom edge of negative-origin monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: -800, y: 1020, line_height: 22 },
            240,
            120,
            left_monitor,
        );
        assert_eq!((x, y), (-800, 1020 - 22 - 120 - 8));
    }

    #[test]
    fn clamp_supports_right_hand_secondary_monitor_and_vertical_offset() {
        let right_monitor = WorkArea { left: 1920, top: -200, right: 3840, bottom: 880 };

        // Normal placement stays on the right-hand secondary monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 2400, y: 120, line_height: 20 },
            240,
            120,
            right_monitor,
        );
        assert_eq!((x, y), (2400, 120));

        // Clamps right edge of right-hand monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 3750, y: 120, line_height: 20 },
            240,
            120,
            right_monitor,
        );
        assert_eq!((x, y), (3840 - 240 - 8, 120));

        // Clamps top edge of vertically offset monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 2400, y: -198, line_height: 20 },
            240,
            120,
            right_monitor,
        );
        assert_eq!((x, y), (2400, -200 + 8));

        // Flips above caret near bottom edge of right-hand monitor
        let (x, y) = clamp_to_work_area(
            CaretAnchor { x: 2400, y: 820, line_height: 24 },
            240,
            120,
            right_monitor,
        );
        assert_eq!((x, y), (2400, 820 - 24 - 120 - 8));
    }

    #[test]
    fn raw_caret_anchor_resolves_physical_coordinates_with_hidpi_scale() {
        let logical = CaretAnchor { x: 300, y: 400, line_height: 20 };
        assert_eq!(RawCaretAnchor::Logical(logical).resolve_with_scale(2), logical);

        // AT-SPI2 physical caret extents at 1x and 2x HiDPI
        assert_eq!(
            RawCaretAnchor::PhysicalCaret { x: 600, y: 400, height: 44 }.resolve_with_scale(1),
            CaretAnchor { x: 600, y: 448, line_height: 44 }
        );
        assert_eq!(
            RawCaretAnchor::PhysicalCaret { x: 600, y: 400, height: 44 }.resolve_with_scale(2),
            CaretAnchor { x: 300, y: 226, line_height: 22 }
        );
        // Line height clamps to minimum 18
        assert_eq!(
            RawCaretAnchor::PhysicalCaret { x: 200, y: 100, height: 10 }.resolve_with_scale(2),
            CaretAnchor { x: 100, y: 59, line_height: 18 }
        );

        // AT-SPI2 component bounding box at 2x
        assert_eq!(
            RawCaretAnchor::PhysicalComponent { x: 400, y: 200, height: 120 }.resolve_with_scale(2),
            CaretAnchor { x: 208, y: 144, line_height: 22 }
        );

        // X11 active window geometry at 2x
        assert_eq!(
            RawCaretAnchor::PhysicalWindow { x: 600, y: 400, height: 800 }.resolve_with_scale(2),
            CaretAnchor { x: 332, y: 504, line_height: 22 }
        );
    }

    #[test]
    fn shared_caret_state_coalesces_refreshes_and_discards_stale_epoch_on_invalidation() {
        let (shared, rx) = SharedCaretState::new();
        let initial = shared.snapshot();
        assert_eq!(initial.raw, None);
        assert!(!initial.fresh);

        // Rapid refresh requests never block and coalesce into 1 channel token.
        for _ in 0..16 {
            shared.request_refresh();
        }
        assert_eq!(rx.try_recv(), Ok(()));
        assert!(rx.try_recv().is_err());

        // Publish result for the current epoch.
        let (q_gen, q_epoch) = shared.begin_query();
        let anchor_a = RawCaretAnchor::Logical(CaretAnchor { x: 120, y: 220, line_height: 20 });
        assert!(shared.publish(q_gen, q_epoch, Some(anchor_a)));
        let snap = shared.snapshot();
        assert_eq!(snap.raw, Some(anchor_a));
        assert!(snap.fresh);

        // Soft invalidation (mark_stale) retains provisional anchor while clearing freshness.
        shared.mark_stale();
        let stale = shared.snapshot();
        assert_eq!(stale.raw, Some(anchor_a));
        assert!(!stale.fresh);

        // Start a query before a hard invalidation (focus switch / outside click).
        let (stale_gen, stale_epoch) = shared.begin_query();
        shared.invalidate();
        let after_inv = shared.snapshot();
        assert_eq!(after_inv.raw, None);
        assert!(!after_inv.fresh);

        // Late completion from the pre-invalidation epoch must be discarded.
        let late_anchor = RawCaretAnchor::Logical(CaretAnchor { x: 999, y: 999, line_height: 20 });
        assert!(!shared.publish(stale_gen, stale_epoch, Some(late_anchor)));
        assert_eq!(shared.snapshot().raw, None);
    }

    #[test]
    fn caret_watcher_loop_runs_slow_ipc_off_ui_thread_and_coalesces_bursts() {
        use std::sync::atomic::AtomicUsize;
        use std::time::Instant;

        let (shared, rx) = SharedCaretState::new();
        let quitting = Arc::new(AtomicBool::new(false));
        let query_calls = Arc::new(AtomicUsize::new(0));
        let updates = Arc::new(AtomicUsize::new(0));

        let w_shared = shared.clone();
        let w_quit = quitting.clone();
        let w_calls = query_calls.clone();
        let w_updates = updates.clone();
        let handle = std::thread::spawn(move || {
            run_caret_watcher_loop(
                w_shared,
                rx,
                &w_quit,
                move || {
                    w_calls.fetch_add(1, Ordering::SeqCst);
                    // Simulate slow 25 ms AT-SPI2 / macOS AX IPC.
                    std::thread::sleep(Duration::from_millis(25));
                    Some(RawCaretAnchor::Logical(CaretAnchor { x: 512, y: 384, line_height: 22 }))
                },
                move || {
                    w_updates.fetch_add(1, Ordering::SeqCst);
                },
            );
        });

        // Fire a burst of 10 rapid refresh requests from the caller thread.
        let t0 = Instant::now();
        for _ in 0..10 {
            shared.request_refresh();
        }
        let enqueue_elapsed = t0.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(2),
            "request_refresh must never block on slow IPC; took {enqueue_elapsed:?}"
        );

        // Wait for watcher to finish publishing.
        let wait_start = Instant::now();
        while !shared.snapshot().fresh && wait_start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(shared.snapshot().fresh);
        assert_eq!(
            shared.snapshot().raw,
            Some(RawCaretAnchor::Logical(CaretAnchor { x: 512, y: 384, line_height: 22 }))
        );
        let total_queries = query_calls.load(Ordering::SeqCst);
        assert!(
            (1..=2).contains(&total_queries),
            "expected 10 rapid refreshes to coalesce into 1..=2 IPC queries, got {total_queries}"
        );
        assert!(updates.load(Ordering::SeqCst) >= 1);

        quitting.store(true, Ordering::SeqCst);
        shared.request_refresh();
        handle.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_persistent_x11_backend_reuses_socket_across_queries() {
        use std::time::Instant;
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{
            AtomEnum, ConnectionExt, CreateWindowAux, PropMode, WindowClass,
        };

        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let Ok((conn, screen_num)) = x11rb::rust_connection::RustConnection::connect(None) else {
            return;
        };
        let root = conn.setup().roots[screen_num].root;
        let win = conn.generate_id().unwrap();
        let aux = CreateWindowAux::new();
        conn.create_window(0, win, root, 220, 160, 480, 320, 0, WindowClass::INPUT_OUTPUT, 0, &aux)
            .unwrap();
        conn.map_window(win).unwrap();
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

        let mut backend = PlatformCaretBackend::default();
        assert!(!backend.has_x11_connection());

        let t_persistent = Instant::now();
        for _ in 0..20 {
            let raw = backend
                .x11_active_window_raw()
                .expect("expected active X11 window geometry");
            assert!(backend.has_x11_connection());
            let resolved = raw.resolve_with_scale(1);
            assert!(
                resolved.x >= 220 && resolved.x <= 700 && resolved.y >= 160 && resolved.y <= 480,
                "unexpected X11 window anchor {resolved:?}"
            );
        }
        let persistent_elapsed = t_persistent.elapsed();

        let t_fresh = Instant::now();
        for _ in 0..20 {
            let mut one_shot = PlatformCaretBackend::default();
            assert!(one_shot.x11_active_window_raw().is_some());
        }
        let fresh_elapsed = t_fresh.elapsed();

        eprintln!(
            "X11 20x caret queries: fresh-socket={:?}, persistent-socket={:?}",
            fresh_elapsed, persistent_elapsed
        );

        let _ = conn.destroy_window(win);
        let _ = conn.flush();
    }
}
