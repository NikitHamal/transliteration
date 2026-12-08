//! Finds the model files (`lex_ne.tsv`, `direct_ne.tsv`, `model.meta`, `s2s.tlmw`).
//! They are read into memory on demand and released when typing stops, which keeps the idle footprint small.

use std::path::{Path, PathBuf};

fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("TLM_DATA") {
        v.push(PathBuf::from(d));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("data"));
            v.push(dir.join("../share/tlm"));
            v.push(dir.join("../Resources/data"));
        }
    }
    v.push(PathBuf::from("/usr/share/tlm"));
    v.push(PathBuf::from("/usr/local/share/tlm"));
    v.push(PathBuf::from("/Library/Application Support/TransliterationLM"));
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        v.push(h.join(".local/share/tlm"));
        v.push(h.join("Library/Application Support/TransliterationLM"));
    }
    for var in ["ProgramFiles", "LOCALAPPDATA"] {
        if let Some(p) = std::env::var_os(var) {
            v.push(PathBuf::from(p).join("TransliterationLM").join("data"));
        }
    }
    v
}

pub fn find() -> Option<PathBuf> {
    candidates().into_iter().find(|d: &PathBuf| Path::new(&d.join("s2s.tlmw")).is_file())
}
