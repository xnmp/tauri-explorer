//! The app's picker window for the FileChooser portal backend (Linux).
//!
//! The D-Bus service, its option parsing and its idle lifetime are the
//! platform's (`explorer_platform::portal`, #2155). This module is its
//! [`PickerHost`]: it pops a lightweight picker window (address bar + miller
//! columns), attaches it to the requester's window, and resolves the request
//! when the window answers through `picker_respond` or is destroyed. The module
//! is gated to Linux at the `mod` declaration in lib.rs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::AppHandle;

pub use explorer_platform::portal::ClaimedName;
use explorer_platform::portal::{
    PickerFuture, PickerHost, PickerOutcome, PickerRequest, ServiceHold,
};
pub use explorer_platform::portal_mode::is_portal_mode;

mod parent;

type PendingMap = Mutex<HashMap<String, tokio::sync::oneshot::Sender<PickerOutcome>>>;

static PENDING: OnceLock<PendingMap> = OnceLock::new();
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static PendingMap {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Frontend → backend: the picker window's verdict.
pub async fn picker_respond(token: String, paths: Vec<String>, cancelled: bool) {
    resolve(&token, PickerOutcome { cancelled, paths });
}

fn resolve(token: &str, outcome: PickerOutcome) {
    let sender = pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(token);
    if let Some(tx) = sender {
        let _ = tx.send(outcome);
    }
}

/// Opens picker windows for the platform's portal service.
struct PickerWindows {
    app: AppHandle,
}

impl PickerHost for PickerWindows {
    fn open(&self, request: PickerRequest, window: ServiceHold) -> PickerFuture {
        let app = self.app.clone();
        Box::pin(async move { run_picker(&app, window, request).await })
    }

    fn exit(&self) {
        self.app.exit(0);
    }
}

/// Open a picker window and wait for the user's verdict. `window_hold` lives
/// until the window is destroyed.
async fn run_picker(
    app: &AppHandle,
    window_hold: ServiceHold,
    req: PickerRequest,
) -> PickerOutcome {
    let token = format!(
        "picker-{}-{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::SeqCst)
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(token.clone(), tx);

    let mut query = format!(
        "picker={}&token={}&multiple={}&directory={}",
        req.mode.as_str(),
        token,
        req.multiple as u8,
        req.directory as u8
    );
    if let Some(folder) = &req.current_folder {
        query.push_str(&format!("&folder={}", urlencode(folder)));
    }
    if let Some(name) = &req.current_name {
        query.push_str(&format!("&name={}", urlencode(name)));
    }
    if !req.title.is_empty() {
        query.push_str(&format!("&title={}", urlencode(&req.title)));
    }

    let app_for_window = app.clone();
    let window_token = token.clone();
    let title = if req.title.is_empty() {
        "Select".to_string()
    } else {
        req.title.clone()
    };
    let main_thread_result = app.run_on_main_thread(move || {
        let url = format!("/?{}", query);
        let built = tauri::WebviewWindowBuilder::new(
            &app_for_window,
            window_token.clone(),
            tauri::WebviewUrl::App(url.into()),
        )
        .title(title)
        .visible(false)
        .inner_size(900.0, 560.0)
        .center()
        .decorations(false)
        .accept_first_mouse(true)
        .build();

        match built {
            Ok(window) => {
                if let Ok(native) = window.gtk_window() {
                    if let Err(error) = parent::attach(&native, &req.parent_window) {
                        log::warn!("portal: could not attach picker to source window: {error}");
                    }
                }
                // Closing the window without choosing = cancel.
                let close_token = window_token.clone();
                let window_hold = Mutex::new(Some(window_hold));
                window.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::Destroyed) {
                        window_hold.lock().unwrap_or_else(|p| p.into_inner()).take();
                        resolve(&close_token, PickerOutcome::cancelled());
                    }
                });
                if let Err(error) = window.show() {
                    log::error!("portal: could not show picker: {error}");
                    resolve(&window_token, PickerOutcome::cancelled());
                    let _ = window.destroy();
                }
            }
            Err(e) => {
                log::error!("portal: failed to create picker window: {e}");
                resolve(&window_token, PickerOutcome::cancelled());
            }
        }
    });
    if main_thread_result.is_err() {
        resolve(&token, PickerOutcome::cancelled());
    }

    let outcome = rx.await.unwrap_or_else(|_| PickerOutcome::cancelled());

    // Destroy rather than close: the verdict is in, and a close request
    // could be vetoed and leave a window holding the process.
    if let Some(window) = tauri::Manager::get_webview_window(app, &token) {
        let _ = window.destroy();
    }
    outcome
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Own the portal bus name before `tauri::Builder::build` (#1995; see
/// `explorer_platform::portal::claim_bus_name`), on Tauri's runtime.
pub fn claim_bus_name() -> Result<ClaimedName, impl std::fmt::Display> {
    tauri::async_runtime::block_on(explorer_platform::portal::claim_bus_name())
}

/// Serve requests on the claimed name with picker windows until the service
/// has been idle for its timeout. Called from setup() when running with
/// --file-chooser-portal.
pub fn start_portal_service(app: &AppHandle, claimed: ClaimedName) {
    explorer_platform::portal::start_portal_service(
        Arc::new(PickerWindows { app: app.clone() }),
        claimed,
    );
}
