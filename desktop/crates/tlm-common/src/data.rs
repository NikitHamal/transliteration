//! Finds the model files (`lex_ne.tsv`, `direct_ne.tsv`, `model.meta`, `s2s.tlmw`).
//! They are read into memory on demand and released when typing stops, which keeps the idle footprint small.

use std::path::{Path, PathBuf};

/// Returns candidate directories to probe for `s2s.tlmw`, in priority order.
pub fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("TLM_DATA") {
        v.push(PathBuf::from(d));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("data"));
            v.push(dir.join("../share/tlm"));
            v.push(dir.join("../Resources/data"));
        }
    }
    v.push(PathBuf::from("/usr/share/tlm"));
    v.push(PathBuf::from("/usr/local/share/tlm"));
    v.push(PathBuf::from("/Library/Application Support/TransliterationLM"));
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        v.push(h.join(".local/share/tlm"));
        v.push(h.join("Library/Application Support/TransliterationLM"));
    }
    for var in ["ProgramFiles", "LOCALAPPDATA"] {
        if let Some(p) = std::env::var_os(var) {
            v.push(PathBuf::from(p).join("TransliterationLM").join("data"));
        }
    }
    v
}

/// Returns the first candidate directory containing `s2s.tlmw`.
pub fn find() -> Option<PathBuf> {
    candidates()
        .into_iter()
        .find(|d: &PathBuf| Path::new(&d.join("s2s.tlmw")).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, val: &Path) -> Self {
            let prev = std::env::var_os(key);
            std::env::set_var(key, val);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn find_prefers_tlm_data_when_model_file_exists() {
        let _lock = ENV_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("tlm-common-data-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("s2s.tlmw"), b"stub").unwrap();

        let _guard = EnvVarGuard::set("TLM_DATA", &dir);
        assert_eq!(candidates().first(), Some(&dir));
        assert_eq!(find(), Some(dir.clone()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_skips_tlm_data_without_s2s_file() {
        let _lock = ENV_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("tlm-common-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let _guard = EnvVarGuard::set("TLM_DATA", &dir);
        assert_eq!(candidates().first(), Some(&dir));
        assert_ne!(find(), Some(dir.clone()));

        let _ = fs::remove_dir_all(&dir);
    }
}
