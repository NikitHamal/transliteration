//! Non-focus-stealing floating candidate popup window built on the existing `tao` event loop.
//!
//! Displays up to 5 ranked Devanagari candidates with `1`-`5` shortcut badges and active selection
//! highlighting, using native platform text shaping (GDI on Windows, CoreText/AppKit on macOS,
//! Pango/GTK3 on Linux) so Devanagari conjuncts and matras render accurately.

use crate::caret::{caret_anchor, clamp_to_work_area, monitor_metrics_for, CaretAnchor, MonitorMetrics, WorkArea};
#[cfg(not(target_os = "windows"))]
use tao::dpi::{LogicalPosition, LogicalSize};
#[cfg(target_os = "windows")]
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder};

pub const POPUP_WINDOW_TITLE: &str = "Nepali Candidates";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupModel {
    pub roman: String,
    pub candidates: Vec<String>,
    pub selected: usize,
    pub preeti: bool,
}

impl PopupModel {
    pub fn new(roman: String, mut candidates: Vec<String>, selected: usize, preeti: bool) -> Self {
        candidates.truncate(5);
        let sel = if candidates.is_empty() {
            0
        } else {
            selected.min(candidates.len() - 1)
        };
        Self { roman, candidates, selected: sel, preeti }
    }

    /// Computes compact popup dimensions in logical pixels.
    pub fn dimensions(&self) -> (u32, u32) {
        let header_chars = self.roman.chars().count() + if self.preeti { 10 } else { 0 };
        let max_chars = self
            .candidates
            .iter()
            .map(|c| c.chars().count())
            .max()
            .unwrap_or(4)
            .max(header_chars);
        let width = (max_chars as u32 * 14 + 88).clamp(180, 380);
        let rows = self.candidates.len().max(1) as u32;
        let height = 28 + rows * 28 + 10;
        (width, height)
    }

    /// Header text for Windows GDI popup rendering (and cross-platform tests).
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub fn windows_header_text(&self) -> String {
        if self.preeti {
            format!("{}  [Preeti]  (1-5 / Space / Esc)", self.roman)
        } else {
            format!("{}  (1-5 / Space / Esc)", self.roman)
        }
    }

    /// Computes popup dimensions scaled to physical pixels for a monitor DPI `scale_factor`.
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub fn scaled_dimensions(&self, scale_factor: f64) -> (i32, i32) {
        let (w, h) = self.dimensions();
        let sf = scale_factor.max(1.0);
        (((w as f64) * sf).round() as i32, ((h as f64) * sf).round() as i32)
    }

    /// Plain-text representation for debugging and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn format_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.candidates.len() + 1);
        if self.preeti {
            lines.push(format!("  {}  [Preeti]   (Esc: keep)", self.roman));
        } else {
            lines.push(format!("  {}   (Esc: keep)", self.roman));
        }
        for (i, c) in self.candidates.iter().enumerate() {
            let marker = if i == self.selected { "▸" } else { " " };
            lines.push(format!("{marker} {}. {c}", i + 1));
        }
        lines
    }
}

pub struct CandidatePopup {
    window: Window,
    visible: bool,
    #[cfg(target_os = "linux")]
    label: gtk::Label,
    #[cfg(target_os = "macos")]
    ui: macos_ui::MacPopupUi,
}

impl CandidatePopup {
    pub fn new<T>(target: &EventLoopWindowTarget<T>) -> Result<Self, String> {
        let window = WindowBuilder::new()
            .with_title(POPUP_WINDOW_TITLE)
            .with_decorations(false)
            .with_always_on_top(true)
            .with_resizable(false)
            .with_focused(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(220.0, 170.0))
            .build(target)
            .map_err(|e| format!("cannot create popup window: {e}"))?;

        #[cfg(target_os = "windows")]
        windows_ui::configure_non_activating(&window);

        #[cfg(target_os = "macos")]
        let ui = macos_ui::configure_non_activating(&window);

        #[cfg(target_os = "linux")]
        let label = linux_ui::configure_non_activating(&window);

        Ok(Self {
            window,
            visible: false,
            #[cfg(target_os = "linux")]
            label,
            #[cfg(target_os = "macos")]
            ui,
        })
    }

    pub fn show(&mut self, model: &PopupModel) {
        if model.candidates.is_empty() {
            self.hide();
            return;
        }
        let anchor = caret_anchor().unwrap_or(CaretAnchor { x: 240, y: 240, line_height: 22 });
        let metrics = monitor_metrics_for(anchor).unwrap_or(MonitorMetrics {
            work_area: WorkArea { left: 0, top: 0, right: 1920, bottom: 1080 },
            scale_factor: 1.0,
        });

        #[cfg(target_os = "windows")]
        {
            let (phys_w, phys_h) = model.scaled_dimensions(metrics.scale_factor);
            let (x, y) = clamp_to_work_area(anchor, phys_w, phys_h, metrics.work_area);
            windows_ui::show_and_paint(
                &self.window,
                model,
                x,
                y,
                phys_w,
                phys_h,
                metrics.scale_factor,
            );
            self.visible = true;
        }

        #[cfg(target_os = "macos")]
        {
            let (w, h) = model.dimensions();
            let (x, y) = clamp_to_work_area(anchor, w as i32, h as i32, metrics.work_area);
            self.window.set_inner_size(LogicalSize::new(w as f64, h as f64));
            self.window.set_outer_position(LogicalPosition::new(x as f64, y as f64));
            macos_ui::show_and_update(&self.window, &self.ui, model, w as f64, h as f64);
            self.visible = true;
        }

        #[cfg(target_os = "linux")]
        {
            let (w, h) = model.dimensions();
            let (x, y) = clamp_to_work_area(anchor, w as i32, h as i32, metrics.work_area);
            self.window.set_inner_size(LogicalSize::new(w as f64, h as f64));
            self.window.set_outer_position(LogicalPosition::new(x as f64, y as f64));
            linux_ui::show_and_update(&self.window, &self.label, model);
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        #[cfg(target_os = "windows")]
        windows_ui::hide(&self.window);
        #[cfg(target_os = "macos")]
        macos_ui::hide(&self.window);
        #[cfg(target_os = "linux")]
        linux_ui::hide(&self.window);
    }
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::PopupModel;
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;
    use tao::window::Window;

    fn escape_pango(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
        }
        out
    }

    pub fn build_markup(model: &PopupModel) -> String {
        let badge = if model.preeti {
            " <span background='#4f46e5' foreground='#fef08a' size='small'><b> Preeti </b></span>"
        } else {
            ""
        };
        let mut s = format!(
            "<span foreground='#94a3b8' size='small'><b>{}</b>{}  (1-5 / Space / Esc)</span>",
            escape_pango(&model.roman),
            badge
        );
        for (i, c) in model.candidates.iter().enumerate() {
            let esc = escape_pango(c);
            if i == model.selected {
                s.push_str(&format!(
                    "\n<span background='#2563eb' foreground='#ffffff' size='large'><b> {}. {} </b></span>",
                    i + 1,
                    esc
                ));
            } else {
                s.push_str(&format!(
                    "\n<span foreground='#e2e8f0' size='large'> {}. {} </span>",
                    i + 1,
                    esc
                ));
            }
        }
        s
    }

    pub fn configure_non_activating(window: &Window) -> gtk::Label {
        let gtk_win = window.gtk_window();
        gtk_win.set_accept_focus(false);
        gtk_win.set_focus_on_map(false);
        gtk_win.set_skip_taskbar_hint(true);
        gtk_win.set_skip_pager_hint(true);
        gtk_win.set_decorated(false);
        gtk_win.set_keep_above(true);
        gtk_win.set_type_hint(gtk::gdk::WindowTypeHint::PopupMenu);

        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(
            b"window { background-color: #1e293b; border: 1px solid #475569; border-radius: 8px; }
              label { padding: 8px 12px; color: #f8fafc; }",
        );
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_yalign(0.0);
        label.set_use_markup(true);

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&label, true, true, 0);
        } else {
            gtk_win.add(&label);
        }
        label
    }

    pub fn show_and_update(window: &Window, label: &gtk::Label, model: &PopupModel) {
        label.set_markup(&build_markup(model));
        let gtk_win = window.gtk_window();
        gtk_win.show_all();
    }

    pub fn hide(window: &Window) {
        window.gtk_window().hide();
    }
}

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::PopupModel;
    use std::ffi::c_void;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;

    type HWND = *mut c_void;
    type HDC = *mut c_void;
    type HGDIOBJ = *mut c_void;
    type HBRUSH = *mut c_void;
    type HFONT = *mut c_void;

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOPMOST: isize = 0x0000_0008;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;
    const HWND_TOPMOST: HWND = (-1isize) as HWND;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SW_HIDE: i32 = 0;
    const TRANSPARENT: i32 = 1;
    const DT_LEFT: u32 = 0x0000;
    const DT_VCENTER: u32 = 0x0004;
    const DT_SINGLELINE: u32 = 0x0020;

    #[repr(C)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, index: i32, new_long: isize) -> isize;
        fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
        fn GetDC(hwnd: HWND) -> HDC;
        fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        fn FillRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
        fn FrameRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
        fn DrawTextW(hdc: HDC, text: *const u16, count: i32, rect: *mut RECT, format: u32) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> HBRUSH;
        fn CreateFontW(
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
        fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
        fn DeleteObject(obj: HGDIOBJ) -> i32;
        fn SetBkMode(hdc: HDC, mode: i32) -> i32;
        fn SetTextColor(hdc: HDC, color: u32) -> u32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn configure_non_activating(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        // SAFETY: Valid HWND from tao Window.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
        }
    }

    pub fn show_and_paint(
        window: &Window,
        model: &PopupModel,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        scale: f64,
    ) {
        let hwnd = window.hwnd() as HWND;
        let sf = scale.max(1.0);
        let px = |logical: i32| ((logical as f64) * sf).round() as i32;

        // SAFETY: Valid HWND and GDI resources released before returning.
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let hdc = GetDC(hwnd);
            if hdc.is_null() {
                return;
            }
            let bg_brush = CreateSolidBrush(0x003B_291E); // #1e293b (BGR)
            let border_brush = CreateSolidBrush(0x0069_5547); // #475569 (BGR)
            let sel_brush = CreateSolidBrush(0x00EB_6325); // #2563eb (BGR)
            let full = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(hdc, &full, bg_brush);
            FrameRect(hdc, &full, border_brush);

            let face = wide("Nirmala UI");
            let hdr_font = CreateFontW(
                -px(13).max(10),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                face.as_ptr(),
            );
            let row_font = CreateFontW(
                -px(16).max(12),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                face.as_ptr(),
            );
            let old_font = SelectObject(hdc, hdr_font);
            SetBkMode(hdc, TRANSPARENT);

            // Header
            SetTextColor(hdc, 0x00B8_A394); // #94a3b8 (BGR)
            let mut hdr_rect = RECT {
                left: px(10),
                top: px(4),
                right: w - px(10),
                bottom: px(26),
            };
            let hdr = wide(&model.windows_header_text());
            DrawTextW(hdc, hdr.as_ptr(), (hdr.len() - 1) as i32, &mut hdr_rect, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            // Candidate rows
            SelectObject(hdc, row_font);
            let row_start = px(28);
            let row_step = px(28);
            let row_h = px(26);
            let pad_x = px(6);
            for (i, cand) in model.candidates.iter().enumerate() {
                let top = row_start + (i as i32) * row_step;
                let mut row = RECT { left: pad_x, top, right: w - pad_x, bottom: top + row_h };
                if i == model.selected {
                    FillRect(hdc, &row, sel_brush);
                    SetTextColor(hdc, 0x00FF_FFFF);
                } else {
                    SetTextColor(hdc, 0x00F0_E8E2); // #e2e8f0 (BGR)
                }
                row.left += pad_x;
                let txt = wide(&format!("{}. {cand}", i + 1));
                DrawTextW(hdc, txt.as_ptr(), (txt.len() - 1) as i32, &mut row, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            }

            SelectObject(hdc, old_font);
            DeleteObject(hdr_font);
            DeleteObject(row_font);
            DeleteObject(bg_brush);
            DeleteObject(border_brush);
            DeleteObject(sel_brush);
            ReleaseDC(hwnd, hdc);
        }
    }

    pub fn hide(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::PopupModel;
    use std::ffi::{c_char, c_void, CString};
    use tao::platform::macos::WindowExtMacOS;
    use tao::window::Window;

    type Id = *mut c_void;
    type Sel = *const c_void;

    const MAX_ROWS: usize = 5;

    pub struct MacPopupUi {
        header: Id,
        rows: [(Id, Id); MAX_ROWS],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
    }

    unsafe fn sel(name: &str) -> Sel {
        let c = CString::new(name).unwrap();
        sel_registerName(c.as_ptr())
    }

    unsafe fn cls(name: &str) -> Id {
        let c = CString::new(name).unwrap();
        objc_getClass(c.as_ptr())
    }

    unsafe fn msg_id(obj: Id, s: Sel) -> Id {
        let f: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    unsafe fn msg_void(obj: Id, s: Sel) {
        let f: extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s);
    }

    unsafe fn msg_void_bool(obj: Id, s: Sel, v: bool) {
        let f: extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, if v { 1 } else { 0 });
    }

    unsafe fn msg_void_isize(obj: Id, s: Sel, v: isize) {
        let f: extern "C" fn(Id, Sel, isize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_void_usize(obj: Id, s: Sel, v: usize) {
        let f: extern "C" fn(Id, Sel, usize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_void_f64(obj: Id, s: Sel, v: f64) {
        let f: extern "C" fn(Id, Sel, f64) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_void_id(obj: Id, s: Sel, v: Id) {
        let f: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_id_f64(obj: Id, s: Sel, v: f64) -> Id {
        let f: extern "C" fn(Id, Sel, f64) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v)
    }

    unsafe fn msg_id_rgba(obj: Id, s: Sel, r: f64, g: f64, b: f64, a: f64) -> Id {
        let f: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r, g, b, a)
    }

    unsafe fn msg_id_rect(obj: Id, s: Sel, r: NSRect) -> Id {
        let f: extern "C" fn(Id, Sel, NSRect) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r)
    }

    unsafe fn msg_void_rect(obj: Id, s: Sel, r: NSRect) {
        let f: extern "C" fn(Id, Sel, NSRect) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r);
    }

    unsafe fn ns_string(s: &str) -> Id {
        let c = CString::new(s).unwrap_or_else(|_| CString::new("").unwrap());
        let f: extern "C" fn(Id, Sel, *const c_char) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(cls("NSString"), sel("stringWithUTF8String:"), c.as_ptr())
    }

    unsafe fn ns_color(r: u8, g: u8, b: u8, a: f64) -> Id {
        msg_id_rgba(
            cls("NSColor"),
            sel("colorWithSRGBRed:green:blue:alpha:"),
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
            a,
        )
    }

    unsafe fn cg_color(r: u8, g: u8, b: u8, a: f64) -> Id {
        msg_id(ns_color(r, g, b, a), sel("CGColor"))
    }

    unsafe fn make_label(frame: NSRect, font: Id, color: Id) -> Id {
        let tf = msg_id_rect(msg_id(cls("NSTextField"), sel("alloc")), sel("initWithFrame:"), frame);
        msg_void_bool(tf, sel("setEditable:"), false);
        msg_void_bool(tf, sel("setSelectable:"), false);
        msg_void_bool(tf, sel("setBezeled:"), false);
        msg_void_bool(tf, sel("setDrawsBackground:"), false);
        msg_void_id(tf, sel("setFont:"), font);
        msg_void_id(tf, sel("setTextColor:"), color);
        // NSLineBreakByTruncatingTail = 4
        msg_void_usize(tf, sel("setLineBreakMode:"), 4);
        msg_void_isize(tf, sel("setMaximumNumberOfLines:"), 1);
        tf
    }

    pub fn configure_non_activating(window: &Window) -> MacPopupUi {
        let ns_win = window.ns_window() as Id;
        unsafe {
            // NSFloatingWindowLevel = 3
            msg_void_isize(ns_win, sel("setLevel:"), 3);
            // CanJoinAllSpaces (1 << 0) | FullScreenAuxiliary (1 << 8)
            msg_void_usize(ns_win, sel("setCollectionBehavior:"), (1 << 0) | (1 << 8));
            msg_void_bool(ns_win, sel("setIgnoresMouseEvents:"), true);
            msg_void_bool(ns_win, sel("setOpaque:"), false);
            msg_void_id(ns_win, sel("setBackgroundColor:"), msg_id(cls("NSColor"), sel("clearColor")));
            msg_void_bool(ns_win, sel("setHasShadow:"), true);

            // Layer-backed dark rounded container matching GTK3 and Win32 (#1e293b surface, #475569 border).
            let content = msg_id(ns_win, sel("contentView"));
            msg_void_bool(content, sel("setWantsLayer:"), true);
            let layer = msg_id(content, sel("layer"));
            if !layer.is_null() {
                msg_void_id(layer, sel("setBackgroundColor:"), cg_color(0x1e, 0x29, 0x3b, 1.0));
                msg_void_id(layer, sel("setBorderColor:"), cg_color(0x47, 0x55, 0x69, 1.0));
                msg_void_f64(layer, sel("setBorderWidth:"), 1.0);
                msg_void_f64(layer, sel("setCornerRadius:"), 8.0);
                msg_void_bool(layer, sel("setMasksToBounds:"), true);
            }

            let zero = NSRect {
                origin: NSPoint { x: 0.0, y: 0.0 },
                size: NSSize { width: 100.0, height: 20.0 },
            };
            let hdr_font = msg_id_f64(cls("NSFont"), sel("boldSystemFontOfSize:"), 11.0);
            let row_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 15.0);
            let hdr_color = ns_color(0x94, 0xa3, 0xb8, 1.0);
            let row_color = ns_color(0xe2, 0xe8, 0xf0, 1.0);

            let header = make_label(zero, hdr_font, hdr_color);
            msg_void_id(content, sel("addSubview:"), header);

            let mut rows = [(std::ptr::null_mut(), std::ptr::null_mut()); MAX_ROWS];
            for slot in &mut rows {
                let row_view = msg_id_rect(
                    msg_id(cls("NSView"), sel("alloc")),
                    sel("initWithFrame:"),
                    zero,
                );
                msg_void_bool(row_view, sel("setWantsLayer:"), true);
                let row_layer = msg_id(row_view, sel("layer"));
                if !row_layer.is_null() {
                    msg_void_f64(row_layer, sel("setCornerRadius:"), 5.0);
                    msg_void_bool(row_layer, sel("setMasksToBounds:"), true);
                }
                let label = make_label(zero, row_font, row_color);
                msg_void_id(row_view, sel("addSubview:"), label);
                msg_void_id(content, sel("addSubview:"), row_view);
                *slot = (row_view, label);
            }

            MacPopupUi { header, rows }
        }
    }

    pub fn show_and_update(
        window: &Window,
        ui: &MacPopupUi,
        model: &PopupModel,
        w: f64,
        h: f64,
    ) {
        let ns_win = window.ns_window() as Id;
        unsafe {
            let hdr_frame = NSRect {
                origin: NSPoint { x: 10.0, y: (h - 24.0).max(4.0) },
                size: NSSize { width: (w - 20.0).max(80.0), height: 18.0 },
            };
            msg_void_rect(ui.header, sel("setFrame:"), hdr_frame);
            msg_void_id(
                ui.header,
                sel("setStringValue:"),
                ns_string(&format!("{}  (1-5 / Space / Esc)", model.roman)),
            );

            let sel_bg = cg_color(0x25, 0x63, 0xeb, 1.0); // #2563eb
            let clear_bg = cg_color(0, 0, 0, 0.0);
            let sel_fg = ns_color(0xff, 0xff, 0xff, 1.0);
            let normal_fg = ns_color(0xe2, 0xe8, 0xf0, 1.0);

            for (i, &(row_view, label)) in ui.rows.iter().enumerate() {
                if let Some(cand) = model.candidates.get(i) {
                    msg_void_bool(row_view, sel("setHidden:"), false);
                    let row_y = (h - 28.0 - ((i + 1) as f64) * 28.0 + 2.0).max(4.0);
                    let row_frame = NSRect {
                        origin: NSPoint { x: 6.0, y: row_y },
                        size: NSSize { width: (w - 12.0).max(80.0), height: 26.0 },
                    };
                    let lbl_frame = NSRect {
                        origin: NSPoint { x: 8.0, y: 3.0 },
                        size: NSSize { width: (w - 28.0).max(60.0), height: 20.0 },
                    };
                    msg_void_rect(row_view, sel("setFrame:"), row_frame);
                    msg_void_rect(label, sel("setFrame:"), lbl_frame);
                    msg_void_id(
                        label,
                        sel("setStringValue:"),
                        ns_string(&format!("{}. {cand}", i + 1)),
                    );

                    let row_layer = msg_id(row_view, sel("layer"));
                    if i == model.selected {
                        if !row_layer.is_null() {
                            msg_void_id(row_layer, sel("setBackgroundColor:"), sel_bg);
                        }
                        msg_void_id(label, sel("setTextColor:"), sel_fg);
                    } else {
                        if !row_layer.is_null() {
                            msg_void_id(row_layer, sel("setBackgroundColor:"), clear_bg);
                        }
                        msg_void_id(label, sel("setTextColor:"), normal_fg);
                    }
                } else {
                    msg_void_bool(row_view, sel("setHidden:"), true);
                }
            }

            // orderFrontRegardless shows the popup without activating or stealing keyboard focus
            msg_void(ns_win, sel("orderFrontRegardless"));
        }
    }

    pub fn hide(window: &Window) {
        let ns_win = window.ns_window() as Id;
        unsafe {
            msg_void_id(ns_win, sel("orderOut:"), std::ptr::null_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_window_title_is_user_facing() {
        assert_eq!(POPUP_WINDOW_TITLE, "Nepali Candidates");
        assert!(!POPUP_WINDOW_TITLE.contains("TransliterationLM"));
    }

    #[test]
    fn popup_model_bounds_candidates_and_selection() {
        let m = PopupModel::new(
            "namaste".into(),
            vec!["नमस्ते".into(), "नमश्ते".into(), "नमास्ते".into(), "नमस्त".into(), "नम्स्ते".into(), "extra".into()],
            99,
            false,
        );
        assert_eq!(m.candidates.len(), 5);
        assert_eq!(m.selected, 4);
        assert!(!m.preeti);
        let (w, h) = m.dimensions();
        assert!(w >= 180 && h >= 150);
        let lines = m.format_lines();
        assert_eq!(lines.len(), 6);
        assert!(!lines[0].contains("Preeti"));
        assert!(lines[5].starts_with("▸ 5."));
        assert!(!m.windows_header_text().contains("Preeti"));
    }

    #[test]
    fn popup_model_shows_preeti_badge_in_headers() {
        let m = PopupModel::new("namaste".into(), vec!["नमस्ते".into()], 0, true);
        assert!(m.preeti);
        let lines = m.format_lines();
        assert!(lines[0].contains("[Preeti]"), "macOS header should show Preeti badge: {}", lines[0]);
        assert!(
            m.windows_header_text().contains("[Preeti]"),
            "Windows header should show Preeti badge: {}",
            m.windows_header_text()
        );
        #[cfg(target_os = "linux")]
        {
            let markup = linux_ui::build_markup(&m);
            assert!(markup.contains("Preeti"), "Linux Pango header should show Preeti badge: {markup}");
            let uni = PopupModel::new("namaste".into(), vec!["नमस्ते".into()], 0, false);
            assert!(!linux_ui::build_markup(&uni).contains("Preeti"));
        }
    }

    #[test]
    fn popup_model_scaled_dimensions_match_dpi_factors() {
        let m = PopupModel::new("namaste".into(), vec!["नमस्ते".into(), "नमश्ते".into()], 0, false);
        let (lw, lh) = m.dimensions();
        assert_eq!(m.scaled_dimensions(1.0), (lw as i32, lh as i32));
        assert_eq!(
            m.scaled_dimensions(1.25),
            (((lw as f64) * 1.25).round() as i32, ((lh as f64) * 1.25).round() as i32)
        );
        assert_eq!(
            m.scaled_dimensions(1.5),
            (((lw as f64) * 1.5).round() as i32, ((lh as f64) * 1.5).round() as i32)
        );
        assert_eq!(m.scaled_dimensions(2.0), ((lw * 2) as i32, (lh * 2) as i32));
    }
}
