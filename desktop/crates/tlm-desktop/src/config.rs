use crate::hotkeys::{
    optional_chord_to_config, parse_optional_chord, HotkeyAction, HotkeyPreset, Hotkeys,
};
use std::fs;
use std::io;
use std::path::Path;
use tlm_common::config::OutputFormat;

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

/// Returns true if `app_id` is in the curated `DEFAULT_EXCLUDED_APPS` list (case-insensitive).
pub fn is_default_excluded_app(app_id: &str) -> bool {
    let norm = app_id.trim();
    !norm.is_empty()
        && DEFAULT_EXCLUDED_APPS
            .iter()
            .any(|a| a.eq_ignore_ascii_case(norm))
}

/// Maps known OS bundle IDs, executable names, and X11 `WM_CLASS` identifiers to
/// human-readable application names.
pub fn known_app_display_name(app_id: &str) -> Option<&'static str> {
    let norm = app_id.trim().to_ascii_lowercase();
    match norm.as_str() {
        // Terminals — macOS
        "com.apple.terminal" => Some("Terminal"),
        "com.googlecode.iterm2" => Some("iTerm2"),
        "dev.warp.warp-stable" | "warpterminal" => Some("Warp"),
        "net.kovidgoyal.kitty" | "kitty" => Some("Kitty"),
        "io.alacritty" | "alacritty.exe" | "alacritty" => Some("Alacritty"),
        "com.github.wez.wezterm" | "wezterm-gui.exe" | "wezterm" => Some("WezTerm"),
        "com.mitchellh.ghostty" | "ghostty" => Some("Ghostty"),
        // Terminals — Windows
        "windowsterminal.exe" => Some("Windows Terminal"),
        "cmd.exe" => Some("Command Prompt"),
        "powershell.exe" | "pwsh.exe" => Some("PowerShell"),
        "mintty.exe" => Some("MinTTY"),
        "conemu64.exe" => Some("ConEmu"),
        "putty.exe" => Some("PuTTY"),
        // Terminals — Linux X11
        "gnome-terminal" | "gnome-terminal-server" => Some("GNOME Terminal"),
        "konsole" => Some("Konsole"),
        "xfce4-terminal" => Some("Xfce Terminal"),
        "tilix" => Some("Tilix"),
        "terminator" => Some("Terminator"),
        "xterm" => Some("XTerm"),
        "urxvt" => Some("rxvt-unicode"),
        "foot" => Some("Foot"),
        // IDEs & code editors — macOS / Windows / Linux
        "com.microsoft.vscode" | "code.exe" | "code" => Some("Visual Studio Code"),
        "com.microsoft.vscodeinsiders" | "code - insiders.exe" => Some("VS Code Insiders"),
        "code-oss" => Some("Code - OSS"),
        "com.vscodium" | "vscodium.exe" | "vscodium" => Some("VSCodium"),
        "com.todesktop.230313mzl4w4u92" | "cursor.exe" | "cursor" => Some("Cursor"),
        "dev.zed.zed" | "zed.exe" | "zed" => Some("Zed"),
        "devenv.exe" => Some("Visual Studio"),
        "com.jetbrains.intellij" | "idea64.exe" | "jetbrains-idea" => Some("IntelliJ IDEA"),
        "com.jetbrains.pycharm" | "pycharm64.exe" | "jetbrains-pycharm" => Some("PyCharm"),
        "com.jetbrains.webstorm" | "webstorm64.exe" | "jetbrains-webstorm" => Some("WebStorm"),
        "com.jetbrains.clion" | "clion64.exe" | "jetbrains-clion" => Some("CLion"),
        "com.jetbrains.rustrover" | "rustrover64.exe" | "jetbrains-rustrover" => Some("RustRover"),
        "com.jetbrains.goland" | "goland64.exe" | "jetbrains-goland" => Some("GoLand"),
        "com.apple.dt.xcode" => Some("Xcode"),
        "com.sublimetext.4" | "com.sublimetext.3" | "sublime_text.exe" | "sublime_text" => {
            Some("Sublime Text")
        }
        "notepad++.exe" => Some("Notepad++"),
        "emacs" => Some("Emacs"),
        "gvim" => Some("GVim"),
        "neovide" => Some("Neovide"),
        // Password managers — macOS / Windows / Linux
        "com.1password.1password"
        | "com.agilebits.onepassword7"
        | "1password.exe"
        | "1password" => Some("1Password"),
        "com.bitwarden.desktop" | "bitwarden.exe" | "bitwarden" => Some("Bitwarden"),
        "org.keepassxc.keepassxc" | "keepassxc.exe" | "keepassxc" => Some("KeePassXC"),
        "keepass.exe" | "keepass2" => Some("KeePass"),
        "enpass.exe" | "enpass" => Some("Enpass"),
        "dashlane.exe" => Some("Dashlane"),
        "com.apple.keychainaccess" => Some("Keychain Access"),
        "com.apple.passwords" => Some("Passwords"),
        "seahorse" => Some("Passwords and Keys"),
        _ => None,
    }
}

/// Formats an unknown raw OS identifier (bundle ID, executable name, or WM_CLASS)
/// into a clean, readable fallback display name.
pub fn format_app_id_fallback(app_id: &str) -> String {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return "Current App".to_string();
    }

    // Strip trailing `.exe` (case-insensitive) for Windows executables.
    let without_exe = if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe")
    {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    };

    // For reverse-DNS bundle IDs like `com.example.my-tool` or `com.vendor.app.4`,
    // pick the last non-numeric segment.
    let base = if without_exe.contains('.') {
        let parts: Vec<&str> = without_exe
            .split('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        parts
            .iter()
            .rev()
            .find(|seg| !seg.chars().all(|c| c.is_ascii_digit()))
            .or_else(|| parts.last())
            .copied()
            .unwrap_or(without_exe)
    } else {
        without_exe
    };

    let mut words = Vec::new();
    for token in base.split(|c: char| c == '-' || c == '_' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let mut chars = token.chars();
        if let Some(first) = chars.next() {
            let mut w = String::with_capacity(token.len());
            w.extend(first.to_uppercase());
            w.push_str(chars.as_str());
            words.push(w);
        }
    }

    if words.is_empty() {
        trimmed.to_string()
    } else {
        words.join(" ")
    }
}

/// Resolves the best human-readable name for `app_id`, preferring:
/// 1. Curated lookup table (`known_app_display_name`),
/// 2. Native OS display name when non-empty and not a raw bundle ID / `.exe`,
/// 3. Clean fallback formatting of `app_id`.
pub fn resolve_app_display_name(app_id: &str, native_name: Option<&str>) -> String {
    if let Some(known) = known_app_display_name(app_id) {
        return known.to_string();
    }
    if let Some(native) = native_name.map(str::trim).filter(|s| !s.is_empty()) {
        let looks_like_exe =
            native.len() > 4 && native[native.len() - 4..].eq_ignore_ascii_case(".exe");
        let looks_like_bundle = native.contains('.')
            && !native.contains(' ')
            && native.split('.').count() >= 3;
        if !looks_like_exe && !looks_like_bundle {
            return native.to_string();
        }
    }
    format_app_id_fallback(app_id)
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
    pub nepali_digits: bool,
    pub chat_keep: bool,
    /// Seconds without typing before the model is released from memory.
    pub idle_secs: u64,
    pub output_format: OutputFormat,
    /// Normalized lowercase app identifiers where Nepali conversion is automatically paused.
    pub excluded_apps: Vec<String>,
    /// Remember Nepali/English input mode separately per focused app during a session.
    pub remember_per_app: bool,
    /// Active shortcut preset (`ctrl_alt`, `ctrl_shift`, `alt_shift`, or `custom`).
    pub hotkey_preset: HotkeyPreset,
    /// Per-action global shortcut bindings.
    pub hotkeys: Hotkeys,
    /// Whether the user has completed or dismissed the first-run welcome dialog.
    pub onboarding_completed: bool,
}

impl Default for Config {
    fn default() -> Self {
        let hotkey_preset = HotkeyPreset::platform_default();
        Self {
            enabled: true,
            danda: true,
            nepali_digits: tlm_common::config::DEFAULT_NEPALI_DIGITS,
            chat_keep: true,
            idle_secs: tlm_common::config::DEFAULT_IDLE_SECS,
            output_format: OutputFormat::Unicode,
            excluded_apps: default_excluded_apps(),
            remember_per_app: true,
            hotkey_preset,
            hotkeys: Hotkeys::from_preset(hotkey_preset),
            onboarding_completed: false,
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

/// Plain `key=value` lines. Missing file means defaults.
pub fn load() -> Config {
    load_from(&tlm_common::config::config_path())
}

pub fn load_from(p: &Path) -> Config {
    let mut c = Config::default();
    if let Ok(text) = fs::read_to_string(p) {
        let mut parsed_preset: Option<HotkeyPreset> = None;
        let mut overrides: Vec<(HotkeyAction, Option<crate::hotkeys::HotkeyChord>)> = Vec::new();
        for (key, val) in tlm_common::config::parse_entries(&text) {
            match key {
                "enabled" => c.enabled = tlm_common::config::parse_bool(val),
                "danda" => c.danda = tlm_common::config::parse_bool(val),
                tlm_common::config::KEY_NEPALI_DIGITS => {
                    c.nepali_digits = tlm_common::config::parse_bool(val);
                }
                "chat_keep" => c.chat_keep = tlm_common::config::parse_bool(val),
                "idle_secs" => c.idle_secs = tlm_common::config::parse_idle_secs(val),
                "output_format" => c.output_format = OutputFormat::parse(val),
                "excluded_apps" => c.excluded_apps = parse_excluded_apps(val),
                "remember_per_app" => c.remember_per_app = tlm_common::config::parse_bool(val),
                "onboarding_completed" => {
                    c.onboarding_completed = tlm_common::config::parse_bool(val);
                }
                "hotkey_preset" => {
                    if let Some(preset) = HotkeyPreset::from_str(val) {
                        parsed_preset = Some(preset);
                    }
                }
                "hotkey_toggle" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Toggle, chord));
                    }
                }
                "hotkey_cycle" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Cycle, chord));
                    }
                }
                "hotkey_revert" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Revert, chord));
                    }
                }
                "hotkey_fix" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Fix, chord));
                    }
                }
                "hotkey_preeti2uni" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Preeti2Uni, chord));
                    }
                }
                "hotkey_uni2preeti" => {
                    if let Ok(chord) = parse_optional_chord(val) {
                        overrides.push((HotkeyAction::Uni2Preeti, chord));
                    }
                }
                _ => {}
            }
        }
        if let Some(preset) = parsed_preset {
            if preset != HotkeyPreset::Custom {
                c.hotkeys = Hotkeys::from_preset(preset);
            }
        }
        if !overrides.is_empty() {
            // Clear overridden slots first so swapping two bindings in the file succeeds.
            let mut candidate = c.hotkeys.clone();
            for &(action, _) in &overrides {
                let _ = candidate.set(action, None);
            }
            for (action, chord) in overrides {
                if candidate.set(action, chord).is_err() {
                    // Fall back to previous slot value if the override conflicts.
                    let prev = c.hotkeys.get(action);
                    let _ = candidate.set(action, prev);
                }
            }
            c.hotkeys = candidate;
        }
        c.hotkey_preset = c.hotkeys.detect_preset();
    }
    c
}

/// Persists settings back to `tlm/config` in plain `key=value` format.
pub fn save(cfg: &Config) -> io::Result<()> {
    save_to(&tlm_common::config::config_path(), cfg)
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
    let mut text = format!(
        "enabled={}\ndanda={}\n{}={}\nchat_keep={}\nidle_secs={}\noutput_format={}\nexcluded_apps={}\nremember_per_app={}\nonboarding_completed={}\nhotkey_preset={}\n",
        if cfg.enabled { 1 } else { 0 },
        if cfg.danda { 1 } else { 0 },
        tlm_common::config::KEY_NEPALI_DIGITS,
        if cfg.nepali_digits { 1 } else { 0 },
        if cfg.chat_keep { 1 } else { 0 },
        tlm_common::config::clamp_idle_secs(cfg.idle_secs),
        cfg.output_format.as_str(),
        excluded,
        if cfg.remember_per_app { 1 } else { 0 },
        if cfg.onboarding_completed { 1 } else { 0 },
        cfg.hotkey_preset.as_str(),
    );
    for action in HotkeyAction::ALL {
        text.push_str(&format!(
            "{}={}\n",
            action.config_key(),
            optional_chord_to_config(cfg.hotkeys.get(action)),
        ));
    }
    fs::write(p, text)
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

        let mut custom_hotkeys = Hotkeys::from_preset(HotkeyPreset::CtrlShift);
        custom_hotkeys
            .set(
                HotkeyAction::Toggle,
                Some(crate::hotkeys::HotkeyChord::parse("Super+Shift+Space").unwrap()),
            )
            .unwrap();
        custom_hotkeys.set(HotkeyAction::Revert, None).unwrap();

        let custom = Config {
            enabled: false,
            danda: false,
            nepali_digits: true,
            chat_keep: false,
            idle_secs: 300,
            output_format: OutputFormat::Preeti,
            excluded_apps: vec!["com.apple.terminal".into(), "my.custom.tool".into()],
            remember_per_app: false,
            hotkey_preset: HotkeyPreset::Custom,
            hotkeys: custom_hotkeys,
            onboarding_completed: true,
        };
        save_to(&file, &custom).expect("save_to should succeed");
        let raw = fs::read_to_string(&file).expect("config file should be readable");
        assert!(
            raw.lines().any(|line| line == "remember_per_app=0"),
            "expected remember_per_app=0 in saved config:\n{raw}"
        );
        assert!(
            raw.lines().any(|line| line == "onboarding_completed=1"),
            "expected onboarding_completed=1 in saved config:\n{raw}"
        );
        assert_eq!(load_from(&file), custom);

        let clamped = Config {
            enabled: true,
            danda: true,
            nepali_digits: false,
            chat_keep: true,
            idle_secs: 99999,
            output_format: OutputFormat::Unicode,
            excluded_apps: Vec::new(),
            remember_per_app: true,
            hotkey_preset: HotkeyPreset::CtrlShift,
            hotkeys: Hotkeys::from_preset(HotkeyPreset::CtrlShift),
            onboarding_completed: false,
        };
        save_to(&file, &clamped).expect("save_to should clamp");
        let loaded = load_from(&file);
        assert!(!loaded.nepali_digits);
        assert!(loaded.chat_keep);
        assert_eq!(loaded.idle_secs, 3600);
        assert_eq!(loaded.output_format, OutputFormat::Unicode);
        assert!(loaded.excluded_apps.is_empty(), "explicit empty excluded_apps must round-trip");
        assert!(loaded.remember_per_app);
        assert!(!loaded.onboarding_completed);
        assert_eq!(loaded.hotkey_preset, HotkeyPreset::CtrlShift);
        assert_eq!(loaded.hotkeys, Hotkeys::from_preset(HotkeyPreset::CtrlShift));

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
        assert!(!loaded.nepali_digits, "legacy config without nepali_digits defaults to false");
        assert!(loaded.chat_keep, "legacy config without chat_keep must default to true");
        assert_eq!(loaded.idle_secs, 60);
        assert_eq!(loaded.output_format, OutputFormat::Preeti);
        assert_eq!(loaded.excluded_apps, default_excluded_apps());
        assert!(loaded.remember_per_app, "legacy config without remember_per_app should default to true");
        assert!(!loaded.onboarding_completed, "legacy config without onboarding_completed should default to false");
        assert_eq!(loaded.hotkey_preset, HotkeyPreset::platform_default());
        assert_eq!(loaded.hotkeys, Hotkeys::from_preset(HotkeyPreset::platform_default()));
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

    #[test]
    fn every_default_excluded_app_has_a_curated_friendly_name() {
        for &app_id in DEFAULT_EXCLUDED_APPS {
            let name = known_app_display_name(app_id);
            assert!(
                name.is_some(),
                "missing curated display name for DEFAULT_EXCLUDED_APPS entry {app_id:?}"
            );
            let name = name.unwrap();
            assert!(!name.trim().is_empty());
            assert!(
                !name.ends_with(".exe"),
                "display name for {app_id:?} should not end with .exe: {name:?}"
            );
        }
        assert_eq!(resolve_app_display_name("com.todesktop.230313mzl4w4u92", None), "Cursor");
        assert_eq!(resolve_app_display_name("com.apple.terminal", None), "Terminal");
        assert_eq!(resolve_app_display_name("windowsterminal.exe", None), "Windows Terminal");
        assert_eq!(resolve_app_display_name("gnome-terminal-server", None), "GNOME Terminal");
        assert_eq!(resolve_app_display_name("gnome-terminal", None), "GNOME Terminal");
    }

    #[test]
    fn resolve_app_display_name_uses_native_name_and_clean_fallback() {
        // Curated lookup wins over raw native name or bundle ID.
        assert_eq!(
            resolve_app_display_name("com.todesktop.230313mzl4w4u92", Some("com.todesktop.230313mzl4w4u92")),
            "Cursor"
        );
        // Clean native OS name is preferred for unknown apps.
        assert_eq!(
            resolve_app_display_name("com.example.chatapp", Some("Example Chat")),
            "Example Chat"
        );
        // Raw bundle IDs or .exe passed as native name fall back to formatted app_id.
        assert_eq!(
            resolve_app_display_name("com.example.my-cool-tool", Some("com.example.my-cool-tool")),
            "My Cool Tool"
        );
        assert_eq!(
            resolve_app_display_name("my_custom_editor.exe", Some("my_custom_editor.exe")),
            "My Custom Editor"
        );
        assert_eq!(resolve_app_display_name("com.vendor.app.4", None), "App");
        assert_eq!(resolve_app_display_name("slack", None), "Slack");
    }

    #[test]
    fn load_supports_hotkey_presets_swaps_and_disabled_actions() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-hotkeys-{}", std::process::id()));
        let file = dir.join("config");
        fs::create_dir_all(&dir).unwrap();

        // Preset + override + disabled chord (with inline comment)
        fs::write(
            &file,
            "hotkey_preset=ctrl_shift # AltGr-safe\nhotkey_toggle=Ctrl+Shift+K\nhotkey_uni2preeti=none # unused\n",
        )
        .unwrap();
        let loaded = load_from(&file);
        assert_eq!(loaded.hotkey_preset, HotkeyPreset::Custom);
        assert_eq!(
            loaded.hotkeys.toggle,
            Some(crate::hotkeys::HotkeyChord::parse("Ctrl+Shift+K").unwrap())
        );
        assert_eq!(
            loaded.hotkeys.fix,
            Some(crate::hotkeys::HotkeyChord::parse("Ctrl+Shift+F").unwrap())
        );
        assert_eq!(loaded.hotkeys.uni2preeti, None);

        // Swapping two actions in the config file succeeds cleanly
        fs::write(
            &file,
            "hotkey_preset=ctrl_alt\nhotkey_toggle=Ctrl+Alt+F\nhotkey_fix=Ctrl+Alt+Space\n",
        )
        .unwrap();
        let swapped = load_from(&file);
        assert_eq!(
            swapped.hotkeys.toggle,
            Some(crate::hotkeys::HotkeyChord::parse("Ctrl+Alt+F").unwrap())
        );
        assert_eq!(
            swapped.hotkeys.fix,
            Some(crate::hotkeys::HotkeyChord::parse("Ctrl+Alt+Space").unwrap())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn onboarding_completed_defaults_false_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("tlm-cfg-onboard-{}", std::process::id()));
        let file = dir.join("config");
        let _ = fs::remove_dir_all(&dir);

        let fresh = load_from(&file);
        assert!(!fresh.onboarding_completed, "fresh config must default onboarding_completed to false");

        let mut updated = fresh;
        updated.onboarding_completed = true;
        save_to(&file, &updated).expect("save_to should succeed");
        let reloaded = load_from(&file);
        assert!(reloaded.onboarding_completed, "onboarding_completed=true must persist");

        updated.onboarding_completed = false;
        save_to(&file, &updated).expect("save_to should succeed");
        let reloaded_false = load_from(&file);
        assert!(!reloaded_false.onboarding_completed, "onboarding_completed=false must persist");

        let _ = fs::remove_dir_all(&dir);
    }
}
