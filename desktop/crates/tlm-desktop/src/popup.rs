//! Non-focus-stealing floating candidate popup window built on the existing `tao` event loop.
//!
//! Displays up to 5 ranked Devanagari candidates with `1`-`5` shortcut badges and active selection
//! highlighting, using native platform text shaping (GDI on Windows, CoreText/AppKit on macOS,
//! Pango/GTK3 on Linux) so Devanagari conjuncts and matras render accurately.

use crate::caret::{
    clamp_to_work_area, fast_fallback_anchor, monitor_metrics_for, CaretAnchor, MonitorMetrics,
    RawCaretAnchor, SharedCaretState, WorkArea,
};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use tao::dpi::{LogicalPosition, LogicalSize};
#[cfg(target_os = "windows")]
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
#[cfg(not(target_os = "macos"))]
use tao::window::{Window, WindowBuilder};

pub const POPUP_WINDOW_TITLE: &str = "Nepali Candidates";
pub const PAGE_SIZE: usize = 5;
pub const MAX_CANDIDATES: usize = 15;
pub const HEADER_HEIGHT: i32 = 28;
pub const ROW_HEIGHT: i32 = 28;
pub const BOTTOM_PADDING: i32 = 10;
pub const MIN_POPUP_WIDTH: u32 = 280;
pub const MAX_POPUP_WIDTH: u32 = 440;

pub type SharedPopupBounds = Arc<Mutex<Option<PopupBounds>>>;
pub type ClickCallback = Arc<dyn Fn(usize) + Send + Sync>;

/// Screen-space bounding box of the visible candidate popup, used to coordinate global
/// `ButtonPress` events with in-popup candidate clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub candidate_count: usize,
}

impl PopupBounds {
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x as f64
            && px < (self.x + self.width) as f64
            && py >= self.y as f64
            && py < (self.y + self.height) as f64
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn row_at_screen_point(&self, px: f64, py: f64) -> Option<usize> {
        if !self.contains(px, py) {
            return None;
        }
        row_at_local_y(py - self.y as f64, self.candidate_count)
    }
}

/// Maps a window-local vertical coordinate (top-left origin, logical pixels) to a 0-based
/// candidate row index.
#[cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
pub fn row_at_local_y(local_y: f64, candidate_count: usize) -> Option<usize> {
    if candidate_count == 0 || local_y < HEADER_HEIGHT as f64 {
        return None;
    }
    let idx = ((local_y - HEADER_HEIGHT as f64) / ROW_HEIGHT as f64).floor() as usize;
    if idx < candidate_count {
        Some(idx)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupModel {
    pub roman: String,
    pub candidates: Vec<String>,
    pub selected: usize,
    pub preeti: bool,
}

impl PopupModel {
    pub fn new(roman: String, mut candidates: Vec<String>, selected: usize, preeti: bool) -> Self {
        candidates.truncate(MAX_CANDIDATES);
        let sel = if candidates.is_empty() {
            0
        } else {
            selected.min(candidates.len() - 1)
        };
        Self { roman, candidates, selected: sel, preeti }
    }

    /// 0-based active page index derived from `selected`.
    pub fn page(&self) -> usize {
        self.selected / PAGE_SIZE
    }

    /// Total number of pages (0 when there are no candidates).
    pub fn page_count(&self) -> usize {
        if self.candidates.is_empty() {
            0
        } else {
            self.candidates.len().div_ceil(PAGE_SIZE)
        }
    }

    /// 0-based global index of the first candidate on the active page.
    pub fn page_start(&self) -> usize {
        self.page() * PAGE_SIZE
    }

    /// Visible candidate slice (at most `PAGE_SIZE = 5` items) for the active page.
    pub fn visible_candidates(&self) -> &[String] {
        let start = self.page_start().min(self.candidates.len());
        let end = (start + PAGE_SIZE).min(self.candidates.len());
        &self.candidates[start..end]
    }

    /// 0-based selected row index within the active page (`0..PAGE_SIZE`).
    pub fn selected_in_page(&self) -> usize {
        self.selected.saturating_sub(self.page_start())
    }

    /// Page indicator badge (e.g., `"1/3"`) when more than one page is available.
    pub fn page_badge(&self) -> Option<String> {
        let total = self.page_count();
        if total > 1 {
            Some(format!("{}/{}", self.page() + 1, total))
        } else {
            None
        }
    }

    /// Computes compact popup dimensions in logical pixels, accounting for both the full header
    /// text (roman input, optional Preeti/page badges, and shortcut hints) and visible candidate
    /// row widths.
    pub fn dimensions(&self) -> (u32, u32) {
        let visible = self.visible_candidates();
        let header_chars = self.windows_header_text().chars().count();
        let header_width = (header_chars as u32) * 8 + 32;
        let max_cand_chars = visible
            .iter()
            .map(|c| c.chars().count())
            .max()
            .unwrap_or(4);
        let cand_width = (max_cand_chars as u32) * 14 + 104;
        let width = header_width.max(cand_width).clamp(MIN_POPUP_WIDTH, MAX_POPUP_WIDTH);
        let rows = visible.len().max(1) as u32;
        let height = HEADER_HEIGHT as u32 + rows * ROW_HEIGHT as u32 + BOTTOM_PADDING as u32;
        (width, height)
    }

    /// Header text for Windows GDI / macOS popup rendering and cross-platform width calculation.
    pub fn windows_header_text(&self) -> String {
        let page_part = self
            .page_badge()
            .map(|b| format!("  [{b}]"))
            .unwrap_or_default();
        if self.preeti {
            format!("{}  [Preeti]{page_part}  (1-5 / Enter / Space / Esc)", self.roman)
        } else {
            format!("{}{page_part}  (1-5 / Enter / Space / Esc)", self.roman)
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
        let visible = self.visible_candidates();
        let sel_in_page = self.selected_in_page();
        let page_part = self
            .page_badge()
            .map(|b| format!("  [{b}]"))
            .unwrap_or_default();
        let mut lines = Vec::with_capacity(visible.len() + 1);
        if self.preeti {
            lines.push(format!("  {}  [Preeti]{page_part}   (1-5 / Enter / Space / Esc)", self.roman));
        } else {
            lines.push(format!("  {}{page_part}   (1-5 / Enter / Space / Esc)", self.roman));
        }
        for (i, c) in visible.iter().enumerate() {
            let marker = if i == sel_in_page { "▸" } else { " " };
            lines.push(format!("{marker} {}. {c}", i + 1));
        }
        lines
    }
}

/// Reconciles requested logical popup geometry with the actual allocated GTK window geometry,
/// re-clamping against `work_area` if the allocated size exceeds the requested size, and returns
/// `(final_logical_pos, needs_reposition, physical_bounds)`.
#[cfg(any(target_os = "linux", test))]
#[allow(clippy::too_many_arguments)]
fn reconcile_linux_bounds(
    anchor: CaretAnchor,
    work_area: WorkArea,
    scale_factor: f64,
    requested_pos: (i32, i32),
    requested_size: (i32, i32),
    actual_pos: Option<(i32, i32)>,
    actual_size: Option<(i32, i32)>,
    candidate_count: usize,
) -> ((i32, i32), bool, PopupBounds) {
    let actual_w = actual_size
        .map(|(w, _)| w)
        .filter(|&w| w > 1)
        .unwrap_or(requested_size.0);
    let actual_h = actual_size
        .map(|(_, h)| h)
        .filter(|&h| h > 1)
        .unwrap_or(requested_size.1);

    let base_pos = actual_pos.unwrap_or(requested_pos);
    let (final_pos, needs_reposition) =
        if actual_w > requested_size.0 || actual_h > requested_size.1 {
            let clamped = clamp_to_work_area(anchor, actual_w, actual_h, work_area);
            (clamped, clamped != base_pos)
        } else {
            (base_pos, false)
        };

    let sf = scale_factor.max(1.0);
    let bounds = PopupBounds {
        x: (final_pos.0 as f64 * sf).round() as i32,
        y: (final_pos.1 as f64 * sf).round() as i32,
        width: (actual_w as f64 * sf).round() as i32,
        height: (actual_h as f64 * sf).round() as i32,
        candidate_count,
    };
    (final_pos, needs_reposition, bounds)
}

const DEFAULT_ANCHOR: CaretAnchor = CaretAnchor { x: 240, y: 240, line_height: 22 };
const DEFAULT_METRICS: MonitorMetrics = MonitorMetrics {
    work_area: WorkArea { left: 0, top: 0, right: 1920, bottom: 1080 },
    scale_factor: 1.0,
};

/// Caches the resolved caret anchor and monitor metrics for the duration of an active
/// preedit session so subsequent keystrokes and arrow/Tab/Page presses perform zero IPC.
pub(crate) struct PopupAnchorCache {
    caret: SharedCaretState,
    session_anchor: Option<CaretAnchor>,
    session_metrics: Option<MonitorMetrics>,
    awaiting_fresh: bool,
}

impl PopupAnchorCache {
    pub(crate) fn new(caret: SharedCaretState) -> Self {
        Self {
            caret,
            session_anchor: None,
            session_metrics: None,
            awaiting_fresh: false,
        }
    }

    /// Resolves `(CaretAnchor, MonitorMetrics)` for `CandidatePopup::show` without ever blocking
    /// on remote accessibility/X11 IPC.
    ///
    /// - When `visible` is true and a session anchor is already cached, returns it immediately
    ///   (zero caret IPC, zero monitor query).
    /// - When starting a new popup display (`visible == false`), reads the in-memory
    ///   `SharedCaretState` snapshot. If not yet fresh, schedules an async background refresh and
    ///   uses the provisional cached anchor (same window) or fast local `fallback_fn`.
    pub(crate) fn resolve_for_show(
        &mut self,
        visible: bool,
        fallback_fn: impl FnOnce() -> Option<CaretAnchor>,
        metrics_fn: impl FnOnce(CaretAnchor) -> Option<MonitorMetrics>,
    ) -> (CaretAnchor, MonitorMetrics) {
        if visible {
            if let (Some(anchor), Some(metrics)) = (self.session_anchor, self.session_metrics) {
                return (anchor, metrics);
            }
        }
        let snap = self.caret.snapshot();
        let anchor = if snap.fresh {
            self.awaiting_fresh = false;
            snap.raw
                .map(RawCaretAnchor::resolve)
                .or_else(fallback_fn)
                .unwrap_or(DEFAULT_ANCHOR)
        } else {
            self.caret.ensure_refresh_in_flight();
            self.awaiting_fresh = true;
            snap.raw
                .map(RawCaretAnchor::resolve)
                .or_else(fallback_fn)
                .unwrap_or(DEFAULT_ANCHOR)
        };
        let metrics = metrics_fn(anchor).unwrap_or(DEFAULT_METRICS);
        self.session_anchor = Some(anchor);
        self.session_metrics = Some(metrics);
        (anchor, metrics)
    }

    /// Applies an asynchronous caret update if the popup is currently visible and awaiting a
    /// fresh position for this preedit session. Returns `Some((anchor, metrics))` only when the
    /// popup should be repositioned.
    pub(crate) fn resolve_async_update(
        &mut self,
        visible: bool,
        metrics_fn: impl FnOnce(CaretAnchor) -> Option<MonitorMetrics>,
    ) -> Option<(CaretAnchor, MonitorMetrics)> {
        if !visible || !self.awaiting_fresh {
            return None;
        }
        let snap = self.caret.snapshot();
        if !snap.fresh {
            return None;
        }
        self.awaiting_fresh = false;
        let new_anchor = snap.raw.map(RawCaretAnchor::resolve)?;
        if self.session_anchor == Some(new_anchor) {
            return None;
        }
        let metrics = metrics_fn(new_anchor).unwrap_or(DEFAULT_METRICS);
        self.session_anchor = Some(new_anchor);
        self.session_metrics = Some(metrics);
        Some((new_anchor, metrics))
    }

    /// Clears the active session anchor when the popup hides and marks the shared caret snapshot
    /// stale so the next preedit session will refresh asynchronously while retaining a provisional
    /// fallback for the same window.
    pub(crate) fn on_hide(&mut self) {
        self.session_anchor = None;
        self.session_metrics = None;
        self.awaiting_fresh = false;
        self.caret.mark_stale();
    }
}

pub struct CandidatePopup {
    #[cfg(not(target_os = "macos"))]
    window: Window,
    visible: bool,
    bounds: SharedPopupBounds,
    anchor_cache: PopupAnchorCache,
    last_model: Option<PopupModel>,
    #[cfg(target_os = "linux")]
    ui: linux_ui::LinuxUi,
    #[cfg(target_os = "windows")]
    win_state: *mut windows_ui::WinPopupState,
    #[cfg(target_os = "macos")]
    ui: macos_ui::MacPopupUi,
}

impl CandidatePopup {
    pub fn new<T>(
        target: &EventLoopWindowTarget<T>,
        bounds: SharedPopupBounds,
        caret: SharedCaretState,
        on_click: ClickCallback,
    ) -> Result<Self, String> {
        #[cfg(not(target_os = "macos"))]
        let window = WindowBuilder::new()
            .with_title(POPUP_WINDOW_TITLE)
            .with_decorations(false)
            .with_always_on_top(true)
            .with_resizable(false)
            .with_focused(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(MIN_POPUP_WIDTH as f64, 170.0))
            .build(target)
            .map_err(|e| format!("cannot create popup window: {e}"))?;

        #[cfg(target_os = "macos")]
        let _ = target;

        #[cfg(target_os = "windows")]
        let win_state = windows_ui::configure_non_activating(&window, on_click);

        #[cfg(target_os = "macos")]
        let ui = macos_ui::configure_non_activating(on_click)?;

        #[cfg(target_os = "linux")]
        let ui = linux_ui::configure_non_activating(&window, bounds.clone(), on_click);

        Ok(Self {
            #[cfg(not(target_os = "macos"))]
            window,
            visible: false,
            bounds,
            anchor_cache: PopupAnchorCache::new(caret),
            last_model: None,
            #[cfg(target_os = "linux")]
            ui,
            #[cfg(target_os = "windows")]
            win_state,
            #[cfg(target_os = "macos")]
            ui,
        })
    }

    pub fn show(&mut self, model: &PopupModel) {
        if model.candidates.is_empty() {
            self.hide();
            return;
        }
        let (anchor, metrics) = self.anchor_cache.resolve_for_show(
            self.visible,
            fast_fallback_anchor,
            monitor_metrics_for,
        );
        self.last_model = Some(model.clone());
        self.show_at(model, anchor, metrics);
    }

    /// Repositions the visible popup when the background caret watcher finishes resolving a fresh
    /// anchor for the current preedit session.
    pub fn on_caret_updated(&mut self) {
        if let Some((anchor, metrics)) = self
            .anchor_cache
            .resolve_async_update(self.visible, monitor_metrics_for)
        {
            if let Some(model) = self.last_model.clone() {
                self.show_at(&model, anchor, metrics);
            }
        }
    }

    fn show_at(&mut self, model: &PopupModel, anchor: CaretAnchor, metrics: MonitorMetrics) {
        #[cfg(target_os = "windows")]
        {
            let (phys_w, phys_h) = model.scaled_dimensions(metrics.scale_factor);
            let (x, y) = clamp_to_work_area(anchor, phys_w, phys_h, metrics.work_area);
            windows_ui::show_and_paint(
                &self.window,
                self.win_state,
                model,
                x,
                y,
                phys_w,
                phys_h,
                metrics.scale_factor,
            );
            self.visible = true;
            if let Ok(mut b) = self.bounds.lock() {
                *b = Some(PopupBounds {
                    x,
                    y,
                    width: phys_w,
                    height: phys_h,
                    candidate_count: model.visible_candidates().len(),
                });
            }
        }

        #[cfg(target_os = "macos")]
        {
            let (w, h) = model.dimensions();
            let (x, y) = clamp_to_work_area(anchor, w as i32, h as i32, metrics.work_area);
            macos_ui::show_and_update(&self.ui, model, x as f64, y as f64, w as f64, h as f64);
            self.visible = true;
            if let Ok(mut b) = self.bounds.lock() {
                *b = Some(PopupBounds {
                    x,
                    y,
                    width: w as i32,
                    height: h as i32,
                    candidate_count: model.visible_candidates().len(),
                });
            }
        }

        #[cfg(target_os = "linux")]
        {
            let (w, h) = model.dimensions();
            let (x, y) = clamp_to_work_area(anchor, w as i32, h as i32, metrics.work_area);
            linux_ui::set_scale_factor(&self.ui, metrics.scale_factor);
            self.window.set_inner_size(LogicalSize::new(w as f64, h as f64));
            self.window.set_outer_position(LogicalPosition::new(x as f64, y as f64));
            linux_ui::show_and_update(&self.window, &self.ui, model);
            self.visible = true;

            let actual = linux_ui::actual_geometry(&self.window, w as i32, h as i32);
            let ((final_x, final_y), needs_reposition, synced_bounds) = reconcile_linux_bounds(
                anchor,
                metrics.work_area,
                metrics.scale_factor,
                (x, y),
                (w as i32, h as i32),
                actual.pos,
                actual.size,
                model.visible_candidates().len(),
            );
            if needs_reposition {
                self.window
                    .set_outer_position(LogicalPosition::new(final_x as f64, final_y as f64));
            }
            if let Ok(mut b) = self.bounds.lock() {
                *b = Some(synced_bounds);
            }
        }
    }

    pub fn hide(&mut self) {
        if let Ok(mut b) = self.bounds.lock() {
            *b = None;
        }
        self.last_model = None;
        self.anchor_cache.on_hide();
        if !self.visible {
            return;
        }
        self.visible = false;
        #[cfg(target_os = "windows")]
        windows_ui::hide(&self.window);
        #[cfg(target_os = "macos")]
        macos_ui::hide(&self.ui);
        #[cfg(target_os = "linux")]
        linux_ui::hide(&self.window);
    }
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::{ClickCallback, PopupModel, SharedPopupBounds, HEADER_HEIGHT, PAGE_SIZE, ROW_HEIGHT};
    use gtk::prelude::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use tao::platform::unix::WindowExtUnix;
    use tao::window::Window;

    pub struct LinuxUi {
        header: gtk::Label,
        rows: Vec<(gtk::EventBox, gtk::Label)>,
        scale_bits: Arc<AtomicU64>,
    }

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
        let page_badge = model
            .page_badge()
            .map(|b| format!(" <span background='#334155' foreground='#cbd5e1' size='small'><b> {b} </b></span>"))
            .unwrap_or_default();
        format!(
            "<span foreground='#94a3b8' size='small'><b>{}</b>{}{}  (1-5 / Enter / Space / Esc)</span>",
            escape_pango(&model.roman),
            badge,
            page_badge
        )
    }

    fn row_markup(idx: usize, candidate: &str, selected: bool) -> String {
        let esc = escape_pango(candidate);
        if selected {
            format!(
                "<span foreground='#ffffff' size='large'><b> {}. {} </b></span>",
                idx + 1,
                esc
            )
        } else {
            format!(
                "<span foreground='#e2e8f0' size='large'> {}. {} </span>",
                idx + 1,
                esc
            )
        }
    }

    pub fn configure_non_activating(
        window: &Window,
        bounds: SharedPopupBounds,
        on_click: ClickCallback,
    ) -> LinuxUi {
        let gtk_win = window.gtk_window();
        gtk_win.set_accept_focus(false);
        gtk_win.set_focus_on_map(false);
        gtk_win.set_skip_taskbar_hint(true);
        gtk_win.set_skip_pager_hint(true);
        gtk_win.set_decorated(false);
        gtk_win.set_keep_above(true);
        gtk_win.set_type_hint(gtk::gdk::WindowTypeHint::PopupMenu);

        let scale_bits = Arc::new(AtomicU64::new(1.0f64.to_bits()));
        let bounds_for_alloc = bounds;
        let scale_for_alloc = scale_bits.clone();
        gtk_win.connect_size_allocate(move |win, alloc| {
            if alloc.width() <= 1 || alloc.height() <= 1 {
                return;
            }
            let sf = f64::from_bits(scale_for_alloc.load(Ordering::SeqCst)).max(1.0);
            if let Ok(mut guard) = bounds_for_alloc.lock() {
                if let Some(ref mut b) = *guard {
                    if win.is_mapped() {
                        let (px, py) = win.position();
                        b.x = (px as f64 * sf).round() as i32;
                        b.y = (py as f64 * sf).round() as i32;
                    }
                    b.width = (alloc.width() as f64 * sf).round() as i32;
                    b.height = (alloc.height() as f64 * sf).round() as i32;
                }
            }
        });

        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(
            b"window { background-color: #1e293b; border: 1px solid #475569; border-radius: 8px; }
              .tlm-header { padding: 4px 10px; color: #94a3b8; }
              .tlm-row-box { border-radius: 4px; margin: 0 4px; }
              .tlm-row-box:hover { background-color: #334155; }
              .tlm-row-selected { background-color: #2563eb; }
              .tlm-row-label { padding: 2px 6px; color: #f8fafc; }",
        );
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::Label::new(None);
        header.set_xalign(0.0);
        header.set_yalign(0.5);
        header.set_use_markup(true);
        header.set_ellipsize(gtk::pango::EllipsizeMode::End);
        header.set_size_request(-1, HEADER_HEIGHT);
        header.style_context().add_class("tlm-header");
        container.pack_start(&header, false, false, 0);

        let mut rows = Vec::with_capacity(PAGE_SIZE);
        for i in 0..PAGE_SIZE {
            let event_box = gtk::EventBox::new();
            event_box.set_above_child(true);
            event_box.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
            event_box.style_context().add_class("tlm-row-box");

            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_yalign(0.5);
            label.set_use_markup(true);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_size_request(-1, ROW_HEIGHT);
            label.style_context().add_class("tlm-row-label");
            event_box.add(&label);

            let cb = on_click.clone();
            event_box.connect_button_press_event(move |_, ev| {
                if ev.button() == 1 {
                    cb(i);
                }
                gtk::glib::Propagation::Stop
            });

            container.pack_start(&event_box, false, false, 0);
            rows.push((event_box, label));
        }

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&container, true, true, 0);
        } else {
            gtk_win.add(&container);
        }
        container.show();

        LinuxUi { header, rows, scale_bits }
    }

    pub fn set_scale_factor(ui: &LinuxUi, scale_factor: f64) {
        ui.scale_bits.store(scale_factor.max(1.0).to_bits(), Ordering::SeqCst);
    }

    pub struct LinuxGeometry {
        pub pos: Option<(i32, i32)>,
        pub size: Option<(i32, i32)>,
    }

    /// Queries the actual GTK window position and allocated size after `show_and_update`.
    pub fn actual_geometry(
        window: &Window,
        requested_w: i32,
        requested_h: i32,
    ) -> LinuxGeometry {
        let gtk_win = window.gtk_window();
        gtk_win.check_resize();
        let (min_req, _) = gtk_win.preferred_size();
        let alloc = gtk_win.allocation();
        let (win_w, win_h) = gtk_win.size();

        let actual_w = if alloc.width() > 1 {
            alloc.width().max(min_req.width)
        } else {
            win_w.max(requested_w).max(min_req.width)
        };
        let actual_h = if alloc.height() > 1 {
            alloc.height().max(min_req.height)
        } else {
            win_h.max(requested_h).max(min_req.height)
        };

        let pos = if gtk_win.is_mapped() {
            Some(gtk_win.position())
        } else {
            None
        };
        let size = if actual_w > 1 && actual_h > 1 {
            Some((actual_w, actual_h))
        } else {
            None
        };
        LinuxGeometry { pos, size }
    }

    pub fn show_and_update(window: &Window, ui: &LinuxUi, model: &PopupModel) {
        ui.header.set_markup(&build_markup(model));
        ui.header.show();
        let visible = model.visible_candidates();
        let sel_in_page = model.selected_in_page();
        for (i, (event_box, label)) in ui.rows.iter().enumerate() {
            if let Some(cand) = visible.get(i) {
                let is_sel = i == sel_in_page;
                label.set_markup(&row_markup(i, cand, is_sel));
                let ctx = event_box.style_context();
                if is_sel {
                    ctx.add_class("tlm-row-selected");
                } else {
                    ctx.remove_class("tlm-row-selected");
                }
                event_box.show_all();
            } else {
                event_box.hide();
            }
        }
        window.gtk_window().show();
    }

    pub fn hide(window: &Window) {
        window.gtk_window().hide();
    }
}

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::{ClickCallback, PopupModel};
    use crate::platform_ffi::windows::{
        wide, BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
        FillRect, InvalidateRect, SelectObject, SetBkMode, SetTextColor, DT_END_ELLIPSIS, DT_LEFT,
        DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HWND, PAINTSTRUCT, RECT, TRANSPARENT,
    };
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;

    type HBITMAP = *mut c_void;

    const GWL_EXSTYLE: i32 = -20;
    const GWLP_WNDPROC: i32 = -4;
    const GWLP_USERDATA: i32 = -21;
    const WS_EX_TOPMOST: isize = 0x0000_0008;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;
    const HWND_TOPMOST: HWND = (-1isize) as HWND;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SW_HIDE: i32 = 0;
    const SRCCOPY: u32 = 0x00CC_0020;

    const WM_PAINT: u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_MOUSEACTIVATE: u32 = 0x0021;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_NCDESTROY: u32 = 0x0082;
    const MA_NOACTIVATE: isize = 3;

    #[derive(Clone)]
    struct CachedPaint {
        model: Option<PopupModel>,
        width: i32,
        height: i32,
        scale: f64,
    }

    pub struct WinPopupState {
        orig_wnd_proc: isize,
        candidate_count: AtomicUsize,
        scale_bits: AtomicU64,
        cached: Mutex<CachedPaint>,
        on_click: ClickCallback,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, index: i32, new_long: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: HWND,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
        fn UpdateWindow(hwnd: HWND) -> i32;
        fn FrameRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: HDC) -> HDC;
        fn DeleteDC(hdc: HDC) -> i32;
        fn CreateCompatibleBitmap(hdc: HDC, cx: i32, cy: i32) -> HBITMAP;
        fn BitBlt(
            hdc: HDC,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: HDC,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
    }

    unsafe fn paint_model_to_dc(hdc: HDC, model: &PopupModel, w: i32, h: i32, scale: f64) {
        let sf = scale.max(1.0);
        let px = |logical: i32| ((logical as f64) * sf).round() as i32;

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
        DrawTextW(
            hdc,
            hdr.as_ptr(),
            (hdr.len() - 1) as i32,
            &mut hdr_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Candidate rows
        SelectObject(hdc, row_font);
        let row_start = px(28);
        let row_step = px(28);
        let row_h = px(26);
        let pad_x = px(6);
        let visible = model.visible_candidates();
        let sel_in_page = model.selected_in_page();
        for (i, cand) in visible.iter().enumerate() {
            let top = row_start + (i as i32) * row_step;
            let mut row = RECT { left: pad_x, top, right: w - pad_x, bottom: top + row_h };
            if i == sel_in_page {
                FillRect(hdc, &row, sel_brush);
                SetTextColor(hdc, 0x00FF_FFFF);
            } else {
                SetTextColor(hdc, 0x00F0_E8E2); // #e2e8f0 (BGR)
            }
            row.left += pad_x;
            row.right = (row.right - pad_x).max(row.left);
            let txt = wide(&format!("{}. {cand}", i + 1));
            DrawTextW(
                hdc,
                txt.as_ptr(),
                (txt.len() - 1) as i32,
                &mut row,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        SelectObject(hdc, old_font);
        DeleteObject(hdr_font);
        DeleteObject(row_font);
        DeleteObject(bg_brush);
        DeleteObject(border_brush);
        DeleteObject(sel_brush);
    }

    unsafe fn paint_window(hwnd: HWND, state: &WinPopupState) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_null() {
            return;
        }
        let snapshot = state.cached.lock().ok().map(|g| g.clone());
        if let Some(CachedPaint { model: Some(model), width, height, scale }) = snapshot {
            if width > 0 && height > 0 {
                let mem_dc = CreateCompatibleDC(hdc);
                if !mem_dc.is_null() {
                    let bmp = CreateCompatibleBitmap(hdc, width, height);
                    if !bmp.is_null() {
                        let old_bmp = SelectObject(mem_dc, bmp);
                        paint_model_to_dc(mem_dc, &model, width, height, scale);
                        BitBlt(hdc, 0, 0, width, height, mem_dc, 0, 0, SRCCOPY);
                        SelectObject(mem_dc, old_bmp);
                        DeleteObject(bmp);
                    } else {
                        paint_model_to_dc(hdc, &model, width, height, scale);
                    }
                    DeleteDC(mem_dc);
                } else {
                    paint_model_to_dc(hdc, &model, width, height, scale);
                }
            }
        }
        EndPaint(hwnd, &ps);
    }

    unsafe extern "system" fn popup_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinPopupState;
        if state_ptr.is_null() {
            return 0;
        }
        let orig = (*state_ptr).orig_wnd_proc;
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_window(hwnd, &*state_ptr);
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE,
            WM_LBUTTONDOWN => {
                let phys_y = ((lparam >> 16) & 0xFFFF) as i16 as f64;
                let sf = f64::from_bits((*state_ptr).scale_bits.load(Ordering::SeqCst)).max(1.0);
                let logical_y = phys_y / sf;
                let count = (*state_ptr).candidate_count.load(Ordering::SeqCst);
                if let Some(idx) = super::row_at_local_y(logical_y, count) {
                    ((*state_ptr).on_click)(idx);
                }
                0
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state_ptr));
                CallWindowProcW(orig, hwnd, msg, wparam, lparam)
            }
            _ => CallWindowProcW(orig, hwnd, msg, wparam, lparam),
        }
    }

    pub fn configure_non_activating(window: &Window, on_click: ClickCallback) -> *mut WinPopupState {
        let hwnd = window.hwnd() as HWND;
        // SAFETY: Valid HWND from tao Window; state lives until WM_NCDESTROY.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
            let orig = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            let state = Box::into_raw(Box::new(WinPopupState {
                orig_wnd_proc: orig,
                candidate_count: AtomicUsize::new(0),
                scale_bits: AtomicU64::new(1.0f64.to_bits()),
                cached: Mutex::new(CachedPaint {
                    model: None,
                    width: 0,
                    height: 0,
                    scale: 1.0,
                }),
                on_click,
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, popup_wnd_proc as isize);
            state
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_and_paint(
        window: &Window,
        state: *mut WinPopupState,
        model: &PopupModel,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        scale: f64,
    ) {
        let hwnd = window.hwnd() as HWND;
        let sf = scale.max(1.0);

        // SAFETY: Valid HWND; cached model is painted via WM_PAINT with double-buffered GDI.
        unsafe {
            if !state.is_null() {
                (*state).candidate_count.store(model.visible_candidates().len(), Ordering::SeqCst);
                (*state).scale_bits.store(sf.to_bits(), Ordering::SeqCst);
                if let Ok(mut cached) = (*state).cached.lock() {
                    cached.model = Some(model.clone());
                    cached.width = w;
                    cached.height = h;
                    cached.scale = sf;
                }
            }
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            UpdateWindow(hwnd);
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
    use super::{ClickCallback, PopupModel, HEADER_HEIGHT, PAGE_SIZE, ROW_HEIGHT};
    use crate::platform_ffi::macos::{
        cg_color, class_addMethod, cls, msg_convert_point, msg_id, msg_id_f64, msg_id_rect,
        msg_point, msg_void, msg_void_bool, msg_void_f64, msg_void_id, msg_void_isize,
        msg_void_rect, msg_void_usize, ns_color, ns_string, objc_allocateClassPair, objc_msgSend,
        objc_registerClassPair, sel, view_is_flipped, Id, NSPoint, NSRect, NSSize, Sel,
    };
    use std::ffi::{c_void, CString};
    use std::sync::{Mutex, Once};

    type CGDirectDisplayID = u32;

    // NSWindowStyleMaskBorderless (0) | NSWindowStyleMaskNonactivatingPanel (1 << 7)
    const NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL: usize = 1 << 7;
    // NSBackingStoreBuffered = 2
    const NS_BACKING_STORE_BUFFERED: usize = 2;

    struct MacClickState {
        candidate_count: usize,
        on_click: ClickCallback,
    }

    static MAC_CLICK_STATE: Mutex<Option<MacClickState>> = Mutex::new(None);
    static REGISTER_VIEW_CLASS: Once = Once::new();

    pub struct MacPopupUi {
        panel: Id,
        header: Id,
        rows: [(Id, Id); PAGE_SIZE],
    }

    impl Drop for MacPopupUi {
        fn drop(&mut self) {
            if !self.panel.is_null() {
                unsafe {
                    msg_void_id(self.panel, sel("orderOut:"), std::ptr::null_mut());
                    msg_void(self.panel, sel("release"));
                }
                self.panel = std::ptr::null_mut();
            }
        }
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGDisplayBounds(display: CGDirectDisplayID) -> NSRect;
    }

    unsafe fn msg_id_init_panel(
        obj: Id,
        s: Sel,
        r: NSRect,
        style_mask: usize,
        backing: usize,
        defer: bool,
    ) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, NSRect, usize, usize, i8) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r, style_mask, backing, if defer { 1 } else { 0 })
    }

    unsafe fn msg_void_rect_bool(obj: Id, s: Sel, r: NSRect, v: bool) {
        let f: unsafe extern "C" fn(Id, Sel, NSRect, i8) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, r, if v { 1 } else { 0 });
    }

    extern "C" fn view_accepts_first_mouse(_self: Id, _cmd: Sel, _event: Id) -> i8 {
        1
    }

    extern "C" fn view_mouse_down(this: Id, _cmd: Sel, event: Id) {
        unsafe {
            let win_pt = msg_point(event, sel("locationInWindow"));
            let local_pt =
                msg_convert_point(this, sel("convertPoint:fromView:"), win_pt, std::ptr::null_mut());
            let picked = {
                let guard = MAC_CLICK_STATE.lock().ok();
                guard.as_ref().and_then(|opt| {
                    opt.as_ref().and_then(|st| {
                        super::row_at_local_y(local_pt.y, st.candidate_count)
                            .map(|idx| (idx, st.on_click.clone()))
                    })
                })
            };
            if let Some((idx, cb)) = picked {
                cb(idx);
            }
        }
    }

    unsafe fn register_content_view_class() {
        REGISTER_VIEW_CLASS.call_once(|| {
            let super_cls = cls("NSView");
            let name = CString::new("TlmPopupContentView").unwrap();
            let sub_cls = objc_allocateClassPair(super_cls, name.as_ptr(), 0);
            if !sub_cls.is_null() {
                let bool_sig = CString::new("c@:").unwrap();
                let first_mouse_sig = CString::new("c@:@").unwrap();
                let mouse_down_sig = CString::new("v@:@").unwrap();
                class_addMethod(
                    sub_cls,
                    sel("isFlipped"),
                    view_is_flipped as *const c_void,
                    bool_sig.as_ptr(),
                );
                class_addMethod(
                    sub_cls,
                    sel("acceptsFirstMouse:"),
                    view_accepts_first_mouse as *const c_void,
                    first_mouse_sig.as_ptr(),
                );
                class_addMethod(
                    sub_cls,
                    sel("mouseDown:"),
                    view_mouse_down as *const c_void,
                    mouse_down_sig.as_ptr(),
                );
                objc_registerClassPair(sub_cls);
            }
        });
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

    pub fn configure_non_activating(on_click: ClickCallback) -> Result<MacPopupUi, String> {
        if let Ok(mut guard) = MAC_CLICK_STATE.lock() {
            *guard = Some(MacClickState {
                candidate_count: 0,
                on_click,
            });
        }
        unsafe {
            register_content_view_class();

            let content_frame = NSRect {
                origin: NSPoint { x: 0.0, y: 0.0 },
                size: NSSize { width: 220.0, height: 170.0 },
            };
            let panel = msg_id_init_panel(
                msg_id(cls("NSPanel"), sel("alloc")),
                sel("initWithContentRect:styleMask:backing:defer:"),
                content_frame,
                NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL,
                NS_BACKING_STORE_BUFFERED,
                false,
            );
            if panel.is_null() {
                return Err("cannot create macOS NSPanel popup".into());
            }

            // Configure non-activating floating NSPanel so mouseDown: in TlmPopupContentView
            // commits candidates without activating tlm-desktop or stealing keyboard focus.
            msg_void_bool(panel, sel("setFloatingPanel:"), true);
            msg_void_bool(panel, sel("setBecomesKeyOnlyIfNeeded:"), true);
            msg_void_bool(panel, sel("setHidesOnDeactivate:"), false);
            msg_void_bool(panel, sel("setReleasedWhenClosed:"), false);
            // NSFloatingWindowLevel = 3
            msg_void_isize(panel, sel("setLevel:"), 3);
            // CanJoinAllSpaces (1 << 0) | FullScreenAuxiliary (1 << 8)
            msg_void_usize(panel, sel("setCollectionBehavior:"), (1 << 0) | (1 << 8));
            msg_void_bool(panel, sel("setIgnoresMouseEvents:"), false);
            msg_void_bool(panel, sel("setOpaque:"), false);
            msg_void_id(panel, sel("setBackgroundColor:"), msg_id(cls("NSColor"), sel("clearColor")));
            msg_void_bool(panel, sel("setHasShadow:"), true);

            let content = msg_id_rect(
                msg_id(cls("TlmPopupContentView"), sel("alloc")),
                sel("initWithFrame:"),
                content_frame,
            );
            msg_void_id(panel, sel("setContentView:"), content);

            // Layer-backed dark rounded container matching GTK3 and Win32 (#1e293b surface, #475569 border).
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

            let mut rows = [(std::ptr::null_mut(), std::ptr::null_mut()); PAGE_SIZE];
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

            Ok(MacPopupUi { panel, header, rows })
        }
    }

    pub fn show_and_update(
        ui: &MacPopupUi,
        model: &PopupModel,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) {
        if let Ok(mut guard) = MAC_CLICK_STATE.lock() {
            if let Some(ref mut st) = *guard {
                st.candidate_count = model.visible_candidates().len();
            }
        }
        unsafe {
            // Convert top-left CoreGraphics screen coordinates (x, y) to AppKit bottom-left origin.
            let primary_h = CGDisplayBounds(CGMainDisplayID()).size.height;
            let appkit_y = primary_h - y - h;
            let frame = NSRect {
                origin: NSPoint { x, y: appkit_y },
                size: NSSize { width: w, height: h },
            };
            msg_void_rect_bool(ui.panel, sel("setFrame:display:"), frame, true);

            // TlmPopupContentView is flipped (top-left origin), matching row_at_local_y directly.
            let hdr_frame = NSRect {
                origin: NSPoint { x: 10.0, y: 5.0 },
                size: NSSize { width: (w - 20.0).max(80.0), height: 18.0 },
            };
            msg_void_rect(ui.header, sel("setFrame:"), hdr_frame);
            msg_void_id(
                ui.header,
                sel("setStringValue:"),
                ns_string(&model.windows_header_text()),
            );

            let sel_bg = cg_color(0x25, 0x63, 0xeb, 1.0); // #2563eb
            let clear_bg = cg_color(0, 0, 0, 0.0);
            let sel_fg = ns_color(0xff, 0xff, 0xff, 1.0);
            let normal_fg = ns_color(0xe2, 0xe8, 0xf0, 1.0);

            let visible = model.visible_candidates();
            let sel_in_page = model.selected_in_page();
            for (i, &(row_view, label)) in ui.rows.iter().enumerate() {
                if let Some(cand) = visible.get(i) {
                    msg_void_bool(row_view, sel("setHidden:"), false);
                    let row_y = HEADER_HEIGHT as f64 + (i as f64) * (ROW_HEIGHT as f64);
                    let row_frame = NSRect {
                        origin: NSPoint { x: 6.0, y: row_y },
                        size: NSSize { width: (w - 12.0).max(80.0), height: (ROW_HEIGHT - 2) as f64 },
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
                    if i == sel_in_page {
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

            // orderFrontRegardless shows the panel without activating or stealing keyboard focus
            msg_void(ui.panel, sel("orderFrontRegardless"));
        }
    }

    pub fn hide(ui: &MacPopupUi) {
        unsafe {
            msg_void_id(ui.panel, sel("orderOut:"), std::ptr::null_mut());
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
        let mut many: Vec<String> = (1..=18).map(|i| format!("शब्द{i}")).collect();
        many[0] = "नमस्ते".into();
        let m = PopupModel::new("namaste".into(), many, 99, false);
        assert_eq!(m.candidates.len(), MAX_CANDIDATES);
        assert_eq!(m.selected, 14);
        assert_eq!(m.page(), 2);
        assert_eq!(m.page_count(), 3);
        assert_eq!(m.page_start(), 10);
        assert_eq!(m.selected_in_page(), 4);
        assert_eq!(m.visible_candidates().len(), PAGE_SIZE);
        assert_eq!(m.page_badge().as_deref(), Some("3/3"));
        assert!(!m.preeti);
        let (w, h) = m.dimensions();
        assert!(w >= 180 && h >= 150);
        let lines = m.format_lines();
        assert_eq!(lines.len(), 6);
        assert!(!lines[0].contains("Preeti"));
        assert!(lines[0].contains("3/3"));
        assert!(lines[0].contains("Enter"));
        assert!(lines[5].starts_with("▸ 5."));
        assert!(!m.windows_header_text().contains("Preeti"));
        assert!(m.windows_header_text().contains("3/3"));
        assert!(m.windows_header_text().contains("Enter"));
        #[cfg(target_os = "linux")]
        {
            let markup = linux_ui::build_markup(&m);
            assert!(markup.contains("3/3"), "Linux Pango header should show page badge: {markup}");
        }

        // Partial last page (12 items -> 3 pages, page 3 has 2 visible items)
        let partial: Vec<String> = (1..=12).map(|i| format!("शब्द{i}")).collect();
        let p = PopupModel::new("kam".into(), partial, 11, false);
        assert_eq!(p.page(), 2);
        assert_eq!(p.page_count(), 3);
        assert_eq!(p.visible_candidates().len(), 2);
        assert_eq!(p.selected_in_page(), 1);
        assert_eq!(p.format_lines().len(), 3);
        assert!(p.format_lines()[2].starts_with("▸ 2. शब्द12"));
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
            assert!(markup.contains("Enter"), "Linux Pango header should mention Enter: {markup}");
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

    #[test]
    fn popup_bounds_hit_testing_maps_rows_and_rejects_header_or_outside() {
        let bounds = PopupBounds {
            x: 100,
            y: 200,
            width: 240,
            height: HEADER_HEIGHT + 3 * ROW_HEIGHT + BOTTOM_PADDING,
            candidate_count: 3,
        };

        assert!(bounds.contains(100.0, 200.0));
        assert!(bounds.contains(200.0, 250.0));
        assert!(!bounds.contains(99.9, 250.0));
        assert!(!bounds.contains(340.0, 250.0));
        assert!(!bounds.contains(200.0, 199.0));

        // Clicking header inside popup returns None (no candidate row)
        assert_eq!(bounds.row_at_screen_point(150.0, 210.0), None);
        // Candidate row 0 (y in 228..256)
        assert_eq!(bounds.row_at_screen_point(150.0, 228.0), Some(0));
        assert_eq!(bounds.row_at_screen_point(150.0, 255.0), Some(0));
        // Candidate row 1 (y in 256..284)
        assert_eq!(bounds.row_at_screen_point(150.0, 260.0), Some(1));
        // Candidate row 2 (y in 284..312)
        assert_eq!(bounds.row_at_screen_point(150.0, 290.0), Some(2));
        // Bottom padding below 3rd row returns None
        assert_eq!(bounds.row_at_screen_point(150.0, 315.0), None);
        // Outside bounds returns None
        assert_eq!(bounds.row_at_screen_point(50.0, 260.0), None);
    }

    #[test]
    fn popup_dimensions_fit_header_hints_for_short_and_medium_words_and_clamp_long_inputs() {
        let short_uni = PopupModel::new("ma".into(), vec!["म".into()], 0, false);
        let (w_short_uni, h_short_uni) = short_uni.dimensions();
        assert!(
            w_short_uni >= MIN_POPUP_WIDTH,
            "short Unicode word width {w_short_uni} should be at least {MIN_POPUP_WIDTH}"
        );
        assert!(
            w_short_uni >= short_uni.windows_header_text().chars().count() as u32 * 8 + 20,
            "short Unicode header should fit without clipping: w={w_short_uni}"
        );
        assert_eq!(h_short_uni, (HEADER_HEIGHT + ROW_HEIGHT + BOTTOM_PADDING) as u32);

        let med_uni = PopupModel::new("nepal".into(), vec!["नेपाल".into()], 0, false);
        let (w_med_uni, _) = med_uni.dimensions();
        assert!(
            w_med_uni > w_short_uni,
            "medium word width ({w_med_uni}) should grow with header text vs short ({w_short_uni})"
        );
        assert!(
            w_med_uni >= med_uni.windows_header_text().chars().count() as u32 * 8 + 20,
            "medium Unicode header should fit without clipping: w={w_med_uni}"
        );

        let med_preeti = PopupModel::new("nepal".into(), vec!["नेपाल".into()], 0, true);
        let (w_med_preeti, _) = med_preeti.dimensions();
        assert!(
            w_med_preeti > w_med_uni,
            "Preeti badge should widen popup: preeti={w_med_preeti}, uni={w_med_uni}"
        );
        assert!(
            w_med_preeti >= med_preeti.windows_header_text().chars().count() as u32 * 8 + 20,
            "medium Preeti header should fit without clipping: w={w_med_preeti}"
        );

        let ten_preeti = PopupModel::new("kathmandu1".into(), vec!["काठमाडौँ".into()], 0, true);
        let (w_ten_preeti, _) = ten_preeti.dimensions();
        assert!(
            w_ten_preeti <= MAX_POPUP_WIDTH,
            "10-letter Preeti width ({w_ten_preeti}) should stay within MAX_POPUP_WIDTH ({MAX_POPUP_WIDTH})"
        );
        assert!(
            w_ten_preeti >= ten_preeti.windows_header_text().chars().count() as u32 * 8 + 20,
            "10-letter Preeti header should fit without clipping: w={w_ten_preeti}"
        );

        let very_long = PopupModel::new(
            "superlongnepalitransliterationinputword".into(),
            vec!["अत्यन्तैलामोनेपालीशब्दपरीक्षण".into()],
            0,
            true,
        );
        let (w_long, _) = very_long.dimensions();
        assert_eq!(w_long, MAX_POPUP_WIDTH);
    }

    #[test]
    fn reconcile_linux_bounds_syncs_allocated_geometry_and_reclamps_near_right_edge() {
        let work_area = WorkArea { left: 0, top: 0, right: 1920, bottom: 1080 };
        let anchor = CaretAnchor { x: 1620, y: 300, line_height: 22 };
        let req_size = (280, 122);
        let req_pos = clamp_to_work_area(anchor, req_size.0, req_size.1, work_area);
        // 1620 + 280 + 8 = 1908 <= 1920, so initial position is not clamped.
        assert_eq!(req_pos, (1620, 300));

        // Simulate GTK allocating a wider window (360px) than initially requested (280px).
        let (final_pos, needs_reposition, bounds) = reconcile_linux_bounds(
            anchor,
            work_area,
            1.0,
            req_pos,
            req_size,
            Some(req_pos),
            Some((360, 122)),
            3,
        );
        // 1620 + 360 + 8 = 1988 > 1920 -> re-clamped to 1920 - 360 - 8 = 1552.
        assert!(needs_reposition);
        assert_eq!(final_pos, (1552, 300));
        assert_eq!(bounds.x, 1552);
        assert_eq!(bounds.y, 300);
        assert_eq!(bounds.width, 360);
        assert_eq!(bounds.height, 122);
        // Right-side click inside the full allocated width passes contains() and hits row 1.
        assert!(bounds.contains(1552.0 + 350.0, 300.0 + HEADER_HEIGHT as f64 + ROW_HEIGHT as f64 + 5.0));
        assert_eq!(
            bounds.row_at_screen_point(1552.0 + 350.0, 300.0 + HEADER_HEIGHT as f64 + ROW_HEIGHT as f64 + 5.0),
            Some(1)
        );
    }

    #[test]
    fn reconcile_linux_bounds_handles_hidpi_scaling_and_unallocated_fallback() {
        let work_area = WorkArea { left: 0, top: 0, right: 1920, bottom: 1080 };
        let anchor = CaretAnchor { x: 200, y: 250, line_height: 22 };
        let req_pos = (200, 250);
        let req_size = (304, 150);

        // Unallocated (1x1) falls back to requested dimensions and scales by 2.0 for HiDPI.
        let (final_pos, needs_reposition, bounds) = reconcile_linux_bounds(
            anchor,
            work_area,
            2.0,
            req_pos,
            req_size,
            None,
            Some((1, 1)),
            4,
        );
        assert!(!needs_reposition);
        assert_eq!(final_pos, (200, 250));
        assert_eq!(
            bounds,
            PopupBounds {
                x: 400,
                y: 500,
                width: 608,
                height: 300,
                candidate_count: 4,
            }
        );

        // Actual position from GTK is honored when size does not expand.
        let (final_pos2, needs_reposition2, bounds2) = reconcile_linux_bounds(
            anchor,
            work_area,
            1.5,
            req_pos,
            req_size,
            Some((210, 260)),
            Some((304, 150)),
            4,
        );
        assert!(!needs_reposition2);
        assert_eq!(final_pos2, (210, 260));
        assert_eq!(bounds2.x, 315);
        assert_eq!(bounds2.y, 390);
        assert_eq!(bounds2.width, 456);
        assert_eq!(bounds2.height, 225);
    }

    #[test]
    fn popup_anchor_cache_reuses_session_anchor_with_zero_ipc_on_keystrokes_and_arrows() {
        use std::cell::Cell;

        let (shared, rx) = SharedCaretState::new();
        let initial_anchor = CaretAnchor { x: 420, y: 310, line_height: 22 };
        shared.request_refresh();
        let _ = rx.try_recv();
        let snap_before = shared.snapshot();
        assert!(!snap_before.fresh);
        // Simulate background watcher completing before first show()
        assert!(shared.publish(1, 0, Some(RawCaretAnchor::Logical(initial_anchor))));

        let mut cache = PopupAnchorCache::new(shared.clone());
        let fallback_calls = Cell::new(0usize);
        let metrics_calls = Cell::new(0usize);
        let custom_metrics = MonitorMetrics {
            work_area: WorkArea { left: 0, top: 0, right: 2560, bottom: 1440 },
            scale_factor: 1.5,
        };

        // First show (visible = false -> true): resolves fresh anchor + monitor metrics once.
        let (anchor, metrics) = cache.resolve_for_show(
            false,
            || {
                fallback_calls.set(fallback_calls.get() + 1);
                None
            },
            |_| {
                metrics_calls.set(metrics_calls.get() + 1);
                Some(custom_metrics)
            },
        );
        assert_eq!(anchor, initial_anchor);
        assert_eq!(metrics, custom_metrics);
        assert_eq!(fallback_calls.get(), 0);
        assert_eq!(metrics_calls.get(), 1);
        assert!(rx.try_recv().is_err(), "fresh snapshot should not trigger extra IPC");

        // 15 subsequent keystrokes + arrow/Tab/Page presses while visible = true: ZERO IPC, ZERO monitor queries.
        for _ in 0..15 {
            let (a, m) = cache.resolve_for_show(
                true,
                || {
                    fallback_calls.set(fallback_calls.get() + 1);
                    None
                },
                |_| {
                    metrics_calls.set(metrics_calls.get() + 1);
                    Some(custom_metrics)
                },
            );
            assert_eq!(a, initial_anchor);
            assert_eq!(m, custom_metrics);
        }
        assert_eq!(fallback_calls.get(), 0);
        assert_eq!(metrics_calls.get(), 1);
        assert!(rx.try_recv().is_err());

        // Hiding clears the session lock and marks the shared snapshot stale (retaining provisional anchor).
        cache.on_hide();
        let after_hide = shared.snapshot();
        assert!(!after_hide.fresh);
        assert_eq!(after_hide.raw, Some(RawCaretAnchor::Logical(initial_anchor)));
    }

    #[test]
    fn popup_anchor_cache_uses_provisional_fallback_then_repositions_on_async_update() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let (shared, rx) = SharedCaretState::new();
        let quitting = Arc::new(AtomicBool::new(false));
        let real_anchor = CaretAnchor { x: 640, y: 480, line_height: 24 };
        let fallback_anchor = CaretAnchor { x: 100, y: 120, line_height: 22 };

        let w_shared = shared.clone();
        let w_quit = quitting.clone();
        let watcher = std::thread::spawn(move || {
            crate::caret::run_caret_watcher_loop(
                w_shared,
                rx,
                &w_quit,
                move || {
                    // Simulate 25 ms slow AT-SPI2 / macOS AX IPC.
                    std::thread::sleep(Duration::from_millis(25));
                    Some(RawCaretAnchor::Logical(real_anchor))
                },
                || {},
            );
        });

        let mut cache = PopupAnchorCache::new(shared.clone());

        // First show while slow IPC has not yet finished must be instant (< 2 ms) using fast fallback.
        let t0 = Instant::now();
        let (a0, _) = cache.resolve_for_show(false, || Some(fallback_anchor), |_| None);
        let first_show_elapsed = t0.elapsed();
        assert_eq!(a0, fallback_anchor);
        assert!(
            first_show_elapsed < Duration::from_millis(2),
            "first show must not block on 25 ms IPC; took {first_show_elapsed:?}"
        );

        // Simulate 10 keystrokes + 5 arrow presses while visible: all instant.
        let t_updates = Instant::now();
        for _ in 0..15 {
            let (a, _) = cache.resolve_for_show(true, || Some(fallback_anchor), |_| None);
            assert_eq!(a, fallback_anchor);
        }
        let updates_elapsed = t_updates.elapsed();
        assert!(
            updates_elapsed < Duration::from_millis(2),
            "15 in-session popup updates must be sub-millisecond; took {updates_elapsed:?}"
        );

        // Wait for background watcher to complete, then verify async reposition snaps to real_anchor.
        let deadline = Instant::now() + Duration::from_secs(2);
        while !shared.snapshot().fresh && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let reposition = cache.resolve_async_update(true, |_| None);
        assert_eq!(reposition.map(|(a, _)| a), Some(real_anchor));

        // Second async notification without new change is a no-op.
        assert!(cache.resolve_async_update(true, |_| None).is_none());

        // Subsequent in-session arrow press uses the updated real_anchor.
        let (a_after, _) = cache.resolve_for_show(true, || Some(fallback_anchor), |_| None);
        assert_eq!(a_after, real_anchor);

        // Hard invalidation (focus/click) clears cached anchor so next session won't reuse old window.
        cache.on_hide();
        shared.invalidate();
        assert_eq!(shared.snapshot().raw, None);

        eprintln!(
            "PopupAnchorCache with 25ms slow IPC: first_show={:?}, 15x_in_session_updates={:?}",
            first_show_elapsed, updates_elapsed
        );

        quitting.store(true, Ordering::SeqCst);
        shared.request_refresh();
        watcher.join().unwrap();
    }
}
