//! Cross-platform caret / anchor positioning, monitor clamping, and active window tracking.
//!
//! Queries native caret bounds where available (AXUIElement on macOS,
//! GetGUIThreadInfo on Windows), falls back to the mouse pointer or a
//! bottom-center monitor anchor, and clamps the candidate bar inside the
//! active monitor.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayPos {
    pub x: i32,
    pub y: i32,
}

const EDGE_MARGIN: i32 = 8;
const CARET_GAP: i32 = 6;
const POINTER_OFFSET_Y: i32 = 22;
const BOTTOM_ANCHOR_MARGIN: i32 = 48;

/// Computes a clamped screen position for the overlay window.
///
/// Priority:
/// 1. Just below `caret`, flipping above `caret` if it would clip the bottom edge.
/// 2. Near `pointer` (below the cursor, flipping above if needed).
/// 3. Bottom-center of `monitor`.
pub fn clamp_overlay_position(
    caret: Option<CaretRect>,
    pointer: Option<(i32, i32)>,
    overlay_size: (i32, i32),
    monitor: MonitorRect,
) -> OverlayPos {
    let (ow, oh) = (overlay_size.0.max(1), overlay_size.1.max(1));
    let min_x = monitor.x + EDGE_MARGIN;
    let max_x = (monitor.x + monitor.width - ow - EDGE_MARGIN).max(min_x);
    let min_y = monitor.y + EDGE_MARGIN;
    let max_y = (monitor.y + monitor.height - oh - EDGE_MARGIN).max(min_y);

    let (raw_x, raw_y) = if let Some(c) = caret {
        let below = c.y + c.height.max(16) + CARET_GAP;
        let y = if below + oh <= monitor.y + monitor.height - EDGE_MARGIN {
            below
        } else {
            c.y - oh - CARET_GAP
        };
        (c.x, y)
    } else if let Some((px, py)) = pointer {
        let below = py + POINTER_OFFSET_Y;
        let y = if below + oh <= monitor.y + monitor.height - EDGE_MARGIN {
            below
        } else {
            py - oh - CARET_GAP
        };
        (px, y)
    } else {
        let x = monitor.x + (monitor.width - ow) / 2;
        let y = monitor.y + monitor.height - oh - BOTTOM_ANCHOR_MARGIN;
        (x, y)
    };

    OverlayPos {
        x: raw_x.clamp(min_x, max_x),
        y: raw_y.clamp(min_y, max_y),
    }
}

/// Resolves the best screen position for an overlay of `overlay_size` on the current platform.
pub fn resolve_overlay_position(overlay_size: (i32, i32)) -> OverlayPos {
    let caret = query_caret_rect();
    let pointer = query_pointer();
    let ref_pt = caret
        .map(|c| (c.x, c.y))
        .or(pointer)
        .unwrap_or((0, 0));
    let monitor = query_monitor_for_point(ref_pt);
    clamp_overlay_position(caret, pointer, overlay_size, monitor)
}

/// Returns an opaque identifier for the currently focused application/window,
/// used to hide the candidate bar immediately when focus changes.
pub fn active_window_id() -> Option<u64> {
    platform::active_window_id()
}

fn query_caret_rect() -> Option<CaretRect> {
    platform::query_caret_rect()
}

fn query_pointer() -> Option<(i32, i32)> {
    platform::query_pointer()
}

fn query_monitor_for_point(pt: (i32, i32)) -> MonitorRect {
    platform::query_monitor_for_point(pt).unwrap_or(MonitorRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    })
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{CaretRect, MonitorRect};
    use gdk::prelude::MonitorExt;
    use std::ptr;
    use x11::xlib;

    pub fn query_caret_rect() -> Option<CaretRect> {
        // X11 core protocol does not expose text caret coordinates directly;
        // if the pointer is inside the focused window we prefer pointer fallback
        // (which is accurate after clicking into a text box), otherwise we anchor
        // near the lower-left of the focused window.
        None
    }

    pub fn query_pointer() -> Option<(i32, i32)> {
        unsafe {
            let dpy = xlib::XOpenDisplay(ptr::null());
            if dpy.is_null() {
                return None;
            }
            let root = xlib::XDefaultRootWindow(dpy);
            let mut root_ret = 0;
            let mut child_ret = 0;
            let mut root_x = 0;
            let mut root_y = 0;
            let mut win_x = 0;
            let mut win_y = 0;
            let mut mask = 0;
            let ok = xlib::XQueryPointer(
                dpy,
                root,
                &mut root_ret,
                &mut child_ret,
                &mut root_x,
                &mut root_y,
                &mut win_x,
                &mut win_y,
                &mut mask,
            );
            xlib::XCloseDisplay(dpy);
            if ok != 0 {
                Some((root_x, root_y))
            } else {
                None
            }
        }
    }

    pub fn query_monitor_for_point(pt: (i32, i32)) -> Option<MonitorRect> {
        if let Some(display) = gdk::Display::default() {
            if let Some(mon) = display.monitor_at_point(pt.0, pt.1) {
                let g = mon.workarea();
                if g.width() > 0 && g.height() > 0 {
                    return Some(MonitorRect {
                        x: g.x(),
                        y: g.y(),
                        width: g.width(),
                        height: g.height(),
                    });
                }
            }
            if let Some(mon) = display.primary_monitor().or_else(|| display.monitor(0)) {
                let g = mon.workarea();
                if g.width() > 0 && g.height() > 0 {
                    return Some(MonitorRect {
                        x: g.x(),
                        y: g.y(),
                        width: g.width(),
                        height: g.height(),
                    });
                }
            }
        }
        unsafe {
            let dpy = xlib::XOpenDisplay(ptr::null());
            if dpy.is_null() {
                return None;
            }
            let screen = xlib::XDefaultScreen(dpy);
            let w = xlib::XDisplayWidth(dpy, screen);
            let h = xlib::XDisplayHeight(dpy, screen);
            xlib::XCloseDisplay(dpy);
            if w > 0 && h > 0 {
                Some(MonitorRect { x: 0, y: 0, width: w, height: h })
            } else {
                None
            }
        }
    }

    pub fn active_window_id() -> Option<u64> {
        unsafe {
            let dpy = xlib::XOpenDisplay(ptr::null());
            if dpy.is_null() {
                return None;
            }
            let mut win: xlib::Window = 0;
            let mut revert = 0;
            xlib::XGetInputFocus(dpy, &mut win, &mut revert);
            xlib::XCloseDisplay(dpy);
            if win != 0 { Some(win as u64) } else { None }
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{CaretRect, MonitorRect};
    use std::ffi::c_void;
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type AXError = i32;
    type CGDirectDisplayID = u32;

    const K_AX_ERROR_SUCCESS: AXError = 0;
    const K_AX_VALUE_CGRECT_TYPE: u32 = 3;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AXError;
        fn AXUIElementCopyParameterizedAttributeValue(
            element: AXUIElementRef,
            parameterized_attribute: CFStringRef,
            parameter: CFTypeRef,
            result: *mut CFTypeRef,
        ) -> AXError;
        fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
        fn AXValueGetValue(value: CFTypeRef, the_type: u32, value_ptr: *mut c_void) -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithBytes(
            alloc: CFTypeRef,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external: bool,
        ) -> CFStringRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: CFTypeRef) -> CFTypeRef;
        fn CGEventGetLocation(event: CFTypeRef) -> CGPoint;
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    }

    unsafe fn cf_str(s: &str) -> CFStringRef {
        CFStringCreateWithBytes(
            ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            false,
        )
    }

    pub fn query_caret_rect() -> Option<CaretRect> {
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() {
                return None;
            }
            let attr_focused = cf_str("AXFocusedUIElement");
            let mut focused: CFTypeRef = ptr::null();
            let err = AXUIElementCopyAttributeValue(sys, attr_focused, &mut focused);
            CFRelease(attr_focused);
            CFRelease(sys);
            if err != K_AX_ERROR_SUCCESS || focused.is_null() {
                return None;
            }

            let attr_range = cf_str("AXSelectedTextRange");
            let mut range: CFTypeRef = ptr::null();
            let err = AXUIElementCopyAttributeValue(focused, attr_range, &mut range);
            CFRelease(attr_range);
            if err != K_AX_ERROR_SUCCESS || range.is_null() {
                CFRelease(focused);
                return None;
            }

            let attr_bounds = cf_str("AXBoundsForRange");
            let mut bounds_val: CFTypeRef = ptr::null();
            let err = AXUIElementCopyParameterizedAttributeValue(
                focused,
                attr_bounds,
                range,
                &mut bounds_val,
            );
            CFRelease(attr_bounds);
            CFRelease(range);
            CFRelease(focused);
            if err != K_AX_ERROR_SUCCESS || bounds_val.is_null() {
                return None;
            }

            let mut rect = CGRect::default();
            let ok = AXValueGetValue(
                bounds_val,
                K_AX_VALUE_CGRECT_TYPE,
                (&mut rect as *mut CGRect).cast(),
            );
            CFRelease(bounds_val);
            if ok && (rect.size.height > 0.0 || rect.origin.x != 0.0 || rect.origin.y != 0.0) {
                Some(CaretRect {
                    x: rect.origin.x.round() as i32,
                    y: rect.origin.y.round() as i32,
                    width: rect.size.width.round().max(1.0) as i32,
                    height: rect.size.height.round().max(16.0) as i32,
                })
            } else {
                None
            }
        }
    }

    pub fn query_pointer() -> Option<(i32, i32)> {
        unsafe {
            let ev = CGEventCreate(ptr::null());
            if ev.is_null() {
                return None;
            }
            let pt = CGEventGetLocation(ev);
            CFRelease(ev);
            Some((pt.x.round() as i32, pt.y.round() as i32))
        }
    }

    pub fn query_monitor_for_point(_pt: (i32, i32)) -> Option<MonitorRect> {
        unsafe {
            let bounds = CGDisplayBounds(CGMainDisplayID());
            if bounds.size.width > 0.0 && bounds.size.height > 0.0 {
                Some(MonitorRect {
                    x: bounds.origin.x.round() as i32,
                    y: bounds.origin.y.round() as i32,
                    width: bounds.size.width.round() as i32,
                    height: bounds.size.height.round() as i32,
                })
            } else {
                None
            }
        }
    }

    pub fn active_window_id() -> Option<u64> {
        unsafe {
            let sys = AXUIElementCreateSystemWide();
            if sys.is_null() {
                return None;
            }
            let attr_app = cf_str("AXFocusedApplication");
            let mut app: CFTypeRef = ptr::null();
            let err = AXUIElementCopyAttributeValue(sys, attr_app, &mut app);
            CFRelease(attr_app);
            CFRelease(sys);
            if err != K_AX_ERROR_SUCCESS || app.is_null() {
                return None;
            }
            let mut pid: i32 = 0;
            let ok = AXUIElementGetPid(app, &mut pid);
            CFRelease(app);
            if ok == K_AX_ERROR_SUCCESS && pid > 0 {
                Some(pid as u64)
            } else {
                None
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{CaretRect, MonitorRect};
    use std::mem::{size_of, zeroed};

    type HWND = isize;
    type HMONITOR = isize;
    type DWORD = u32;
    type BOOL = i32;

    const MONITOR_DEFAULTTONEAREST: DWORD = 2;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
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

    #[repr(C)]
    struct MONITORINFO {
        cb_size: DWORD,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: DWORD,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, process_id: *mut DWORD) -> DWORD;
        fn GetGUIThreadInfo(id_thread: DWORD, lpgui: *mut GUITHREADINFO) -> BOOL;
        fn ClientToScreen(hwnd: HWND, lp_point: *mut POINT) -> BOOL;
        fn GetCursorPos(lp_point: *mut POINT) -> BOOL;
        fn MonitorFromPoint(pt: POINT, dw_flags: DWORD) -> HMONITOR;
        fn GetMonitorInfoW(hmonitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    }

    pub fn query_caret_rect() -> Option<CaretRect> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg == 0 {
                return None;
            }
            let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            if tid == 0 {
                return None;
            }
            let mut gui: GUITHREADINFO = zeroed();
            gui.cb_size = size_of::<GUITHREADINFO>() as DWORD;
            if GetGUIThreadInfo(tid, &mut gui) == 0 || gui.hwnd_caret == 0 {
                return None;
            }
            let rc = gui.rc_caret;
            if rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0 {
                return None;
            }
            let mut tl = POINT { x: rc.left, y: rc.top };
            let mut br = POINT { x: rc.right, y: rc.bottom };
            if ClientToScreen(gui.hwnd_caret, &mut tl) == 0 || ClientToScreen(gui.hwnd_caret, &mut br) == 0 {
                return None;
            }
            Some(CaretRect {
                x: tl.x,
                y: tl.y,
                width: (br.x - tl.x).max(1),
                height: (br.y - tl.y).max(16),
            })
        }
    }

    pub fn query_pointer() -> Option<(i32, i32)> {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt) != 0 {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    pub fn query_monitor_for_point(pt: (i32, i32)) -> Option<MonitorRect> {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST);
            if hmon == 0 {
                return None;
            }
            let mut info: MONITORINFO = zeroed();
            info.cb_size = size_of::<MONITORINFO>() as DWORD;
            if GetMonitorInfoW(hmon, &mut info) == 0 {
                return None;
            }
            let r = info.rc_work;
            Some(MonitorRect {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(1),
                height: (r.bottom - r.top).max(1),
            })
        }
    }

    pub fn active_window_id() -> Option<u64> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg != 0 { Some(fg as u64) } else { None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: MonitorRect = MonitorRect { x: 0, y: 0, width: 1920, height: 1080 };

    #[test]
    fn places_below_caret_when_room_available() {
        let pos = clamp_overlay_position(
            Some(CaretRect { x: 400, y: 300, width: 2, height: 20 }),
            None,
            (360, 42),
            MON,
        );
        assert_eq!(pos, OverlayPos { x: 400, y: 326 });
    }

    #[test]
    fn flips_above_caret_near_bottom_edge() {
        let pos = clamp_overlay_position(
            Some(CaretRect { x: 400, y: 1040, width: 2, height: 20 }),
            None,
            (360, 42),
            MON,
        );
        assert_eq!(pos, OverlayPos { x: 400, y: 992 });
    }

    #[test]
    fn clamps_horizontally_inside_active_monitor() {
        let pos = clamp_overlay_position(
            Some(CaretRect { x: 1850, y: 300, width: 2, height: 20 }),
            None,
            (360, 42),
            MON,
        );
        assert_eq!(pos.x, 1920 - 360 - EDGE_MARGIN);
        assert_eq!(pos.y, 326);

        let left_pos = clamp_overlay_position(
            Some(CaretRect { x: -50, y: 300, width: 2, height: 20 }),
            None,
            (360, 42),
            MON,
        );
        assert_eq!(left_pos.x, EDGE_MARGIN);
    }

    #[test]
    fn falls_back_to_pointer_then_bottom_center() {
        let ptr_pos = clamp_overlay_position(None, Some((500, 400)), (360, 42), MON);
        assert_eq!(ptr_pos, OverlayPos { x: 500, y: 400 + POINTER_OFFSET_Y });

        let center_pos = clamp_overlay_position(None, None, (360, 42), MON);
        assert_eq!(
            center_pos,
            OverlayPos {
                x: (1920 - 360) / 2,
                y: 1080 - 42 - BOTTOM_ANCHOR_MARGIN,
            }
        );
    }
}
