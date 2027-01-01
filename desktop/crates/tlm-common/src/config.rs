//! Shared config path resolution, `key=value` line parsing, and `learned.tsv` persistence.

use std::fs;
use std::path::{Path, PathBuf};

/// Output encoding for committed Nepali text.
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

    pub fn parse(s: &str) -> Self {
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

/// Default idle timeout in seconds before model memory is reclaimed.
pub const DEFAULT_IDLE_SECS: u64 = 30;
/// Minimum allowed idle timeout in seconds.
pub const MIN_IDLE_SECS: u64 = 5;
/// Maximum allowed idle timeout in seconds.
pub const MAX_IDLE_SECS: u64 = 3600;
/// Shared config key for converting ASCII digits to Devanagari numerals (`०`-`९`).
pub const KEY_NEPALI_DIGITS: &str = "nepali_digits";
/// Default value for `nepali_digits` (off by default).
pub const DEFAULT_NEPALI_DIGITS: bool = false;

/// Resolves the shared `tlm` configuration directory:
/// `$XDG_CONFIG_HOME/tlm`, `$APPDATA/tlm` (Windows), `$HOME/.config/tlm`, or `./tlm`.
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("tlm")
}

/// Resolves the shared config file path (`<config_dir>/config`).
pub fn config_path() -> PathBuf {
    config_dir().join("config")
}

/// Resolves the shared learned dictionary path (`<config_dir>/learned.tsv`).
pub fn learned_path() -> PathBuf {
    config_dir().join("learned.tsv")
}

/// Parses a single `key=value` line, stripping any inline `#` comment and trimming whitespace.
pub fn parse_line(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    let val = v.split('#').next().unwrap_or("").trim();
    Some((k.trim(), val))
}

/// Iterates over all parsed `(key, value)` pairs in a config file's contents.
pub fn parse_entries(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(parse_line)
}

/// Parses a boolean value using the shared `1|true|on|yes` truthy set.
pub fn parse_bool(val: &str) -> bool {
    matches!(val, "1" | "true" | "on" | "yes")
}

/// Clamps `idle_secs` to the valid `5..=3600` range.
pub fn clamp_idle_secs(secs: u64) -> u64 {
    secs.clamp(MIN_IDLE_SECS, MAX_IDLE_SECS)
}

/// Parses `idle_secs`, falling back to `30` on invalid input and clamping to `5..=3600`.
pub fn parse_idle_secs(val: &str) -> u64 {
    clamp_idle_secs(val.parse().unwrap_or(DEFAULT_IDLE_SECS))
}

/// Loads user-picked words (`roman<TAB>devanagari` per line) from the default `learned.tsv` path.
pub fn load_user() -> Vec<(String, String)> {
    load_user_from(&learned_path())
}

/// Loads user-picked words (`roman<TAB>devanagari` per line) from `p`.
pub fn load_user_from(p: &Path) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(p) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// Saves user-picked words to the default `learned.tsv` path, silently ignoring filesystem errors.
pub fn save_user(list: &[(String, String)]) {
    save_user_to(&learned_path(), list);
}

/// Saves user-picked words to `p`, creating parent directories as needed and silently ignoring filesystem errors.
pub fn save_user_to(p: &Path, list: &[(String, String)]) {
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let text: String = list.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect();
    let _ = fs::write(p, text);
}

/// Removes a learned word (case-insensitively) from `list` and updates the default `learned.tsv` if removed.
pub fn forget_user(list: &mut Vec<(String, String)>, roman: &str) -> bool {
    forget_user_to(&learned_path(), list, roman)
}

/// Removes a learned word (case-insensitively) from `list` and writes the updated list to `p` if removed.
pub fn forget_user_to(p: &Path, list: &mut Vec<(String, String)>, roman: &str) -> bool {
    let key = roman.trim().to_ascii_lowercase();
    if key.is_empty() {
        return false;
    }
    let before = list.len();
    list.retain(|(r, _)| r.to_ascii_lowercase() != key);
    let removed = list.len() != before;
    if removed {
        save_user_to(p, list);
    }
    removed
}

/// Clears all learned words from `list` and empties the default `learned.tsv`.
/// Returns the number of entries cleared from `list`.
pub fn clear_user(list: &mut Vec<(String, String)>) -> usize {
    clear_user_to(&learned_path(), list)
}

/// Clears all learned words from `list` and writes an empty file to `p`.
/// Returns the number of entries cleared from `list`.
pub fn clear_user_to(p: &Path, list: &mut Vec<(String, String)>) -> usize {
    let count = list.len();
    list.clear();
    save_user_to(p, list);
    count
}

/// Normalizes `roman` to ASCII lowercase, removes case-insensitive duplicates from `user`,
/// appends the updated `(key, word)` entry, and returns the normalized key.
pub fn record_learned_word(user: &mut Vec<(String, String)>, roman: &str, word: &str) -> String {
    let key = roman.to_ascii_lowercase();
    user.retain(|(r, _)| r.to_ascii_lowercase() != key);
    user.push((key.clone(), word.to_string()));
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvRestore {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl EnvRestore {
        fn new(keys: &[&'static str]) -> Self {
            let saved = keys.iter().map(|&k| (k, std::env::var_os(k))).collect();
            Self { saved }
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (k, v) in &self.saved {
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[test]
    fn config_paths_follow_env_precedence() {
        let _lock = ENV_LOCK.lock().unwrap();
        let _restore = EnvRestore::new(&["XDG_CONFIG_HOME", "APPDATA", "HOME"]);

        std::env::set_var("XDG_CONFIG_HOME", "/tmp/xdg-cfg");
        std::env::set_var("APPDATA", "/tmp/appdata");
        std::env::set_var("HOME", "/tmp/home");
        assert_eq!(config_dir(), PathBuf::from("/tmp/xdg-cfg/tlm"));
        assert_eq!(config_path(), PathBuf::from("/tmp/xdg-cfg/tlm/config"));
        assert_eq!(learned_path(), PathBuf::from("/tmp/xdg-cfg/tlm/learned.tsv"));

        std::env::remove_var("XDG_CONFIG_HOME");
        assert_eq!(config_dir(), PathBuf::from("/tmp/appdata/tlm"));

        std::env::remove_var("APPDATA");
        assert_eq!(config_dir(), PathBuf::from("/tmp/home/.config/tlm"));

        std::env::remove_var("HOME");
        assert_eq!(config_dir(), PathBuf::from("./tlm"));
    }

    #[test]
    fn parse_line_strips_inline_comments_and_whitespace() {
        assert_eq!(parse_line("enabled = 1 # start on"), Some(("enabled", "1")));
        assert_eq!(parse_line("danda=true#no space"), Some(("danda", "true")));
        assert_eq!(parse_line("excluded_apps= # empty"), Some(("excluded_apps", "")));
        assert_eq!(parse_line("no equals sign"), None);
        assert_eq!(parse_line("# comment only"), None);

        let entries: Vec<_> = parse_entries("a=1 # first\n\nnoeq\nb = two # second\n").collect();
        assert_eq!(entries, vec![("a", "1"), ("b", "two")]);
    }

    #[test]
    fn parse_bool_matches_truthy_literals_only() {
        assert_eq!(KEY_NEPALI_DIGITS, "nepali_digits");
        const { assert!(!DEFAULT_NEPALI_DIGITS); }
        for truthy in ["1", "true", "on", "yes"] {
            assert!(parse_bool(truthy), "expected {truthy} to be true");
        }
        for falsy in ["0", "false", "off", "no", "", "TRUE", "Yes", "2"] {
            assert!(!parse_bool(falsy), "expected {falsy} to be false");
        }
    }

    #[test]
    fn parse_idle_secs_clamps_and_defaults() {
        assert_eq!(parse_idle_secs("0"), 5);
        assert_eq!(parse_idle_secs("4"), 5);
        assert_eq!(parse_idle_secs("5"), 5);
        assert_eq!(parse_idle_secs("60"), 60);
        assert_eq!(parse_idle_secs("3600"), 3600);
        assert_eq!(parse_idle_secs("99999"), 3600);
        assert_eq!(parse_idle_secs("invalid"), 30);
        assert_eq!(parse_idle_secs(""), 30);
        assert_eq!(parse_idle_secs("-10"), 30);
    }

    #[test]
    fn learned_tsv_round_trip() {
        let dir = std::env::temp_dir().join(format!("tlm-common-learned-{}", std::process::id()));
        let file = dir.join("nested").join("learned.tsv");
        let _ = fs::remove_dir_all(&dir);

        // Missing file returns empty vec
        assert!(load_user_from(&file).is_empty());

        let items = vec![
            ("namaste".to_string(), "नमस्ते".to_string()),
            ("kam".to_string(), "काम".to_string()),
        ];
        save_user_to(&file, &items);
        assert_eq!(load_user_from(&file), items);

        // Lines without a tab are skipped
        fs::write(&file, "good\tठीक\nmalformed_line\nanother\tअर्को\n").unwrap();
        assert_eq!(
            load_user_from(&file),
            vec![
                ("good".to_string(), "ठीक".to_string()),
                ("another".to_string(), "अर्को".to_string()),
            ]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forget_and_clear_user_synchronize_memory_and_disk() {
        let dir = std::env::temp_dir().join(format!("tlm-common-forget-{}", std::process::id()));
        let file = dir.join("learned.tsv");
        let _ = fs::remove_dir_all(&dir);

        let mut list = vec![
            ("Nepal".to_string(), "नेपाल".to_string()),
            ("kam".to_string(), "कम".to_string()),
            ("namaste".to_string(), "नमस्ते".to_string()),
        ];
        save_user_to(&file, &list);

        // Absent word is a no-op
        assert!(!forget_user_to(&file, &mut list, "missing"));
        assert!(!forget_user_to(&file, &mut list, "   "));
        assert_eq!(list.len(), 3);

        // Case-insensitive removal updates both in-memory list and learned.tsv
        assert!(forget_user_to(&file, &mut list, "nepal"));
        assert_eq!(
            list,
            vec![
                ("kam".to_string(), "कम".to_string()),
                ("namaste".to_string(), "नमस्ते".to_string()),
            ]
        );
        assert_eq!(load_user_from(&file), list);

        // Clear all empties both in-memory list and learned.tsv
        assert_eq!(clear_user_to(&file, &mut list), 2);
        assert!(list.is_empty());
        assert!(load_user_from(&file).is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), "");

        // Clearing an already-empty list returns 0 and keeps file empty
        assert_eq!(clear_user_to(&file, &mut list), 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), "");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_format_parses_formats_and_detects_preeti() {
        assert_eq!(OutputFormat::Unicode.as_str(), "unicode");
        assert_eq!(OutputFormat::Preeti.as_str(), "preeti");
        assert!(!OutputFormat::Unicode.is_preeti());
        assert!(OutputFormat::Preeti.is_preeti());

        for s in ["preeti", "PREETI", "Preeti", "pReEtI"] {
            assert_eq!(OutputFormat::parse(s), OutputFormat::Preeti);
        }
        for s in ["unicode", "UNICODE", "", "unknown", "preeti "] {
            assert_eq!(OutputFormat::parse(s), OutputFormat::Unicode);
        }
    }

    #[test]
    fn learned_words_deduplicate_case_insensitively() {
        let mut user: Vec<(String, String)> = Vec::new();
        assert_eq!(record_learned_word(&mut user, "Nepal", "नेपाल"), "nepal");
        assert_eq!(user, vec![("nepal".into(), "नेपाल".into())]);

        assert_eq!(record_learned_word(&mut user, "nepal", "नेपाल्"), "nepal");
        assert_eq!(user, vec![("nepal".into(), "नेपाल्".into())]);

        assert_eq!(record_learned_word(&mut user, "NEPAL", "नेपाल"), "nepal");
        assert_eq!(user.len(), 1);
        assert_eq!(user[0], ("nepal".into(), "नेपाल".into()));

        // Also cleans up legacy mixed-case entries loaded from disk
        let mut legacy = vec![("Nepal".to_string(), "नेपाल".to_string())];
        record_learned_word(&mut legacy, "nepal", "नेपाल्");
        assert_eq!(legacy, vec![("nepal".into(), "नेपाल्".into())]);
    }
}
