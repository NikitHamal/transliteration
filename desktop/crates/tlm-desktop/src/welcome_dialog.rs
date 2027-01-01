//! First-run welcome dialog built on the existing `tao` event loop and native platform controls.
//!
//! Displays the active toggle shortcut, a live permission status banner (with an Open
//! Accessibility Settings button on macOS), a plain text field for live test typing, and a
//! Done button.

use crate::hotkeys::{format_optional_chord, HotkeyAction, Hotkeys};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};

/// Commands emitted by user interaction inside the welcome dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeCommand {
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    OpenAccessibilitySettings,
    Done,
}

/// Live permission status displayed in the welcome dialog banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionBanner {
    Ready,
    NeedsPermission(String),
}

/// Platform-independent state rendered by `WelcomeWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WelcomeState {
    pub toggle_shortcut: String,
    pub cycle_shortcut: String,
    pub revert_shortcut: String,
    pub is_macos: bool,
    pub permission: PermissionBanner,
}

impl WelcomeState {
    pub fn from_hotkeys(
        hotkeys: &Hotkeys,
        is_macos: bool,
        permission_error: Option<&str>,
    ) -> Self {
        let permission = match permission_error {
            Some(reason) if !reason.trim().is_empty() => {
                PermissionBanner::NeedsPermission(reason.to_string())
            }
            _ => PermissionBanner::Ready,
        };
        Self {
            toggle_shortcut: format_optional_chord(hotkeys.get(HotkeyAction::Toggle), is_macos),
            cycle_shortcut: format_optional_chord(hotkeys.get(HotkeyAction::Cycle), is_macos),
            revert_shortcut: format_optional_chord(hotkeys.get(HotkeyAction::Revert), is_macos),
            is_macos,
            permission,
        }
    }

    pub fn sync(&mut self, hotkeys: &Hotkeys, permission_error: Option<&str>) {
        *self = Self::from_hotkeys(hotkeys, self.is_macos, permission_error);
    }

    pub fn needs_permission(&self) -> bool {
        matches!(self.permission, PermissionBanner::NeedsPermission(_))
    }

    pub fn status_banner_text(&self) -> String {
        match &self.permission {
            PermissionBanner::Ready => {
                if self.is_macos {
                    "Accessibility permission is active — ready to type in Nepali.".to_string()
                } else {
                    "Nepali Typing is active and ready to use in any app.".to_string()
                }
            }
            PermissionBanner::NeedsPermission(_) => {
                if self.is_macos {
                    "Permission required: enable Nepali Typing in Accessibility Settings. Typing starts automatically once enabled."
                        .to_string()
                } else {
                    "Keyboard listener unavailable. Check your desktop input permissions or click Retry Setup in the tray menu."
                        .to_string()
                }
            }
        }
    }

    pub fn shortcut_summary_lines(&self) -> [String; 3] {
        [
            format!("Toggle Nepali / English:  {}", self.toggle_shortcut),
            format!(
                "Cycle / Undo last word:   {}  •  {}",
                self.cycle_shortcut, self.revert_shortcut
            ),
            "Commit / Pick candidate:  Space  •  1–5 / Arrows  •  Esc (keep Roman)".to_string(),
        ]
    }
}

#[cfg(any(target_os = "macos", test))]
fn command_to_tag(cmd: WelcomeCommand) -> isize {
    match cmd {
        WelcomeCommand::OpenAccessibilitySettings => 10,
        WelcomeCommand::Done => 20,
    }
}

#[cfg(any(target_os = "macos", test))]
fn tag_to_command(tag: isize) -> Option<WelcomeCommand> {
    match tag {
        10 => Some(WelcomeCommand::OpenAccessibilitySettings),
        20 => Some(WelcomeCommand::Done),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[cfg(any(target_os = "windows", test))]
impl Rect {
    fn contains(self, px: f64, py: f64) -> bool {
        let x = px.round() as i32;
        let y = py.round() as i32;
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[cfg(any(target_os = "windows", test))]
fn hit_test_command(px: f64, py: f64) -> Option<WelcomeCommand> {
    if (Rect { x: 406, y: 316, w: 96, h: 32 }).contains(px, py) {
        return Some(WelcomeCommand::Done);
    }
    None
}

pub struct WelcomeWindow {
    window: Window,
    visible: bool,
    focused_flag: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    ui: linux_ui::WelcomeWidgets,
    #[cfg(target_os = "macos")]
    ui: macos_ui::MacWelcomeUi,
    #[cfg(target_os = "windows")]
    ui: windows_ui::WinWelcomeUi,
    #[cfg(target_os = "windows")]
    cursor_pos: (f64, f64),
}

impl Drop for WelcomeWindow {
    fn drop(&mut self) {
        self.focused_flag.store(false, Ordering::Release);
    }
}

impl WelcomeWindow {
    pub fn new<T, F>(
        target: &EventLoopWindowTarget<T>,
        focused_flag: Arc<AtomicBool>,
        send_cmd: F,
    ) -> Result<Self, String>
    where
        F: Fn(WelcomeCommand) + Clone + 'static,
    {
        let height = if cfg!(target_os = "macos") { 404.0 } else { 366.0 };
        let window = WindowBuilder::new()
            .with_title("Welcome to Nepali Typing")
            .with_resizable(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(520.0, height))
            .build(target)
            .map_err(|e| format!("cannot create welcome window: {e}"))?;

        #[cfg(target_os = "linux")]
        let ui = linux_ui::build_widgets(&window, focused_flag.clone(), send_cmd);

        #[cfg(target_os = "macos")]
        let ui = macos_ui::configure(&window, send_cmd);

        #[cfg(target_os = "windows")]
        let ui = {
            let _ = send_cmd;
            windows_ui::configure(&window)
        };

        Ok(Self {
            window,
            visible: false,
            focused_flag,
            #[cfg(target_os = "linux")]
            ui,
            #[cfg(target_os = "macos")]
            ui,
            #[cfg(target_os = "windows")]
            ui,
            #[cfg(target_os = "windows")]
            cursor_pos: (0.0, 0.0),
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show(&mut self, state: &WelcomeState) {
        self.visible = true;
        self.focused_flag.store(true, Ordering::Release);
        #[cfg(target_os = "linux")]
        {
            self.refresh(state);
            linux_ui::show(&self.window, &self.ui);
        }
        #[cfg(target_os = "macos")]
        {
            self.refresh(state);
            macos_ui::show(&self.window, &self.ui);
        }
        #[cfg(target_os = "windows")]
        {
            let _ = state;
            self.window.set_visible(true);
            self.window.set_focus();
            windows_ui::focus_input(&self.ui);
            windows_ui::invalidate(&self.window);
        }
    }

    pub fn hide(&mut self) {
        self.focused_flag.store(false, Ordering::Release);
        if !self.visible {
            return;
        }
        self.visible = false;
        #[cfg(target_os = "linux")]
        linux_ui::hide(&self.window);
        #[cfg(not(target_os = "linux"))]
        self.window.set_visible(false);
    }

    pub fn refresh(&mut self, state: &WelcomeState) {
        #[cfg(target_os = "linux")]
        linux_ui::update_widgets(&self.ui, state);

        #[cfg(target_os = "macos")]
        macos_ui::update(&self.ui, state);

        #[cfg(target_os = "windows")]
        {
            let _ = state;
            windows_ui::invalidate(&self.window);
        }
    }

    pub fn on_redraw(&mut self, state: &WelcomeState) {
        #[cfg(target_os = "windows")]
        windows_ui::paint(&self.window, state);

        #[cfg(not(target_os = "windows"))]
        self.refresh(state);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn on_cursor_moved(&mut self, x: f64, y: f64) {
        #[cfg(target_os = "windows")]
        {
            self.cursor_pos =
                crate::hotkey_editor::physical_to_logical(x, y, self.window.scale_factor());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (x, y);
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn on_mouse_click(&self) -> Option<WelcomeCommand> {
        #[cfg(target_os = "windows")]
        {
            hit_test_command(self.cursor_pos.0, self.cursor_pos.1)
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::{WelcomeCommand, WelcomeState};
    use gtk::prelude::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tao::platform::unix::WindowExtUnix;
    use tao::window::Window;

    pub struct WelcomeWidgets {
        status_label: gtk::Label,
        shortcut_labels: [gtk::Label; 3],
        test_input: gtk::Entry,
    }

    pub fn build_widgets<F>(
        window: &Window,
        focused_flag: Arc<AtomicBool>,
        send_cmd: F,
    ) -> WelcomeWidgets
    where
        F: Fn(WelcomeCommand) + Clone + 'static,
    {
        let gtk_win = window.gtk_window();
        gtk_win.set_resizable(false);

        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(
            b".tlm-welcome { background-color: #0f172a; color: #f8fafc; padding: 18px; }
              .tlm-welcome-title { font-size: 17px; font-weight: bold; color: #f8fafc; }
              .tlm-welcome-sub { font-size: 12px; color: #94a3b8; }
              .tlm-welcome-section { font-size: 12px; font-weight: bold; color: #cbd5e1; margin-top: 4px; }
              .tlm-welcome-shortcut { font-size: 12px; color: #e2e8f0; }
              .tlm-welcome-ok { background: #14532d; color: #dcfce7; border: 1px solid #22c55e; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-welcome-warn { background: #451a03; color: #fef3c7; border: 1px solid #f59e0b; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-welcome-entry { background: #1e293b; color: #f8fafc; border: 1px solid #475569; border-radius: 6px; padding: 8px 10px; font-size: 14px; }
              .tlm-welcome-done { background: #2563eb; color: #ffffff; border: 1px solid #60a5fa; border-radius: 6px; padding: 6px 18px; font-weight: bold; }
              .tlm-welcome-done:hover { background: #1d4ed8; }",
        );
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.style_context().add_class("tlm-welcome");

        let title = gtk::Label::new(Some("Welcome to Nepali Typing"));
        title.set_xalign(0.0);
        title.style_context().add_class("tlm-welcome-title");
        root.pack_start(&title, false, false, 0);

        let subtitle = gtk::Label::new(Some(
            "Type Roman Nepali in any app and press Space to convert to Devanagari.",
        ));
        subtitle.set_xalign(0.0);
        subtitle.set_line_wrap(true);
        subtitle.style_context().add_class("tlm-welcome-sub");
        root.pack_start(&subtitle, false, false, 0);

        let status_label = gtk::Label::new(Some(""));
        status_label.set_xalign(0.0);
        status_label.set_line_wrap(true);
        status_label.style_context().add_class("tlm-welcome-ok");
        root.pack_start(&status_label, false, false, 2);

        let shortcuts_hdr = gtk::Label::new(Some("Quick Shortcuts"));
        shortcuts_hdr.set_xalign(0.0);
        shortcuts_hdr.style_context().add_class("tlm-welcome-section");
        root.pack_start(&shortcuts_hdr, false, false, 0);

        let shortcut_labels = std::array::from_fn(|_| {
            let lbl = gtk::Label::new(Some(""));
            lbl.set_xalign(0.0);
            lbl.set_line_wrap(true);
            lbl.style_context().add_class("tlm-welcome-shortcut");
            root.pack_start(&lbl, false, false, 0);
            lbl
        });

        let try_hdr = gtk::Label::new(Some("Try typing below (for example: namaste nepal)"));
        try_hdr.set_xalign(0.0);
        try_hdr.style_context().add_class("tlm-welcome-section");
        root.pack_start(&try_hdr, false, false, 0);

        let test_input = gtk::Entry::new();
        test_input.set_placeholder_text(Some("Type namaste and press Space..."));
        test_input.style_context().add_class("tlm-welcome-entry");
        root.pack_start(&test_input, false, false, 2);

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let done_btn = gtk::Button::with_label("Done");
        done_btn.set_size_request(96, -1);
        done_btn.style_context().add_class("tlm-welcome-done");
        {
            let cb = send_cmd.clone();
            done_btn.connect_clicked(move |_| cb(WelcomeCommand::Done));
        }
        footer.pack_end(&done_btn, false, false, 0);
        root.pack_end(&footer, false, false, 0);

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&root, true, true, 0);
        } else {
            gtk_win.add(&root);
        }

        {
            let cb = send_cmd.clone();
            gtk_win.connect_delete_event(move |_, _| {
                cb(WelcomeCommand::Done);
                gtk::glib::Propagation::Stop
            });
        }
        {
            let f_in = focused_flag.clone();
            gtk_win.connect_focus_in_event(move |_, _| {
                f_in.store(true, Ordering::Release);
                gtk::glib::Propagation::Proceed
            });
            gtk_win.connect_focus_out_event(move |_, _| {
                focused_flag.store(false, Ordering::Release);
                gtk::glib::Propagation::Proceed
            });
        }

        WelcomeWidgets {
            status_label,
            shortcut_labels,
            test_input,
        }
    }

    pub fn update_widgets(ui: &WelcomeWidgets, state: &WelcomeState) {
        ui.status_label.set_text(&state.status_banner_text());
        let ctx = ui.status_label.style_context();
        ctx.remove_class("tlm-welcome-ok");
        ctx.remove_class("tlm-welcome-warn");
        if state.needs_permission() {
            ctx.add_class("tlm-welcome-warn");
        } else {
            ctx.add_class("tlm-welcome-ok");
        }

        for (lbl, line) in ui.shortcut_labels.iter().zip(state.shortcut_summary_lines()) {
            lbl.set_text(&line);
        }
    }

    pub fn show(window: &Window, ui: &WelcomeWidgets) {
        let gtk_win = window.gtk_window();
        gtk_win.show_all();
        gtk_win.present();
        ui.test_input.grab_focus();
    }

    pub fn hide(window: &Window) {
        window.gtk_window().hide();
    }
}

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::{command_to_tag, tag_to_command, WelcomeCommand, WelcomeState};
    use crate::platform_ffi::macos::{
        cls, msg_id, msg_id_f64, msg_id_rect, msg_id_rgba, msg_void_bool, msg_void_f64,
        msg_void_id, msg_void_isize, msg_void_usize, ns_string, objc_msgSend, sel, Id, NSPoint,
        NSRect, NSSize, Sel,
    };
    use std::cell::RefCell;
    use std::ffi::{c_char, c_void, CString};
    use std::sync::Once;
    use tao::platform::macos::WindowExtMacOS;
    use tao::window::Window;

    thread_local! {
        static MAC_WELCOME_CALLBACK: RefCell<Option<Box<dyn Fn(WelcomeCommand) + 'static>>> =
            const { RefCell::new(None) };
    }

    static REGISTER_CLASSES: Once = Once::new();

    pub struct MacWelcomeUi {
        _target: Id,
        status_container: Id,
        status_label: Id,
        accessibility_btn: Id,
        shortcut_labels: [Id; 3],
        test_input: Id,
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra_bytes: usize) -> Id;
        fn objc_registerClassPair(cls: Id);
        fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> i8;
    }

    unsafe fn msg_isize(obj: Id, s: Sel) -> isize {
        let f: unsafe extern "C" fn(Id, Sel) -> isize =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    unsafe fn msg_bool_id(obj: Id, s: Sel, v: Id) -> bool {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v) != 0
    }

    unsafe fn msg_bool_sel(obj: Id, s: Sel, arg: Sel) -> bool {
        let f: unsafe extern "C" fn(Id, Sel, Sel) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, arg) != 0
    }

    unsafe fn msg_void_sel(obj: Id, s: Sel, v: Sel) {
        let f: unsafe extern "C" fn(Id, Sel, Sel) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_id_id(obj: Id, s: Sel, v: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v)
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

    extern "C" fn view_is_flipped(_self: Id, _cmd: Sel) -> i8 {
        1
    }

    extern "C" fn target_on_button_clicked(_self: Id, _cmd: Sel, sender: Id) {
        if sender.is_null() {
            return;
        }
        let tag = unsafe { msg_isize(sender, sel("tag")) };
        let Some(cmd) = tag_to_command(tag) else {
            return;
        };
        MAC_WELCOME_CALLBACK.with(|slot| {
            if let Some(cb) = slot.borrow().as_ref() {
                cb(cmd);
            }
        });
    }

    unsafe fn register_objc_classes() {
        REGISTER_CLASSES.call_once(|| {
            let view_name = CString::new("TlmWelcomeContentView").unwrap();
            let view_cls = objc_allocateClassPair(cls("NSView"), view_name.as_ptr(), 0);
            if !view_cls.is_null() {
                let bool_sig = CString::new("c@:").unwrap();
                class_addMethod(
                    view_cls,
                    sel("isFlipped"),
                    view_is_flipped as *const c_void,
                    bool_sig.as_ptr(),
                );
                objc_registerClassPair(view_cls);
            }

            let target_name = CString::new("TlmWelcomeTarget").unwrap();
            let target_cls = objc_allocateClassPair(cls("NSObject"), target_name.as_ptr(), 0);
            if !target_cls.is_null() {
                let action_sig = CString::new("v@:@").unwrap();
                class_addMethod(
                    target_cls,
                    sel("onButtonClicked:"),
                    target_on_button_clicked as *const c_void,
                    action_sig.as_ptr(),
                );
                objc_registerClassPair(target_cls);
            }
        });
    }

    unsafe fn make_wrapping_label(frame: NSRect, text: &str, font: Id, color: Id) -> Id {
        let tf = msg_id_rect(msg_id(cls("NSTextField"), sel("alloc")), sel("initWithFrame:"), frame);
        msg_void_bool(tf, sel("setEditable:"), false);
        msg_void_bool(tf, sel("setSelectable:"), false);
        msg_void_bool(tf, sel("setBezeled:"), false);
        msg_void_bool(tf, sel("setDrawsBackground:"), false);
        msg_void_id(tf, sel("setFont:"), font);
        msg_void_id(tf, sel("setTextColor:"), color);
        msg_void_usize(tf, sel("setLineBreakMode:"), 0);
        msg_void_isize(tf, sel("setMaximumNumberOfLines:"), 0);
        let cell = msg_id(tf, sel("cell"));
        if !cell.is_null() {
            msg_void_bool(cell, sel("setWraps:"), true);
            msg_void_bool(cell, sel("setUsesSingleLineMode:"), false);
        }
        msg_void_id(tf, sel("setStringValue:"), ns_string(text));
        tf
    }

    unsafe fn make_button(frame: NSRect, title: &str, cmd: WelcomeCommand, target: Id) -> Id {
        let btn = msg_id_rect(msg_id(cls("NSButton"), sel("alloc")), sel("initWithFrame:"), frame);
        // NSBezelStyleRounded = 1, NSButtonTypeMomentaryPushIn = 7
        msg_void_usize(btn, sel("setBezelStyle:"), 1);
        msg_void_usize(btn, sel("setButtonType:"), 7);
        msg_void_id(btn, sel("setTitle:"), ns_string(title));
        msg_void_isize(btn, sel("setTag:"), command_to_tag(cmd));
        msg_void_id(btn, sel("setTarget:"), target);
        msg_void_sel(btn, sel("setAction:"), sel("onButtonClicked:"));
        btn
    }

    unsafe fn set_bezel_color(btn: Id, color: Id) {
        let s = sel("setBezelColor:");
        if msg_bool_sel(btn, sel("respondsToSelector:"), s) {
            msg_void_id(btn, s, color);
        }
    }

    pub fn configure<F>(window: &Window, send_cmd: F) -> MacWelcomeUi
    where
        F: Fn(WelcomeCommand) + 'static,
    {
        MAC_WELCOME_CALLBACK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(send_cmd));
        });

        let ns_win = window.ns_window() as Id;
        unsafe {
            register_objc_classes();

            let dark_name = ns_string("NSAppearanceNameDarkAqua");
            let dark_appearance = msg_id_id(cls("NSAppearance"), sel("appearanceNamed:"), dark_name);
            if !dark_appearance.is_null() {
                msg_void_id(ns_win, sel("setAppearance:"), dark_appearance);
            }

            let content_frame = NSRect {
                origin: NSPoint { x: 0.0, y: 0.0 },
                size: NSSize { width: 520.0, height: 404.0 },
            };
            let content = msg_id_rect(
                msg_id(cls("TlmWelcomeContentView"), sel("alloc")),
                sel("initWithFrame:"),
                content_frame,
            );
            msg_void_id(ns_win, sel("setContentView:"), content);
            msg_void_bool(content, sel("setWantsLayer:"), true);
            let layer = msg_id(content, sel("layer"));
            if !layer.is_null() {
                msg_void_id(layer, sel("setBackgroundColor:"), cg_color(0x0f, 0x17, 0x2a, 1.0));
            }

            let target = msg_id(msg_id(cls("TlmWelcomeTarget"), sel("alloc")), sel("init"));

            let title_font = msg_id_f64(cls("NSFont"), sel("boldSystemFontOfSize:"), 17.0);
            let section_font = msg_id_f64(cls("NSFont"), sel("boldSystemFontOfSize:"), 12.5);
            let sub_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 12.0);
            let input_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 14.0);

            let title = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 20.0, y: 16.0 },
                    size: NSSize { width: 480.0, height: 24.0 },
                },
                "Welcome to Nepali Typing",
                title_font,
                ns_color(0xf8, 0xfa, 0xfc, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), title);

            let subtitle = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 20.0, y: 42.0 },
                    size: NSSize { width: 480.0, height: 22.0 },
                },
                "Type Roman Nepali in any app and press Space to convert to Devanagari.",
                sub_font,
                ns_color(0x94, 0xa3, 0xb8, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), subtitle);

            // Live permission status banner
            let status_container = msg_id_rect(
                msg_id(cls("NSView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 20.0, y: 74.0 },
                    size: NSSize { width: 480.0, height: 54.0 },
                },
            );
            msg_void_bool(status_container, sel("setWantsLayer:"), true);
            let s_layer = msg_id(status_container, sel("layer"));
            if !s_layer.is_null() {
                msg_void_f64(s_layer, sel("setCornerRadius:"), 6.0);
                msg_void_f64(s_layer, sel("setBorderWidth:"), 1.0);
            }
            let status_label = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 10.0, y: 8.0 },
                    size: NSSize { width: 460.0, height: 38.0 },
                },
                "",
                sub_font,
                ns_color(0xdc, 0xfc, 0xe7, 1.0),
            );
            msg_void_id(status_container, sel("addSubview:"), status_label);
            msg_void_id(content, sel("addSubview:"), status_container);

            let accessibility_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 20.0, y: 136.0 },
                    size: NSSize { width: 230.0, height: 30.0 },
                },
                "Open Accessibility Settings",
                WelcomeCommand::OpenAccessibilitySettings,
                target,
            );
            msg_void_id(content, sel("addSubview:"), accessibility_btn);

            let shortcuts_hdr = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 20.0, y: 178.0 },
                    size: NSSize { width: 480.0, height: 18.0 },
                },
                "Quick Shortcuts",
                section_font,
                ns_color(0xcb, 0xd5, 0xe1, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), shortcuts_hdr);

            let shortcut_color = ns_color(0xe2, 0xe8, 0xf0, 1.0);
            let shortcut_labels = std::array::from_fn(|i| {
                let lbl = make_wrapping_label(
                    NSRect {
                        origin: NSPoint { x: 20.0, y: 200.0 + (i as f64) * 20.0 },
                        size: NSSize { width: 480.0, height: 18.0 },
                    },
                    "",
                    sub_font,
                    shortcut_color,
                );
                msg_void_id(content, sel("addSubview:"), lbl);
                lbl
            });

            let try_hdr = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 20.0, y: 274.0 },
                    size: NSSize { width: 480.0, height: 18.0 },
                },
                "Try typing below (for example: namaste nepal)",
                section_font,
                ns_color(0xcb, 0xd5, 0xe1, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), try_hdr);

            let test_input = msg_id_rect(
                msg_id(cls("NSTextField"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 20.0, y: 298.0 },
                    size: NSSize { width: 480.0, height: 34.0 },
                },
            );
            msg_void_bool(test_input, sel("setEditable:"), true);
            msg_void_bool(test_input, sel("setSelectable:"), true);
            msg_void_bool(test_input, sel("setBezeled:"), true);
            msg_void_usize(test_input, sel("setBezelStyle:"), 1);
            msg_void_bool(test_input, sel("setDrawsBackground:"), true);
            msg_void_id(test_input, sel("setBackgroundColor:"), ns_color(0x1e, 0x29, 0x3b, 1.0));
            msg_void_id(test_input, sel("setTextColor:"), ns_color(0xf8, 0xfa, 0xfc, 1.0));
            msg_void_id(test_input, sel("setFont:"), input_font);
            msg_void_id(
                test_input,
                sel("setPlaceholderString:"),
                ns_string("Type namaste and press Space..."),
            );
            msg_void_id(content, sel("addSubview:"), test_input);

            let done_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 404.0, y: 352.0 },
                    size: NSSize { width: 96.0, height: 32.0 },
                },
                "Done",
                WelcomeCommand::Done,
                target,
            );
            set_bezel_color(done_btn, ns_color(0x25, 0x63, 0xeb, 1.0));
            msg_void_id(content, sel("addSubview:"), done_btn);

            MacWelcomeUi {
                _target: target,
                status_container,
                status_label,
                accessibility_btn,
                shortcut_labels,
                test_input,
            }
        }
    }

    pub fn update(ui: &MacWelcomeUi, state: &WelcomeState) {
        unsafe {
            msg_void_id(
                ui.status_label,
                sel("setStringValue:"),
                ns_string(&state.status_banner_text()),
            );
            let s_layer = msg_id(ui.status_container, sel("layer"));
            if state.needs_permission() {
                msg_void_id(
                    ui.status_label,
                    sel("setTextColor:"),
                    ns_color(0xfe, 0xf3, 0xc7, 1.0),
                );
                if !s_layer.is_null() {
                    msg_void_id(
                        s_layer,
                        sel("setBackgroundColor:"),
                        cg_color(0x45, 0x1a, 0x03, 1.0),
                    );
                    msg_void_id(
                        s_layer,
                        sel("setBorderColor:"),
                        cg_color(0xf5, 0x9e, 0x0b, 1.0),
                    );
                }
                set_bezel_color(ui.accessibility_btn, ns_color(0xd9, 0x77, 0x06, 1.0));
            } else {
                msg_void_id(
                    ui.status_label,
                    sel("setTextColor:"),
                    ns_color(0xdc, 0xfc, 0xe7, 1.0),
                );
                if !s_layer.is_null() {
                    msg_void_id(
                        s_layer,
                        sel("setBackgroundColor:"),
                        cg_color(0x14, 0x53, 0x2d, 1.0),
                    );
                    msg_void_id(
                        s_layer,
                        sel("setBorderColor:"),
                        cg_color(0x22, 0xc5, 0x5e, 1.0),
                    );
                }
                set_bezel_color(ui.accessibility_btn, ns_color(0x33, 0x41, 0x55, 1.0));
            }

            for (lbl, line) in ui.shortcut_labels.iter().zip(state.shortcut_summary_lines()) {
                msg_void_id(*lbl, sel("setStringValue:"), ns_string(&line));
            }
        }
    }

    pub fn show(window: &Window, ui: &MacWelcomeUi) {
        let ns_win = window.ns_window() as Id;
        unsafe {
            let app = msg_id(cls("NSApplication"), sel("sharedApplication"));
            if !app.is_null() {
                msg_void_bool(app, sel("activateIgnoringOtherApps:"), true);
            }
        }
        window.set_visible(true);
        window.set_focus();
        unsafe {
            let _ = msg_bool_id(ns_win, sel("makeFirstResponder:"), ui.test_input);
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::WelcomeState;
    use crate::platform_ffi::windows::{
        wide, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, SelectObject,
        SetBkMode, SetTextColor, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, HWND,
        RECT, TRANSPARENT,
    };
    use std::ffi::c_void;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;

    const DT_WORDBREAK: u32 = 0x0010;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_TABSTOP: u32 = 0x0001_0000;
    const WS_BORDER: u32 = 0x0080_0000;
    const ES_AUTOHSCROLL: u32 = 0x0080;
    const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
    const WM_SETFONT: u32 = 0x0030;

    #[repr(C)]
    struct PAINTSTRUCT {
        hdc: HDC,
        f_erase: i32,
        rc_paint: RECT,
        f_restore: i32,
        f_inc_update: i32,
        rgb_reserved: [u8; 32],
    }

    #[link(name = "user32")]
    extern "system" {
        fn BeginPaint(hwnd: HWND, lp_paint: *mut PAINTSTRUCT) -> HDC;
        fn EndPaint(hwnd: HWND, lp_paint: *const PAINTSTRUCT) -> i32;
        fn InvalidateRect(hwnd: HWND, lp_rect: *const RECT, b_erase: i32) -> i32;
        fn GetClientRect(hwnd: HWND, lp_rect: *mut RECT) -> i32;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: HWND,
            h_menu: *mut c_void,
            h_instance: *mut c_void,
            lp_param: *mut c_void,
        ) -> HWND;
        fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn SetFocus(hwnd: HWND) -> HWND;
    }

    pub struct WinWelcomeUi {
        edit_hwnd: HWND,
        edit_font: HFONT,
    }

    impl Drop for WinWelcomeUi {
        fn drop(&mut self) {
            if !self.edit_font.is_null() {
                // SAFETY: `edit_font` was created by `CreateFontW`.
                unsafe {
                    DeleteObject(self.edit_font);
                }
            }
        }
    }

    pub fn configure(window: &Window) -> WinWelcomeUi {
        let parent = window.hwnd() as HWND;
        let sf = window.scale_factor().max(1.0);
        let px = |logical: i32| ((logical as f64) * sf).round() as i32;
        let class_w = wide("EDIT");
        let empty_w = wide("");
        let face = wide("Segoe UI");
        // SAFETY: Valid parent HWND from `tao::window::Window`.
        unsafe {
            let edit_hwnd = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                class_w.as_ptr(),
                empty_w.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
                px(18),
                px(266),
                px(484),
                px(34),
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let edit_font = CreateFontW(
                -px(16).max(13),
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
            if !edit_hwnd.is_null() && !edit_font.is_null() {
                SendMessageW(edit_hwnd, WM_SETFONT, edit_font as usize, 1);
            }
            WinWelcomeUi {
                edit_hwnd,
                edit_font,
            }
        }
    }

    pub fn focus_input(ui: &WinWelcomeUi) {
        if !ui.edit_hwnd.is_null() {
            // SAFETY: Child EDIT control owned by parent window.
            unsafe {
                SetFocus(ui.edit_hwnd);
            }
        }
    }

    pub fn invalidate(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        // SAFETY: Valid HWND from tao Window.
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }

    pub fn paint(window: &Window, state: &WelcomeState) {
        let hwnd = window.hwnd() as HWND;
        let sf = window.scale_factor().max(1.0);
        let px = |logical: i32| ((logical as f64) * sf).round() as i32;

        // SAFETY: Valid HWND and all GDI resources are released before EndPaint.
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.is_null() {
                return;
            }
            let mut client = RECT::default();
            let (w, h) = if GetClientRect(hwnd, &mut client) != 0
                && client.right > 0
                && client.bottom > 0
            {
                (client.right, client.bottom)
            } else {
                (px(520), px(366))
            };

            let bg = CreateSolidBrush(0x002A_170F);
            let ok_bg = CreateSolidBrush(0x002D_5314);
            let warn_bg = CreateSolidBrush(0x0003_1A45);
            let done_bg = CreateSolidBrush(0x00EB_6325);

            let full = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(hdc, &full, bg);

            let face = wide("Segoe UI");
            let font = CreateFontW(
                -px(14).max(12),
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
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT);

            SetTextColor(hdc, 0x00FC_FAF8);
            let mut title_r = RECT { left: px(18), top: px(14), right: w - px(18), bottom: px(38) };
            let title_w = wide("Welcome to Nepali Typing");
            DrawTextW(
                hdc,
                title_w.as_ptr(),
                (title_w.len() - 1) as i32,
                &mut title_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            SetTextColor(hdc, 0x00B8_A394);
            let mut sub_r = RECT { left: px(18), top: px(40), right: w - px(18), bottom: px(62) };
            let sub_w = wide("Type Roman Nepali in any app and press Space to convert.");
            DrawTextW(
                hdc,
                sub_w.as_ptr(),
                (sub_w.len() - 1) as i32,
                &mut sub_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            let mut banner_r =
                RECT { left: px(18), top: px(72), right: w - px(18), bottom: px(124) };
            FillRect(hdc, &banner_r, if state.needs_permission() { warn_bg } else { ok_bg });
            SetTextColor(hdc, if state.needs_permission() { 0x00C7_F3FE } else { 0x00E7_FCDC });
            banner_r.left += px(10);
            banner_r.right -= px(10);
            banner_r.top += px(8);
            banner_r.bottom -= px(8);
            let banner_w = wide(&state.status_banner_text());
            DrawTextW(
                hdc,
                banner_w.as_ptr(),
                (banner_w.len() - 1) as i32,
                &mut banner_r,
                DT_LEFT | DT_WORDBREAK,
            );

            SetTextColor(hdc, 0x00E1_D5CB);
            let mut hdr_r = RECT { left: px(18), top: px(136), right: w - px(18), bottom: px(158) };
            let hdr_w = wide("Quick Shortcuts");
            DrawTextW(
                hdc,
                hdr_w.as_ptr(),
                (hdr_w.len() - 1) as i32,
                &mut hdr_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            SetTextColor(hdc, 0x00F0_E8E2);
            for (i, line) in state.shortcut_summary_lines().iter().enumerate() {
                let y = 160 + (i as i32) * 22;
                let mut r = RECT { left: px(18), top: px(y), right: w - px(18), bottom: px(y + 20) };
                let lw = wide(line);
                DrawTextW(
                    hdc,
                    lw.as_ptr(),
                    (lw.len() - 1) as i32,
                    &mut r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            }

            SetTextColor(hdc, 0x00E1_D5CB);
            let mut try_r = RECT { left: px(18), top: px(240), right: w - px(18), bottom: px(262) };
            let try_w = wide("Try typing below (for example: namaste nepal)");
            DrawTextW(
                hdc,
                try_w.as_ptr(),
                (try_w.len() - 1) as i32,
                &mut try_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            let mut done_r =
                RECT { left: px(406), top: px(316), right: px(502), bottom: px(348) };
            FillRect(hdc, &done_r, done_bg);
            SetTextColor(hdc, 0x00FF_FFFF);
            let done_w = wide("Done");
            DrawTextW(
                hdc,
                done_w.as_ptr(),
                (done_w.len() - 1) as i32,
                &mut done_r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            SelectObject(hdc, old_font);
            DeleteObject(font);
            DeleteObject(bg);
            DeleteObject(ok_bg);
            DeleteObject(warn_bg);
            DeleteObject(done_bg);
            EndPaint(hwnd, &ps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::HotkeyPreset;

    #[test]
    fn welcome_state_tracks_active_shortcuts_and_permission_status() {
        let hk = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let mut st = WelcomeState::from_hotkeys(&hk, true, Some("Keyboard permission needed"));
        assert!(st.needs_permission());
        assert!(st.toggle_shortcut.contains("Space"));
        assert!(st.status_banner_text().contains("automatically"));
        assert!(st.shortcut_summary_lines()[0].contains(&st.toggle_shortcut));

        st.sync(&hk, None);
        assert!(!st.needs_permission());
        assert!(st.status_banner_text().contains("ready to type"));
    }

    #[test]
    fn command_tags_and_hit_testing_round_trip() {
        assert_eq!(
            tag_to_command(command_to_tag(WelcomeCommand::OpenAccessibilitySettings)),
            Some(WelcomeCommand::OpenAccessibilitySettings)
        );
        assert_eq!(
            tag_to_command(command_to_tag(WelcomeCommand::Done)),
            Some(WelcomeCommand::Done)
        );
        assert_eq!(tag_to_command(999), None);
        assert_eq!(hit_test_command(450.0, 330.0), Some(WelcomeCommand::Done));
        assert_eq!(hit_test_command(20.0, 20.0), None);
    }
}
