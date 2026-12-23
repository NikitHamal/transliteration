//! Queries active text caret screen coordinates on Windows and macOS, with
//! active-window and pointer fallbacks when an application hides caret bounds.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretAnchor {
    pub x: i32,
    pub y: i32,
    pub line_height: i32,
}

/// Computes a screen position for a popup of size `(popup_w, popup_h)` near `anchor`,
/// clamping horizontally inside the screen and flipping above the caret if it would clip vertically.
pub fn clamp_to_work_area(
    anchor: CaretAnchor,
    popup_w: i32,
    popup_h: i32,
    screen_w: i32,
    screen_h: i32,
) -> (i32, i32) {
    let margin = 8;
    let max_x = (screen_w - popup_w - margin).max(margin);
    let x = anchor.x.clamp(margin, max_x);

    let below_y = anchor.y;
    let y = if below_y + popup_h + margin <= screen_h {
        below_y.max(margin)
    } else {
        // Flip above the caret line
        let above_y = anchor.y - anchor.line_height - popup_h - 8;
        above_y.max(margin)
    };
    (x, y)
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
    use super::CaretAnchor;
    use std::ffi::c_void;

    type HWND = *mut c_void;
    type DWORD = u32;
    type BOOL = i32;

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
    }

    pub fn caret_anchor() -> Option<CaretAnchor> {
        // SAFETY: All Win32 structs are properly initialized and sized.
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
                                let lh = (rc.bottom - rc.top).max(18);
                                return Some(CaretAnchor { x: pt.x, y: pt.y + 4, line_height: lh });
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
                        return Some(CaretAnchor { x: cur.x + 12, y: cur.y + 22, line_height: 22 });
                    }
                    return Some(CaretAnchor {
                        x: wr.left + 32,
                        y: (wr.bottom - 96).max(wr.top + 48),
                        line_height: 22,
                    });
                }
            }
            // Fallback 2: mouse pointer
            let mut cur = POINT::default();
            if GetCursorPos(&mut cur) != 0 {
                return Some(CaretAnchor { x: cur.x + 12, y: cur.y + 22, line_height: 22 });
            }
        }
        None
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::CaretAnchor;
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type AXValueRef = *const c_void;
    type CGEventRef = *const c_void;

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
                            if ok != 0 && (rect.size.height > 0.0 || rect.origin.x > 0.0 || rect.origin.y > 0.0) {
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
    use super::CaretAnchor;
    use gtk::gdk::prelude::*;

    pub fn caret_anchor() -> Option<CaretAnchor> {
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
    fn clamp_keeps_popup_on_screen_and_flips_near_bottom() {
        // Normal placement below caret
        let (x, y) = clamp_to_work_area(CaretAnchor { x: 200, y: 300, line_height: 20 }, 240, 120, 1920, 1080);
        assert_eq!((x, y), (200, 300));

        // Clamps right edge
        let (x, y) = clamp_to_work_area(CaretAnchor { x: 1850, y: 300, line_height: 20 }, 240, 120, 1920, 1080);
        assert_eq!((x, y), (1920 - 240 - 8, 300));

        // Flips above caret near bottom edge
        let (x, y) = clamp_to_work_area(CaretAnchor { x: 200, y: 1020, line_height: 20 }, 240, 120, 1920, 1080);
        assert_eq!(x, 200);
        assert_eq!(y, 1020 - 20 - 120 - 8);
    }
}
