//! Start at login, using each platform's own mechanism and nothing but the standard library.

use std::path::PathBuf;
use std::process::Command;

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn entry() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("autostart").join("tlm-desktop.desktop"))
}

#[cfg(target_os = "macos")]
fn entry() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/LaunchAgents/np.nikithamal.tlm.plist"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[allow(dead_code)]
fn entry() -> Option<PathBuf> {
    None
}

pub fn install() -> Result<String, String> {
    let exe = exe()?;
    #[cfg(target_os = "windows")]
    {
        let ok = Command::new("reg")
            .args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "TransliterationLM", "/t", "REG_SZ", "/d"])
            .arg(format!("\"{}\"", exe.display()))
            .arg("/f")
            .status()
            .map_err(|e| e.to_string())?
            .success();
        return if ok { Ok("added to the Run key".into()) } else { Err("reg add failed".into()) };
    }
    #[cfg(not(target_os = "windows"))]
    {
        let path = entry().ok_or("cannot find the home directory")?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let text = if cfg!(target_os = "macos") {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>np.nikithamal.tlm</string>\n<key>ProgramArguments</key><array><string>{}</string></array>\n<key>RunAtLoad</key><true/>\n<key>KeepAlive</key><false/>\n</dict></plist>\n",
                exe.display()
            )
        } else {
            format!("[Desktop Entry]\nType=Application\nName=TransliterationLM\nComment=Roman to Devanagari typing\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n", exe.display())
        };
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        let _ = Command::new("true").status();
        Ok(format!("wrote {}", path.display()))
    }
}

pub fn uninstall() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("reg").args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "TransliterationLM", "/f"]).status();
        return Ok("removed from the Run key".into());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let path = entry().ok_or("cannot find the home directory")?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(format!("removed {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("autostart was not set".into()),
            Err(e) => Err(e.to_string()),
        }
    }
}
