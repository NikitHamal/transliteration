//! Shared configuration and `learned.tsv` persistence for `tlm-ibus`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Unicode,
    Preeti,
}

impl OutputFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unicode => "unicode",
            Self::Preeti => "preeti",
        }
    }

    pub fn from_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("preeti") {
            Self::Preeti
        } else {
            Self::Unicode
        }
    }

    pub fn is_preeti(self) -> bool {
        matches!(self, Self::Preeti)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub danda: bool,
    pub nepali_digits: bool,
    pub chat_keep: bool,
    pub idle_secs: u64,
    pub output_format: OutputFormat,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            danda: true,
            nepali_digits: tlm_common::config::DEFAULT_NEPALI_DIGITS,
            chat_keep: true,
            idle_secs: tlm_common::config::DEFAULT_IDLE_SECS,
            output_format: OutputFormat::Unicode,
        }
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
                tlm_common::config::KEY_NEPALI_DIGITS => {
                    c.nepali_digits = tlm_common::config::parse_bool(val);
                }
                "chat_keep" => c.chat_keep = tlm_common::config::parse_bool(val),
                "idle_secs" => c.idle_secs = tlm_common::config::parse_idle_secs(val),
                "output_format" => c.output_format = OutputFormat::from_str(val),
                _ => {}
            }
        }
    }
    c
}

/// Persists `danda`, `nepali_digits`, `chat_keep`, `idle_secs`, and `output_format` to `p` while preserving any
/// other existing keys (such as `enabled` or `excluded_apps` used by `tlm-desktop`).
pub fn save_to(p: &Path, cfg: &Config) -> io::Result<()> {
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }
    let existing = fs::read_to_string(p).unwrap_or_default();
    let mut out_lines: Vec<String> = Vec::new();
    let mut saw_danda = false;
    let mut saw_nepali_digits = false;
    let mut saw_chat_keep = false;
    let mut saw_idle = false;
    let mut saw_format = false;

    for line in existing.lines() {
        if let Some((k, _)) = line.split_once('=') {
            match k.trim() {
                "danda" => {
                    out_lines.push(format!("danda={}", if cfg.danda { 1 } else { 0 }));
                    saw_danda = true;
                    continue;
                }
                tlm_common::config::KEY_NEPALI_DIGITS => {
                    out_lines.push(format!(
                        "{}={}",
                        tlm_common::config::KEY_NEPALI_DIGITS,
                        if cfg.nepali_digits { 1 } else { 0 }
                    ));
                    saw_nepali_digits = true;
                    continue;
                }
                "chat_keep" => {
                    out_lines.push(format!("chat_keep={}", if cfg.chat_keep { 1 } else { 0 }));
                    saw_chat_keep = true;
                    continue;
                }
                "idle_secs" => {
                    out_lines.push(format!("idle_secs={}", cfg.idle_secs.clamp(5, 3600)));
                    saw_idle = true;
                    continue;
                }
                "output_format" => {
                    out_lines.push(format!("output_format={}", cfg.output_format.as_str()));
                    saw_format = true;
                    continue;
                }
                _ => {}
            }
        }
        out_lines.push(line.to_string());
    }

    if !saw_danda {
        out_lines.push(format!("danda={}", if cfg.danda { 1 } else { 0 }));
    }
    if !saw_nepali_digits {
        out_lines.push(format!(
            "{}={}",
            tlm_common::config::KEY_NEPALI_DIGITS,
            if cfg.nepali_digits { 1 } else { 0 }
        ));
    }
    if !saw_chat_keep {
        out_lines.push(format!("chat_keep={}", if cfg.chat_keep { 1 } else { 0 }));
    }
    if !saw_idle {
        out_lines.push(format!("idle_secs={}", cfg.idle_secs.clamp(5, 3600)));
    }
    if !saw_format {
        out_lines.push(format!("output_format={}", cfg.output_format.as_str()));
    }

    let mut text = out_lines.join("\n");
    text.push('\n');
    fs::write(p, text)
}

pub fn load_user_from(p: &Path) -> Vec<(String, String)> {
    tlm_common::config::load_user_from(p)
}

pub fn save_user_to(p: &Path, list: &[(String, String)]) {
    tlm_common::config::save_user_to(p, list);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parses_output_format_and_preserves_other_keys_on_save() {
        let dir = std::env::temp_dir().join(format!("tlm-ibus-cfg-{}", std::process::id()));
        let file = dir.join("config");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            &file,
            "enabled=1\ndanda=1\nidle_secs=45\noutput_format=preeti # legacy\nexcluded_apps=code,kitty\n",
        )
        .unwrap();

        let mut loaded = load_from(&file);
        assert!(loaded.danda);
        assert!(!loaded.nepali_digits, "nepali_digits must default to false");
        assert!(loaded.chat_keep, "missing chat_keep must default to true");
        assert_eq!(loaded.idle_secs, 45);
        assert_eq!(loaded.output_format, OutputFormat::Preeti);

        loaded.danda = false;
        loaded.nepali_digits = true;
        loaded.chat_keep = false;
        loaded.output_format = OutputFormat::Unicode;
        save_to(&file, &loaded).unwrap();

        let reloaded = load_from(&file);
        assert_eq!(reloaded, loaded);

        let raw = fs::read_to_string(&file).unwrap();
        assert!(raw.contains("enabled=1"), "must preserve tlm-desktop keys");
        assert!(raw.contains("excluded_apps=code,kitty"), "must preserve excluded_apps");
        assert!(raw.contains("danda=0"));
        assert!(raw.contains("nepali_digits=1"));
        assert!(raw.contains("chat_keep=0"));
        assert!(raw.contains("output_format=unicode"));

        for truthy in ["1", "true", "on", "yes"] {
            fs::write(&file, format!("nepali_digits={truthy} # comment\n")).unwrap();
            assert!(load_from(&file).nepali_digits, "expected {truthy} to parse true");
        }
        for falsy in ["0", "false", "off", "no"] {
            fs::write(&file, format!("nepali_digits={falsy}\n")).unwrap();
            assert!(!load_from(&file).nepali_digits, "expected {falsy} to parse false");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
