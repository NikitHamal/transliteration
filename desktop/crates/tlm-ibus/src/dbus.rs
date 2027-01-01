//! Linux IBus D-Bus protocol server (`org.freedesktop.IBus.Factory` and `org.freedesktop.IBus.Engine`).
//!
//! Works natively on both pure Wayland (GNOME, KDE, Sway, etc.) and X11 sessions
//! without XWayland or global key hooks.

use crate::config;
use crate::engine::{
    Action, IbusEngineState, PanelProperty, SharedEngine, PAGE_SIZE, PROP_STATE_CHECKED,
    PROP_STATE_UNCHECKED,
};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use zbus::connection::Builder;
use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedObjectPath, OwnedVariant, Structure, Variant};

const BUS_NAME: &str = "org.freedesktop.IBus.TransliterationLM";
const FACTORY_PATH: &str = "/org/freedesktop/IBus/Factory";

/// Discover the IBus D-Bus socket address from `IBUS_ADDRESS` or `~/.config/ibus/bus/`.
pub fn discover_ibus_address() -> Result<String, String> {
    if let Ok(addr) = std::env::var("IBUS_ADDRESS") {
        if !addr.trim().is_empty() {
            return Ok(addr.trim().to_string());
        }
    }
    let bus_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| "cannot locate ~/.config/ibus/bus".to_string())?
        .join("ibus")
        .join("bus");

    let entries = std::fs::read_dir(&bus_dir)
        .map_err(|e| format!("cannot read {}: {e} (is ibus-daemon running?)", bus_dir.display()))?;

    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            files.push((mtime, p));
        }
    }
    // Prefer the most recently modified bus file (matches active Wayland/X11 display)
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, path) in files {
        if let Ok(content) = std::fs::read_to_string(&path) {
            for line in content.lines() {
                if let Some(addr) = line.strip_prefix("IBUS_ADDRESS=") {
                    let trimmed = addr.trim();
                    if !trimmed.is_empty() {
                        return Ok(trimmed.to_string());
                    }
                }
            }
        }
    }
    Err(format!("no IBUS_ADDRESS found in {}", bus_dir.display()))
}

fn empty_attachments() -> HashMap<String, Variant<'static>> {
    HashMap::new()
}

fn make_ibus_attribute(attr_type: u32, value: u32, start: u32, end: u32) -> Variant<'static> {
    let s = Structure::builder()
        .add_field("IBusAttribute")
        .add_field(empty_attachments())
        .add_field(attr_type)
        .add_field(value)
        .add_field(start)
        .add_field(end)
        .build()
        .unwrap();
    Variant::from(s)
}

fn make_ibus_text(text: &str, underline: bool) -> OwnedVariant {
    let mut attrs: Vec<Variant<'static>> = Vec::new();
    if underline && !text.is_empty() {
        // IBUS_ATTR_TYPE_UNDERLINE = 1, IBUS_ATTR_UNDERLINE_SINGLE = 1
        attrs.push(make_ibus_attribute(1, 1, 0, text.chars().count() as u32));
    }
    let attr_list = Variant::from(
        Structure::builder()
            .add_field("IBusAttrList")
            .add_field(empty_attachments())
            .add_field(attrs)
            .build()
            .unwrap(),
    );
    let ibus_text = Variant::from(
        Structure::builder()
            .add_field("IBusText")
            .add_field(empty_attachments())
            .add_field(text.to_string())
            .add_field(attr_list)
            .build()
            .unwrap(),
    );
    OwnedVariant::try_from(ibus_text).expect("valid IBusText variant")
}

fn make_ibus_lookup_table(candidates: &[String], cursor: u32) -> OwnedVariant {
    let cand_vals: Vec<Variant<'static>> = candidates
        .iter()
        .map(|c| Variant::from(make_ibus_text(c, false)))
        .collect();
    let label_vals: Vec<Variant<'static>> = (1..=PAGE_SIZE)
        .map(|i| Variant::from(make_ibus_text(&i.to_string(), false)))
        .collect();

    // IBusLookupTable: (sa{sv}uubbiavav)
    // page_size, cursor_pos, cursor_visible, round, orientation (2 = IBUS_ORIENTATION_SYSTEM), candidates, labels
    let tbl = Variant::from(
        Structure::builder()
            .add_field("IBusLookupTable")
            .add_field(empty_attachments())
            .add_field(PAGE_SIZE as u32)
            .add_field(cursor)
            .add_field(true)
            .add_field(true)
            .add_field(2i32)
            .add_field(cand_vals)
            .add_field(label_vals)
            .build()
            .unwrap(),
    );
    OwnedVariant::try_from(tbl).expect("valid IBusLookupTable variant")
}

fn make_empty_prop_list() -> Variant<'static> {
    let props: Vec<Variant<'static>> = Vec::new();
    Variant::from(
        Structure::builder()
            .add_field("IBusPropList")
            .add_field(empty_attachments())
            .add_field(props)
            .build()
            .unwrap(),
    )
}

fn make_ibus_property(prop: &PanelProperty) -> OwnedVariant {
    let state = if prop.checked {
        PROP_STATE_CHECKED
    } else {
        PROP_STATE_UNCHECKED
    };
    let v = Variant::from(
        Structure::builder()
            .add_field("IBusProperty")
            .add_field(empty_attachments())
            .add_field(prop.key.to_string())
            .add_field(prop.prop_type)
            .add_field(Variant::from(make_ibus_text(prop.label, false)))
            .add_field(String::new())
            .add_field(Variant::from(make_ibus_text(prop.tooltip, false)))
            .add_field(true)
            .add_field(true)
            .add_field(state)
            .add_field(make_empty_prop_list())
            .add_field(Variant::from(make_ibus_text("", false)))
            .build()
            .unwrap(),
    );
    OwnedVariant::try_from(v).expect("valid IBusProperty variant")
}

fn make_ibus_prop_list(props: &[PanelProperty]) -> OwnedVariant {
    let items: Vec<Variant<'static>> = props
        .iter()
        .map(|p| Variant::from(make_ibus_property(p)))
        .collect();
    let v = Variant::from(
        Structure::builder()
            .add_field("IBusPropList")
            .add_field(empty_attachments())
            .add_field(items)
            .build()
            .unwrap(),
    );
    OwnedVariant::try_from(v).expect("valid IBusPropList variant")
}

fn send_desktop_notification(title: String, body: String) {
    if std::env::var_os("TLM_NO_NOTIFY").is_some() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("tlm-ibus-notify".into())
        .spawn(move || {
            zbus::block_on(async move {
                let Ok(conn) = zbus::Connection::session().await else {
                    return;
                };
                let actions: Vec<&str> = Vec::new();
                let hints: HashMap<&str, Variant<'_>> = HashMap::new();
                let _ = conn
                    .call_method(
                        Some("org.freedesktop.Notifications"),
                        "/org/freedesktop/Notifications",
                        Some("org.freedesktop.Notifications"),
                        "Notify",
                        &(
                            "Nepali Typing",
                            0u32,
                            "",
                            title.as_str(),
                            body.as_str(),
                            actions,
                            hints,
                            5000i32,
                        ),
                    )
                    .await;
            });
        });
}

struct OneshotState<T> {
    value: Option<T>,
    waker: Option<Waker>,
    closed: bool,
}

struct OneshotSender<T>(Arc<Mutex<OneshotState<T>>>);
struct OneshotReceiver<T>(Arc<Mutex<OneshotState<T>>>);

fn oneshot<T>() -> (OneshotSender<T>, OneshotReceiver<T>) {
    let shared = Arc::new(Mutex::new(OneshotState {
        value: None,
        waker: None,
        closed: false,
    }));
    (OneshotSender(Arc::clone(&shared)), OneshotReceiver(shared))
}

impl<T> OneshotSender<T> {
    fn send(self, val: T) {
        let waker = {
            let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
            st.value = Some(val);
            st.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }
}

impl<T> Drop for OneshotSender<T> {
    fn drop(&mut self) {
        let waker = {
            let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if st.value.is_none() {
                st.closed = true;
                st.waker.take()
            } else {
                None
            }
        };
        if let Some(w) = waker {
            w.wake();
        }
    }
}

impl<T> Future for OneshotReceiver<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(val) = st.value.take() {
            return Poll::Ready(Some(val));
        }
        if st.closed {
            return Poll::Ready(None);
        }
        st.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

enum ContextRequest {
    ProcessKeyEvent {
        keyval: u32,
        state: u32,
        reply: OneshotSender<(bool, Vec<Action>)>,
    },
    CandidateClicked {
        index: u32,
        reply: OneshotSender<Vec<Action>>,
    },
    CursorUp {
        reply: OneshotSender<Vec<Action>>,
    },
    CursorDown {
        reply: OneshotSender<Vec<Action>>,
    },
    PageUp {
        reply: OneshotSender<Vec<Action>>,
    },
    PageDown {
        reply: OneshotSender<Vec<Action>>,
    },
    Reset {
        reply: OneshotSender<Vec<Action>>,
    },
    SetContentType {
        purpose: u32,
        hints: u32,
        reply: OneshotSender<Vec<Action>>,
    },
    FocusIn {
        reply: OneshotSender<Vec<PanelProperty>>,
    },
    Destroy {
        reply: OneshotSender<Vec<Action>>,
    },
    #[cfg(test)]
    PanelProperties {
        reply: OneshotSender<Vec<PanelProperty>>,
    },
    ActivateProperty {
        prop_name: String,
        prop_state: u32,
        reply: OneshotSender<(Option<PanelProperty>, Vec<Action>)>,
    },
}

struct IbusEngineObject {
    path: OwnedObjectPath,
    tx: Mutex<Option<mpsc::Sender<ContextRequest>>>,
}

impl IbusEngineObject {
    fn spawn(id: u64, shared: Arc<SharedEngine>) -> Result<Self, String> {
        let path = OwnedObjectPath::try_from(format!("/org/freedesktop/IBus/Engine/{id}"))
            .map_err(|e| format!("invalid engine object path: {e}"))?;
        let (tx, rx) = mpsc::channel::<ContextRequest>();
        std::thread::Builder::new()
            .name(format!("tlm-ibus-ctx-{id}"))
            .spawn(move || {
                let mut state = IbusEngineState::new(shared);
                while let Ok(req) = rx.recv() {
                    match req {
                        ContextRequest::ProcessKeyEvent {
                            keyval,
                            state: mods,
                            reply,
                        } => {
                            reply.send(state.process_key_event(keyval, mods));
                        }
                        ContextRequest::CandidateClicked { index, reply } => {
                            reply.send(state.candidate_clicked(index));
                        }
                        ContextRequest::CursorUp { reply } => {
                            reply.send(state.cursor_up());
                        }
                        ContextRequest::CursorDown { reply } => {
                            reply.send(state.cursor_down());
                        }
                        ContextRequest::PageUp { reply } => {
                            reply.send(state.page_up());
                        }
                        ContextRequest::PageDown { reply } => {
                            reply.send(state.page_down());
                        }
                        ContextRequest::Reset { reply } => {
                            reply.send(state.reset());
                        }
                        ContextRequest::SetContentType {
                            purpose,
                            hints,
                            reply,
                        } => {
                            reply.send(state.set_content_type(purpose, hints));
                        }
                        ContextRequest::FocusIn { reply } => {
                            reply.send(state.focus_in());
                        }
                        ContextRequest::Destroy { reply } => {
                            reply.send(state.reset());
                            break;
                        }
                        #[cfg(test)]
                        ContextRequest::PanelProperties { reply } => {
                            reply.send(state.panel_properties());
                        }
                        ContextRequest::ActivateProperty {
                            prop_name,
                            prop_state,
                            reply,
                        } => {
                            reply.send(state.activate_property(&prop_name, prop_state));
                        }
                    }
                }
            })
            .map_err(|e| format!("failed to spawn context worker: {e}"))?;
        Ok(Self {
            path,
            tx: Mutex::new(Some(tx)),
        })
    }

    async fn call<T>(&self, make_req: impl FnOnce(OneshotSender<T>) -> ContextRequest) -> Option<T> {
        let (reply_tx, reply_rx) = oneshot();
        let sent = {
            let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_ref()
                .is_some_and(|tx| tx.send(make_req(reply_tx)).is_ok())
        };
        if !sent {
            return None;
        }
        reply_rx.await
    }

    async fn call_destroy(&self) -> Vec<Action> {
        let (reply_tx, reply_rx) = oneshot();
        let tx = {
            let mut guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        let Some(tx) = tx else {
            return Vec::new();
        };
        if tx.send(ContextRequest::Destroy { reply: reply_tx }).is_err() {
            return Vec::new();
        }
        reply_rx.await.unwrap_or_default()
    }

    async fn emit_actions(&self, emitter: &SignalEmitter<'_>, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::CommitText(text) => {
                    let _ = Self::commit_text(emitter, make_ibus_text(&text, false)).await;
                }
                Action::UpdatePreedit { text, cursor } => {
                    let _ = Self::update_preedit_text(emitter, make_ibus_text(&text, true), cursor, true).await;
                }
                Action::HidePreedit => {
                    let _ = Self::hide_preedit_text(emitter).await;
                }
                Action::UpdateLookupTable { candidates, cursor } => {
                    let _ = Self::update_lookup_table(
                        emitter,
                        make_ibus_lookup_table(&candidates, cursor),
                        true,
                    )
                    .await;
                }
                Action::HideLookupTable => {
                    let _ = Self::hide_lookup_table(emitter).await;
                }
                Action::Notify { title, body } => {
                    send_desktop_notification(title, body);
                }
            }
        }
    }

    async fn emit_register_properties(&self, emitter: &SignalEmitter<'_>) {
        if let Some(props) = self
            .call(|reply| ContextRequest::FocusIn { reply })
            .await
        {
            let _ = Self::register_properties(emitter, make_ibus_prop_list(&props)).await;
        }
    }
}

#[interface(name = "org.freedesktop.IBus.Engine")]
impl IbusEngineObject {
    async fn process_key_event(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        keyval: u32,
        _keycode: u32,
        state: u32,
    ) -> bool {
        let (handled, actions) = self
            .call(|reply| ContextRequest::ProcessKeyEvent {
                keyval,
                state,
                reply,
            })
            .await
            .unwrap_or((false, Vec::new()));
        self.emit_actions(&emitter, actions).await;
        handled
    }

    async fn candidate_clicked(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        index: u32,
        _button: u32,
        _state: u32,
    ) {
        let actions = self
            .call(|reply| ContextRequest::CandidateClicked { index, reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn cursor_up(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::CursorUp { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn cursor_down(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::CursorDown { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn page_up(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::PageUp { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn page_down(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::PageDown { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn focus_in(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.emit_register_properties(&emitter).await;
    }

    async fn focus_out(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::Reset { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn reset(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::Reset { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn enable(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.emit_register_properties(&emitter).await;
    }

    async fn disable(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let actions = self
            .call(|reply| ContextRequest::Reset { reply })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn property_activate(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        prop_name: &str,
        prop_state: u32,
    ) {
        let prop_name = prop_name.to_string();
        let (updated, actions) = self
            .call(|reply| ContextRequest::ActivateProperty {
                prop_name,
                prop_state,
                reply,
            })
            .await
            .unwrap_or((None, Vec::new()));
        if let Some(prop) = updated {
            let _ = Self::update_property(&emitter, make_ibus_property(&prop)).await;
        }
        self.emit_actions(&emitter, actions).await;
    }

    async fn set_cursor_location(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    async fn set_capabilities(&self, _cap: u32) {}

    async fn set_content_type(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        purpose: u32,
        hints: u32,
    ) {
        let actions = self
            .call(|reply| ContextRequest::SetContentType {
                purpose,
                hints,
                reply,
            })
            .await
            .unwrap_or_default();
        self.emit_actions(&emitter, actions).await;
    }

    async fn destroy(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) {
        let actions = self.call_destroy().await;
        self.emit_actions(&emitter, actions).await;
        let _ = server.remove::<Self, _>(&self.path).await;
    }

    #[zbus(signal)]
    async fn commit_text(emitter: &SignalEmitter<'_>, text: OwnedVariant) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_preedit_text(
        emitter: &SignalEmitter<'_>,
        text: OwnedVariant,
        cursor_pos: u32,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn hide_preedit_text(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_lookup_table(
        emitter: &SignalEmitter<'_>,
        table: OwnedVariant,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn hide_lookup_table(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn register_properties(
        emitter: &SignalEmitter<'_>,
        props: OwnedVariant,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_property(emitter: &SignalEmitter<'_>, prop: OwnedVariant) -> zbus::Result<()>;
}

#[derive(Clone, Default)]
struct ShutdownSignal {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl ShutdownSignal {
    fn trigger(&self) {
        let (lock, cv) = &*self.inner;
        let mut stop = lock.lock().unwrap_or_else(|e| e.into_inner());
        *stop = true;
        cv.notify_all();
    }

    fn is_triggered(&self) -> bool {
        let (lock, _) = &*self.inner;
        *lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait_timeout(&self, timeout: Duration) -> bool {
        let (lock, cv) = &*self.inner;
        let stop = lock.lock().unwrap_or_else(|e| e.into_inner());
        if *stop {
            return true;
        }
        let (stop, _) = cv
            .wait_timeout(stop, timeout)
            .unwrap_or_else(|e| e.into_inner());
        *stop
    }
}

struct IbusFactory {
    next_id: AtomicU64,
    shared_engine: Arc<SharedEngine>,
    shutdown: ShutdownSignal,
}

#[interface(name = "org.freedesktop.IBus.Factory")]
impl IbusFactory {
    async fn create_engine(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        _engine_name: &str,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let obj = IbusEngineObject::spawn(id, Arc::clone(&self.shared_engine))
            .map_err(zbus::fdo::Error::Failed)?;
        let path = obj.path.clone();
        server
            .at(&path, obj)
            .await
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(path)
    }

    async fn destroy(&self) {
        self.shutdown.trigger();
    }
}

fn run_daemon_loop(
    conn: zbus::Connection,
    shared_engine: Arc<SharedEngine>,
    shutdown: ShutdownSignal,
    idle_interval: Duration,
) {
    let conn_watch = conn.clone();
    let shutdown_watch = shutdown.clone();
    let watcher = std::thread::Builder::new()
        .name("tlm-ibus-dbus-watch".into())
        .spawn(move || {
            zbus::block_on(async move {
                conn_watch.closed().await;
            });
            shutdown_watch.trigger();
        })
        .ok();

    // Periodic idle memory reclamation loop while zbus handles D-Bus calls on its internal executor.
    // Exits promptly when IbusFactory::destroy is called or the IBus D-Bus socket closes.
    while !shutdown.is_triggered() && !conn.is_closed() {
        if shutdown.wait_timeout(idle_interval) {
            break;
        }
        if conn.is_closed() {
            break;
        }
        shared_engine.reclaim_if_idle();
    }

    if !conn.is_closed() {
        // Give any in-flight Destroy reply a brief moment to flush before closing the socket.
        std::thread::sleep(Duration::from_millis(10));
        let _ = zbus::block_on(conn.close());
    } else {
        drop(conn);
    }

    if let Some(handle) = watcher {
        let _ = handle.join();
    }
    shared_engine.flush_persistence();
}

pub fn run_ibus_daemon() -> Result<(), String> {
    let addr = discover_ibus_address()?;
    let cfg = config::load();
    let dir = tlm_common::data::find();
    if dir.is_none() {
        eprintln!("tlm-ibus: warning: model data directory not found (set TLM_DATA or install to /usr/share/tlm)");
    }

    let shared_engine = Arc::new(SharedEngine::new(
        dir,
        tlm_common::config::config_path(),
        tlm_common::config::learned_path(),
        cfg,
    ));

    let shutdown = ShutdownSignal::default();
    let factory = IbusFactory {
        next_id: AtomicU64::new(1),
        shared_engine: Arc::clone(&shared_engine),
        shutdown: shutdown.clone(),
    };

    let conn = zbus::block_on(async {
        Builder::address(addr.as_str())
            .name(BUS_NAME)
            .serve_at(FACTORY_PATH, factory)
            .build()
            .await
            .map_err(|e| format!("cannot connect to IBus daemon at '{addr}': {e}"))
    })?;

    run_daemon_loop(conn, shared_engine, shutdown, Duration::from_secs(5));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        PROP_CLEAR_LEARNED, PROP_DANDA, PROP_PREETI, PROP_TYPE_NORMAL, PROP_TYPE_TOGGLE,
    };

    #[test]
    fn ibus_property_and_prop_list_variants_serialize_cleanly() {
        let props = vec![
            PanelProperty {
                key: PROP_PREETI,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Preeti Output",
                tooltip: "Output Nepali text in Preeti encoding instead of Unicode",
                checked: true,
            },
            PanelProperty {
                key: PROP_DANDA,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Convert '.' to Danda (।)",
                tooltip: "Convert period to Nepali danda after Devanagari words",
                checked: false,
            },
            PanelProperty {
                key: PROP_CLEAR_LEARNED,
                prop_type: PROP_TYPE_NORMAL,
                label: "Clear Learned Words",
                tooltip: "Forget all learned Nepali word choices",
                checked: false,
            },
        ];
        let _toggle_variant = make_ibus_property(&props[0]);
        let _normal_variant = make_ibus_property(&props[2]);
        let _list_variant = make_ibus_prop_list(&props);
    }

    #[test]
    fn engine_object_preserves_per_context_order_and_isolates_contexts() {
        let dir = std::env::temp_dir();
        let cp = dir.join(format!("tlm-ibus-dbus-order-{}.cfg", std::process::id()));
        let lp = dir.join(format!("tlm-ibus-dbus-order-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let shared = Arc::new(SharedEngine::new(None, cp.clone(), lp.clone(), config::Config::default()));
        let ctx1 = IbusEngineObject::spawn(1, Arc::clone(&shared)).unwrap();
        let ctx2 = IbusEngineObject::spawn(2, Arc::clone(&shared)).unwrap();

        zbus::block_on(async {
            // Sequential keystrokes on ctx1 must execute strictly in FIFO order
            let mut preedits = Vec::new();
            for ch in "abc".chars() {
                let (handled, actions) = ctx1
                    .call(|reply| ContextRequest::ProcessKeyEvent {
                        keyval: ch as u32,
                        state: 0,
                        reply,
                    })
                    .await
                    .unwrap();
                assert!(handled);
                for a in actions {
                    if let Action::UpdatePreedit { text, .. } = a {
                        preedits.push(text);
                    }
                }
            }
            assert_eq!(preedits, vec!["a", "ab", "abc"]);

            // ctx2 can independently query and toggle panel properties
            let props = ctx2
                .call(|reply| ContextRequest::PanelProperties { reply })
                .await
                .unwrap();
            assert_eq!(props.len(), 7);

            let destroy_actions = ctx1.call_destroy().await;
            assert!(destroy_actions.contains(&Action::HidePreedit));

            // Subsequent calls after destroy safely return None without hanging
            let after_destroy = ctx1
                .call(|reply| ContextRequest::PanelProperties { reply })
                .await;
            assert!(after_destroy.is_none());
        });

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    struct PrivateDbusDaemon {
        child: std::process::Child,
        address: String,
    }

    impl PrivateDbusDaemon {
        fn start() -> Self {
            use std::io::{BufRead, BufReader};
            use std::process::{Command, Stdio};

            let mut child = Command::new("dbus-daemon")
                .args(["--session", "--print-address=1", "--nofork"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("dbus-daemon must be available for D-Bus lifecycle tests");
            let stdout = child.stdout.take().expect("piped stdout");
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .expect("read dbus-daemon address");
            let address = line.trim().to_string();
            assert!(!address.is_empty(), "dbus-daemon returned empty address");
            Self { child, address }
        }

        fn kill_now(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Drop for PrivateDbusDaemon {
        fn drop(&mut self) {
            self.kill_now();
        }
    }

    #[test]
    fn ibus_engine_destroy_removes_object_from_object_server_and_supports_set_content_type() {
        use crate::engine::{INPUT_HINT_NONE, INPUT_PURPOSE_FREE_FORM, INPUT_PURPOSE_PASSWORD};

        let daemon = PrivateDbusDaemon::start();
        let dir = std::env::temp_dir();
        let cp = dir.join(format!("tlm-ibus-dbus-rm-{}.cfg", std::process::id()));
        let lp = dir.join(format!("tlm-ibus-dbus-rm-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let shared = Arc::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            config::Config::default(),
        ));
        let shutdown = ShutdownSignal::default();
        let factory = IbusFactory {
            next_id: AtomicU64::new(1),
            shared_engine: Arc::clone(&shared),
            shutdown,
        };

        zbus::block_on(async {
            let server_conn = Builder::address(daemon.address.as_str())
                .name(BUS_NAME)
                .serve_at(FACTORY_PATH, factory)
                .build()
                .await
                .expect("server connect");

            let client_conn = Builder::address(daemon.address.as_str())
                .build()
                .await
                .expect("client connect");

            // Create engine via D-Bus factory
            let reply = client_conn
                .call_method(
                    Some(BUS_NAME),
                    FACTORY_PATH,
                    Some("org.freedesktop.IBus.Factory"),
                    "CreateEngine",
                    &("tlm-nepali",),
                )
                .await
                .expect("CreateEngine should succeed");
            let engine_path: OwnedObjectPath = reply.body().deserialize().expect("engine path");
            assert_eq!(engine_path.as_str(), "/org/freedesktop/IBus/Engine/1");

            // Confirm SetContentType(PASSWORD) bypasses key events over D-Bus
            client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "SetContentType",
                    &(INPUT_PURPOSE_PASSWORD, INPUT_HINT_NONE),
                )
                .await
                .expect("SetContentType(PASSWORD) should succeed");
            let handled_pw: bool = client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "ProcessKeyEvent",
                    &('a' as u32, 0u32, 0u32),
                )
                .await
                .expect("ProcessKeyEvent in password mode")
                .body()
                .deserialize()
                .unwrap();
            assert!(!handled_pw, "password content type must bypass transliteration");

            // Restoring FREE_FORM resumes handling
            client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "SetContentType",
                    &(INPUT_PURPOSE_FREE_FORM, INPUT_HINT_NONE),
                )
                .await
                .expect("SetContentType(FREE_FORM) should succeed");
            let handled_ff: bool = client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "ProcessKeyEvent",
                    &('a' as u32, 0u32, 0u32),
                )
                .await
                .expect("ProcessKeyEvent in free-form mode")
                .body()
                .deserialize()
                .unwrap();
            assert!(handled_ff, "free-form content type must resume handling");

            // Destroy engine and confirm the object is removed from ObjectServer
            client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "Destroy",
                    &(),
                )
                .await
                .expect("Engine Destroy should succeed");

            assert!(
                server_conn
                    .object_server()
                    .interface::<_, IbusEngineObject>(&engine_path)
                    .await
                    .is_err(),
                "destroyed engine path must be removed from ObjectServer"
            );

            let after_destroy = client_conn
                .call_method(
                    Some(BUS_NAME),
                    engine_path.as_str(),
                    Some("org.freedesktop.IBus.Engine"),
                    "Reset",
                    &(),
                )
                .await;
            assert!(
                after_destroy.is_err(),
                "calling Reset on destroyed engine path must fail with UnknownObject"
            );

            let _ = client_conn.close().await;
            let _ = server_conn.close().await;
        });

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn ibus_factory_destroy_terminates_daemon_loop_and_flushes_persistence() {
        let daemon = PrivateDbusDaemon::start();
        let dir = std::env::temp_dir();
        let cp = dir.join(format!("tlm-ibus-dbus-factory-{}.cfg", std::process::id()));
        let lp = dir.join(format!("tlm-ibus-dbus-factory-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let shared = Arc::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            config::Config::default(),
        ));
        let shutdown = ShutdownSignal::default();
        let factory = IbusFactory {
            next_id: AtomicU64::new(1),
            shared_engine: Arc::clone(&shared),
            shutdown: shutdown.clone(),
        };

        let server_conn = zbus::block_on(async {
            Builder::address(daemon.address.as_str())
                .name(BUS_NAME)
                .serve_at(FACTORY_PATH, factory)
                .build()
                .await
                .expect("server connect")
        });

        let shared_for_loop = Arc::clone(&shared);
        let loop_thread = std::thread::spawn(move || {
            run_daemon_loop(
                server_conn,
                shared_for_loop,
                shutdown,
                Duration::from_secs(60),
            );
        });

        // Queue a config change and then invoke Factory.Destroy over D-Bus
        shared.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        zbus::block_on(async {
            let client_conn = Builder::address(daemon.address.as_str())
                .build()
                .await
                .expect("client connect");
            client_conn
                .call_method(
                    Some(BUS_NAME),
                    FACTORY_PATH,
                    Some("org.freedesktop.IBus.Factory"),
                    "Destroy",
                    &(),
                )
                .await
                .expect("Factory.Destroy should succeed");
            let _ = client_conn.close().await;
        });

        let start = std::time::Instant::now();
        loop_thread.join().expect("daemon loop thread must exit cleanly");
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "daemon loop must exit promptly on Factory.Destroy"
        );

        let persisted = config::load_from(&cp);
        assert!(
            persisted.output_format.is_preeti(),
            "shutdown must flush pending persistence to disk"
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn dbus_disconnect_terminates_daemon_loop_cleanly() {
        let mut daemon = PrivateDbusDaemon::start();
        let dir = std::env::temp_dir();
        let cp = dir.join(format!("tlm-ibus-dbus-disc-{}.cfg", std::process::id()));
        let lp = dir.join(format!("tlm-ibus-dbus-disc-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let shared = Arc::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            config::Config::default(),
        ));
        let shutdown = ShutdownSignal::default();
        let factory = IbusFactory {
            next_id: AtomicU64::new(1),
            shared_engine: Arc::clone(&shared),
            shutdown: shutdown.clone(),
        };

        let server_conn = zbus::block_on(async {
            Builder::address(daemon.address.as_str())
                .name(BUS_NAME)
                .serve_at(FACTORY_PATH, factory)
                .build()
                .await
                .expect("server connect")
        });

        let loop_thread = std::thread::spawn(move || {
            run_daemon_loop(server_conn, shared, shutdown, Duration::from_secs(60));
        });

        // Simulate ibus-daemon exiting or session logout by killing the D-Bus daemon
        let start = std::time::Instant::now();
        daemon.kill_now();
        loop_thread.join().expect("daemon loop thread must exit cleanly on disconnect");
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "daemon loop must exit promptly when D-Bus connection closes"
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn lookup_table_serializes_15_candidates_with_page_size_five() {
        let cands: Vec<String> = (1..=15).map(|i| format!("शब्द{i}")).collect();
        let _tbl = make_ibus_lookup_table(&cands, 7);
    }
}
