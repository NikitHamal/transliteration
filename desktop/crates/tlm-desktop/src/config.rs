use std::fs;
use std::path::PathBuf;

pub struct Config {
    pub enabled: bool,
    pub danda: bool,
    /// Seconds without typing before the model is released from memory.
    pub idle_secs: u64,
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
    let mut c = Config { enabled: true, danda: true, idle_secs: 30 };
    if let Ok(text) = fs::read_to_string(path()) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let on = matches!(v.trim(), "1" | "true" | "on" | "yes");
                match k.trim() {
                    "enabled" => c.enabled = on,
                    "danda" => c.danda = on,
                    "idle_secs" => c.idle_secs = v.trim().parse().unwrap_or(30).clamp(5, 3600),
                    _ => {}
                }
            }
        }
    }
    c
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
