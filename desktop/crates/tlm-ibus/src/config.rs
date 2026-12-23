//! Shared configuration and `learned.tsv` persistence for `tlm-ibus`.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub danda: bool,
    pub idle_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self { danda: true, idle_secs: 30 }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("tlm")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config")
}

pub fn learned_path() -> PathBuf {
    config_dir().join("learned.tsv")
}

pub fn load() -> Config {
    load_from(&config_path())
}

pub fn load_from(p: &Path) -> Config {
    let mut c = Config::default();
    if let Ok(text) = fs::read_to_string(p) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let val = v.split('#').next().unwrap_or("").trim();
                let on = matches!(val, "1" | "true" | "on" | "yes");
                match k.trim() {
                    "danda" => c.danda = on,
                    "idle_secs" => c.idle_secs = val.parse().unwrap_or(30).clamp(5, 3600),
                    _ => {}
                }
            }
        }
    }
    c
}

pub fn load_user_from(p: &Path) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(p) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

pub fn save_user_to(p: &Path, list: &[(String, String)]) {
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let text: String = list.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect();
    let _ = fs::write(p, text);
}
