//! Borderless, always-on-top, non-activating floating candidate bar window.
//!
//! Built on the existing `tao` event loop so `tlm-desktop` remains a single
//! lightweight binary with native Devanagari text shaping:
//! - Linux: GTK3 (`tao::platform::unix::WindowExtUnix`) with Pango/HarfBuzz
//! - Windows: Win32 GDI (`tao::platform::windows::WindowExtWindows`) with Nirmala UI
//! - macOS: AppKit (`tao::platform::macos::WindowExtMacOS`) with NSWindow floating panel

use crate::candidate::MAX_CANDIDATES;
use crate::caret::{self, OverlayPos};
use crate::AppEvent;
use std::sync::{Arc, Mutex};
#[cfg(target_os = "macos")]
use tao::dpi::LogicalPosition;
use tao::dpi::LogicalSize;
use tao::event::WindowEvent;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Window, WindowBuilder};

/// Shared screen-space rectangle `(x, y, w, h)` of the visible candidate bar,
/// used by the global mouse listener to ignore clicks inside the bar.
pub type SharedBounds = Arc<Mutex<Option<(i32, i32, i32, i32)>>>;
pub type ChipRect = (i32, i32, i32, i32);
pub type ChipLayout = ((i32, i32), Vec<ChipRect>);

pub struct CandidateOverlay {
    window: Window,
    bounds: SharedBounds,
    visible: bool,
    last_pos: Option<OverlayPos>,
    #[cfg(target_os = "linux")]
    linux: linux_ui::LinuxWidgets,
    #[cfg(not(target_os = "linux"))]
    chip_rects: Vec<(i32, i32, i32, i32)>,
    #[cfg(not(target_os = "linux"))]
    cursor_pos: (i32, i32),
    #[cfg(not(target_os = "linux"))]
    proxy: EventLoopProxy<AppEvent>,
}

impl CandidateOverlay {
    pub fn new(
        event_loop: &EventLoopWindowTarget<AppEvent>,
        proxy: EventLoopProxy<AppEvent>,
        bounds: SharedBounds,
    ) -> Result<Self, String> {
        #[allow(unused_mut)]
        let mut builder = WindowBuilder::new()
            .with_title("TransliterationLM Candidates")
            .with_decorations(false)
            .with_always_on_top(true)
            .with_focused(false)
            .with_focusable(false)
            .with_resizable(false)
            .with_visible(false)
            .with_visible_on_all_workspaces(true)
            .with_inner_size(LogicalSize::new(320.0, 42.0));

        #[cfg(target_os = "linux")]
        {
            use tao::platform::unix::WindowBuilderExtUnix;
            builder = builder.with_skip_taskbar(true);
        }

        #[cfg(target_os = "windows")]
        {
            use tao::platform::windows::WindowBuilderExtWindows;
            builder = builder.with_skip_taskbar(true);
        }

        let window = builder
            .build(event_loop)
            .map_err(|e| format!("cannot create candidate overlay window: {e}"))?;

        #[cfg(target_os = "linux")]
        let linux = linux_ui::setup(&window, proxy)?;

        #[cfg(target_os = "macos")]
        macos_ui::configure_non_activating(&window);

        #[cfg(target_os = "windows")]
        windows_ui::configure_non_activating(&window);

        Ok(Self {
            window,
            bounds,
            visible: false,
            last_pos: None,
            #[cfg(target_os = "linux")]
            linux,
            #[cfg(not(target_os = "linux"))]
            chip_rects: Vec::new(),
            #[cfg(not(target_os = "linux"))]
            cursor_pos: (0, 0),
            #[cfg(not(target_os = "linux"))]
            proxy,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show_or_update(
        &mut self,
        roman: &str,
        cands: &[String],
        selected: usize,
        reposition: bool,
    ) {
        if roman.is_empty() || cands.is_empty() {
            self.hide();
            return;
        }

        let was_visible = self.visible;

        #[cfg(target_os = "linux")]
        let size = linux_ui::update(&self.window, &self.linux, roman, cands, selected);

        #[cfg(target_os = "macos")]
        let size = {
            let (sz, rects) = macos_ui::update(&self.window, roman, cands, selected);
            self.chip_rects = rects;
            sz
        };

        #[cfg(target_os = "windows")]
        let size = {
            let (sz, rects) = windows_ui::update(&self.window, roman, cands, selected);
            self.chip_rects = rects;
            sz
        };

        let pos = match self.last_pos {
            Some(p) if !reposition && was_visible => p,
            _ => {
                let p = caret::resolve_overlay_position(size);
                self.last_pos = Some(p);
                p
            }
        };

        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use tao::platform::unix::WindowExtUnix;
            let gtk_win = self.window.gtk_window();
            gtk_win.resize(size.0, size.1);
            gtk_win.move_(pos.x, pos.y);
            if !was_visible {
                gtk_win.show();
            }
        }

        #[cfg(target_os = "macos")]
        {
            self.window.set_inner_size(LogicalSize::new(size.0 as f64, size.1 as f64));
            self.window.set_outer_position(LogicalPosition::new(pos.x as f64, pos.y as f64));
            macos_ui::show_no_activate(&self.window);
        }

        #[cfg(target_os = "windows")]
        {
            windows_ui::show_at_no_activate(&self.window, pos.x, pos.y, size.0, size.1);
        }

        self.visible = true;
        if let Ok(mut b) = self.bounds.lock() {
            *b = Some((pos.x, pos.y, size.0, size.1));
        }
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.last_pos = None;
        if let Ok(mut b) = self.bounds.lock() {
            *b = None;
        }
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use tao::platform::unix::WindowExtUnix;
            self.window.gtk_window().hide();
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.window.set_visible(false);
        }
    }

    /// Handles mouse events delivered by `tao` for non-Linux backends.
    #[allow(unused_variables)]
    pub fn handle_window_event(&mut self, event: &WindowEvent) {
        #[cfg(not(target_os = "linux"))]
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.scale_factor().max(1.0);
                self.cursor_pos = (
                    (position.x / scale).round() as i32,
                    (position.y / scale).round() as i32,
                );
            }
            WindowEvent::MouseInput {
                state: tao::event::ElementState::Pressed,
                button: tao::event::MouseButton::Left,
                ..
            } => {
                let (cx, cy) = self.cursor_pos;
                for (idx, &(rx, ry, rw, rh)) in self.chip_rects.iter().enumerate() {
                    if cx >= rx && cx < rx + rw && cy >= ry && cy < ry + rh {
                        let _ = self.proxy.send_event(AppEvent::ChipClicked(idx));
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn bounds_contain(bounds: &SharedBounds, x: i32, y: i32) -> bool {
    if let Ok(guard) = bounds.lock() {
        if let Some((bx, by, bw, bh)) = *guard {
            return x >= bx && x < bx + bw && y >= by && y < by + bh;
        }
    }
    false
}

/// Estimates chip layout rectangles `(x, y, w, h)` for fixed-height horizontal bars
/// (used by macOS/Windows rendering and click hit-testing).
#[allow(dead_code)]
pub fn compute_chip_layout(roman: &str, cands: &[String]) -> ChipLayout {
    const PAD_X: i32 = 8;
    const PAD_Y: i32 = 6;
    const GAP: i32 = 4;
    const CHIP_H: i32 = 30;
    const BAR_H: i32 = CHIP_H + PAD_Y * 2;

    let mut rects = Vec::with_capacity(cands.len() + 1);
    let mut x = PAD_X;
    for cand in cands.iter().take(MAX_CANDIDATES) {
        let chars = cand.chars().count() as i32;
        let w = (34 + chars * 11).clamp(56, 220);
        rects.push((x, PAD_Y, w, CHIP_H));
        x += w + GAP;
    }
    // Small divider gap before Roman fallback chip.
    x += 6;
    let roman_chars = roman.chars().count() as i32;
    let roman_w = (44 + roman_chars * 8).clamp(64, 200);
    rects.push((x, PAD_Y, roman_w, CHIP_H));
    x += roman_w + PAD_X;

    ((x, BAR_H), rects)
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::*;
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;

    const CSS: &str = r#"
window.tlm-overlay {
    background-color: #f5f3f7;
    border: 1px solid #c4c6d0;
    border-radius: 8px;
}
.tlm-bar {
    padding: 5px 7px;
    background-color: #f5f3f7;
    border: 1px solid #c4c6d0;
    border-radius: 8px;
}
.tlm-chip {
    padding: 4px 8px;
    border-radius: 6px;
    background-color: transparent;
}
.tlm-chip:hover {
    background-color: #e9e7ec;
}
.tlm-chip.tlm-selected {
    background-color: #185bbb;
}
.tlm-num {
    font-family: "Noto Sans", "DejaVu Sans", sans-serif;
    font-size: 11px;
    font-weight: 600;
    color: #5f6368;
    margin-right: 4px;
}
.tlm-word {
    font-family: "Noto Sans Devanagari", "Lohit Devanagari", "DejaVu Sans", sans-serif;
    font-size: 15px;
    font-weight: 500;
    color: #1b1b1f;
}
.tlm-chip.tlm-selected .tlm-num {
    color: #d8e2ff;
}
.tlm-chip.tlm-selected .tlm-word {
    color: #ffffff;
}
.tlm-sep {
    background-color: #c4c6d0;
    min-width: 1px;
    margin: 4px 4px;
}
.tlm-roman-word {
    font-family: "Noto Sans", "DejaVu Sans", sans-serif;
    font-size: 13px;
    color: #44474f;
    margin-right: 4px;
}
.tlm-esc {
    font-family: "Noto Sans", "DejaVu Sans", sans-serif;
    font-size: 10px;
    font-weight: 600;
    color: #5f6368;
    padding: 1px 4px;
    border: 1px solid #c4c6d0;
    border-radius: 4px;
}
.tlm-chip.tlm-selected .tlm-roman-word {
    color: #ffffff;
}
.tlm-chip.tlm-selected .tlm-esc {
    color: #d8e2ff;
    border-color: #8ab4f8;
}
"#;

    pub struct ChipWidget {
        pub event_box: gtk::EventBox,
        pub word_label: gtk::Label,
    }

    pub struct LinuxWidgets {
        pub container: gtk::Box,
        pub chips: Vec<ChipWidget>,
        pub roman_box: gtk::EventBox,
        pub roman_label: gtk::Label,
    }

    pub fn setup(window: &Window, proxy: EventLoopProxy<AppEvent>) -> Result<LinuxWidgets, String> {
        let gtk_win = window.gtk_window();
        gtk_win.set_accept_focus(false);
        gtk_win.set_focus_on_map(false);
        gtk_win.set_skip_taskbar_hint(true);
        gtk_win.set_skip_pager_hint(true);
        gtk_win.set_keep_above(true);
        gtk_win.set_decorated(false);
        gtk_win.set_resizable(false);
        gtk_win.set_type_hint(gdk::WindowTypeHint::PopupMenu);
        gtk_win.style_context().add_class("tlm-overlay");

        let provider = gtk::CssProvider::new();
        let _ = provider.load_from_data(CSS.as_bytes());
        if let Some(screen) = gtk::prelude::GtkWindowExt::screen(gtk_win) {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let container = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        container.style_context().add_class("tlm-bar");

        let mut chips = Vec::with_capacity(MAX_CANDIDATES);
        for i in 0..MAX_CANDIDATES {
            let eb = gtk::EventBox::new();
            eb.set_visible_window(true);
            eb.style_context().add_class("tlm-chip");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            row.set_margin_start(8);
            row.set_margin_end(8);
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            let num_lbl = gtk::Label::new(Some(&(i + 1).to_string()));
            num_lbl.style_context().add_class("tlm-num");
            let word_lbl = gtk::Label::new(None);
            word_lbl.style_context().add_class("tlm-word");
            row.pack_start(&num_lbl, false, false, 0);
            row.pack_start(&word_lbl, false, false, 0);
            eb.add(&row);

            let p = proxy.clone();
            eb.connect_button_press_event(move |_, _| {
                let _ = p.send_event(AppEvent::ChipClicked(i));
                gtk::glib::Propagation::Stop
            });

            container.pack_start(&eb, false, false, 0);
            chips.push(ChipWidget { event_box: eb, word_label: word_lbl });
        }

        let sep = gtk::Separator::new(gtk::Orientation::Vertical);
        sep.style_context().add_class("tlm-sep");
        container.pack_start(&sep, false, false, 2);

        let roman_box = gtk::EventBox::new();
        roman_box.set_visible_window(true);
        roman_box.style_context().add_class("tlm-chip");
        let roman_row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        roman_row.set_margin_start(8);
        roman_row.set_margin_end(8);
        roman_row.set_margin_top(4);
        roman_row.set_margin_bottom(4);
        let roman_label = gtk::Label::new(None);
        roman_label.style_context().add_class("tlm-roman-word");
        let esc_label = gtk::Label::new(Some("Esc"));
        esc_label.style_context().add_class("tlm-esc");
        esc_label.set_valign(gtk::Align::Center);
        roman_row.pack_start(&roman_label, false, false, 0);
        roman_row.pack_start(&esc_label, false, false, 0);
        roman_box.add(&roman_row);

        let p_esc = proxy.clone();
        roman_box.connect_button_press_event(move |_, _| {
            let _ = p_esc.send_event(AppEvent::OverlayDismissKeepRoman);
            gtk::glib::Propagation::Stop
        });
        container.pack_start(&roman_box, false, false, 0);

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&container, true, true, 0);
            vbox.show_all();
        } else {
            gtk_win.add(&container);
            container.show_all();
        }
        gtk_win.hide();

        Ok(LinuxWidgets { container, chips, roman_box, roman_label })
    }

    pub fn update(
        _window: &Window,
        w: &LinuxWidgets,
        roman: &str,
        cands: &[String],
        selected: usize,
    ) -> (i32, i32) {
        let count = cands.len().min(MAX_CANDIDATES);
        for (i, chip) in w.chips.iter().enumerate() {
            if i < count {
                chip.word_label.set_text(&cands[i]);
                let ctx = chip.event_box.style_context();
                if i == selected {
                    ctx.add_class("tlm-selected");
                } else {
                    ctx.remove_class("tlm-selected");
                }
                chip.event_box.show_all();
            } else {
                chip.event_box.hide();
            }
        }

        w.roman_label.set_text(roman);
        let rctx = w.roman_box.style_context();
        if selected >= count {
            rctx.add_class("tlm-selected");
        } else {
            rctx.remove_class("tlm-selected");
        }
        w.roman_box.show_all();
        w.container.show();

        let (_, natural) = w.container.preferred_size();
        (natural.width.max(140), natural.height.max(38))
    }
}

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::*;
    use std::ffi::c_void;
    use tao::platform::macos::WindowExtMacOS;

    type Id = *mut c_void;
    type Sel = *mut c_void;

    const NS_POPUP_MENU_WINDOW_LEVEL: isize = 101;
    // NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary
    const COLLECTION_BEHAVIOR: usize = (1 << 0) | (1 << 8);

    #[link(name = "objc")]
    extern "C" {
        fn sel_registerName(name: *const i8) -> Sel;
        fn objc_msgSend();
    }

    unsafe fn msg_void(obj: Id, sel_name: &[u8]) {
        let f: extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()));
    }

    unsafe fn msg_isize(obj: Id, sel_name: &[u8], arg: isize) {
        let f: extern "C" fn(Id, Sel, isize) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), arg);
    }

    unsafe fn msg_usize(obj: Id, sel_name: &[u8], arg: usize) {
        let f: extern "C" fn(Id, Sel, usize) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), arg);
    }

    unsafe fn msg_bool(obj: Id, sel_name: &[u8], arg: i8) {
        let f: extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), arg);
    }

    pub fn configure_non_activating(window: &Window) {
        unsafe {
            let ns_win = window.ns_window();
            if ns_win.is_null() {
                return;
            }
            msg_isize(ns_win, b"setLevel:\0", NS_POPUP_MENU_WINDOW_LEVEL);
            msg_usize(ns_win, b"setCollectionBehavior:\0", COLLECTION_BEHAVIOR);
            msg_bool(ns_win, b"setHasShadow:\0", 1);
            msg_bool(ns_win, b"setHidesOnDeactivate:\0", 0);
        }
    }

    pub fn show_no_activate(window: &Window) {
        unsafe {
            let ns_win = window.ns_window();
            if !ns_win.is_null() {
                msg_void(ns_win, b"orderFrontRegardless\0");
            }
        }
    }

    pub fn update(
        window: &Window,
        roman: &str,
        cands: &[String],
        selected: usize,
    ) -> ChipLayout {
        let (size, rects) = compute_chip_layout(roman, cands);
        unsafe {
            let content_view = window.ns_view();
            if !content_view.is_null() {
                render_ns_chips(content_view, size, &rects, roman, cands, selected);
            }
        }
        window.request_redraw();
        (size, rects)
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

    extern "C" {
        fn objc_getClass(name: *const i8) -> Id;
    }

    unsafe fn msg_id(obj: Id, sel_name: &[u8]) -> Id {
        let f: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }

    unsafe fn msg_id_ptr(obj: Id, sel_name: &[u8], arg: *const c_void) -> Id {
        let f: extern "C" fn(Id, Sel, *const c_void) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), arg)
    }

    unsafe fn msg_void_id(obj: Id, sel_name: &[u8], arg: Id) {
        let f: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), arg);
    }

    unsafe fn msg_void_rect(obj: Id, sel_name: &[u8], rect: NSRect) {
        let f: extern "C" fn(Id, Sel, NSRect) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), rect);
    }

    unsafe fn msg_id_f64_4(obj: Id, sel_name: &[u8], a: f64, b: f64, c: f64, d: f64) -> Id {
        let f: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a, b, c, d)
    }

    unsafe fn msg_id_f64(obj: Id, sel_name: &[u8], a: f64) -> Id {
        let f: extern "C" fn(Id, Sel, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a)
    }

    unsafe fn msg_void_f64(obj: Id, sel_name: &[u8], a: f64) {
        let f: extern "C" fn(Id, Sel, f64) = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a);
    }

    unsafe fn render_ns_chips(
        content_view: Id,
        size: (i32, i32),
        rects: &[ChipRect],
        roman: &str,
        cands: &[String],
        selected: usize,
    ) {
        let ns_string_cls = objc_getClass(b"NSString\0".as_ptr().cast());
        let ns_text_field_cls = objc_getClass(b"NSTextField\0".as_ptr().cast());
        let ns_color_cls = objc_getClass(b"NSColor\0".as_ptr().cast());
        let ns_font_cls = objc_getClass(b"NSFont\0".as_ptr().cast());
        if ns_string_cls.is_null() || ns_text_field_cls.is_null() || ns_color_cls.is_null() {
            return;
        }

        // Remove previous subviews cleanly.
        let subviews = msg_id(content_view, b"subviews\0");
        if !subviews.is_null() {
            let copy = msg_id(subviews, b"copy\0");
            let f_count: extern "C" fn(Id, Sel) -> usize =
                std::mem::transmute(objc_msgSend as *const c_void);
            let f_obj_at: extern "C" fn(Id, Sel, usize) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let n = f_count(copy, sel_registerName(b"count\0".as_ptr().cast()));
            for i in 0..n {
                let sv = f_obj_at(copy, sel_registerName(b"objectAtIndex:\0".as_ptr().cast()), i);
                msg_void(sv, b"removeFromSuperview\0");
            }
            msg_void(copy, b"release\0");
        }

        msg_bool(content_view, b"setWantsLayer:\0", 1);
        let layer = msg_id(content_view, b"layer\0");
        if !layer.is_null() {
            let bg = msg_id_f64_4(
                ns_color_cls,
                b"colorWithSRGBRed:green:blue:alpha:\0",
                0.96,
                0.95,
                0.97,
                1.0,
            );
            let cg_bg = msg_id(bg, b"CGColor\0");
            msg_void_id(layer, b"setBackgroundColor:\0", cg_bg);
            msg_void_f64(layer, b"setCornerRadius:\0", 8.0);
        }

        let font = msg_id_f64(ns_font_cls, b"systemFontOfSize:\0", 14.0);
        let sel_bg = msg_id_f64_4(
            ns_color_cls,
            b"colorWithSRGBRed:green:blue:alpha:\0",
            0.094,
            0.357,
            0.733,
            1.0,
        );
        let clear_bg = msg_id(ns_color_cls, b"clearColor\0");
        let white_fg = msg_id(ns_color_cls, b"whiteColor\0");
        let dark_fg = msg_id_f64_4(
            ns_color_cls,
            b"colorWithSRGBRed:green:blue:alpha:\0",
            0.106,
            0.106,
            0.122,
            1.0,
        );

        let count = cands.len().min(MAX_CANDIDATES);
        let bar_h = size.1 as f64;
        for (i, &(rx, ry, rw, rh)) in rects.iter().enumerate() {
            let label = if i < count {
                format!(" {} {} ", i + 1, cands[i])
            } else {
                format!(" {roman} Esc ")
            };
            let Ok(cstr) = std::ffi::CString::new(label) else { continue };
            let ns_str = msg_id_ptr(ns_string_cls, b"stringWithUTF8String:\0", cstr.as_ptr().cast());
            let tf = msg_id_ptr(ns_text_field_cls, b"labelWithString:\0", ns_str.cast());
            if tf.is_null() {
                continue;
            }
            let rect = NSRect {
                origin: NSPoint {
                    x: rx as f64,
                    y: (bar_h - (ry + rh) as f64).max(0.0),
                },
                size: NSSize { width: rw as f64, height: rh as f64 },
            };
            msg_void_rect(tf, b"setFrame:\0", rect);
            if !font.is_null() {
                msg_void_id(tf, b"setFont:\0", font);
            }
            msg_isize(tf, b"setAlignment:\0", 1); // NSTextAlignmentCenter
            let is_sel = i == selected;
            msg_bool(tf, b"setDrawsBackground:\0", if is_sel { 1 } else { 0 });
            msg_void_id(tf, b"setBackgroundColor:\0", if is_sel { sel_bg } else { clear_bg });
            msg_void_id(tf, b"setTextColor:\0", if is_sel { white_fg } else { dark_fg });
            msg_void_id(content_view, b"addSubview:\0", tf);
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::*;
    use std::ptr;
    use tao::platform::windows::WindowExtWindows;

    type HWND = isize;
    type HDC = isize;
    type HFONT = isize;
    type HBRUSH = isize;
    type HPEN = isize;
    type HGDIOBJ = isize;

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOPMOST: isize = 0x0000_0008;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;
    const HWND_TOPMOST: HWND = -1;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const TRANSPARENT: i32 = 1;
    const DT_CENTER: u32 = 0x0001;
    const DT_VCENTER: u32 = 0x0004;
    const DT_SINGLELINE: u32 = 0x0020;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, n_index: i32, dw_new_long: isize) -> isize;
        fn SetWindowPos(
            hwnd: HWND,
            hwnd_insert_after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn GetDC(hwnd: HWND) -> HDC;
        fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        fn DrawTextW(
            hdc: HDC,
            lpch_text: *const u16,
            cch_text: i32,
            lprc: *mut RECT,
            format: u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> HBRUSH;
        fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strikeout: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face_name: *const u16,
        ) -> HFONT;
        fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
        fn DeleteObject(ho: HGDIOBJ) -> i32;
        fn RoundRect(
            hdc: HDC,
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            width: i32,
            height: i32,
        ) -> i32;
        fn SetBkMode(hdc: HDC, mode: i32) -> i32;
        fn SetTextColor(hdc: HDC, color: u32) -> u32;
    }

    const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }

    pub fn configure_non_activating(window: &Window) {
        unsafe {
            let hwnd = window.hwnd();
            if hwnd == 0 {
                return;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            );
        }
    }

    pub fn show_at_no_activate(window: &Window, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            let hwnd = window.hwnd();
            if hwnd != 0 {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    pub fn update(
        window: &Window,
        roman: &str,
        cands: &[String],
        selected: usize,
    ) -> ChipLayout {
        let (size, rects) = compute_chip_layout(roman, cands);
        unsafe {
            let hwnd = window.hwnd();
            let hdc = GetDC(hwnd);
            if hdc != 0 {
                let bg_brush = CreateSolidBrush(rgb(245, 243, 247));
                let border_pen = CreatePen(0, 1, rgb(196, 198, 208));
                let sel_brush = CreateSolidBrush(rgb(24, 91, 187));
                let sel_pen = CreatePen(0, 1, rgb(24, 91, 187));
                let face: Vec<u16> = "Nirmala UI\0".encode_utf16().collect();
                let font = CreateFontW(
                    -15,
                    0,
                    0,
                    0,
                    500,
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

                let old_brush = SelectObject(hdc, bg_brush);
                let old_pen = SelectObject(hdc, border_pen);
                let old_font = SelectObject(hdc, font);
                SetBkMode(hdc, TRANSPARENT);
                RoundRect(hdc, 0, 0, size.0, size.1, 12, 12);

                let count = cands.len().min(MAX_CANDIDATES);
                for (i, &(rx, ry, rw, rh)) in rects.iter().enumerate() {
                    let is_sel = i == selected;
                    let label = if i < count {
                        format!("{} {}", i + 1, cands[i])
                    } else {
                        format!("{roman}  Esc")
                    };
                    if is_sel {
                        SelectObject(hdc, sel_brush);
                        SelectObject(hdc, sel_pen);
                        RoundRect(hdc, rx, ry, rx + rw, ry + rh, 8, 8);
                        SetTextColor(hdc, rgb(255, 255, 255));
                    } else {
                        SetTextColor(hdc, if i < count { rgb(27, 27, 31) } else { rgb(68, 71, 79) });
                    }
                    let mut rc = RECT { left: rx, top: ry, right: rx + rw, bottom: ry + rh };
                    let wide: Vec<u16> = label.encode_utf16().collect();
                    DrawTextW(
                        hdc,
                        wide.as_ptr(),
                        wide.len() as i32,
                        &mut rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }

                SelectObject(hdc, old_font);
                SelectObject(hdc, old_pen);
                SelectObject(hdc, old_brush);
                DeleteObject(font);
                DeleteObject(sel_pen);
                DeleteObject(sel_brush);
                DeleteObject(border_pen);
                DeleteObject(bg_brush);
                ReleaseDC(hwnd, hdc);
                let _ = ptr::null::<u8>();
            }
        }
        (size, rects)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chip_layout_produces_non_overlapping_rects() {
        let cands = vec!["नमस्ते".into(), "नमश्ते".into(), "नामस्ते".into()];
        let ((bw, bh), rects) = compute_chip_layout("namaste", &cands);
        assert_eq!(rects.len(), 4); // 3 candidates + 1 Roman fallback chip
        assert!(bw > 200);
        assert_eq!(bh, 42);
        for pair in rects.windows(2) {
            assert!(pair[0].0 + pair[0].2 < pair[1].0, "chips must not overlap");
        }
    }

    #[test]
    fn bounds_contain_checks_screen_coordinates() {
        let b: SharedBounds = Arc::new(Mutex::new(Some((100, 200, 300, 40))));
        assert!(bounds_contain(&b, 100, 200));
        assert!(bounds_contain(&b, 399, 239));
        assert!(!bounds_contain(&b, 99, 200));
        assert!(!bounds_contain(&b, 400, 200));
        assert!(!bounds_contain(&b, 200, 240));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gtk_overlay_is_non_activating_and_renders() {
        let Ok(out_path) = std::env::var("TLM_OVERLAY_SCREENSHOT") else {
            return;
        };
        use gtk::prelude::*;
        use tao::event::{Event, StartCause};
        use tao::event_loop::{ControlFlow, EventLoopBuilder};
        use tao::platform::run_return::EventLoopExtRunReturn;
        use tao::platform::unix::{EventLoopBuilderExtUnix, WindowExtUnix};

        let mut event_loop = EventLoopBuilder::<AppEvent>::with_user_event()
            .with_any_thread(true)
            .build();
        let proxy = event_loop.create_proxy();
        let bounds: SharedBounds = Arc::new(Mutex::new(None));
        let mut overlay: Option<CandidateOverlay> = None;
        let mut captured = false;

        event_loop.run_return(|event, target, control_flow| {
            *control_flow = ControlFlow::Poll;
            if let Event::NewEvents(StartCause::Init) = event {
                let mut ov = CandidateOverlay::new(target, proxy.clone(), bounds.clone())
                    .expect("create overlay");
                let cands = vec![
                    "नमस्ते".to_string(),
                    "नामस्ते".to_string(),
                    "नमास्ते".to_string(),
                    "नमस्टे".to_string(),
                    "णमस्ते".to_string(),
                ];
                ov.show_or_update("namaste", &cands, 0, true);
                let gtk_win = ov.window.gtk_window();
                assert!(!gtk_win.accepts_focus(), "overlay must never accept focus");
                assert!(!gtk_win.is_focus(), "overlay must not take focus");
                assert!(gtk_win.is_visible(), "overlay should be visible");
                overlay = Some(ov);
            } else if !captured {
                if let Some(ov) = overlay.as_ref() {
                    let gtk_win = ov.window.gtk_window();
                    while gtk::events_pending() {
                        gtk::main_iteration();
                    }
                    if let Some(gdk_win) = gtk_win.window() {
                        let w = gdk_win.width();
                        let h = gdk_win.height();
                        if w > 0 && h > 0 {
                            if let Some(pb) = gdk_win.pixbuf(0, 0, w, h) {
                                pb.savev(&out_path, "png", &[]).expect("save overlay screenshot");
                                captured = true;
                                *control_flow = ControlFlow::Exit;
                            }
                        }
                    }
                }
            }
        });
        assert!(captured, "expected screenshot to be captured");
    }
}
