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
    pub enabled: bool,
    pub danda: bool,
    /// Show the floating candidate bar while typing Roman letters.
    pub candidate_bar: bool,
    /// Seconds without typing before the model is released from memory.
    pub idle_secs: u64,
    pub output_format: OutputFormat,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            danda: true,
            candidate_bar: true,
            idle_secs: 30,
            output_format: OutputFormat::Unicode,
        }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("tlm").join("config")
}

/// Plain `key=value` lines. Missing file means defaults.
pub fn load() -> Config {
    load_from(&path())
}

pub fn load_from(p: &Path) -> Config {
    let mut c = Config::default();
    if let Ok(text) = fs::read_to_string(p) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let val = v.split('#').next().unwrap_or("").trim();
                let on = matches!(val, "1" | "true" | "on" | "yes");
                match k.trim() {
                    "enabled" => c.enabled = on,
                    "danda" => c.danda = on,
                    "candidate_bar" => c.candidate_bar = on,
                    "idle_secs" => c.idle_secs = val.parse().unwrap_or(30).clamp(5, 3600),
                    "output_format" => c.output_format = OutputFormat::from_str(val),
                    _ => {}
                }
            }
        }
    }
    c
}

/// Persists settings back to `tlm/config` in plain `key=value` format.
pub fn save(cfg: &Config) -> io::Result<()> {
    save_to(&path(), cfg)
}

pub fn save_to(p: &Path, cfg: &Config) -> io::Result<()> {
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = format!(
        "enabled={}\ndanda={}\ncandidate_bar={}\nidle_secs={}\noutput_format={}\n",
        if cfg.enabled { 1 } else { 0 },
        if cfg.danda { 1 } else { 0 },
        if cfg.candidate_bar { 1 } else { 0 },
        cfg.idle_secs.clamp(5, 3600),
        cfg.output_format.as_str(),
    );
    fs::write(p, text)
}

fn user_path() -> PathBuf {
    path().with_file_name("learned.tsv")
}

/// Words the user picked by hand: `roman<TAB>devanagari` per line.
pub fn load_user() -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(user_path()) else { return Vec::new() };
    text.lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

pub fn save_user(list: &[(String, String)]) {
    let p = user_path();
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
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-test-{}", std::process::id()));
        let file = dir.join("tlm").join("config");
        let _ = fs::remove_dir_all(&dir);

        let def = load_from(&file);
        assert_eq!(def, Config::default());
        assert!(def.candidate_bar);

        let custom = Config {
            enabled: false,
            danda: false,
            candidate_bar: false,
            idle_secs: 300,
            output_format: OutputFormat::Preeti,
        };
        save_to(&file, &custom).expect("save_to should succeed");
        assert_eq!(load_from(&file), custom);

        let clamped = Config {
            enabled: true,
            danda: true,
            candidate_bar: true,
            idle_secs: 99999,
            output_format: OutputFormat::Unicode,
        };
        save_to(&file, &clamped).expect("save_to should clamp");
        let loaded = load_from(&file);
        assert_eq!(loaded.idle_secs, 3600);
        assert!(loaded.candidate_bar);
        assert_eq!(loaded.output_format, OutputFormat::Unicode);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_ignores_inline_comments() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-comment-{}", std::process::id()));
        let file = dir.join("config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &file,
            "enabled=0 # start disabled\ndanda=true # danda on\ncandidate_bar=0 # silent mode\nidle_secs=60 # 1 min\noutput_format=preeti # legacy font\n",
        )
        .unwrap();

        let loaded = load_from(&file);
        assert!(!loaded.enabled);
        assert!(loaded.danda);
        assert!(!loaded.candidate_bar);
        assert_eq!(loaded.idle_secs, 60);
        assert_eq!(loaded.output_format, OutputFormat::Preeti);

        let _ = fs::remove_dir_all(&dir);
    }
}
