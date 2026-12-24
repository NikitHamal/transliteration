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
        Self { danda: true, idle_secs: tlm_common::config::DEFAULT_IDLE_SECS }
    }
}

#[allow(dead_code)]
pub fn config_dir() -> PathBuf {
    tlm_common::config::config_dir()
}

pub fn config_path() -> PathBuf {
    tlm_common::config::config_path()
}

pub fn learned_path() -> PathBuf {
    tlm_common::config::learned_path()
}

pub fn load() -> Config {
    load_from(&config_path())
}

pub fn load_from(p: &Path) -> Config {
    let mut c = Config::default();
    if let Ok(text) = fs::read_to_string(p) {
        for (key, val) in tlm_common::config::parse_entries(&text) {
            match key {
                "danda" => c.danda = tlm_common::config::parse_bool(val),
                "idle_secs" => c.idle_secs = tlm_common::config::parse_idle_secs(val),
                _ => {}
            }
        }
    }
    c
}

pub fn load_user_from(p: &Path) -> Vec<(String, String)> {
    tlm_common::config::load_user_from(p)
}

pub fn save_user_to(p: &Path, list: &[(String, String)]) {
    tlm_common::config::save_user_to(p, list);
}
