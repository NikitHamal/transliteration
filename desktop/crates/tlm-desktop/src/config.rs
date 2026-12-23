use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Safe defaults for terminals, code editors/IDEs, and password managers.
pub const DEFAULT_EXCLUDED_APPS: &[&str] = &[
    // Terminals
    "terminal",
    "iterm2",
    "alacritty",
    "kitty",
    "wezterm",
    "ghostty",
    "warp",
    "gnome-terminal",
    "gnome-terminal-server",
    "konsole",
    "xfce4-terminal",
    "xterm",
    "urxvt",
    "foot",
    "tilix",
    "terminator",
    "windowsterminal",
    "wt",
    "cmd",
    "powershell",
    "pwsh",
    "mintty",
    "putty",
    "hyper",
    "tabby",
    // Code editors & IDEs
    "code",
    "visual studio code",
    "cursor",
    "zed",
    "sublime_text",
    "neovide",
    "emacs",
    "gvim",
    "xcode",
    "android studio",
    "idea",
    "pycharm",
    "clion",
    "rustrover",
    "goland",
    "webstorm",
    // Password managers
    "1password",
    "bitwarden",
    "keepassxc",
    "keepass",
    "dashlane",
    "enpass",
    "protonpass",
    "keychain access",
    "passwords",
];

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
    /// Seconds without typing before the model is released from memory.
    pub idle_secs: u64,
    /// Lowercase application identifiers where transliteration is bypassed.
    pub excluded_apps: Vec<String>,
    pub output_format: OutputFormat,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            danda: true,
            idle_secs: 30,
            excluded_apps: DEFAULT_EXCLUDED_APPS.iter().map(|s| (*s).to_string()).collect(),
            output_format: OutputFormat::Unicode,
        }
    }
}

impl Config {
    pub fn is_app_excluded(&self, app: &str) -> bool {
        let norm = crate::context::normalize_app_name(app);
        if norm.is_empty() {
            return false;
        }
        let last = norm.rsplit('.').next().unwrap_or(norm.as_str());
        self.excluded_apps.iter().any(|e| {
            let ne = crate::context::normalize_app_name(e);
            !ne.is_empty() && (ne == norm || ne == last)
        })
    }

    /// Toggles `app` in `excluded_apps`. Returns `true` if the app is now excluded (paused).
    pub fn toggle_excluded_app(&mut self, app: &str) -> bool {
        let norm = crate::context::normalize_app_name(app);
        if norm.is_empty() {
            return false;
        }
        let last = norm.rsplit('.').next().unwrap_or(norm.as_str()).to_string();
        let before = self.excluded_apps.len();
        self.excluded_apps.retain(|e| {
            let ne = crate::context::normalize_app_name(e);
            ne != norm && ne != last
        });
        if self.excluded_apps.len() < before {
            false
        } else {
            self.excluded_apps.push(norm);
            true
        }
    }
}

fn parse_excluded_apps(val: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in val.split(',') {
        let norm = crate::context::normalize_app_name(item);
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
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
                    "idle_secs" => c.idle_secs = val.parse().unwrap_or(30).clamp(5, 3600),
                    "excluded_apps" => c.excluded_apps = parse_excluded_apps(val),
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
    let excluded = cfg.excluded_apps.join(",");
    let text = format!(
        "enabled={}\ndanda={}\nidle_secs={}\nexcluded_apps={}\noutput_format={}\n",
        if cfg.enabled { 1 } else { 0 },
        if cfg.danda { 1 } else { 0 },
        cfg.idle_secs.clamp(5, 3600),
        excluded,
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

        assert_eq!(load_from(&file), Config::default());

        let custom = Config {
            enabled: false,
            danda: false,
            idle_secs: 300,
            excluded_apps: vec!["alacritty".into(), "1password".into(), "code".into()],
            output_format: OutputFormat::Preeti,
        };
        save_to(&file, &custom).expect("save_to should succeed");
        assert_eq!(load_from(&file), custom);

        let clamped = Config {
            enabled: true,
            danda: true,
            idle_secs: 99999,
            excluded_apps: Vec::new(),
            output_format: OutputFormat::Unicode,
        };
        save_to(&file, &clamped).expect("save_to should clamp");
        let reloaded = load_from(&file);
        assert_eq!(reloaded.idle_secs, 3600);
        assert!(reloaded.excluded_apps.is_empty(), "explicit empty excluded_apps should persist");
        assert_eq!(reloaded.output_format, OutputFormat::Unicode);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_ignores_inline_comments() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-comment-{}", std::process::id()));
        let file = dir.join("config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&file, "enabled=0 # start disabled\ndanda=true # danda on\nidle_secs=60 # 1 min\noutput_format=preeti # legacy font\n").unwrap();

        let loaded = load_from(&file);
        assert!(!loaded.enabled);
        assert!(loaded.danda);
        assert_eq!(loaded.idle_secs, 60);
        assert_eq!(loaded.output_format, OutputFormat::Preeti);
        // Legacy config without excluded_apps keeps safe defaults
        assert!(loaded.is_app_excluded("alacritty"));
        assert!(loaded.is_app_excluded("1Password"));
        assert!(loaded.is_app_excluded("Code"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn excluded_apps_parse_normalize_and_toggle() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-excl-{}", std::process::id()));
        let file = dir.join("config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&file, "excluded_apps= Alacritty.exe , 1Password.app , alacritty , # comment\n").unwrap();

        let mut loaded = load_from(&file);
        assert_eq!(loaded.excluded_apps, vec!["alacritty", "1password"]);
        assert!(loaded.is_app_excluded("Alacritty"));
        assert!(!loaded.is_app_excluded("Firefox"));

        // Toggle on -> added
        assert!(loaded.toggle_excluded_app("Firefox"));
        assert!(loaded.is_app_excluded("firefox"));
        // Toggle off -> removed
        assert!(!loaded.toggle_excluded_app("Firefox"));
        assert!(!loaded.is_app_excluded("firefox"));

        let _ = fs::remove_dir_all(&dir);
    }
}
