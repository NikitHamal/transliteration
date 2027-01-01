//! Shared config path resolution, `key=value` line parsing, and `learned.tsv` persistence.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

/// Observed file metadata (`mtime` + byte length) used to detect external edits to `learned.tsv`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

/// Reads the current [`FileStamp`] of `p`, returning `None` if the file does not exist or cannot be stat'd.
pub fn file_stamp(p: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(p).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

/// Validation errors for user dictionary entries and TSV export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserDictError {
    EmptyRoman,
    EmptyWord,
    InvalidCharacters,
}

impl fmt::Display for UserDictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRoman => f.write_str("Roman word cannot be empty."),
            Self::EmptyWord => f.write_str("Devanagari word cannot be empty."),
            Self::InvalidCharacters => {
                f.write_str("Entries cannot contain tabs or line breaks.")
            }
        }
    }
}

impl std::error::Error for UserDictError {}

/// Validates and normalizes a `(roman, word)` mapping.
///
/// Rejects embedded tabs or newlines, trims surrounding whitespace, normalizes `roman` to ASCII
/// lowercase, and rejects empty fields.
pub fn validate_user_entry(roman: &str, word: &str) -> Result<(String, String), UserDictError> {
    if roman.contains(['\t', '\r', '\n']) || word.contains(['\t', '\r', '\n']) {
        return Err(UserDictError::InvalidCharacters);
    }
    let r = roman.trim().to_ascii_lowercase();
    if r.is_empty() {
        return Err(UserDictError::EmptyRoman);
    }
    let w = word.trim().to_string();
    if w.is_empty() {
        return Err(UserDictError::EmptyWord);
    }
    Ok((r, w))
}

/// Normalizes Roman keys to ASCII lowercase, drops invalid entries, and deduplicates
/// case-insensitively (last occurrence wins).
pub fn normalize_user_entries(entries: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(entries.len());
    for (roman, word) in entries {
        if let Ok((r, w)) = validate_user_entry(&roman, &word) {
            out.retain(|(existing, _): &(String, String)| existing != &r);
            out.push((r, w));
        }
    }
    out
}

/// Result of parsing or importing a UTF-8 `roman<TAB>devanagari` TSV payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsvImportResult {
    pub imported: Vec<(String, String)>,
    pub skipped_lines: usize,
}

/// Parses a UTF-8 `roman<TAB>devanagari` TSV string, skipping blank lines, counting malformed lines,
/// and normalizing/deduplicating valid entries case-insensitively.
pub fn parse_user_tsv(text: &str) -> TsvImportResult {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut imported: Vec<(String, String)> = Vec::new();
    let mut skipped_lines = 0usize;

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            continue;
        }
        let Some((roman, word)) = line.split_once('\t') else {
            skipped_lines += 1;
            continue;
        };
        match validate_user_entry(roman, word) {
            Ok((r, w)) => {
                imported.retain(|(existing, _)| existing != &r);
                imported.push((r, w));
            }
            Err(_) => {
                skipped_lines += 1;
            }
        }
    }

    TsvImportResult {
        imported,
        skipped_lines,
    }
}

/// Formats validated user dictionary entries as a UTF-8 `roman<TAB>devanagari` TSV string.
pub fn format_user_tsv(list: &[(String, String)]) -> Result<String, UserDictError> {
    let mut out = String::new();
    for (roman, word) in list {
        let (r, w) = validate_user_entry(roman, word)?;
        out.push_str(&r);
        out.push('\t');
        out.push_str(&w);
        out.push('\n');
    }
    Ok(out)
}

/// Imports and validates a UTF-8 TSV file from `p`.
pub fn import_user_tsv_from(p: &Path) -> io::Result<TsvImportResult> {
    let text = fs::read_to_string(p)?;
    Ok(parse_user_tsv(&text))
}

/// Exports `list` as a validated UTF-8 TSV file atomically to `p`.
pub fn export_user_tsv_to(p: &Path, list: &[(String, String)]) -> io::Result<()> {
    let normalized = normalize_user_entries(list.to_vec());
    let text = format_user_tsv(&normalized)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    atomic_write_bytes(p, text.as_bytes())
}

fn atomic_write_bytes(p: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir)?;
        }
    }
    let dir = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("learned.tsv");
    let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(".{file_name}.{}.{}.tmp", std::process::id(), seq));

    let write_res = (|| -> io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, p) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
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
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.lines()
        .filter_map(|l| l.strip_suffix('\r').unwrap_or(l).split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// Loads normalized, case-insensitively deduplicated user mappings from `p` along with its [`FileStamp`].
pub fn load_user_normalized_from(p: &Path) -> (Vec<(String, String)>, Option<FileStamp>) {
    let stamp = file_stamp(p);
    let Ok(text) = fs::read_to_string(p) else {
        return (Vec::new(), None);
    };
    let parsed = parse_user_tsv(&text);
    (parsed.imported, stamp.or_else(|| file_stamp(p)))
}

/// Atomically saves user-picked words to `p` via a same-directory temp file and rename.
pub fn save_user_atomic_to(p: &Path, list: &[(String, String)]) -> io::Result<()> {
    let text: String = list.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect();
    atomic_write_bytes(p, text.as_bytes())
}

/// Saves user-picked words to the default `learned.tsv` path, silently ignoring filesystem errors.
pub fn save_user(list: &[(String, String)]) {
    save_user_to(&learned_path(), list);
}

/// Saves user-picked words atomically to `p`, creating parent directories as needed and silently ignoring filesystem errors.
pub fn save_user_to(p: &Path, list: &[(String, String)]) {
    let _ = save_user_atomic_to(p, list);
}

/// Pending mutation against `learned.tsv` used for merge-on-save conflict resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserDictMutation {
    Upsert {
        roman: String,
        word: String,
    },
    Rename {
        old_roman: String,
        new_roman: String,
        word: String,
    },
    Delete(String),
    Clear,
    Import(Vec<(String, String)>),
}

/// Applies a single [`UserDictMutation`] in place to `list`.
pub fn apply_user_mutation(list: &mut Vec<(String, String)>, op: &UserDictMutation) {
    match op {
        UserDictMutation::Upsert { roman, word } => {
            if let Ok((r, w)) = validate_user_entry(roman, word) {
                record_learned_word(list, &r, &w);
            }
        }
        UserDictMutation::Rename {
            old_roman,
            new_roman,
            word,
        } => {
            let old_key = old_roman.trim().to_ascii_lowercase();
            if let Ok((new_key, w)) = validate_user_entry(new_roman, word) {
                if !old_key.is_empty() {
                    list.retain(|(r, _)| r.to_ascii_lowercase() != old_key);
                }
                record_learned_word(list, &new_key, &w);
            }
        }
        UserDictMutation::Delete(roman) => {
            let key = roman.trim().to_ascii_lowercase();
            if !key.is_empty() {
                list.retain(|(r, _)| r.to_ascii_lowercase() != key);
            }
        }
        UserDictMutation::Clear => {
            list.clear();
        }
        UserDictMutation::Import(entries) => {
            for (roman, word) in entries {
                if let Ok((r, w)) = validate_user_entry(roman, word) {
                    record_learned_word(list, &r, &w);
                }
            }
        }
    }
}

/// Checks `p`'s metadata against `last_stamp`. If changed (created, edited, or removed),
/// reloads normalized entries into `current`, updates `last_stamp`, and returns `true`.
pub fn reload_user_if_changed(
    p: &Path,
    last_stamp: &mut Option<FileStamp>,
    current: &mut Vec<(String, String)>,
) -> bool {
    let now = file_stamp(p);
    if now == *last_stamp {
        return false;
    }
    let (reloaded, updated_stamp) = load_user_normalized_from(p);
    *current = reloaded;
    *last_stamp = updated_stamp;
    true
}

/// Unconditionally reloads normalized entries from `p`, updates `last_stamp`, and returns the entry count.
pub fn force_reload_user(
    p: &Path,
    last_stamp: &mut Option<FileStamp>,
    current: &mut Vec<(String, String)>,
) -> usize {
    let (reloaded, updated_stamp) = load_user_normalized_from(p);
    let count = reloaded.len();
    *current = reloaded;
    *last_stamp = updated_stamp;
    count
}

/// Merges any external disk changes in `p` with `mutations`, writes the merged dictionary
/// atomically to `p`, and updates `current` and `last_stamp`.
pub fn merge_and_save_user_to(
    p: &Path,
    last_stamp: &mut Option<FileStamp>,
    current: &mut Vec<(String, String)>,
    mutations: &[UserDictMutation],
) -> io::Result<()> {
    let last_clear_idx = mutations
        .iter()
        .rposition(|m| matches!(m, UserDictMutation::Clear));

    if let Some(clear_idx) = last_clear_idx {
        current.clear();
        for op in &mutations[clear_idx + 1..] {
            apply_user_mutation(current, op);
        }
    } else {
        let now = file_stamp(p);
        if now != *last_stamp {
            let (mut disk_entries, _) = load_user_normalized_from(p);
            for op in mutations {
                apply_user_mutation(&mut disk_entries, op);
            }
            *current = disk_entries;
        } else {
            for op in mutations {
                apply_user_mutation(current, op);
            }
        }
    }

    save_user_atomic_to(p, current)?;
    *last_stamp = file_stamp(p);
    Ok(())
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

    #[test]
    fn validate_and_parse_user_tsv_rejects_malformed_and_normalizes() {
        assert_eq!(
            validate_user_entry("  Kathmandu ", " काठमाडौँ  "),
            Ok(("kathmandu".to_string(), "काठमाडौँ".to_string()))
        );
        assert_eq!(validate_user_entry("   ", "नेपाल"), Err(UserDictError::EmptyRoman));
        assert_eq!(validate_user_entry("nepal", "  "), Err(UserDictError::EmptyWord));
        assert_eq!(
            validate_user_entry("ne\tpal", "नेपाल"),
            Err(UserDictError::InvalidCharacters)
        );
        assert_eq!(
            validate_user_entry("nepal", "ने\nपाल"),
            Err(UserDictError::InvalidCharacters)
        );
        assert_eq!(
            validate_user_entry("nepal", "ने\rपाल"),
            Err(UserDictError::InvalidCharacters)
        );

        let raw = "\u{feff}Nepal\tनेपाल\r\n\n   \nno_tab_line\nnepal\tनेपाल्\nextra\tएक\tदुई\n\tmissing_roman\nmissing_word\t   \npokhara\tपोखरा\n";
        let res = parse_user_tsv(raw);
        assert_eq!(res.skipped_lines, 4);
        assert_eq!(
            res.imported,
            vec![
                ("nepal".to_string(), "नेपाल्".to_string()),
                ("pokhara".to_string(), "पोखरा".to_string()),
            ]
        );
    }

    #[test]
    fn export_and_import_user_tsv_round_trip_cleanly() {
        let dir = std::env::temp_dir().join(format!("tlm-common-tsv-io-{}", std::process::id()));
        let file = dir.join("export.tsv");
        let _ = fs::remove_dir_all(&dir);

        let entries = vec![
            ("Nepal".to_string(), "नेपाल".to_string()),
            ("kathmandu".to_string(), "काठमाडौँ".to_string()),
            ("nepal".to_string(), "नेपाल्".to_string()),
        ];
        export_user_tsv_to(&file, &entries).unwrap();
        let imported = import_user_tsv_from(&file).unwrap();
        assert_eq!(imported.skipped_lines, 0);
        assert_eq!(
            imported.imported,
            vec![
                ("kathmandu".to_string(), "काठमाडौँ".to_string()),
                ("nepal".to_string(), "नेपाल्".to_string()),
            ]
        );

        // No temporary files left behind in the directory
        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, vec!["export.tsv".to_string()]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_user_if_changed_tracks_metadata_and_handles_external_edits_and_deletion() {
        let dir = std::env::temp_dir().join(format!("tlm-common-reload-{}", std::process::id()));
        let file = dir.join("learned.tsv");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let (mut user, mut stamp) = load_user_normalized_from(&file);
        assert!(user.is_empty());
        assert!(stamp.is_none());
        assert!(!reload_user_if_changed(&file, &mut stamp, &mut user));

        // External creation
        fs::write(&file, "Nepal\tनेपाल\nkam\tकाम\n").unwrap();
        assert!(reload_user_if_changed(&file, &mut stamp, &mut user));
        assert!(stamp.is_some());
        assert_eq!(
            user,
            vec![
                ("nepal".to_string(), "नेपाल".to_string()),
                ("kam".to_string(), "काम".to_string()),
            ]
        );

        // Unchanged file is a no-op
        assert!(!reload_user_if_changed(&file, &mut stamp, &mut user));

        // External edit with duplicate key & new entry
        fs::write(&file, "nepal\tनेपाल\nKAM\tकम\npokhara\tपोखरा\n").unwrap();
        assert!(reload_user_if_changed(&file, &mut stamp, &mut user));
        assert_eq!(
            user,
            vec![
                ("nepal".to_string(), "नेपाल".to_string()),
                ("kam".to_string(), "कम".to_string()),
                ("pokhara".to_string(), "पोखरा".to_string()),
            ]
        );

        // External deletion
        fs::remove_file(&file).unwrap();
        assert!(reload_user_if_changed(&file, &mut stamp, &mut user));
        assert!(user.is_empty());
        assert!(stamp.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_and_save_preserves_external_edits_and_applies_mutations() {
        let dir = std::env::temp_dir().join(format!("tlm-common-merge-{}", std::process::id()));
        let file = dir.join("learned.tsv");
        let _ = fs::remove_dir_all(&dir);

        save_user_atomic_to(&file, &[("nepal".to_string(), "नेपाल".to_string())]).unwrap();
        let (mut user, mut stamp) = load_user_normalized_from(&file);

        // External editor appends "pokhara" and updates "nepal"
        fs::write(&file, "nepal\tनेपाल्\npokhara\tपोखरा\n").unwrap();

        // In-memory candidate pick adds "kathmandu" without clobbering external edits
        merge_and_save_user_to(
            &file,
            &mut stamp,
            &mut user,
            &[UserDictMutation::Upsert {
                roman: "Kathmandu".into(),
                word: "काठमाडौँ".into(),
            }],
        )
        .unwrap();

        assert_eq!(
            user,
            vec![
                ("nepal".to_string(), "नेपाल्".to_string()),
                ("pokhara".to_string(), "पोखरा".to_string()),
                ("kathmandu".to_string(), "काठमाडौँ".to_string()),
            ]
        );
        assert_eq!(load_user_normalized_from(&file).0, user);

        // External editor adds "lalitpur", while we rename "pokhara" -> "pkr"
        fs::write(
            &file,
            "nepal\tनेपाल्\npokhara\tपोखरा\nkathmandu\tकाठमाडौँ\nlalitpur\tललितपुर\n",
        )
        .unwrap();
        merge_and_save_user_to(
            &file,
            &mut stamp,
            &mut user,
            &[UserDictMutation::Rename {
                old_roman: "pokhara".into(),
                new_roman: "pkr".into(),
                word: "पोखरा".into(),
            }],
        )
        .unwrap();
        assert_eq!(
            user,
            vec![
                ("nepal".to_string(), "नेपाल्".to_string()),
                ("kathmandu".to_string(), "काठमाडौँ".to_string()),
                ("lalitpur".to_string(), "ललितपुर".to_string()),
                ("pkr".to_string(), "पोखरा".to_string()),
            ]
        );

        // Clear empties disk even if external edits existed
        fs::write(&file, "extra\tअतिरिक्त\n").unwrap();
        merge_and_save_user_to(&file, &mut stamp, &mut user, &[UserDictMutation::Clear]).unwrap();
        assert!(user.is_empty());
        assert!(load_user_normalized_from(&file).0.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
