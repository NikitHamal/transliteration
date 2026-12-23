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

/// Curated default blocklist of common terminals, IDEs/code editors, and password managers
/// across macOS (bundle IDs), Windows (process names), and Linux X11 (`WM_CLASS`).
pub const DEFAULT_EXCLUDED_APPS: &[&str] = &[
    // Terminals — macOS
    "com.apple.terminal",
    "com.googlecode.iterm2",
    "dev.warp.warp-stable",
    "net.kovidgoyal.kitty",
    "io.alacritty",
    "com.github.wez.wezterm",
    "com.mitchellh.ghostty",
    // Terminals — Windows
    "windowsterminal.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "mintty.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "conemu64.exe",
    "putty.exe",
    // Terminals — Linux X11
    "gnome-terminal",
    "gnome-terminal-server",
    "konsole",
    "alacritty",
    "kitty",
    "wezterm",
    "xfce4-terminal",
    "tilix",
    "terminator",
    "xterm",
    "urxvt",
    "foot",
    "ghostty",
    "warpterminal",
    // IDEs & code editors — macOS
    "com.microsoft.vscode",
    "com.microsoft.vscodeinsiders",
    "com.vscodium",
    "com.todesktop.230313mzl4w4u92",
    "dev.zed.zed",
    "com.jetbrains.intellij",
    "com.jetbrains.pycharm",
    "com.jetbrains.webstorm",
    "com.jetbrains.clion",
    "com.jetbrains.rustrover",
    "com.jetbrains.goland",
    "com.apple.dt.xcode",
    "com.sublimetext.4",
    "com.sublimetext.3",
    // IDEs & code editors — Windows
    "code.exe",
    "code - insiders.exe",
    "vscodium.exe",
    "cursor.exe",
    "zed.exe",
    "devenv.exe",
    "idea64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "clion64.exe",
    "rustrover64.exe",
    "goland64.exe",
    "sublime_text.exe",
    "notepad++.exe",
    // IDEs & code editors — Linux X11
    "code",
    "code-oss",
    "vscodium",
    "cursor",
    "zed",
    "jetbrains-idea",
    "jetbrains-pycharm",
    "jetbrains-webstorm",
    "jetbrains-clion",
    "jetbrains-rustrover",
    "jetbrains-goland",
    "sublime_text",
    "emacs",
    "gvim",
    "neovide",
    // Password managers — macOS
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.bitwarden.desktop",
    "org.keepassxc.keepassxc",
    "com.apple.keychainaccess",
    "com.apple.passwords",
    // Password managers — Windows
    "1password.exe",
    "bitwarden.exe",
    "keepassxc.exe",
    "keepass.exe",
    "enpass.exe",
    "dashlane.exe",
    // Password managers — Linux X11
    "1password",
    "bitwarden",
    "keepassxc",
    "keepass2",
    "enpass",
    "seahorse",
];

pub fn default_excluded_apps() -> Vec<String> {
    DEFAULT_EXCLUDED_APPS.iter().map(|s| (*s).to_string()).collect()
}

fn parse_excluded_apps(val: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in val.split(',') {
        let norm = item.trim().to_ascii_lowercase();
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub danda: bool,
    /// Seconds without typing before the model is released from memory.
    pub idle_secs: u64,
    pub output_format: OutputFormat,
    /// Normalized lowercase app identifiers where Nepali conversion is automatically paused.
    pub excluded_apps: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            danda: true,
            idle_secs: 30,
            output_format: OutputFormat::Unicode,
            excluded_apps: default_excluded_apps(),
        }
    }
}

impl Config {
    /// Returns true if `app_id` matches any entry in `excluded_apps` (case-insensitive).
    pub fn is_app_excluded(&self, app_id: &str) -> bool {
        is_app_in_list(&self.excluded_apps, app_id)
    }

    /// Adds or removes `app_id` in `excluded_apps`. Returns true if the list changed.
    pub fn set_app_excluded(&mut self, app_id: &str, excluded: bool) -> bool {
        let norm = app_id.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return false;
        }
        if excluded {
            if !self.excluded_apps.iter().any(|a| a.eq_ignore_ascii_case(&norm)) {
                self.excluded_apps.push(norm);
                return true;
            }
            false
        } else {
            let before = self.excluded_apps.len();
            self.excluded_apps.retain(|a| !a.eq_ignore_ascii_case(&norm));
            self.excluded_apps.len() != before
        }
    }
}

/// Checks whether `app_id` is in `list` (case-insensitive).
pub fn is_app_in_list(list: &[String], app_id: &str) -> bool {
    let norm = app_id.trim();
    !norm.is_empty() && list.iter().any(|a| a.eq_ignore_ascii_case(norm))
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
                    "output_format" => c.output_format = OutputFormat::from_str(val),
                    "excluded_apps" => c.excluded_apps = parse_excluded_apps(val),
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
    let excluded = cfg
        .excluded_apps
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    let text = format!(
        "enabled={}\ndanda={}\nidle_secs={}\noutput_format={}\nexcluded_apps={}\n",
        if cfg.enabled { 1 } else { 0 },
        if cfg.danda { 1 } else { 0 },
        cfg.idle_secs.clamp(5, 3600),
        cfg.output_format.as_str(),
        excluded,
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
            output_format: OutputFormat::Preeti,
            excluded_apps: vec!["com.apple.terminal".into(), "my.custom.tool".into()],
        };
        save_to(&file, &custom).expect("save_to should succeed");
        assert_eq!(load_from(&file), custom);

        let clamped = Config {
            enabled: true,
            danda: true,
            idle_secs: 99999,
            output_format: OutputFormat::Unicode,
            excluded_apps: Vec::new(),
        };
        save_to(&file, &clamped).expect("save_to should clamp");
        let loaded = load_from(&file);
        assert_eq!(loaded.idle_secs, 3600);
        assert_eq!(loaded.output_format, OutputFormat::Unicode);
        assert!(loaded.excluded_apps.is_empty(), "explicit empty excluded_apps must round-trip");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_ignores_inline_comments_and_keeps_backward_compatibility() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-comment-{}", std::process::id()));
        let file = dir.join("config");
        fs::create_dir_all(&dir).unwrap();
        // Legacy config without excluded_apps should keep default excluded_apps.
        fs::write(
            &file,
            "enabled=0 # start disabled\ndanda=true # danda on\nidle_secs=60 # 1 min\noutput_format=preeti # legacy font\n",
        )
        .unwrap();

        let loaded = load_from(&file);
        assert!(!loaded.enabled);
        assert!(loaded.danda);
        assert_eq!(loaded.idle_secs, 60);
        assert_eq!(loaded.output_format, OutputFormat::Preeti);
        assert_eq!(loaded.excluded_apps, default_excluded_apps());
        assert!(loaded.is_app_excluded("com.apple.Terminal"));
        assert!(loaded.is_app_excluded("com.googlecode.iterm2"));
        assert!(loaded.is_app_excluded("WindowsTerminal.exe"));
        assert!(loaded.is_app_excluded("code"));
        assert!(loaded.is_app_excluded("1Password"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_app_excluded_toggles_and_persists() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-excl-{}", std::process::id()));
        let file = dir.join("config");
        let _ = fs::remove_dir_all(&dir);

        let mut cfg = Config::default();
        assert!(!cfg.is_app_excluded("com.example.NicheTool"));
        assert!(cfg.set_app_excluded("com.example.NicheTool", true));
        assert!(!cfg.set_app_excluded("com.example.nichetool", true));
        assert!(cfg.is_app_excluded("com.example.NicheTool"));

        save_to(&file, &cfg).unwrap();
        let reloaded = load_from(&file);
        assert!(reloaded.is_app_excluded("com.example.NicheTool"));

        assert!(cfg.set_app_excluded("com.example.NicheTool", false));
        assert!(!cfg.is_app_excluded("com.example.NicheTool"));

        let _ = fs::remove_dir_all(&dir);
    }
}
