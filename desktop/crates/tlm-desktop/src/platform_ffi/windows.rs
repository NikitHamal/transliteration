//! Shared Windows GDI32 and User32 FFI bindings and helpers.

use std::ffi::c_void;

pub(crate) type HWND = *mut c_void;
pub(crate) type HDC = *mut c_void;
pub(crate) type HGDIOBJ = *mut c_void;
pub(crate) type HBRUSH = *mut c_void;
pub(crate) type HFONT = *mut c_void;

pub(crate) const TRANSPARENT: i32 = 1;
pub(crate) const DT_LEFT: u32 = 0x0000;
pub(crate) const DT_CENTER: u32 = 0x0001;
pub(crate) const DT_VCENTER: u32 = 0x0004;
pub(crate) const DT_SINGLELINE: u32 = 0x0020;
pub(crate) const DT_END_ELLIPSIS: u32 = 0x0000_8000;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(crate) struct RECT {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

#[repr(C)]
pub(crate) struct PAINTSTRUCT {
    pub(crate) hdc: HDC,
    pub(crate) f_erase: i32,
    pub(crate) rc_paint: RECT,
    pub(crate) f_restore: i32,
    pub(crate) f_inc_update: i32,
    pub(crate) rgb_reserved: [u8; 32],
}

#[link(name = "user32")]
extern "system" {
    pub(crate) fn GetDC(hwnd: HWND) -> HDC;
    pub(crate) fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    pub(crate) fn FillRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    pub(crate) fn DrawTextW(
        hdc: HDC,
        text: *const u16,
        count: i32,
        rect: *mut RECT,
        format: u32,
    ) -> i32;
    pub(crate) fn BeginPaint(hwnd: HWND, lp_paint: *mut PAINTSTRUCT) -> HDC;
    pub(crate) fn EndPaint(hwnd: HWND, lp_paint: *const PAINTSTRUCT) -> i32;
    pub(crate) fn InvalidateRect(hwnd: HWND, lp_rect: *const RECT, b_erase: i32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    pub(crate) fn CreateSolidBrush(color: u32) -> HBRUSH;
    pub(crate) fn CreateFontW(
        height: i32,
        width: i32,
        esc: i32,
        orient: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out_prec: u32,
        clip_prec: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> HFONT;
    pub(crate) fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
    pub(crate) fn DeleteObject(obj: HGDIOBJ) -> i32;
    pub(crate) fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    pub(crate) fn SetTextColor(hdc: HDC, color: u32) -> u32;
}

/// Encodes a Rust string slice as a null-terminated UTF-16 buffer for Win32 `*W` APIs.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
