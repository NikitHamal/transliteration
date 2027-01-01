//! Pure-Rust IBus transliteration state machine linked directly to `tlm-core`.
//!
//! Handles underlined preedit composition, 5-item candidate lookup table, number-key (`1`-`5`)
//! and arrow-key selection, Escape raw-Roman fallback, URL/email/path span guards,
//! Preeti output conversion, panel property toggles, previous-word context scoring,
//! per-context state isolation, and `learned.tsv` persistence.

use crate::config::{self, Config};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use tlm_common::config::{
    apply_user_mutation, force_reload_user, load_user_normalized_from, merge_and_save_user_to,
    reload_user_if_changed, FileStamp as CommonFileStamp, OutputFormat, UserDictMutation,
};
use tlm_core::span::{is_guarded_span, SpanBuffer};
use tlm_core::Engine;

/// X11 / IBus keysym constants.
pub const KEY_BACKSPACE: u32 = 0xff08;
pub const KEY_TAB: u32 = 0xff09;
pub const KEY_ISO_LEFT_TAB: u32 = 0xfe20;
pub const KEY_RETURN: u32 = 0xff0d;
pub const KEY_ESCAPE: u32 = 0xff1b;
pub const KEY_SPACE: u32 = 0x0020;
pub const KEY_HOME: u32 = 0xff50;
pub const KEY_LEFT: u32 = 0xff51;
pub const KEY_UP: u32 = 0xff52;
pub const KEY_RIGHT: u32 = 0xff53;
pub const KEY_DOWN: u32 = 0xff54;
pub const KEY_PAGE_UP: u32 = 0xff55;
pub const KEY_PAGE_DOWN: u32 = 0xff56;
pub const KEY_END: u32 = 0xff57;
pub const KEY_KP_0: u32 = 0xffb0;
pub const KEY_KP_9: u32 = 0xffb9;
pub const KEY_DELETE: u32 = 0xffff;

/// IBus modifier state masks.
pub const MOD_SHIFT_MASK: u32 = 1 << 0;
pub const MOD_CONTROL_MASK: u32 = 1 << 2;
pub const MOD_MOD1_MASK: u32 = 1 << 3; // Alt
pub const MOD_SUPER_MASK: u32 = 1 << 26;
pub const MOD_RELEASE_MASK: u32 = 1 << 30;

/// IBus input purpose constants (`IBusInputPurpose`).
#[allow(dead_code)]
pub const INPUT_PURPOSE_FREE_FORM: u32 = 0;
#[allow(dead_code)]
pub const INPUT_PURPOSE_ALPHA: u32 = 1;
#[allow(dead_code)]
pub const INPUT_PURPOSE_DIGITS: u32 = 2;
#[allow(dead_code)]
pub const INPUT_PURPOSE_NUMBER: u32 = 3;
#[allow(dead_code)]
pub const INPUT_PURPOSE_PHONE: u32 = 4;
pub const INPUT_PURPOSE_URL: u32 = 5;
pub const INPUT_PURPOSE_EMAIL: u32 = 6;
#[allow(dead_code)]
pub const INPUT_PURPOSE_NAME: u32 = 7;
pub const INPUT_PURPOSE_PASSWORD: u32 = 8;
pub const INPUT_PURPOSE_PIN: u32 = 9;
#[allow(dead_code)]
pub const INPUT_PURPOSE_TERMINAL: u32 = 10;

/// IBus input hint flags (`IBusInputHints`).
#[allow(dead_code)]
pub const INPUT_HINT_NONE: u32 = 0;
pub const INPUT_HINT_PRIVATE: u32 = 1 << 11;

/// IBus panel property keys, types, and states.
pub const PROP_PREETI: &str = "tlm.preeti";
pub const PROP_DANDA: &str = "tlm.danda";
pub const PROP_NEPALI_DIGITS: &str = "tlm.nepali_digits";
pub const PROP_CHAT_KEEP: &str = "tlm.chat_keep";
pub const PROP_FORGET_LAST_LEARNED: &str = "tlm.forget_last_learned";
pub const PROP_CLEAR_LEARNED: &str = "tlm.clear_learned";
pub const PROP_RELOAD_LEARNED: &str = "tlm.reload_learned";
pub const PROP_TYPE_NORMAL: u32 = 0;
pub const PROP_TYPE_TOGGLE: u32 = 1;
pub const PROP_STATE_UNCHECKED: u32 = 0;
pub const PROP_STATE_CHECKED: u32 = 1;

pub const PAGE_SIZE: usize = 5;
pub const MAX_CANDIDATES: usize = 15;

/// Descriptor for an IBus panel property (toggle or normal action).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelProperty {
    pub key: &'static str,
    pub prop_type: u32,
    pub label: &'static str,
    pub tooltip: &'static str,
    pub checked: bool,
}

/// Side effects to emit back to the IBus daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    CommitText(String),
    UpdatePreedit { text: String, cursor: u32 },
    HidePreedit,
    UpdateLookupTable { candidates: Vec<String>, cursor: u32 },
    HideLookupTable,
    Notify { title: String, body: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelLoadError {
    Missing,
    LoadFailed,
    AlreadyNotified,
}

fn missing_model_notification() -> (&'static str, &'static str) {
    (
        "Language data missing",
        "Nepali language files could not be found. Reinstall Nepali typing or restore the language data folder, then restart your input method.",
    )
}

fn model_load_notification() -> (&'static str, &'static str) {
    (
        "Could not load language data",
        "Nepali language files could not be loaded. Reinstall Nepali typing or restore the language data folder, then restart your input method.",
    )
}

fn is_modifier_keysym(keyval: u32) -> bool {
    (0xffe1..=0xffee).contains(&keyval) || matches!(keyval, 0xfe03 | 0xfe08 | 0xfe0a | 0xfe0c)
}

fn is_ascii_printable(keyval: u32) -> Option<char> {
    if (0x0021..=0x007e).contains(&keyval) {
        char::from_u32(keyval)
    } else {
        None
    }
}

fn unshifted_digit(keyval: u32, state: u32) -> Option<char> {
    if (state & MOD_SHIFT_MASK) != 0 {
        return None;
    }
    if (0x0030..=0x0039).contains(&keyval) {
        char::from_u32(keyval)
    } else if (KEY_KP_0..=KEY_KP_9).contains(&keyval) {
        char::from_u32(b'0' as u32 + (keyval - KEY_KP_0))
    } else {
        None
    }
}

enum EngineBackend {
    Real(Engine),
    #[cfg(test)]
    Mock(tests::MockEngine),
}

impl EngineBackend {
    fn is_word(&self, token: &str) -> bool {
        match self {
            Self::Real(e) => e.is_word(token),
            #[cfg(test)]
            Self::Mock(m) => m.is_word(token),
        }
    }

    fn suggest_with_context(&self, roman: &str, prev_word: Option<&str>, n: usize) -> Vec<String> {
        match self {
            Self::Real(e) => e.suggest_with_context(roman, prev_word, n),
            #[cfg(test)]
            Self::Mock(m) => m.suggest_with_context(roman, prev_word, n),
        }
    }

    fn learn(&mut self, roman: &str, word: &str) {
        match self {
            Self::Real(e) => e.learn(roman, word),
            #[cfg(test)]
            Self::Mock(m) => m.learn(roman, word),
        }
    }

    fn forget(&mut self, roman: &str) {
        match self {
            Self::Real(e) => e.forget(roman),
            #[cfg(test)]
            Self::Mock(m) => m.forget(roman),
        }
    }

    fn clear_learned(&mut self) {
        match self {
            Self::Real(e) => e.clear_learned(),
            #[cfg(test)]
            Self::Mock(m) => m.clear_learned(),
        }
    }

    fn set_chat_keep(&self, enabled: bool) {
        match self {
            Self::Real(e) => e.set_chat_keep(enabled),
            #[cfg(test)]
            Self::Mock(m) => m.set_chat_keep(enabled),
        }
    }
}

struct VersionedBackend {
    engine: EngineBackend,
    user_version: u64,
    chat_keep_version: Mutex<u64>,
}

impl VersionedBackend {
    fn new(engine: EngineBackend, user_version: u64, chat_keep_version: u64) -> Self {
        Self {
            engine,
            user_version,
            chat_keep_version: Mutex::new(chat_keep_version),
        }
    }
}

enum UserMutation {
    Learn { roman: String, chosen: String },
    Forget { key: String },
    Clear,
    ReplaceAll,
}

struct BackendUserUpdate {
    backend: Arc<RwLock<VersionedBackend>>,
    version: u64,
    op: UserMutation,
}

enum PendingUserOp {
    Learn(String, String),
    Forget(String),
    Clear,
    ReplaceAll(Vec<(String, String)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

#[derive(Default)]
struct WrittenStamps {
    config: Option<FileStamp>,
}

enum PersistMsg {
    SaveUserOp {
        path: PathBuf,
        op: UserDictMutation,
        seq: u64,
    },
    SaveConfig {
        path: PathBuf,
        config: Config,
    },
    Flush(mpsc::Sender<()>),
    Shutdown,
}

#[cfg(test)]
type TestLoader = Arc<dyn Fn() -> Result<EngineBackend, String> + Send + Sync>;

#[cfg(test)]
type TestWriteHook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
type TestSuggestHook = Arc<dyn Fn(&str) + Send + Sync>;

fn spawn_persistence_worker(
    rx: mpsc::Receiver<PersistMsg>,
    written_stamps: Arc<Mutex<WrittenStamps>>,
    completed_persist_seq: Arc<AtomicU64>,
    #[cfg(test)] write_hook: Option<TestWriteHook>,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("tlm-ibus-persist".into())
        .spawn(move || {
            let mut pending_user: Option<(PathBuf, Vec<UserDictMutation>, u64)> = None;
            let mut pending_config: Option<(PathBuf, Config)> = None;
            let mut flush_waiters: Vec<mpsc::Sender<()>> = Vec::new();
            let mut shutdown = false;

            loop {
                let first = match rx.recv() {
                    Ok(msg) => msg,
                    Err(_) => break,
                };

                let mut absorb = |msg: PersistMsg| match msg {
                    PersistMsg::SaveUserOp { path, op, seq } => match pending_user.as_mut() {
                        Some((p, ops, max_seq)) if *p == path => {
                            ops.push(op);
                            *max_seq = (*max_seq).max(seq);
                        }
                        _ => {
                            pending_user = Some((path, vec![op], seq));
                        }
                    },
                    PersistMsg::SaveConfig { path, config } => {
                        pending_config = Some((path, config));
                    }
                    PersistMsg::Flush(ack) => {
                        flush_waiters.push(ack);
                    }
                    PersistMsg::Shutdown => {
                        shutdown = true;
                    }
                };

                absorb(first);
                while let Ok(msg) = rx.try_recv() {
                    absorb(msg);
                }

                if let Some((path, ops, max_seq)) = pending_user.take() {
                    #[cfg(test)]
                    if let Some(ref hook) = write_hook {
                        hook();
                    }
                    let mut stamp = None;
                    let mut merged = Vec::new();
                    let _ = merge_and_save_user_to(&path, &mut stamp, &mut merged, &ops);
                    completed_persist_seq.store(max_seq, Ordering::Release);
                }
                if let Some((path, cfg)) = pending_config.take() {
                    #[cfg(test)]
                    if let Some(ref hook) = write_hook {
                        hook();
                    }
                    let _ = config::save_to(&path, &cfg);
                    let stamp = file_stamp(&path);
                    written_stamps
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .config = stamp;
                }

                for ack in flush_waiters.drain(..) {
                    let _ = ack.send(());
                }

                if shutdown {
                    break;
                }
            }
        })
        .ok()
}

struct SharedEngineInner {
    backend: Option<Arc<RwLock<VersionedBackend>>>,
    loading: bool,
    data_dir: Option<PathBuf>,
    config_path: PathBuf,
    learned_path: PathBuf,
    config_stamp: Option<FileStamp>,
    learned_stamp: Option<CommonFileStamp>,
    user: Vec<(String, String)>,
    user_version: u64,
    chat_keep_version: u64,
    pending_user_ops: Vec<PendingUserOp>,
    persist_seq: u64,
    in_flight_ops: Vec<(u64, UserDictMutation)>,
    completed_persist_seq: Arc<AtomicU64>,
    config: Config,
    last_used: Instant,
    active_preedits: usize,
    model_error_notified: bool,
    persist_tx: Option<mpsc::Sender<PersistMsg>>,
    user_dirty: bool,
    config_dirty: bool,
    #[cfg(test)]
    loader: Option<TestLoader>,
}

struct LoadGuard<'a> {
    shared: &'a SharedEngine,
    active: bool,
}

impl<'a> LoadGuard<'a> {
    fn new(shared: &'a SharedEngine) -> Self {
        Self {
            shared,
            active: true,
        }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for LoadGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut inner) = self.shared.inner.lock() {
                inner.loading = false;
                inner.pending_user_ops.clear();
            }
            self.shared.load_cv.notify_all();
        }
    }
}

/// Shared engine resources (lazy-loaded model, learned words, settings, and idle timer)
/// shared across all per-window `IbusEngineState` instances.
pub struct SharedEngine {
    inner: Mutex<SharedEngineInner>,
    load_cv: Condvar,
    persist_thread: Mutex<Option<JoinHandle<()>>>,
    written_stamps: Arc<Mutex<WrittenStamps>>,
}

impl Drop for SharedEngine {
    fn drop(&mut self) {
        let (tx, user_dirty, config_dirty, learned_path, user, in_flight_ops, config_path, cfg) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let done = inner.completed_persist_seq.load(Ordering::Acquire);
            inner.in_flight_ops.retain(|(seq, _)| *seq > done);
            (
                inner.persist_tx.take(),
                inner.user_dirty,
                inner.config_dirty,
                inner.learned_path.clone(),
                inner.user.clone(),
                inner
                    .in_flight_ops
                    .iter()
                    .map(|(_, op)| op.clone())
                    .collect::<Vec<_>>(),
                inner.config_path.clone(),
                inner.config.clone(),
            )
        };

        let mut worker_ok = false;
        if let Some(tx) = tx {
            let sent = tx.send(PersistMsg::Shutdown).is_ok();
            drop(tx);
            if let Some(handle) = self
                .persist_thread
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                worker_ok = sent && handle.join().is_ok();
            }
        }

        if !worker_ok {
            if user_dirty {
                if !in_flight_ops.is_empty() {
                    let mut stamp = None;
                    let mut merged = Vec::new();
                    let _ = merge_and_save_user_to(
                        &learned_path,
                        &mut stamp,
                        &mut merged,
                        &in_flight_ops,
                    );
                } else {
                    tlm_common::config::save_user_to(&learned_path, &user);
                }
            }
            if config_dirty {
                let _ = config::save_to(&config_path, &cfg);
            }
        }
    }
}

impl SharedEngine {
    pub fn new(
        data_dir: Option<PathBuf>,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
    ) -> Self {
        let config_stamp = file_stamp(&config_path);
        let (user, learned_stamp) = load_user_normalized_from(&learned_path);
        let written_stamps = Arc::new(Mutex::new(WrittenStamps::default()));
        let completed_persist_seq = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();
        let handle = spawn_persistence_worker(
            rx,
            Arc::clone(&written_stamps),
            Arc::clone(&completed_persist_seq),
            #[cfg(test)]
            None,
        );
        let persist_tx = handle.as_ref().map(|_| tx);
        Self {
            inner: Mutex::new(SharedEngineInner {
                backend: None,
                loading: false,
                data_dir,
                config_path,
                learned_path,
                config_stamp,
                learned_stamp,
                user,
                user_version: 0,
                chat_keep_version: 0,
                pending_user_ops: Vec::new(),
                persist_seq: 0,
                in_flight_ops: Vec::new(),
                completed_persist_seq,
                config: cfg,
                last_used: Instant::now(),
                active_preedits: 0,
                model_error_notified: false,
                persist_tx,
                user_dirty: false,
                config_dirty: false,
                #[cfg(test)]
                loader: None,
            }),
            load_cv: Condvar::new(),
            persist_thread: Mutex::new(handle),
            written_stamps,
        }
    }

    #[cfg(test)]
    fn with_backend(
        backend: EngineBackend,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
    ) -> Self {
        Self::with_backend_and_hook(backend, config_path, learned_path, cfg, None)
    }

    #[cfg(test)]
    fn with_backend_and_hook(
        backend: EngineBackend,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
        write_hook: Option<TestWriteHook>,
    ) -> Self {
        let config_stamp = file_stamp(&config_path);
        let (user, learned_stamp) = load_user_normalized_from(&learned_path);
        let mut backend = backend;
        backend.set_chat_keep(cfg.chat_keep);
        for (r, w) in &user {
            backend.learn(r, w);
        }
        let written_stamps = Arc::new(Mutex::new(WrittenStamps::default()));
        let completed_persist_seq = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();
        let handle = spawn_persistence_worker(
            rx,
            Arc::clone(&written_stamps),
            Arc::clone(&completed_persist_seq),
            write_hook,
        );
        let persist_tx = handle.as_ref().map(|_| tx);
        Self {
            inner: Mutex::new(SharedEngineInner {
                backend: Some(Arc::new(RwLock::new(VersionedBackend::new(backend, 0, 0)))),
                loading: false,
                data_dir: None,
                config_path,
                learned_path,
                config_stamp,
                learned_stamp,
                user,
                user_version: 0,
                chat_keep_version: 0,
                pending_user_ops: Vec::new(),
                persist_seq: 0,
                in_flight_ops: Vec::new(),
                completed_persist_seq,
                config: cfg,
                last_used: Instant::now(),
                active_preedits: 0,
                model_error_notified: false,
                persist_tx,
                user_dirty: false,
                config_dirty: false,
                loader: None,
            }),
            load_cv: Condvar::new(),
            persist_thread: Mutex::new(handle),
            written_stamps,
        }
    }

    #[cfg(test)]
    fn with_loader(
        loader: TestLoader,
        config_path: PathBuf,
        learned_path: PathBuf,
        cfg: Config,
    ) -> Self {
        let config_stamp = file_stamp(&config_path);
        let (user, learned_stamp) = load_user_normalized_from(&learned_path);
        let written_stamps = Arc::new(Mutex::new(WrittenStamps::default()));
        let completed_persist_seq = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();
        let handle = spawn_persistence_worker(
            rx,
            Arc::clone(&written_stamps),
            Arc::clone(&completed_persist_seq),
            None,
        );
        let persist_tx = handle.as_ref().map(|_| tx);
        Self {
            inner: Mutex::new(SharedEngineInner {
                backend: None,
                loading: false,
                data_dir: None,
                config_path,
                learned_path,
                config_stamp,
                learned_stamp,
                user,
                user_version: 0,
                chat_keep_version: 0,
                pending_user_ops: Vec::new(),
                persist_seq: 0,
                in_flight_ops: Vec::new(),
                completed_persist_seq,
                config: cfg,
                last_used: Instant::now(),
                active_preedits: 0,
                model_error_notified: false,
                persist_tx,
                user_dirty: false,
                config_dirty: false,
                loader: Some(loader),
            }),
            load_cv: Condvar::new(),
            persist_thread: Mutex::new(handle),
            written_stamps,
        }
    }

    fn apply_chat_keep_update(
        update: Option<(Arc<RwLock<VersionedBackend>>, u64, bool)>,
    ) {
        if let Some((backend, ver, enabled)) = update {
            let guard = backend.read().unwrap();
            let mut applied_ver = guard.chat_keep_version.lock().unwrap();
            if ver > *applied_ver {
                guard.engine.set_chat_keep(enabled);
                *applied_ver = ver;
            }
        }
    }

    fn reload_config_if_changed_locked(
        &self,
        inner: &mut SharedEngineInner,
    ) -> (bool, Option<(Arc<RwLock<VersionedBackend>>, u64, bool)>) {
        let current = file_stamp(&inner.config_path);
        let written = self
            .written_stamps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config;
        if current == inner.config_stamp || (written.is_some() && current == written) {
            inner.config_stamp = current;
            return (false, None);
        }
        let new_cfg = config::load_from(&inner.config_path);
        inner.chat_keep_version += 1;
        let chat_keep_update = inner.backend.as_ref().map(|backend| {
            (
                Arc::clone(backend),
                inner.chat_keep_version,
                new_cfg.chat_keep,
            )
        });
        inner.config = new_cfg;
        inner.config_stamp = current;
        self.written_stamps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config = None;
        (true, chat_keep_update)
    }

    fn prune_completed_ops(inner: &mut SharedEngineInner) {
        let done = inner.completed_persist_seq.load(Ordering::Acquire);
        inner.in_flight_ops.retain(|(seq, _)| *seq > done);
    }

    fn schedule_replace_all_locked(inner: &mut SharedEngineInner) -> Option<BackendUserUpdate> {
        inner.user_version += 1;
        if let Some(backend) = inner.backend.as_ref() {
            Some(BackendUserUpdate {
                backend: Arc::clone(backend),
                version: inner.user_version,
                op: UserMutation::ReplaceAll,
            })
        } else {
            if inner.loading {
                inner.pending_user_ops.clear();
                inner
                    .pending_user_ops
                    .push(PendingUserOp::ReplaceAll(inner.user.clone()));
            }
            None
        }
    }

    fn reload_learned_if_changed_locked(
        &self,
        inner: &mut SharedEngineInner,
    ) -> (bool, Option<BackendUserUpdate>) {
        Self::prune_completed_ops(inner);
        if reload_user_if_changed(
            &inner.learned_path,
            &mut inner.learned_stamp,
            &mut inner.user,
        ) {
            for (_, op) in inner.in_flight_ops.clone() {
                apply_user_mutation(&mut inner.user, &op);
            }
            let update = Self::schedule_replace_all_locked(inner);
            (true, update)
        } else {
            (false, None)
        }
    }

    fn force_reload_learned_locked(
        &self,
        inner: &mut SharedEngineInner,
    ) -> (usize, Option<BackendUserUpdate>) {
        Self::prune_completed_ops(inner);
        let _ = force_reload_user(
            &inner.learned_path,
            &mut inner.learned_stamp,
            &mut inner.user,
        );
        for (_, op) in inner.in_flight_ops.clone() {
            apply_user_mutation(&mut inner.user, &op);
        }
        let update = Self::schedule_replace_all_locked(inner);
        (inner.user.len(), update)
    }

    fn enqueue_user_op(inner: &mut SharedEngineInner, op: UserDictMutation) {
        Self::prune_completed_ops(inner);
        inner.persist_seq = inner.persist_seq.wrapping_add(1);
        let seq = inner.persist_seq;
        inner.in_flight_ops.push((seq, op.clone()));
        inner.user_dirty = true;
        if let Some(tx) = inner.persist_tx.as_ref() {
            let _ = tx.send(PersistMsg::SaveUserOp {
                path: inner.learned_path.clone(),
                op,
                seq,
            });
        }
    }

    /// Reloads config and `learned.tsv` from disk if their modification stamps changed externally.
    pub fn reload_if_changed(&self) -> bool {
        let (reloaded, chat_keep_update, user_update) = {
            let mut inner = self.inner.lock().unwrap();
            let (cfg_reloaded, chat_keep_update) = self.reload_config_if_changed_locked(&mut inner);
            let (learned_reloaded, user_update) = self.reload_learned_if_changed_locked(&mut inner);
            (cfg_reloaded || learned_reloaded, chat_keep_update, user_update)
        };
        Self::apply_chat_keep_update(chat_keep_update);
        if let Some(update) = user_update {
            self.apply_user_update(update);
        }
        reloaded
    }

    /// Release model memory if idle for longer than `idle_secs`, no model load is in progress,
    /// no inference reader holds the backend, and no context has an active preedit.
    /// Drops the backend and releases memory outside the lock.
    pub fn reclaim_if_idle(&self) -> bool {
        let old_backend = {
            let mut inner = self.inner.lock().unwrap();
            if !inner.loading
                && inner
                    .backend
                    .as_ref()
                    .is_some_and(|b| Arc::strong_count(b) == 1)
                && inner.active_preedits == 0
                && inner.last_used.elapsed() >= Duration::from_secs(inner.config.idle_secs)
            {
                inner.backend.take()
            } else {
                None
            }
        };
        if let Some(backend) = old_backend {
            drop(backend);
            tlm_core::release_memory();
            return true;
        }
        false
    }

    fn suggest_for_preedit(
        &self,
        pre: &str,
        prev: Option<&str>,
    ) -> Result<Vec<String>, ModelLoadError> {
        let (backend, user_update) = {
            let mut inner = self.inner.lock().unwrap();
            inner.last_used = Instant::now();
            let (_, user_update) = self.reload_learned_if_changed_locked(&mut inner);

            if inner.backend.is_none() {
                if inner.loading {
                    while inner.loading {
                        inner = self.load_cv.wait(inner).unwrap();
                    }
                    inner.last_used = Instant::now();
                    if inner.backend.is_none() {
                        return if !inner.model_error_notified {
                            inner.model_error_notified = true;
                            Err(ModelLoadError::LoadFailed)
                        } else {
                            Err(ModelLoadError::AlreadyNotified)
                        };
                    }
                } else {
                    #[cfg(test)]
                    let test_loader = inner.loader.clone();
                    let dir = inner.data_dir.clone();

                    #[cfg(test)]
                    let has_source = test_loader.is_some() || dir.is_some();
                    #[cfg(not(test))]
                    let has_source = dir.is_some();

                    if !has_source {
                        eprintln!("tlm-ibus: language data directory not found");
                        return if !inner.model_error_notified {
                            inner.model_error_notified = true;
                            Err(ModelLoadError::Missing)
                        } else {
                            Err(ModelLoadError::AlreadyNotified)
                        };
                    }

                    inner.loading = true;
                    inner.pending_user_ops.clear();
                    let user_snapshot = inner.user.clone();
                    drop(inner);

                    let mut guard = LoadGuard::new(self);
                    let load_result: Result<EngineBackend, String> = {
                        #[cfg(test)]
                        {
                            if let Some(loader) = test_loader {
                                loader()
                            } else {
                                let d = dir.as_ref().unwrap();
                                Engine::load_dir(d)
                                    .map(EngineBackend::Real)
                                    .map_err(|e| format!("{}: {e}", d.display()))
                            }
                        }
                        #[cfg(not(test))]
                        {
                            let d = dir.as_ref().unwrap();
                            Engine::load_dir(d)
                                .map(EngineBackend::Real)
                                .map_err(|e| format!("{}: {e}", d.display()))
                        }
                    };

                    let loaded_backend = match load_result {
                        Ok(mut backend) => {
                            for (r, w) in &user_snapshot {
                                backend.learn(r, w);
                            }
                            Ok(backend)
                        }
                        Err(err) => Err(err),
                    };

                    inner = self.inner.lock().unwrap();
                    inner.loading = false;
                    guard.disarm();
                    inner.last_used = Instant::now();

                    match loaded_backend {
                        Ok(mut backend) => {
                            backend.set_chat_keep(inner.config.chat_keep);
                            for op in inner.pending_user_ops.drain(..) {
                                match op {
                                    PendingUserOp::Learn(r, w) => backend.learn(&r, &w),
                                    PendingUserOp::Forget(r) => backend.forget(&r),
                                    PendingUserOp::Clear => backend.clear_learned(),
                                    PendingUserOp::ReplaceAll(entries) => {
                                        backend.clear_learned();
                                        for (r, w) in entries {
                                            backend.learn(&r, &w);
                                        }
                                    }
                                }
                            }
                            inner.backend = Some(Arc::new(RwLock::new(VersionedBackend::new(
                                backend,
                                inner.user_version,
                                inner.chat_keep_version,
                            ))));
                            inner.model_error_notified = false;
                            self.load_cv.notify_all();
                        }
                        Err(err) => {
                            inner.pending_user_ops.clear();
                            eprintln!("tlm-ibus: failed to load model from {err}");
                            let load_err = if !inner.model_error_notified {
                                inner.model_error_notified = true;
                                ModelLoadError::LoadFailed
                            } else {
                                ModelLoadError::AlreadyNotified
                            };
                            self.load_cv.notify_all();
                            return Err(load_err);
                        }
                    }
                }
            }

            (Arc::clone(inner.backend.as_ref().unwrap()), user_update)
        };

        if let Some(update) = user_update {
            self.apply_user_update(update);
        }

        let guard = backend.read().unwrap();
        if guard.engine.is_word(pre) {
            Ok(guard.engine.suggest_with_context(pre, prev, MAX_CANDIDATES))
        } else {
            Ok(vec![pre.to_string()])
        }
    }

    fn apply_user_update(&self, update: BackendUserUpdate) {
        {
            let mut vb = update.backend.write().unwrap();
            if update.version <= vb.user_version {
                return;
            }
            if update.version == vb.user_version + 1 {
                match &update.op {
                    UserMutation::Learn { roman, chosen } => {
                        vb.engine.learn(roman, chosen);
                        vb.user_version = update.version;
                        return;
                    }
                    UserMutation::Forget { key } => {
                        vb.engine.forget(key);
                        vb.user_version = update.version;
                        return;
                    }
                    UserMutation::Clear => {
                        vb.engine.clear_learned();
                        vb.user_version = update.version;
                        return;
                    }
                    UserMutation::ReplaceAll => {
                        // Fall through to snapshot resync outside backend.write()
                    }
                }
            } else if matches!(update.op, UserMutation::Clear) {
                vb.engine.clear_learned();
                vb.user_version = update.version;
                return;
            }
        }

        // Out-of-order concurrent update or full reload detected: release backend.write() before locking
        // self.inner, snapshot the latest learned words, and resync the backend outside self.inner.
        let (latest_version, snapshot, cur_backend) = {
            let inner = self.inner.lock().unwrap();
            (
                inner.user_version,
                inner.user.clone(),
                inner.backend.clone(),
            )
        };
        if let Some(backend) = cur_backend {
            let mut vb = backend.write().unwrap();
            if latest_version > vb.user_version {
                vb.engine.clear_learned();
                for (r, w) in &snapshot {
                    vb.engine.learn(r, w);
                }
                vb.user_version = latest_version;
            }
        }
    }

    fn record_pick_locked(
        &self,
        inner: &mut SharedEngineInner,
        roman: &str,
        chosen: &str,
    ) -> Option<BackendUserUpdate> {
        let (reloaded, _) = self.reload_learned_if_changed_locked(inner);
        let key = tlm_common::config::record_learned_word(&mut inner.user, roman, chosen);
        inner.user_version += 1;
        let update = if let Some(backend) = inner.backend.as_ref() {
            Some(BackendUserUpdate {
                backend: Arc::clone(backend),
                version: inner.user_version,
                op: if reloaded {
                    UserMutation::ReplaceAll
                } else {
                    UserMutation::Learn {
                        roman: roman.to_string(),
                        chosen: chosen.to_string(),
                    }
                },
            })
        } else {
            if inner.loading {
                inner
                    .pending_user_ops
                    .push(PendingUserOp::Learn(key.clone(), chosen.to_string()));
            }
            None
        };
        Self::enqueue_user_op(
            inner,
            UserDictMutation::Upsert {
                roman: key,
                word: chosen.to_string(),
            },
        );
        update
    }

    fn forget_locked(
        &self,
        inner: &mut SharedEngineInner,
        roman: &str,
    ) -> (bool, Option<BackendUserUpdate>) {
        let (reloaded, reload_update) = self.reload_learned_if_changed_locked(inner);
        let key = roman.trim().to_ascii_lowercase();
        if key.is_empty() {
            return (false, reload_update);
        }
        let before = inner.user.len();
        inner.user.retain(|(r, _)| r.to_ascii_lowercase() != key);
        let removed = inner.user.len() != before;
        let update = if removed {
            inner.user_version += 1;
            let update = if let Some(backend) = inner.backend.as_ref() {
                Some(BackendUserUpdate {
                    backend: Arc::clone(backend),
                    version: inner.user_version,
                    op: if reloaded {
                        UserMutation::ReplaceAll
                    } else {
                        UserMutation::Forget { key: key.clone() }
                    },
                })
            } else {
                if inner.loading {
                    inner
                        .pending_user_ops
                        .push(PendingUserOp::Forget(key.clone()));
                }
                None
            };
            Self::enqueue_user_op(inner, UserDictMutation::Delete(key));
            update
        } else {
            reload_update
        };
        (removed, update)
    }

    fn clear_learned_locked(
        &self,
        inner: &mut SharedEngineInner,
    ) -> (usize, Option<BackendUserUpdate>) {
        let _ = self.reload_learned_if_changed_locked(inner);
        let cleared = inner.user.len();
        inner.user.clear();
        inner.user_version += 1;
        let update = if let Some(backend) = inner.backend.as_ref() {
            Some(BackendUserUpdate {
                backend: Arc::clone(backend),
                version: inner.user_version,
                op: UserMutation::Clear,
            })
        } else {
            if inner.loading {
                inner.pending_user_ops.clear();
                inner.pending_user_ops.push(PendingUserOp::Clear);
            }
            None
        };
        Self::enqueue_user_op(inner, UserDictMutation::Clear);
        (cleared, update)
    }

    #[cfg(test)]
    pub fn forget(&self, roman: &str) -> bool {
        let (removed, update) = {
            let mut inner = self.inner.lock().unwrap();
            self.forget_locked(&mut inner, roman)
        };
        if let Some(update) = update {
            self.apply_user_update(update);
        }
        removed
    }

    #[cfg(test)]
    fn record_pick(&self, roman: &str, chosen: &str) {
        let update = {
            let mut inner = self.inner.lock().unwrap();
            self.record_pick_locked(&mut inner, roman, chosen)
        };
        if let Some(update) = update {
            self.apply_user_update(update);
        }
    }

    fn record_pick_and_get_output_settings(
        &self,
        roman: &str,
        chosen: &str,
        learn: bool,
    ) -> (bool, OutputFormat) {
        let (settings, update) = {
            let mut inner = self.inner.lock().unwrap();
            let update = if learn && !roman.is_empty() && chosen != roman {
                self.record_pick_locked(&mut inner, roman, chosen)
            } else {
                None
            };
            ((inner.config.danda, inner.config.output_format), update)
        };
        if let Some(update) = update {
            self.apply_user_update(update);
        }
        settings
    }

    fn output_settings(&self) -> (bool, OutputFormat) {
        let inner = self.inner.lock().unwrap();
        (inner.config.danda, inner.config.output_format)
    }

    fn adjust_active_preedits(&self, delta: isize) {
        if let Ok(mut inner) = self.inner.lock() {
            if delta > 0 {
                inner.active_preedits = inner.active_preedits.saturating_add(delta as usize);
            } else if delta < 0 {
                inner.active_preedits = inner.active_preedits.saturating_sub((-delta) as usize);
            }
        }
    }

    fn panel_properties_from_config(cfg: &Config) -> Vec<PanelProperty> {
        vec![
            PanelProperty {
                key: PROP_PREETI,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Preeti Output",
                tooltip: "Output Nepali text in Preeti encoding instead of Unicode",
                checked: cfg.output_format.is_preeti(),
            },
            PanelProperty {
                key: PROP_DANDA,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Convert '.' to Danda (।)",
                tooltip: "Convert period to Nepali danda after Devanagari words",
                checked: cfg.danda,
            },
            PanelProperty {
                key: PROP_CHAT_KEEP,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Keep English Chat Slang",
                tooltip: "Keep common English chat words like lol, ok, bro in English",
                checked: cfg.chat_keep,
            },
            PanelProperty {
                key: PROP_NEPALI_DIGITS,
                prop_type: PROP_TYPE_TOGGLE,
                label: "Nepali Numerals (०-९)",
                tooltip: "Type Devanagari numerals (०-९) instead of ASCII digits in Unicode mode",
                checked: cfg.nepali_digits,
            },
            PanelProperty {
                key: PROP_FORGET_LAST_LEARNED,
                prop_type: PROP_TYPE_NORMAL,
                label: "Forget Last Learned Word",
                tooltip: "Remove the most recently learned Nepali word choice",
                checked: false,
            },
            PanelProperty {
                key: PROP_CLEAR_LEARNED,
                prop_type: PROP_TYPE_NORMAL,
                label: "Clear Learned Words",
                tooltip: "Forget all learned Nepali word choices",
                checked: false,
            },
            PanelProperty {
                key: PROP_RELOAD_LEARNED,
                prop_type: PROP_TYPE_NORMAL,
                label: "Reload Learned Words",
                tooltip: "Reload custom word mappings from disk",
                checked: false,
            },
        ]
    }

    pub fn panel_properties(&self) -> Vec<PanelProperty> {
        let inner = self.inner.lock().unwrap();
        Self::panel_properties_from_config(&inner.config)
    }

    pub fn activate_property(
        &self,
        prop_name: &str,
        prop_state: u32,
    ) -> (Option<PanelProperty>, Vec<Action>) {
        let checked = prop_state == PROP_STATE_CHECKED;
        let (result, chat_keep_update, user_update) = {
            let mut inner = self.inner.lock().unwrap();
            if prop_name == PROP_FORGET_LAST_LEARNED {
                let (_, reload_update) = self.reload_learned_if_changed_locked(&mut inner);
                let last = inner.user.last().cloned();
                let (body, update) = match last {
                    Some((roman, word)) => {
                        let (removed, forget_update) = self.forget_locked(&mut inner, &roman);
                        if removed {
                            (
                                format!("Removed learned choice for \"{roman}\" ({word})."),
                                forget_update.or(reload_update),
                            )
                        } else {
                            (
                                "No learned words were saved.".to_string(),
                                forget_update.or(reload_update),
                            )
                        }
                    }
                    None => ("No learned words were saved.".to_string(), reload_update),
                };
                let res = (
                    None,
                    vec![Action::Notify {
                        title: "Learned word forgotten".to_string(),
                        body,
                    }],
                );
                (res, None, update)
            } else if prop_name == PROP_CLEAR_LEARNED {
                let (cleared, update) = self.clear_learned_locked(&mut inner);
                let body = if cleared == 0 {
                    "No learned words were saved.".to_string()
                } else if cleared == 1 {
                    "Removed 1 learned word.".to_string()
                } else {
                    format!("Removed {cleared} learned words.")
                };
                let res = (
                    None,
                    vec![Action::Notify {
                        title: "Learned words cleared".to_string(),
                        body,
                    }],
                );
                (res, None, update)
            } else if prop_name == PROP_RELOAD_LEARNED {
                let (count, update) = self.force_reload_learned_locked(&mut inner);
                let body = if count == 0 {
                    "No custom words found.".to_string()
                } else if count == 1 {
                    "Reloaded 1 custom word.".to_string()
                } else {
                    format!("Reloaded {count} custom words.")
                };
                let res = (
                    None,
                    vec![Action::Notify {
                        title: "Learned words reloaded".to_string(),
                        body,
                    }],
                );
                (res, None, update)
            } else {
                let (_, mut chat_keep_update) = self.reload_config_if_changed_locked(&mut inner);
                match prop_name {
                    PROP_PREETI => {
                        inner.config.output_format = if checked {
                            OutputFormat::Preeti
                        } else {
                            OutputFormat::Unicode
                        };
                    }
                    PROP_DANDA => {
                        inner.config.danda = checked;
                    }
                    PROP_CHAT_KEEP => {
                        inner.config.chat_keep = checked;
                        inner.chat_keep_version += 1;
                        if let Some(backend) = inner.backend.as_ref() {
                            chat_keep_update =
                                Some((Arc::clone(backend), inner.chat_keep_version, checked));
                        }
                    }
                    PROP_NEPALI_DIGITS => {
                        inner.config.nepali_digits = checked;
                    }
                    _ => {
                        drop(inner);
                        Self::apply_chat_keep_update(chat_keep_update);
                        return (None, Vec::new());
                    }
                }
                inner.config_dirty = true;
                if let Some(tx) = inner.persist_tx.as_ref() {
                    let _ = tx.send(PersistMsg::SaveConfig {
                        path: inner.config_path.clone(),
                        config: inner.config.clone(),
                    });
                }
                let updated = Self::panel_properties_from_config(&inner.config)
                    .into_iter()
                    .find(|p| p.key == prop_name);
                ((updated, Vec::new()), chat_keep_update, None)
            }
        };

        Self::apply_chat_keep_update(chat_keep_update);
        if let Some(update) = user_update {
            self.apply_user_update(update);
        }
        result
    }

    pub fn flush_persistence(&self) {
        let (ack_tx, ack_rx) = mpsc::channel();
        let sent = {
            let inner = self.inner.lock().unwrap();
            inner
                .persist_tx
                .as_ref()
                .is_some_and(|tx| tx.send(PersistMsg::Flush(ack_tx)).is_ok())
        };
        if sent {
            let _ = ack_rx.recv();
        }
    }

    pub fn config(&self) -> Config {
        self.inner.lock().unwrap().config.clone()
    }

    #[cfg(test)]
    pub fn is_loaded(&self) -> bool {
        self.inner.lock().unwrap().backend.is_some()
    }
}

fn insert_char_at(s: &mut String, char_idx: usize, c: char) {
    let byte_idx = s
        .char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s.insert(byte_idx, c);
}

fn remove_char_at(s: &mut String, char_idx: usize) -> Option<char> {
    let (byte_idx, _) = s.char_indices().nth(char_idx)?;
    Some(s.remove(byte_idx))
}

/// Isolated per-input-context state owned by a single `IbusEngineObject`.
pub struct IbusEngineState {
    shared: Arc<SharedEngine>,
    preedit: String,
    preedit_cursor: usize,
    span: SpanBuffer,
    candidates: Vec<String>,
    cursor: usize,
    prev_word: Option<String>,
    has_active_preedit: bool,
    content_type_bypass: bool,
}

impl Drop for IbusEngineState {
    fn drop(&mut self) {
        if self.has_active_preedit {
            self.shared.adjust_active_preedits(-1);
            self.has_active_preedit = false;
        }
    }
}

impl IbusEngineState {
    pub fn new(shared: Arc<SharedEngine>) -> Self {
        Self {
            shared,
            preedit: String::new(),
            preedit_cursor: 0,
            span: SpanBuffer::default(),
            candidates: Vec::new(),
            cursor: 0,
            prev_word: None,
            has_active_preedit: false,
            content_type_bypass: false,
        }
    }

    #[cfg(test)]
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    #[cfg(test)]
    pub fn preedit_cursor(&self) -> usize {
        self.preedit_cursor
    }

    #[cfg(test)]
    pub fn candidates(&self) -> &[String] {
        &self.candidates
    }

    #[cfg(test)]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    #[cfg(test)]
    pub fn prev_word(&self) -> Option<&str> {
        self.prev_word.as_deref()
    }

    #[cfg(test)]
    pub fn panel_properties(&self) -> Vec<PanelProperty> {
        self.shared.panel_properties()
    }

    pub fn focus_in(&self) -> Vec<PanelProperty> {
        self.shared.reload_if_changed();
        self.shared.panel_properties()
    }

    pub fn set_content_type(&mut self, purpose: u32, hints: u32) -> Vec<Action> {
        let should_bypass = matches!(
            purpose,
            INPUT_PURPOSE_URL
                | INPUT_PURPOSE_EMAIL
                | INPUT_PURPOSE_PASSWORD
                | INPUT_PURPOSE_PIN
        ) || (hints & INPUT_HINT_PRIVATE) != 0;
        self.content_type_bypass = should_bypass;
        if should_bypass {
            self.reset()
        } else {
            Vec::new()
        }
    }

    pub fn activate_property(
        &self,
        prop_name: &str,
        prop_state: u32,
    ) -> (Option<PanelProperty>, Vec<Action>) {
        self.shared.activate_property(prop_name, prop_state)
    }

    fn sync_preedit_active(&mut self) {
        let now_active = !self.preedit.is_empty();
        if now_active != self.has_active_preedit {
            self.shared
                .adjust_active_preedits(if now_active { 1 } else { -1 });
            self.has_active_preedit = now_active;
        }
    }

    fn refresh_candidates(&mut self) -> Vec<Action> {
        self.sync_preedit_active();
        if self.preedit.is_empty() {
            self.preedit_cursor = 0;
            self.candidates.clear();
            self.cursor = 0;
            return vec![Action::HidePreedit, Action::HideLookupTable];
        }
        self.preedit_cursor = self.preedit_cursor.min(self.preedit.chars().count());
        let pre = self.preedit.clone();
        let prev = self.prev_word.clone();
        let mut notify_action = None;
        let cands = match self.shared.suggest_for_preedit(&pre, prev.as_deref()) {
            Ok(cands) => cands,
            Err(ModelLoadError::Missing) => {
                let (title, body) = missing_model_notification();
                notify_action = Some(Action::Notify {
                    title: title.to_string(),
                    body: body.to_string(),
                });
                vec![pre.clone()]
            }
            Err(ModelLoadError::LoadFailed) => {
                let (title, body) = model_load_notification();
                notify_action = Some(Action::Notify {
                    title: title.to_string(),
                    body: body.to_string(),
                });
                vec![pre.clone()]
            }
            Err(ModelLoadError::AlreadyNotified) => vec![pre.clone()],
        };
        self.candidates = cands;
        self.cursor = 0;
        let mut actions = Vec::with_capacity(3);
        if let Some(note) = notify_action {
            actions.push(note);
        }
        actions.push(Action::UpdatePreedit {
            text: self.preedit.clone(),
            cursor: self.preedit_cursor as u32,
        });
        if !self.candidates.is_empty() {
            actions.push(Action::UpdateLookupTable {
                candidates: self.candidates.clone(),
                cursor: self.cursor as u32,
            });
        } else {
            actions.push(Action::HideLookupTable);
        }
        actions
    }

    fn page_start(&self) -> usize {
        (self.cursor / PAGE_SIZE) * PAGE_SIZE
    }

    fn move_candidate_page(&mut self, delta_pages: isize) -> Vec<Action> {
        if self.candidates.is_empty() {
            return Vec::new();
        }
        let page_count = self.candidates.len().div_ceil(PAGE_SIZE);
        let cur_page = self.cursor / PAGE_SIZE;
        let next_page = (cur_page as isize + delta_pages).rem_euclid(page_count as isize) as usize;
        self.cursor = next_page * PAGE_SIZE;
        vec![Action::UpdateLookupTable {
            candidates: self.candidates.clone(),
            cursor: self.cursor as u32,
        }]
    }

    fn commit_raw(&mut self, suffix: Option<char>) -> Vec<Action> {
        let mut raw = std::mem::take(&mut self.preedit);
        self.preedit_cursor = 0;
        self.candidates.clear();
        self.cursor = 0;
        self.prev_word = None;
        self.sync_preedit_active();
        if let Some(ch) = suffix {
            raw.push(ch);
        }
        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(raw),
        ]
    }

    fn commit_index(&mut self, idx: usize, suffix: Option<char>, learn: bool) -> Vec<Action> {
        let roman = std::mem::take(&mut self.preedit);
        self.preedit_cursor = 0;
        let chosen = self
            .candidates
            .get(idx)
            .cloned()
            .unwrap_or_else(|| roman.clone());
        self.candidates.clear();
        self.cursor = 0;
        self.sync_preedit_active();

        let (danda, output_format) = self
            .shared
            .record_pick_and_get_output_settings(&roman, &chosen, learn);

        let mut out = chosen.clone();
        if let Some(ch) = suffix {
            let mapped = if ch == '.'
                && danda
                && chosen
                    .chars()
                    .last()
                    .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
            {
                '।'
            } else {
                ch
            };
            if mapped == '।' {
                self.span.clear();
            }
            out.push(mapped);
            if matches!(mapped, '।' | '.' | '?' | '!' | ';' | ':') {
                self.prev_word = None;
            } else {
                self.prev_word = Some(chosen.clone());
            }
        } else {
            self.prev_word = Some(chosen.clone());
        }

        if output_format.is_preeti() && chosen != roman {
            out = tlm_core::unicode_to_preeti(&out);
        }

        vec![
            Action::HidePreedit,
            Action::HideLookupTable,
            Action::CommitText(out),
        ]
    }

    /// Process a key event. Returns `(handled, actions)`.
    pub fn process_key_event(&mut self, keyval: u32, state: u32) -> (bool, Vec<Action>) {
        // Ignore key releases
        if (state & MOD_RELEASE_MASK) != 0 {
            return (false, Vec::new());
        }

        // Ignore standalone modifier keys (Shift, Control, Alt, Super, CapsLock, etc.)
        if is_modifier_keysym(keyval) {
            return (false, Vec::new());
        }

        // Bypass transliteration in password, PIN, URL, email, or private fields
        if self.content_type_bypass {
            let actions = self.reset();
            return (false, actions);
        }

        // On Ctrl / Alt / Super shortcuts, clear any active preedit and hide lookup table before passing through
        if (state & (MOD_CONTROL_MASK | MOD_MOD1_MASK | MOD_SUPER_MASK)) != 0 {
            let actions = self.reset();
            return (false, actions);
        }

        // ASCII letters: track span; bypass transliteration when inside a guarded span
        if (b'a' as u32..=b'z' as u32).contains(&keyval)
            || (b'A' as u32..=b'Z' as u32).contains(&keyval)
        {
            let ch = char::from_u32(keyval).unwrap();
            let preedit_len = self.preedit.chars().count();
            let insert_pos = self.preedit_cursor.min(preedit_len);
            let span_base = self.span.char_len().saturating_sub(preedit_len);
            self.span.insert_char_at(span_base + insert_pos, ch);
            if self.span.is_guarded() {
                let actions = if !self.preedit.is_empty() {
                    self.commit_raw(None)
                } else {
                    Vec::new()
                };
                return (false, actions);
            }
            if self.preedit.len() < 40 {
                insert_char_at(&mut self.preedit, insert_pos, ch);
                self.preedit_cursor = insert_pos + 1;
            }
            return (true, self.refresh_candidates());
        }

        // When no preedit is active, track span, handle standalone danda/numerals, or pass through
        if self.preedit.is_empty() {
            if let Some(digit) = unshifted_digit(keyval, state) {
                let cfg = self.shared.config();
                let (nepali_digits, output_format) = (cfg.nepali_digits, cfg.output_format);
                let skip = self.span.should_skip_numeral_conversion();
                self.span.push(digit);
                self.prev_word = None;
                if nepali_digits && !output_format.is_preeti() && !skip {
                    if let Some(dev) = tlm_core::ascii_digit_to_devanagari(digit) {
                        return (true, vec![Action::CommitText(dev.to_string())]);
                    }
                }
                return (false, Vec::new());
            }
            if keyval == '.' as u32 {
                let (danda, output_format) = self.shared.output_settings();
                let skip = self.span.should_skip_delimiter('.');
                self.span.push('.');
                if danda
                    && !skip
                    && self
                        .prev_word
                        .as_deref()
                        .and_then(|w| w.chars().last())
                        .is_some_and(|c| ('\u{0900}'..='\u{097F}').contains(&c))
                {
                    self.prev_word = None;
                    let text = if output_format.is_preeti() {
                        tlm_core::unicode_to_preeti("।")
                    } else {
                        "।".to_string()
                    };
                    return (true, vec![Action::CommitText(text)]);
                }
                return (false, Vec::new());
            }
            if keyval == KEY_BACKSPACE {
                self.span.pop();
                return (false, Vec::new());
            }
            if matches!(
                keyval,
                KEY_SPACE
                    | KEY_RETURN
                    | KEY_TAB
                    | KEY_ISO_LEFT_TAB
                    | KEY_ESCAPE
                    | KEY_LEFT
                    | KEY_RIGHT
                    | KEY_UP
                    | KEY_DOWN
                    | KEY_PAGE_UP
                    | KEY_PAGE_DOWN
                    | KEY_HOME
                    | KEY_END
                    | KEY_DELETE
            ) {
                self.span.clear();
                if matches!(keyval, KEY_RETURN | KEY_ESCAPE) {
                    self.prev_word = None;
                }
                return (false, Vec::new());
            }
            if let Some(ch) = is_ascii_printable(keyval) {
                self.span.push(ch);
                if matches!(ch, '?' | '!' | ';' | ':') {
                    self.prev_word = None;
                }
            }
            return (false, Vec::new());
        }

        // Active preedit handling:
        match keyval {
            KEY_BACKSPACE => {
                if self.preedit_cursor > 0 {
                    let preedit_len = self.preedit.chars().count();
                    let remove_pos = self.preedit_cursor.min(preedit_len) - 1;
                    let span_base = self.span.char_len().saturating_sub(preedit_len);
                    remove_char_at(&mut self.preedit, remove_pos);
                    self.span.remove_char_at(span_base + remove_pos);
                    self.preedit_cursor = remove_pos;
                    (true, self.refresh_candidates())
                } else {
                    (true, Vec::new())
                }
            }
            KEY_DELETE => {
                let preedit_len = self.preedit.chars().count();
                if self.preedit_cursor < preedit_len {
                    let span_base = self.span.char_len().saturating_sub(preedit_len);
                    remove_char_at(&mut self.preedit, self.preedit_cursor);
                    self.span.remove_char_at(span_base + self.preedit_cursor);
                    (true, self.refresh_candidates())
                } else {
                    (true, Vec::new())
                }
            }
            KEY_ESCAPE => {
                self.span.clear();
                (true, self.commit_raw(None))
            }
            KEY_SPACE => {
                let skip = self.span.should_skip_delimiter(' ');
                self.span.clear();
                if skip {
                    (true, self.commit_raw(Some(' ')))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, Some(' '), learn))
                }
            }
            KEY_RETURN => {
                let skip = self.span.is_guarded();
                self.span.clear();
                if skip {
                    (true, self.commit_raw(None))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, None, learn))
                }
            }
            KEY_PAGE_DOWN => (true, self.move_candidate_page(1)),
            KEY_PAGE_UP => (true, self.move_candidate_page(-1)),
            KEY_ISO_LEFT_TAB => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + self.candidates.len() - 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            KEY_TAB if (state & MOD_SHIFT_MASK) != 0 => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + self.candidates.len() - 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            KEY_DOWN | KEY_TAB => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            KEY_UP => {
                if !self.candidates.is_empty() {
                    self.cursor = (self.cursor + self.candidates.len() - 1) % self.candidates.len();
                    return (
                        true,
                        vec![Action::UpdateLookupTable {
                            candidates: self.candidates.clone(),
                            cursor: self.cursor as u32,
                        }],
                    );
                }
                (true, Vec::new())
            }
            // Number keys '1'..'5' pick that candidate on the active page and learn the choice
            0x0031..=0x0035 if (state & MOD_SHIFT_MASK) == 0 => {
                let slot = (keyval - 0x0031) as usize;
                let idx = self.page_start() + slot;
                let has_translit_cand = self.candidates.len() > 1
                    || self.candidates.first().is_some_and(|c| c != &self.preedit);
                if has_translit_cand && slot < PAGE_SIZE && idx < self.candidates.len() {
                    self.span.clear();
                    (true, self.commit_index(idx, None, true))
                } else {
                    let ch = char::from_u32(keyval).unwrap();
                    self.span.push(ch);
                    let actions = self.commit_raw(None);
                    (false, actions)
                }
            }
            // Common punctuation commits the current candidate + punctuation (unless guarded)
            0x002c | 0x002e | 0x003f | 0x0021 | 0x003b | 0x003a => {
                let ch = char::from_u32(keyval).unwrap();
                let skip = self.span.should_skip_delimiter(ch);
                self.span.push(ch);
                if skip {
                    (true, self.commit_raw(Some(ch)))
                } else {
                    let learn = self.cursor > 0;
                    (true, self.commit_index(self.cursor, Some(ch), learn))
                }
            }
            KEY_LEFT => {
                if self.preedit_cursor > 0 {
                    self.preedit_cursor -= 1;
                    (
                        true,
                        vec![Action::UpdatePreedit {
                            text: self.preedit.clone(),
                            cursor: self.preedit_cursor as u32,
                        }],
                    )
                } else {
                    self.span.clear();
                    let actions = self.commit_index(self.cursor, None, self.cursor > 0);
                    (false, actions)
                }
            }
            KEY_RIGHT => {
                if self.preedit_cursor < self.preedit.chars().count() {
                    self.preedit_cursor += 1;
                    (
                        true,
                        vec![Action::UpdatePreedit {
                            text: self.preedit.clone(),
                            cursor: self.preedit_cursor as u32,
                        }],
                    )
                } else {
                    self.span.clear();
                    let actions = self.commit_index(self.cursor, None, self.cursor > 0);
                    (false, actions)
                }
            }
            KEY_HOME => {
                self.preedit_cursor = 0;
                (
                    true,
                    vec![Action::UpdatePreedit {
                        text: self.preedit.clone(),
                        cursor: 0,
                    }],
                )
            }
            KEY_END => {
                self.preedit_cursor = self.preedit.chars().count();
                (
                    true,
                    vec![Action::UpdatePreedit {
                        text: self.preedit.clone(),
                        cursor: self.preedit_cursor as u32,
                    }],
                )
            }
            _ => {
                if let Some(ch) = is_ascii_printable(keyval).or_else(|| unshifted_digit(keyval, state)) {
                    let mut next_span = self.span.as_str().to_string();
                    next_span.push(ch);
                    let guard_now = self.span.is_guarded() || is_guarded_span(&next_span);
                    self.span.push(ch);
                    let actions = if guard_now {
                        self.commit_raw(None)
                    } else {
                        self.commit_index(self.cursor, None, self.cursor > 0)
                    };
                    (false, actions)
                } else {
                    self.span.clear();
                    let actions = self.commit_index(self.cursor, None, self.cursor > 0);
                    (false, actions)
                }
            }
        }
    }

    pub fn candidate_clicked(&mut self, index: u32) -> Vec<Action> {
        let slot = index as usize;
        let idx = self.page_start() + slot;
        if self.preedit.is_empty() || slot >= PAGE_SIZE || idx >= self.candidates.len() {
            return Vec::new();
        }
        self.span.clear();
        self.commit_index(idx, None, true)
    }

    pub fn cursor_up(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_UP, 0).1
    }

    pub fn cursor_down(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_DOWN, 0).1
    }

    pub fn page_up(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_PAGE_UP, 0).1
    }

    pub fn page_down(&mut self) -> Vec<Action> {
        self.process_key_event(KEY_PAGE_DOWN, 0).1
    }

    pub fn reset(&mut self) -> Vec<Action> {
        self.prev_word = None;
        self.span.clear();
        if self.preedit.is_empty() && self.candidates.is_empty() {
            self.preedit_cursor = 0;
            return Vec::new();
        }
        self.preedit.clear();
        self.preedit_cursor = 0;
        self.candidates.clear();
        self.cursor = 0;
        self.sync_preedit_active();
        vec![Action::HidePreedit, Action::HideLookupTable]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;

    pub(super) struct MockEngine {
        dict: HashMap<String, Vec<String>>,
        learned: HashMap<String, String>,
        chat_keep: std::sync::atomic::AtomicBool,
        suggest_hook: Option<TestSuggestHook>,
    }

    impl MockEngine {
        fn new() -> Self {
            let mut dict = HashMap::new();
            dict.insert("namaste".into(), vec!["नमस्ते".into(), "नमस्तै".into()]);
            dict.insert("nepal".into(), vec!["नेपाल".into(), "नेपाल्".into()]);
            dict.insert("kam".into(), vec!["काम".into(), "कम".into(), "कम्".into()]);
            dict.insert("ram".into(), vec!["राम".into(), "रम".into()]);
            dict.insert("rastriya".into(), vec!["राष्ट्रिय".into()]);
            dict.insert("trak".into(), vec!["ट्रक".into()]);
            dict.insert("lol".into(), vec!["लोल".into()]);
            dict.insert("foo".into(), vec!["फु".into()]);
            dict.insert("bar".into(), vec!["बार".into()]);
            dict.insert("com".into(), vec!["कम".into()]);
            dict.insert("gov".into(), vec!["गोभ".into()]);
            dict.insert("np".into(), vec!["एनपी".into()]);
            dict.insert("https".into(), vec!["एचटिटिपिएस".into()]);
            dict.insert("www".into(), vec!["डब्ल्यु".into()]);
            dict.insert("handle".into(), vec!["ह्यान्डल".into()]);
            dict.insert("usr".into(), vec!["युएसआर".into()]);
            dict.insert("local".into(), vec!["लोकल".into()]);
            dict.insert("bin".into(), vec!["बिन".into()]);
            dict.insert(
                "bahu".into(),
                (1..=12).map(|i| format!("बहु{i}")).collect(),
            );
            Self {
                dict,
                learned: HashMap::new(),
                chat_keep: std::sync::atomic::AtomicBool::new(true),
                suggest_hook: None,
            }
        }

        fn with_suggest_hook(mut self, hook: TestSuggestHook) -> Self {
            self.suggest_hook = Some(hook);
            self
        }

        pub(super) fn is_word(&self, token: &str) -> bool {
            let key = token.to_ascii_lowercase();
            if self.chat_keep.load(std::sync::atomic::Ordering::Relaxed) && key == "lol" {
                return false;
            }
            self.dict.contains_key(&key)
        }

        pub(super) fn suggest_with_context(
            &self,
            roman: &str,
            _prev_word: Option<&str>,
            n: usize,
        ) -> Vec<String> {
            if let Some(ref hook) = self.suggest_hook {
                hook(roman);
            }
            let key = roman.to_ascii_lowercase();
            let mut out = Vec::new();
            if let Some(w) = self.learned.get(&key) {
                out.push(w.clone());
            }
            if let Some(cands) = self.dict.get(&key) {
                for c in cands {
                    if !out.contains(c) {
                        out.push(c.clone());
                    }
                }
            }
            if out.is_empty() {
                out.push(roman.to_string());
            }
            out.truncate(n.max(1));
            out
        }

        pub(super) fn learn(&mut self, roman: &str, word: &str) {
            self.learned.insert(roman.to_ascii_lowercase(), word.to_string());
        }

        pub(super) fn forget(&mut self, roman: &str) {
            self.learned.remove(&roman.to_ascii_lowercase());
        }

        pub(super) fn clear_learned(&mut self) {
            self.learned.clear();
        }

        pub(super) fn set_chat_keep(&self, enabled: bool) {
            self.chat_keep
                .store(enabled, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn temp_path(tag: &str, ext: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tlm-ibus-{tag}-{}.{ext}", std::process::id()))
    }

    fn mock_shared(tag: &str, cfg: Config) -> (Arc<SharedEngine>, PathBuf, PathBuf) {
        let cp = temp_path(tag, "cfg");
        let lp = temp_path(tag, "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
        let shared = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            cfg,
        ));
        (shared, cp, lp)
    }

    fn type_str(st: &mut IbusEngineState, s: &str) -> String {
        let mut out = String::new();
        for ch in s.chars() {
            let (handled, actions) = st.process_key_event(ch as u32, 0);
            for a in actions {
                if let Action::CommitText(t) = a {
                    out.push_str(&t);
                }
            }
            if !handled {
                out.push(ch);
            }
        }
        out
    }

    #[test]
    fn preedit_lookup_and_space_commit() {
        let (shared, cp, lp) = mock_shared("space", Config::default());
        let mut st = IbusEngineState::new(shared);

        for ch in "namaste".chars() {
            let (handled, actions) = st.process_key_event(ch as u32, 0);
            assert!(handled);
            assert!(actions.iter().any(|a| matches!(a, Action::UpdatePreedit { .. })));
            assert!(actions.iter().any(|a| matches!(a, Action::UpdateLookupTable { .. })));
        }
        assert_eq!(st.preedit(), "namaste");
        assert!(!st.candidates().is_empty() && st.candidates().len() <= 5);
        assert_eq!(st.candidates()[0], "नमस्ते");

        // Key release must be ignored
        let (handled, actions) = st.process_key_event(KEY_SPACE, MOD_RELEASE_MASK);
        assert!(!handled);
        assert!(actions.is_empty());

        // Space commits candidate #1 + space
        let (handled, actions) = st.process_key_event(KEY_SPACE, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("नमस्ते ".to_string())));
        assert!(actions.contains(&Action::HidePreedit));
        assert!(actions.contains(&Action::HideLookupTable));
        assert!(st.preedit().is_empty());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn number_key_selection_persists_to_learned_tsv_and_promotes() {
        let (shared, cp, lp) = mock_shared("learn", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert!(st.candidates().len() >= 3);
        let third = st.candidates()[2].clone();

        // Press '3' to commit candidate #3 and persist in learned.tsv
        let (handled, actions) = st.process_key_event('3' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText(third.clone())));
        shared.flush_persistence();
        assert!(Path::new(&lp).is_file(), "learned.tsv must be written");

        // Re-type 'kam': candidate #3 is now promoted to #1
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], third);

        // Fresh shared engine loading the same learned.tsv also promotes it to #1
        let shared2 = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        let mut st2 = IbusEngineState::new(shared2);
        for ch in "kam".chars() {
            st2.process_key_event(ch as u32, 0);
        }
        assert_eq!(st2.candidates()[0], third);

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn escape_commits_raw_roman_text_and_period_becomes_danda() {
        let (shared, cp, lp) = mock_shared("esc", Config::default());
        let mut st = IbusEngineState::new(shared);

        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (handled, actions) = st.process_key_event(KEY_ESCAPE, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("nepal".to_string())));

        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (handled, actions) = st.process_key_event('.' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("नेपाल।".to_string())));

        // Arrow navigation cycles through candidates
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.cursor(), 0);
        let (handled, _) = st.process_key_event(KEY_DOWN, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 1);
        let (handled, _) = st.process_key_event(KEY_UP, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 0);

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn ctrl_alt_super_shortcuts_clear_preedit_and_hide_lookup_table() {
        let (shared, cp, lp) = mock_shared("shortcuts", Config::default());
        let mut st = IbusEngineState::new(shared);

        for (mod_mask, key) in [
            (MOD_CONTROL_MASK, 'c' as u32),
            (MOD_MOD1_MASK, KEY_TAB),
            (MOD_SUPER_MASK, KEY_SPACE),
        ] {
            for ch in "namaste".chars() {
                st.process_key_event(ch as u32, 0);
            }
            assert_eq!(st.preedit(), "namaste");
            assert!(!st.candidates().is_empty());

            let (handled, actions) = st.process_key_event(key, mod_mask);
            assert!(!handled, "shortcut key must pass through unhandled");
            assert!(actions.contains(&Action::HidePreedit));
            assert!(actions.contains(&Action::HideLookupTable));
            assert!(st.preedit().is_empty());
            assert!(st.candidates().is_empty());
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn urls_emails_handles_hashtags_and_paths_bypass_transliteration_and_danda() {
        let (shared, cp, lp) = mock_shared("guards", Config::default());
        let mut st = IbusEngineState::new(shared);

        for input in [
            "https://example.com ",
            "www.nepal.gov.np ",
            "ram@nepal.com ",
            "@handle ",
            "#nepal ",
            "/usr/local/bin ",
            "foo/bar ",
        ] {
            let emitted = type_str(&mut st, input);
            assert_eq!(emitted, input, "guarded span must stay raw ASCII: {input:?}");
        }

        // Normal Nepali word after guarded spans still transliterates and converts '.' to danda
        let normal = type_str(&mut st, "namaste.");
        assert_eq!(normal, "नमस्ते।");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn preeti_output_converts_committed_devanagari_and_leaves_raw_ascii_untouched() {
        let cfg = Config {
            danda: true,
            nepali_digits: false,
            chat_keep: true,
            idle_secs: 30,
            output_format: OutputFormat::Preeti,
        };
        let (shared, cp, lp) = mock_shared("preeti", cfg);
        let mut st = IbusEngineState::new(shared);

        assert_eq!(type_str(&mut st, "rastriya "), "/fli^«o ");
        assert_eq!(type_str(&mut st, "trak."), "^«s.");
        // Guarded URL stays raw ASCII even in Preeti mode
        assert_eq!(type_str(&mut st, "https://example.com "), "https://example.com ");
        // Escape raw fallback stays raw ASCII even in Preeti mode
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (_, actions) = st.process_key_event(KEY_ESCAPE, 0);
        assert!(actions.contains(&Action::CommitText("nepal".to_string())));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn property_activate_updates_and_persists_settings() {
        let (shared, cp, lp) = mock_shared("props", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        let props = st.panel_properties();
        assert_eq!(props.len(), 7);
        assert_eq!(props[0].prop_type, PROP_TYPE_TOGGLE);
        assert!(!props[0].checked); // Preeti off
        assert_eq!(props[1].prop_type, PROP_TYPE_TOGGLE);
        assert!(props[1].checked); // Danda on
        assert_eq!(props[2].key, PROP_CHAT_KEEP);
        assert_eq!(props[2].prop_type, PROP_TYPE_TOGGLE);
        assert!(props[2].checked); // Chat keep on
        assert_eq!(props[3].key, PROP_NEPALI_DIGITS);
        assert_eq!(props[3].prop_type, PROP_TYPE_TOGGLE);
        assert!(!props[3].checked); // Nepali Numerals off
        assert_eq!(props[4].key, PROP_FORGET_LAST_LEARNED);
        assert_eq!(props[4].prop_type, PROP_TYPE_NORMAL);
        assert!(!props[4].checked);
        assert_eq!(props[5].key, PROP_CLEAR_LEARNED);
        assert_eq!(props[5].prop_type, PROP_TYPE_NORMAL);
        assert!(!props[5].checked);
        assert_eq!(props[6].key, PROP_RELOAD_LEARNED);
        assert_eq!(props[6].prop_type, PROP_TYPE_NORMAL);
        assert!(!props[6].checked);

        // With chat_keep enabled (default), chat slang stays Latin
        assert_eq!(type_str(&mut st, "lol "), "lol ");

        // Enable Preeti via PropertyActivate
        let (updated, actions) = st.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        let updated = updated.expect("preeti property should update");
        assert!(updated.checked);
        assert!(actions.is_empty());
        assert_eq!(shared.config().output_format, OutputFormat::Preeti);

        // Disable Danda via PropertyActivate
        let (updated, actions) = st.activate_property(PROP_DANDA, PROP_STATE_UNCHECKED);
        let updated = updated.expect("danda property should update");
        assert!(!updated.checked);
        assert!(actions.is_empty());
        assert!(!shared.config().danda);

        // Disable Chat Keep via PropertyActivate and verify live backend updates immediately
        let (updated, actions) = st.activate_property(PROP_CHAT_KEEP, PROP_STATE_UNCHECKED);
        let updated = updated.expect("chat_keep property should update");
        assert!(!updated.checked);
        assert!(actions.is_empty());
        assert!(!shared.config().chat_keep);
        // Switch back to Unicode to check Devanagari conversion of "lol"
        st.activate_property(PROP_PREETI, PROP_STATE_UNCHECKED);
        assert_eq!(type_str(&mut st, "lol "), "लोल ");
        st.activate_property(PROP_PREETI, PROP_STATE_CHECKED);

        // Enable Nepali Numerals via PropertyActivate
        let (updated, actions) = st.activate_property(PROP_NEPALI_DIGITS, PROP_STATE_CHECKED);
        let updated = updated.expect("nepali_digits property should update");
        assert!(updated.checked);
        assert!(actions.is_empty());
        assert!(shared.config().nepali_digits);

        // Persisted to config file
        shared.flush_persistence();
        let reloaded = config::load_from(&cp);
        assert_eq!(reloaded.output_format, OutputFormat::Preeti);
        assert!(!reloaded.danda);
        assert!(reloaded.nepali_digits);
        assert!(!reloaded.chat_keep);

        // Verify plain-language panel labels contain no internal names
        for p in st.panel_properties() {
            for forbidden in ["tlm-ibus", "tlm-desktop", "s2s.tlmw", "TransliterationLM"] {
                assert!(!p.label.contains(forbidden));
                assert!(!p.tooltip.contains(forbidden));
            }
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn clear_learned_property_resets_loaded_engine_disk_and_notifies() {
        let (shared, cp, lp) = mock_shared("clear-loaded", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Learn candidate #3 ("कम्") for "kam"
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");
        let third = st.candidates()[2].clone();
        let (handled, _) = st.process_key_event('3' as u32, 0);
        assert!(handled);

        // Confirm it is promoted in memory and persisted on disk
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], third);
        st.reset();
        shared.flush_persistence();
        assert_eq!(tlm_common::config::load_user_from(&lp), vec![("kam".into(), third.clone())]);

        // Activate "Clear Learned Words" from the IBus panel
        let (updated, actions) = st.activate_property(PROP_CLEAR_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            Action::Notify { title, body } => {
                assert_eq!(title, "Learned words cleared");
                assert!(body.contains("1"));
                for forbidden in ["tlm-ibus", "learned.tsv", "TransliterationLM"] {
                    assert!(!title.contains(forbidden) && !body.contains(forbidden));
                }
            }
            other => panic!("expected Notify action, got {other:?}"),
        }

        // Disk and in-memory engine are both cleared; default ranking is restored
        shared.flush_persistence();
        assert!(tlm_common::config::load_user_from(&lp).is_empty());
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn forget_and_clear_learned_work_while_backend_is_unloaded() {
        let cp = temp_path("clear-unloaded", "cfg");
        let lp = temp_path("clear-unloaded", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        tlm_common::config::save_user_to(
            &lp,
            &[
                ("kam".to_string(), "कम".to_string()),
                ("nepal".to_string(), "नेपाल्".to_string()),
            ],
        );

        let shared = Arc::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        assert!(!shared.is_loaded());

        // Single-word forget updates memory and disk without loading the backend
        assert!(shared.forget("KAM"));
        assert!(!shared.is_loaded());
        shared.flush_persistence();
        assert_eq!(
            tlm_common::config::load_user_from(&lp),
            vec![("nepal".to_string(), "नेपाल्".to_string())]
        );

        // Panel Clear Learned Words clears remaining entries without loading the backend
        let st = IbusEngineState::new(Arc::clone(&shared));
        let (updated, actions) = st.activate_property(PROP_CLEAR_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        assert!(!shared.is_loaded());
        shared.flush_persistence();
        assert!(tlm_common::config::load_user_from(&lp).is_empty());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn external_learned_tsv_edits_hot_reload_and_survive_candidate_picks() {
        let (shared, cp, lp) = mock_shared("hot-reload", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Initial default candidate for "kam" is "काम"
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");
        st.reset();

        // External editor writes custom mappings directly to learned.tsv
        std::fs::write(&lp, "KAM\tकम\npokhara\tपोखरा\n").unwrap();

        // Next typed word picks up the external edit immediately without restarting
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "कम");
        st.reset();

        // External editor adds another word while engine is running, then user picks candidate #2 for "kam"
        std::fs::write(&lp, "kam\tकम\npokhara\tपोखरा\nlalitpur\tललितपुर\n").unwrap();
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let second = st.candidates()[1].clone();
        let (handled, _) = st.process_key_event('2' as u32, 0);
        assert!(handled);
        shared.flush_persistence();

        // Disk file contains BOTH the external edits ("pokhara", "lalitpur") AND the new pick ("kam")
        let on_disk = tlm_common::config::load_user_normalized_from(&lp).0;
        assert!(on_disk.iter().any(|(r, w)| r == "pokhara" && w == "पोखरा"));
        assert!(on_disk
            .iter()
            .any(|(r, w)| r == "lalitpur" && w == "ललितपुर"));
        assert!(on_disk.iter().any(|(r, w)| r == "kam" && w == &second));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn reload_learned_property_reloads_from_disk_and_notifies() {
        let (shared, cp, lp) = mock_shared("reload-prop", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        std::fs::write(&lp, "kam\tकम्\nnepal\tनेपाल\n").unwrap();
        let (updated, actions) = st.activate_property(PROP_RELOAD_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            Action::Notify { title, body } => {
                assert_eq!(title, "Learned words reloaded");
                assert!(body.contains("2"));
                for forbidden in ["tlm-ibus", "learned.tsv", "TransliterationLM"] {
                    assert!(!title.contains(forbidden) && !body.contains(forbidden));
                }
            }
            other => panic!("expected Notify action, got {other:?}"),
        }

        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "कम्");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn per_context_isolation_and_idle_reclamation() {
        let cfg = Config {
            danda: true,
            nepali_digits: false,
            chat_keep: true,
            idle_secs: 0,
            output_format: OutputFormat::Unicode,
        };
        let (shared, cp, lp) = mock_shared("ctx", cfg);
        let mut ctx_a = IbusEngineState::new(Arc::clone(&shared));
        let mut ctx_b = IbusEngineState::new(Arc::clone(&shared));

        for ch in "namas".chars() {
            ctx_a.process_key_event(ch as u32, 0);
        }
        for ch in "nepal".chars() {
            ctx_b.process_key_event(ch as u32, 0);
        }
        assert_eq!(ctx_a.preedit(), "namas");
        assert_eq!(ctx_b.preedit(), "nepal");

        // Idle reclaim must NOT unload while any context has an active preedit
        assert!(!shared.reclaim_if_idle());
        assert!(shared.is_loaded());

        // Resetting ctx_a leaves ctx_b completely untouched
        let actions_a = ctx_a.reset();
        assert!(actions_a.contains(&Action::HidePreedit));
        assert!(ctx_a.preedit().is_empty());
        assert_eq!(ctx_b.preedit(), "nepal");
        assert_eq!(ctx_b.candidates()[0], "नेपाल");

        // Still active in ctx_b, so reclaim still holds off
        assert!(!shared.reclaim_if_idle());

        // Commit ctx_b and verify prev_word is isolated to ctx_b
        let (_, actions_b) = ctx_b.process_key_event(KEY_SPACE, 0);
        assert!(actions_b.contains(&Action::CommitText("नेपाल ".to_string())));
        assert_eq!(ctx_b.prev_word(), Some("नेपाल"));
        assert_eq!(ctx_a.prev_word(), None);

        // Now all contexts have empty preedit, so idle reclaim succeeds
        assert!(shared.reclaim_if_idle());
        assert!(!shared.is_loaded());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn missing_or_unreadable_model_emits_single_plain_language_notification() {
        let cp = temp_path("missing-model", "cfg");
        let lp = temp_path("missing-model", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        // Missing data_dir
        let shared = Arc::new(SharedEngine::new(
            None,
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        let mut st = IbusEngineState::new(shared);

        let (_, actions1) = st.process_key_event('n' as u32, 0);
        let notes1: Vec<_> = actions1
            .iter()
            .filter(|a| matches!(a, Action::Notify { .. }))
            .collect();
        assert_eq!(notes1.len(), 1, "first failure must emit one notification");
        if let Action::Notify { title, body } = &notes1[0] {
            for forbidden in ["tlm-ibus", "s2s.tlmw", "TLM_DATA", "TransliterationLM"] {
                assert!(!title.contains(forbidden) && !body.contains(forbidden));
            }
        }

        // Subsequent keystrokes must not spam additional notifications
        let (_, actions2) = st.process_key_event('e' as u32, 0);
        assert!(
            !actions2.iter().any(|a| matches!(a, Action::Notify { .. })),
            "notification must be rate-limited"
        );

        // Unreadable / nonexistent directory also emits one notification
        let bad_dir = std::env::temp_dir().join(format!("tlm-nonexistent-{}", std::process::id()));
        let shared_bad = Arc::new(SharedEngine::new(
            Some(bad_dir),
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        let mut st_bad = IbusEngineState::new(shared_bad);
        let (_, bad_actions) = st_bad.process_key_event('a' as u32, 0);
        assert_eq!(
            bad_actions
                .iter()
                .filter(|a| matches!(a, Action::Notify { .. }))
                .count(),
            1
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn nepali_digits_toggle_converts_unguarded_digits_and_respects_guards_preeti_and_candidates() {
        let (shared, cp, lp) = mock_shared("digits", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Disabled by default: digits pass through as ASCII
        assert_eq!(type_str(&mut st, "0123456789 "), "0123456789 ");

        // Enable via panel property
        st.activate_property(PROP_NEPALI_DIGITS, PROP_STATE_CHECKED)
            .0
            .expect("PROP_NEPALI_DIGITS should activate");

        // Standalone digits, Nepali dates, decimals, and thousand separators convert without danda
        assert_eq!(type_str(&mut st, "0123456789 "), "०१२३४५६७८९ ");
        assert_eq!(type_str(&mut st, "2082/01/15 "), "२०८२/०१/१५ ");
        assert_eq!(type_str(&mut st, "namaste 100.5 "), "नमस्ते १००.५ ");
        assert_eq!(type_str(&mut st, "1,000 "), "१,००० ");

        // Numpad digits (KP_0..KP_9) convert when unshifted, but stay unhandled when shifted
        let (handled, actions) = st.process_key_event(KEY_KP_0 + 7, 0);
        assert!(handled);
        assert_eq!(actions, vec![Action::CommitText("७".to_string())]);
        let (handled, actions) = st.process_key_event(KEY_KP_0 + 7, MOD_SHIFT_MASK);
        assert!(!handled);
        assert!(actions.is_empty());
        st.process_key_event(KEY_SPACE, 0);

        // Guarded spans and alphanumeric tokens keep ASCII digits
        for guarded in [
            "https://example.com:8080 ",
            "user2026@example.com ",
            "v2 ",
            "v1 ",
            "abc123 ",
            "#2082 ",
            "@user99 ",
            "/2082/01/15 ",
            "foo/123 ",
        ] {
            assert_eq!(type_str(&mut st, guarded), guarded, "guarded digits must stay ASCII: {guarded:?}");
        }

        // Candidate selection 1-5 still takes precedence over numeral conversion
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        let (handled, actions) = st.process_key_event('2' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("कम".to_string())));

        // In Preeti mode, digits stay ASCII because Preeti font maps ASCII digits to ०-९
        st.activate_property(PROP_PREETI, PROP_STATE_CHECKED)
            .0
            .expect("PROP_PREETI should activate");
        assert_eq!(type_str(&mut st, "2082 "), "2082 ");

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn record_pick_returns_without_blocking_on_disk_writes_and_coalesces_bursts() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cp = temp_path("nonblock-pick", "cfg");
        let lp = temp_path("nonblock-pick", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let write_count = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));

        let hook_writes = Arc::clone(&write_count);
        let hook_entered = Arc::clone(&entered);
        let hook_release = Arc::clone(&release);
        let hook: TestWriteHook = Arc::new(move || {
            let n = hook_writes.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                let (lock, cv) = &*hook_entered;
                *lock.lock().unwrap() = true;
                cv.notify_all();

                let (rlock, rcv) = &*hook_release;
                let mut open = rlock.lock().unwrap();
                while !*open {
                    open = rcv.wait(open).unwrap();
                }
            }
        });

        let shared = Arc::new(SharedEngine::with_backend_and_hook(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            Config::default(),
            Some(hook),
        ));

        // First pick triggers the worker and stalls it on the write hook
        let t0 = Instant::now();
        shared.record_pick("kam", "कम");
        assert!(
            t0.elapsed() < Duration::from_millis(50),
            "record_pick must not block on disk writes"
        );

        // Wait until the worker is actually blocked inside the first disk write
        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        // Enqueue a rapid burst of 20 picks while the worker is stalled
        let burst_start = Instant::now();
        for i in 0..20 {
            shared.record_pick(&format!("word{i}"), "शब्द");
        }
        shared.record_pick("kam", "कम्");
        assert!(
            burst_start.elapsed() < Duration::from_millis(50),
            "burst of record_pick calls must not block on stalled persistence worker"
        );

        // Release the write hook and flush
        {
            let (rlock, rcv) = &*release;
            *rlock.lock().unwrap() = true;
            rcv.notify_all();
        }
        shared.flush_persistence();

        // Coalescing should collapse the 21 queued writes into a single follow-up write (total 2)
        let total_writes = write_count.load(Ordering::SeqCst);
        assert!(
            total_writes <= 3,
            "rapid picks should coalesce on the worker, got {total_writes} writes"
        );

        let persisted = tlm_common::config::load_user_from(&lp);
        assert!(persisted.iter().any(|(r, w)| r == "kam" && w == "कम्"));
        assert!(persisted.iter().any(|(r, _)| r == "word19"));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn concurrent_reloads_run_once_and_reclaim_holds_off_while_loading() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cp = temp_path("concurrent-load", "cfg");
        let lp = temp_path("concurrent-load", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let load_calls = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));

        let l_calls = Arc::clone(&load_calls);
        let l_entered = Arc::clone(&entered);
        let l_release = Arc::clone(&release);
        let loader: TestLoader = Arc::new(move || {
            l_calls.fetch_add(1, Ordering::SeqCst);
            {
                let (lock, cv) = &*l_entered;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            {
                let (rlock, rcv) = &*l_release;
                let mut open = rlock.lock().unwrap();
                while !*open {
                    open = rcv.wait(open).unwrap();
                }
            }
            Ok(EngineBackend::Mock(MockEngine::new()))
        });

        let cfg = Config {
            danda: true,
            nepali_digits: false,
            chat_keep: true,
            idle_secs: 0,
            output_format: OutputFormat::Unicode,
        };
        let shared = Arc::new(SharedEngine::with_loader(
            loader,
            cp.clone(),
            lp.clone(),
            cfg,
        ));

        let mut handles = Vec::new();
        for _ in 0..3 {
            let s = Arc::clone(&shared);
            handles.push(std::thread::spawn(move || {
                let mut st = IbusEngineState::new(s);
                for ch in "kam".chars() {
                    st.process_key_event(ch as u32, 0);
                }
                let top = st.candidates().first().cloned();
                st.reset();
                top
            }));
        }

        // Wait until one thread has entered the loader
        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        // While the model is loading:
        // 1. panel_properties() must return immediately without waiting for load_dir
        let t_props = Instant::now();
        let props = shared.panel_properties();
        assert_eq!(props.len(), 7);
        assert!(
            t_props.elapsed() < Duration::from_millis(50),
            "panel_properties must not block during model reload"
        );

        // 2. reclaim_if_idle() must skip active loads
        assert!(!shared.reclaim_if_idle());

        // 3. A pick recorded mid-load must be replayed once the model finishes loading
        shared.record_pick("kam", "कम्");

        // Release the loader so all 3 waiting threads proceed
        {
            let (rlock, rcv) = &*release;
            *rlock.lock().unwrap() = true;
            rcv.notify_all();
        }

        for h in handles {
            let top = h.join().unwrap();
            assert_eq!(
                top.as_deref(),
                Some("कम्"),
                "mid-load pick must be replayed onto the loaded backend"
            );
        }

        assert_eq!(
            load_calls.load(Ordering::SeqCst),
            1,
            "concurrent reloads must execute the loader exactly once"
        );
        assert!(shared.is_loaded());

        // After all contexts reset and loading finished, idle reclaim succeeds
        assert!(shared.reclaim_if_idle());
        assert!(!shared.is_loaded());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn concurrent_load_failure_wakes_waiters_with_single_notification() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cp = temp_path("concurrent-fail", "cfg");
        let lp = temp_path("concurrent-fail", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let load_calls = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));

        let l_calls = Arc::clone(&load_calls);
        let l_entered = Arc::clone(&entered);
        let l_release = Arc::clone(&release);
        let loader: TestLoader = Arc::new(move || {
            l_calls.fetch_add(1, Ordering::SeqCst);
            {
                let (lock, cv) = &*l_entered;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            {
                let (rlock, rcv) = &*l_release;
                let mut open = rlock.lock().unwrap();
                while !*open {
                    open = rcv.wait(open).unwrap();
                }
            }
            Err("simulated load failure".to_string())
        });

        let shared = Arc::new(SharedEngine::with_loader(
            loader,
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));

        let mut handles = Vec::new();
        for _ in 0..2 {
            let s = Arc::clone(&shared);
            handles.push(std::thread::spawn(move || {
                let mut st = IbusEngineState::new(s);
                let (_, actions) = st.process_key_event('n' as u32, 0);
                actions
                    .iter()
                    .filter(|a| matches!(a, Action::Notify { .. }))
                    .count()
            }));
        }

        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }
        // Give the second thread a moment to enter the Condvar wait
        std::thread::sleep(Duration::from_millis(15));
        {
            let (rlock, rcv) = &*release;
            *rlock.lock().unwrap() = true;
            rcv.notify_all();
        }

        let total_notes: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert_eq!(load_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            total_notes, 1,
            "failed concurrent reload must emit exactly one notification"
        );
        assert!(!shared.is_loaded());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn drop_flushes_dirty_snapshots_when_worker_channel_is_closed() {
        let cp = temp_path("drop-fallback", "cfg");
        let lp = temp_path("drop-fallback", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        {
            let shared = SharedEngine::with_backend(
                EngineBackend::Mock(MockEngine::new()),
                cp.clone(),
                lp.clone(),
                Config::default(),
            );
            // Simulate a closed persistence channel before final edits
            shared.inner.lock().unwrap().persist_tx = None;
            shared.record_pick("kam", "कम्");
            shared.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        }

        let persisted_user = tlm_common::config::load_user_from(&lp);
        assert!(persisted_user.iter().any(|(r, w)| r == "kam" && w == "कम्"));
        let persisted_cfg = config::load_from(&cp);
        assert_eq!(persisted_cfg.output_format, OutputFormat::Preeti);

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn latency_large_learned_tsv_commit_and_panel_properties_during_reload() {
        let cp = temp_path("latency", "cfg");
        let lp = temp_path("latency", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        // Pre-populate a large learned.tsv (5,000 entries)
        let mut large_entries = Vec::with_capacity(5_000);
        for i in 0..5_000 {
            large_entries.push((format!("word{i:04}"), format!("शब्द{i:04}")));
        }
        tlm_common::config::save_user_to(&lp, &large_entries);

        let shared = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        let mut st = IbusEngineState::new(Arc::clone(&shared));
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }

        let commit_start = Instant::now();
        let (handled, _) = st.process_key_event('3' as u32, 0);
        let commit_elapsed = commit_start.elapsed();
        assert!(handled);
        assert!(
            commit_elapsed < Duration::from_millis(25),
            "commit_index with 5,000 learned entries should not block on disk write (took {commit_elapsed:?})"
        );
        shared.flush_persistence();

        // Measure panel_properties() latency during a simulated 150 ms model reload
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let l_entered = Arc::clone(&entered);
        let slow_loader: TestLoader = Arc::new(move || {
            {
                let (lock, cv) = &*l_entered;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            std::thread::sleep(Duration::from_millis(150));
            Ok(EngineBackend::Mock(MockEngine::new()))
        });

        let reload_shared = Arc::new(SharedEngine::with_loader(
            slow_loader,
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));
        let bg_shared = Arc::clone(&reload_shared);
        let reload_thread = std::thread::spawn(move || {
            let mut bg_state = IbusEngineState::new(bg_shared);
            bg_state.process_key_event('k' as u32, 0);
        });

        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        let props_start = Instant::now();
        let props = reload_shared.panel_properties();
        let props_elapsed = props_start.elapsed();
        assert_eq!(props.len(), 7);
        assert!(
            props_elapsed < Duration::from_millis(25),
            "panel_properties during 150ms reload must not block on loader (took {props_elapsed:?})"
        );

        reload_thread.join().unwrap();

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn concurrent_inference_panel_callbacks_and_idle_reclaim_guard() {
        let cp = temp_path("concurrent-infer", "cfg");
        let lp = temp_path("concurrent-infer", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let h_entered = Arc::clone(&entered);
        let h_release = Arc::clone(&release);
        let hook: TestSuggestHook = Arc::new(move |roman: &str| {
            if roman == "namaste" {
                {
                    let (lock, cv) = &*h_entered;
                    *lock.lock().unwrap() = true;
                    cv.notify_all();
                }
                {
                    let (rlock, rcv) = &*h_release;
                    let mut open = rlock.lock().unwrap();
                    while !*open {
                        open = rcv.wait(open).unwrap();
                    }
                }
            }
        });

        let cfg = Config {
            danda: true,
            nepali_digits: false,
            chat_keep: true,
            idle_secs: 0,
            output_format: OutputFormat::Unicode,
        };
        let shared = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new().with_suggest_hook(hook)),
            cp.clone(),
            lp.clone(),
            cfg,
        ));

        let slow_shared = Arc::clone(&shared);
        let slow_thread = std::thread::spawn(move || {
            slow_shared.suggest_for_preedit("namaste", None).unwrap()
        });

        // Wait until slow_thread is actively inside suggest_with_context
        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        // 1. Concurrent inference from another context runs in parallel without blocking
        let t_suggest = Instant::now();
        let cands = shared.suggest_for_preedit("nepal", None).unwrap();
        assert_eq!(cands[0], "नेपाल");
        assert!(
            t_suggest.elapsed() < Duration::from_millis(50),
            "concurrent suggest_for_preedit must not block on another context's inference"
        );

        // 2. panel_properties() returns immediately without blocking on inference
        let t_props = Instant::now();
        let props = shared.panel_properties();
        assert_eq!(props.len(), 7);
        assert!(
            t_props.elapsed() < Duration::from_millis(50),
            "panel_properties must not block during inference"
        );

        // 3. activate_property() for config and chat_keep returns immediately and updates live backend
        let t_preeti = Instant::now();
        let (updated_preeti, _) = shared.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        assert!(updated_preeti.is_some_and(|p| p.checked));
        assert!(t_preeti.elapsed() < Duration::from_millis(50));

        let t_chat = Instant::now();
        let (updated_chat, _) = shared.activate_property(PROP_CHAT_KEEP, PROP_STATE_UNCHECKED);
        assert!(updated_chat.is_some_and(|p| !p.checked));
        assert!(t_chat.elapsed() < Duration::from_millis(50));
        // Live backend immediately reflects chat_keep=false while first context is still in inference
        let lol_cands = shared.suggest_for_preedit("lol", None).unwrap();
        assert_eq!(lol_cands[0], "लोल");

        // 4. reclaim_if_idle() must hold off while an inference reader holds the backend Arc
        // (even though active_preedits == 0 and idle_secs == 0)
        assert!(!shared.reclaim_if_idle());
        assert!(shared.is_loaded());

        // Release the blocked inference reader
        {
            let (rlock, rcv) = &*release;
            *rlock.lock().unwrap() = true;
            rcv.notify_all();
        }
        let slow_cands = slow_thread.join().unwrap();
        assert_eq!(slow_cands[0], "नमस्ते");

        // Once all readers drop their backend Arc, idle reclamation succeeds
        assert!(shared.reclaim_if_idle());
        assert!(!shared.is_loaded());

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn multi_page_navigation_and_page_relative_selection() {
        let (shared, cp, lp) = mock_shared("paging", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        for ch in "bahu".chars() {
            let (handled, _) = st.process_key_event(ch as u32, 0);
            assert!(handled);
        }
        assert_eq!(st.candidates().len(), 12);
        assert_eq!(st.cursor(), 0);

        // PageDown jumps by PAGE_SIZE = 5 across pages with wraparound: 0 -> 5 -> 10 -> 0
        let (handled, _) = st.process_key_event(KEY_PAGE_DOWN, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 5);

        let (handled, _) = st.process_key_event(KEY_PAGE_DOWN, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 10);

        let (handled, _) = st.process_key_event(KEY_PAGE_DOWN, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 0);

        // PageUp jumps backwards by page with wraparound: 0 -> 10 -> 5 -> 0
        let (handled, _) = st.process_key_event(KEY_PAGE_UP, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 10);

        let _ = st.page_up();
        assert_eq!(st.cursor(), 5);

        let _ = st.page_down();
        assert_eq!(st.cursor(), 10);

        // Tab steps forward by 1 and Shift+Tab (both KEY_TAB+SHIFT and KEY_ISO_LEFT_TAB) steps back by 1
        let (handled, _) = st.process_key_event(KEY_TAB, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 11);

        let (handled, _) = st.process_key_event(KEY_TAB, 0);
        assert!(handled);
        assert_eq!(st.cursor(), 0);

        let (handled, _) = st.process_key_event(KEY_TAB, MOD_SHIFT_MASK);
        assert!(handled);
        assert_eq!(st.cursor(), 11);

        let (handled, _) = st.process_key_event(KEY_ISO_LEFT_TAB, MOD_SHIFT_MASK);
        assert!(handled);
        assert_eq!(st.cursor(), 10);

        // On page 2 (cursor 5..10), pressing '2' commits global index 6 ("बहु7") and learns it
        let _ = st.page_up();
        assert_eq!(st.cursor(), 5);
        let (handled, actions) = st.process_key_event('2' as u32, 0);
        assert!(handled);
        assert!(actions.contains(&Action::CommitText("बहु7".to_string())));

        // Retype "bahu": "बहु7" is promoted to index 0; jump to page 3 (start=10) and click slot 1 (global idx 11)
        for ch in "bahu".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "बहु7");
        let _ = st.page_down();
        let _ = st.page_down();
        assert_eq!(st.cursor(), 10);
        let expected_last = st.candidates()[11].clone();
        let click_actions = st.candidate_clicked(1);
        assert!(click_actions.contains(&Action::CommitText(expected_last)));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn version_ordered_learned_word_updates_handle_out_of_order_and_concurrent_mutations() {
        let (shared, cp, lp) = mock_shared("versioned-user", Config::default());

        // Part 1: Deterministic out-of-order apply_user_update delivery
        let (u1, u2, u3) = {
            let mut inner = shared.inner.lock().unwrap();
            let u1 = shared.record_pick_locked(&mut inner, "kam", "कम").unwrap();
            let u2 = shared.record_pick_locked(&mut inner, "kam", "कम्").unwrap();
            let u3 = shared
                .record_pick_locked(&mut inner, "nepal", "नेपाल्")
                .unwrap();
            (u1, u2, u3)
        };

        // Deliver v3 first (gap from v0 -> v3 triggers snapshot resync)
        shared.apply_user_update(u3);
        assert_eq!(shared.suggest_for_preedit("kam", None).unwrap()[0], "कम्");
        assert_eq!(
            shared.suggest_for_preedit("nepal", None).unwrap()[0],
            "नेपाल्"
        );

        // Stale v1 and v2 arriving afterwards must be ignored (must not revert "kam" to "कम")
        shared.apply_user_update(u1);
        shared.apply_user_update(u2);
        assert_eq!(shared.suggest_for_preedit("kam", None).unwrap()[0], "कम्");
        assert_eq!(
            shared.suggest_for_preedit("nepal", None).unwrap()[0],
            "नेपाल्"
        );

        // Out-of-order forget (v4) followed by learn (v5): deliver v5 first, then stale v4
        let (u4, u5) = {
            let mut inner = shared.inner.lock().unwrap();
            let (removed, u4) = shared.forget_locked(&mut inner, "nepal");
            assert!(removed);
            let u5 = shared.record_pick_locked(&mut inner, "ram", "रम").unwrap();
            (u4.unwrap(), u5)
        };
        shared.apply_user_update(u5);
        shared.apply_user_update(u4);
        assert_eq!(
            shared.suggest_for_preedit("nepal", None).unwrap()[0],
            "नेपाल"
        );
        assert_eq!(shared.suggest_for_preedit("ram", None).unwrap()[0], "रम");

        // Out-of-order learn (v6) followed by clear (v7): deliver v7 first, then stale v6
        let (u6, u7) = {
            let mut inner = shared.inner.lock().unwrap();
            let u6 = shared.record_pick_locked(&mut inner, "kam", "कम").unwrap();
            let (_, u7) = shared.clear_learned_locked(&mut inner);
            (u6, u7.unwrap())
        };
        shared.apply_user_update(u7);
        shared.apply_user_update(u6);
        assert_eq!(shared.suggest_for_preedit("kam", None).unwrap()[0], "काम");
        assert_eq!(shared.suggest_for_preedit("ram", None).unwrap()[0], "राम");

        // Part 2: Concurrent writers and readers converge to exact inner.user_version
        let mut handles = Vec::new();
        for tid in 0..4 {
            let s = Arc::clone(&shared);
            handles.push(std::thread::spawn(move || {
                for step in 0..25 {
                    match (tid + step) % 4 {
                        0 => s.record_pick("kam", "कम्"),
                        1 => {
                            let _ = s.forget("kam");
                        }
                        2 => s.record_pick("nepal", "नेपाल्"),
                        _ => {
                            let _ = s.suggest_for_preedit("kam", None).unwrap();
                        }
                    }
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let (expected_version, expected_user, backend) = {
            let inner = shared.inner.lock().unwrap();
            (
                inner.user_version,
                inner.user.clone(),
                Arc::clone(inner.backend.as_ref().unwrap()),
            )
        };
        let vb = backend.read().unwrap();
        assert_eq!(vb.user_version, expected_version);
        drop(vb);

        for (roman, expected_top) in [
            (
                "kam",
                expected_user
                    .iter()
                    .find(|(r, _)| r == "kam")
                    .map(|(_, w)| w.as_str())
                    .unwrap_or("काम"),
            ),
            (
                "nepal",
                expected_user
                    .iter()
                    .find(|(r, _)| r == "nepal")
                    .map(|(_, w)| w.as_str())
                    .unwrap_or("नेपाल"),
            ),
        ] {
            assert_eq!(
                shared.suggest_for_preedit(roman, None).unwrap()[0],
                expected_top
            );
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn set_content_type_bypasses_sensitive_fields_and_restores_free_form() {
        let cfg = Config {
            danda: true,
            nepali_digits: true,
            chat_keep: true,
            idle_secs: 30,
            output_format: OutputFormat::Unicode,
        };
        let (shared, cp, lp) = mock_shared("content-type", cfg);
        let mut st = IbusEngineState::new(shared);

        for (purpose, hints) in [
            (INPUT_PURPOSE_PASSWORD, INPUT_HINT_NONE),
            (INPUT_PURPOSE_PIN, INPUT_HINT_NONE),
            (INPUT_PURPOSE_URL, INPUT_HINT_NONE),
            (INPUT_PURPOSE_EMAIL, INPUT_HINT_NONE),
            (INPUT_PURPOSE_FREE_FORM, INPUT_HINT_PRIVATE),
        ] {
            // Start an active preedit first
            for ch in "namaste".chars() {
                let (handled, _) = st.process_key_event(ch as u32, 0);
                assert!(handled);
            }
            assert_eq!(st.preedit(), "namaste");
            assert!(!st.candidates().is_empty());

            // Switching to a sensitive content type clears preedit and lookup table
            let actions = st.set_content_type(purpose, hints);
            assert!(actions.contains(&Action::HidePreedit));
            assert!(actions.contains(&Action::HideLookupTable));
            assert!(st.preedit().is_empty());
            assert!(st.candidates().is_empty());

            // Keystrokes (letters, digits, punctuation) pass through raw
            for ch in "namaste 123.".chars() {
                let (handled, key_actions) = st.process_key_event(ch as u32, 0);
                assert!(
                    !handled,
                    "purpose={purpose} hints={hints} must bypass keystroke {ch:?}"
                );
                assert!(key_actions.is_empty());
            }

            // Switching back to FREE_FORM restores normal transliteration
            let restore_actions = st.set_content_type(INPUT_PURPOSE_FREE_FORM, INPUT_HINT_NONE);
            assert!(restore_actions.is_empty());
            assert_eq!(type_str(&mut st, "namaste "), "नमस्ते ");
        }

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn latency_panel_properties_and_concurrent_suggest_during_slow_inference() {
        let cp = temp_path("latency-inference", "cfg");
        let lp = temp_path("latency-inference", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let h_entered = Arc::clone(&entered);
        let hook: TestSuggestHook = Arc::new(move |roman: &str| {
            if roman == "namaste" {
                let (lock, cv) = &*h_entered;
                *lock.lock().unwrap() = true;
                cv.notify_all();
                std::thread::sleep(Duration::from_millis(150));
            }
        });

        let shared = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new().with_suggest_hook(hook)),
            cp.clone(),
            lp.clone(),
            Config::default(),
        ));

        let slow_shared = Arc::clone(&shared);
        let slow_thread = std::thread::spawn(move || {
            slow_shared.suggest_for_preedit("namaste", None).unwrap()
        });

        {
            let (lock, cv) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        let props_start = Instant::now();
        let props = shared.panel_properties();
        let props_elapsed = props_start.elapsed();
        assert_eq!(props.len(), 7);

        let suggest_start = Instant::now();
        let cands = shared.suggest_for_preedit("nepal", None).unwrap();
        let suggest_elapsed = suggest_start.elapsed();
        assert_eq!(cands[0], "नेपाल");

        let slow_cands = slow_thread.join().unwrap();
        assert_eq!(slow_cands[0], "नमस्ते");

        assert!(
            props_elapsed < Duration::from_millis(25),
            "panel_properties must not block during slow inference (took {props_elapsed:?})"
        );
        assert!(
            suggest_elapsed < Duration::from_millis(25),
            "second suggest_for_preedit must not block during slow inference (took {suggest_elapsed:?})"
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn external_edits_to_config_and_learned_reload_on_focus_in_and_survive_panel_toggle() {
        let cp = temp_path("live-sync", "cfg");
        let lp = temp_path("live-sync", "tsv");
        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);

        std::fs::write(
            &cp,
            "excluded_apps=kitty\ndanda=1\nchat_keep=1\nnepali_digits=0\noutput_format=unicode\n",
        )
        .unwrap();
        tlm_common::config::save_user_to(&lp, &[("kam".into(), "कम".into())]);

        let initial_cfg = config::load_from(&cp);
        let shared = Arc::new(SharedEngine::with_backend(
            EngineBackend::Mock(MockEngine::new()),
            cp.clone(),
            lp.clone(),
            initial_cfg,
        ));
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Initial state: chat_keep is on ("lol" stays Latin) and "kam" promotes "कम"
        assert_eq!(type_str(&mut st, "lol "), "lol ");
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "कम");
        st.reset();

        // Simulate external edits to both config and learned.tsv
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            &cp,
            "excluded_apps=kitty\ndanda=0\nchat_keep=0\nnepali_digits=1\noutput_format=unicode\n# external edit\n",
        )
        .unwrap();
        tlm_common::config::save_user_to(
            &lp,
            &[
                ("kam".into(), "कम्".into()),
                ("nepal".into(), "नेपाल्".into()),
            ],
        );

        // focus_in reloads both files and returns refreshed panel properties
        let props = st.focus_in();
        assert!(!props.iter().find(|p| p.key == PROP_DANDA).unwrap().checked);
        assert!(!props.iter().find(|p| p.key == PROP_CHAT_KEEP).unwrap().checked);
        assert!(props.iter().find(|p| p.key == PROP_NEPALI_DIGITS).unwrap().checked);

        // Live backend reflects reloaded chat_keep=false and updated learned.tsv entries
        assert_eq!(type_str(&mut st, "lol "), "लोल ");
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "कम्");
        st.reset();
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "नेपाल्");
        st.reset();

        // Another external config edit happens before a panel toggle (without focus_in)
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            &cp,
            "excluded_apps=kitty\ndanda=1\nchat_keep=0\nnepali_digits=1\noutput_format=unicode\n# external edit 2\n",
        )
        .unwrap();

        // Toggling Preeti must reload first so external danda=1 and excluded_apps=kitty are preserved
        let (updated, _) = st.activate_property(PROP_PREETI, PROP_STATE_CHECKED);
        assert!(updated.unwrap().checked);
        shared.flush_persistence();

        let persisted = config::load_from(&cp);
        assert_eq!(persisted.output_format, OutputFormat::Preeti);
        assert!(persisted.danda, "external danda=1 must not be overwritten");
        assert!(!persisted.chat_keep);
        assert!(persisted.nepali_digits);
        let raw_cfg = std::fs::read_to_string(&cp).unwrap();
        assert!(raw_cfg.contains("excluded_apps=kitty"));

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn forget_last_learned_property_removes_only_most_recent_word_and_notifies() {
        let (shared, cp, lp) = mock_shared("forget-last", Config::default());
        let mut st = IbusEngineState::new(Arc::clone(&shared));

        // Learn "nepal" -> "नेपाल्" first, then "kam" -> "कम्"
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        st.process_key_event('2' as u32, 0);
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        st.process_key_event('3' as u32, 0);
        shared.flush_persistence();

        assert_eq!(
            tlm_common::config::load_user_from(&lp),
            vec![
                ("nepal".to_string(), "नेपाल्".to_string()),
                ("kam".to_string(), "कम्".to_string()),
            ]
        );

        // Activate "Forget Last Learned Word": removes only "kam", preserving "nepal"
        let (updated, actions) =
            st.activate_property(PROP_FORGET_LAST_LEARNED, PROP_STATE_UNCHECKED);
        assert!(updated.is_none());
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            Action::Notify { title, body } => {
                assert_eq!(title, "Learned word forgotten");
                assert!(body.contains("kam"));
                assert!(body.contains("कम्"));
                for forbidden in ["tlm-ibus", "learned.tsv", "TransliterationLM"] {
                    assert!(!title.contains(forbidden) && !body.contains(forbidden));
                }
            }
            other => panic!("expected Notify action, got {other:?}"),
        }
        shared.flush_persistence();

        assert_eq!(
            tlm_common::config::load_user_from(&lp),
            vec![("nepal".to_string(), "नेपाल्".to_string())]
        );

        // "kam" reverts to default candidate #1 ("काम"), while "nepal" remains promoted ("नेपाल्")
        for ch in "kam".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "काम");
        st.reset();
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.candidates()[0], "नेपाल्");
        st.reset();

        // Activating again forgets "nepal", and a third time reports empty cleanly
        st.activate_property(PROP_FORGET_LAST_LEARNED, PROP_STATE_UNCHECKED);
        shared.flush_persistence();
        assert!(tlm_common::config::load_user_from(&lp).is_empty());

        let (_, empty_actions) =
            st.activate_property(PROP_FORGET_LAST_LEARNED, PROP_STATE_UNCHECKED);
        assert_eq!(
            empty_actions,
            vec![Action::Notify {
                title: "Learned word forgotten".to_string(),
                body: "No learned words were saved.".to_string(),
            }]
        );

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }

    #[test]
    fn mid_preedit_cursor_editing_and_boundary_exit() {
        let (shared, cp, lp) = mock_shared("cursor", Config::default());
        let mut st = IbusEngineState::new(shared);

        // Type "nmaste" (typo missing 'a' after 'n')
        for ch in "nmaste".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.preedit(), "nmaste");
        assert_eq!(st.preedit_cursor(), 6);

        // Home moves cursor to 0, Right moves to 1, inserting 'a' fixes to "namaste"
        let (handled, actions) = st.process_key_event(KEY_HOME, 0);
        assert!(handled);
        assert_eq!(st.preedit_cursor(), 0);
        assert!(actions.contains(&Action::UpdatePreedit {
            text: "nmaste".to_string(),
            cursor: 0,
        }));

        let (handled, actions) = st.process_key_event(KEY_RIGHT, 0);
        assert!(handled);
        assert_eq!(st.preedit_cursor(), 1);
        assert!(actions.contains(&Action::UpdatePreedit {
            text: "nmaste".to_string(),
            cursor: 1,
        }));

        let (handled, actions) = st.process_key_event('a' as u32, 0);
        assert!(handled);
        assert_eq!(st.preedit(), "namaste");
        assert_eq!(st.preedit_cursor(), 2);
        assert_eq!(st.candidates()[0], "नमस्ते");
        assert!(actions.contains(&Action::UpdatePreedit {
            text: "namaste".to_string(),
            cursor: 2,
        }));

        // End moves to 7; Left x2 moves to 5; Delete removes 't'; Backspace removes 's'
        let (handled, _) = st.process_key_event(KEY_END, 0);
        assert!(handled);
        assert_eq!(st.preedit_cursor(), 7);
        st.process_key_event(KEY_LEFT, 0);
        st.process_key_event(KEY_LEFT, 0);
        assert_eq!(st.preedit_cursor(), 5);

        let (handled, _) = st.process_key_event(KEY_DELETE, 0);
        assert!(handled);
        assert_eq!(st.preedit(), "namase");
        assert_eq!(st.preedit_cursor(), 5);

        let (handled, _) = st.process_key_event(KEY_BACKSPACE, 0);
        assert!(handled);
        assert_eq!(st.preedit(), "namae");
        assert_eq!(st.preedit_cursor(), 4);

        // Fix back to "namaste" and exit by arrowing left past index 0
        st.process_key_event('s' as u32, 0);
        st.process_key_event('t' as u32, 0);
        assert_eq!(st.preedit(), "namaste");
        st.process_key_event(KEY_HOME, 0);
        let (handled, actions) = st.process_key_event(KEY_LEFT, 0);
        assert!(!handled, "arrowing left past index 0 must hand control back to host app");
        assert!(actions.contains(&Action::CommitText("नमस्ते".to_string())));
        assert!(actions.contains(&Action::HidePreedit));
        assert!(actions.contains(&Action::HideLookupTable));
        assert!(st.preedit().is_empty());
        assert_eq!(st.preedit_cursor(), 0);

        // Exit by arrowing right past end of word
        for ch in "nepal".chars() {
            st.process_key_event(ch as u32, 0);
        }
        assert_eq!(st.preedit_cursor(), 5);
        let (handled, actions) = st.process_key_event(KEY_RIGHT, 0);
        assert!(!handled, "arrowing right past end must hand control back to host app");
        assert!(actions.contains(&Action::CommitText("नेपाल".to_string())));
        assert!(st.preedit().is_empty());
        assert_eq!(st.preedit_cursor(), 0);

        let _ = std::fs::remove_file(&cp);
        let _ = std::fs::remove_file(&lp);
    }
}
