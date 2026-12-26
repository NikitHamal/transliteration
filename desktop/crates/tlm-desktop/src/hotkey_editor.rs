//! Live shortcut editor window built on the existing `tao` event loop and native platform controls.

use crate::hotkeys::{
    format_optional_chord, HotkeyAction, HotkeyChord, HotkeyModifiers, HotkeyPreset,
    HotkeyValidationError, Hotkeys,
};
use rdev::Key;
use std::sync::atomic::{AtomicBool, Ordering};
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

#[cfg(any(target_os = "windows", test))]
pub(crate) fn physical_to_logical(x: f64, y: f64, scale_factor: f64) -> (f64, f64) {
    let sf = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor.max(1.0)
    } else {
        1.0
    };
    (x / sf, y / sf)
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

#[cfg(any(target_os = "macos", test))]
fn command_to_tag(cmd: EditorCommand) -> isize {
    match cmd {
        EditorCommand::SelectPreset(preset) => HotkeyPreset::BUILTIN
            .iter()
            .position(|&p| p == preset)
            .map(|i| i as isize)
            .unwrap_or(-1),
        EditorCommand::ResetDefaults => 100,
        EditorCommand::StartRecord(action) => HotkeyAction::ALL
            .iter()
            .position(|&a| a == action)
            .map(|i| 200 + i as isize)
            .unwrap_or(-1),
        EditorCommand::ClearAction(action) => HotkeyAction::ALL
            .iter()
            .position(|&a| a == action)
            .map(|i| 300 + i as isize)
            .unwrap_or(-1),
        EditorCommand::Close => 400,
    }
}

#[cfg(any(target_os = "macos", test))]
fn tag_to_command(tag: isize) -> Option<EditorCommand> {
    if (0..HotkeyPreset::BUILTIN.len() as isize).contains(&tag) {
        return Some(EditorCommand::SelectPreset(HotkeyPreset::BUILTIN[tag as usize]));
    }
    if tag == 100 {
        return Some(EditorCommand::ResetDefaults);
    }
    if (200..200 + HotkeyAction::ALL.len() as isize).contains(&tag) {
        return Some(EditorCommand::StartRecord(HotkeyAction::ALL[(tag - 200) as usize]));
    }
    if (300..300 + HotkeyAction::ALL.len() as isize).contains(&tag) {
        return Some(EditorCommand::ClearAction(HotkeyAction::ALL[(tag - 300) as usize]));
    }
    if tag == 400 {
        return Some(EditorCommand::Close);
    }
    None
}

pub struct ShortcutEditorWindow {
    window: Window,
    visible: bool,
    recording_flag: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    ui: linux_ui::EditorWidgets,
    #[cfg(target_os = "macos")]
    ui: macos_ui::MacEditorUi,
    #[cfg(target_os = "windows")]
    cursor_pos: (f64, f64),
}

impl Drop for ShortcutEditorWindow {
    fn drop(&mut self) {
        self.recording_flag.store(false, Ordering::Release);
    }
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
        let ui = linux_ui::build_widgets(&window, recording_flag.clone(), send_cmd);

        #[cfg(target_os = "macos")]
        let ui = macos_ui::configure(&window, recording_flag.clone(), send_cmd);

        #[cfg(target_os = "windows")]
        {
            let _ = send_cmd;
        }

        Ok(Self {
            window,
            visible: false,
            recording_flag,
            #[cfg(target_os = "linux")]
            ui,
            #[cfg(target_os = "macos")]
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

    pub fn show(&mut self, state: &ShortcutEditorState) {
        self.visible = true;
        #[cfg(target_os = "linux")]
        {
            self.refresh(state);
            linux_ui::show(&self.window);
        }
        #[cfg(target_os = "macos")]
        {
            self.refresh(state);
            self.window.set_visible(true);
            self.window.set_focus();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = state;
            self.window.set_visible(true);
            self.window.set_focus();
            windows_ui::invalidate(&self.window);
        }
    }

    pub fn hide(&mut self) {
        self.recording_flag.store(false, Ordering::Release);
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
        {
            let _ = state;
            windows_ui::invalidate(&self.window);
        }

        #[cfg(target_os = "macos")]
        macos_ui::update(&self.window, &self.ui, state);
    }

    pub fn on_redraw(&mut self, state: &ShortcutEditorState) {
        #[cfg(target_os = "windows")]
        windows_ui::paint(&self.window, state);

        #[cfg(not(target_os = "windows"))]
        self.refresh(state);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn on_cursor_moved(&mut self, x: f64, y: f64) {
        #[cfg(target_os = "windows")]
        {
            self.cursor_pos = physical_to_logical(x, y, self.window.scale_factor());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (x, y);
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn on_mouse_click(&self) -> Option<EditorCommand> {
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
    const DT_WORDBREAK: u32 = 0x0010;
    const DT_SINGLELINE: u32 = 0x0020;

    #[repr(C)]
    #[derive(Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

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

    pub fn invalidate(window: &Window) {
        let hwnd = window.hwnd() as HWND;
        // SAFETY: Valid HWND from tao Window; null rect invalidates entire client area.
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }

    pub fn paint(window: &Window, state: &ShortcutEditorState) {
        let hwnd = window.hwnd() as HWND;
        let sf = window.scale_factor().max(1.0);
        let px = |logical: i32| ((logical as f64) * sf).round() as i32;
        let logical_w = 540;
        let logical_h = 456;

        // SAFETY: Valid HWND and all GDI resources are released before EndPaint.
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.is_null() {
                return;
            }

            let mut client = RECT::default();
            let (w, h) = if GetClientRect(hwnd, &mut client) != 0 && client.right > 0 && client.bottom > 0 {
                (client.right, client.bottom)
            } else {
                (px(logical_w), px(logical_h))
            };

            let bg = CreateSolidBrush(0x002A_170F);
            let btn_bg = CreateSolidBrush(0x003B_291E);
            let active_bg = CreateSolidBrush(0x00EB_6325);
            let rec_bg = CreateSolidBrush(0x0006_77D9);
            let err_bg = CreateSolidBrush(0x000A_0A45);

            let full = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(hdc, &full, bg);

            let face = wide("Segoe UI");
            let font = CreateFontW(
                -px(15).max(12),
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

            // Title & subtitle
            SetTextColor(hdc, 0x00FC_FAF8);
            let mut title_r = RECT { left: px(18), top: px(12), right: w - px(18), bottom: px(36) };
            let title_w = wide("Keyboard Shortcuts");
            DrawTextW(
                hdc,
                title_w.as_ptr(),
                (title_w.len() - 1) as i32,
                &mut title_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            SetTextColor(hdc, 0x00B8_A394);
            let mut sub_r = RECT { left: px(18), top: px(36), right: w - px(18), bottom: px(58) };
            let sub_w = wide("Pick a preset or click any shortcut to record a new chord.");
            DrawTextW(
                hdc,
                sub_w.as_ptr(),
                (sub_w.len() - 1) as i32,
                &mut sub_r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            // Preset buttons
            let presets = [
                (18, 155, HotkeyPreset::CtrlAlt.display_name(false), state.preset == HotkeyPreset::CtrlAlt),
                (181, 165, HotkeyPreset::CtrlShift.display_name(false), state.preset == HotkeyPreset::CtrlShift),
                (354, 80, HotkeyPreset::AltShift.display_name(false), state.preset == HotkeyPreset::AltShift),
                (442, 80, "Reset", false),
            ];
            for (x, bw, label, is_active) in presets {
                let mut r = RECT {
                    left: px(x),
                    top: px(66),
                    right: px(x + bw),
                    bottom: px(96),
                };
                FillRect(hdc, &r, if is_active { active_bg } else { btn_bg });
                SetTextColor(hdc, 0x00FF_FFFF);
                let txt = wide(label);
                DrawTextW(
                    hdc,
                    txt.as_ptr(),
                    (txt.len() - 1) as i32,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }

            // Action rows
            for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
                let y = 112 + (i as i32) * 40;
                SetTextColor(hdc, 0x00F0_E8E2);
                let mut lbl_r = RECT {
                    left: px(18),
                    top: px(y),
                    right: px(258),
                    bottom: px(y + 30),
                };
                let lbl_w = wide(action.label());
                DrawTextW(
                    hdc,
                    lbl_w.as_ptr(),
                    (lbl_w.len() - 1) as i32,
                    &mut lbl_r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );

                let mut rec_r = RECT {
                    left: px(265),
                    top: px(y),
                    right: px(440),
                    bottom: px(y + 30),
                };
                FillRect(hdc, &rec_r, if state.recording == Some(action) { rec_bg } else { btn_bg });
                SetTextColor(hdc, 0x00FF_FFFF);
                let rec_w = wide(&state.button_label(action));
                DrawTextW(
                    hdc,
                    rec_w.as_ptr(),
                    (rec_w.len() - 1) as i32,
                    &mut rec_r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                let mut clr_r = RECT {
                    left: px(448),
                    top: px(y),
                    right: px(522),
                    bottom: px(y + 30),
                };
                FillRect(hdc, &clr_r, btn_bg);
                SetTextColor(hdc, 0x00E1_D5CB);
                let clr_w = wide("Clear");
                DrawTextW(
                    hdc,
                    clr_w.as_ptr(),
                    (clr_w.len() - 1) as i32,
                    &mut clr_r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }

            // Feedback banner (word-wrapped so long conflict errors remain legible)
            let mut fb_r = RECT {
                left: px(18),
                top: px(352),
                right: w - px(18),
                bottom: px(400),
            };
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
            fb_r.left += px(8);
            fb_r.right -= px(8);
            fb_r.top += px(4);
            fb_r.bottom -= px(4);
            let fb_w = wide(fb_text);
            DrawTextW(
                hdc,
                fb_w.as_ptr(),
                (fb_w.len() - 1) as i32,
                &mut fb_r,
                DT_LEFT | DT_WORDBREAK,
            );

            // Close button
            let mut close_r = RECT {
                left: px(432),
                top: px(408),
                right: px(522),
                bottom: px(440),
            };
            FillRect(hdc, &close_r, btn_bg);
            SetTextColor(hdc, 0x00FF_FFFF);
            let close_w = wide("Close");
            DrawTextW(
                hdc,
                close_w.as_ptr(),
                (close_w.len() - 1) as i32,
                &mut close_r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            SelectObject(hdc, old_font);
            DeleteObject(font);
            DeleteObject(bg);
            DeleteObject(btn_bg);
            DeleteObject(active_bg);
            DeleteObject(rec_bg);
            DeleteObject(err_bg);
            EndPaint(hwnd, &ps);
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::{command_to_tag, tag_to_command, EditorCommand, ShortcutEditorState};
    use crate::hotkeys::{HotkeyAction, HotkeyPreset};
    use std::cell::RefCell;
    use std::ffi::{c_char, c_void, CString};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Once};
    use tao::platform::macos::WindowExtMacOS;
    use tao::window::Window;

    type Id = *mut c_void;
    type Sel = *const c_void;

    struct MacEditorCallback {
        recording_flag: Arc<AtomicBool>,
        send_cmd: Box<dyn Fn(EditorCommand) + 'static>,
    }

    thread_local! {
        static MAC_EDITOR_CALLBACK: RefCell<Option<MacEditorCallback>> = const { RefCell::new(None) };
    }

    static REGISTER_CLASSES: Once = Once::new();

    pub struct MacEditorUi {
        _target: Id,
        preset_buttons: Vec<(HotkeyPreset, Id)>,
        record_buttons: Vec<(HotkeyAction, Id)>,
        clear_buttons: Vec<(HotkeyAction, Id)>,
        feedback_container: Id,
        feedback_label: Id,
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
        fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra_bytes: usize) -> Id;
        fn objc_registerClassPair(cls: Id);
        fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> i8;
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

    unsafe fn msg_isize(obj: Id, s: Sel) -> isize {
        let f: extern "C" fn(Id, Sel) -> isize = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    unsafe fn msg_bool_sel(obj: Id, s: Sel, arg: Sel) -> bool {
        let f: extern "C" fn(Id, Sel, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, arg) != 0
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

    unsafe fn msg_void_sel(obj: Id, s: Sel, v: Sel) {
        let f: extern "C" fn(Id, Sel, Sel) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_id_f64(obj: Id, s: Sel, v: f64) -> Id {
        let f: extern "C" fn(Id, Sel, f64) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v)
    }

    unsafe fn msg_id_id(obj: Id, s: Sel, v: Id) -> Id {
        let f: extern "C" fn(Id, Sel, Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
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

    extern "C" fn view_is_flipped(_self: Id, _cmd: Sel) -> i8 {
        1
    }

    extern "C" fn view_perform_key_equivalent(_self: Id, _cmd: Sel, _event: Id) -> i8 {
        let recording = MAC_EDITOR_CALLBACK.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|cb| cb.recording_flag.load(Ordering::Acquire))
        });
        if recording { 1 } else { 0 }
    }

    extern "C" fn target_on_button_clicked(_self: Id, _cmd: Sel, sender: Id) {
        if sender.is_null() {
            return;
        }
        let tag = unsafe { msg_isize(sender, sel("tag")) };
        let Some(cmd) = tag_to_command(tag) else {
            return;
        };
        MAC_EDITOR_CALLBACK.with(|slot| {
            if let Some(cb) = slot.borrow().as_ref() {
                match cmd {
                    EditorCommand::StartRecord(_) => {
                        cb.recording_flag.store(true, Ordering::Release);
                    }
                    EditorCommand::ClearAction(_)
                    | EditorCommand::SelectPreset(_)
                    | EditorCommand::ResetDefaults
                    | EditorCommand::Close => {
                        cb.recording_flag.store(false, Ordering::Release);
                    }
                }
                (cb.send_cmd)(cmd);
            }
        });
    }

    unsafe fn register_objc_classes() {
        REGISTER_CLASSES.call_once(|| {
            let view_name = CString::new("TlmHotkeyEditorContentView").unwrap();
            let view_cls = objc_allocateClassPair(cls("NSView"), view_name.as_ptr(), 0);
            if !view_cls.is_null() {
                let bool_sig = CString::new("c@:").unwrap();
                let key_eq_sig = CString::new("c@:@").unwrap();
                class_addMethod(
                    view_cls,
                    sel("isFlipped"),
                    view_is_flipped as *const c_void,
                    bool_sig.as_ptr(),
                );
                class_addMethod(
                    view_cls,
                    sel("performKeyEquivalent:"),
                    view_perform_key_equivalent as *const c_void,
                    key_eq_sig.as_ptr(),
                );
                objc_registerClassPair(view_cls);
            }

            let target_name = CString::new("TlmHotkeyEditorTarget").unwrap();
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
        // NSLineBreakByWordWrapping = 0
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

    unsafe fn make_button(frame: NSRect, title: &str, cmd: EditorCommand, target: Id) -> Id {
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

    pub fn configure<F>(
        window: &Window,
        recording_flag: Arc<AtomicBool>,
        send_cmd: F,
    ) -> MacEditorUi
    where
        F: Fn(EditorCommand) + 'static,
    {
        MAC_EDITOR_CALLBACK.with(|slot| {
            *slot.borrow_mut() = Some(MacEditorCallback {
                recording_flag,
                send_cmd: Box::new(send_cmd),
            });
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
                size: NSSize { width: 540.0, height: 456.0 },
            };
            let content = msg_id_rect(
                msg_id(cls("TlmHotkeyEditorContentView"), sel("alloc")),
                sel("initWithFrame:"),
                content_frame,
            );
            msg_void_id(ns_win, sel("setContentView:"), content);
            msg_void_bool(content, sel("setWantsLayer:"), true);
            let layer = msg_id(content, sel("layer"));
            if !layer.is_null() {
                msg_void_id(layer, sel("setBackgroundColor:"), cg_color(0x0f, 0x17, 0x2a, 1.0));
            }

            let target = msg_id(msg_id(cls("TlmHotkeyEditorTarget"), sel("alloc")), sel("init"));

            let title_font = msg_id_f64(cls("NSFont"), sel("boldSystemFontOfSize:"), 16.0);
            let sub_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 12.0);
            let row_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 13.0);

            let title = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 12.0 },
                    size: NSSize { width: 504.0, height: 24.0 },
                },
                "Keyboard Shortcuts",
                title_font,
                ns_color(0xf8, 0xfa, 0xfc, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), title);

            let subtitle = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 36.0 },
                    size: NSSize { width: 504.0, height: 24.0 },
                },
                "Choose a conflict-safe preset or click any shortcut to record a new chord.",
                sub_font,
                ns_color(0x94, 0xa3, 0xb8, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), subtitle);

            // Preset buttons row + Reset button
            let preset_layout = [
                (HotkeyPreset::CtrlAlt, 18.0, 155.0),
                (HotkeyPreset::CtrlShift, 181.0, 165.0),
                (HotkeyPreset::AltShift, 354.0, 80.0),
            ];
            let mut preset_buttons = Vec::with_capacity(preset_layout.len());
            for (preset, x, w) in preset_layout {
                let btn = make_button(
                    NSRect {
                        origin: NSPoint { x, y: 66.0 },
                        size: NSSize { width: w, height: 30.0 },
                    },
                    preset.display_name(true),
                    EditorCommand::SelectPreset(preset),
                    target,
                );
                msg_void_id(content, sel("addSubview:"), btn);
                preset_buttons.push((preset, btn));
            }
            let reset_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 442.0, y: 66.0 },
                    size: NSSize { width: 80.0, height: 30.0 },
                },
                "Reset",
                EditorCommand::ResetDefaults,
                target,
            );
            msg_void_id(content, sel("addSubview:"), reset_btn);

            // Six action rows: wrapping label + Record button + Clear button
            let mut record_buttons = Vec::with_capacity(HotkeyAction::ALL.len());
            let mut clear_buttons = Vec::with_capacity(HotkeyAction::ALL.len());
            let label_color = ns_color(0xe2, 0xe8, 0xf0, 1.0);
            for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
                let y = 112.0 + (i as f64) * 40.0;
                let lbl = make_wrapping_label(
                    NSRect {
                        origin: NSPoint { x: 18.0, y: y + 4.0 },
                        size: NSSize { width: 240.0, height: 30.0 },
                    },
                    action.label(),
                    row_font,
                    label_color,
                );
                msg_void_id(content, sel("addSubview:"), lbl);

                let rec_btn = make_button(
                    NSRect {
                        origin: NSPoint { x: 265.0, y },
                        size: NSSize { width: 175.0, height: 30.0 },
                    },
                    "...",
                    EditorCommand::StartRecord(action),
                    target,
                );
                msg_void_id(content, sel("addSubview:"), rec_btn);
                record_buttons.push((action, rec_btn));

                let clr_btn = make_button(
                    NSRect {
                        origin: NSPoint { x: 448.0, y },
                        size: NSSize { width: 74.0, height: 30.0 },
                    },
                    "Clear",
                    EditorCommand::ClearAction(action),
                    target,
                );
                msg_void_id(content, sel("addSubview:"), clr_btn);
                clear_buttons.push((action, clr_btn));
            }

            // Wrapping feedback banner
            let feedback_container = msg_id_rect(
                msg_id(cls("NSView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 18.0, y: 352.0 },
                    size: NSSize { width: 504.0, height: 48.0 },
                },
            );
            msg_void_bool(feedback_container, sel("setWantsLayer:"), true);
            let fb_layer = msg_id(feedback_container, sel("layer"));
            if !fb_layer.is_null() {
                msg_void_f64(fb_layer, sel("setCornerRadius:"), 6.0);
                msg_void_bool(fb_layer, sel("setMasksToBounds:"), true);
            }
            let feedback_label = make_wrapping_label(
                NSRect {
                    origin: NSPoint { x: 8.0, y: 4.0 },
                    size: NSSize { width: 488.0, height: 40.0 },
                },
                "Changes save immediately and update the tray menu.",
                sub_font,
                ns_color(0x94, 0xa3, 0xb8, 1.0),
            );
            msg_void_id(feedback_container, sel("addSubview:"), feedback_label);
            msg_void_id(content, sel("addSubview:"), feedback_container);

            // Close button
            let close_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 432.0, y: 408.0 },
                    size: NSSize { width: 90.0, height: 32.0 },
                },
                "Close",
                EditorCommand::Close,
                target,
            );
            msg_void_id(content, sel("addSubview:"), close_btn);

            MacEditorUi {
                _target: target,
                preset_buttons,
                record_buttons,
                clear_buttons,
                feedback_container,
                feedback_label,
            }
        }
    }

    pub fn update(window: &Window, ui: &MacEditorUi, state: &ShortcutEditorState) {
        let ns_win = window.ns_window() as Id;
        unsafe {
            if state.recording.is_some() {
                // Clear first responder so Space/Return doesn't re-click a focused NSButton.
                msg_void_id(ns_win, sel("makeFirstResponder:"), std::ptr::null_mut());
            }

            let active_color = ns_color(0x25, 0x63, 0xeb, 1.0);
            let recording_color = ns_color(0xd9, 0x77, 0x06, 1.0);
            let default_bezel: Id = std::ptr::null_mut();

            for &(preset, btn) in &ui.preset_buttons {
                let color = if state.preset == preset { active_color } else { default_bezel };
                set_bezel_color(btn, color);
            }

            for &(action, btn) in &ui.record_buttons {
                msg_void_id(btn, sel("setTitle:"), ns_string(&state.button_label(action)));
                let color = if state.recording == Some(action) {
                    recording_color
                } else {
                    default_bezel
                };
                set_bezel_color(btn, color);
            }

            for &(action, btn) in &ui.clear_buttons {
                msg_void_bool(btn, sel("setEnabled:"), state.hotkeys.get(action).is_some());
            }

            let fb_layer = msg_id(ui.feedback_container, sel("layer"));
            if let Some(err) = &state.error_message {
                msg_void_id(ui.feedback_label, sel("setStringValue:"), ns_string(err));
                msg_void_id(
                    ui.feedback_label,
                    sel("setTextColor:"),
                    ns_color(0xfe, 0xca, 0xca, 1.0),
                );
                if !fb_layer.is_null() {
                    msg_void_id(fb_layer, sel("setBackgroundColor:"), cg_color(0x45, 0x0a, 0x0a, 1.0));
                }
            } else if let Some(st) = &state.status_message {
                msg_void_id(ui.feedback_label, sel("setStringValue:"), ns_string(st));
                msg_void_id(
                    ui.feedback_label,
                    sel("setTextColor:"),
                    ns_color(0xbf, 0xdb, 0xfe, 1.0),
                );
                if !fb_layer.is_null() {
                    msg_void_id(fb_layer, sel("setBackgroundColor:"), cg_color(0x17, 0x25, 0x54, 1.0));
                }
            } else {
                msg_void_id(
                    ui.feedback_label,
                    sel("setStringValue:"),
                    ns_string("Changes save immediately and update the tray menu."),
                );
                msg_void_id(
                    ui.feedback_label,
                    sel("setTextColor:"),
                    ns_color(0x94, 0xa3, 0xb8, 1.0),
                );
                if !fb_layer.is_null() {
                    msg_void_id(fb_layer, sel("setBackgroundColor:"), cg_color(0, 0, 0, 0.0));
                }
            }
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

    #[test]
    fn physical_to_logical_scales_hidpi_coordinates_for_hit_testing() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            // Preset buttons
            let (lx, ly) = physical_to_logical(90.0 * scale, 80.0 * scale, scale);
            assert_eq!(
                hit_test_command(lx, ly),
                Some(EditorCommand::SelectPreset(HotkeyPreset::CtrlAlt)),
                "scale={scale}"
            );
            let (lx, ly) = physical_to_logical(260.0 * scale, 80.0 * scale, scale);
            assert_eq!(
                hit_test_command(lx, ly),
                Some(EditorCommand::SelectPreset(HotkeyPreset::CtrlShift)),
                "scale={scale}"
            );
            let (lx, ly) = physical_to_logical(390.0 * scale, 80.0 * scale, scale);
            assert_eq!(
                hit_test_command(lx, ly),
                Some(EditorCommand::SelectPreset(HotkeyPreset::AltShift)),
                "scale={scale}"
            );
            let (lx, ly) = physical_to_logical(480.0 * scale, 80.0 * scale, scale);
            assert_eq!(
                hit_test_command(lx, ly),
                Some(EditorCommand::ResetDefaults),
                "scale={scale}"
            );

            // All 6 action rows: Record and Clear buttons
            for (i, action) in HotkeyAction::ALL.iter().copied().enumerate() {
                let row_y = 127.0 + (i as f64) * 40.0;
                let (rx, ry) = physical_to_logical(350.0 * scale, row_y * scale, scale);
                assert_eq!(
                    hit_test_command(rx, ry),
                    Some(EditorCommand::StartRecord(action)),
                    "record row {i} at scale={scale}"
                );
                let (cx, cy) = physical_to_logical(485.0 * scale, row_y * scale, scale);
                assert_eq!(
                    hit_test_command(cx, cy),
                    Some(EditorCommand::ClearAction(action)),
                    "clear row {i} at scale={scale}"
                );
            }

            // Close button
            let (lx, ly) = physical_to_logical(475.0 * scale, 424.0 * scale, scale);
            assert_eq!(hit_test_command(lx, ly), Some(EditorCommand::Close), "scale={scale}");
        }

        // Guard against invalid/zero/sub-1.0 scale factors
        assert_eq!(physical_to_logical(100.0, 200.0, 0.0), (100.0, 200.0));
        assert_eq!(physical_to_logical(100.0, 200.0, -2.0), (100.0, 200.0));
        assert_eq!(physical_to_logical(100.0, 200.0, f64::NAN), (100.0, 200.0));
    }

    #[test]
    fn macos_button_tags_round_trip_every_editor_command() {
        for preset in HotkeyPreset::BUILTIN {
            let cmd = EditorCommand::SelectPreset(preset);
            assert_eq!(tag_to_command(command_to_tag(cmd)), Some(cmd));
        }
        assert_eq!(
            tag_to_command(command_to_tag(EditorCommand::ResetDefaults)),
            Some(EditorCommand::ResetDefaults)
        );
        for action in HotkeyAction::ALL {
            let rec = EditorCommand::StartRecord(action);
            let clr = EditorCommand::ClearAction(action);
            assert_eq!(tag_to_command(command_to_tag(rec)), Some(rec));
            assert_eq!(tag_to_command(command_to_tag(clr)), Some(clr));
        }
        assert_eq!(
            tag_to_command(command_to_tag(EditorCommand::Close)),
            Some(EditorCommand::Close)
        );
        assert_eq!(tag_to_command(-1), None);
        assert_eq!(tag_to_command(999), None);
    }
}
