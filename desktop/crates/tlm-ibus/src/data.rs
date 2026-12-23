//! Locates the model data directory (`lex_ne.tsv`, `direct_ne.tsv`, `model.meta`, `s2s.tlmw`, optional `subword_lm.tsv`).

use std::path::{Path, PathBuf};

fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("TLM_DATA") {
        v.push(PathBuf::from(d));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("data"));
            v.push(dir.join("../share/tlm"));
        }
    }
    v.push(PathBuf::from("/usr/share/tlm"));
    v.push(PathBuf::from("/usr/local/share/tlm"));
    if let Some(h) = std::env::var_os("HOME") {
        v.push(PathBuf::from(h).join(".local/share/tlm"));
    }
    v
}

pub fn find() -> Option<PathBuf> {
    candidates().into_iter().find(|d| Path::new(&d.join("s2s.tlmw")).is_file())
}
