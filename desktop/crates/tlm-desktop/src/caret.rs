//! Queries active text caret screen coordinates and target monitor work-area bounds
//! across Windows, macOS, and Linux, with active-window and pointer fallbacks.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretAnchor {
    pub x: i32,
    pub y: i32,
    pub line_height: i32,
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

/// Returns the best available screen anchor for the active caret, falling back to
/// the active window or pointer position when the app does not expose caret coordinates.
pub fn caret_anchor() -> Option<CaretAnchor> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::caret_anchor()
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::caret_anchor()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::caret_anchor()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{CaretAnchor, MonitorMetrics, WorkArea};
    use std::ffi::c_void;

    type HWND = *mut c_void;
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
    #[derive(Default, Clone, Copy)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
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
    use super::{CaretAnchor, MonitorMetrics, WorkArea};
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

    pub fn caret_anchor() -> Option<CaretAnchor> {
        // SAFETY: All CF/AX objects are checked for null and released before returning.
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if !sys.is_null() {
                let k_focused = cf_str("AXFocusedUIElement");
                let mut focused: CFTypeRef = std::ptr::null();
                let err = AXUIElementCopyAttributeValue(sys, k_focused, &mut focused);
                CFRelease(k_focused);
                CFRelease(sys);

                if err == K_AX_ERROR_SUCCESS && !focused.is_null() {
                    // 1. Try exact caret bounds via AXSelectedTextRange + AXBoundsForRange
                    let k_range = cf_str("AXSelectedTextRange");
                    let mut range: CFTypeRef = std::ptr::null();
                    let r_err = AXUIElementCopyAttributeValue(focused, k_range, &mut range);
                    CFRelease(k_range);

                    if r_err == K_AX_ERROR_SUCCESS && !range.is_null() {
                        let k_bounds = cf_str("AXBoundsForRange");
                        let mut bounds: CFTypeRef = std::ptr::null();
                        let b_err = AXUIElementCopyParameterizedAttributeValue(
                            focused,
                            k_bounds,
                            range,
                            &mut bounds,
                        );
                        CFRelease(k_bounds);
                        CFRelease(range);

                        if b_err == K_AX_ERROR_SUCCESS && !bounds.is_null() {
                            let mut rect = CGRect::default();
                            let ok = AXValueGetValue(
                                bounds,
                                K_AX_VALUE_CGRECT_TYPE,
                                &mut rect as *mut CGRect as *mut c_void,
                            );
                            CFRelease(bounds);
                            if ok != 0 && (rect.size.height > 0.0 || rect.origin.x != 0.0 || rect.origin.y != 0.0) {
                                CFRelease(focused);
                                let lh = (rect.size.height as i32).max(18);
                                return Some(CaretAnchor {
                                    x: rect.origin.x as i32,
                                    y: (rect.origin.y + rect.size.height) as i32 + 4,
                                    line_height: lh,
                                });
                            }
                        }
                    }

                    // 2. Fallback: focused UI element frame (AXPosition + AXSize)
                    let k_pos = cf_str("AXPosition");
                    let k_size = cf_str("AXSize");
                    let mut pos_val: CFTypeRef = std::ptr::null();
                    let mut size_val: CFTypeRef = std::ptr::null();
                    let p_ok = AXUIElementCopyAttributeValue(focused, k_pos, &mut pos_val) == K_AX_ERROR_SUCCESS;
                    let s_ok = AXUIElementCopyAttributeValue(focused, k_size, &mut size_val) == K_AX_ERROR_SUCCESS;
                    CFRelease(k_pos);
                    CFRelease(k_size);
                    CFRelease(focused);

                    if p_ok && !pos_val.is_null() {
                        let mut pt = CGPoint::default();
                        let mut sz = CGSize::default();
                        let got_p = AXValueGetValue(pos_val, K_AX_VALUE_CGPOINT_TYPE, &mut pt as *mut CGPoint as *mut c_void) != 0;
                        CFRelease(pos_val);
                        if s_ok && !size_val.is_null() {
                            let _ = AXValueGetValue(size_val, K_AX_VALUE_CGSIZE_TYPE, &mut sz as *mut CGSize as *mut c_void);
                            CFRelease(size_val);
                        }
                        if got_p {
                            return Some(CaretAnchor {
                                x: pt.x as i32 + 8,
                                y: (pt.y + sz.height.min(40.0)) as i32 + 4,
                                line_height: 22,
                            });
                        }
                    } else if s_ok && !size_val.is_null() {
                        CFRelease(size_val);
                    }
                }
            }

            // 3. Fallback: mouse pointer coordinates via CoreGraphics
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
    use super::{CaretAnchor, MonitorMetrics, WorkArea};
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

    fn gdk_scale_for_physical_point(phys_x: i32, phys_y: i32) -> i32 {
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
    mod atspi {
        use super::{c_char, c_int, c_void, gdk_scale_for_physical_point, CaretAnchor, Duration, Instant, OnceLock};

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

        unsafe fn rect_from_focused(api: &AtspiApi, acc: *mut c_void) -> Option<CaretAnchor> {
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
                                let sf = gdk_scale_for_physical_point(r.x, r.y);
                                let lh = (r.height / sf).max(18);
                                return Some(CaretAnchor {
                                    x: r.x / sf,
                                    y: (r.y + r.height) / sf + 4,
                                    line_height: lh,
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
                        let sf = gdk_scale_for_physical_point(r.x, r.y);
                        return Some(CaretAnchor {
                            x: r.x / sf + 8,
                            y: r.y / sf + (r.height / sf).min(40) + 4,
                            line_height: 22,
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
        ) -> Option<CaretAnchor> {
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

        pub fn focused_caret_anchor() -> Option<CaretAnchor> {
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

    /// Tier 2: Query the focused X11 `_NET_ACTIVE_WINDOW` screen geometry via `x11rb`.
    pub(super) fn x11_active_window_anchor() -> Option<CaretAnchor> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

        std::env::var_os("DISPLAY")?;
        let (conn, screen_num) = x11rb::rust_connection::RustConnection::connect(None).ok()?;
        let root = conn.setup().roots.get(screen_num)?.root;
        let active_atom = conn
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let reply = conn
            .get_property(false, root, active_atom, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        if reply.value.len() < 4 {
            return None;
        }
        let active_win =
            u32::from_ne_bytes([reply.value[0], reply.value[1], reply.value[2], reply.value[3]]);
        if active_win == 0 {
            return None;
        }
        let geom = conn.get_geometry(active_win).ok()?.reply().ok()?;
        if geom.width == 0 || geom.height == 0 {
            return None;
        }
        let translated = conn
            .translate_coordinates(active_win, root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let phys_x = translated.dst_x as i32;
        let phys_y = translated.dst_y as i32;
        let sf = gdk_scale_for_physical_point(phys_x, phys_y);
        let win_x = phys_x / sf;
        let win_y = phys_y / sf;
        let win_h = (geom.height as i32) / sf;

        Some(CaretAnchor {
            x: win_x + 32,
            y: (win_y + win_h - 96).max(win_y + 48),
            line_height: 22,
        })
    }

    /// Tier 3: Pointer fallback via GDK seat.
    fn pointer_anchor() -> Option<CaretAnchor> {
        if !gtk::is_initialized() {
            return None;
        }
        let display = gtk::gdk::Display::default()?;
        let seat = display.default_seat()?;
        let pointer = seat.pointer()?;
        let (_, x, y) = pointer.position();
        Some(CaretAnchor { x: x + 12, y: y + 22, line_height: 22 })
    }

    pub fn caret_anchor() -> Option<CaretAnchor> {
        atspi::focused_caret_anchor()
            .or_else(x11_active_window_anchor)
            .or_else(pointer_anchor)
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
}
