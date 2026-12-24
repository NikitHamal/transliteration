//! Live shortcut editor window built on the existing `tao` event loop and native platform controls.

use crate::hotkeys::{
    format_optional_chord, HotkeyAction, HotkeyChord, HotkeyModifiers, HotkeyPreset,
    HotkeyValidationError, Hotkeys,
};
use rdev::Key;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};

/// Commands emitted by user interaction inside the shortcut editor window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommand {
    StartRecord(HotkeyAction),
    ClearAction(HotkeyAction),
    SelectPreset(HotkeyPreset),
    ResetDefaults,
    Close,
}

/// Result of feeding a captured keystroke into `ShortcutEditorState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorOutcome {
    Ignored,
    Cancelled,
    Updated,
    ValidationError(HotkeyValidationError),
}

/// Platform-independent state machine for the live shortcut editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutEditorState {
    pub hotkeys: Hotkeys,
    pub preset: HotkeyPreset,
    pub recording: Option<HotkeyAction>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    pub is_macos: bool,
}

impl ShortcutEditorState {
    pub fn new(hotkeys: Hotkeys, preset: HotkeyPreset, is_macos: bool) -> Self {
        Self {
            hotkeys,
            preset,
            recording: None,
            status_message: None,
            error_message: None,
            is_macos,
        }
    }

    pub fn sync(&mut self, hotkeys: Hotkeys, preset: HotkeyPreset) {
        self.hotkeys = hotkeys;
        self.preset = preset;
        self.recording = None;
        self.error_message = None;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn start_recording(&mut self, action: HotkeyAction) {
        self.recording = Some(action);
        self.error_message = None;
        self.status_message = Some(format!(
            "Press a new shortcut for \"{}\" (Esc to cancel, Backspace to clear)...",
            action.label()
        ));
    }

    pub fn cancel_recording(&mut self) {
        self.recording = None;
        self.status_message = None;
        self.error_message = None;
    }

    pub fn handle_captured_key(&mut self, mods: HotkeyModifiers, key: Key) -> EditorOutcome {
        let Some(action) = self.recording else {
            return EditorOutcome::Ignored;
        };

        if key == Key::Escape && !mods.any() {
            self.recording = None;
            self.error_message = None;
            self.status_message = Some("Shortcut recording cancelled.".to_string());
            return EditorOutcome::Cancelled;
        }

        if matches!(key, Key::Backspace | Key::Delete) && !mods.any() {
            let _ = self.hotkeys.set(action, None);
            self.preset = self.hotkeys.detect_preset();
            self.recording = None;
            self.error_message = None;
            self.status_message = Some(format!("Cleared shortcut for \"{}\".", action.label()));
            return EditorOutcome::Updated;
        }

        let chord = HotkeyChord::new(mods, key);
        match self.hotkeys.set(action, Some(chord)) {
            Ok(()) => {
                self.preset = self.hotkeys.detect_preset();
                self.recording = None;
                self.error_message = None;
                self.status_message = Some(format!(
                    "Saved {} for \"{}\".",
                    chord.format_for(self.is_macos),
                    action.label()
                ));
                EditorOutcome::Updated
            }
            Err(err) => {
                self.error_message = Some(err.to_string());
                // Keep recording active so the user can immediately try another chord.
                EditorOutcome::ValidationError(err)
            }
        }
    }

    pub fn clear_action(&mut self, action: HotkeyAction) -> bool {
        let changed = self.hotkeys.get(action).is_some();
        let _ = self.hotkeys.set(action, None);
        self.preset = self.hotkeys.detect_preset();
        self.recording = None;
        self.error_message = None;
        self.status_message = Some(format!("Cleared shortcut for \"{}\".", action.label()));
        changed
    }

    pub fn apply_preset(&mut self, preset: HotkeyPreset) {
        self.hotkeys = Hotkeys::from_preset(preset);
        self.preset = preset;
        self.recording = None;
        self.error_message = None;
        self.status_message = Some(format!(
            "Applied preset: {}.",
            preset.display_name(self.is_macos)
        ));
    }

    pub fn reset_defaults(&mut self) {
        let default_preset = HotkeyPreset::platform_default();
        self.hotkeys = Hotkeys::from_preset(default_preset);
        self.preset = default_preset;
        self.recording = None;
        self.error_message = None;
        self.status_message = Some("Reset shortcuts to platform defaults.".to_string());
    }

    pub fn button_label(&self, action: HotkeyAction) -> String {
        if self.recording == Some(action) {
            "Press shortcut...".to_string()
        } else {
            format_optional_chord(self.hotkeys.get(action), self.is_macos)
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[cfg(not(target_os = "linux"))]
impl Rect {
    fn contains(self, px: f64, py: f64) -> bool {
        let x = px as i32;
        let y = py as i32;
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[cfg(not(target_os = "linux"))]
fn hit_test_command(px: f64, py: f64) -> Option<EditorCommand> {
    // Preset buttons row (y: 66..96)
    let preset_rects = [
        (Rect { x: 18, y: 66, w: 155, h: 30 }, EditorCommand::SelectPreset(HotkeyPreset::CtrlAlt)),
        (Rect { x: 181, y: 66, w: 165, h: 30 }, EditorCommand::SelectPreset(HotkeyPreset::CtrlShift)),
        (Rect { x: 354, y: 66, w: 80, h: 30 }, EditorCommand::SelectPreset(HotkeyPreset::AltShift)),
        (Rect { x: 442, y: 66, w: 80, h: 30 }, EditorCommand::ResetDefaults),
    ];
    for (r, cmd) in preset_rects {
        if r.contains(px, py) {
            return Some(cmd);
        }
    }

    // 6 action rows (y: 112 + i * 40)
    for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
        let y = 112 + (i as i32) * 40;
        let record_rect = Rect { x: 265, y, w: 175, h: 30 };
        let clear_rect = Rect { x: 448, y, w: 74, h: 30 };
        if record_rect.contains(px, py) {
            return Some(EditorCommand::StartRecord(action));
        }
        if clear_rect.contains(px, py) {
            return Some(EditorCommand::ClearAction(action));
        }
    }

    // Close button (bottom right)
    if (Rect { x: 432, y: 408, w: 90, h: 32 }).contains(px, py) {
        return Some(EditorCommand::Close);
    }

    None
}

pub struct ShortcutEditorWindow {
    window: Window,
    visible: bool,
    #[cfg(target_os = "linux")]
    ui: linux_ui::EditorWidgets,
    #[cfg(target_os = "macos")]
    text_field: *mut std::ffi::c_void,
    #[cfg(not(target_os = "linux"))]
    cursor_pos: (f64, f64),
}

impl ShortcutEditorWindow {
    pub fn new<T, F>(
        target: &EventLoopWindowTarget<T>,
        recording_flag: Arc<AtomicBool>,
        send_cmd: F,
    ) -> Result<Self, String>
    where
        F: Fn(EditorCommand) + Clone + 'static,
    {
        let window = WindowBuilder::new()
            .with_title("Nepali Typing — Customize Shortcuts")
            .with_resizable(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(540.0, 456.0))
            .build(target)
            .map_err(|e| format!("cannot create shortcut editor window: {e}"))?;

        #[cfg(target_os = "linux")]
        let ui = linux_ui::build_widgets(&window, recording_flag, send_cmd);

        #[cfg(target_os = "macos")]
        let text_field = {
            let _ = (recording_flag, send_cmd);
            macos_ui::configure(&window)
        };

        #[cfg(target_os = "windows")]
        {
            let _ = (recording_flag, send_cmd);
        }

        Ok(Self {
            window,
            visible: false,
            #[cfg(target_os = "linux")]
            ui,
            #[cfg(target_os = "macos")]
            text_field,
            #[cfg(not(target_os = "linux"))]
            cursor_pos: (0.0, 0.0),
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show(&mut self, state: &ShortcutEditorState) {
        self.visible = true;
        self.refresh(state);
        #[cfg(target_os = "linux")]
        linux_ui::show(&self.window);
        #[cfg(not(target_os = "linux"))]
        {
            self.window.set_visible(true);
            self.window.set_focus();
        }
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        #[cfg(target_os = "linux")]
        linux_ui::hide(&self.window);
        #[cfg(not(target_os = "linux"))]
        self.window.set_visible(false);
    }

    pub fn refresh(&mut self, state: &ShortcutEditorState) {
        #[cfg(target_os = "linux")]
        linux_ui::update_widgets(&self.ui, state);

        #[cfg(target_os = "windows")]
        windows_ui::paint(&self.window, state);

        #[cfg(target_os = "macos")]
        macos_ui::update(&self.window, self.text_field, state);
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn on_cursor_moved(&mut self, x: f64, y: f64) {
        #[cfg(not(target_os = "linux"))]
        {
            self.cursor_pos = (x, y);
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (x, y);
        }
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn on_mouse_click(&self) -> Option<EditorCommand> {
        #[cfg(not(target_os = "linux"))]
        {
            hit_test_command(self.cursor_pos.0, self.cursor_pos.1)
        }
        #[cfg(target_os = "linux")]
        {
            None
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::{EditorCommand, ShortcutEditorState};
    use crate::hotkeys::{HotkeyAction, HotkeyPreset};
    use gtk::prelude::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tao::platform::unix::WindowExtUnix;
    use tao::window::Window;

    pub struct EditorWidgets {
        preset_buttons: Vec<(HotkeyPreset, gtk::Button)>,
        record_buttons: Vec<(HotkeyAction, gtk::Button)>,
        clear_buttons: Vec<(HotkeyAction, gtk::Button)>,
        feedback_label: gtk::Label,
    }

    pub fn build_widgets<F>(
        window: &Window,
        recording_flag: Arc<AtomicBool>,
        send_cmd: F,
    ) -> EditorWidgets
    where
        F: Fn(EditorCommand) + Clone + 'static,
    {
        let gtk_win = window.gtk_window();
        gtk_win.set_resizable(false);

        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(
            b".tlm-editor { background-color: #0f172a; color: #f8fafc; padding: 16px; }
              .tlm-title { font-size: 16px; font-weight: bold; color: #f8fafc; }
              .tlm-subtitle { font-size: 12px; color: #94a3b8; }
              .tlm-section { font-size: 12px; font-weight: bold; color: #cbd5e1; }
              .tlm-action-label { font-size: 13px; color: #e2e8f0; }
              .tlm-btn { background: #1e293b; color: #f8fafc; border: 1px solid #475569; border-radius: 6px; padding: 5px 10px; }
              .tlm-btn:hover { background: #334155; }
              .tlm-btn-active { background: #2563eb; color: #ffffff; border: 1px solid #60a5fa; border-radius: 6px; padding: 5px 10px; font-weight: bold; }
              .tlm-btn-recording { background: #d97706; color: #ffffff; border: 1px solid #fbbf24; border-radius: 6px; padding: 5px 10px; font-weight: bold; }
              .tlm-btn-clear { background: #1e293b; color: #cbd5e1; border: 1px solid #475569; border-radius: 6px; padding: 5px 8px; }
              .tlm-error { background: #450a0a; color: #fecaca; border: 1px solid #ef4444; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-info { background: #172554; color: #bfdbfe; border: 1px solid #3b82f6; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-idle { color: #94a3b8; padding: 8px 2px; font-size: 12px; }",
        );
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.style_context().add_class("tlm-editor");

        let title = gtk::Label::new(Some("Keyboard Shortcuts"));
        title.set_xalign(0.0);
        title.style_context().add_class("tlm-title");
        root.pack_start(&title, false, false, 0);

        let subtitle = gtk::Label::new(Some(
            "Choose a conflict-safe preset or click any shortcut to record a new chord.",
        ));
        subtitle.set_xalign(0.0);
        subtitle.set_line_wrap(true);
        subtitle.style_context().add_class("tlm-subtitle");
        root.pack_start(&subtitle, false, false, 0);

        // Preset row
        let preset_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let mut preset_buttons = Vec::with_capacity(HotkeyPreset::BUILTIN.len());
        for preset in HotkeyPreset::BUILTIN {
            let btn = gtk::Button::with_label(preset.display_name(false));
            btn.style_context().add_class("tlm-btn");
            let cb = send_cmd.clone();
            btn.connect_clicked(move |_| cb(EditorCommand::SelectPreset(preset)));
            preset_box.pack_start(&btn, true, true, 0);
            preset_buttons.push((preset, btn));
        }
        let reset_btn = gtk::Button::with_label("Reset");
        reset_btn.style_context().add_class("tlm-btn");
        {
            let cb = send_cmd.clone();
            reset_btn.connect_clicked(move |_| cb(EditorCommand::ResetDefaults));
        }
        preset_box.pack_start(&reset_btn, false, false, 0);
        root.pack_start(&preset_box, false, false, 4);

        // Action rows
        let grid = gtk::Grid::new();
        grid.set_row_spacing(8);
        grid.set_column_spacing(10);

        let mut record_buttons = Vec::with_capacity(HotkeyAction::ALL.len());
        let mut clear_buttons = Vec::with_capacity(HotkeyAction::ALL.len());

        for (row, action) in HotkeyAction::ALL.iter().copied().enumerate() {
            let lbl = gtk::Label::new(Some(action.label()));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);
            lbl.style_context().add_class("tlm-action-label");

            let rec_btn = gtk::Button::with_label("...");
            rec_btn.set_size_request(175, -1);
            rec_btn.style_context().add_class("tlm-btn");
            {
                let cb = send_cmd.clone();
                rec_btn.connect_clicked(move |_| cb(EditorCommand::StartRecord(action)));
            }

            let clr_btn = gtk::Button::with_label("Clear");
            clr_btn.set_size_request(68, -1);
            clr_btn.style_context().add_class("tlm-btn-clear");
            {
                let cb = send_cmd.clone();
                clr_btn.connect_clicked(move |_| cb(EditorCommand::ClearAction(action)));
            }

            grid.attach(&lbl, 0, row as i32, 1, 1);
            grid.attach(&rec_btn, 1, row as i32, 1, 1);
            grid.attach(&clr_btn, 2, row as i32, 1, 1);

            record_buttons.push((action, rec_btn));
            clear_buttons.push((action, clr_btn));
        }
        root.pack_start(&grid, true, true, 4);

        // Inline error / status feedback banner
        let feedback_label = gtk::Label::new(Some(
            "Changes save immediately and update the tray menu.",
        ));
        feedback_label.set_xalign(0.0);
        feedback_label.set_line_wrap(true);
        feedback_label.style_context().add_class("tlm-idle");
        root.pack_start(&feedback_label, false, false, 4);

        // Footer
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let close_btn = gtk::Button::with_label("Close");
        close_btn.set_size_request(90, -1);
        close_btn.style_context().add_class("tlm-btn");
        {
            let cb = send_cmd.clone();
            close_btn.connect_clicked(move |_| cb(EditorCommand::Close));
        }
        footer.pack_end(&close_btn, false, false, 0);
        root.pack_end(&footer, false, false, 0);

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&root, true, true, 0);
        } else {
            gtk_win.add(&root);
        }

        // Hide instead of destroying on window close, and cancel recording.
        {
            let cb = send_cmd.clone();
            gtk_win.connect_delete_event(move |_, _| {
                cb(EditorCommand::Close);
                gtk::glib::Propagation::Stop
            });
        }

        // Suppress GTK widget activation while capturing a shortcut chord via rdev.
        gtk_win.connect_key_press_event(move |_, _| {
            if recording_flag.load(Ordering::Acquire) {
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });

        EditorWidgets {
            preset_buttons,
            record_buttons,
            clear_buttons,
            feedback_label,
        }
    }

    pub fn update_widgets(ui: &EditorWidgets, state: &ShortcutEditorState) {
        for (preset, btn) in &ui.preset_buttons {
            let ctx = btn.style_context();
            ctx.remove_class("tlm-btn");
            ctx.remove_class("tlm-btn-active");
            if state.preset == *preset {
                ctx.add_class("tlm-btn-active");
            } else {
                ctx.add_class("tlm-btn");
            }
        }

        for (action, btn) in &ui.record_buttons {
            btn.set_label(&state.button_label(*action));
            let ctx = btn.style_context();
            ctx.remove_class("tlm-btn");
            ctx.remove_class("tlm-btn-recording");
            if state.recording == Some(*action) {
                ctx.add_class("tlm-btn-recording");
            } else {
                ctx.add_class("tlm-btn");
            }
        }

        for (action, btn) in &ui.clear_buttons {
            btn.set_sensitive(state.hotkeys.get(*action).is_some());
        }

        let fctx = ui.feedback_label.style_context();
        fctx.remove_class("tlm-error");
        fctx.remove_class("tlm-info");
        fctx.remove_class("tlm-idle");
        if let Some(err) = &state.error_message {
            ui.feedback_label.set_text(err);
            fctx.add_class("tlm-error");
        } else if let Some(status) = &state.status_message {
            ui.feedback_label.set_text(status);
            fctx.add_class("tlm-info");
        } else {
            ui.feedback_label
                .set_text("Changes save immediately and update the tray menu.");
            fctx.add_class("tlm-idle");
        }
    }

    pub fn show(window: &Window) {
        let gtk_win = window.gtk_window();
        gtk_win.show_all();
        gtk_win.present();
    }

    pub fn hide(window: &Window) {
        window.gtk_window().hide();
    }
}

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::ShortcutEditorState;
    use crate::hotkeys::{HotkeyAction, HotkeyPreset};
    use std::ffi::c_void;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;

    type HWND = *mut c_void;
    type HDC = *mut c_void;
    type HGDIOBJ = *mut c_void;
    type HBRUSH = *mut c_void;
    type HFONT = *mut c_void;

    const TRANSPARENT: i32 = 1;
    const DT_LEFT: u32 = 0x0000;
    const DT_CENTER: u32 = 0x0001;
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
        fn GetDC(hwnd: HWND) -> HDC;
        fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        fn FillRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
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

    pub fn paint(window: &Window, state: &ShortcutEditorState) {
        let hwnd = window.hwnd() as HWND;
        let w = 540;
        let h = 456;
        // SAFETY: Valid HWND and all GDI resources are released before returning.
        unsafe {
            let hdc = GetDC(hwnd);
            if hdc.is_null() {
                return;
            }
            let bg = CreateSolidBrush(0x002A_170F);
            let btn_bg = CreateSolidBrush(0x003B_291E);
            let active_bg = CreateSolidBrush(0x00EB_6325);
            let rec_bg = CreateSolidBrush(0x0006_77D9);
            let err_bg = CreateSolidBrush(0x000A_0A45);

            let full = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(hdc, &full, bg);

            let face = wide("Segoe UI");
            let font = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT);

            // Title & subtitle
            SetTextColor(hdc, 0x00FC_FAF8);
            let mut title_r = RECT { left: 18, top: 12, right: w - 18, bottom: 36 };
            let title_w = wide("Keyboard Shortcuts");
            DrawTextW(hdc, title_w.as_ptr(), (title_w.len() - 1) as i32, &mut title_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            SetTextColor(hdc, 0x00B8_A394);
            let mut sub_r = RECT { left: 18, top: 36, right: w - 18, bottom: 58 };
            let sub_w = wide("Pick a preset or click any shortcut to record a new chord.");
            DrawTextW(hdc, sub_w.as_ptr(), (sub_w.len() - 1) as i32, &mut sub_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            // Preset buttons
            let presets = [
                (18, 155, HotkeyPreset::CtrlAlt.display_name(false), state.preset == HotkeyPreset::CtrlAlt),
                (181, 165, HotkeyPreset::CtrlShift.display_name(false), state.preset == HotkeyPreset::CtrlShift),
                (354, 80, HotkeyPreset::AltShift.display_name(false), state.preset == HotkeyPreset::AltShift),
                (442, 80, "Reset", false),
            ];
            for (x, bw, label, is_active) in presets {
                let mut r = RECT { left: x, top: 66, right: x + bw, bottom: 96 };
                FillRect(hdc, &r, if is_active { active_bg } else { btn_bg });
                SetTextColor(hdc, 0x00FF_FFFF);
                let txt = wide(label);
                DrawTextW(hdc, txt.as_ptr(), (txt.len() - 1) as i32, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }

            // Action rows
            for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
                let y = 112 + (i as i32) * 40;
                SetTextColor(hdc, 0x00F0_E8E2);
                let mut lbl_r = RECT { left: 18, top: y, right: 258, bottom: y + 30 };
                let lbl_w = wide(action.label());
                DrawTextW(hdc, lbl_w.as_ptr(), (lbl_w.len() - 1) as i32, &mut lbl_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                let mut rec_r = RECT { left: 265, top: y, right: 440, bottom: y + 30 };
                FillRect(hdc, &rec_r, if state.recording == Some(action) { rec_bg } else { btn_bg });
                SetTextColor(hdc, 0x00FF_FFFF);
                let rec_w = wide(&state.button_label(action));
                DrawTextW(hdc, rec_w.as_ptr(), (rec_w.len() - 1) as i32, &mut rec_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

                let mut clr_r = RECT { left: 448, top: y, right: 522, bottom: y + 30 };
                FillRect(hdc, &clr_r, btn_bg);
                SetTextColor(hdc, 0x00E1_D5CB);
                let clr_w = wide("Clear");
                DrawTextW(hdc, clr_w.as_ptr(), (clr_w.len() - 1) as i32, &mut clr_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }

            // Feedback banner
            let mut fb_r = RECT { left: 18, top: 360, right: w - 18, bottom: 396 };
            let fb_text = if let Some(err) = &state.error_message {
                FillRect(hdc, &fb_r, err_bg);
                SetTextColor(hdc, 0x00CA_CAFE);
                err.as_str()
            } else if let Some(st) = &state.status_message {
                SetTextColor(hdc, 0x00FE_DBBF);
                st.as_str()
            } else {
                SetTextColor(hdc, 0x00B8_A394);
                "Changes save immediately and update the tray menu."
            };
            fb_r.left += 8;
            let fb_w = wide(fb_text);
            DrawTextW(hdc, fb_w.as_ptr(), (fb_w.len() - 1) as i32, &mut fb_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            // Close button
            let mut close_r = RECT { left: 432, top: 408, right: 522, bottom: 440 };
            FillRect(hdc, &close_r, btn_bg);
            SetTextColor(hdc, 0x00FF_FFFF);
            let close_w = wide("Close");
            DrawTextW(hdc, close_w.as_ptr(), (close_w.len() - 1) as i32, &mut close_r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            SelectObject(hdc, old_font);
            DeleteObject(font);
            DeleteObject(bg);
            DeleteObject(btn_bg);
            DeleteObject(active_bg);
            DeleteObject(rec_bg);
            DeleteObject(err_bg);
            ReleaseDC(hwnd, hdc);
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::ShortcutEditorState;
    use crate::hotkeys::{HotkeyAction, HotkeyPreset};
    use std::ffi::{c_char, c_void, CString};
    use tao::platform::macos::WindowExtMacOS;
    use tao::window::Window;

    type Id = *mut c_void;
    type Sel = *const c_void;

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

    unsafe fn msg_void_bool(obj: Id, s: Sel, v: bool) {
        let f: extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, if v { 1 } else { 0 });
    }

    unsafe fn msg_void_id(obj: Id, s: Sel, v: Id) {
        let f: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_id_rect(obj: Id, s: Sel, r: NSRect) -> Id {
        let f: extern "C" fn(Id, Sel, NSRect) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r)
    }

    unsafe fn ns_string(s: &str) -> Id {
        let c = CString::new(s).unwrap_or_else(|_| CString::new("").unwrap());
        let f: extern "C" fn(Id, Sel, *const c_char) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(cls("NSString"), sel("stringWithUTF8String:"), c.as_ptr())
    }

    pub fn configure(window: &Window) -> Id {
        let ns_win = window.ns_window() as Id;
        unsafe {
            let content = msg_id(ns_win, sel("contentView"));
            let frame = NSRect {
                origin: NSPoint { x: 16.0, y: 12.0 },
                size: NSSize { width: 508.0, height: 432.0 },
            };
            let tf = msg_id_rect(msg_id(cls("NSTextField"), sel("alloc")), sel("initWithFrame:"), frame);
            msg_void_bool(tf, sel("setEditable:"), false);
            msg_void_bool(tf, sel("setSelectable:"), false);
            msg_void_bool(tf, sel("setBezeled:"), false);
            msg_void_bool(tf, sel("setDrawsBackground:"), false);
            msg_void_id(content, sel("addSubview:"), tf);
            tf
        }
    }

    pub fn update(_window: &Window, text_field: Id, state: &ShortcutEditorState) {
        let mut lines = Vec::new();
        lines.push("Keyboard Shortcuts".to_string());
        lines.push(format!("Active Preset: {}", state.preset.display_name(true)));
        lines.push(String::new());
        for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
            lines.push(format!(
                "{}. {:<30}  [ {} ]",
                i + 1,
                action.label(),
                state.button_label(action)
            ));
        }
        lines.push(String::new());
        if let Some(err) = &state.error_message {
            lines.push(format!("Error: {err}"));
        } else if let Some(st) = &state.status_message {
            lines.push(st.clone());
        } else {
            lines.push("Click a row to record a new chord (Esc to cancel, Backspace to clear).".to_string());
        }
        let body = lines.join("\n");
        unsafe {
            msg_void_id(text_field, sel("setStringValue:"), ns_string(&body));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_records_valid_chord_and_updates_preset() {
        let mut st = ShortcutEditorState::new(
            Hotkeys::from_preset(HotkeyPreset::CtrlAlt),
            HotkeyPreset::CtrlAlt,
            false,
        );
        st.start_recording(HotkeyAction::Toggle);
        assert!(st.is_recording());
        assert_eq!(st.button_label(HotkeyAction::Toggle), "Press shortcut...");

        let mods = HotkeyModifiers { ctrl: true, shift: true, alt: false, meta: false };
        let out = st.handle_captured_key(mods, Key::KeyK);
        assert_eq!(out, EditorOutcome::Updated);
        assert!(!st.is_recording());
        assert_eq!(st.preset, HotkeyPreset::Custom);
        assert_eq!(
            st.hotkeys.toggle,
            Some(HotkeyChord::new(mods, Key::KeyK))
        );
        assert!(st.error_message.is_none());
    }

    #[test]
    fn editor_rejects_duplicate_and_unmodified_keys_preserving_previous_binding() {
        let mut st = ShortcutEditorState::new(
            Hotkeys::from_preset(HotkeyPreset::CtrlAlt),
            HotkeyPreset::CtrlAlt,
            false,
        );
        let original_toggle = st.hotkeys.toggle;
        st.start_recording(HotkeyAction::Toggle);

        // Unmodified letter rejected
        let err1 = st.handle_captured_key(HotkeyModifiers::default(), Key::KeyA);
        assert_eq!(
            err1,
            EditorOutcome::ValidationError(HotkeyValidationError::MissingNonShiftModifier)
        );
        assert!(st.error_message.is_some());
        assert_eq!(st.hotkeys.toggle, original_toggle);
        assert!(st.is_recording());

        // Duplicate chord rejected
        let err2 = st.handle_captured_key(HotkeyModifiers::CTRL_ALT, Key::KeyF);
        assert_eq!(
            err2,
            EditorOutcome::ValidationError(HotkeyValidationError::Duplicate {
                existing_action: HotkeyAction::Fix
            })
        );
        assert!(st.error_message.as_deref().unwrap().contains("Fix spelling & spacing"));
        assert_eq!(st.hotkeys.toggle, original_toggle);

        // Escape cancels recording
        assert_eq!(
            st.handle_captured_key(HotkeyModifiers::default(), Key::Escape),
            EditorOutcome::Cancelled
        );
        assert!(!st.is_recording());
        assert_eq!(st.hotkeys.toggle, original_toggle);
    }

    #[test]
    fn editor_clears_action_switches_preset_and_resets_defaults() {
        let mut st = ShortcutEditorState::new(
            Hotkeys::from_preset(HotkeyPreset::CtrlAlt),
            HotkeyPreset::CtrlAlt,
            false,
        );
        st.start_recording(HotkeyAction::Revert);
        assert_eq!(
            st.handle_captured_key(HotkeyModifiers::default(), Key::Backspace),
            EditorOutcome::Updated
        );
        assert_eq!(st.hotkeys.revert, None);
        assert_eq!(st.button_label(HotkeyAction::Revert), "Unassigned");
        assert_eq!(st.preset, HotkeyPreset::Custom);

        st.apply_preset(HotkeyPreset::CtrlShift);
        assert_eq!(st.preset, HotkeyPreset::CtrlShift);
        assert_eq!(st.hotkeys, Hotkeys::from_preset(HotkeyPreset::CtrlShift));

        st.reset_defaults();
        assert_eq!(st.preset, HotkeyPreset::platform_default());
        assert_eq!(st.hotkeys, Hotkeys::from_preset(HotkeyPreset::platform_default()));
    }
}
