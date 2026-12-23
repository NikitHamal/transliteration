//! Non-focus-stealing native OS notifications with per-failure rate limiting.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const APP_NAME: &str = "TransliterationLM";

/// Rate-limiting guards so each failure category notifies once per failure state.
pub struct ErrorGate {
    missing_model: AtomicBool,
    model_load: AtomicBool,
    injector: AtomicBool,
    listener: AtomicBool,
}

impl ErrorGate {
    pub const fn new() -> Self {
        Self {
            missing_model: AtomicBool::new(false),
            model_load: AtomicBool::new(false),
            injector: AtomicBool::new(false),
            listener: AtomicBool::new(false),
        }
    }

    pub fn notify_missing_model(&self) {
        if !self.missing_model.swap(true, Ordering::SeqCst) {
            post_async(
                "TransliterationLM: Model files not found",
                "Could not locate s2s.tlmw. Reinstall TransliterationLM or set the TLM_DATA environment variable to your data folder.",
            );
        }
    }

    pub fn notify_model_load(&self, err: &str) {
        if !self.model_load.swap(true, Ordering::SeqCst) {
            post_async(
                "TransliterationLM: Cannot load model",
                &format!("Failed to load model files ({err}). Try reinstalling TransliterationLM or checking TLM_DATA."),
            );
        }
    }

    pub fn clear_model_load(&self) {
        self.model_load.store(false, Ordering::SeqCst);
    }

    pub fn notify_injector(&self) {
        if !self.injector.swap(true, Ordering::SeqCst) {
            post_async("TransliterationLM: Input injection unavailable", injector_help());
        }
    }

    pub fn notify_listener(&self, err: &str) {
        if !self.listener.swap(true, Ordering::SeqCst) {
            post_async("TransliterationLM: Keyboard listener unavailable", &listener_help(err));
        }
    }
}

pub fn notify_duplicate_instance() {
    post_sync(
        "TransliterationLM is already running",
        "Another copy of TransliterationLM is already active in your system tray.",
    );
}

pub fn notify_tool_empty(tool: &str) {
    let body = match tool {
        "preeti2uni" => "No text selected. Highlight Preeti text first, then press the shortcut.",
        "uni2preeti" => "No text selected. Highlight Unicode text first, then press the shortcut.",
        _ => "No text selected. Highlight Devanagari text first, then press the shortcut.",
    };
    post_async(&format!("TransliterationLM: {}", tool_label(tool)), body);
}

pub fn notify_tool_no_change(tool: &str) {
    post_async(
        &format!("TransliterationLM: {}", tool_label(tool)),
        "No changes were needed for the selected text.",
    );
}

pub fn notify_tool_clipboard_error() {
    post_async(
        "TransliterationLM: Clipboard unavailable",
        "Could not access the system clipboard to run the writing tool.",
    );
}

pub fn notify_error(title: &str, body: &str) {
    post_async(title, body);
}

fn tool_label(tool: &str) -> &'static str {
    match tool {
        "fix" => "Fix Spelling & Spacing",
        "formal" => "Make Formal",
        "summary" => "Summarize",
        "preeti2uni" => "Preeti to Unicode",
        "uni2preeti" => "Unicode to Preeti",
        _ => "Writing Tool",
    }
}

fn injector_help() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cannot type Devanagari output. Allow TransliterationLM in System Settings > Privacy & Security > Accessibility, then restart."
    } else if cfg!(target_os = "linux") {
        "Cannot create the X11 input injector. Make sure you are running an X11 or XWayland session with libxdo installed."
    } else {
        "Cannot initialize input injection. Try restarting TransliterationLM."
    }
}

fn listener_help(err: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Cannot listen for keys ({err}). Allow TransliterationLM in System Settings > Privacy & Security > Accessibility and Input Monitoring, then restart.")
    } else if cfg!(target_os = "linux") {
        format!("Cannot listen for keys ({err}). TransliterationLM requires an X11 or XWayland session; pure Wayland blocks global key events.")
    } else {
        format!("Cannot listen for keys ({err}). Try restarting TransliterationLM.")
    }
}

fn send_now(title: &str, body: &str) {
    eprintln!("tlm-desktop: {title} — {body}");
    // Allow tests or headless environments to disable D-Bus/OS calls cleanly.
    if std::env::var_os("TLM_NO_NOTIFY").is_some() {
        return;
    }
    let mut n = notify_rust::Notification::new();
    n.appname(APP_NAME).summary(title).body(body);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        n.timeout(notify_rust::Timeout::Milliseconds(5000));
    }
    let _ = n.show();
}

/// Sends a notification on a detached thread so the caller never blocks on the OS notification daemon.
pub fn post_async(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    let _ = std::thread::Builder::new()
        .name("tlm-notify".into())
        .spawn(move || send_now(&title, &body));
}

/// Sends a notification before exiting (bounded wait so a missing daemon never hangs exit).
pub fn post_sync(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("tlm-notify-sync".into())
        .spawn(move || {
            send_now(&title, &body);
            let _ = tx.send(());
        });
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_gate_notifies_once_per_failure_state() {
        std::env::set_var("TLM_NO_NOTIFY", "1");
        let gate = ErrorGate::new();

        assert!(!gate.missing_model.load(Ordering::SeqCst));
        gate.notify_missing_model();
        assert!(gate.missing_model.load(Ordering::SeqCst));
        // Second call is rate-limited (flag stays true)
        gate.notify_missing_model();
        assert!(gate.missing_model.load(Ordering::SeqCst));

        gate.notify_model_load("corrupt file");
        assert!(gate.model_load.load(Ordering::SeqCst));
        gate.clear_model_load();
        assert!(!gate.model_load.load(Ordering::SeqCst));

        gate.notify_injector();
        assert!(gate.injector.load(Ordering::SeqCst));

        gate.notify_listener("EventLoopError");
        assert!(gate.listener.load(Ordering::SeqCst));
    }
}
