//! The file menu's archive, link, wallpaper and Hide actions
//! (`ContextMenu.svelte`, `pane-mutations.ts`, `system-actions.ts`), over the
//! shared backend: `explorer_platform::archive` for Compress to ZIP and
//! Extract, the platform's `EntryPlan::symlink` for Create Symlink, the
//! `wallpaper` backends for Set as Desktop Background, and
//! `domain::manual_hidden` for Hide/Unhide.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use explorer_platform::archive::{self, Job, ProgressEvents};
use explorer_platform::files::archive_plan::{CompressRequest, ExtractRequest};
use explorer_platform::files::entry_plan::EntryPlan;
use explorer_platform::progress::{ByteProgress, ProgressSink};
use futures::channel::mpsc;
use futures::future::LocalBoxFuture;
use futures::StreamExt as _;
use gpui_kit::{App, Window};

use crate::domain::{paths, wire};
use crate::model::jobs::JobKind;
use crate::ui::app_state::AppState;
use crate::ui::pane::ToastKind;

/// Sets `path` (wire) as the desktop wallpaper: `Ok(Some(notice))` when the
/// change was partial ("Could only change wallpaper on some displays").
pub type WallpaperSetter =
    Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<Option<String>, String>>>;

/// Outside the app nothing touches the desktop.
pub fn refusing_wallpaper() -> WallpaperSetter {
    Rc::new(|_| Box::pin(async { Err("Wallpapers are not set from this build".into()) }))
}

/// The app's wiring: the platform's per-desktop backends.
pub fn app_wallpaper() -> WallpaperSetter {
    Rc::new(|path| {
        Box::pin(async move {
            crate::model::platform::spawn(explorer_platform::wallpaper::set_as_wallpaper(path))
                .await
                .map(|outcome| outcome.notice)
                .map_err(|e| e.to_string())
        })
    })
}

/// Opens the user's terminal at a folder (wire path), with the configured
/// terminal command when one is set (`terminalApp`), as
/// `files::external_apps::open_in_terminal`.
pub type TerminalLauncher =
    Rc<dyn Fn(String, Option<String>) -> LocalBoxFuture<'static, Result<(), String>>>;

/// Outside the app no terminal starts.
pub fn refusing_terminal() -> TerminalLauncher {
    Rc::new(|_, _| Box::pin(async { Err("Terminals are not opened from this build".into()) }))
}

/// The app's wiring: the platform's terminal launcher (configured command,
/// then the platform's own detection).
pub fn app_terminal() -> TerminalLauncher {
    Rc::new(|path, terminal| {
        Box::pin(async move {
            crate::model::platform::spawn(
                explorer_platform::files::external_apps::open_in_terminal(path, terminal),
            )
            .await
            .map_err(|e| e.to_string())
        })
    })
}

/// Open in Terminal (`openTerminal`): the user's terminal at `folder`; a
/// failure is a toast in the window that asked.
pub fn open_terminal(folder: String, window: &Window, cx: &mut App) {
    let client = crate::ui::mutations::session(window, cx).client;
    let state = AppState::get(cx);
    let configured = Some(state.settings.terminal_app.clone()).filter(|t| !t.trim().is_empty());
    let work = (state.terminal)(folder, configured);
    cx.spawn(async move |cx| {
        if let Err(e) = work.await {
            cx.update(|cx| {
                toast(
                    client,
                    ToastKind::Error,
                    format!("Open terminal failed: {e}"),
                    cx,
                )
            });
        }
    })
    .detach();
}

/// Opens the operating system's own Recycle Bin view (`openRecycleBin`,
/// the Trash view's "Open in System File Manager", KIT-B-R1).
pub type RecycleBinOpener = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<(), String>>>;

/// Outside the app no Recycle Bin view opens; choosing the item says so,
/// and tests install a recording opener.
pub fn refusing_recycle_bin() -> RecycleBinOpener {
    Rc::new(|| {
        Box::pin(async { Err("the system Recycle Bin is not opened from this build".into()) })
    })
}

/// The app's wiring: the platform's launcher
/// (`explorer_platform::files::recycle_bin::open_recycle_bin`, #2112):
/// Windows `shell:RecycleBinFolder`, macOS `~/.Trash`, Linux FileManager1 and
/// then a registered graphical file manager, never `gio`/`xdg-open`
/// (R:files-08/09). It needs the platform's tokio runtime.
pub fn app_recycle_bin() -> RecycleBinOpener {
    Rc::new(|| {
        Box::pin(async {
            crate::model::platform::spawn(explorer_platform::files::recycle_bin::open_recycle_bin())
                .await
                .map_err(|e| e.to_string())
        })
    })
}

/// Lists the Recycle Bin (`listTrashLocation`).
pub type TrashLister =
    Rc<dyn Fn() -> LocalBoxFuture<'static, Result<crate::model::trash::TrashListing, String>>>;

/// Every trash source, from the platform (`model::trash::list`).
pub fn platform_trash_lister() -> TrashLister {
    Rc::new(|| Box::pin(crate::model::trash::list()))
}

static DEFAULT_TRASH_LISTER: std::sync::OnceLock<fn() -> TrashLister> = std::sync::OnceLock::new();

/// Makes `make` every new `AppState`'s lister in this process; the first
/// call wins. The test sandbox (`tests/common/sandbox.rs`) installs one
/// that lists only its private trash, so no suite ever lists the user's
/// mount trashes.
pub fn set_default_trash_lister(make: fn() -> TrashLister) -> bool {
    DEFAULT_TRASH_LISTER.set(make).is_ok()
}

/// The lister a new `AppState` takes: the platform's unless replaced.
pub fn default_trash_lister() -> TrashLister {
    DEFAULT_TRASH_LISTER
        .get()
        .map_or_else(platform_trash_lister, |make| make())
}

/// "Open in System File Manager" (`openRecycleBinWithFeedback`): a
/// failure is an error toast in the window that asked.
pub fn open_recycle_bin(window: &Window, cx: &mut App) {
    let client = crate::ui::mutations::session(window, cx).client;
    let work = (AppState::get(cx).recycle_bin)();
    cx.spawn(async move |cx| {
        if let Err(e) = work.await {
            cx.update(|cx| {
                toast(
                    client,
                    ToastKind::Error,
                    format!("Could not open Recycle Bin: {e}"),
                    cx,
                )
            });
        }
    })
    .detach();
}

/// `PARTIAL_NOTICE_MS`: a partial wallpaper change's notice lingers.
const PARTIAL_NOTICE_MS: u64 = 8000;

/// Set as Desktop Background (`setWallpaper`): a failure says why, a
/// partial change gives the backend's short notice; success is silent.
pub fn set_wallpaper(path: String, window: &Window, cx: &mut App) {
    let client = crate::ui::mutations::session(window, cx).client;
    let work = (AppState::get(cx).wallpaper)(path);
    let work = crate::ui::mutations::tracked(work, cx);
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| match result {
            Err(e) => toast(
                client,
                ToastKind::Error,
                format!("Set wallpaper failed: {e}"),
                cx,
            ),
            Ok(Some(notice)) => {
                let workspace = AppState::get(cx).workspace(client);
                if let Some(ws) = workspace {
                    ws.update(cx, |ws, cx| {
                        ws.show_toast_for(
                            ToastKind::Info,
                            notice,
                            std::time::Duration::from_millis(PARTIAL_NOTICE_MS),
                            cx,
                        );
                    })
                    .ok();
                }
            }
            Ok(None) => {}
        });
    })
    .detach();
}

fn toast(client: u64, kind: ToastKind, message: String, cx: &mut App) {
    crate::ui::mutations::toast(client, kind, message, cx);
}

/// Create Symlink (`createSymlinkForEntry`): "<name> - Link.<ext>" in the
/// listed folder (`symlink_name`), through the platform entry plan and history.
pub fn create_symlink(target: String, is_dir: bool, folder: String, window: &Window, cx: &mut App) {
    let session = crate::ui::mutations::session(window, cx);
    let link = paths::join(
        &folder,
        &crate::domain::symlink::symlink_name(paths::basename(&target), is_dir),
    );
    let plan = match EntryPlan::symlink(target, link) {
        Ok(plan) => plan,
        Err(e) => {
            return toast(
                session.client,
                ToastKind::Error,
                format!("Symlink failed: {e}"),
                cx,
            )
        }
    };
    let work = AppState::get(cx).mutations.entry(session.client, plan);
    let work = crate::ui::mutations::in_turn(work, cx);
    cx.spawn(async move |cx| {
        let forward = work.await;
        cx.update(|cx| {
            crate::ui::mutations::publish(forward.affected.clone(), cx);
            if let Some(warning) = forward.warning {
                toast(session.client, ToastKind::Error, warning, cx);
            }
            if let Err(e) = forward.result {
                toast(
                    session.client,
                    ToastKind::Error,
                    format!("Symlink failed: {e}"),
                    cx,
                );
            }
        });
    })
    .detach();
}

/// Links to `sources` in the folder `dest`, for those that can have one.
pub fn link_into(sources: &[PathBuf], dest: &Path, window: &Window, cx: &mut App) {
    for source in linkable(sources, dest) {
        let folder = wire::to_wire(dest);
        create_symlink(wire::to_wire(&source), source.is_dir(), folder, window, cx);
    }
}

/// Those of `sources` a link in `dest` can name: no folder in or below itself,
/// and only what is on the disk (the Recycle Bin is not).
pub fn linkable(sources: &[PathBuf], dest: &Path) -> Vec<PathBuf> {
    let mut sources = crate::model::mutations::drop_sources(sources, dest, false);
    sources.retain(|source| source.is_absolute() && dest.is_absolute());
    sources
}

/// Compress to ZIP or one of the two Extracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveOp {
    /// The selection's operation roots (wire paths).
    Compress(Vec<String>),
    /// One archive; `here` extracts beside it, else into a new folder.
    Extract { archive: String, here: bool },
}

impl ArchiveOp {
    fn kind(&self) -> JobKind {
        match self {
            ArchiveOp::Compress(_) => JobKind::Compress,
            ArchiveOp::Extract { .. } => JobKind::Extract,
        }
    }

    /// The jobs panel's name for it: the first item's (`startOperation`).
    fn label(&self) -> String {
        let first = match self {
            ArchiveOp::Compress(paths) => paths.first().map(String::as_str).unwrap_or_default(),
            ArchiveOp::Extract { archive, .. } => archive,
        };
        wire::display(paths::basename(first))
    }

    fn words(&self) -> (&'static str, &'static str) {
        match self {
            ArchiveOp::Compress(_) => ("Compression cancelled", "Compress failed"),
            ArchiveOp::Extract { .. } => ("Extraction cancelled", "Extract failed"),
        }
    }

    /// The platform job and the folder it writes into. Validation is pure:
    /// a bad selection fails before anything is admitted.
    fn job(self) -> Result<(Job, String), String> {
        let (job, parent) = match self {
            ArchiveOp::Compress(paths) => {
                let request = CompressRequest::new(paths).map_err(|e| e.to_string())?;
                let parent = request.parent().to_path_buf();
                (Job::Compress(request), parent)
            }
            ArchiveOp::Extract { archive, here } => {
                let request = ExtractRequest::new(archive).map_err(|e| e.to_string())?;
                let parent = request.parent().to_path_buf();
                (Job::Extract { request, here }, parent)
            }
        };
        Ok((job, wire::to_wire(&parent)))
    }

    fn cancel(&self, job_id: u64) {
        match self {
            ArchiveOp::Compress(_) => archive::cancel_compress(job_id),
            ArchiveOp::Extract { .. } => archive::cancel_extract(job_id),
        }
    }
}

/// Archive job ids key the platform's process-wide cancellation registries,
/// so they are unique per process, not per window.
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// Progress from the archive worker, forwarded to the UI thread.
struct Progress(mpsc::UnboundedSender<ByteProgress>);

impl ProgressSink for Progress {
    fn emit(&self, _event: &'static str, progress: ByteProgress) {
        let _ = self.0.unbounded_send(progress);
    }
}

/// Runs `op` as a jobs-panel job (`runArchiveJob`): byte progress, Cancel
/// (the platform removes the partial output and the job leaves without a
/// "Complete"), an info toast when cancelled, an error toast on failure,
/// and every affected listing refreshed. It runs under the window's
/// history session, which it holds while it runs.
pub fn run_archive(op: ArchiveOp, window: &Window, cx: &mut App) {
    let session = crate::ui::mutations::session(window, cx);
    let (cancelled_text, fail_prefix) = op.words();
    let (kind, label) = (op.kind(), op.label());
    let canceller = op.clone();
    let (job, parent) = match op.job() {
        Ok(job) => job,
        Err(e) => {
            return toast(
                session.client,
                ToastKind::Error,
                format!("{fail_prefix}: {e}"),
                cx,
            )
        }
    };
    let job_id = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    let panel = crate::ui::jobs::start(
        kind,
        label,
        Some(Box::new(move || {
            canceller.cancel(job_id);
            true
        })),
        cx,
    );
    let (tx, mut progress) = mpsc::unbounded();
    let events: ProgressEvents = Box::new(Progress(tx));
    let work = AppState::get(cx).mutations.archive(
        session.client,
        session.owner.clone(),
        Some(events),
        job_id,
        job,
        vec![parent],
    );
    let work = crate::ui::mutations::in_turn(work, cx);
    cx.spawn(async move |cx| {
        let updates = cx.spawn(async move |cx| {
            while let Some(p) = progress.next().await {
                cx.update(|cx| {
                    cx.global_mut::<AppState>().jobs.bytes(
                        panel,
                        0,
                        1,
                        p.bytes_done,
                        p.bytes_total,
                    );
                    cx.refresh_windows();
                });
            }
        });
        let forward = work.await;
        // The worker dropped its sink: the updates end once drained.
        updates.await;
        cx.update(|cx| {
            let cancelled = forward
                .result
                .as_ref()
                .is_err_and(|e| e.to_lowercase().contains("cancelled"));
            let result = forward.result.as_ref().map(|_| ());
            let result = result.map_err(|e| e.clone().into());
            crate::ui::jobs::finish(panel, result, cancelled, cx);
            crate::ui::mutations::publish(forward.affected.clone(), cx);
            if let Some(warning) = forward.warning {
                toast(session.client, ToastKind::Error, warning, cx);
            }
            match forward.result {
                Ok(_) => {}
                Err(_) if cancelled => {
                    toast(session.client, ToastKind::Info, cancelled_text.into(), cx)
                }
                Err(e) => toast(
                    session.client,
                    ToastKind::Error,
                    format!("{fail_prefix}: {e}"),
                    cx,
                ),
            }
        });
    })
    .detach();
}

/// Hide or Unhide the selection (`handleManualHide`): `entries` are wire
/// paths; each is recorded under its parent folder.
pub fn set_hidden(entries: &[String], hide: bool, cx: &mut App) {
    let pairs: Vec<(String, String)> = entries
        .iter()
        .filter_map(|p| {
            let parent = paths::parent(p)?;
            Some((parent, wire::display(paths::basename(p))))
        })
        .collect();
    if pairs.is_empty() {
        return;
    }
    AppState::update_manual_hidden(cx, |m| {
        let mut changed = false;
        for (folder, name) in &pairs {
            changed |= if hide {
                m.hide(folder, [name.as_str()])
            } else {
                m.unhide(folder, [name.as_str()])
            };
        }
        changed
    });
}
