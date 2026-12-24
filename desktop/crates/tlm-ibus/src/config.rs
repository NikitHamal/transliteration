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
    pub idle_secs: u64,
    pub output_format: OutputFormat,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            danda: true,
            idle_secs: 30,
            output_format: OutputFormat::Unicode,
        }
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
                    "output_format" => c.output_format = OutputFormat::from_str(val),
                    _ => {}
                }
            }
        }
    }
    c
}

/// Updates `danda` and `output_format` in `p` without dropping unrelated keys or comments.
pub fn update_settings_at(p: &Path, danda: bool, output_format: OutputFormat) -> io::Result<()> {
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }

    let danda_line = format!("danda={}", if danda { 1 } else { 0 });
    let format_line = format!("output_format={}", output_format.as_str());

    let mut lines: Vec<String> = Vec::new();
    let mut saw_danda = false;
    let mut saw_output_format = false;

    if let Ok(existing) = fs::read_to_string(p) {
        for line in existing.lines() {
            if let Some((k, _)) = line.split_once('=') {
                match k.trim() {
                    "danda" => {
                        if !saw_danda {
                            lines.push(danda_line.clone());
                            saw_danda = true;
                        }
                        continue;
                    }
                    "output_format" => {
                        if !saw_output_format {
                            lines.push(format_line.clone());
                            saw_output_format = true;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            lines.push(line.to_string());
        }
    }

    if !saw_danda {
        lines.push(danda_line);
    }
    if !saw_output_format {
        lines.push(format_line);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    fs::write(p, out)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_parses_output_format_preeti_and_defaults_to_unicode() {
        let dir = std::env::temp_dir().join(format!("tlm-ibus-cfg-load-{}", std::process::id()));
        let file = dir.join("config");
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(load_from(&file), Config::default());

        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &file,
            "enabled=1\ndanda=0 # off\nidle_secs=120\noutput_format=preeti # legacy\nexcluded_apps=code,kitty\n",
        )
        .unwrap();

        let cfg = load_from(&file);
        assert!(!cfg.danda);
        assert_eq!(cfg.idle_secs, 120);
        assert_eq!(cfg.output_format, OutputFormat::Preeti);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_settings_preserves_unrelated_keys_and_comments() {
        let dir = std::env::temp_dir().join(format!("tlm-ibus-cfg-save-{}", std::process::id()));
        let file = dir.join("config");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            &file,
            "# shared config\nenabled=0\ndanda=1\nidle_secs=90\nexcluded_apps=code,alacritty\n",
        )
        .unwrap();

        update_settings_at(&file, false, OutputFormat::Preeti).unwrap();

        let raw = fs::read_to_string(&file).unwrap();
        assert!(raw.contains("# shared config\n"));
        assert!(raw.contains("enabled=0\n"));
        assert!(raw.contains("idle_secs=90\n"));
        assert!(raw.contains("excluded_apps=code,alacritty\n"));
        assert!(raw.contains("danda=0\n"));
        assert!(raw.contains("output_format=preeti\n"));

        let reloaded = load_from(&file);
        assert!(!reloaded.danda);
        assert_eq!(reloaded.idle_secs, 90);
        assert_eq!(reloaded.output_format, OutputFormat::Preeti);

        let _ = fs::remove_dir_all(&dir);
    }
}
