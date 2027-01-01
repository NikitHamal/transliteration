//! Native User Dictionary editor window built on the existing `tao` event loop and platform-native controls.

use std::path::PathBuf;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};
use tlm_common::config::{
    export_user_tsv_to, import_user_tsv_from, normalize_user_entries, validate_user_entry,
};

/// Commands emitted by user interaction inside the User Dictionary window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictCommand {
    SearchChanged(String),
    SelectEntry(Option<String>),
    RomanInputChanged(String),
    WordInputChanged(String),
    SaveEntry,
    StartEditSelected,
    CancelEdit,
    DeleteSelected,
    #[cfg_attr(not(test), allow(dead_code))]
    RequestClearAll,
    ConfirmClearAll,
    CancelClearAll,
    ImportFile(PathBuf),
    ExportFile(PathBuf),
    Close,
}

/// Dictionary mutations dispatched from the UI event loop to `WorkerState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictMutation {
    Upsert {
        roman: String,
        word: String,
    },
    Edit {
        old_roman: String,
        new_roman: String,
        word: String,
    },
    Delete(String),
    ClearAll,
    Import(Vec<(String, String)>),
}

/// Outcome of applying a `DictCommand` to `DictEditorState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictOutcome {
    None,
    Mutate(DictMutation),
    Close,
}

/// Platform-independent state machine for the User Dictionary editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictEditorState {
    pub entries: Vec<(String, String)>,
    pub search_query: String,
    pub selected_roman: Option<String>,
    pub roman_input: String,
    pub word_input: String,
    pub editing_roman: Option<String>,
    pub confirm_clear: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
}

impl DictEditorState {
    pub fn new(entries: Vec<(String, String)>) -> Self {
        Self {
            entries: normalize_user_entries(entries),
            search_query: String::new(),
            selected_roman: None,
            roman_input: String::new(),
            word_input: String::new(),
            editing_roman: None,
            confirm_clear: false,
            status_message: None,
            error_message: None,
        }
    }

    /// Synchronizes the displayed dictionary with the authoritative list from `WorkerState`.
    pub fn sync_entries(&mut self, entries: Vec<(String, String)>) {
        self.entries = normalize_user_entries(entries);
        if let Some(ref sel) = self.selected_roman {
            if !self.entries.iter().any(|(r, _)| r == sel) {
                self.selected_roman = None;
            }
        }
        if let Some(ref editing) = self.editing_roman {
            if !self.entries.iter().any(|(r, _)| r == editing) {
                self.editing_roman = None;
                self.roman_input.clear();
                self.word_input.clear();
            }
        }
        if self.entries.is_empty() {
            self.confirm_clear = false;
        }
    }

    /// Returns all entries matching the current search query, sorted alphabetically by Roman key.
    pub fn filtered_entries(&self) -> Vec<(String, String)> {
        let query = self.search_query.trim().to_ascii_lowercase();
        let mut rows: Vec<(String, String)> = self
            .entries
            .iter()
            .filter(|(r, w)| {
                query.is_empty()
                    || r.to_ascii_lowercase().contains(&query)
                    || w.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }

    pub fn is_editing(&self) -> bool {
        self.editing_roman.is_some()
    }

    pub fn count_summary(&self) -> String {
        let total = self.entries.len();
        let visible = self.filtered_entries().len();
        if self.search_query.trim().is_empty() {
            if total == 1 {
                "1 entry".to_string()
            } else {
                format!("{total} entries")
            }
        } else {
            format!("{visible} of {total} entries")
        }
    }

    pub fn apply_command(&mut self, cmd: DictCommand) -> DictOutcome {
        match cmd {
            DictCommand::SearchChanged(q) => {
                self.search_query = q;
                self.confirm_clear = false;
                DictOutcome::None
            }
            DictCommand::SelectEntry(roman) => {
                self.selected_roman = roman.map(|r| r.trim().to_ascii_lowercase());
                self.confirm_clear = false;
                DictOutcome::None
            }
            DictCommand::RomanInputChanged(text) => {
                self.roman_input = text;
                self.error_message = None;
                self.confirm_clear = false;
                DictOutcome::None
            }
            DictCommand::WordInputChanged(text) => {
                self.word_input = text;
                self.error_message = None;
                self.confirm_clear = false;
                DictOutcome::None
            }
            DictCommand::StartEditSelected => {
                self.confirm_clear = false;
                self.error_message = None;
                let Some(ref sel) = self.selected_roman else {
                    self.error_message = Some("Select a word to edit.".to_string());
                    return DictOutcome::None;
                };
                if let Some((r, w)) = self.entries.iter().find(|(r, _)| r == sel).cloned() {
                    self.editing_roman = Some(r.clone());
                    self.roman_input = r.clone();
                    self.word_input = w;
                    self.status_message = Some(format!("Editing \"{r}\". Update fields and click Save."));
                } else {
                    self.selected_roman = None;
                    self.error_message = Some("Selected word is no longer in the dictionary.".to_string());
                }
                DictOutcome::None
            }
            DictCommand::CancelEdit => {
                self.editing_roman = None;
                self.roman_input.clear();
                self.word_input.clear();
                self.error_message = None;
                self.status_message = Some("Edit cancelled.".to_string());
                DictOutcome::None
            }
            DictCommand::SaveEntry => {
                self.confirm_clear = false;
                let (roman, word) = match validate_user_entry(&self.roman_input, &self.word_input) {
                    Ok(pair) => pair,
                    Err(err) => {
                        self.error_message = Some(err.to_string());
                        return DictOutcome::None;
                    }
                };
                self.error_message = None;
                let outcome = if let Some(old_roman) = self.editing_roman.take() {
                    self.entries.retain(|(r, _)| r != &old_roman && r != &roman);
                    self.entries.push((roman.clone(), word.clone()));
                    self.selected_roman = Some(roman.clone());
                    self.status_message = Some(format!("Updated \"{roman}\" → \"{word}\"."));
                    DictOutcome::Mutate(DictMutation::Edit {
                        old_roman,
                        new_roman: roman,
                        word,
                    })
                } else {
                    let existed = self.entries.iter().any(|(r, _)| r == &roman);
                    self.entries.retain(|(r, _)| r != &roman);
                    self.entries.push((roman.clone(), word.clone()));
                    self.selected_roman = Some(roman.clone());
                    self.status_message = Some(if existed {
                        format!("Updated \"{roman}\" → \"{word}\".")
                    } else {
                        format!("Added \"{roman}\" → \"{word}\".")
                    });
                    DictOutcome::Mutate(DictMutation::Upsert { roman, word })
                };
                self.roman_input.clear();
                self.word_input.clear();
                outcome
            }
            DictCommand::DeleteSelected => {
                self.confirm_clear = false;
                self.error_message = None;
                let Some(sel) = self.selected_roman.take() else {
                    self.error_message = Some("Select a word to delete.".to_string());
                    return DictOutcome::None;
                };
                let before = self.entries.len();
                self.entries.retain(|(r, _)| r != &sel);
                if self.entries.len() == before {
                    self.error_message = Some("Selected word was already removed.".to_string());
                    return DictOutcome::None;
                }
                if self.editing_roman.as_deref() == Some(sel.as_str()) {
                    self.editing_roman = None;
                    self.roman_input.clear();
                    self.word_input.clear();
                }
                self.status_message = Some(format!("Deleted \"{sel}\"."));
                DictOutcome::Mutate(DictMutation::Delete(sel))
            }
            DictCommand::RequestClearAll => {
                self.error_message = None;
                if self.entries.is_empty() {
                    self.confirm_clear = false;
                    self.status_message = Some("User dictionary is already empty.".to_string());
                } else {
                    self.confirm_clear = true;
                    let n = self.entries.len();
                    self.status_message = Some(format!(
                        "Confirm clearing all {n} custom word{}? Click Clear All again to confirm.",
                        if n == 1 { "" } else { "s" }
                    ));
                }
                DictOutcome::None
            }
            DictCommand::ConfirmClearAll => {
                self.confirm_clear = false;
                self.error_message = None;
                let count = self.entries.len();
                self.entries.clear();
                self.selected_roman = None;
                self.editing_roman = None;
                self.roman_input.clear();
                self.word_input.clear();
                self.status_message = Some(if count == 0 {
                    "User dictionary is already empty.".to_string()
                } else if count == 1 {
                    "Cleared 1 custom word.".to_string()
                } else {
                    format!("Cleared {count} custom words.")
                });
                DictOutcome::Mutate(DictMutation::ClearAll)
            }
            DictCommand::CancelClearAll => {
                self.confirm_clear = false;
                self.status_message = Some("Clear all cancelled.".to_string());
                DictOutcome::None
            }
            DictCommand::ImportFile(path) => {
                self.confirm_clear = false;
                match import_user_tsv_from(&path) {
                    Ok(res) => {
                        let imported_count = res.imported.len();
                        let skipped = res.skipped_lines;
                        if imported_count == 0 {
                            self.error_message = Some(if skipped > 0 {
                                format!(
                                    "No valid entries imported ({skipped} malformed line{} skipped).",
                                    if skipped == 1 { "" } else { "s" }
                                )
                            } else {
                                "Selected TSV file contained no entries.".to_string()
                            });
                            return DictOutcome::None;
                        }
                        for (r, w) in &res.imported {
                            self.entries.retain(|(existing, _)| existing != r);
                            self.entries.push((r.clone(), w.clone()));
                        }
                        self.error_message = None;
                        self.status_message = Some(if skipped > 0 {
                            format!(
                                "Imported {imported_count} entr{} ({skipped} malformed line{} skipped).",
                                if imported_count == 1 { "y" } else { "ies" },
                                if skipped == 1 { "" } else { "s" }
                            )
                        } else {
                            format!(
                                "Imported {imported_count} entr{}.",
                                if imported_count == 1 { "y" } else { "ies" }
                            )
                        });
                        DictOutcome::Mutate(DictMutation::Import(res.imported))
                    }
                    Err(err) => {
                        self.error_message = Some(format!("Import failed: {err}"));
                        DictOutcome::None
                    }
                }
            }
            DictCommand::ExportFile(path) => {
                self.confirm_clear = false;
                match export_user_tsv_to(&path, &self.entries) {
                    Ok(()) => {
                        let count = self.entries.len();
                        self.error_message = None;
                        self.status_message = Some(format!(
                            "Exported {count} entr{} to {}.",
                            if count == 1 { "y" } else { "ies" },
                            path.display()
                        ));
                    }
                    Err(err) => {
                        self.error_message = Some(format!("Export failed: {err}"));
                    }
                }
                DictOutcome::None
            }
            DictCommand::Close => {
                self.confirm_clear = false;
                DictOutcome::Close
            }
        }
    }
}

pub struct DictEditorWindow {
    window: Window,
    visible: bool,
    #[cfg(target_os = "linux")]
    ui: linux_ui::DictWidgets,
    #[cfg(target_os = "macos")]
    ui: macos_ui::MacDictUi,
    #[cfg(target_os = "windows")]
    ui: windows_ui::WinDictUi,
}

impl DictEditorWindow {
    pub fn new<T, F>(target: &EventLoopWindowTarget<T>, send_cmd: F) -> Result<Self, String>
    where
        F: Fn(DictCommand) + Clone + 'static,
    {
        let window = WindowBuilder::new()
            .with_title("Nepali Typing — User Dictionary")
            .with_resizable(true)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(620.0, 520.0))
            .build(target)
            .map_err(|e| format!("cannot create user dictionary window: {e}"))?;

        #[cfg(target_os = "linux")]
        let ui = linux_ui::build_widgets(&window, send_cmd);

        #[cfg(target_os = "macos")]
        let ui = macos_ui::configure(&window, send_cmd);

        #[cfg(target_os = "windows")]
        let ui = windows_ui::build_controls(&window, send_cmd);

        Ok(Self {
            window,
            visible: false,
            ui,
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show(&mut self, state: &DictEditorState) {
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
            self.refresh(state);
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

    pub fn refresh(&mut self, state: &DictEditorState) {
        #[cfg(target_os = "linux")]
        linux_ui::update_widgets(&self.ui, state);

        #[cfg(target_os = "macos")]
        macos_ui::update(&self.ui, state);

        #[cfg(target_os = "windows")]
        windows_ui::update(&self.ui, state);
    }

    pub fn on_redraw(&mut self, state: &DictEditorState) {
        self.refresh(state);
    }
}

#[cfg(target_os = "linux")]
mod linux_ui {
    use super::{DictCommand, DictEditorState};
    use gtk::prelude::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use tao::platform::unix::WindowExtUnix;
    use tao::window::Window;

    pub struct DictWidgets {
        count_label: gtk::Label,
        search_entry: gtk::SearchEntry,
        store: gtk::ListStore,
        tree: gtk::TreeView,
        roman_entry: gtk::Entry,
        word_entry: gtk::Entry,
        save_btn: gtk::Button,
        cancel_edit_btn: gtk::Button,
        edit_btn: gtk::Button,
        delete_btn: gtk::Button,
        clear_btn: gtk::Button,
        export_btn: gtk::Button,
        feedback_label: gtk::Label,
        updating: Rc<Cell<bool>>,
    }

    pub fn build_widgets<F>(window: &Window, send_cmd: F) -> DictWidgets
    where
        F: Fn(DictCommand) + Clone + 'static,
    {
        let gtk_win = window.gtk_window();
        gtk_win.set_default_size(620, 520);
        gtk_win.set_size_request(540, 440);

        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(
            b".tlm-dict { background-color: #0f172a; color: #f8fafc; padding: 16px; }
              .tlm-dict-title { font-size: 17px; font-weight: bold; color: #f8fafc; }
              .tlm-dict-badge { background: #1e293b; color: #93c5fd; border: 1px solid #334155; border-radius: 10px; padding: 2px 10px; font-size: 12px; font-weight: bold; }
              .tlm-dict-subtitle { font-size: 12px; color: #94a3b8; }
              .tlm-dict-input { background: #1e293b; color: #f8fafc; border: 1px solid #475569; border-radius: 6px; padding: 6px 10px; caret-color: #f8fafc; }
              .tlm-dict-input:focus { border-color: #60a5fa; }
              .tlm-dict-scroll { background: #0b1220; border: 1px solid #334155; border-radius: 6px; }
              .tlm-dict-tree { background-color: #0b1220; color: #f8fafc; font-size: 13px; }
              .tlm-dict-tree:selected { background-color: #2563eb; color: #ffffff; }
              treeview.tlm-dict-tree header button { background: #1e293b; color: #cbd5e1; border: none; border-bottom: 1px solid #334155; font-weight: bold; padding: 5px 8px; }
              .tlm-dict-btn { background: #1e293b; color: #f8fafc; border: 1px solid #475569; border-radius: 6px; padding: 5px 12px; }
              .tlm-dict-btn:hover { background: #334155; }
              .tlm-dict-btn:disabled { opacity: 0.45; }
              .tlm-dict-btn-primary { background: #2563eb; color: #ffffff; border: 1px solid #60a5fa; border-radius: 6px; padding: 5px 14px; font-weight: bold; }
              .tlm-dict-btn-primary:hover { background: #1d4ed8; }
              .tlm-dict-btn-danger { background: #7f1d1d; color: #fee2e2; border: 1px solid #ef4444; border-radius: 6px; padding: 5px 12px; }
              .tlm-dict-btn-danger:hover { background: #991b1b; }
              .tlm-dict-btn-danger:disabled { opacity: 0.45; }
              .tlm-dict-error { background: #450a0a; color: #fecaca; border: 1px solid #ef4444; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-dict-info { background: #172554; color: #bfdbfe; border: 1px solid #3b82f6; border-radius: 6px; padding: 8px 10px; font-size: 12px; }
              .tlm-dict-idle { color: #94a3b8; padding: 6px 2px; font-size: 12px; }",
        );
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let updating = Rc::new(Cell::new(false));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.style_context().add_class("tlm-dict");

        // Header row
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = gtk::Label::new(Some("User Dictionary"));
        title.set_xalign(0.0);
        title.style_context().add_class("tlm-dict-title");
        header.pack_start(&title, true, true, 0);

        let count_label = gtk::Label::new(Some("0 entries"));
        count_label.style_context().add_class("tlm-dict-badge");
        header.pack_end(&count_label, false, false, 0);
        root.pack_start(&header, false, false, 0);

        let subtitle = gtk::Label::new(Some(
            "Custom Roman → Devanagari mappings appear as the top suggestion immediately.",
        ));
        subtitle.set_xalign(0.0);
        subtitle.set_line_wrap(true);
        subtitle.style_context().add_class("tlm-dict-subtitle");
        root.pack_start(&subtitle, false, false, 0);

        // Search bar
        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Search Roman or Devanagari words..."));
        search_entry.style_context().add_class("tlm-dict-input");
        {
            let cb = send_cmd.clone();
            let guard = Rc::clone(&updating);
            search_entry.connect_search_changed(move |entry| {
                if !guard.get() {
                    cb(DictCommand::SearchChanged(entry.text().to_string()));
                }
            });
        }
        root.pack_start(&search_entry, false, false, 0);

        // Scrollable list of entries
        let store = gtk::ListStore::new(&[String::static_type(), String::static_type()]);
        let tree = gtk::TreeView::with_model(&store);
        tree.style_context().add_class("tlm-dict-tree");
        tree.set_headers_visible(true);
        tree.set_enable_search(false);

        let roman_renderer = gtk::CellRendererText::new();
        let roman_col = gtk::TreeViewColumn::new();
        roman_col.set_title("Roman");
        roman_col.set_expand(true);
        gtk::prelude::TreeViewColumnExt::pack_start(&roman_col, &roman_renderer, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&roman_col, &roman_renderer, "text", 0);
        tree.append_column(&roman_col);

        let word_renderer = gtk::CellRendererText::new();
        let word_col = gtk::TreeViewColumn::new();
        word_col.set_title("Devanagari");
        word_col.set_expand(true);
        gtk::prelude::TreeViewColumnExt::pack_start(&word_col, &word_renderer, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&word_col, &word_renderer, "text", 1);
        tree.append_column(&word_col);

        let selection = tree.selection();
        selection.set_mode(gtk::SelectionMode::Single);
        {
            let cb = send_cmd.clone();
            let guard = Rc::clone(&updating);
            selection.connect_changed(move |sel| {
                if guard.get() {
                    return;
                }
                let chosen = sel
                    .selected()
                    .and_then(|(model, iter)| model.value(&iter, 0).get::<String>().ok());
                cb(DictCommand::SelectEntry(chosen));
            });
        }
        {
            let cb = send_cmd.clone();
            let guard = Rc::clone(&updating);
            tree.connect_row_activated(move |tv, path, _| {
                if guard.get() {
                    return;
                }
                if let Some(model) = tv.model() {
                    if let Some(iter) = model.iter(path) {
                        if let Ok(roman) = model.value(&iter, 0).get::<String>() {
                            cb(DictCommand::SelectEntry(Some(roman)));
                            cb(DictCommand::StartEditSelected);
                        }
                    }
                }
            });
        }

        let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        scroller.set_vexpand(true);
        scroller.set_min_content_height(210);
        scroller.style_context().add_class("tlm-dict-scroll");
        scroller.add(&tree);
        root.pack_start(&scroller, true, true, 0);

        // Add / Edit form row
        let form_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let roman_entry = gtk::Entry::new();
        roman_entry.set_placeholder_text(Some("Roman (e.g. kathmandu)"));
        roman_entry.style_context().add_class("tlm-dict-input");
        {
            let cb = send_cmd.clone();
            let guard = Rc::clone(&updating);
            roman_entry.connect_changed(move |e| {
                if !guard.get() {
                    cb(DictCommand::RomanInputChanged(e.text().to_string()));
                }
            });
        }
        {
            let cb = send_cmd.clone();
            roman_entry.connect_activate(move |_| cb(DictCommand::SaveEntry));
        }

        let word_entry = gtk::Entry::new();
        word_entry.set_placeholder_text(Some("Devanagari (e.g. काठमाडौँ)"));
        word_entry.style_context().add_class("tlm-dict-input");
        {
            let cb = send_cmd.clone();
            let guard = Rc::clone(&updating);
            word_entry.connect_changed(move |e| {
                if !guard.get() {
                    cb(DictCommand::WordInputChanged(e.text().to_string()));
                }
            });
        }
        {
            let cb = send_cmd.clone();
            word_entry.connect_activate(move |_| cb(DictCommand::SaveEntry));
        }

        let save_btn = gtk::Button::with_label("Add");
        save_btn.style_context().add_class("tlm-dict-btn-primary");
        {
            let cb = send_cmd.clone();
            save_btn.connect_clicked(move |_| cb(DictCommand::SaveEntry));
        }

        let cancel_edit_btn = gtk::Button::with_label("Cancel");
        cancel_edit_btn.set_no_show_all(true);
        cancel_edit_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            cancel_edit_btn.connect_clicked(move |_| cb(DictCommand::CancelEdit));
        }

        form_box.pack_start(&roman_entry, true, true, 0);
        form_box.pack_start(&word_entry, true, true, 0);
        form_box.pack_start(&save_btn, false, false, 0);
        form_box.pack_start(&cancel_edit_btn, false, false, 0);
        root.pack_start(&form_box, false, false, 0);

        // Action toolbar (Edit, Delete, Clear All | Import TSV, Export TSV)
        let actions_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);

        let edit_btn = gtk::Button::with_label("Edit");
        edit_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            edit_btn.connect_clicked(move |_| cb(DictCommand::StartEditSelected));
        }

        let delete_btn = gtk::Button::with_label("Delete");
        delete_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            delete_btn.connect_clicked(move |_| cb(DictCommand::DeleteSelected));
        }

        let clear_btn = gtk::Button::with_label("Clear All");
        clear_btn.style_context().add_class("tlm-dict-btn-danger");
        {
            let cb = send_cmd.clone();
            let parent = gtk_win.clone();
            clear_btn.connect_clicked(move |_| {
                let dialog = gtk::MessageDialog::new(
                    Some(&parent),
                    gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
                    gtk::MessageType::Warning,
                    gtk::ButtonsType::None,
                    "Clear all custom words from your User Dictionary?",
                );
                dialog.set_secondary_text(Some(
                    "This removes every saved Roman → Devanagari mapping. You can export a TSV backup first.",
                ));
                dialog.add_button("Cancel", gtk::ResponseType::Cancel);
                dialog.add_button("Clear All", gtk::ResponseType::Accept);
                let response = dialog.run();
                dialog.close();
                if response == gtk::ResponseType::Accept {
                    cb(DictCommand::ConfirmClearAll);
                } else {
                    cb(DictCommand::CancelClearAll);
                }
            });
        }

        let import_btn = gtk::Button::with_label("Import TSV...");
        import_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            let parent = gtk_win.clone();
            import_btn.connect_clicked(move |_| {
                let dialog = gtk::FileChooserDialog::with_buttons(
                    Some("Import User Dictionary (TSV)"),
                    Some(&parent),
                    gtk::FileChooserAction::Open,
                    &[
                        ("Cancel", gtk::ResponseType::Cancel),
                        ("Import", gtk::ResponseType::Accept),
                    ],
                );
                let tsv_filter = gtk::FileFilter::new();
                tsv_filter.set_name(Some("TSV files (*.tsv, *.txt)"));
                tsv_filter.add_pattern("*.tsv");
                tsv_filter.add_pattern("*.txt");
                dialog.add_filter(tsv_filter);

                let all_filter = gtk::FileFilter::new();
                all_filter.set_name(Some("All files"));
                all_filter.add_pattern("*");
                dialog.add_filter(all_filter);

                let response = dialog.run();
                let filename = dialog.filename();
                dialog.close();
                if response == gtk::ResponseType::Accept {
                    if let Some(path) = filename {
                        cb(DictCommand::ImportFile(path));
                    }
                }
            });
        }

        let export_btn = gtk::Button::with_label("Export TSV...");
        export_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            let parent = gtk_win.clone();
            export_btn.connect_clicked(move |_| {
                let dialog = gtk::FileChooserDialog::with_buttons(
                    Some("Export User Dictionary (TSV)"),
                    Some(&parent),
                    gtk::FileChooserAction::Save,
                    &[
                        ("Cancel", gtk::ResponseType::Cancel),
                        ("Export", gtk::ResponseType::Accept),
                    ],
                );
                dialog.set_do_overwrite_confirmation(true);
                dialog.set_current_name("learned.tsv");
                let tsv_filter = gtk::FileFilter::new();
                tsv_filter.set_name(Some("TSV files (*.tsv)"));
                tsv_filter.add_pattern("*.tsv");
                dialog.add_filter(tsv_filter);

                let response = dialog.run();
                let filename = dialog.filename();
                dialog.close();
                if response == gtk::ResponseType::Accept {
                    if let Some(path) = filename {
                        cb(DictCommand::ExportFile(path));
                    }
                }
            });
        }

        actions_box.pack_start(&edit_btn, false, false, 0);
        actions_box.pack_start(&delete_btn, false, false, 0);
        actions_box.pack_start(&clear_btn, false, false, 0);
        actions_box.pack_end(&export_btn, false, false, 0);
        actions_box.pack_end(&import_btn, false, false, 0);
        root.pack_start(&actions_box, false, false, 0);

        // Feedback banner
        let feedback_label = gtk::Label::new(Some(
            "Changes save atomically and take effect on your next word.",
        ));
        feedback_label.set_xalign(0.0);
        feedback_label.set_line_wrap(true);
        feedback_label.style_context().add_class("tlm-dict-idle");
        root.pack_start(&feedback_label, false, false, 0);

        // Footer
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let close_btn = gtk::Button::with_label("Close");
        close_btn.set_size_request(90, -1);
        close_btn.style_context().add_class("tlm-dict-btn");
        {
            let cb = send_cmd.clone();
            close_btn.connect_clicked(move |_| cb(DictCommand::Close));
        }
        footer.pack_end(&close_btn, false, false, 0);
        root.pack_end(&footer, false, false, 0);

        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&root, true, true, 0);
        } else {
            gtk_win.add(&root);
        }

        // Hide instead of destroying on window close
        {
            let cb = send_cmd;
            gtk_win.connect_delete_event(move |_, _| {
                cb(DictCommand::Close);
                gtk::glib::Propagation::Stop
            });
        }

        DictWidgets {
            count_label,
            search_entry,
            store,
            tree,
            roman_entry,
            word_entry,
            save_btn,
            cancel_edit_btn,
            edit_btn,
            delete_btn,
            clear_btn,
            export_btn,
            feedback_label,
            updating,
        }
    }

    pub fn update_widgets(ui: &DictWidgets, state: &DictEditorState) {
        ui.updating.set(true);

        ui.count_label.set_text(&state.count_summary());

        if ui.search_entry.text().as_str() != state.search_query {
            ui.search_entry.set_text(&state.search_query);
        }
        if ui.roman_entry.text().as_str() != state.roman_input {
            ui.roman_entry.set_text(&state.roman_input);
        }
        if ui.word_entry.text().as_str() != state.word_input {
            ui.word_entry.set_text(&state.word_input);
        }

        let rows = state.filtered_entries();
        ui.store.clear();
        let mut selected_iter = None;
        for (roman, word) in &rows {
            let iter = ui.store.append();
            ui.store.set(&iter, &[(0, roman), (1, word)]);
            if state.selected_roman.as_deref() == Some(roman.as_str()) {
                selected_iter = Some(iter);
            }
        }
        let sel = ui.tree.selection();
        if let Some(iter) = selected_iter {
            sel.select_iter(&iter);
        } else {
            sel.unselect_all();
        }

        let editing = state.is_editing();
        ui.save_btn.set_label(if editing { "Save" } else { "Add" });
        ui.cancel_edit_btn.set_visible(editing);
        ui.cancel_edit_btn.set_sensitive(editing);

        let has_sel = state.selected_roman.is_some();
        ui.edit_btn.set_sensitive(has_sel);
        ui.delete_btn.set_sensitive(has_sel);
        ui.clear_btn.set_sensitive(!state.entries.is_empty());
        ui.export_btn.set_sensitive(!state.entries.is_empty());

        let fctx = ui.feedback_label.style_context();
        fctx.remove_class("tlm-dict-error");
        fctx.remove_class("tlm-dict-info");
        fctx.remove_class("tlm-dict-idle");
        if let Some(err) = &state.error_message {
            ui.feedback_label.set_text(err);
            fctx.add_class("tlm-dict-error");
        } else if let Some(status) = &state.status_message {
            ui.feedback_label.set_text(status);
            fctx.add_class("tlm-dict-info");
        } else {
            ui.feedback_label
                .set_text("Changes save atomically and take effect on your next word.");
            fctx.add_class("tlm-dict-idle");
        }

        ui.updating.set(false);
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

#[cfg(target_os = "macos")]
mod macos_ui {
    use super::{DictCommand, DictEditorState};
    use crate::platform_ffi::macos::{
        cls, msg_id, msg_id_f64, msg_id_rect, msg_id_rgba, msg_void, msg_void_bool, msg_void_f64,
        msg_void_id, msg_void_isize, msg_void_usize, ns_string, objc_msgSend, sel, Id, NSPoint,
        NSRect, NSSize, Sel,
    };
    use std::cell::RefCell;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::PathBuf;
    use std::sync::Once;
    use tao::platform::macos::WindowExtMacOS;
    use tao::window::Window;

    const TAG_SAVE: isize = 1001;
    const TAG_CANCEL_EDIT: isize = 1002;
    const TAG_EDIT: isize = 1003;
    const TAG_DELETE: isize = 1004;
    const TAG_CLEAR: isize = 1005;
    const TAG_IMPORT: isize = 1006;
    const TAG_EXPORT: isize = 1007;
    const TAG_CLOSE: isize = 1008;
    const TAG_SEARCH: isize = 1009;
    const TAG_ROW_BASE: isize = 2000;

    struct MacDictCallback {
        send_cmd: Box<dyn Fn(DictCommand) + 'static>,
        search_field: Id,
        roman_field: Id,
        word_field: Id,
        row_keys: Vec<String>,
    }

    thread_local! {
        static MAC_DICT_CB: RefCell<Option<MacDictCallback>> = const { RefCell::new(None) };
    }

    static REGISTER_DICT_CLASSES: Once = Once::new();

    pub struct MacDictUi {
        target: Id,
        count_label: Id,
        search_field: Id,
        list_doc_view: Id,
        roman_field: Id,
        word_field: Id,
        save_btn: Id,
        cancel_btn: Id,
        edit_btn: Id,
        delete_btn: Id,
        clear_btn: Id,
        export_btn: Id,
        feedback_container: Id,
        feedback_label: Id,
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

    unsafe fn msg_void_sel(obj: Id, s: Sel, v: Sel) {
        let f: unsafe extern "C" fn(Id, Sel, Sel) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v);
    }

    unsafe fn msg_id_id(obj: Id, s: Sel, v: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, v)
    }

    unsafe fn ns_string_to_rust(ns_str: Id) -> String {
        if ns_str.is_null() {
            return String::new();
        }
        let f: unsafe extern "C" fn(Id, Sel) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let ptr = f(ns_str, sel("UTF8String"));
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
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

    extern "C" fn target_on_action(_self: Id, _cmd: Sel, sender: Id) {
        if sender.is_null() {
            return;
        }
        let tag = unsafe { msg_isize(sender, sel("tag")) };
        MAC_DICT_CB.with(|slot| {
            let borrow = slot.borrow();
            let Some(cb) = borrow.as_ref() else { return };
            match tag {
                TAG_SEARCH => {
                    let q = unsafe { ns_string_to_rust(msg_id(cb.search_field, sel("stringValue"))) };
                    (cb.send_cmd)(DictCommand::SearchChanged(q));
                }
                TAG_SAVE => {
                    let r = unsafe { ns_string_to_rust(msg_id(cb.roman_field, sel("stringValue"))) };
                    let w = unsafe { ns_string_to_rust(msg_id(cb.word_field, sel("stringValue"))) };
                    (cb.send_cmd)(DictCommand::RomanInputChanged(r));
                    (cb.send_cmd)(DictCommand::WordInputChanged(w));
                    (cb.send_cmd)(DictCommand::SaveEntry);
                }
                TAG_CANCEL_EDIT => (cb.send_cmd)(DictCommand::CancelEdit),
                TAG_EDIT => (cb.send_cmd)(DictCommand::StartEditSelected),
                TAG_DELETE => (cb.send_cmd)(DictCommand::DeleteSelected),
                TAG_CLEAR => unsafe {
                    let alert = msg_id(msg_id(cls("NSAlert"), sel("alloc")), sel("init"));
                    msg_void_id(
                        alert,
                        sel("setMessageText:"),
                        ns_string("Clear all custom words?"),
                    );
                    msg_void_id(
                        alert,
                        sel("setInformativeText:"),
                        ns_string("This removes every saved Roman to Devanagari mapping."),
                    );
                    let _ = msg_id_id(alert, sel("addButtonWithTitle:"), ns_string("Clear All"));
                    let _ = msg_id_id(alert, sel("addButtonWithTitle:"), ns_string("Cancel"));
                    // NSAlertFirstButtonReturn = 1000
                    if msg_isize(alert, sel("runModal")) == 1000 {
                        (cb.send_cmd)(DictCommand::ConfirmClearAll);
                    } else {
                        (cb.send_cmd)(DictCommand::CancelClearAll);
                    }
                },
                TAG_IMPORT => unsafe {
                    let panel = msg_id(cls("NSOpenPanel"), sel("openPanel"));
                    msg_void_bool(panel, sel("setCanChooseFiles:"), true);
                    msg_void_bool(panel, sel("setCanChooseDirectories:"), false);
                    msg_void_bool(panel, sel("setAllowsMultipleSelection:"), false);
                    // NSModalResponseOK = 1
                    if msg_isize(panel, sel("runModal")) == 1 {
                        let url = msg_id(panel, sel("URL"));
                        let path_str = ns_string_to_rust(msg_id(url, sel("path")));
                        if !path_str.is_empty() {
                            (cb.send_cmd)(DictCommand::ImportFile(PathBuf::from(path_str)));
                        }
                    }
                },
                TAG_EXPORT => unsafe {
                    let panel = msg_id(cls("NSSavePanel"), sel("savePanel"));
                    msg_void_id(panel, sel("setNameFieldStringValue:"), ns_string("learned.tsv"));
                    if msg_isize(panel, sel("runModal")) == 1 {
                        let url = msg_id(panel, sel("URL"));
                        let path_str = ns_string_to_rust(msg_id(url, sel("path")));
                        if !path_str.is_empty() {
                            (cb.send_cmd)(DictCommand::ExportFile(PathBuf::from(path_str)));
                        }
                    }
                },
                TAG_CLOSE => (cb.send_cmd)(DictCommand::Close),
                t if t >= TAG_ROW_BASE => {
                    let idx = (t - TAG_ROW_BASE) as usize;
                    if let Some(roman) = cb.row_keys.get(idx) {
                        (cb.send_cmd)(DictCommand::SelectEntry(Some(roman.clone())));
                    }
                }
                _ => {}
            }
        });
    }

    unsafe fn register_classes() {
        REGISTER_DICT_CLASSES.call_once(|| {
            let view_name = CString::new("TlmDictEditorContentView").unwrap();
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

            let target_name = CString::new("TlmDictEditorTarget").unwrap();
            let target_cls = objc_allocateClassPair(cls("NSObject"), target_name.as_ptr(), 0);
            if !target_cls.is_null() {
                let action_sig = CString::new("v@:@").unwrap();
                class_addMethod(
                    target_cls,
                    sel("onDictAction:"),
                    target_on_action as *const c_void,
                    action_sig.as_ptr(),
                );
                objc_registerClassPair(target_cls);
            }
        });
    }

    unsafe fn make_label(frame: NSRect, text: &str, font: Id, color: Id) -> Id {
        let tf = msg_id_rect(msg_id(cls("NSTextField"), sel("alloc")), sel("initWithFrame:"), frame);
        msg_void_bool(tf, sel("setEditable:"), false);
        msg_void_bool(tf, sel("setSelectable:"), false);
        msg_void_bool(tf, sel("setBezeled:"), false);
        msg_void_bool(tf, sel("setDrawsBackground:"), false);
        msg_void_id(tf, sel("setFont:"), font);
        msg_void_id(tf, sel("setTextColor:"), color);
        msg_void_id(tf, sel("setStringValue:"), ns_string(text));
        tf
    }

    unsafe fn make_input(frame: NSRect, placeholder: &str, tag: isize, target: Id) -> Id {
        let tf = msg_id_rect(msg_id(cls("NSTextField"), sel("alloc")), sel("initWithFrame:"), frame);
        msg_void_bool(tf, sel("setEditable:"), true);
        msg_void_bool(tf, sel("setBezeled:"), true);
        msg_void_id(tf, sel("setPlaceholderString:"), ns_string(placeholder));
        msg_void_isize(tf, sel("setTag:"), tag);
        msg_void_id(tf, sel("setTarget:"), target);
        msg_void_sel(tf, sel("setAction:"), sel("onDictAction:"));
        tf
    }

    unsafe fn make_button(frame: NSRect, title: &str, tag: isize, target: Id) -> Id {
        let btn = msg_id_rect(msg_id(cls("NSButton"), sel("alloc")), sel("initWithFrame:"), frame);
        msg_void_usize(btn, sel("setBezelStyle:"), 1);
        msg_void_usize(btn, sel("setButtonType:"), 7);
        msg_void_id(btn, sel("setTitle:"), ns_string(title));
        msg_void_isize(btn, sel("setTag:"), tag);
        msg_void_id(btn, sel("setTarget:"), target);
        msg_void_sel(btn, sel("setAction:"), sel("onDictAction:"));
        btn
    }

    pub fn configure<F>(window: &Window, send_cmd: F) -> MacDictUi
    where
        F: Fn(DictCommand) + 'static,
    {
        let ns_win = window.ns_window() as Id;
        unsafe {
            register_classes();

            let dark = msg_id_id(
                cls("NSAppearance"),
                sel("appearanceNamed:"),
                ns_string("NSAppearanceNameDarkAqua"),
            );
            if !dark.is_null() {
                msg_void_id(ns_win, sel("setAppearance:"), dark);
            }

            let content = msg_id_rect(
                msg_id(cls("TlmDictEditorContentView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 0.0, y: 0.0 },
                    size: NSSize { width: 620.0, height: 520.0 },
                },
            );
            msg_void_id(ns_win, sel("setContentView:"), content);
            msg_void_bool(content, sel("setWantsLayer:"), true);
            let layer = msg_id(content, sel("layer"));
            if !layer.is_null() {
                msg_void_id(layer, sel("setBackgroundColor:"), cg_color(0x0f, 0x17, 0x2a, 1.0));
            }

            let target = msg_id(msg_id(cls("TlmDictEditorTarget"), sel("alloc")), sel("init"));
            let title_font = msg_id_f64(cls("NSFont"), sel("boldSystemFontOfSize:"), 16.0);
            let sub_font = msg_id_f64(cls("NSFont"), sel("systemFontOfSize:"), 12.0);

            let title = make_label(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 12.0 },
                    size: NSSize { width: 420.0, height: 24.0 },
                },
                "User Dictionary",
                title_font,
                ns_color(0xf8, 0xfa, 0xfc, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), title);

            let count_label = make_label(
                NSRect {
                    origin: NSPoint { x: 460.0, y: 14.0 },
                    size: NSSize { width: 140.0, height: 22.0 },
                },
                "0 entries",
                sub_font,
                ns_color(0x93, 0xc5, 0xfd, 1.0),
            );
            msg_void_id(content, sel("addSubview:"), count_label);

            let search_field = make_input(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 44.0 },
                    size: NSSize { width: 584.0, height: 28.0 },
                },
                "Search Roman or Devanagari (press Enter)...",
                TAG_SEARCH,
                target,
            );
            msg_void_id(content, sel("addSubview:"), search_field);

            let scroll = msg_id_rect(
                msg_id(cls("NSScrollView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 18.0, y: 80.0 },
                    size: NSSize { width: 584.0, height: 240.0 },
                },
            );
            msg_void_bool(scroll, sel("setHasVerticalScroller:"), true);
            let list_doc_view = msg_id_rect(
                msg_id(cls("TlmDictEditorContentView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 0.0, y: 0.0 },
                    size: NSSize { width: 564.0, height: 240.0 },
                },
            );
            msg_void_id(scroll, sel("setDocumentView:"), list_doc_view);
            msg_void_id(content, sel("addSubview:"), scroll);

            let roman_field = make_input(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 332.0 },
                    size: NSSize { width: 200.0, height: 28.0 },
                },
                "Roman (e.g. kathmandu)",
                TAG_SAVE,
                target,
            );
            msg_void_id(content, sel("addSubview:"), roman_field);

            let word_field = make_input(
                NSRect {
                    origin: NSPoint { x: 226.0, y: 332.0 },
                    size: NSSize { width: 210.0, height: 28.0 },
                },
                "Devanagari (e.g. काठमाडौँ)",
                TAG_SAVE,
                target,
            );
            msg_void_id(content, sel("addSubview:"), word_field);

            let save_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 444.0, y: 331.0 },
                    size: NSSize { width: 76.0, height: 30.0 },
                },
                "Add",
                TAG_SAVE,
                target,
            );
            msg_void_id(content, sel("addSubview:"), save_btn);

            let cancel_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 526.0, y: 331.0 },
                    size: NSSize { width: 76.0, height: 30.0 },
                },
                "Cancel",
                TAG_CANCEL_EDIT,
                target,
            );
            msg_void_id(content, sel("addSubview:"), cancel_btn);

            let edit_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 18.0, y: 372.0 },
                    size: NSSize { width: 72.0, height: 30.0 },
                },
                "Edit",
                TAG_EDIT,
                target,
            );
            msg_void_id(content, sel("addSubview:"), edit_btn);

            let delete_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 98.0, y: 372.0 },
                    size: NSSize { width: 80.0, height: 30.0 },
                },
                "Delete",
                TAG_DELETE,
                target,
            );
            msg_void_id(content, sel("addSubview:"), delete_btn);

            let clear_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 186.0, y: 372.0 },
                    size: NSSize { width: 92.0, height: 30.0 },
                },
                "Clear All",
                TAG_CLEAR,
                target,
            );
            msg_void_id(content, sel("addSubview:"), clear_btn);

            let import_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 386.0, y: 372.0 },
                    size: NSSize { width: 104.0, height: 30.0 },
                },
                "Import TSV...",
                TAG_IMPORT,
                target,
            );
            msg_void_id(content, sel("addSubview:"), import_btn);

            let export_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 498.0, y: 372.0 },
                    size: NSSize { width: 104.0, height: 30.0 },
                },
                "Export TSV...",
                TAG_EXPORT,
                target,
            );
            msg_void_id(content, sel("addSubview:"), export_btn);

            let feedback_container = msg_id_rect(
                msg_id(cls("NSView"), sel("alloc")),
                sel("initWithFrame:"),
                NSRect {
                    origin: NSPoint { x: 18.0, y: 414.0 },
                    size: NSSize { width: 584.0, height: 42.0 },
                },
            );
            msg_void_bool(feedback_container, sel("setWantsLayer:"), true);
            let fb_layer = msg_id(feedback_container, sel("layer"));
            if !fb_layer.is_null() {
                msg_void_f64(fb_layer, sel("setCornerRadius:"), 6.0);
                msg_void_bool(fb_layer, sel("setMasksToBounds:"), true);
            }
            let feedback_label = make_label(
                NSRect {
                    origin: NSPoint { x: 8.0, y: 10.0 },
                    size: NSSize { width: 568.0, height: 22.0 },
                },
                "Changes save atomically and take effect on your next word.",
                sub_font,
                ns_color(0x94, 0xa3, 0xb8, 1.0),
            );
            msg_void_id(feedback_container, sel("addSubview:"), feedback_label);
            msg_void_id(content, sel("addSubview:"), feedback_container);

            let close_btn = make_button(
                NSRect {
                    origin: NSPoint { x: 512.0, y: 468.0 },
                    size: NSSize { width: 90.0, height: 32.0 },
                },
                "Close",
                TAG_CLOSE,
                target,
            );
            msg_void_id(content, sel("addSubview:"), close_btn);

            MAC_DICT_CB.with(|slot| {
                *slot.borrow_mut() = Some(MacDictCallback {
                    send_cmd: Box::new(send_cmd),
                    search_field,
                    roman_field,
                    word_field,
                    row_keys: Vec::new(),
                });
            });

            MacDictUi {
                target,
                count_label,
                search_field,
                list_doc_view,
                roman_field,
                word_field,
                save_btn,
                cancel_btn,
                edit_btn,
                delete_btn,
                clear_btn,
                export_btn,
                feedback_container,
                feedback_label,
            }
        }
    }

    pub fn update(ui: &MacDictUi, state: &DictEditorState) {
        let rows = state.filtered_entries();
        MAC_DICT_CB.with(|slot| {
            if let Some(cb) = slot.borrow_mut().as_mut() {
                cb.row_keys = rows.iter().map(|(r, _)| r.clone()).collect();
            }
        });

        unsafe {
            msg_void_id(ui.count_label, sel("setStringValue:"), ns_string(&state.count_summary()));
            msg_void_id(ui.search_field, sel("setStringValue:"), ns_string(&state.search_query));
            msg_void_id(ui.roman_field, sel("setStringValue:"), ns_string(&state.roman_input));
            msg_void_id(ui.word_field, sel("setStringValue:"), ns_string(&state.word_input));

            // Rebuild scrollable row buttons
            let subviews = msg_id(ui.list_doc_view, sel("subviews"));
            let copy = msg_id(subviews, sel("copy"));
            let count = msg_isize(copy, sel("count"));
            for i in 0..count {
                let f: unsafe extern "C" fn(Id, Sel, isize) -> Id =
                    std::mem::transmute(objc_msgSend as *const ());
                let view = f(copy, sel("objectAtIndex:"), i);
                if !view.is_null() {
                    msg_void(view, sel("removeFromSuperview"));
                }
            }

            let row_h = 28.0_f64;
            let total_h = ((rows.len() as f64) * row_h).max(240.0);
            let set_frame: unsafe extern "C" fn(Id, Sel, NSRect) =
                std::mem::transmute(objc_msgSend as *const ());
            set_frame(
                ui.list_doc_view,
                sel("setFrame:"),
                NSRect {
                    origin: NSPoint { x: 0.0, y: 0.0 },
                    size: NSSize { width: 564.0, height: total_h },
                },
            );

            for (i, (roman, word)) in rows.iter().enumerate() {
                let selected = state.selected_roman.as_deref() == Some(roman.as_str());
                let label = if selected {
                    format!("▸ {roman}  →  {word}")
                } else {
                    format!("  {roman}  →  {word}")
                };
                let btn = make_button(
                    NSRect {
                        origin: NSPoint { x: 4.0, y: (i as f64) * row_h },
                        size: NSSize { width: 556.0, height: row_h - 2.0 },
                    },
                    &label,
                    TAG_ROW_BASE + (i as isize),
                    ui.target,
                );
                msg_void_id(ui.list_doc_view, sel("addSubview:"), btn);
            }

            let editing = state.is_editing();
            msg_void_id(
                ui.save_btn,
                sel("setTitle:"),
                ns_string(if editing { "Save" } else { "Add" }),
            );
            msg_void_bool(ui.cancel_btn, sel("setHidden:"), !editing);
            msg_void_bool(ui.edit_btn, sel("setEnabled:"), state.selected_roman.is_some());
            msg_void_bool(ui.delete_btn, sel("setEnabled:"), state.selected_roman.is_some());
            msg_void_bool(ui.clear_btn, sel("setEnabled:"), !state.entries.is_empty());
            msg_void_bool(ui.export_btn, sel("setEnabled:"), !state.entries.is_empty());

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
                    ns_string("Changes save atomically and take effect on your next word."),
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

#[cfg(target_os = "windows")]
mod windows_ui {
    use super::{DictCommand, DictEditorState};
    use crate::platform_ffi::windows::{wide, HWND};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;

    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_BORDER: u32 = 0x0080_0000;
    const WS_VSCROLL: u32 = 0x0020_0000;
    const WS_TABSTOP: u32 = 0x0001_0000;
    const ES_AUTOHSCROLL: u32 = 0x0080;
    const LBS_NOTIFY: u32 = 0x0001;
    const BS_PUSHBUTTON: u32 = 0x0000;

    const WM_COMMAND: u32 = 0x0111;
    const EN_CHANGE: u16 = 0x0300;
    const LBN_SELCHANGE: u16 = 1;
    const LBN_DBLCLK: u16 = 2;
    const BN_CLICKED: u16 = 0;

    const LB_ADDSTRING: u32 = 0x0180;
    const LB_RESETCONTENT: u32 = 0x0184;
    const LB_SETCURSEL: u32 = 0x0186;
    const LB_GETCURSEL: u32 = 0x0188;
    const GWLP_WNDPROC: i32 = -4;

    const ID_SEARCH: usize = 101;
    const ID_LIST: usize = 102;
    const ID_ROMAN: usize = 103;
    const ID_WORD: usize = 104;
    const ID_SAVE: usize = 105;
    const ID_CANCEL: usize = 106;
    const ID_EDIT: usize = 107;
    const ID_DELETE: usize = 108;
    const ID_CLEAR: usize = 109;
    const ID_IMPORT: usize = 110;
    const ID_EXPORT: usize = 111;
    const ID_CLOSE: usize = 112;

    const MB_YESNO: u32 = 0x0000_0004;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const IDYES: i32 = 6;

    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;

    #[repr(C)]
    struct OPENFILENAMEW {
        l_struct_size: u32,
        hwnd_owner: HWND,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: HWND,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> HWND;
        fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
        fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max_count: i32) -> i32;
        fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
        fn ShowWindow(hwnd: HWND, cmd_show: i32) -> i32;
        fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, index: i32, new_long: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: HWND,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
        fn GetSaveFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
    }

    struct WinDictCallback {
        prev_proc: isize,
        parent: HWND,
        search_hwnd: HWND,
        list_hwnd: HWND,
        roman_hwnd: HWND,
        word_hwnd: HWND,
        updating: bool,
        row_keys: Vec<String>,
        send_cmd: Box<dyn Fn(DictCommand) + 'static>,
    }

    thread_local! {
        static WIN_DICT_CB: RefCell<Option<WinDictCallback>> = const { RefCell::new(None) };
    }

    pub struct WinDictUi {
        count_hwnd: HWND,
        search_hwnd: HWND,
        list_hwnd: HWND,
        roman_hwnd: HWND,
        word_hwnd: HWND,
        save_hwnd: HWND,
        cancel_hwnd: HWND,
        edit_hwnd: HWND,
        delete_hwnd: HWND,
        clear_hwnd: HWND,
        export_hwnd: HWND,
        feedback_hwnd: HWND,
    }

    unsafe fn get_window_text(hwnd: HWND) -> String {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }

    unsafe fn open_tsv_dialog(parent: HWND, save: bool) -> Option<PathBuf> {
        let mut file_buf = vec![0u16; 1024];
        if save {
            let def = wide("learned.tsv");
            file_buf[..def.len()].copy_from_slice(&def);
        }
        let filter: Vec<u16> = "TSV files (*.tsv)\0*.tsv\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = wide(if save {
            "Export User Dictionary (TSV)"
        } else {
            "Import User Dictionary (TSV)"
        });
        let def_ext = wide("tsv");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.l_struct_size = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwnd_owner = parent;
        ofn.lpstr_filter = filter.as_ptr();
        ofn.n_filter_index = 1;
        ofn.lpstr_file = file_buf.as_mut_ptr();
        ofn.n_max_file = file_buf.len() as u32;
        ofn.lpstr_title = title.as_ptr();
        ofn.lpstr_def_ext = def_ext.as_ptr();
        ofn.flags = if save {
            OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST
        };
        let ok = if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        };
        if ok == 0 {
            return None;
        }
        let nul = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let s = String::from_utf16_lossy(&file_buf[..nul]);
        if s.is_empty() {
            None
        } else {
            Some(PathBuf::from(s))
        }
    }

    unsafe extern "system" fn dict_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let mut prev_proc = 0isize;
        if msg == WM_COMMAND {
            let id = wparam & 0xFFFF;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            WIN_DICT_CB.with(|slot| {
                let borrow = slot.borrow();
                let Some(cb) = borrow.as_ref() else { return };
                prev_proc = cb.prev_proc;
                if cb.updating {
                    return;
                }
                match (id, code) {
                    (ID_SEARCH, EN_CHANGE) => {
                        let q = get_window_text(cb.search_hwnd);
                        (cb.send_cmd)(DictCommand::SearchChanged(q));
                    }
                    (ID_ROMAN, EN_CHANGE) => {
                        let r = get_window_text(cb.roman_hwnd);
                        (cb.send_cmd)(DictCommand::RomanInputChanged(r));
                    }
                    (ID_WORD, EN_CHANGE) => {
                        let w = get_window_text(cb.word_hwnd);
                        (cb.send_cmd)(DictCommand::WordInputChanged(w));
                    }
                    (ID_LIST, LBN_SELCHANGE) => {
                        let idx = SendMessageW(cb.list_hwnd, LB_GETCURSEL, 0, 0);
                        let key = if idx >= 0 {
                            cb.row_keys.get(idx as usize).cloned()
                        } else {
                            None
                        };
                        (cb.send_cmd)(DictCommand::SelectEntry(key));
                    }
                    (ID_LIST, LBN_DBLCLK) => {
                        (cb.send_cmd)(DictCommand::StartEditSelected);
                    }
                    (ID_SAVE, BN_CLICKED) => (cb.send_cmd)(DictCommand::SaveEntry),
                    (ID_CANCEL, BN_CLICKED) => (cb.send_cmd)(DictCommand::CancelEdit),
                    (ID_EDIT, BN_CLICKED) => (cb.send_cmd)(DictCommand::StartEditSelected),
                    (ID_DELETE, BN_CLICKED) => (cb.send_cmd)(DictCommand::DeleteSelected),
                    (ID_CLEAR, BN_CLICKED) => {
                        let text = wide("Clear all custom words from your User Dictionary?");
                        let cap = wide("Clear User Dictionary");
                        if MessageBoxW(cb.parent, text.as_ptr(), cap.as_ptr(), MB_YESNO | MB_ICONWARNING)
                            == IDYES
                        {
                            (cb.send_cmd)(DictCommand::ConfirmClearAll);
                        } else {
                            (cb.send_cmd)(DictCommand::CancelClearAll);
                        }
                    }
                    (ID_IMPORT, BN_CLICKED) => {
                        if let Some(p) = open_tsv_dialog(cb.parent, false) {
                            (cb.send_cmd)(DictCommand::ImportFile(p));
                        }
                    }
                    (ID_EXPORT, BN_CLICKED) => {
                        if let Some(p) = open_tsv_dialog(cb.parent, true) {
                            (cb.send_cmd)(DictCommand::ExportFile(p));
                        }
                    }
                    (ID_CLOSE, BN_CLICKED) => (cb.send_cmd)(DictCommand::Close),
                    _ => {}
                }
            });
        } else {
            WIN_DICT_CB.with(|slot| {
                if let Some(cb) = slot.borrow().as_ref() {
                    prev_proc = cb.prev_proc;
                }
            });
        }

        if prev_proc != 0 {
            CallWindowProcW(prev_proc, hwnd, msg, wparam, lparam)
        } else {
            0
        }
    }

    pub fn build_controls<F>(window: &Window, send_cmd: F) -> WinDictUi
    where
        F: Fn(DictCommand) + 'static,
    {
        let parent = window.hwnd() as HWND;
        let sf = window.scale_factor().max(1.0);
        let px = |v: i32| ((v as f64) * sf).round() as i32;

        unsafe {
            let static_cls = wide("STATIC");
            let edit_cls = wide("EDIT");
            let list_cls = wide("LISTBOX");
            let btn_cls = wide("BUTTON");

            let _title = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                wide("User Dictionary").as_ptr(),
                WS_CHILD | WS_VISIBLE,
                px(16),
                px(12),
                px(360),
                px(22),
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let count_hwnd = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                wide("0 entries").as_ptr(),
                WS_CHILD | WS_VISIBLE,
                px(470),
                px(12),
                px(130),
                px(22),
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let search_hwnd = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                px(16),
                px(40),
                px(584),
                px(26),
                parent,
                ID_SEARCH as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let list_hwnd = CreateWindowExW(
                0,
                list_cls.as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY,
                px(16),
                px(74),
                px(584),
                px(244),
                parent,
                ID_LIST as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let roman_hwnd = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                px(16),
                px(328),
                px(200),
                px(26),
                parent,
                ID_ROMAN as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let word_hwnd = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                px(224),
                px(328),
                px(210),
                px(26),
                parent,
                ID_WORD as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let save_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Add").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(442),
                px(326),
                px(76),
                px(30),
                parent,
                ID_SAVE as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let cancel_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Cancel").as_ptr(),
                WS_CHILD | WS_TABSTOP | BS_PUSHBUTTON,
                px(524),
                px(326),
                px(76),
                px(30),
                parent,
                ID_CANCEL as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let edit_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Edit").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(16),
                px(368),
                px(72),
                px(28),
                parent,
                ID_EDIT as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let delete_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Delete").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(96),
                px(368),
                px(78),
                px(28),
                parent,
                ID_DELETE as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let clear_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Clear All").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(182),
                px(368),
                px(88),
                px(28),
                parent,
                ID_CLEAR as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let _import_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Import TSV...").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(384),
                px(368),
                px(104),
                px(28),
                parent,
                ID_IMPORT as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let export_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Export TSV...").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(496),
                px(368),
                px(104),
                px(28),
                parent,
                ID_EXPORT as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let feedback_hwnd = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                wide("Changes save atomically and take effect on your next word.").as_ptr(),
                WS_CHILD | WS_VISIBLE,
                px(16),
                px(410),
                px(584),
                px(36),
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let _close_hwnd = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                wide("Close").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                px(510),
                px(460),
                px(90),
                px(30),
                parent,
                ID_CLOSE as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );

            let prev_proc = SetWindowLongPtrW(parent, GWLP_WNDPROC, dict_wnd_proc as isize);
            WIN_DICT_CB.with(|slot| {
                *slot.borrow_mut() = Some(WinDictCallback {
                    prev_proc,
                    parent,
                    search_hwnd,
                    list_hwnd,
                    roman_hwnd,
                    word_hwnd,
                    updating: false,
                    row_keys: Vec::new(),
                    send_cmd: Box::new(send_cmd),
                });
            });

            WinDictUi {
                count_hwnd,
                search_hwnd,
                list_hwnd,
                roman_hwnd,
                word_hwnd,
                save_hwnd,
                cancel_hwnd,
                edit_hwnd,
                delete_hwnd,
                clear_hwnd,
                export_hwnd,
                feedback_hwnd,
            }
        }
    }

    pub fn update(ui: &WinDictUi, state: &DictEditorState) {
        let rows = state.filtered_entries();
        WIN_DICT_CB.with(|slot| {
            if let Some(cb) = slot.borrow_mut().as_mut() {
                cb.updating = true;
                cb.row_keys = rows.iter().map(|(r, _)| r.clone()).collect();
            }
        });

        unsafe {
            SetWindowTextW(ui.count_hwnd, wide(&state.count_summary()).as_ptr());
            if get_window_text(ui.search_hwnd) != state.search_query {
                SetWindowTextW(ui.search_hwnd, wide(&state.search_query).as_ptr());
            }
            if get_window_text(ui.roman_hwnd) != state.roman_input {
                SetWindowTextW(ui.roman_hwnd, wide(&state.roman_input).as_ptr());
            }
            if get_window_text(ui.word_hwnd) != state.word_input {
                SetWindowTextW(ui.word_hwnd, wide(&state.word_input).as_ptr());
            }

            SendMessageW(ui.list_hwnd, LB_RESETCONTENT, 0, 0);
            let mut selected_idx: Option<usize> = None;
            for (i, (r, w)) in rows.iter().enumerate() {
                let line = wide(&format!("{r}\t{w}"));
                SendMessageW(ui.list_hwnd, LB_ADDSTRING, 0, line.as_ptr() as isize);
                if state.selected_roman.as_deref() == Some(r.as_str()) {
                    selected_idx = Some(i);
                }
            }
            if let Some(idx) = selected_idx {
                SendMessageW(ui.list_hwnd, LB_SETCURSEL, idx, 0);
            }

            let editing = state.is_editing();
            SetWindowTextW(
                ui.save_hwnd,
                wide(if editing { "Save" } else { "Add" }).as_ptr(),
            );
            ShowWindow(ui.cancel_hwnd, if editing { 5 } else { 0 });
            EnableWindow(ui.edit_hwnd, i32::from(state.selected_roman.is_some()));
            EnableWindow(ui.delete_hwnd, i32::from(state.selected_roman.is_some()));
            EnableWindow(ui.clear_hwnd, i32::from(!state.entries.is_empty()));
            EnableWindow(ui.export_hwnd, i32::from(!state.entries.is_empty()));

            let msg = state
                .error_message
                .as_deref()
                .or(state.status_message.as_deref())
                .unwrap_or("Changes save atomically and take effect on your next word.");
            SetWindowTextW(ui.feedback_hwnd, wide(msg).as_ptr());
        }

        WIN_DICT_CB.with(|slot| {
            if let Some(cb) = slot.borrow_mut().as_mut() {
                cb.updating = false;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_editor_handles_more_than_15_entries_and_search_filtering() {
        let initial: Vec<(String, String)> = (1..=25)
            .map(|i| (format!("word{i:02}"), format!("शब्द{i:02}")))
            .collect();
        let mut st = DictEditorState::new(initial);
        assert_eq!(st.filtered_entries().len(), 25);
        assert_eq!(st.count_summary(), "25 entries");

        st.apply_command(DictCommand::SearchChanged("word2".into()));
        let filtered = st.filtered_entries();
        assert_eq!(filtered.len(), 6); // word20..=word25
        assert_eq!(st.count_summary(), "6 of 25 entries");

        // Search also matches Devanagari target text
        st.apply_command(DictCommand::SearchChanged("शब्द03".into()));
        assert_eq!(
            st.filtered_entries(),
            vec![("word03".to_string(), "शब्द03".to_string())]
        );
    }

    #[test]
    fn dict_editor_add_edit_delete_and_validation_transitions() {
        let mut st = DictEditorState::new(Vec::new());

        // Rejects empty fields and embedded tabs/newlines
        st.apply_command(DictCommand::RomanInputChanged("  ".into()));
        st.apply_command(DictCommand::WordInputChanged("नेपाल".into()));
        assert_eq!(st.apply_command(DictCommand::SaveEntry), DictOutcome::None);
        assert!(st.error_message.is_some());

        st.apply_command(DictCommand::RomanInputChanged("ne\tpal".into()));
        assert_eq!(st.apply_command(DictCommand::SaveEntry), DictOutcome::None);
        assert!(st.error_message.is_some());

        // Valid add normalizes roman key and emits Upsert
        st.apply_command(DictCommand::RomanInputChanged("  Kathmandu ".into()));
        st.apply_command(DictCommand::WordInputChanged(" काठमाडौँ ".into()));
        assert_eq!(
            st.apply_command(DictCommand::SaveEntry),
            DictOutcome::Mutate(DictMutation::Upsert {
                roman: "kathmandu".into(),
                word: "काठमाडौँ".into(),
            })
        );
        assert!(st.error_message.is_none());
        assert_eq!(st.selected_roman.as_deref(), Some("kathmandu"));

        // Edit in place (including renaming roman key)
        assert_eq!(st.apply_command(DictCommand::StartEditSelected), DictOutcome::None);
        assert!(st.is_editing());
        assert_eq!(st.roman_input, "kathmandu");
        assert_eq!(st.word_input, "काठमाडौँ");

        st.apply_command(DictCommand::RomanInputChanged("ktm".into()));
        st.apply_command(DictCommand::WordInputChanged("काठमाडौँ".into()));
        assert_eq!(
            st.apply_command(DictCommand::SaveEntry),
            DictOutcome::Mutate(DictMutation::Edit {
                old_roman: "kathmandu".into(),
                new_roman: "ktm".into(),
                word: "काठमाडौँ".into(),
            })
        );
        assert!(!st.is_editing());
        assert_eq!(
            st.filtered_entries(),
            vec![("ktm".to_string(), "काठमाडौँ".to_string())]
        );

        // Delete selected
        assert_eq!(
            st.apply_command(DictCommand::DeleteSelected),
            DictOutcome::Mutate(DictMutation::Delete("ktm".into()))
        );
        assert!(st.entries.is_empty());
        assert!(st.selected_roman.is_none());
    }

    #[test]
    fn dict_editor_clear_all_confirmation_and_tsv_import_export() {
        let dir = std::env::temp_dir().join(format!("tlm-desktop-dict-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let import_path = dir.join("in.tsv");
        let export_path = dir.join("out.tsv");

        std::fs::write(
            &import_path,
            "Nepal\tनेपाल\nmalformed_no_tab\npokhara\tपोखरा\nextra\tएक\tदुई\n",
        )
        .unwrap();

        let mut st = DictEditorState::new(vec![("kam".into(), "कम".into())]);
        let out = st.apply_command(DictCommand::ImportFile(import_path.clone()));
        assert_eq!(
            out,
            DictOutcome::Mutate(DictMutation::Import(vec![
                ("nepal".into(), "नेपाल".into()),
                ("pokhara".into(), "पोखरा".into()),
            ]))
        );
        assert!(st
            .status_message
            .as_deref()
            .unwrap()
            .contains("Imported 2 entries (2 malformed lines skipped)"));
        assert_eq!(st.entries.len(), 3);

        // Export & re-import into fresh state
        assert_eq!(
            st.apply_command(DictCommand::ExportFile(export_path.clone())),
            DictOutcome::None
        );
        assert!(st.error_message.is_none());

        let mut fresh = DictEditorState::new(Vec::new());
        let reimport = fresh.apply_command(DictCommand::ImportFile(export_path.clone()));
        assert!(matches!(reimport, DictOutcome::Mutate(DictMutation::Import(ref v)) if v.len() == 3));
        assert!(fresh
            .status_message
            .as_deref()
            .unwrap()
            .contains("Imported 3 entries."));

        // Clear all two-step confirmation
        assert_eq!(st.apply_command(DictCommand::RequestClearAll), DictOutcome::None);
        assert!(st.confirm_clear);
        assert_eq!(st.apply_command(DictCommand::CancelClearAll), DictOutcome::None);
        assert!(!st.confirm_clear);
        assert_eq!(
            st.apply_command(DictCommand::ConfirmClearAll),
            DictOutcome::Mutate(DictMutation::ClearAll)
        );
        assert!(st.entries.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gtk_dict_editor_window_builds_and_renders_entries() {
        let Ok(out_path) = std::env::var("TLM_CAPTURE_DICT_SCREENSHOT") else {
            return;
        };
        use gtk::prelude::*;
        use tao::event_loop::EventLoopBuilder;
        use tao::platform::unix::EventLoopBuilderExtUnix;
        use tao::platform::unix::WindowExtUnix;

        let event_loop = EventLoopBuilder::<()>::with_user_event()
            .with_any_thread(true)
            .build();
        let mut win = DictEditorWindow::new(&event_loop, |_| {}).expect("build DictEditorWindow");

        let entries = vec![
            ("kathmandu".into(), "काठमाडौँ".into()),
            ("pokhara".into(), "पोखरा".into()),
            ("lalitpur".into(), "ललितपुर".into()),
            ("bhaktapur".into(), "भक्तपुर".into()),
            ("biratnagar".into(), "विराटनगर".into()),
            ("birgunj".into(), "वीरगन्ज".into()),
            ("butwal".into(), "बुटवल".into()),
            ("dharan".into(), "धरान".into()),
            ("hetauda".into(), "हेटौँडा".into()),
            ("janakpur".into(), "जनकपुर".into()),
            ("nepalgunj".into(), "नेपालगन्ज".into()),
            ("dhangadhi".into(), "धनगढी".into()),
            ("itahari".into(), "इटहरी".into()),
            ("tulsipur".into(), "तुलसीपुर".into()),
            ("bharatpur".into(), "भरतपुर".into()),
            ("namaste".into(), "नमस्ते".into()),
            ("dhanyabad".into(), "धन्यवाद".into()),
            ("nepal".into(), "नेपाल".into()),
        ];
        let mut state = DictEditorState::new(entries);
        state.selected_roman = Some("kathmandu".into());
        state.status_message = Some("Imported 18 entries (0 malformed lines skipped).".into());

        win.show(&state);
        for _ in 0..20 {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }

        let gtk_win = win.window.gtk_window();
        if let Some(gdk_win) = gtk_win.window() {
            let (w, h) = (gdk_win.width(), gdk_win.height());
            if let Some(pixbuf) = gdk_win.pixbuf(0, 0, w, h) {
                pixbuf.savev(&out_path, "png", &[]).expect("save screenshot png");
            }
        }
        win.hide();
    }
}
