//! Process-wide state shared by every window: settings, the persisted
//! store, the home directory and the file clipboard.

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use gpui_kit::{App, BackgroundExecutor, Global, Task};

/// Checks for a newer release (`prepare_update`, #185, #1679). Receives
/// `settings.auto_update`.
pub type UpdateChecker = Rc<
    dyn Fn(
        bool,
    ) -> LocalBoxFuture<
        'static,
        Result<Option<explorer_platform::update_check::UpdateOffer>, String>,
    >,
>;

/// Applies a prepared self-update and relaunches (`install_update`, #1679).
pub type UpdateInstaller = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<(), String>>>;

/// Mounts a discovered unmounted removable drive by device id and returns its
/// mount path (`drives::mount`, #677, #1660).
pub type DriveMounter = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<String, String>>>;

/// Default outside the app and in tests: never touches D-Bus/UDisks.
pub fn refusing_drive_mounter() -> DriveMounter {
    Rc::new(|_| Box::pin(async { Err("Drive mounting is not available in this build".into()) }))
}

/// App wiring: mounts through `explorer_platform::files::drives::mount`.
pub fn app_drive_mounter() -> DriveMounter {
    Rc::new(|device| {
        Box::pin(async move {
            crate::model::platform::spawn(explorer_platform::files::drives::mount(device))
                .await
                .map_err(|e| e.to_string())
        })
    })
}

/// Default outside the app and in tests: never hits the network.
pub fn no_update_checker() -> UpdateChecker {
    Rc::new(|_| Box::pin(async { Ok(None) }))
}

/// Default outside the app: self-update is not wired in this build.
pub fn refusing_update_installer() -> UpdateInstaller {
    Rc::new(|| Box::pin(async { Err("Self-update is not available in this build".into()) }))
}

/// What the shell does after `self_update::install_latest` (#2209, #1679).
#[derive(Debug, PartialEq, Eq)]
pub enum AfterInstall {
    /// Start this (the replaced AppImage or `.app`) and exit.
    Relaunch(std::path::PathBuf),
    /// The Windows installer is running: exit so it can replace our files.
    Exit,
}

/// Maps the installer's outcome to the shell's next step, or the message the
/// failed-install toast shows.
pub fn after_install(
    outcome: Option<explorer_platform::self_update::InstallOutcome>,
) -> Result<AfterInstall, String> {
    use explorer_platform::self_update::InstallOutcome;
    match outcome {
        Some(InstallOutcome::Replaced(path)) => Ok(AfterInstall::Relaunch(path)),
        Some(InstallOutcome::InstallerLaunched) => Ok(AfterInstall::Exit),
        Some(InstallOutcome::ManagedExternally) => {
            Err("this copy is managed by your system; update it with your package manager".into())
        }
        None => Err("no newer release is available".into()),
    }
}

/// App wiring: downloads, verifies and installs the newer release through
/// `explorer_platform::self_update`, then relaunches (or exits for the
/// Windows installer). The session was flushed before this runs.
pub fn app_update_installer() -> UpdateInstaller {
    Rc::new(|| {
        Box::pin(async {
            let outcome = crate::model::platform::spawn(
                explorer_platform::self_update::install_latest(crate::ui::about::VERSION),
            )
            .await
            .map_err(|e| e.to_string())?;
            match after_install(outcome)? {
                AfterInstall::Relaunch(path) => {
                    let mut relaunch = if cfg!(target_os = "macos") {
                        let mut open = std::process::Command::new("open");
                        open.arg("-n").arg(&path);
                        open
                    } else {
                        std::process::Command::new(&path)
                    };
                    relaunch
                        .spawn()
                        .map_err(|e| format!("installed, but could not restart: {e}"))?;
                    std::process::exit(0)
                }
                AfterInstall::Exit => std::process::exit(0),
            }
        })
    })
}

/// App wiring: checks the shared update channel (`latest_release_notice`) for
/// a newer release than this shell's version.
pub fn app_update_checker() -> UpdateChecker {
    Rc::new(|_auto_update| {
        Box::pin(async {
            crate::model::platform::spawn(explorer_platform::update_check::latest_release_notice(
                crate::ui::about::VERSION,
            ))
            .await
            .map_err(|e| e.to_string())
        })
    })
}

use crate::domain::coalesce::Coalesce;
use crate::domain::keybindings::Overrides;
use crate::domain::settings::Settings;
use crate::model::git_graph_ops::UndoLedger;
use crate::model::settings_file::{self, SettingsFile, SharedSettingsFile};
use crate::model::shared_config::{self, KeyedDocument};
use crate::model::store::Store;
use crate::model::watch::{DirWatcher, NotifyWatcher};

pub struct AppState {
    /// Live settings, shared with the WebView through `settings.json`.
    pub settings: Settings,
    settings_file: Option<SharedSettingsFile>,
    /// Counts changes of `settings`; a write of an older generation never
    /// lands over a newer one ([`SharedSettingsFile`]).
    settings_generation: u64,
    /// The background settings write ([`AppState::update_settings_soon`]).
    settings_write: SoonWrite,
    /// Why the last settings save failed (shown in the Settings dialog).
    pub settings_error: Option<String>,
    pub store: Store,
    store_path: Option<PathBuf>,
    /// `gpui-state.json` was unusable at start: it was moved aside and the
    /// store started fresh (W-R1). The first window toasts this, once.
    pub store_notice: Option<String>,
    /// Writes `store` to `store_path` in snapshot order, from any thread.
    store_writer: crate::model::store::Writer,
    /// The generation of the newest snapshot handed to `store_writer`.
    store_generation: u64,
    /// `store.session` changed since the file last got it: a deferred write
    /// is scheduled ([`AppState::record_window_session`]).
    session_dirty: bool,
    /// The app is quitting (`App::shutdown` ran the quit observers): the
    /// windows it now releases are not closed by the user, so they stay in
    /// the session and none enters the closed-window stack.
    pub(crate) quitting: bool,
    pub home: String,
    /// The file clipboard as last observed (`ui::clipboard` keeps it).
    pub clipboard: crate::domain::clipboard::Mirror,
    /// Clipboard-image pastes still running, per window (#722).
    pub image_pastes: crate::domain::clipboard::ImagePastes,
    /// The OS file clipboard. [`AppState::new`] gives an in-process one,
    /// so tests never touch the user's clipboard; the app installs the
    /// platform's (`ui::run`).
    pub os_clipboard: Rc<dyn crate::model::clipboard::OsClipboard>,
    /// Directory change source; tests swap in `ManualWatcher`.
    pub watcher: Rc<dyn DirWatcher>,
    /// Config autoreload's change source (the platform's config watcher);
    /// tests swap in `ManualConfigWatcher`.
    pub config_watcher: Rc<dyn crate::model::config_watch::ConfigWatcher>,
    /// Opens a file with its default application; tests record instead.
    pub launcher: Launcher,
    /// Open with…: the installed applications for a file and the launch of
    /// one; tests record launches instead (`model::open_with`).
    pub open_with: crate::model::open_with::Apps,
    /// The Date opened history (`model::open_history`) and where it is kept:
    /// in memory here, the shared `open-history.json` in the app (`ui::run`).
    pub open_history: crate::model::open_history::OpenHistory,
    pub open_history_file: crate::model::open_history::Persistence,
    /// Held by the running paste/move; the next one waits for it.
    pub transfers: Rc<futures::lock::Mutex<()>>,
    /// Session-only git graph undo receipts, per repository (#513).
    pub git_undo: UndoLedger,
    /// Session-wide LRU git graph snapshot cache (#505).
    pub git_graph_cache: crate::model::git_graph::GraphSnapshotCache,
    /// One repository watch per root `git_graph_cache` holds or a graph
    /// shows, so a change while no graph of it is shown still evicts its
    /// snapshots (the hidden graph's watch lease, #505;
    /// `ui::git_graph::lease_cached_repos`).
    pub git_graph_leases: std::collections::HashMap<String, crate::ui::watch_slot::WatchSlot>,
    /// Each open graph's repository, and where its lease reports changes.
    pub git_graph_views: std::collections::HashMap<
        gpui_kit::EntityId,
        (String, futures::channel::mpsc::UnboundedSender<()>),
    >,
    /// The working-tree status scans the graph and the SCM panel share
    /// (A:203, `model::status_scan`).
    pub status_scans: Arc<crate::model::status_scan::StatusScans>,
    /// Opened commits' changed files (#431, `CommitFilesCache`).
    pub git_commit_files: crate::model::git_graph::CommitFilesCache,
    /// Test seam: each folder listing returns this much (executor) time
    /// after it read the disk, as a slow mount would. Zero in the app.
    pub listing_latency: std::time::Duration,
    /// History prunes: one existence probe in flight at a time.
    prune: Coalesce<futures::channel::oneshot::Sender<bool>>,
    /// The shared recent-files and frecency history (`model::history`,
    /// PICK2-R2): `None` keeps it in this process and `gpui-state.json`
    /// (tests); the app installs the database both shells use (`ui::run`).
    pub history: Option<crate::model::history::Access>,
    /// Requests to `history`, in order, one at a time.
    history_link: crate::model::history::Link,
    /// The palette's command history in the same database (PICK2-R1):
    /// `None` keeps it in this process (tests); the app installs the one
    /// both shells use (`ui::run`).
    pub command_history: Option<crate::model::history::CommandAccess>,
    /// Command runs not yet in `command_history`; they go in one flush,
    /// after the one out (`command_busy`), and stay here if it fails.
    command_pending: Vec<crate::model::history::CommandRecord>,
    command_busy: bool,
    /// Bumped when a reply changed `store.command_frecency`: an open
    /// palette ranks again.
    pub command_history_revision: u64,
    /// Where blocking filesystem work (listings, probes, transfers) runs.
    pub blocking: BlockingPool,
    /// The SVG rasteriser for previewed pictures: one child process at a
    /// time, under hard limits and killed at its deadline (#208, A:185).
    /// Tests install the shell's binary as its helper.
    pub svg: Arc<crate::model::svg_worker::SvgWorker>,
    /// Reads a previewed PDF's bytes (bounded; the platform's).
    pub pdf_reader: crate::model::pdf::Reader,
    /// Opens a web or mail link from a previewed PDF: refuses until
    /// `ui::run` installs the platform's; tests record.
    pub pdf_links: crate::model::pdf::LinkOpener,
    /// Declarative `entryLineage` provider port (#1431, #2185): empty in
    /// tests, backed by `explorer_platform::installed_plugins` in `ui::run`.
    pub entry_lineage: Arc<dyn crate::model::entry_lineage::EntryLineagePort>,
    /// Markdown formulas the helper typeset, per expression, shared by
    /// every preview (#1418: going back to a file typesets nothing).
    pub math: Arc<crate::ui::preview::math::MathCache>,
    /// What each previewed picture GPUI holds decoded to, as its decode
    /// completes: what the revisit cache counts (#208, A:185).
    /// Each also holds a weak handle to what it drew, so an eviction drops
    /// it from the atlas without fetching (and so starting) a load.
    pub decoded: Arc<
        std::sync::Mutex<
            crate::domain::preview_image_cache::DecodedSizes<
                std::sync::Weak<gpui_kit::RenderImage>,
            >,
        >,
    >,
    /// Bumped whenever this process changes the trash (delete, restore,
    /// purge); panes showing the Recycle Bin list it again.
    pub trash_revision: u64,
    /// Folders whose contents this process just changed (transfers,
    /// deletes, renames, creates), each with a sequence number, newest
    /// last. Views that list folders outside their pane (Miller columns)
    /// re-read them at once instead of waiting for a watcher (#598).
    pub dir_changes: Vec<(u64, String)>,
    /// The platform's drive list (`ui::drives` keeps it current).
    pub drives: Vec<explorer_platform::files::drives::Drive>,
    /// Mounts a discovered unmounted volume (`ui::drives::mount`, #677, #1660).
    pub drive_mounter: DriveMounter,
    /// Volumes (by device id) whose mount is running: their sidebar rows
    /// show a spinner and a second click joins the mount (#2232).
    pub mounting: std::collections::HashSet<String>,
    /// Pokes `ui::drives::follow` to re-list volumes after a mount attempt.
    pub drives_refresh: Option<futures::channel::mpsc::UnboundedSender<()>>,
    /// The caret-less double-click notice's window-wide rate limit (#1307).
    pub peek_notice: crate::domain::folder_peek::NoticeCooldown,
    /// Where crash reports are written and offered from (`model::crash`);
    /// `None` (tests, and no data dir) offers none.
    pub crash_dir: Option<std::path::PathBuf>,
    /// File mutations and their Undo history (`model::mutations`), shared
    /// by every window; each window is one history client
    /// (`ui::mutations::session`).
    pub mutations: Arc<crate::model::mutations::Mutations>,
    /// Window id -> its workspace, for toasts that must reach it whatever
    /// has focus (`ui::mutations::toast`).
    pub(crate) workspaces:
        std::collections::HashMap<u64, gpui_kit::WeakEntity<crate::ui::workspace::WorkspaceView>>,
    /// Live explorer window ids in creation order, for deterministic session
    /// persistence (`RM-30`).
    pub(crate) window_order: Vec<u64>,
    /// Explorer windows in the order they were last focused, most recent
    /// last: a handed-over `--new-tab` launch goes to the last one
    /// (`FocusHistory`, #1478).
    pub(crate) focus_history: Vec<u64>,
    /// Live window registry (`A:182`, #2007): both explorer windows and
    /// non-explorer windows (e.g. pickers) for drop hit-testing and transfer
    /// admission.
    pub(crate) windows: std::collections::HashMap<u64, WindowEntry>,
    /// Latest persisted-shape snapshot of each live explorer window, updated
    /// on tab/pane/navigation changes without re-entering entity borrows.
    pub(crate) live_sessions:
        std::collections::HashMap<u64, crate::domain::window_session::SavedWindow>,
    /// Windows whose close snapshot was already pushed to `closed_tabs` (e.g.
    /// via Ctrl+W on the last tab), so `on_window_closed` does not duplicate it.
    pub(crate) close_recorded: std::collections::HashSet<u64>,
    /// Windows closing because their last tab transferred elsewhere; their
    /// tab still lives, so it must not enter `closed_tabs`.
    pub(crate) close_by_transfer: std::collections::HashSet<u64>,
    /// App-wide shared LIFO stack of recently closed tabs and windows
    /// (`closed-tabs.ts`, A:122, `d9c8e661a`, RM-29).
    pub closed_tabs: crate::domain::window_session::ClosedTabStack,
    /// The Report Issue draft (`ui::report`), app-wide like the WebView's.
    pub report: crate::model::user_report::Drafts,
    /// Where the draft's text persists; `None` keeps it in memory.
    pub report_draft_file: Option<PathBuf>,
    /// Draft writes, one at a time (`ui::report::persist_draft`).
    pub(crate) report_writer: crate::ui::report::DraftWriter,
    /// Sends reports: the relay in the app, never in tests.
    pub report_sender: crate::ui::report::ReportSender,
    /// Opens the GitHub fallback in a browser.
    pub url_opener: crate::ui::report::UrlOpener,
    /// Checks for a newer release (`prepare_update`, #185, #1679).
    pub update_checker: UpdateChecker,
    /// Installs a downloaded update and relaunches (`install_update`, #1679).
    pub update_installer: UpdateInstaller,
    /// The recent-errors excerpt the dialog offers.
    pub recent_errors: crate::ui::report::ErrorsSource,
    /// The recent-actions trail the dialog offers.
    pub recent_actions: crate::ui::report::ActionsSource,
    /// Report attachments on the OS clipboard.
    pub report_clipboard: crate::ui::report::ReportClipboard,
    /// Whether a GitHub report token is stored (`user_report_token_state`).
    pub report_token: crate::ui::report::TokenSource,
    /// Saves a GitHub report token (`save_user_report_token`, `ST-R1`).
    pub report_token_save: crate::ui::report::TokenSaver,
    /// Clears the saved GitHub report token (`clear_user_report_token`, `ST-R1`).
    pub report_token_clear: crate::ui::report::TokenClearer,
    /// Where the shell writes its log files (`OpenLogs`, `help.openLogs`).
    pub log_dir: Option<PathBuf>,
    /// Recent slow directory-load records from this session (#1022), capped at 20.
    pub slow_loads: Vec<explorer_platform::load_diagnostics::StoredRecord>,
    /// The crash the notice handed to Report Issue.
    pub attached_crash: Option<crate::ui::report::AttachedCrash>,
    /// An entry drag in flight, as other windows may receive it
    /// (`ui::mutations::AppDrag`).
    pub(crate) app_drag: Option<crate::ui::mutations::AppDrag>,
    /// File picker windows open now (`pick_file`'s pending pickers).
    pub(crate) open_pickers: usize,
    /// Window id -> the lifetime that window's sessions follow.
    pub(crate) sessions: std::collections::HashMap<u64, explorer_platform::lifetime::Owner>,
    /// Platform mutations and blocking jobs in flight from this process,
    /// and how many of them wait on the user (a conflict prompt). Tests
    /// settle until they are equal (`ui::mutations::settled`).
    pub(crate) platform_work: Rc<std::cell::Cell<usize>>,
    pub(crate) platform_prompts: Rc<std::cell::Cell<usize>>,
    /// Listings the recovery runtime changed, from its workers; `ui::init`
    /// drains it into [`AppState::dirs_changed`].
    pub(crate) runtime_changes: Option<futures::channel::mpsc::UnboundedReceiver<Vec<String>>>,
    /// Interrupted operations the recovery runtime lists (`ui::recovery`).
    pub recovery: crate::model::recovery::Recovery,
    /// The lifetime of the app's recovery subscription.
    pub(crate) recovery_owner: Option<explorer_platform::lifetime::Owner>,
    /// Where the recovery runtime keeps its records.
    pub recovery_storage: PathBuf,
    /// The recovery runtime's directory-change port.
    changed_dirs: crate::model::mutations::ChangedDirs,
    /// The private recovery storage, removed with the state.
    private_storage: Option<PrivateStorage>,
    /// File operations, image jobs and package jobs (`ui::jobs`).
    pub jobs: crate::model::jobs::Jobs,
    /// Manually hidden entries (`manual-hidden.json` beside `settings.json`,
    /// the WebView's file), replaced whole on each change so panes notice by
    /// pointer.
    pub manual_hidden: Arc<crate::domain::manual_hidden::ManualHidden>,
    /// Per-folder view overrides (`folder-views.json` beside
    /// `settings.json`, the WebView's file): each folder's Tiles icon size.
    /// Replaced whole on each change.
    pub folder_views: Arc<crate::domain::folder_views::FolderViews>,
    /// The folders of each file changed here that no merge has written yet
    /// (a refused file): [`sync_keyed`] sends them with every later merge.
    manual_hidden_unsaved: BTreeSet<String>,
    folder_views_unsaved: BTreeSet<String>,
    /// The `keybindings.json` ledger stamp this shell writes as the seed of
    /// a missing or blank file (`model::keybindings_file`); the overrides
    /// themselves are `store.keybindings`.
    keybindings_version: u64,
    /// The commands changed here that no merge has written yet (a refused
    /// file): [`sync_keyed`] sends them with every later merge.
    keybindings_unsaved: BTreeSet<String>,
    /// Why `keybindings.json` could not be read or written (shown in the
    /// Keyboard Shortcuts editor, as `settings_error` in Settings).
    pub keybindings_error: Option<String>,
    /// Sets the desktop wallpaper (the platform's backends in the app; a
    /// recording double in tests, never the real desktop).
    pub wallpaper: crate::ui::file_actions::WallpaperSetter,
    /// Opens the user's terminal at a folder: the platform's launcher in the
    /// app, one that refuses otherwise; tests record instead.
    pub terminal: crate::ui::file_actions::TerminalLauncher,
    /// Opens the system's Recycle Bin view ("Open in System File Manager"
    /// in the bin's background menu): the platform's launcher in the app
    /// (`file_actions::app_recycle_bin`), one that refuses otherwise; tests
    /// record.
    pub recycle_bin: crate::ui::file_actions::RecycleBinOpener,
    /// Lists the Recycle Bin: the platform's trash sources everywhere
    /// (`file_actions::default_trash_lister`; the test sandbox lists only
    /// its private trash).
    pub trash_lister: crate::ui::file_actions::TrashLister,
    /// The colour themes: the bundled ones and the user's
    /// (`<config>/themes/*.css`).
    pub themes: crate::domain::theme::ThemeCatalog,
    /// Where user themes are read from: `themes/` beside `settings.json`
    /// (`None` in tests unless they set one).
    pub themes_dir: Option<PathBuf>,
    /// Bumped when the theme catalog changes, so windows redraw with it.
    pub themes_revision: u64,
    /// The newest user-theme read; an older one landing late is dropped.
    themes_generation: u64,
    /// The layout themes: the built-ins and the user's
    /// (`<config>/layouts/*.css`, `domain::layout`).
    pub layouts: crate::domain::layout::LayoutCatalog,
    /// `layouts/` beside `settings.json` (`None` in tests unless set).
    pub layouts_dir: Option<PathBuf>,
    /// Bumped when the layout catalog changes.
    pub layouts_revision: u64,
    layouts_generation: u64,
    /// The native window material offered on this platform (macOS vibrancy,
    /// Windows 11 acrylic/Mica, `None` on Linux). Overridable in tests.
    pub platform_material: Option<explorer_platform::translucency::Material>,
    /// The platform whose window chrome this process draws (`WindowOs::current`);
    /// tests set another to check its rules on any host.
    pub window_os: crate::domain::titlebar::WindowOs,
    /// `prefers-reduced-transparency: reduce` (tests may toggle it).
    pub reduced_transparency: bool,
    /// The host text service (`model::ai`): the platform's in the app
    /// (`ui::run`), one that refuses everything otherwise, so no test can
    /// reach a provider or the OS keyring unless it installs a fake.
    pub ai: Arc<dyn crate::model::ai::TextService>,
    /// The commit graph's GitHub service: the shared platform one in the
    /// app (`ui::run`), [`crate::model::github::Offline`] otherwise, so no
    /// test reaches GitHub or runs `gh` unless it installs a fake.
    pub github: Arc<dyn crate::model::github::GitHub>,
    /// Author-avatar lookups for the commit graph: the shared platform
    /// resolver in the app (`ui::run`), [`crate::model::avatars::Offline`]
    /// otherwise, so no test reaches GitHub or Gravatar unless it installs
    /// a fake.
    pub avatars: Arc<dyn crate::model::avatars::AvatarSource>,
    /// The plugin host: built-in plugins' contributions (`ui::plugins`).
    pub plugins: crate::ui::plugins::Host,
    /// Installed packages (`model::plugins`): the shared lifecycle in the
    /// app, an in-memory catalogue otherwise.
    pub packages: Arc<dyn crate::model::plugins::Packages>,
    /// Bumped when packages change (here or `plugins:changed` from the
    /// host); open Plugins dialogs list again.
    pub packages_revision: u64,
    /// Package failures shown on their rows (#1597).
    pub package_failures: crate::model::plugins::Failures,
    /// Events from the plugin host (`model::plugins::HostSink`); `ui::init`
    /// drains them.
    pub(crate) plugin_events:
        Option<futures::channel::mpsc::UnboundedReceiver<(String, serde_json::Value)>>,
    /// Each window's AI lifetime (`WindowAi`), by its session client, so
    /// views inside a window (the rename box) take the same owner check.
    pub(crate) ai_owners: std::collections::HashMap<u64, crate::model::ai::WindowOwner>,
    /// The built-in image jobs (`model::image_jobs`): the platform's job
    /// entry points in the app, a port that refuses otherwise.
    pub image_jobs: Arc<dyn crate::model::image_jobs::ImageJobs>,
    /// What the preview pane reads (`model::preview::Loader`): the files on
    /// disk; tests may hold a load to see the pane while it runs.
    pub preview_loader: Arc<dyn crate::model::preview::Loader>,
    /// The image editor's capture and save (`model::image_crop`).
    pub image_crop: Arc<dyn crate::model::image_crop::ImageCrop>,
    /// Their API keys: the shared plugin storage in the app, memory
    /// otherwise, so no test reads a real key.
    pub plugin_keys: Arc<dyn crate::model::image_jobs::PluginKeys>,
    /// The durable package job bridge: the platform's in the app, none
    /// otherwise.
    pub package_jobs: Arc<dyn crate::model::image_jobs::PackageJobs>,
    /// The preview's video decoder (`model::video`): ffmpeg in the app
    /// (`ui::run`); none otherwise, so a video reads as if ffmpeg were
    /// missing. Tests install `model::video::testing::FakeDecoder`.
    pub video_decoder: Option<Arc<dyn crate::model::video::Decoder>>,
    /// Where a video's sound plays: the default output device in the app;
    /// otherwise no device is ever opened (tests install
    /// `model::video::testing::FakeSink`).
    pub audio_sink: Option<Arc<dyn crate::model::video::AudioSink>>,
    /// The monotonic clock a silent video plays on (tests install
    /// `model::video::testing::ManualClock`).
    pub media_clock: Arc<dyn crate::model::video::MediaClock>,
    /// The wall clock at the executor instant it was read: job times are
    /// epoch milliseconds that follow the executor's clock (tests advance it).
    pub(crate) clock_base: std::cell::Cell<Option<(u64, std::time::Instant)>>,
}

/// Entry in the live window registry (`A:182`, #2007), keyed by window id.
/// Tracks both explorer windows and non-explorer windows (e.g. pickers) so
/// tab drop hit-testing and transfer admission use live registry state.
pub struct WindowEntry {
    pub handle: gpui_kit::AnyWindowHandle,
    pub visible: bool,
    pub accepts_transfers: bool,
    pub closing: bool,
}

/// A recovery storage folder of this process's own, under the temp
/// directory, removed when its state drops. The first one a process makes
/// also removes those of processes that have exited (Linux).
struct PrivateStorage(PathBuf);

impl PrivateStorage {
    const PREFIX: &'static str = "explorer-gpui-recovery-";

    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static SWEEP: std::sync::Once = std::sync::Once::new();
        let tmp = std::env::temp_dir();
        SWEEP.call_once(|| Self::sweep(&tmp));
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(tmp.join(format!("{}{}-{n}", Self::PREFIX, std::process::id())))
    }

    /// Removes storage folders whose process is gone.
    fn sweep(tmp: &Path) {
        if !cfg!(target_os = "linux") {
            return;
        }
        for entry in std::fs::read_dir(tmp).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(Self::PREFIX)) else {
                continue;
            };
            let Some(pid) = rest.split('-').next().filter(|p| p.parse::<u32>().is_ok()) else {
                continue;
            };
            if !Path::new("/proc").join(pid).exists() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

impl Drop for PrivateStorage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The state of [`AppState::update_settings_soon`]'s background write.
#[derive(Debug, Default)]
struct SoonWrite {
    /// A write is deferred to the end of this effect cycle.
    scheduled: bool,
    /// A write is running off the UI thread.
    in_flight: bool,
    /// Settings changed while it ran: write again when it lands.
    again: bool,
    /// Failed saves since the last one that landed: the retry's backoff.
    failures: u32,
    /// A retry of a failed save is waiting for its backoff.
    retry_scheduled: bool,
}

/// First retry of a failed settings save (`config-merge-sync.ts`'s
/// `RETRY_BASE_MS`); it doubles up to [`SETTINGS_RETRY_MAX`].
const SETTINGS_RETRY_BASE: std::time::Duration = std::time::Duration::from_secs(1);
const SETTINGS_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(30);

/// The wait before retrying a settings save that failed `failures` times
/// before: 1 s, 2 s, 4 s, … capped at 30 s.
fn settings_retry_delay(failures: u32) -> std::time::Duration {
    SETTINGS_RETRY_BASE
        .saturating_mul(1u32 << failures.min(5))
        .min(SETTINGS_RETRY_MAX)
}

/// Where [`AppState::spawn_blocking`] runs its job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockingPool {
    /// The platform runtime's growing blocking pool (`model::platform`), so
    /// a job stuck on a hung mount never holds one of GPUI's fixed threads.
    Platform,
    /// GPUI's background executor. Headless UI tests use it: the test
    /// scheduler runs it deterministically on the test thread.
    Executor,
}

impl BlockingPool {
    /// Runs `work` on this pool; `executor` awaits it (and runs it, for
    /// [`BlockingPool::Executor`]).
    pub fn spawn<R, F>(self, executor: &BackgroundExecutor, work: F) -> Task<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        match self {
            BlockingPool::Platform => executor.spawn(crate::model::platform::spawn_blocking(work)),
            BlockingPool::Executor => executor.spawn(async move { work() }),
        }
    }
}

/// Opens a file with its default application, at a line when one is given
/// (content search results).
pub type Launcher = Arc<dyn Fn(&Path, Option<u32>) -> Result<(), String> + Send + Sync>;

/// Opens a file the way the WebView does (`files::external_apps::open_file`,
/// or `open_file_at_line` for a content search hit): on Linux the handler
/// comes from the extension through xdg-mime and gtk-launch (`e2ed5bb44`),
/// not from xdg-open's content sniffing.
pub fn system_launcher() -> Launcher {
    use explorer_platform::files::external_apps::{open_file, open_file_at_line};
    Arc::new(|path: &Path, line: Option<u32>| {
        let wire = crate::domain::wire::to_wire(path);
        let opened = match line {
            Some(line) => futures::executor::block_on(crate::model::platform::spawn(
                open_file_at_line(wire, line),
            )),
            None => futures::executor::block_on(crate::model::platform::spawn(open_file(wire))),
        };
        opened.map_err(|e| e.to_string())
    })
}

impl Global for AppState {}

impl AppState {
    /// Loads `store_path` (`gpui-state.json`) and the `settings.json` beside
    /// it; `None` keeps everything in memory (tests).
    pub fn new(store_path: Option<PathBuf>) -> Self {
        Self::open(store_path, true)
    }

    /// [`AppState::new`] for a process beside the profile's own instance
    /// (the FileChooser portal): it reads `gpui-state.json` but never writes
    /// it back over that instance's state.
    pub fn reading(store_path: Option<PathBuf>) -> Self {
        Self::open(store_path, false)
    }

    fn open(store_path: Option<PathBuf>, writes: bool) -> Self {
        let opened = store_path
            .as_deref()
            .map(|p| Store::open(p, Self::now_ms()));
        let store_notice = opened.as_ref().and_then(|o| o.notice());
        // A file that exists but could not be read is never written over:
        // this session keeps its state in memory (W-R1).
        let persist = writes && opened.as_ref().is_none_or(|o| o.persist);
        let saved_to = store_path.clone().filter(|_| persist);
        let legacy_keybindings = opened.as_ref().and_then(|o| o.legacy_keybindings.clone());
        let mut store = opened.map(|o| o.store).unwrap_or_default();
        let mut settings = Settings::default();
        let mut settings_file = None;
        if let Some(store_path) = &store_path {
            let path = store_path.with_file_name(settings_file::FILE_NAME);
            let (file, loaded) = SettingsFile::load(path);
            settings = loaded;
            settings_file = Some(SharedSettingsFile::new(file));
        }
        let themes_dir = settings_file
            .as_ref()
            .and_then(|f: &SharedSettingsFile| f.path().parent().map(|d| d.join("themes")));
        let config_dir = settings_file
            .as_ref()
            .and_then(|f| f.path().parent().map(Path::to_path_buf));
        // An in-memory profile is a fresh one: no file, nothing pinned.
        let mut keybindings_version = crate::domain::keybinding_migration::CURRENT_VERSION;
        let mut keybindings_error = None;
        if let Some(dir) = &config_dir {
            let path = dir.join(crate::model::keybindings_file::FILE_NAME);
            let loaded = crate::model::keybindings_file::load(&path, legacy_keybindings.as_ref());
            store.keybindings = loaded.bindings;
            keybindings_version = loaded.version;
            keybindings_error = loaded.error.map(|e| {
                log::warn!("{} left as it is: {e}", path.display());
                e.to_string()
            });
            // `keybindings.json` holds the legacy overrides now: the store
            // drops them at once, before any edit a re-merge could undo. The
            // stamp file stays (a crash between the two writes re-merges the
            // same overrides at the right stamp).
            if let (Some(store_path), None) = (&saved_to, &keybindings_error) {
                if store
                    .unknown
                    .remove(crate::model::store::LEGACY_KEYBINDINGS)
                    .is_some()
                {
                    if let Err(e) = store.save(store_path) {
                        log::warn!("{} could not be saved: {e}", store_path.display());
                    }
                }
            }
        }
        let (mut folder_views, mut manual_hidden) = Default::default();
        sync_keyed(
            config_dir
                .as_ref()
                .map(|d| d.join(FOLDER_VIEWS_FILE))
                .as_deref(),
            &mut folder_views,
            &mut BTreeSet::new(),
            None,
        )
        .ok();
        sync_keyed(
            config_dir
                .as_ref()
                .map(|d| d.join(MANUAL_HIDDEN_FILE))
                .as_deref(),
            &mut manual_hidden,
            &mut BTreeSet::new(),
            None,
        )
        .ok();
        let layouts_dir = themes_dir
            .as_ref()
            .and_then(|d| d.parent())
            .map(|d| d.join("layouts"));
        let (changes_tx, changes_rx) = futures::channel::mpsc::unbounded();
        let changed: crate::model::mutations::ChangedDirs = Arc::new(move |dirs| {
            let _ = changes_tx.unbounded_send(dirs);
        });
        // A private recovery storage per state, and default budgets: tests
        // (even those with a store path) never touch the user's recovery
        // records. The app switches to the shared ones (`with_app_recovery`).
        let private_storage = PrivateStorage::new();
        let storage = private_storage.0.clone();
        let runtime = crate::model::mutations::runtime(storage.clone(), false, changed.clone());
        let home = dirs::home_dir()
            .map(|h| crate::domain::wire::to_wire(&h))
            .unwrap_or_else(|| "/".into());
        let closed_tabs = crate::domain::window_session::ClosedTabStack::from_persisted(
            store.closed_tabs.clone(),
        );
        Self {
            settings,
            settings_file,
            settings_generation: 0,
            settings_write: SoonWrite::default(),
            settings_error: None,
            store,
            store_path: saved_to,
            store_notice,
            store_writer: Default::default(),
            store_generation: 0,
            session_dirty: false,
            quitting: false,
            home,
            clipboard: Default::default(),
            image_pastes: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            os_clipboard: Rc::new(crate::model::clipboard::Memory::default()),
            #[cfg(not(any(test, feature = "test-support")))]
            os_clipboard: Rc::new(crate::model::clipboard::Platform),
            watcher: Rc::new(NotifyWatcher),
            config_watcher: Rc::new(crate::model::config_watch::PlatformConfigWatcher),
            launcher: system_launcher(),
            open_with: crate::model::open_with::Apps::system(),
            open_history: Default::default(),
            open_history_file: crate::model::open_history::Persistence::memory().0,
            transfers: Rc::new(futures::lock::Mutex::new(())),
            git_undo: UndoLedger::default(),
            git_graph_cache: crate::model::git_graph::GraphSnapshotCache::default(),
            git_graph_leases: Default::default(),
            git_graph_views: Default::default(),
            status_scans: Arc::default(),
            git_commit_files: Default::default(),
            listing_latency: std::time::Duration::ZERO,
            prune: Coalesce::default(),
            history: None,
            history_link: Default::default(),
            command_history: None,
            command_pending: Vec::new(),
            command_busy: false,
            command_history_revision: 0,
            blocking: BlockingPool::Platform,
            svg: Arc::default(),
            pdf_reader: crate::model::pdf::platform_reader(),
            pdf_links: crate::model::pdf::refusing_links(),
            #[cfg(any(test, feature = "test-support"))]
            entry_lineage: Arc::new(crate::model::entry_lineage::EmptyEntryLineage),
            #[cfg(not(any(test, feature = "test-support")))]
            entry_lineage: Arc::new(crate::model::entry_lineage::PlatformEntryLineage),
            math: Arc::default(),
            decoded: Arc::default(),
            trash_revision: 0,
            dir_changes: Vec::new(),
            drives: Vec::new(),
            drive_mounter: refusing_drive_mounter(),
            mounting: Default::default(),
            drives_refresh: None,
            peek_notice: Default::default(),
            crash_dir: None,
            mutations: crate::model::mutations::Mutations::new(runtime),
            sessions: Default::default(),
            app_drag: None,
            open_pickers: 0,
            report: Default::default(),
            report_draft_file: None,
            report_writer: Default::default(),
            report_sender: crate::ui::report::refusing_sender(),
            url_opener: crate::ui::report::refusing_opener(),
            update_checker: no_update_checker(),
            update_installer: refusing_update_installer(),
            recent_errors: crate::ui::report::no_errors(),
            recent_actions: crate::ui::report::process_actions(),
            report_clipboard: crate::ui::report::no_clipboard(),
            report_token: crate::ui::report::no_token(),
            report_token_save: crate::ui::report::no_token_saver(),
            report_token_clear: crate::ui::report::no_token_clearer(),
            log_dir: None,
            slow_loads: Vec::new(),
            attached_crash: None,
            workspaces: Default::default(),
            window_order: Vec::new(),
            focus_history: Vec::new(),
            windows: Default::default(),
            live_sessions: Default::default(),
            close_recorded: Default::default(),
            close_by_transfer: Default::default(),
            closed_tabs,
            platform_work: Default::default(),
            platform_prompts: Default::default(),
            runtime_changes: Some(changes_rx),
            recovery: Default::default(),
            recovery_owner: None,
            recovery_storage: storage,
            changed_dirs: changed,
            private_storage: Some(private_storage),
            jobs: Default::default(),
            manual_hidden,
            folder_views,
            manual_hidden_unsaved: BTreeSet::new(),
            folder_views_unsaved: BTreeSet::new(),
            keybindings_version,
            keybindings_unsaved: BTreeSet::new(),
            keybindings_error,
            wallpaper: crate::ui::file_actions::refusing_wallpaper(),
            terminal: crate::ui::file_actions::refusing_terminal(),
            recycle_bin: crate::ui::file_actions::refusing_recycle_bin(),
            trash_lister: crate::ui::file_actions::default_trash_lister(),
            themes: Default::default(),
            themes_dir,
            themes_revision: 0,
            themes_generation: 0,
            layouts: Default::default(),
            layouts_dir,
            layouts_revision: 0,
            layouts_generation: 0,
            platform_material: crate::ui::translucency::shell_material(),
            window_os: crate::domain::titlebar::WindowOs::current(),
            reduced_transparency: false,
            #[cfg(any(test, feature = "test-support"))]
            ai: Arc::new(crate::model::ai::Refusing),
            #[cfg(not(any(test, feature = "test-support")))]
            ai: Arc::new(crate::model::ai::Platform),
            github: Arc::new(crate::model::github::Offline),
            avatars: Arc::new(crate::model::avatars::Offline),
            plugins: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            packages: Arc::new(crate::model::plugins::Memory::default()),
            #[cfg(not(any(test, feature = "test-support")))]
            packages: Arc::new(crate::model::plugins::Platform),
            packages_revision: 0,
            package_failures: Default::default(),
            plugin_events: None,
            ai_owners: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            image_jobs: Arc::new(crate::model::image_jobs::Unavailable),
            #[cfg(not(any(test, feature = "test-support")))]
            image_jobs: Arc::new(crate::model::image_jobs::Platform),
            preview_loader: Arc::new(crate::model::preview::Native),
            image_crop: Arc::new(crate::model::image_crop::Native),
            #[cfg(any(test, feature = "test-support"))]
            plugin_keys: Arc::new(crate::model::image_jobs::MemoryKeys::default()),
            #[cfg(not(any(test, feature = "test-support")))]
            plugin_keys: Arc::new(crate::model::image_jobs::PlatformKeys),
            #[cfg(any(test, feature = "test-support"))]
            package_jobs: Arc::new(crate::model::image_jobs::NoPackageJobs),
            #[cfg(not(any(test, feature = "test-support")))]
            package_jobs: Arc::new(crate::model::image_jobs::PlatformPackageJobs),
            video_decoder: None,
            audio_sink: None,
            media_clock: Arc::new(crate::model::video::Monotonic::default()),
            clock_base: Default::default(),
        }
    }

    /// Now, in epoch milliseconds on the executor's clock (job times).
    pub fn clock_ms(cx: &App) -> u64 {
        let now = cx.background_executor().now();
        let state = Self::get(cx);
        let (epoch, at) = state.clock_base.get().unwrap_or_else(|| {
            let epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            state.clock_base.set(Some((epoch, now)));
            (epoch, now)
        });
        epoch + now.saturating_duration_since(at).as_millis() as u64
    }

    /// Reads the user themes before the first window draws (no flash of the
    /// fallback theme). Bounded reads: the platform skips files over
    /// 512 KiB, FIFOs and anything unreadable.
    pub fn load_user_themes_now(&mut self) {
        if let Some(dir) = &self.themes_dir {
            let files = read_user_themes(dir);
            self.themes = crate::domain::theme::ThemeCatalog::new(&files);
        }
    }

    /// A user theme file changed: re-reads the folder off the UI thread.
    /// Reads overlap freely; only the newest one's result is adopted, so a
    /// slow read can never replace a newer catalog.
    pub fn reload_user_themes(cx: &mut App) {
        let Some(dir) = AppState::get(cx).themes_dir.clone() else {
            return;
        };
        let state = cx.global_mut::<AppState>();
        state.themes_generation += 1;
        let generation = state.themes_generation;
        // Reading and parsing both stay off the UI thread.
        let read = AppState::spawn_blocking(cx, move || {
            crate::domain::theme::ThemeCatalog::new(&read_user_themes(&dir))
        });
        cx.spawn(async move |cx| {
            let catalog = read.await;
            cx.update(|cx| {
                if AppState::get(cx).themes_generation != generation {
                    return;
                }
                let state = cx.global_mut::<AppState>();
                if state.themes != catalog {
                    state.themes = catalog;
                    state.themes_revision += 1;
                }
            })
        })
        .detach();
    }

    /// Reads the user layouts before the first window draws, so a user
    /// layout paints on the first frame.
    pub fn load_user_layouts_now(&mut self) {
        if let Some(dir) = &self.layouts_dir {
            self.layouts = crate::domain::layout::LayoutCatalog::new(&read_user_layouts(dir));
        }
    }

    /// A user layout file changed: re-reads the folder off the UI thread;
    /// only the newest read is adopted (as [`Self::reload_user_themes`]).
    pub fn reload_user_layouts(cx: &mut App) {
        let Some(dir) = AppState::get(cx).layouts_dir.clone() else {
            return;
        };
        let state = cx.global_mut::<AppState>();
        state.layouts_generation += 1;
        let generation = state.layouts_generation;
        let read = AppState::spawn_blocking(cx, move || {
            crate::domain::layout::LayoutCatalog::new(&read_user_layouts(&dir))
        });
        cx.spawn(async move |cx| {
            let catalog = read.await;
            cx.update(|cx| {
                if AppState::get(cx).layouts_generation != generation {
                    return;
                }
                let state = cx.global_mut::<AppState>();
                if state.layouts != catalog {
                    state.layouts = catalog;
                    state.layouts_revision += 1;
                    cx.refresh_windows();
                }
            })
        })
        .detach();
    }

    /// The app's file mutations: the Tauri app's recovery storage (so an
    /// operation interrupted in either shell is listed in both, and their
    /// admission lock arbitrates between them) and its budgets from the
    /// shared `settings.json`. Call before `ui::init`; without a data
    /// directory the private storage stays.
    pub fn with_app_recovery(mut self) -> Self {
        if let Some(storage) = crate::model::mutations::app_recovery_storage() {
            let runtime =
                crate::model::mutations::runtime(storage.clone(), true, self.changed_dirs.clone());
            self.mutations = crate::model::mutations::Mutations::new(runtime);
            self.recovery_storage = storage;
            self.private_storage = None;
        }
        self
    }

    /// Something in this process changed the trash.
    pub fn trash_changed(cx: &mut App) {
        cx.global_mut::<AppState>().trash_revision += 1;
    }

    /// This process changed the contents of `dirs` (wire paths).
    pub fn dirs_changed(cx: &mut App, dirs: impl IntoIterator<Item = String>) {
        /// Enough for every view to catch up between two notifications.
        const KEPT: usize = 256;
        let state = cx.global_mut::<AppState>();
        let mut seq = state.dir_changes.last().map_or(0, |(s, _)| *s);
        // One entry per folder: a batch moving many files out of one folder
        // must not push its destination out of the kept window.
        let mut seen = std::collections::HashSet::new();
        for dir in dirs {
            if seen.insert(dir.clone()) {
                seq += 1;
                state.dir_changes.push((seq, dir));
            }
        }
        let excess = state.dir_changes.len().saturating_sub(KEPT);
        state.dir_changes.drain(..excess);
        let changed: Vec<String> = seen.into_iter().collect();
        crate::ui::resolutions::contents_changed(changed.iter().map(String::as_str), cx);
    }

    /// The newest [`AppState::dir_changes`] sequence number.
    pub fn dir_change_seq(cx: &App) -> u64 {
        Self::get(cx).dir_changes.last().map_or(0, |(s, _)| *s)
    }

    /// Runs blocking filesystem work off the UI thread, on the pool
    /// [`AppState::blocking`] names; in flight until it returns
    /// (`ui::mutations::settled`).
    pub fn spawn_blocking<R, F>(cx: &App, work: F) -> Task<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        let busy = crate::ui::mutations::Counted::new(&Self::get(cx).platform_work);
        let task = Self::get(cx).blocking.spawn(cx.background_executor(), work);
        cx.spawn(async move |_| {
            let output = task.await;
            drop(busy);
            output
        })
    }

    /// Runs a watch registration ([`crate::model::watch::PendingWatch`])
    /// off the UI thread: its gate (a test's stalled registration), then
    /// its work on the blocking pool, since a registration `stat`s the
    /// folder and a hung mount holds it. Dropping the task before it lands
    /// drops the watch it makes with it, so a caller that keeps the task in
    /// the slot it fills, and checks on landing that the slot still wants
    /// it, leaks no late watch. A stuck registration holds its own pool
    /// thread, as a stuck listing does, and with `NotifyWatcher` every later
    /// registration on the same filesystem (its native watcher registers
    /// one folder at a time); other filesystems' are unaffected (DV2-R2,
    /// WATCH-1).
    pub fn spawn_registration<W: Send + 'static>(
        cx: &App,
        pending: crate::model::watch::PendingWatch<W>,
    ) -> Task<W> {
        let crate::model::watch::PendingWatch {
            work,
            gate,
            waits_on_test,
        } = pending;
        let (pool, executor) = (Self::get(cx).blocking, cx.background_executor().clone());
        let counter = Self::get(cx).platform_work.clone();
        cx.spawn(async move |_| {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            // In flight from the gate (a test's stall) to its return.
            let _busy = (!waits_on_test).then(|| crate::ui::mutations::Counted::new(&counter));
            pool.spawn(&executor, work).await
        })
    }

    pub fn get(cx: &App) -> &AppState {
        cx.global::<AppState>()
    }

    /// Hides or shows entries by hand, and saves `manual-hidden.json`.
    pub fn update_manual_hidden(
        cx: &mut App,
        f: impl FnOnce(&mut crate::domain::manual_hidden::ManualHidden) -> bool,
    ) {
        let path = AppState::get(cx).config_file(MANUAL_HIDDEN_FILE);
        let state = cx.global_mut::<AppState>();
        let mut next = (*state.manual_hidden).clone();
        if f(&mut next) {
            commit_keyed(
                path.as_deref(),
                &mut state.manual_hidden,
                &mut state.manual_hidden_unsaved,
                next,
            );
            cx.refresh_windows();
        }
    }

    /// Adopts another writer's `manual-hidden.json` (the WebView's
    /// `manualHiddenStore.reloadFromDisk`).
    pub fn reload_manual_hidden(cx: &mut App) {
        let path = AppState::get(cx).config_file(MANUAL_HIDDEN_FILE);
        let state = cx.global_mut::<AppState>();
        if sync_keyed(
            path.as_deref(),
            &mut state.manual_hidden,
            &mut state.manual_hidden_unsaved,
            None,
        )
        .unwrap_or(false)
        {
            cx.refresh_windows();
        }
    }

    /// `name` in the config folder, beside `settings.json`; `None` keeps
    /// its document in memory.
    fn config_file(&self, name: &str) -> Option<PathBuf> {
        self.settings_dir().map(|d| d.join(name))
    }

    /// Sets `folder`'s Tiles icon size and saves `folder-views.json`
    /// (`folderViewsStore.set`).
    pub fn set_folder_tile_size(
        cx: &mut App,
        folder: &str,
        size: crate::domain::thumbnails::ThumbnailSize,
    ) {
        let path = AppState::get(cx).config_file(FOLDER_VIEWS_FILE);
        let state = cx.global_mut::<AppState>();
        let mut next = (*state.folder_views).clone();
        next.set_tile_size(folder, size);
        commit_keyed(
            path.as_deref(),
            &mut state.folder_views,
            &mut state.folder_views_unsaved,
            next,
        );
        cx.refresh_windows();
    }

    /// Adopts another writer's `folder-views.json` (the WebView's
    /// `folderViewsStore.reloadFromDisk`).
    pub fn reload_folder_views(cx: &mut App) {
        let path = AppState::get(cx).config_file(FOLDER_VIEWS_FILE);
        let state = cx.global_mut::<AppState>();
        if sync_keyed(
            path.as_deref(),
            &mut state.folder_views,
            &mut state.folder_views_unsaved,
            None,
        )
        .unwrap_or(false)
        {
            cx.refresh_windows();
        }
    }

    /// Mutates and persists the store.
    pub fn update_store(cx: &mut App, f: impl FnOnce(&mut Store)) {
        let state = cx.global_mut::<AppState>();
        f(&mut state.store);
        state.save_store_now();
    }

    /// As [`AppState::update_store`] for frequent changes: the file is
    /// written off the UI thread, once per effect cycle (the session's
    /// deferred write), so a preview recording its folder on each
    /// selection does not stall arrow-key browsing.
    pub fn update_store_soon(cx: &mut App, f: impl FnOnce(&mut Store)) {
        f(&mut cx.global_mut::<AppState>().store);
        Self::schedule_session_write(cx);
    }

    /// Writes the whole store now, on this thread. It carries the latest
    /// session too, so a deferred session write is no longer needed.
    pub fn flush_session_now(cx: &mut App) {
        cx.global_mut::<AppState>().save_store_now();
    }

    fn save_store_now(&mut self) {
        let Some(path) = self.store_path.clone() else {
            return;
        };
        self.session_dirty = false;
        self.store_generation += 1;
        let written = self.store.to_bytes().and_then(|bytes| {
            self.store_writer
                .write(&path, &bytes, self.store_generation)
        });
        if let Err(e) = written {
            eprintln!("explorer-gpui: failed to save state: {e}");
        }
    }

    /// Writes the session changes recorded during this effect cycle off the
    /// UI thread, once: navigation and tab switches record the session
    /// often, and a whole-file write each time stalled the UI thread. The
    /// snapshot is taken here, so a newer one written meanwhile (any
    /// [`AppState::update_store`], or quitting) is never overwritten by it.
    fn schedule_session_write(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        if state.session_dirty || state.store_path.is_none() {
            state.session_dirty = true;
            return;
        }
        state.session_dirty = true;
        cx.defer(|cx| {
            let state = cx.global_mut::<AppState>();
            if !std::mem::take(&mut state.session_dirty) {
                return; // a synchronous save already carried it
            }
            let Some(path) = state.store_path.clone() else {
                return;
            };
            let bytes = match state.store.to_bytes() {
                Ok(bytes) => bytes,
                Err(e) => {
                    eprintln!("explorer-gpui: failed to save state: {e}");
                    return;
                }
            };
            state.store_generation += 1;
            let generation = state.store_generation;
            let writer = state.store_writer.clone();
            let write =
                AppState::spawn_blocking(cx, move || writer.write(&path, &bytes, generation));
            cx.spawn(async move |cx| {
                let Err(e) = write.await else {
                    return;
                };
                eprintln!("explorer-gpui: failed to save state: {e}");
                // Tried again with the latest snapshot, unless a newer write
                // has started since: it carries this change (W-R5).
                cx.background_executor().timer(SESSION_WRITE_RETRY).await;
                cx.update(|cx| {
                    if cx.global::<AppState>().store_generation == generation {
                        Self::schedule_session_write(cx);
                    }
                });
            })
            .detach();
        });
    }

    /// The app is quitting (an `on_app_quit` observer, which runs before
    /// GPUI releases the windows): from now on window closes keep the
    /// session as it is and push nothing onto the closed-window stack, and
    /// the latest session is written before the process ends. The session
    /// marker goes first (`model::crash::start_session`).
    pub fn app_quitting(cx: &mut App) {
        // First: every orderly exit removes the session marker (#1686).
        explorer_platform::session_marker::disarm();
        if !cx.has_global::<AppState>() {
            return;
        }
        let state = cx.global_mut::<AppState>();
        state.quitting = true;
        state.save_store_now();
        // A slider step still waiting for its background write.
        Self::save_settings(cx);
    }

    /// Allocates the next monotonic close sequence across panes, tabs and
    /// windows in this process.
    pub fn next_close_seq(cx: &mut App) -> u64 {
        cx.global_mut::<AppState>().closed_tabs.next_seq()
    }

    /// Pushes a closed tab or closed window onto the app-wide stack and
    /// persists `store.closed_tabs`.
    pub fn push_closed_tab(
        record: crate::domain::window_session::ClosedTabRecord,
        peeks: Vec<crate::domain::folder_peek::ExpandedPaths>,
        cx: &mut App,
    ) {
        let pushed = cx.global_mut::<AppState>().closed_tabs.push(record, peeks);
        if pushed {
            let records = AppState::get(cx).closed_tabs.records().to_vec();
            AppState::update_store(cx, |s| s.closed_tabs = records);
        }
    }

    /// Pops the most recently closed tab or closed window from the app-wide
    /// stack and persists `store.closed_tabs`.
    pub fn pop_closed_tab(
        cx: &mut App,
    ) -> Option<(
        crate::domain::window_session::ClosedTabRecord,
        Vec<crate::domain::folder_peek::ExpandedPaths>,
    )> {
        let popped = cx.global_mut::<AppState>().closed_tabs.pop()?;
        let records = AppState::get(cx).closed_tabs.records().to_vec();
        AppState::update_store(cx, |s| s.closed_tabs = records);
        Some(popped)
    }

    /// Updates window `client`'s session snapshot and persists all live
    /// windows to `store.session`.
    /// A view that outlives its window (a strong handle elsewhere) is
    /// ignored once the window has closed, so it cannot put the dead window
    /// back into the session; so is everything after quitting began.
    pub fn record_window_session(
        client: u64,
        snapshot: crate::domain::window_session::SavedWindow,
        cx: &mut App,
    ) {
        let state = cx.global_mut::<AppState>();
        if state.quitting || !state.windows.contains_key(&client) {
            return;
        }
        if !state.window_order.contains(&client) {
            state.window_order.push(client);
        }
        state.live_sessions.insert(client, snapshot);
        let session: Vec<_> = state
            .window_order
            .iter()
            .filter_map(|id| state.live_sessions.get(id).cloned())
            .collect();
        if !session.is_empty() && state.store.session != session {
            state.store.session = session;
            AppState::schedule_session_write(cx);
        }
    }

    /// Whether an explorer window other than `client` is open and not
    /// closing: when none is, `client` closing ends the app, and the next
    /// launch restores it from the session rather than the closed stack.
    pub fn other_windows_open(client: u64, cx: &App) -> bool {
        let state = Self::get(cx);
        state
            .window_order
            .iter()
            .any(|&id| id != client && state.windows.get(&id).is_some_and(|e| !e.closing))
    }

    /// Whether `client` is currently registered in the live window registry.
    pub fn has_window(client: u64, cx: &App) -> bool {
        Self::get(cx).windows.contains_key(&client)
    }

    /// `client` gained focus (`FocusHistory::record`).
    pub fn window_focused(client: u64, cx: &mut App) {
        let history = &mut cx.global_mut::<AppState>().focus_history;
        history.retain(|&id| id != client);
        history.push(client);
        if history.len() > 64 {
            history.remove(0);
        }
    }

    /// Registers a live explorer window in the process window registry (`A:182`, #2007).
    pub fn register_window(client: u64, handle: gpui_kit::AnyWindowHandle, cx: &mut App) {
        cx.global_mut::<AppState>().windows.insert(
            client,
            WindowEntry {
                handle,
                visible: true,
                accepts_transfers: true,
                closing: false,
            },
        );
    }

    /// Registers a non-explorer window (such as a picker or unready native
    /// window) so drop hit-testing sees it when visible and rejects transfers
    /// cleanly instead of tearing off a new window over it.
    pub fn register_non_explorer_window(
        client: u64,
        handle: gpui_kit::AnyWindowHandle,
        visible: bool,
        cx: &mut App,
    ) {
        cx.global_mut::<AppState>().windows.insert(
            client,
            WindowEntry {
                handle,
                visible,
                accepts_transfers: false,
                closing: false,
            },
        );
    }

    /// Updates a registered window's visibility and transfer readiness (for
    /// hidden, unready, or non-explorer target checks).
    pub fn set_window_transfer_state(
        client: u64,
        visible: bool,
        accepts_transfers: bool,
        cx: &mut App,
    ) {
        if let Some(entry) = cx.global_mut::<AppState>().windows.get_mut(&client) {
            entry.visible = visible;
            entry.accepts_transfers = accepts_transfers;
        }
    }

    /// Marks a window as closing before `window.remove_window()` finishes
    /// asynchronously, fencing out any in-flight tab transfer admission.
    pub fn mark_window_closing(client: u64, cx: &mut App) {
        if let Some(entry) = cx.global_mut::<AppState>().windows.get_mut(&client) {
            entry.closing = true;
            entry.accepts_transfers = false;
        }
    }

    /// The explorer window `handle` shows, if it is one.
    pub fn client_of(handle: gpui_kit::AnyWindowHandle, cx: &App) -> Option<u64> {
        Self::get(cx)
            .windows
            .iter()
            .find(|(_, entry)| entry.handle == handle)
            .map(|(client, _)| *client)
    }

    /// Returns the window a tab dragged out of `current` lands in at screen
    /// point `(sx, sy)` (`windowAtScreenPos`), skipping hidden/closing
    /// windows: `current` itself whenever it contains the point
    /// ([`crate::domain::tab_transfer::release_target`]), else the newest
    /// other window containing it. `current` is the source window, whose
    /// bounds are passed in so a window callback need not re-enter
    /// `handle.update`.
    ///
    /// Positions come from `Window::bounds()`. On Wayland GPUI reports the
    /// requested origin, which the compositor never updates (clients cannot
    /// learn where they are), so there the cross-window hit test runs on
    /// positions the compositor may not have honoured.
    pub fn window_at_screen_pos(
        sx: f32,
        sy: f32,
        current: Option<(u64, gpui_kit::Bounds<gpui_kit::Pixels>)>,
        cx: &mut App,
    ) -> Option<u64> {
        let candidates: Vec<(u64, gpui_kit::AnyWindowHandle, bool)> = {
            let state = AppState::get(cx);
            let mut order: Vec<u64> = state.window_order.iter().copied().rev().collect();
            for &id in state.windows.keys() {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            order
                .into_iter()
                .filter_map(|id| {
                    let e = state.windows.get(&id)?;
                    (!e.closing).then_some((id, e.handle, e.visible))
                })
                .collect()
        };
        let mut rects = Vec::with_capacity(candidates.len());
        for (id, handle, visible) in candidates {
            let b = match current {
                Some((cur_id, cur_bounds)) if cur_id == id => cur_bounds,
                _ => match handle.update(cx, |_, w, _| w.bounds()) {
                    Ok(b) => b,
                    Err(_) => continue,
                },
            };
            rects.push(crate::domain::tab_transfer::WindowRect {
                id,
                x: f32::from(b.origin.x),
                y: f32::from(b.origin.y),
                w: f32::from(b.size.width),
                h: f32::from(b.size.height),
                visible,
            });
        }
        match current {
            Some((source, _)) => {
                crate::domain::tab_transfer::release_target(&rects, source, sx, sy)
            }
            None => crate::domain::tab_transfer::window_at_screen_pos(&rects, sx, sy),
        }
    }

    /// Retires window `client` from the live session registry when it closes.
    /// While other windows stay open, pushes a closed-window snapshot (unless
    /// already recorded, or closed by a last-tab transfer) and drops the
    /// window from `store.session`. The last window to close stays in the
    /// session for the next launch and is not pushed, so it is restorable
    /// once; quitting (which releases every window) changes neither.
    pub fn window_closed(client: u64, cx: &mut App) {
        if !cx.has_global::<AppState>() {
            return;
        }
        let (snapshot, should_record, remaining_session) = {
            let state = cx.global_mut::<AppState>();
            state.windows.remove(&client);
            let recorded = state.close_recorded.remove(&client);
            let transferred = state.close_by_transfer.remove(&client);
            state.window_order.retain(|&id| id != client);
            state.focus_history.retain(|&id| id != client);
            let snapshot = state.live_sessions.remove(&client);
            if state.quitting {
                return;
            }
            let remaining: Vec<_> = state
                .window_order
                .iter()
                .filter_map(|id| state.live_sessions.get(id).cloned())
                .collect();
            let last = remaining.is_empty();
            (snapshot, !recorded && !transferred && !last, remaining)
        };
        if should_record {
            if let Some(win) = snapshot {
                if let Some(active_tab) = win
                    .tabs
                    .get(win.active_tab)
                    .or_else(|| win.tabs.first())
                    .cloned()
                {
                    let window_tabs = (win.tabs.len() > 1).then_some(win.clone());
                    let seq = AppState::next_close_seq(cx);
                    AppState::push_closed_tab(
                        crate::domain::window_session::ClosedTabRecord {
                            tab: active_tab,
                            closed_at: win.active_tab,
                            from_closed_window: true,
                            window_tabs,
                            closed_seq: seq,
                        },
                        Vec::new(),
                        cx,
                    );
                }
            }
        }
        // Only overwrite persisted session while other windows remain open:
        // closing the last window keeps its snapshot for next launch.
        if !remaining_session.is_empty() {
            AppState::update_store(cx, |s| s.session = remaining_session);
        }
    }

    /// No draft write is running or waiting (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn report_draft_idle(&self) -> bool {
        self.report_writer.idle()
    }

    /// Changes the Report Issue draft and saves its text if it changed.
    pub fn update_report(cx: &mut App, f: impl FnOnce(&mut crate::model::user_report::Drafts)) {
        f(&mut cx.global_mut::<AppState>().report);
        crate::ui::report::persist_draft(cx);
    }

    /// Records a slow directory-load diagnostic (#1022): keeps an in-memory
    /// ring of 20 (monotonically replacing pending with settled for the same
    /// trace ID) and forwards to `explorer_platform::load_diagnostics` when
    /// `log_dir` is configured.
    pub fn record_slow_load(
        cx: &mut App,
        record: explorer_platform::load_diagnostics::FrontendRecord,
    ) {
        const MAX_IN_MEMORY: usize = 20;
        let state = cx.global_mut::<AppState>();
        let stored = explorer_platform::load_diagnostics::StoredRecord {
            schema: 1,
            source: explorer_platform::load_diagnostics::Source::Frontend,
            record: record.clone(),
            native: None,
            blocker: None,
            filesystem: None,
            app_version: crate::ui::about::VERSION.to_string(),
            os: std::env::consts::OS.to_string(),
        };
        if let Some(existing) = state
            .slow_loads
            .iter_mut()
            .find(|entry| entry.record.id == record.id)
        {
            if existing.record.outcome == "pending" || record.outcome != "pending" {
                *existing = stored;
            }
        } else {
            state.slow_loads.push(stored);
            if state.slow_loads.len() > MAX_IN_MEMORY {
                state.slow_loads.remove(0);
            }
        }
        if let Some(dir) = state.log_dir.clone() {
            let _ = explorer_platform::load_diagnostics::record_slow_load(
                move || Ok(dir.join("slow-loads")),
                record,
            );
        }
    }

    /// Mutates the settings and persists the change to `settings.json`.
    /// Window views observe `AppState` and apply what changed.
    pub fn update_settings(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let state = cx.global_mut::<AppState>();
        let mut next = state.settings.clone();
        f(&mut next);
        next.sanitize();
        if next == state.settings {
            return;
        }
        state.settings = next;
        state.settings_generation += 1;
        Self::save_settings(cx);
    }

    /// As [`AppState::update_settings`] for a change made many times a
    /// second (a slider drag): `settings.json` is written off the UI thread,
    /// at most one write at a time, with the newest settings (the WebView's
    /// `writeConfigQueued`, latest wins).
    pub fn update_settings_soon(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let state = cx.global_mut::<AppState>();
        let mut next = state.settings.clone();
        f(&mut next);
        next.sanitize();
        if next == state.settings {
            return;
        }
        state.settings = next;
        state.settings_generation += 1;
        if std::mem::replace(&mut state.settings_write.scheduled, true) {
            return;
        }
        cx.defer(Self::write_settings_soon);
    }

    /// Starts the background write [`AppState::update_settings_soon`]
    /// scheduled, or leaves it for the one in flight to start when it lands.
    fn write_settings_soon(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        state.settings_write.scheduled = false;
        if state.settings_write.in_flight {
            state.settings_write.again = true;
            return;
        }
        let Some(file) = state.settings_file.clone() else {
            return;
        };
        state.settings_write.in_flight = true;
        let (settings, generation) = (state.settings.clone(), state.settings_generation);
        let write = AppState::spawn_blocking(cx, move || file.save(&settings, generation));
        cx.spawn(async move |cx| {
            let result = write.await;
            cx.update(|cx| {
                let state = cx.global_mut::<AppState>();
                state.settings_write.in_flight = false;
                let again = std::mem::take(&mut state.settings_write.again);
                // A newer change reports its own outcome.
                if generation == state.settings_generation {
                    Self::settings_saved(cx, result);
                }
                if again {
                    Self::write_settings_soon(cx);
                }
            })
        })
        .detach();
    }

    /// Reset All Settings (`settingsStore.reset()`): the file ends as the
    /// WebView's reset leaves it (every `DEFAULT_SETTINGS` key written, the
    /// rest kept) and the settings read as it.
    pub fn reset_settings(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let reset = settings_file::reset_settings(&state.settings);
        state.settings_generation += 1;
        let generation = state.settings_generation;
        match state.settings_file.as_ref().map(|f| f.reset(generation)) {
            Some(Ok(from_file)) => {
                state.settings = from_file;
                Self::settings_saved(cx, Ok(()));
            }
            Some(Err(e)) => {
                // Pending until the file is usable: the retry writes the
                // keys that differ from what the file last held.
                state.settings = reset;
                Self::settings_saved(cx, Err(e));
            }
            None => state.settings = reset,
        }
        crate::ui::plugins::apply_enabled(cx);
    }

    /// Saves the live settings on this thread (a discrete change, so the
    /// next action sees the file written; slider steps use the background
    /// write). The platform's merge holds the config folder's lock only for
    /// one read, flush and rename.
    fn save_settings(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let Some(file) = &state.settings_file else {
            return;
        };
        let result = file.save(&state.settings, state.settings_generation);
        Self::settings_saved(cx, result);
    }

    /// Records a settings save's outcome. A failure shows in the Settings
    /// dialog and its keys stay pending; they are retried with backoff (1 s
    /// doubling to 30 s), as the WebView's `config-merge-sync.ts` retries a
    /// refused merge, and sooner by the next change or the next reload of a
    /// usable file. A corrupt file is never overwritten meanwhile: the
    /// platform refuses it again.
    fn settings_saved(cx: &mut App, result: Result<(), String>) {
        let state = cx.global_mut::<AppState>();
        match result {
            Ok(()) => {
                state.settings_error = None;
                state.settings_write.failures = 0;
            }
            Err(e) => {
                eprintln!("explorer-gpui: settings not saved: {e}");
                state.settings_error = Some(e);
                Self::schedule_settings_retry(cx);
            }
        }
    }

    /// Starts the backoff timer of [`AppState::settings_saved`], unless one
    /// is running or the app is quitting.
    fn schedule_settings_retry(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        if state.quitting || std::mem::replace(&mut state.settings_write.retry_scheduled, true) {
            return;
        }
        let delay = settings_retry_delay(state.settings_write.failures);
        state.settings_write.failures = state.settings_write.failures.saturating_add(1);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            executor.timer(delay).await;
            cx.update(|cx| {
                let state = cx.global_mut::<AppState>();
                state.settings_write.retry_scheduled = false;
                let pending = state
                    .settings_file
                    .as_ref()
                    .is_some_and(|f| f.pending(&state.settings));
                if pending && !std::mem::replace(&mut state.settings_write.scheduled, true) {
                    Self::write_settings_soon(cx);
                }
            })
        })
        .detach();
    }

    /// Re-reads `settings.json` after it changed on disk (the other shell or
    /// a hand edit) and adopts it; our own writes read back unchanged.
    pub fn reload_settings(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let Some(file) = state.settings_file.clone() else {
            return;
        };
        // An adopted edit is the next generation; the file already counts it
        // (`SharedSettingsFile::reload`).
        let reloaded = file.reload(&state.settings, state.settings_generation);
        if reloaded
            .adopt
            .as_ref()
            .is_some_and(|s| s.show_preview_pane != state.settings.show_preview_pane)
        {
            Self::pin_preview_panes(cx, None);
        }
        let state = cx.global_mut::<AppState>();
        if let Some(settings) = reloaded.adopt {
            state.settings = settings;
            state.settings_generation += 1;
        }
        // Changes a failed save left pending go out now that the file is
        // usable again (the WebView's flush after a readable reload); with
        // none pending this clears the error. A blank or broken file is
        // left alone: the retry, or the reload of its fix, writes them.
        if reloaded.usable {
            Self::save_settings(cx);
        } else if state.settings_error.is_some() && file.pending(&state.settings) {
            // A failure recorded without a retry (the legacy move at start).
            Self::schedule_settings_retry(cx);
        }
        // A plugin switched in the file starts or stops here too.
        crate::ui::plugins::apply_enabled(cx);
    }

    /// Every window but `except` keeps showing the preview pane as it is
    /// now, whatever the shared setting becomes (#2110, `reloadFromDisk`
    /// keeping this window's `showPreviewPane`).
    pub fn pin_preview_panes(cx: &mut App, except: Option<u64>) {
        let shown = AppState::get(cx).settings.show_preview_pane;
        let windows: Vec<_> = AppState::get(cx)
            .workspaces
            .iter()
            .filter(|(id, _)| Some(**id) != except)
            .filter_map(|(_, w)| w.upgrade())
            .collect();
        for window in windows {
            window.update(cx, |ws, cx| {
                ws.preview_pin.get_or_insert(shown);
                cx.notify();
            });
        }
    }

    /// `settings.json`'s path, for the config watch.
    pub fn settings_path(&self) -> Option<PathBuf> {
        self.settings_file.as_ref().map(|f| f.path().to_path_buf())
    }

    /// The directory `settings.json` lives in, for the config watch.
    pub fn settings_dir(&self) -> Option<PathBuf> {
        self.settings_file
            .as_ref()
            .and_then(|f| f.path().parent().map(Path::to_path_buf))
    }

    /// Replaces the keybinding overrides, merges the commands that changed
    /// into `keybindings.json` (with any still unsaved) and rebinds keys
    /// (`keybindingsStore.save`).
    pub fn set_keybindings(cx: &mut App, overrides: Overrides) {
        let path = AppState::get(cx).config_file(crate::model::keybindings_file::FILE_NAME);
        let state = cx.global_mut::<AppState>();
        if state.store.keybindings == overrides {
            return;
        }
        if path.is_some() {
            state
                .keybindings_unsaved
                .extend(shared_config::changed_keys(
                    &state.store.keybindings.object(),
                    &overrides.object(),
                ));
        }
        state.store.keybindings = overrides;
        Self::sync_keybindings(cx);
        crate::ui::actions::rebind(cx);
    }

    /// The ledger stamp `keybindings.json` carries (Export writes it too).
    pub fn keybindings_version(cx: &App) -> u64 {
        AppState::get(cx).keybindings_version
    }

    /// Adopts `keybindings.json` after it changed on disk (another shell, a
    /// hand edit; `keybindingsStore.reloadFromDisk`): a deleted file resets
    /// to the defaults, a refused one keeps the current bindings.
    pub fn reload_keybindings(cx: &mut App) {
        if Self::sync_keybindings(cx) {
            crate::ui::actions::rebind(cx);
            cx.refresh_windows();
        }
    }

    /// One merge of `keybindings.json` (`sync_keyed`): the unsaved commands
    /// at their live values, seeded with the whole document; whether the
    /// live overrides changed. A refusal is kept for the editor to show.
    fn sync_keybindings(cx: &mut App) -> bool {
        let path = AppState::get(cx).config_file(crate::model::keybindings_file::FILE_NAME);
        let state = cx.global_mut::<AppState>();
        let seed = crate::model::keybindings_file::document(
            &state.store.keybindings,
            state.keybindings_version,
        );
        let synced = sync_keyed(
            path.as_deref(),
            &mut state.store.keybindings,
            &mut state.keybindings_unsaved,
            Some(seed),
        );
        state.keybindings_error = synced.as_ref().err().map(ToString::to_string);
        synced.unwrap_or(false)
    }

    /// Drops recent and frecency entries whose paths no longer exist
    /// (`pruneNonExistent`, A:034/A:051/A:168), and resolves to whether
    /// anything was dropped. The existence checks run on the background
    /// executor; a path that cannot be checked (permission, I/O error) is
    /// kept. Run when Quick Open opens, at startup, when the window regains
    /// focus and after this shell removes or renames entries.
    ///
    /// A probe can block for as long as a hung mount does, so at most one
    /// runs at a time; requests made meanwhile share one follow-up run
    /// (`domain::coalesce`).
    pub fn prune_history(cx: &mut App) -> impl std::future::Future<Output = bool> {
        let (tx, rx) = futures::channel::oneshot::channel();
        Self::request_prune_with(cx, Some(tx));
        async move { rx.await.unwrap_or(false) }
    }

    /// [`AppState::prune_history`] when nobody waits for the outcome.
    pub fn request_prune(cx: &mut App) {
        Self::request_prune_with(cx, None);
    }

    fn request_prune_with(cx: &mut App, waiter: Option<futures::channel::oneshot::Sender<bool>>) {
        if cx.global_mut::<AppState>().prune.request(waiter) {
            Self::run_prune(cx);
        }
    }

    fn run_prune(cx: &mut App) {
        // The shared history first, as the WebView's Quick Open refreshes
        // it before pruning: what another shell recorded is probed too.
        let refreshed = Self::refresh_history(cx);
        cx.spawn(async move |cx| {
            let refreshed = refreshed.await;
            let (seen, check) = cx.update(|cx| {
                let store = &AppState::get(cx).store;
                let (seen, paths) = (
                    crate::model::history::Lists::of(store),
                    store.history_paths(),
                );
                let probe = Self::spawn_blocking(cx, move || {
                    paths
                        .into_iter()
                        .filter(|p| {
                            matches!(crate::domain::wire::native(p).try_exists(), Ok(false))
                        })
                        .collect::<Vec<_>>()
                });
                (seen, probe)
            });
            let missing = check.await;
            cx.update(|cx| {
                let mut changed = refreshed;
                if !missing.is_empty() {
                    changed |= Self::update_history(
                        cx,
                        [crate::model::history::Op::Prune { missing, seen }],
                    );
                }
                let (served, again) = cx.global_mut::<AppState>().prune.finish();
                for waiter in served {
                    waiter.send(changed).ok();
                }
                if again {
                    Self::run_prune(cx);
                }
            });
        })
        .detach();
    }

    /// Changes the recent files and folder frecency (`model::history`): the
    /// view changes now, and the shared history follows off the UI thread.
    /// Returns whether any op made a change to send (a prune of paths the
    /// history does not hold makes none).
    pub fn update_history(
        cx: &mut App,
        ops: impl IntoIterator<Item = crate::model::history::Op>,
    ) -> bool {
        let now = Self::now_ms();
        let state = cx.global_mut::<AppState>();
        let shared = state.history.is_some();
        let mut sent = false;
        let mut made = false;
        for op in ops {
            for mutation in crate::model::history::apply(&mut state.store, &op, now) {
                made = true;
                if shared {
                    state.history_link.push(crate::model::history::Job {
                        mutation: Some(mutation),
                        done: None,
                    });
                    sent = true;
                }
            }
        }
        if sent {
            Self::run_history(cx);
        }
        made
    }

    /// Reads the shared history again (another shell may have changed it);
    /// resolves to whether the view changed. Without a shared history it
    /// resolves to `false` at once.
    pub fn refresh_history(cx: &mut App) -> impl std::future::Future<Output = bool> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let state = cx.global_mut::<AppState>();
        if state.history.is_some() {
            state.history_link.push(crate::model::history::Job {
                mutation: None,
                done: Some(tx),
            });
            Self::run_history(cx);
        } else {
            tx.send(false).ok();
        }
        async move { rx.await.unwrap_or(false) }
    }

    /// Runs the next queued history request, unless one is running.
    fn run_history(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let Some(access) = state.history.clone() else {
            return;
        };
        let Some(job) = state.history_link.take_next() else {
            return;
        };
        let crate::model::history::Job { mutation, done } = job;
        let task = Self::spawn_blocking(cx, move || access(mutation));
        cx.spawn(async move |cx| {
            let reply = task.await;
            cx.update(|cx| Self::history_landed(cx, reply, done));
        })
        .detach();
    }

    fn history_landed(
        cx: &mut App,
        reply: Result<explorer_platform::shared_history::model::Snapshot, String>,
        done: Option<futures::channel::oneshot::Sender<bool>>,
    ) {
        use crate::model::history::{Landed, Lists};
        let state = cx.global_mut::<AppState>();
        let landed = state.history_link.landed(reply.is_ok());
        let mut changed = false;
        match (landed, reply) {
            (Landed::Failed { report: true }, Err(e)) => {
                log::warn!("shared history unavailable, recents stay in this session: {e}");
            }
            (Landed::Show, Ok(snapshot)) => {
                changed = Lists::from_snapshot(snapshot).show_in(&mut state.store);
            }
            _ => {}
        }
        if changed {
            cx.refresh_windows();
        }
        if let Some(done) = done {
            done.send(changed).ok();
        }
        Self::run_history(cx);
    }

    /// The palette ran command `id` (its WebView id; `trackCommandUsage`):
    /// ranked here at once, and recorded in the shared command history off
    /// the UI thread.
    pub fn record_command(cx: &mut App, id: &str) {
        let now = Self::now_ms();
        let state = cx.global_mut::<AppState>();
        state.store.track_command(id, now);
        if state.command_history.is_some() {
            state.command_pending.push((id.to_string(), now));
            Self::refresh_command_history(cx);
        }
    }

    /// Reads the shared command history again, flushing every pending run in
    /// the same request, unless one is out (its reply is as fresh). At startup
    /// and when the palette opens (another window or shell may have run
    /// commands), as the WebView's `refreshCommandHistory`. Until a flush
    /// has succeeded, each carries the store's legacy history for the
    /// one-time import.
    pub fn refresh_command_history(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let Some(access) = state.command_history.clone() else {
            return;
        };
        if std::mem::replace(&mut state.command_busy, true) {
            return;
        }
        let records = std::mem::take(&mut state.command_pending);
        let seed = state.store.legacy_command_history();
        let seeded = seed.is_some();
        let task = Self::spawn_blocking(cx, move || {
            let reply = access(seed, &records);
            (records, reply)
        });
        cx.spawn(async move |cx| {
            let (records, reply) = task.await;
            cx.update(|cx| Self::command_history_landed(cx, records, reply, seeded));
        })
        .detach();
    }

    fn command_history_landed(
        cx: &mut App,
        mut records: Vec<crate::model::history::CommandRecord>,
        reply: Result<Vec<crate::domain::frecency::CommandUse>, (usize, String)>,
        seeded: bool,
    ) {
        let state = cx.global_mut::<AppState>();
        state.command_busy = false;
        let history = match reply {
            Ok(history) => history,
            // The runs that did not land go first in the next flush, which
            // the next run or refresh starts.
            Err((applied, e)) => {
                log::warn!("shared command history unavailable, uses stay in this session: {e}");
                records.drain(..applied.min(records.len()));
                records.append(&mut state.command_pending);
                state.command_pending = records;
                return;
            }
        };
        if state.command_pending.is_empty() && history != state.store.command_frecency {
            state.store.command_frecency = history;
            state.command_history_revision += 1;
        }
        // The database holds the legacy history now (`listCommandHistory`
        // then `removePersisted`): the file stops keeping it.
        if seeded {
            Self::update_store_soon(cx, |s| {
                s.unknown
                    .remove(crate::model::store::LEGACY_COMMAND_HISTORY);
            });
        }
        if !cx.global::<AppState>().command_pending.is_empty() {
            Self::refresh_command_history(cx);
        }
    }

    pub fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// The user layouts in `dir`. The platform's theme listing applies the
/// layouts folder's per-file rules too (512 KiB, regular UTF-8 files, a bad
/// file skipped without hiding the others); a skipped layout then reads as
/// missing, which falls back to Default as an invalid one does.
fn read_user_layouts(dir: &Path) -> Vec<(String, String)> {
    explorer_platform::config::list_user_themes_in(dir).unwrap_or_else(|e| {
        eprintln!("explorer-gpui: user layouts not read: {e}");
        Vec::new()
    })
}

/// The user themes in `dir` (none when it cannot be listed).
fn read_user_themes(dir: &Path) -> Vec<(String, String)> {
    explorer_platform::config::list_user_themes_in(dir).unwrap_or_else(|e| {
        eprintln!("explorer-gpui: user themes not read: {e}");
        Vec::new()
    })
}

/// The per-folder overrides file (`folder-views.svelte.ts`).
pub const FOLDER_VIEWS_FILE: &str = "folder-views.json";

/// The manually hidden entries file (`manual-hidden.svelte.ts`).
pub const MANUAL_HIDDEN_FILE: &str = "manual-hidden.json";

/// How long a failed deferred session write waits before it is tried again.
pub const SESSION_WRITE_RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// Puts `next` live and merges the folders it changed, with any still
/// unsaved, into `path` (`keyed-config-document.ts`'s `commit`, #2130).
fn commit_keyed<T: KeyedDocument>(
    path: Option<&Path>,
    live: &mut Arc<T>,
    unsaved: &mut BTreeSet<String>,
    next: T,
) {
    if path.is_some() {
        unsaved.extend(shared_config::changed_keys(&live.object(), &next.object()));
    }
    *live = Arc::new(next);
    let _ = sync_keyed(path, live, unsaved, None);
}

/// Merges this window's unsaved folders into the per-folder file at `path`
/// and adopts the result (`keyed-config-document.ts`, #2130): the file is the
/// truth, with the unsaved folders at their live values, and a folder removed
/// elsewhere stays removed. With nothing unsaved the merge is an empty one, a
/// read that waits for other writers' merges as a write does. A missing file
/// is no folders (deleting it is a reset); a file the merge refuses (corrupt,
/// blank, unreadable) is left alone and nothing is adopted, so the folders
/// stay unsaved until the next change or reload. A write carries `seed` (the
/// whole document, for a missing or blank file); a read never does, so it
/// cannot recreate a deleted file. Returns whether `live` changed.
fn sync_keyed<T: KeyedDocument>(
    path: Option<&Path>,
    live: &mut T,
    unsaved: &mut BTreeSet<String>,
    seed: Option<serde_json::Map<String, serde_json::Value>>,
) -> Result<bool, explorer_platform::config_merge::MergeError> {
    let Some(path) = path else {
        return Ok(false);
    };
    let file_keys = if unsaved.is_empty() {
        Vec::new()
    } else {
        file_keys(path)
    };
    let mut changes = shared_config::changes_for_keys(&*live, unsaved, &file_keys);
    if !unsaved.is_empty() {
        changes.seed = seed;
    }
    let text = shared_config::merge_at(path, &changes)
        .inspect_err(|e| log::warn!("{} left as it is: {e}", path.display()))?;
    unsaved.clear();
    let next = T::parse(&text);
    if *live == next {
        return Ok(false);
    }
    *live = next;
    Ok(true)
}

/// The keys of the JSON object in `path` as written; none when it is
/// missing or anything else.
fn file_keys(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<serde_json::Value>(shared_config::strip_bom(&text)) {
        Ok(serde_json::Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod after_install_tests {
    use super::{after_install, AfterInstall};
    use explorer_platform::self_update::InstallOutcome;
    use std::path::PathBuf;

    #[test]
    fn a_replaced_image_relaunches_it_and_the_windows_installer_exits() {
        let image = PathBuf::from("/opt/Tauri_Explorer.AppImage");
        assert_eq!(
            after_install(Some(InstallOutcome::Replaced(image.clone()))),
            Ok(AfterInstall::Relaunch(image))
        );
        assert_eq!(
            after_install(Some(InstallOutcome::InstallerLaunched)),
            Ok(AfterInstall::Exit)
        );
    }

    #[test]
    fn a_system_managed_copy_or_no_release_keeps_running_with_a_reason() {
        let managed = after_install(Some(InstallOutcome::ManagedExternally)).unwrap_err();
        assert!(managed.contains("package manager"), "{managed}");
        let none = after_install(None).unwrap_err();
        assert!(none.contains("no newer release"), "{none}");
    }
}
