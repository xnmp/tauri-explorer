//! The shell as the FileChooser portal backend (Linux): the picker host of
//! `explorer_platform::portal`'s D-Bus service, as the WebView app's
//! `src-tauri/src/portal.rs` is. Each request opens one picker window
//! ([`crate::ui::open_file_picker`]) and the window's answer is the
//! request's; the service's hold for that window is kept until the window
//! is gone. The service calls in from its own threads, so the host hands
//! each call to the app's main thread.
//!
//! The process starts this with `--file-chooser-portal` (`main.rs`), which
//! claims the bus name before GPUI starts (#1995).

use std::sync::Arc;

use explorer_platform::portal::{
    PickerFuture, PickerHost, PickerMode, PickerOutcome, PickerRequest, ServiceHold,
};
use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui_kit::App;

use crate::domain::file_picker as picker;
use crate::domain::wire;

/// What the service asks of the main thread.
enum Call {
    Open(PickerRequest, ServiceHold, oneshot::Sender<PickerOutcome>),
    Exit,
}

/// The portal service's picker host: forwards each call to [`serve`]'s
/// loop on the main thread. A call the loop never takes (the app has
/// gone) answers cancelled, and its hold is released with it.
struct Host(mpsc::UnboundedSender<Call>);

impl PickerHost for Host {
    fn open(&self, request: PickerRequest, window: ServiceHold) -> PickerFuture {
        let (reply, answer) = oneshot::channel();
        let _ = self.0.unbounded_send(Call::Open(request, window, reply));
        Box::pin(async move { answer.await.unwrap_or_else(|_| PickerOutcome::cancelled()) })
    }

    fn exit(&self) {
        let _ = self.0.unbounded_send(Call::Exit);
    }
}

/// Starts serving portal calls on this app's main thread and returns the
/// host to start the service with. Exiting quits the app.
pub fn serve(cx: &mut App) -> Arc<dyn PickerHost> {
    let (calls, mut received) = mpsc::unbounded();
    cx.spawn(async move |cx| {
        while let Some(call) = received.next().await {
            match call {
                Call::Open(request, hold, reply) => cx.update(|cx| open(request, hold, reply, cx)),
                Call::Exit => cx.update(|cx| cx.quit()),
            }
        }
    })
    .detach();
    Arc::new(Host(calls))
}

/// Opens a picker for `request` and replies with its answer; a picker that
/// cannot open replies cancelled. The picker answers in the update that
/// removes its window (Cancel, Select, closing it), so once this
/// main-thread task reads the answer the window is gone, and `hold` with
/// it.
fn open(
    request: PickerRequest,
    hold: ServiceHold,
    reply: oneshot::Sender<PickerOutcome>,
    cx: &mut App,
) {
    let answer = match crate::ui::open_file_picker(picker_request(request), None, cx) {
        Ok((answer, _)) => answer,
        Err(error) => {
            log::warn!("portal: {error}");
            let _ = reply.send(PickerOutcome::cancelled());
            return;
        }
    };
    cx.spawn(async move |_| {
        let outcome = match answer.await {
            Ok(Some(paths)) => outcome(&paths),
            _ => PickerOutcome::cancelled(),
        };
        drop(hold);
        let _ = reply.send(outcome);
    })
    .detach();
}

/// The shell's picker request for a portal request (`run_picker`'s query:
/// mode, title, multiple, directory, folder and name; the portal passes no
/// extension filter to the picker). The requester's window is not a
/// parent here: the picker opens centred.
fn picker_request(request: PickerRequest) -> picker::PickerRequest {
    picker::PickerRequest {
        mode: match request.mode {
            PickerMode::Open => picker::PickerMode::Open,
            PickerMode::Save => picker::PickerMode::Save,
        },
        title: request.title,
        multiple: request.multiple,
        directory: request.directory,
        folder: request
            .current_folder
            .map(|folder| wire::to_wire(std::path::Path::new(&folder))),
        name: request.current_name.unwrap_or_default(),
        extensions: Vec::new(),
    }
}

/// The answer as the portal returns it: filesystem paths. A path that is
/// not UTF-8 cannot be named in the reply and is left out (an answer left
/// empty is a cancel).
fn outcome(paths: &[String]) -> PickerOutcome {
    PickerOutcome {
        cancelled: false,
        paths: paths
            .iter()
            .filter_map(|path| wire::native(path).into_os_string().into_string().ok())
            .collect(),
    }
}
