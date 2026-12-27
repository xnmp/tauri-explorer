//! Process-wide state shared by every window: settings, the persisted
//! store, the home directory and the file clipboard.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use explorer_core::DirArena;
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

/// Installs the update the checker prepared (`install_update`, #1679).
pub type UpdateInstaller = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<AfterInstall, String>>>;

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

/// How the app ends once an update is installed (#2209, #1679).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AfterInstall {
    /// Quit, then start this (the replaced AppImage or `.app`).
    Relaunch(std::path::PathBuf),
    /// The Windows installer is running: quit so it can replace our files.
    /// It starts the new version.
    Quit,
}

/// Maps the installer's outcome to the shell's next step, or the message the
/// failed-install toast shows.
pub fn after_install(
    outcome: explorer_platform::self_update::InstallOutcome,
) -> Result<AfterInstall, String> {
    use explorer_platform::self_update::InstallOutcome;
    match outcome {
        InstallOutcome::Replaced(path) => Ok(AfterInstall::Relaunch(path)),
        InstallOutcome::InstallerLaunched => Ok(AfterInstall::Quit),
        InstallOutcome::ManagedExternally => {
            Err("this copy is managed by your system; update it with your package manager".into())
        }
    }
}

/// App wiring: checks the update channel for a newer release, downloading it
/// when the setting and this copy allow, and installs what was downloaded.
pub fn app_updates() -> (UpdateChecker, UpdateInstaller) {
    use explorer_platform::self_update;
    let job = self_update::Job::default();
    let checked = job.clone();
    let checker: UpdateChecker = Rc::new(move |auto_update| {
        let job = checked.clone();
        Box::pin(async move {
            crate::model::platform::spawn(self_update::latest_offer(
                job,
                crate::ui::about::VERSION,
                auto_update,
            ))
            .await
            .map_err(|e| e.to_string())
        })
    });
    let installer: UpdateInstaller = Rc::new(move || {
        let job = job.clone();
        Box::pin(async move {
            crate::model::platform::spawn_blocking(move || job.install())
                .await
                .map_err(|e| e.to_string())
                .and_then(after_install)
        })
    });
    (checker, installer)
}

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
    /// `settings` changed and a background write is to save it
    /// ([`AppState::update_settings_soon`]).
    settings_due: bool,
    /// Failed saves since the last one that landed: the retry's backoff.
    settings_failures: u32,
    /// A retry of a failed save is waiting for its backoff.
    settings_retrying: bool,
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
    /// The background lines with a piece of work running.
    busy_lanes: HashSet<Lane>,
    /// Who waits for the history prune not started yet; `None` when none is
    /// wanted.
    prune: Option<Vec<futures::channel::oneshot::Sender<bool>>>,
    /// The shared recent-files and frecency history (`model::history`,
    /// PICK2-R2): `None` keeps it in this process and `gpui-state.json`
    /// (tests); the app installs the database both shells use (`ui::run`).
    pub history: Option<crate::model::history::Access>,
    /// Requests to `history`, in the order they were made.
    history_queue: VecDeque<crate::model::history::Job>,
    /// The last request to `history` failed (reported once in a row).
    history_failing: bool,
    /// The palette's command history in the same database (PICK2-R1):
    /// `None` keeps it in this process (tests); the app installs the one
    /// both shells use (`ui::run`).
    pub command_history: Option<crate::model::history::CommandAccess>,
    /// Command runs not yet in `command_history`; they go in one flush,
    /// after the one out, and stay here if it fails.
    command_pending: Vec<crate::model::history::CommandRecord>,
    /// A flush or a fresh read of `command_history` is wanted.
    command_due: bool,
    /// Bumped when a reply changed `store.command_frecency`: an open
    /// palette ranks again.
    pub command_history_revision: u64,
    /// Where blocking filesystem work (listings, probes, transfers) runs.
    pub blocking: BlockingPool,
    /// [`AppState::list_ahead`]'s folder and its listing, once read.
    listed_ahead: Option<(String, std::sync::mpsc::Receiver<DirArena>)>,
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
    /// Every open window, explorer or not (e.g. pickers), oldest first
    /// (`A:182`, #2007).
    pub(crate) windows: Vec<WindowEntry>,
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
    /// Where the app icon setting is shown; nowhere until `ui::run` names
    /// the desktop.
    pub app_icon: std::rc::Rc<dyn crate::ui::app_icon::Host>,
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
    /// The newest user-theme read; it replaces an older one still running.
    themes_reload: Option<Task<()>>,
    /// The layout themes: the built-ins and the user's
    /// (`<config>/layouts/*.css`, `domain::layout`).
    pub layouts: crate::domain::layout::LayoutCatalog,
    /// `layouts/` beside `settings.json` (`None` in tests unless set).
    pub layouts_dir: Option<PathBuf>,
    /// Bumped when the layout catalog changes.
    pub layouts_revision: u64,
    layouts_reload: Option<Task<()>>,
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
    /// Bumped when what files were made from changed (`trace:changed`):
    /// panes read their lineage again, previews their plugin sections.
    pub provenance_revision: u64,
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

/// An open window (`A:182`, #2007): what the session, tab drops, launches
/// and toasts know of it. Gone once the window closed.
pub struct WindowEntry {
    pub id: u64,
    pub handle: gpui_kit::AnyWindowHandle,
    pub visible: bool,
    pub accepts_transfers: bool,
    life: WindowLife,
    /// Its workspace, for toasts that must reach it whatever has focus
    /// (`ui::mutations::toast`).
    workspace: Option<gpui_kit::WeakEntity<crate::ui::workspace::WorkspaceView>>,
    /// The latest persisted-shape snapshot of an explorer window, updated on
    /// tab/pane/navigation changes without re-entering entity borrows. A
    /// file picker has none: it is no part of the session (`RM-30`).
    session: Option<crate::domain::window_session::SavedWindow>,
    /// Its place in the order windows were last focused, 0 for never: a
    /// handed-over `--new-tab` launch goes to the highest (`FocusHistory`,
    /// #1478).
    pub(crate) focused: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowLife {
    Open,
    Closing,
    /// Closing, and not to be put on the closed-window stack: its last tab
    /// is there already (Ctrl+W), or lives on in another window.
    ClosingRecorded,
}

impl WindowEntry {
    pub fn closing(&self) -> bool {
        self.life != WindowLife::Open
    }

    /// Whether this is an explorer window rather than a picker.
    pub fn is_explorer(&self) -> bool {
        self.session.is_some()
    }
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

/// A line of background work that runs one piece at a time
/// ([`AppState::run_lane`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Lane {
    Settings,
    Store,
    History,
    Commands,
    Prune,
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
        let folder_views = load_keyed(config_dir.as_deref(), FOLDER_VIEWS_FILE);
        let manual_hidden = load_keyed(config_dir.as_deref(), MANUAL_HIDDEN_FILE);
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
            settings_due: false,
            settings_failures: 0,
            settings_retrying: false,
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
            busy_lanes: Default::default(),
            prune: None,
            history: None,
            history_queue: Default::default(),
            history_failing: false,
            command_history: None,
            command_pending: Vec::new(),
            command_due: false,
            command_history_revision: 0,
            blocking: BlockingPool::Platform,
            listed_ahead: None,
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
            app_icon: std::rc::Rc::new(crate::ui::app_icon::Nowhere),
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
            windows: Vec::new(),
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
            themes_reload: None,
            layouts: Default::default(),
            layouts_dir,
            layouts_revision: 0,
            layouts_reload: None,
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
            provenance_revision: 0,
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
            self.themes = crate::domain::theme::ThemeCatalog::new(&read_user_styles(dir));
        }
    }

    /// A user theme file changed: re-reads and parses the folder off the UI
    /// thread. A newer read replaces one still running, so a slow read can
    /// never replace a newer catalog.
    pub fn reload_user_themes(cx: &mut App) {
        let Some(dir) = AppState::get(cx).themes_dir.clone() else {
            return;
        };
        let read = Self::off_thread(
            cx,
            move || crate::domain::theme::ThemeCatalog::new(&read_user_styles(&dir)),
            |cx, catalog| {
                let state = cx.global_mut::<AppState>();
                if state.themes != catalog {
                    state.themes = catalog;
                    state.themes_revision += 1;
                }
            },
        );
        cx.global_mut::<AppState>().themes_reload = Some(read);
    }

    /// Reads the user layouts before the first window draws, so a user
    /// layout paints on the first frame.
    pub fn load_user_layouts_now(&mut self) {
        if let Some(dir) = &self.layouts_dir {
            self.layouts = crate::domain::layout::LayoutCatalog::new(&read_user_styles(dir));
        }
    }

    /// A user layout file changed (as [`Self::reload_user_themes`]).
    pub fn reload_user_layouts(cx: &mut App) {
        let Some(dir) = AppState::get(cx).layouts_dir.clone() else {
            return;
        };
        let read = Self::off_thread(
            cx,
            move || crate::domain::layout::LayoutCatalog::new(&read_user_styles(&dir)),
            |cx, catalog| {
                let state = cx.global_mut::<AppState>();
                if state.layouts != catalog {
                    state.layouts = catalog;
                    state.layouts_revision += 1;
                    cx.refresh_windows();
                }
            },
        );
        cx.global_mut::<AppState>().layouts_reload = Some(read);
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

    /// Reads `path` for the window about to open there: making a window
    /// takes longer than listing most folders.
    pub fn list_ahead(path: &str, cx: &mut App) {
        let (landed, listing) = std::sync::mpsc::channel();
        let read = path.to_string();
        Self::spawn_blocking(cx, move || {
            if let Ok(arena) = crate::model::pane::read_listing(&read) {
                let _ = landed.send(arena);
            }
        })
        .detach();
        cx.global_mut::<AppState>().listed_ahead = Some((path.to_string(), listing));
    }

    /// The listing [`Self::list_ahead`] read of `path`, if it is in.
    pub fn take_listed_ahead(path: &str, cx: &mut App) -> Option<Arc<DirArena>> {
        let ahead = &mut cx.global_mut::<AppState>().listed_ahead;
        let (_, listing) = ahead.take_if(|(read, _)| read == path)?;
        listing.try_recv().ok().map(Arc::new)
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

    /// [`AppState::spawn_blocking`], then `landed` with its result on the UI
    /// thread, unless the task was dropped first.
    fn off_thread<R: Send + 'static>(
        cx: &App,
        work: impl FnOnce() -> R + Send + 'static,
        landed: impl FnOnce(&mut App, R) + 'static,
    ) -> Task<()> {
        let work = Self::spawn_blocking(cx, work);
        cx.spawn(async move |cx| {
            let result = work.await;
            cx.update(|cx| landed(cx, result));
        })
    }

    /// Runs `lane`'s work, one piece at a time, until it has none left;
    /// nothing when it is running already. A piece can block for as long as
    /// a hung mount does, so what is asked for during one waits for it and
    /// goes together in the next.
    fn run_lane(cx: &mut App, lane: Lane) {
        if !cx.global_mut::<AppState>().busy_lanes.insert(lane) {
            return;
        }
        let next = move |cx: &mut App| {
            let work = match lane {
                Lane::Settings => Self::next_settings_write(cx),
                Lane::Store => Self::next_store_write(cx),
                Lane::History => Self::next_history_request(cx),
                Lane::Commands => Self::next_command_flush(cx),
                Lane::Prune => Self::next_prune(cx),
            };
            if work.is_none() {
                cx.global_mut::<AppState>().busy_lanes.remove(&lane);
            }
            work
        };
        // The first piece starts now, not once this update is over: a quit
        // may follow it.
        let Some(mut work) = next(cx) else {
            return;
        };
        cx.spawn(async move |cx| loop {
            work.await;
            match cx.update(next) {
                Some(more) => work = more,
                None => break,
            }
        })
        .detach();
    }

    /// Runs `f` after `delay`.
    fn after(cx: &App, delay: std::time::Duration, f: impl FnOnce(&mut App) + 'static) {
        let timer = cx.background_executor().timer(delay);
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(f);
        })
        .detach();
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
        let mut next = (*AppState::get(cx).manual_hidden).clone();
        if f(&mut next) {
            commit_keyed(cx, MANUAL_HIDDEN_FILE, Self::manual_hidden_slot, next);
        }
    }

    fn manual_hidden_slot(&mut self) -> KeyedSlot<'_, crate::domain::manual_hidden::ManualHidden> {
        (&mut self.manual_hidden, &mut self.manual_hidden_unsaved)
    }

    fn folder_views_slot(&mut self) -> KeyedSlot<'_, crate::domain::folder_views::FolderViews> {
        (&mut self.folder_views, &mut self.folder_views_unsaved)
    }

    /// Adopts another writer's `manual-hidden.json` (the WebView's
    /// `manualHiddenStore.reloadFromDisk`).
    pub fn reload_manual_hidden(cx: &mut App) {
        reload_keyed(cx, MANUAL_HIDDEN_FILE, Self::manual_hidden_slot);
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
        let mut next = (*AppState::get(cx).folder_views).clone();
        next.set_tile_size(folder, size);
        commit_keyed(cx, FOLDER_VIEWS_FILE, Self::folder_views_slot, next);
    }

    /// Adopts another writer's `folder-views.json` (the WebView's
    /// `folderViewsStore.reloadFromDisk`).
    pub fn reload_folder_views(cx: &mut App) {
        reload_keyed(cx, FOLDER_VIEWS_FILE, Self::folder_views_slot);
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
        if let Some(write) = self.store_write() {
            write().ok();
        }
    }

    /// The write of the store as it is now, for any thread; `None` when it
    /// is kept in memory. It carries every change so far, and a newer one
    /// written before it runs (any [`AppState::update_store`], or quitting)
    /// is never overwritten by it.
    fn store_write(&mut self) -> Option<impl FnOnce() -> std::io::Result<()> + Send> {
        let path = self.store_path.clone()?;
        self.session_dirty = false;
        self.store_generation += 1;
        let (writer, generation) = (self.store_writer.clone(), self.store_generation);
        let bytes = self.store.to_bytes();
        Some(move || {
            bytes
                .and_then(|bytes| writer.write(&path, &bytes, generation))
                .inspect_err(|e| eprintln!("explorer-gpui: failed to save state: {e}"))
        })
    }

    /// Writes the session changes recorded during this effect cycle off the
    /// UI thread, once: navigation and tab switches record the session
    /// often, and a whole-file write each time stalled the UI thread.
    fn schedule_session_write(cx: &mut App) {
        cx.global_mut::<AppState>().session_dirty = true;
        cx.defer(|cx| Self::run_lane(cx, Lane::Store));
    }

    fn next_store_write(cx: &mut App) -> Option<Task<()>> {
        let state = cx.global_mut::<AppState>();
        if !state.session_dirty {
            return None; // a synchronous save already carried it
        }
        let write = state.store_write()?;
        let generation = state.store_generation;
        Some(Self::off_thread(cx, write, move |cx, written| {
            if written.is_ok() {
                return;
            }
            // Tried again with the latest snapshot, unless a newer write has
            // started since: it carries this change (W-R5).
            Self::after(cx, SESSION_WRITE_RETRY, move |cx| {
                if AppState::get(cx).store_generation == generation {
                    Self::schedule_session_write(cx);
                }
            });
        }))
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
        if state.quitting {
            return;
        }
        let Some(entry) = state.window_mut(client) else {
            return;
        };
        entry.session = Some(snapshot);
        let session = state.live_session();
        if state.store.session != session {
            state.store.session = session;
            AppState::schedule_session_write(cx);
        }
    }

    /// The open explorer windows, oldest first, as the session keeps them.
    fn live_session(&self) -> Vec<crate::domain::window_session::SavedWindow> {
        self.windows
            .iter()
            .filter_map(|w| w.session.clone())
            .collect()
    }

    /// Whether an explorer window other than `client` is open and not
    /// closing: when none is, `client` closing ends the app, and the next
    /// launch restores it from the session rather than the closed stack.
    pub fn other_windows_open(client: u64, cx: &App) -> bool {
        Self::get(cx)
            .windows
            .iter()
            .any(|w| w.id != client && w.is_explorer() && !w.closing())
    }

    /// Whether `client` is currently registered in the live window registry.
    pub fn has_window(client: u64, cx: &App) -> bool {
        Self::get(cx).window(client).is_some()
    }

    pub(crate) fn window(&self, client: u64) -> Option<&WindowEntry> {
        self.windows.iter().find(|w| w.id == client)
    }

    fn window_mut(&mut self, client: u64) -> Option<&mut WindowEntry> {
        self.windows.iter_mut().find(|w| w.id == client)
    }

    /// The workspace of window `client`, a picker's included.
    pub(crate) fn workspace(
        &self,
        client: u64,
    ) -> Option<gpui_kit::WeakEntity<crate::ui::workspace::WorkspaceView>> {
        self.window(client)?.workspace.clone()
    }

    /// `client` gained focus (`FocusHistory::record`).
    pub fn window_focused(client: u64, cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        let last = state.windows.iter().map(|w| w.focused).max().unwrap_or(0);
        if let Some(entry) = state.window_mut(client) {
            entry.focused = last + 1;
        }
    }

    /// Registers a live window showing `workspace` (`A:182`, #2007).
    pub fn register_window(
        client: u64,
        handle: gpui_kit::AnyWindowHandle,
        workspace: gpui_kit::WeakEntity<crate::ui::workspace::WorkspaceView>,
        cx: &mut App,
    ) {
        Self::add_window(client, handle, Some(workspace), cx);
    }

    fn add_window(
        client: u64,
        handle: gpui_kit::AnyWindowHandle,
        workspace: Option<gpui_kit::WeakEntity<crate::ui::workspace::WorkspaceView>>,
        cx: &mut App,
    ) {
        let windows = &mut cx.global_mut::<AppState>().windows;
        windows.retain(|w| w.id != client);
        windows.push(WindowEntry {
            id: client,
            handle,
            visible: true,
            accepts_transfers: true,
            life: WindowLife::Open,
            workspace,
            session: None,
            focused: 0,
        });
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
        if !Self::has_window(client, cx) {
            Self::add_window(client, handle, None, cx);
        }
        Self::set_window_transfer_state(client, visible, false, cx);
    }

    /// Updates a registered window's visibility and transfer readiness (for
    /// hidden, unready, or non-explorer target checks).
    pub fn set_window_transfer_state(
        client: u64,
        visible: bool,
        accepts_transfers: bool,
        cx: &mut App,
    ) {
        if let Some(entry) = cx.global_mut::<AppState>().window_mut(client) {
            entry.visible = visible;
            entry.accepts_transfers = accepts_transfers;
        }
    }

    /// Marks a window as closing before `window.remove_window()` finishes
    /// asynchronously, fencing out any in-flight tab transfer admission.
    pub fn mark_window_closing(client: u64, cx: &mut App) {
        if let Some(entry) = cx.global_mut::<AppState>().window_mut(client) {
            if !entry.closing() {
                entry.life = WindowLife::Closing;
            }
            entry.accepts_transfers = false;
        }
    }

    /// [`AppState::mark_window_closing`] for a window whose last tab is on
    /// the closed-tab stack already, or moved to another window: closing it
    /// puts nothing there.
    pub fn mark_window_closing_recorded(client: u64, cx: &mut App) {
        Self::mark_window_closing(client, cx);
        if let Some(entry) = cx.global_mut::<AppState>().window_mut(client) {
            entry.life = WindowLife::ClosingRecorded;
        }
    }

    /// The explorer window `handle` shows, if it is one.
    pub fn client_of(handle: gpui_kit::AnyWindowHandle, cx: &App) -> Option<u64> {
        Self::get(cx)
            .windows
            .iter()
            .find(|w| w.handle == handle)
            .map(|w| w.id)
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
            let open = || {
                let windows = AppState::get(cx).windows.iter().rev();
                windows.filter(|w| !w.closing())
            };
            open()
                .filter(|w| w.is_explorer())
                .chain(open().filter(|w| !w.is_explorer()))
                .map(|w| (w.id, w.handle, w.visible))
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
        let state = cx.global_mut::<AppState>();
        let Some(at) = state.windows.iter().position(|w| w.id == client) else {
            return;
        };
        let closed = state.windows.remove(at);
        let remaining = state.live_session();
        // Closing the last window keeps its snapshot for the next launch.
        if state.quitting || remaining.is_empty() {
            return;
        }
        if let Some(win) = closed
            .session
            .filter(|_| closed.life != WindowLife::ClosingRecorded)
        {
            if let Some(active_tab) = win
                .tabs
                .get(win.active_tab)
                .or_else(|| win.tabs.first())
                .cloned()
            {
                let seq = AppState::next_close_seq(cx);
                AppState::push_closed_tab(
                    crate::domain::window_session::ClosedTabRecord {
                        tab: active_tab,
                        closed_at: win.active_tab,
                        from_closed_window: true,
                        window_tabs: (win.tabs.len() > 1).then_some(win),
                        closed_seq: seq,
                    },
                    Vec::new(),
                    cx,
                );
            }
        }
        AppState::update_store(cx, |s| s.session = remaining);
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
        if Self::change_settings(cx, f) {
            Self::save_settings(cx);
        }
    }

    /// As [`AppState::update_settings`] for a change made many times a
    /// second (a slider drag): `settings.json` is written off the UI thread,
    /// at most one write at a time, with the newest settings (the WebView's
    /// `writeConfigQueued`, latest wins).
    pub fn update_settings_soon(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        if Self::change_settings(cx, f) {
            cx.global_mut::<AppState>().settings_due = true;
            cx.defer(|cx| Self::run_lane(cx, Lane::Settings));
        }
    }

    /// Changes the live settings; whether that changed anything.
    fn change_settings(cx: &mut App, f: impl FnOnce(&mut Settings)) -> bool {
        let state = cx.global_mut::<AppState>();
        let mut next = state.settings.clone();
        f(&mut next);
        next.sanitize();
        if next == state.settings {
            return false;
        }
        state.settings = next;
        state.settings_generation += 1;
        true
    }

    fn next_settings_write(cx: &mut App) -> Option<Task<()>> {
        let state = cx.global_mut::<AppState>();
        if !std::mem::take(&mut state.settings_due) {
            return None;
        }
        let file = state.settings_file.clone()?;
        let (settings, generation) = (state.settings.clone(), state.settings_generation);
        Some(Self::off_thread(
            cx,
            move || file.save(&settings, generation),
            move |cx, result| {
                // A newer change reports its own outcome.
                if generation == AppState::get(cx).settings_generation {
                    Self::settings_saved(cx, result);
                }
            },
        ))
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
                state.settings_failures = 0;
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
        if state.quitting || std::mem::replace(&mut state.settings_retrying, true) {
            return;
        }
        let delay = settings_retry_delay(state.settings_failures);
        state.settings_failures = state.settings_failures.saturating_add(1);
        Self::after(cx, delay, |cx| {
            let state = cx.global_mut::<AppState>();
            state.settings_retrying = false;
            state.settings_due |= state
                .settings_file
                .as_ref()
                .is_some_and(|f| f.pending(&state.settings));
            Self::run_lane(cx, Lane::Settings);
        });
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
        if reloaded.adopt.as_ref().is_some_and(|s| {
            s.show_preview_pane != state.settings.show_preview_pane
                || s.show_sidebar != state.settings.show_sidebar
        }) {
            Self::pin_panels(cx, None);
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

    /// Every window but `except` keeps its sidebar and preview pane as they
    /// are now, whatever the shared settings become (#2110, #2372;
    /// `reloadFromDisk` keeping this window's `showPreviewPane`).
    pub fn pin_panels(cx: &mut App, except: Option<u64>) {
        let settings = &AppState::get(cx).settings;
        let (sidebar, preview) = (settings.show_sidebar, settings.show_preview_pane);
        let windows: Vec<_> = AppState::get(cx)
            .windows
            .iter()
            .filter(|w| Some(w.id) != except)
            .filter_map(|w| w.workspace.as_ref()?.upgrade())
            .collect();
        for window in windows {
            window.update(cx, |ws, cx| {
                ws.panel_pins.sidebar.get_or_insert(sidebar);
                ws.panel_pins.preview.get_or_insert(preview);
                cx.notify();
            });
        }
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
    /// runs at a time; requests made meanwhile share one follow-up run.
    pub fn prune_history(cx: &mut App) -> impl std::future::Future<Output = bool> {
        let (tx, rx) = futures::channel::oneshot::channel();
        cx.global_mut::<AppState>()
            .prune
            .get_or_insert_default()
            .push(tx);
        Self::run_lane(cx, Lane::Prune);
        async move { rx.await.unwrap_or(false) }
    }

    /// [`AppState::prune_history`] when nobody waits for the outcome.
    pub fn request_prune(cx: &mut App) {
        drop(Self::prune_history(cx));
    }

    fn next_prune(cx: &mut App) -> Option<Task<()>> {
        let waiters = cx.global_mut::<AppState>().prune.take()?;
        // The shared history first, as the WebView's Quick Open refreshes
        // it before pruning: what another shell recorded is probed too.
        let refreshed = Self::refresh_history(cx);
        Some(cx.spawn(async move |cx| {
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
            let mut changed = refreshed;
            if !missing.is_empty() {
                let prune = crate::model::history::Op::Prune { missing, seen };
                changed |= cx.update(|cx| Self::update_history(cx, [prune]));
            }
            for waiter in waiters {
                waiter.send(changed).ok();
            }
        }))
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
                    state.history_queue.push_back(crate::model::history::Job {
                        mutation: Some(mutation),
                        done: None,
                    });
                    sent = true;
                }
            }
        }
        if sent {
            Self::run_lane(cx, Lane::History);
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
            state.history_queue.push_back(crate::model::history::Job {
                mutation: None,
                done: Some(tx),
            });
            Self::run_lane(cx, Lane::History);
        } else {
            tx.send(false).ok();
        }
        async move { rx.await.unwrap_or(false) }
    }

    fn next_history_request(cx: &mut App) -> Option<Task<()>> {
        let state = cx.global_mut::<AppState>();
        let access = state.history.clone()?;
        let crate::model::history::Job { mutation, done } = state.history_queue.pop_front()?;
        Some(Self::off_thread(
            cx,
            move || access(mutation),
            move |cx, reply| {
                let changed = Self::history_landed(cx, reply);
                if let Some(done) = done {
                    done.send(changed).ok();
                }
            },
        ))
    }

    /// Shows a reply's snapshot, unless a later request is waiting: its
    /// reply will be shown instead. Returns whether the view changed.
    fn history_landed(
        cx: &mut App,
        reply: Result<explorer_platform::shared_history::model::Snapshot, String>,
    ) -> bool {
        let state = cx.global_mut::<AppState>();
        let was_failing = std::mem::replace(&mut state.history_failing, reply.is_err());
        let changed = match reply {
            Ok(snapshot) => {
                state.history_queue.is_empty()
                    && crate::model::history::Lists::from_snapshot(snapshot)
                        .show_in(&mut state.store)
            }
            Err(e) => {
                if !was_failing {
                    log::warn!("shared history unavailable, recents stay in this session: {e}");
                }
                false
            }
        };
        if changed {
            cx.refresh_windows();
        }
        changed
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
    /// the same request, once the one out has landed. At startup
    /// and when the palette opens (another window or shell may have run
    /// commands), as the WebView's `refreshCommandHistory`. Until a flush
    /// has succeeded, each carries the store's legacy history for the
    /// one-time import.
    pub fn refresh_command_history(cx: &mut App) {
        cx.global_mut::<AppState>().command_due = true;
        Self::run_lane(cx, Lane::Commands);
    }

    fn next_command_flush(cx: &mut App) -> Option<Task<()>> {
        let state = cx.global_mut::<AppState>();
        if !std::mem::take(&mut state.command_due) {
            return None;
        }
        let access = state.command_history.clone()?;
        let records = std::mem::take(&mut state.command_pending);
        let seed = state.store.legacy_command_history();
        let seeded = seed.is_some();
        Some(Self::off_thread(
            cx,
            move || {
                let reply = access(seed, &records);
                (records, reply)
            },
            move |cx, (records, reply)| Self::command_history_landed(cx, records, reply, seeded),
        ))
    }

    fn command_history_landed(
        cx: &mut App,
        mut records: Vec<crate::model::history::CommandRecord>,
        reply: Result<Vec<crate::domain::frecency::CommandUse>, (usize, String)>,
        seeded: bool,
    ) {
        let state = cx.global_mut::<AppState>();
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
    }

    pub fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// The user stylesheets in `dir`: its themes, or its layouts, to which the
/// platform's theme listing applies the same per-file rules (512 KiB,
/// regular UTF-8 files, a bad file skipped without hiding the others). None
/// when it cannot be listed; a skipped layout then reads as missing, which
/// falls back to Default as an invalid one does.
fn read_user_styles(dir: &Path) -> Vec<(String, String)> {
    explorer_platform::config::list_user_themes_in(dir).unwrap_or_else(|e| {
        eprintln!("explorer-gpui: {} not read: {e}", dir.display());
        Vec::new()
    })
}

/// The per-folder overrides file (`folder-views.svelte.ts`).
pub const FOLDER_VIEWS_FILE: &str = "folder-views.json";

/// The manually hidden entries file (`manual-hidden.svelte.ts`).
pub const MANUAL_HIDDEN_FILE: &str = "manual-hidden.json";

/// How long a failed deferred session write waits before it is tried again.
pub const SESSION_WRITE_RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// A per-folder document's live value and the folders of it no merge has
/// written yet.
type KeyedSlot<'a, T> = (&'a mut Arc<T>, &'a mut BTreeSet<String>);

/// The per-folder document `name` in `dir` as this process starts.
fn load_keyed<T: KeyedDocument + Default>(dir: Option<&Path>, name: &str) -> Arc<T> {
    let mut live = Arc::default();
    let path = dir.map(|d| d.join(name));
    sync_keyed(path.as_deref(), &mut live, &mut BTreeSet::new(), None).ok();
    live
}

/// Puts `next` live and merges the folders it changed, with any still
/// unsaved, into the file `name` (`keyed-config-document.ts`'s `commit`,
/// #2130).
fn commit_keyed<T: KeyedDocument>(
    cx: &mut App,
    name: &str,
    slot: fn(&mut AppState) -> KeyedSlot<'_, T>,
    next: T,
) {
    let path = AppState::get(cx).config_file(name);
    let (live, unsaved) = slot(cx.global_mut::<AppState>());
    if path.is_some() {
        unsaved.extend(shared_config::changed_keys(&live.object(), &next.object()));
    }
    *live = Arc::new(next);
    let _ = sync_keyed(path.as_deref(), live, unsaved, None);
    cx.refresh_windows();
}

/// Adopts what another writer left in the file `name`.
fn reload_keyed<T: KeyedDocument>(
    cx: &mut App,
    name: &str,
    slot: fn(&mut AppState) -> KeyedSlot<'_, T>,
) {
    let path = AppState::get(cx).config_file(name);
    let (live, unsaved) = slot(cx.global_mut::<AppState>());
    if sync_keyed(path.as_deref(), live, unsaved, None).unwrap_or(false) {
        cx.refresh_windows();
    }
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
    fn a_replaced_image_relaunches_it_and_the_windows_installer_quits() {
        let image = PathBuf::from("/opt/Tauri_Explorer.AppImage");
        assert_eq!(
            after_install(InstallOutcome::Replaced(image.clone())),
            Ok(AfterInstall::Relaunch(image))
        );
        assert_eq!(
            after_install(InstallOutcome::InstallerLaunched),
            Ok(AfterInstall::Quit)
        );
    }

    #[test]
    fn a_system_managed_copy_keeps_running_with_a_reason() {
        let managed = after_install(InstallOutcome::ManagedExternally).unwrap_err();
        assert!(managed.contains("package manager"), "{managed}");
    }
}
