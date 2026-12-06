//! Opt-in native acceptance fixture and receipts, absent from ordinary builds.
//! Seed via the production executor before creating any window; no renderer can
//! choose seed paths or inject recovery authority. Never overwrite fixture files.
use super::model::RecoverySnapshot;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
use tauri::{ipc::Channel, Manager};

static LOG: Mutex<()> = Mutex::new(());
static REGISTRATION: AtomicU64 = AtomicU64::new(1);

fn directory() -> Option<PathBuf> {
    std::env::var_os("TAURI_E2E_FILE_RECOVERY_DIR").map(PathBuf::from)
}

fn record(value: serde_json::Value) {
    let Some(directory) = directory() else { return };
    let _guard = LOG.lock().unwrap();
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("channels.jsonl"))?;
        serde_json::to_writer(&mut file, &value)?;
        file.write_all(b"\n")
    })();
    if let Err(error) = result {
        eprintln!("recovery acceptance receipt failed: {error}");
    }
}

pub(crate) fn released(label: &str, session: &str, token: u64) {
    record(
        serde_json::json!({"event":"unsubscribe", "pid":std::process::id(),
        "label":label, "session":session, "token":token.to_string()}),
    );
}

/// Own the actual CommandArg channel. The drop receipt follows destruction of
/// its final wrapper-owned reference, including Tauri's WebView send/drop closures.
pub(super) struct ObservedChannel {
    channel: Option<Channel<RecoverySnapshot>>,
    registration: u64,
}

impl ObservedChannel {
    pub(super) fn new(
        channel: Channel<RecoverySnapshot>,
        label: &str,
        session: &str,
        token: u64,
    ) -> Self {
        let registration = REGISTRATION.fetch_add(1, Ordering::Relaxed);
        record(
            serde_json::json!({"event":"received", "pid":std::process::id(),
            "registration":registration.to_string(), "label":label, "session":session,
            "token":token.to_string(), "channel":channel.id()}),
        );
        Self {
            channel: Some(channel),
            registration,
        }
    }
    pub(super) fn send(&self, snapshot: RecoverySnapshot) -> tauri::Result<()> {
        let channel = self.channel.as_ref().unwrap();
        record(serde_json::json!({"event":"send", "pid":std::process::id(),
            "registration":self.registration.to_string(), "revision":snapshot.revision.to_string()}));
        channel.send(snapshot)
    }
}

impl Drop for ObservedChannel {
    fn drop(&mut self) {
        let channel = self.channel.take().unwrap();
        drop(channel);
        record(
            serde_json::json!({"event":"dropped", "pid":std::process::id(),
            "registration":self.registration.to_string()}),
        );
    }
}

/// The platform seed, at the app's recovery storage.
pub(crate) fn seed(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    explorer_platform::files::recovery::native_probe::seed(|| {
        Ok(app.path().app_local_data_dir()?.join("file-recovery"))
    })
}
