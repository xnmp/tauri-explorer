/**
 * Single typed control surface for the browser/e2e mock backend
 * (`mock-invoke.ts`). Before this module, mock-invoke.ts read and wrote ~19
 * ad hoc `globalThis.__mockXxx` globals and ~13 ad hoc `localStorage
 * "mock-*"` string keys, each declared inline (often re-declared with a
 * slightly different inline type) at every call site, in mock-invoke.ts and
 * in 25+ e2e specs (#869).
 *
 * Two storage domains, each with one owner here:
 *
 * - `window.__mockControl` ({@link MockControl}): fixture overrides and
 *   injected failure/latency modes that must be visible before
 *   mock-invoke.ts's first command, plus the test-exposed action hooks the
 *   mock installs for e2e specs to call (`gitReset`, `ejectDrive`, ...).
 *   mock-invoke.ts is dynamically imported lazily, on the app's first real
 *   `invoke()` call (see `src/lib/api/common.ts`) — NOT at page load — so
 *   `window.__mockControl` is not guaranteed to exist yet even after
 *   `page.goto`/`waitForLoadState` resolve, only once something has actually
 *   driven an IPC call (e.g. the initial directory listing). Every read/write
 *   here and at every e2e call site must therefore go through
 *   {@link getMockControl} or an equivalent `??= {}` guard rather than assume
 *   the object already exists; a bare `window.__mockControl!.foo = ...` (no
 *   `??=`) has caused a real flake (#869) because a spec ran before the first
 *   `invoke()`. `page.addInitScript` closures always predate the object for
 *   the same reason, and are additionally the right place to seed values that
 *   must survive a reload, since plain window assignments reset on navigation.
 *
 * - `localStorage` ({@link MOCK_LOCAL_KEYS}): flags/records that must
 *   survive a page reload *without* being re-seeded by addInitScript —
 *   crash/report state is written by the running app itself and consumed
 *   exactly once on the next simulated launch (see e2e/crash-notice.spec.ts).
 *   A plain `window.__mockControl` property can't model that: addInitScript
 *   would re-seed it on every navigation and defeat the consumed-on-read
 *   assertions. Each localStorage key lives in `MOCK_LOCAL_KEYS` instead of
 *   being retyped as a string literal at every call site; e2e specs pass the
 *   constant into `page.evaluate`/`page.addInitScript` as an argument rather
 *   than importing it into the closure — those closures are serialized by
 *   `Function#toString()` and run in the page, so they cannot close over a
 *   Node-side import (a `import type` for {@link MockControl} is fine to
 *   reference inside a closure: type-only imports are erased before the
 *   closure is ever stringified).
 */
import type { Drive } from "./drives";
import type { GitFileEntry, GitOpState } from "./git";
import type { ImageCropCapture, ImageCropSave } from "./image-crop";
import type { FileMutationReceipt } from "$lib/domain/file";
import type { PreviewImageSource } from "$lib/domain/preview-rendition";
import type { MockAiPresentation } from "./mock-ai-presentation";
import type { BranchStatuses } from "$lib/domain/git-branch-status";

export interface MockGitState {
  branch: string;
  detached: boolean;
  staged: GitFileEntry[];
  changes: GitFileEntry[];
  untracked: GitFileEntry[];
  merge: GitFileEntry[];
  op_state: GitOpState;
}

export interface MockGitCommit {
  message: string;
  amend: boolean;
  files: string[];
  commit_id: string;
}

export interface MockControl {
  /** Controllable complete listings for browser race/loading contracts. */
  directoryEntries?: (path: string) => import("$lib/domain/file").FileEntry[] | Promise<import("$lib/domain/file").FileEntry[]>;
  /**
   * Installed plugin packages served by `list_installed_plugins`; uninstall
   * and enable/disable mutate this list in place (#1529). Absent = none.
   */
  installedPlugins?: import("$lib/plugins/installed").InstalledPackage[];
  /** Private native-receipt fixtures; no provider execution or durable custody simulation. */
  nativeAiPresentation?: MockAiPresentation;
  // ----- Preview / thumbnails: fixture overrides + action hooks -----
  /** Overrides `read_text_file` for the path under test. */
  previewReadText?: (path: string) => string | Promise<string>;
  imageResolution?: (path: string) => { width: number; height: number } | null | Promise<{ width: number; height: number } | null>;
  /** Overrides `read_image_data_url` for the path under test. */
  previewReadImage?: (path: string) => string | Promise<string>;
  /** Overrides `get_preview_image` (default: every image is its own original). */
  previewImageSource?: (path: string, maxEdge: number) => PreviewImageSource | Promise<PreviewImageSource>;
  imageCropCapture?: (path: string) => ImageCropCapture | Promise<ImageCropCapture>;
  imageCropSave?: (request: ImageCropSave) => FileMutationReceipt | Promise<FileMutationReceipt>;
  /** Overrides filename collision checks for slow storage responses. */
  checkPathsExist?: (paths: string[]) => boolean[] | Promise<boolean[]>;
  /** Overrides bounded binary PDF transport for cancellation/revision tests. */
  previewReadPdf?: (path: string) => ArrayBuffer | Promise<ArrayBuffer>;
  /** Most recent PDF annotation URI sent to the mock native opener. */
  openedPdfUrl?: string;
  /** Overrides progressive micro loading for input/lifetime interleavings. */
  microThumbnail?: (
    path: string,
    prewarmSize?: number,
    prewarmQuality?: number,
  ) => string | Promise<string>;
  /** Overrides `get_thumbnail_data` (a data URI for the path at `size`). */
  thumbnail?: (path: string, size: number, quality: number) => string | Promise<string>;
  /** Overrides `get_media_durations` per path (seconds, or null when unknown). */
  mediaDuration?: (path: string) => number | null;
  /** Overrides `get_video_thumbnail_data`. */
  videoThumbnail?: (path: string, size?: number) => string | Promise<string>;
  /** Real browser media URL; tests can delay source admission, not fake playback. */
  videoPreview?: (path: string) => string | Promise<string>;
  /** Overrides `git_branch_statuses` (#1081); default reports none. */
  branchStatuses?: BranchStatuses;
  releasedVideoPreviews?: string[];
  /** Overrides `prepare_video_audio_preview`; `null` (default) means no audio stream. */
  videoAudioPreview?: (path: string) => string | null | Promise<string | null>;
  /** Overrides `probe_video_codec`. */
  videoCodecProbe?: (path: string) => { container: string | null; videoCodec: string | null; audioCodec: string | null };
  /** Destinations `save_file_copy` was asked to write. */
  savedVideoCopies?: { source: string; destination: string }[];
  /** Action hook: bump the mtime/size of a previewed file to simulate an
   * external edit landing while its preview is open. */
  previewRevision?: (path: string) => void;
  /** Action hook: bump the mtime/size of the fixture video under preview. */
  videoRevision?: () => void;

  // ----- Git fixture + action hooks -----
  /** Recorded commits, so tests can assert the message that was committed. */
  gitCommits?: MockGitCommit[];
  /** Paths archived via the SCM "archive untracked" action. */
  gitArchived?: string[];
  /** Action hook: reset the mock repo to its seed state. */
  gitReset?: () => void;
  /** Action hook: simulate a working-tree edit made outside the app. */
  gitExternalModify?: (path: string) => void;
  /** Action hook: simulate every section becoming clean. */
  gitSetClean?: () => void;
  /** Action hook: put the mock repo into an in-progress conflicted merge. */
  gitStartMergeConflict?: () => void;
  /** Action hook: read the current mock git state (repo.rs test parity). */
  gitState?: () => MockGitState;
  /** Action hook: fire the same watcher signal the poll watcher emits for a
   * repo on a UNC path (#387, #396). */
  gitPoll?: () => void;
  /** Force `git_log`'s `has_more` true regardless of the mock fixture size,
   * to drive the infinite-load path (like `__MOCK_LATENCY__`, a test hook). */
  graphForceHasMore?: boolean;

  // ----- Linux volumes / drives -----
  linuxVolumes?: Drive[];
  udisksUnavailable?: boolean;
  mountError?: string;
  /** Action hook: drop a drive from the fixture list to mimic an eject. */
  ejectDrive?: (path: string) => void;
  /** Installed suitable applications for browser Open with acceptance. */
  openWithApplications?: Array<{ id: string; name: string }>;

  // ----- Fixture-world observers -----
  /** Called when the app hands a file to the system handler (`open_file`,
   *  `open_image_with_siblings`, `open_file_at_line`); the mock still succeeds. */
  openFile?: (path: string, command: string) => void;
  /** The browser build's stand-in for the native window: called when a
   *  title-bar window button is pressed (`api/window-controls.ts`). Absent:
   *  the buttons do nothing, as there is no window to act on. */
  windowControl?: (action: import("./window-controls").WindowControlAction) => void;
  // Filesystem changes are observed through `mock-fs-changes.ts`, which every
  // mutation path (commands, sessions, undo/redo) publishes to.

  // ----- Cross-cutting test instrumentation -----
  /** Per-command invocation counter, incremented by every `mockInvoke` call. */
  invokeCounts?: Record<string, number>;
  /** Command name -> each call's arguments, logged only for the commands a test
   * seeds with an array (`invokeArgs = { get_thumbnail_data: [] }`). */
  invokeArgs?: Record<string, Record<string, unknown>[]>;
  /** Command name -> error message. Injects a rejection instead of running
   * the command's handler. */
  failures?: Record<string, string>;
  /** Unreadable trash sources `list_trash` reports beside its entries. */
  trashIssues?: Array<{ source: string; error: string }>;
  /** Command name -> extra artificial latency in ms, on top of the base
   * simulated round-trip delay. Also settable via `?mockLatency=name:ms,...`. */
  latency?: Record<string, number>;
  /** AI filter (#1506): `ai_text_describe` reports the default profile unavailable. */
  aiTextUnavailable?: boolean;
  /** AI filter (#1506): replaces the deterministic `ai_text_generate` reply. */
  aiTextReply?: (input: string) => string;
  /** Folder agent (#1884): `ai_agent_describe` reports no CLI connection. */
  aiAgentUnavailable?: boolean;
  /** Folder agent (#1884): replaces the deterministic `ai_agent_run` reply. */
  aiAgentReply?: (request: { folder: string; instructions: string; input: string; model: string }) => string;
  /** Folder agent (#1884): each run waits this long, so specs can cancel it. */
  aiAgentDelayMs?: number;
}

/** The mock's single window-global control object. mock-invoke.ts creates
 * this eagerly at import time; every reader/writer (mock-invoke.ts itself,
 * or an e2e spec via `page.addInitScript`/`page.evaluate`) goes through this
 * function rather than re-declaring an inline `window as unknown as {...}`
 * cast at each call site. Reads `globalThis`, not `window`, on purpose:
 * mock-invoke.ts is also driven directly from vitest (`environment: "node"`,
 * no DOM), where `window` is undefined unless a test stubs it, but
 * `globalThis` always exists and is the same object as `window` in a real
 * browser or jsdom. */
export function getMockControl(): MockControl {
  const g = globalThis as unknown as { __mockControl?: MockControl };
  return (g.__mockControl ??= {});
}

/** Canonical localStorage keys for mock flags/records that must survive a
 * page reload without addInitScript re-seeding them (see module doc). Import
 * this object — never retype one of its values as a string literal. */
export const MOCK_LOCAL_KEYS = {
  /** "1" (a panic) or "unclean" (an unclean exit, #1686); consumed by the next `take_crash_report` read. */
  crashReport: "mockCrashReport",
  /** JSON `{ fileName, contents }`; consumed by the next `take_crash_report` read. */
  frontendCrash: "mockFrontendCrash",
  /** "1" when set: `open_external_url` throws. */
  openUrlError: "mock-open-url-error",
  /** Last URL passed to `open_external_url`. */
  openedUrl: "mock-opened-url",
  /** Error kind string: `submit_user_report` throws `{ kind, message }`. */
  reportError: "mock-report-error",
  /** Optional detailed rejection reason returned with `reportError`. */
  reportErrorMessage: "mock-report-error-message",
  /** JSON of the last `submit_user_report` payload. */
  submittedReport: "mock-submitted-report",
  /** Text `recent_errors` returns (#1685); absent means no errors recorded. */
  recentErrors: "mock-recent-errors",
  /** "1" when a GitHub report token is saved (`user_report_token_state`). */
  reportToken: "mock-report-token",
  /** "1" when set: `prepare_update` reports a newer release. */
  updateAvailable: "mockUpdateAvailable",
  /** Overrides the reported release URL when `updateAvailable` is set. */
  updateUrl: "mock-update-url",
  /** "1" when set: this install can self-update, so `prepare_update` with
   * `autoInstall` reports the release as downloaded (`ready`). */
  updateSelfUpdatable: "mockUpdateSelfUpdatable",
  /** Reported `systemUpdater` ("apt", "dnf" or "arch") when `updateAvailable` is set. */
  updateSystemUpdater: "mockUpdateSystemUpdater",
  /** Last `autoInstall` argument `prepare_update` received ("true"/"false"). */
  updateAutoInstallArg: "mockUpdateAutoInstallArg",
  /** "1" after `install_update` ran; "fail" beforehand makes it reject. */
  updateInstalled: "mockUpdateInstalled",
  /** Text `clipboard_read_text` returns. */
  clipboardText: "mock-clipboard-text",
  /** "1" when set: `clipboard_publish` with `operation: "cut"` throws. */
  cutOwnershipUnavailable: "mock-cut-ownership-unavailable",
  /** "1" when set: `clipboard_has_image` reports true. */
  reportClipboardImage: "mock-report-clipboard-image",
  reportClipboardVideo: "mock-report-clipboard-video",
  /** The app-data open history document (#1525), surviving reloads like the native file. */
  openHistory: "mock-open-history",
  /** JSON `[{ id, accesses }]`: the shared command history store (#2178). */
  commandHistory: "mock-command-history",
  /** JSON `{ [path]: epochMs }` the mock `os_opened_times` reports (#1526). */
  osOpenedTimes: "mock-os-opened-times",
  /** Error message: `open_recycle_bin` throws it. */
  openRecycleBinError: "mock-open-recycle-bin-error",
  /** JSON of the last `picker_respond` payload. */
  pickerResponse: "mock-picker-response",
  /** JSON array log of streaming-search calls. */
  streamingSearches: "mock-streaming-searches",
  /** JSON `{ [filename]: contents }` to pre-seed the mock config store with
   *  before the app boots (see `MOCK_CONFIG_SEED_KEY` in mock-invoke.ts). */
  configSeed: "mock-config-files",
} as const;
