//! Non-focus-stealing native OS notifications with per-failure rate limiting.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const APP_NAME: &str = "Nepali Typing";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    MacOs,
    Linux,
    Other,
}

const fn current_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::MacOs
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Other
    }
}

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
            let (title, body) = missing_model_message();
            post_async_with_detail(
                title,
                body,
                Some("missing language data (s2s.tlmw not found in standard paths or TLM_DATA)"),
            );
        }
    }

    pub fn clear_missing_model(&self) {
        self.missing_model.store(false, Ordering::SeqCst);
    }

    pub fn notify_model_load(&self, err: &str) {
        if !self.model_load.swap(true, Ordering::SeqCst) {
            let (title, body) = model_load_message();
            post_async_with_detail(title, body, Some(err));
        }
    }

    pub fn clear_model_load(&self) {
        self.model_load.store(false, Ordering::SeqCst);
    }

    pub fn notify_injector(&self, err: &str) {
        if !self.injector.swap(true, Ordering::SeqCst) {
            let (title, body) = injector_message_for(current_platform());
            post_async_with_detail(title, body, Some(err));
        }
    }

    pub fn clear_injector(&self) {
        self.injector.store(false, Ordering::SeqCst);
    }

    pub fn notify_listener(&self, err: &str) {
        if !self.listener.swap(true, Ordering::SeqCst) {
            let (title, body) = listener_message_for(current_platform());
            post_async_with_detail(title, body, Some(err));
        }
    }

    pub fn clear_listener(&self) {
        self.listener.store(false, Ordering::SeqCst);
    }
}

fn missing_model_message() -> (&'static str, &'static str) {
    (
        "Language data missing",
        "Nepali language files could not be found. Reinstall the app or restore the language data folder, then click Retry Setup in the menu.",
    )
}

fn model_load_message() -> (&'static str, &'static str) {
    (
        "Could not load language data",
        "The Nepali language files could not be loaded. Reinstall the app or restore the language data folder, then click Retry Setup in the menu.",
    )
}

fn injector_message_for(platform: Platform) -> (&'static str, &'static str) {
    match platform {
        Platform::MacOs => (
            "Accessibility permission needed",
            "Allow Nepali Typing in System Settings > Privacy & Security > Accessibility. Typing starts automatically once permission is enabled.",
        ),
        Platform::Linux => (
            "Cannot type Nepali text",
            "Could not connect to the desktop input service. Use the native Nepali Input Source in your system Keyboard or Input Sources settings instead.",
        ),
        Platform::Other => (
            "Cannot type Nepali text",
            "Could not start typing input. Click Retry Setup in the menu or restart the app.",
        ),
    }
}

fn listener_message_for(platform: Platform) -> (&'static str, &'static str) {
    match platform {
        Platform::MacOs => (
            "Keyboard permission needed",
            "Allow Nepali Typing in System Settings > Privacy & Security > Accessibility and Input Monitoring. Typing starts automatically once permission is enabled.",
        ),
        Platform::Linux => (
            "Cannot listen for shortcuts",
            "Global keyboard shortcuts are unavailable in this session. Use the native Nepali Input Source in your system Keyboard or Input Sources settings instead.",
        ),
        Platform::Other => (
            "Cannot listen for shortcuts",
            "Could not listen for global keyboard shortcuts. Click Retry Setup in the menu or restart the app.",
        ),
    }
}

fn duplicate_instance_message() -> (&'static str, &'static str) {
    (
        "Nepali Typing is already running",
        "Another copy is already active in your menu bar or system tray.",
    )
}

fn tool_empty_message(tool: &str) -> (String, &'static str) {
    let body = match tool {
        "preeti2uni" => "No text selected. Highlight Preeti text first, then press the shortcut.",
        "uni2preeti" => "No text selected. Highlight Unicode text first, then press the shortcut.",
        _ => "No text selected. Highlight Nepali text first, then press the shortcut.",
    };
    (format!("Nepali Typing: {}", tool_label(tool)), body)
}

fn tool_no_change_message(tool: &str) -> (String, &'static str) {
    (
        format!("Nepali Typing: {}", tool_label(tool)),
        "No changes were needed for the selected text.",
    )
}

fn tool_clipboard_error_message() -> (&'static str, &'static str) {
    (
        "Clipboard unavailable",
        "Could not access the clipboard to run the writing tool.",
    )
}

fn autostart_error_message() -> (&'static str, &'static str) {
    (
        "Could not update Start at Login",
        "Unable to change the login startup setting. Check your system permissions and try again.",
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_wayland_message() -> (&'static str, &'static str) {
    (
        "Use native Nepali Input Source",
        "Nepali typing works natively on this desktop. Add Nepali in your system Input Sources or Keyboard settings to start typing.",
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_ibus_active_message() -> (&'static str, &'static str) {
    (
        "Native Nepali Input Source is active",
        "The native Nepali Input Source is already running. Typing conversion in this tray app is paused to avoid duplicate typing.",
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn notify_linux_use_native_input_source(wayland: bool, sync: bool) {
    let (title, body) = if wayland {
        linux_wayland_message()
    } else {
        linux_ibus_active_message()
    };
    if sync {
        post_sync(title, body);
    } else {
        post_async(title, body);
    }
}

pub fn notify_duplicate_instance() {
    let (title, body) = duplicate_instance_message();
    post_sync(title, body);
}

pub fn notify_tool_empty(tool: &str) {
    let (title, body) = tool_empty_message(tool);
    post_async(&title, body);
}

pub fn notify_tool_no_change(tool: &str) {
    let (title, body) = tool_no_change_message(tool);
    post_async(&title, body);
}

pub fn notify_tool_clipboard_error() {
    let (title, body) = tool_clipboard_error_message();
    post_async(title, body);
}

pub fn notify_autostart_error(err: &str) {
    let (title, body) = autostart_error_message();
    post_async_with_detail(title, body, Some(err));
}

fn tool_label(tool: &str) -> &'static str {
    match tool {
        "fix" => "Fix Spelling & Spacing",
        "preeti2uni" => "Preeti to Unicode",
        "uni2preeti" => "Unicode to Preeti",
        _ => "Writing Tool",
    }
}

fn send_now(title: &str, body: &str, detail: Option<&str>) {
    match detail {
        Some(d) if !d.is_empty() => eprintln!("tlm-desktop: {title} — {body} (details: {d})"),
        _ => eprintln!("tlm-desktop: {title} — {body}"),
    }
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
    post_async_with_detail(title, body, None);
}

fn post_async_with_detail(title: &str, body: &str, detail: Option<&str>) {
    let title = title.to_string();
    let body = body.to_string();
    let detail = detail.map(str::to_string);
    let _ = std::thread::Builder::new()
        .name("tlm-notify".into())
        .spawn(move || send_now(&title, &body, detail.as_deref()));
}

/// Sends a notification before exiting (bounded wait so a missing daemon never hangs exit).
pub fn post_sync(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("tlm-notify-sync".into())
        .spawn(move || {
            send_now(&title, &body, None);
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
        gate.clear_missing_model();
        assert!(!gate.missing_model.load(Ordering::SeqCst));

        gate.notify_model_load("corrupt file");
        assert!(gate.model_load.load(Ordering::SeqCst));
        gate.clear_model_load();
        assert!(!gate.model_load.load(Ordering::SeqCst));

        gate.notify_injector("NewConError::EstablishCon");
        assert!(gate.injector.load(Ordering::SeqCst));
        gate.clear_injector();
        assert!(!gate.injector.load(Ordering::SeqCst));

        gate.notify_listener("ListenError::EventTapError");
        assert!(gate.listener.load(Ordering::SeqCst));
        gate.clear_listener();
        assert!(!gate.listener.load(Ordering::SeqCst));
    }

    #[test]
    fn plain_language_notifications_omit_internal_jargon_and_debug_braces() {
        let mut all_messages: Vec<(String, String)> = vec![
            (missing_model_message().0.into(), missing_model_message().1.into()),
            (model_load_message().0.into(), model_load_message().1.into()),
            (duplicate_instance_message().0.into(), duplicate_instance_message().1.into()),
            (tool_clipboard_error_message().0.into(), tool_clipboard_error_message().1.into()),
            (autostart_error_message().0.into(), autostart_error_message().1.into()),
            (linux_wayland_message().0.into(), linux_wayland_message().1.into()),
            (linux_ibus_active_message().0.into(), linux_ibus_active_message().1.into()),
        ];
        for tool in ["fix", "formal", "summary", "other"] {
            let (t, b) = tool_empty_message(tool);
            all_messages.push((t, b.into()));
            let (t, b) = tool_no_change_message(tool);
            all_messages.push((t, b.into()));
        }
        for platform in [Platform::MacOs, Platform::Linux, Platform::Other] {
            let (t, b) = injector_message_for(platform);
            all_messages.push((t.into(), b.into()));
            let (t, b) = listener_message_for(platform);
            all_messages.push((t.into(), b.into()));
        }

        let forbidden = [
            "TransliterationLM",
            "s2s.tlmw",
            "TLM_DATA",
            "libxdo",
            "tlm-ibus",
            "tlm-desktop",
            "X11",
            "XWayland",
            "{",
            "}",
        ];
        for (title, body) in &all_messages {
            for term in forbidden {
                assert!(
                    !title.contains(term) && !body.contains(term),
                    "notification contained forbidden term {term:?}: title={title:?}, body={body:?}"
                );
            }
        }
        assert!(!APP_NAME.contains("TransliterationLM"));
    }

    #[test]
    fn macos_permission_notifications_mention_automatic_start() {
        let (inj_title, inj_body) = injector_message_for(Platform::MacOs);
        assert!(inj_title.contains("Accessibility"));
        assert!(
            inj_body.contains("automatically"),
            "expected macOS injector notification to state typing starts automatically: {inj_body:?}"
        );
        assert!(
            !inj_body.contains("Retry Setup"),
            "macOS injector notification should not require manual Retry Setup: {inj_body:?}"
        );

        let (lst_title, lst_body) = listener_message_for(Platform::MacOs);
        assert!(lst_title.contains("Keyboard permission"));
        assert!(
            lst_body.contains("automatically"),
            "expected macOS listener notification to state typing starts automatically: {lst_body:?}"
        );
        assert!(
            !lst_body.contains("Retry Setup"),
            "macOS listener notification should not require manual Retry Setup: {lst_body:?}"
        );
    }
}
