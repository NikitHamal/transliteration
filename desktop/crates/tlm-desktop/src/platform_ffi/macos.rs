//! Shared macOS Objective-C runtime FFI bindings and `objc_msgSend` trampolines.

use std::ffi::{c_char, c_void, CString};

pub(crate) type Id = *mut c_void;
pub(crate) type Sel = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NSPoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NSSize {
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NSRect {
    pub(crate) origin: NSPoint,
    pub(crate) size: NSSize,
}

#[link(name = "objc")]
extern "C" {
    pub(crate) fn objc_getClass(name: *const c_char) -> Id;
    pub(crate) fn sel_registerName(name: *const c_char) -> Sel;
    pub(crate) fn objc_msgSend();
    pub(crate) fn objc_autoreleasePoolPush() -> *mut c_void;
    pub(crate) fn objc_autoreleasePoolPop(pool: *mut c_void);
    pub(crate) fn objc_allocateClassPair(
        superclass: Id,
        name: *const c_char,
        extra_bytes: usize,
    ) -> Id;
    pub(crate) fn objc_registerClassPair(cls: Id);
    pub(crate) fn class_addMethod(
        cls: Id,
        name: Sel,
        imp: *const c_void,
        types: *const c_char,
    ) -> i8;
}

/// Registers an Objective-C selector by name.
///
/// # Safety
/// `name` must not contain interior NUL bytes (otherwise this panics). The returned
/// selector pointer is owned by the Objective-C runtime for the lifetime of the process.
pub(crate) unsafe fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    sel_registerName(c.as_ptr())
}

/// Looks up an Objective-C class by name.
///
/// # Safety
/// `name` must not contain interior NUL bytes (otherwise this panics). Callers must
/// check for a null return value when the class may not be loaded.
pub(crate) unsafe fn cls(name: &str) -> Id {
    let c = CString::new(name).unwrap();
    objc_getClass(c.as_ptr())
}

/// Sends a zero-argument Objective-C message returning an object pointer (`Id`).
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector whose method signature takes no extra arguments and returns an `Id`.
pub(crate) unsafe fn msg_id(obj: Id, s: Sel) -> Id {
    let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s)
}

/// Sends a zero-argument Objective-C message returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector whose method signature takes no extra arguments and returns `void`.
pub(crate) unsafe fn msg_void(obj: Id, s: Sel) {
    let f: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s);
}

/// Sends an Objective-C message taking a `BOOL` (`i8`) argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `BOOL` argument and returning `void`.
pub(crate) unsafe fn msg_void_bool(obj: Id, s: Sel, v: bool) {
    let f: unsafe extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, if v { 1 } else { 0 });
}

/// Sends an Objective-C message taking an `NSInteger` (`isize`) argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `isize` argument and returning `void`.
pub(crate) unsafe fn msg_void_isize(obj: Id, s: Sel, v: isize) {
    let f: unsafe extern "C" fn(Id, Sel, isize) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, v);
}

/// Sends an Objective-C message taking an `NSUInteger` (`usize`) argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `usize` argument and returning `void`.
pub(crate) unsafe fn msg_void_usize(obj: Id, s: Sel, v: usize) {
    let f: unsafe extern "C" fn(Id, Sel, usize) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, v);
}

/// Sends an Objective-C message taking a `CGFloat` (`f64`) argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `f64` argument and returning `void`.
pub(crate) unsafe fn msg_void_f64(obj: Id, s: Sel, v: f64) {
    let f: unsafe extern "C" fn(Id, Sel, f64) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, v);
}

/// Sends an Objective-C message taking an object pointer (`Id`) argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), `s` must be a valid
/// selector expecting a single `Id` argument and returning `void`, and `v` must be valid
/// for that selector (or nil if allowed).
pub(crate) unsafe fn msg_void_id(obj: Id, s: Sel, v: Id) {
    let f: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, v);
}

/// Sends an Objective-C message taking a `CGFloat` (`f64`) argument and returning an `Id`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `f64` argument and returning an `Id`.
pub(crate) unsafe fn msg_id_f64(obj: Id, s: Sel, v: f64) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, v)
}

/// Sends an Objective-C message taking four `CGFloat` (`f64`) RGBA components and returning an `Id`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting four `f64` arguments and returning an `Id`.
pub(crate) unsafe fn msg_id_rgba(obj: Id, s: Sel, r: f64, g: f64, b: f64, a: f64) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, r, g, b, a)
}

/// Sends an Objective-C message taking an `NSRect` argument and returning an `Id`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `NSRect` argument and returning an `Id`.
pub(crate) unsafe fn msg_id_rect(obj: Id, s: Sel, r: NSRect) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, NSRect) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, r)
}

/// Sends an Objective-C message taking an `NSRect` argument and returning `void`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector expecting a single `NSRect` argument and returning `void`.
pub(crate) unsafe fn msg_void_rect(obj: Id, s: Sel, r: NSRect) {
    let f: unsafe extern "C" fn(Id, Sel, NSRect) = std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, r);
}

/// Sends a zero-argument Objective-C message returning an `NSPoint`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), and `s` must be a
/// valid selector taking no extra arguments and returning an `NSPoint`.
pub(crate) unsafe fn msg_point(obj: Id, s: Sel) -> NSPoint {
    let f: unsafe extern "C" fn(Id, Sel) -> NSPoint =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, s)
}

/// Sends an Objective-C message taking `(NSPoint, Id)` and returning an `NSPoint`.
///
/// # Safety
/// `obj` must be a valid Objective-C object/class pointer (or nil), `s` must be a valid
/// selector expecting `(NSPoint, Id)` and returning an `NSPoint`, and `from_view` must be
/// a valid `NSView` pointer or nil.
pub(crate) unsafe fn msg_convert_point(obj: Id, s: Sel, pt: NSPoint, from_view: Id) -> NSPoint {
    let f: unsafe extern "C" fn(Id, Sel, NSPoint, Id) -> NSPoint =
        std::mem::transmute(objc_msgSend as *const ());
    f(obj, s, pt, from_view)
}

/// Creates an autoreleased `NSString` from a UTF-8 Rust string slice.
///
/// # Safety
/// Must be called on a thread with an active Objective-C autorelease pool (such as the
/// AppKit main thread or inside an explicit `objc_autoreleasePoolPush`/`Pop` scope).
pub(crate) unsafe fn ns_string(s: &str) -> Id {
    let c = CString::new(s).unwrap_or_else(|_| CString::new("").unwrap());
    let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(cls("NSString"), sel("stringWithUTF8String:"), c.as_ptr())
}

/// Creates an autoreleased sRGB `NSColor` from 8-bit RGB channels and an alpha value.
///
/// # Safety
/// Must be called on a thread with an active Objective-C autorelease pool and AppKit loaded.
pub(crate) unsafe fn ns_color(r: u8, g: u8, b: u8, a: f64) -> Id {
    msg_id_rgba(
        cls("NSColor"),
        sel("colorWithSRGBRed:green:blue:alpha:"),
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
        a,
    )
}

/// Creates a `CGColor` from 8-bit sRGB channels and an alpha value via `-[NSColor CGColor]`.
///
/// # Safety
/// Must be called on a thread with an active Objective-C autorelease pool and AppKit loaded;
/// the returned `CGColor` pointer is owned by the autoreleased `NSColor` instance.
pub(crate) unsafe fn cg_color(r: u8, g: u8, b: u8, a: f64) -> Id {
    msg_id(ns_color(r, g, b, a), sel("CGColor"))
}

/// Objective-C `-[NSView isFlipped]` implementation returning `YES` (`1`) for top-left coordinates.
pub(crate) extern "C" fn view_is_flipped(_self: Id, _cmd: Sel) -> i8 {
    1
}
