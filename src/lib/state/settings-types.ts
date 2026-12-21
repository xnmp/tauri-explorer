/**
 * The settings shape, split out of `settings.svelte.ts` (file-size budget) so
 * the pure settings modules can name it without importing the store.
 */

import type { IconTheme } from "$lib/domain/icon-themes";
import type { PreviewPanePositionMode } from "$lib/domain/preview-pane-position";
import type { ThumbnailSize } from "$lib/domain/tile-layout";
import type { ViewMode } from "./types";

/** Which navigation bar buttons to display */
export interface NavBarButtons {
  back: boolean;
  forward: boolean;
  up: boolean;
  refresh: boolean;
}

/** Which columns are visible in details view (name is always shown). Prompt
 * applies only while a lineage provider supplies labels (#1449). */
export interface ColumnVisibility { prompt: boolean; date: boolean; type: boolean; size: boolean; length: boolean; resolution: boolean; opened: boolean }

export interface Settings {
  showSidebar: boolean;
  showHidden: boolean;
  showWindowControls: boolean;
  showAddressBar: boolean;
  showPreviewPane: boolean;
  confirmDelete: boolean;
  zoomLevel: number; // percentage, e.g. 100 = 100%
  terminalApp: string; // terminal emulator command, empty = auto-detect
  backgroundOpacity: number; // 0-100, percentage of background opacity
  navBarButtons: NavBarButtons;
  showStatusBar: boolean;
  iconTheme: IconTheme;
  backgroundImage: string; // absolute path to wallpaper image, empty = none
  backgroundBlur: number; // 0-20, blur in px for custom wallpaper
  columnVisibility: ColumnVisibility;
  pluginColumnVisibility: Record<string, boolean>; // plugin Details column id → shown; absent id is shown (#1523)
  listViewColumns: number; // List column count (0 = auto, 1-6 fixed); classic List only, i.e. when folderPeek is off
  listColumnMaxWidth: number; // max width per column in px (auto mode); classic List only, i.e. when folderPeek is off
  viewMode: ViewMode; // default view mode for new panes
  defaultFileView: string; // plugin file view id for new panes, "" = built-in view mode
  previewPaneWidth: number; // width in px when docked right, 0 = default (280px)
  previewPaneHeight: number; // height in px when docked top/bottom, 0 = default (240px)
  previewPanePosition: PreviewPanePositionMode; // preview pane dock edge: right (default), bottom, top, or auto (#467, picks the edge from window size)
  terminalPanelHeight: number; // embedded terminal panel height in px
  // Terminal line-editing shortcuts (#375): action id → binding string
  // ("Alt+Backspace"). Empty/missing = disabled (native key behavior).
  terminalShortcuts: Record<string, string>;
  theme: string; // active theme id, e.g. "dark", "golden-hour"
  premiumTheme: boolean; // opt-in "premium/aurora" surface treatment (accent-tinted hairlines, glow shadows, breadcrumb pills, translucent surfaces, static depth backdrop). Off = flatter/high-contrast look (#437)
  thumbnailSize: ThumbnailSize; // tile thumbnail size tier
  tileNames: boolean; // Tiles show file names; off = icon-only tiles, names in tooltips (#2226)
  rowThumbnails: boolean; // Details/List rows show 48px image/video thumbnails in taller rows (#1465)
  showGitStatus: boolean; // show git indicators on files
  recentItemsCount: number; // number of recent locations in sidebar (0 = hidden)
  showRecycleBin: boolean; // show the native recycle-bin launcher in the sidebar
  millerLayers: number; // 0-3, number of ancestor columns in miller view
  millerLayersPreferred: number; // 1-3, remembered layer count for toggle
  millerHideEmpty: boolean; // hide folders containing no visible entries from miller columns
  showManuallyHidden: boolean; // reveal manually-hidden entries (dimmed)
  showScmPanel: boolean; // show SCM panel (independent of sidebar)
  enableTerminal: boolean; // feature flag: integrated terminal panel (Ctrl+`)
  enableGitGraph: boolean; // feature flag: git commit graph tab
  f5SyncsLocalBranches: boolean; // graph F5 also fetches + fast-forwards local branches behind their upstream (#432)
  scmTreeView: boolean; // group SCM file rows by folder hierarchy
  quickOpenDebug: boolean; // show score breakdown in QuickOpen results
  integratedTitleBar: boolean; // macOS: render tabs in title bar with overlay traffic lights
  translucency: boolean; // window material (macOS vibrancy, Windows acrylic/Mica) where the platform has one; on macOS applies to new windows (#1757, #1923)
  /** @deprecated Superseded by `layoutTheme` (#1306): read by the migration,
   *  mirrored from built-in layout choices for downgraded builds. */
  floatingIslands: boolean;
  layoutTheme: string; // layout theme id: a built-in ("default", "floating-islands", "hairline-ledger", "soft-cards") or a `<config>/layouts/*.css` file name (#1306)
  compact: boolean; // compact density on any layout: tighter title bar, toolbar, status bar, rows and tile spacing (#1878; was the Compact layout, #1548)
  translucencyOpacity: number; // how much of the window material surfaces hide, 20-100 (%), see domain/vibrancy-opacity
  yaziNavigation: boolean; // left/right arrows navigate up/into folders in Details view (and List when folderPeek is off)
  folderPeek: boolean; // folder peek (inline expansion, List column flow); off = classic views (#1238)
  osRecentSources: boolean; // Date opened also reads the OS's own recent-files record (#1526)
  folderPeekCarets: boolean; // expand carets beside folders; off = a plain click on a folder toggles its peek (#1248)
  previewFontSize: number; // base font size (px) for text/code/markdown previews
  showPreviewInfo: boolean; // preview pane chrome: file name, type badge, size and modified rows (off = content only, #494)
  autoEnterSingleSubdir: boolean; // when entering a dir with exactly one visible subdir (and nothing else), descend into it recursively
  ffmpegPath: string; // explicit path to ffmpeg binary for video/audio thumbnails (empty = auto-detect)
  tabTitleGitRoot: boolean; // when the folder is inside a git repo, show the repo root name + git icon in the tab title (default on, #471)
  autoUpdate: boolean; // download signed updates in the background and offer a restart; off = notify only (default on, #1679)
  settingsVersion: number; // schema stamp on the persisted blob; drives one-shot migrations when a default flips (#506)
  warmWindow: boolean; // keep a hidden pre-warmed window pooled so Ctrl+N is near-instant
  terminalFollowsExplorer: boolean; // auto-cd the embedded terminal when the active pane navigates (#149)
  explorerFollowsTerminal: boolean; // navigate the active pane when the terminal's shell changes cwd (OSC 7) (#149)
  pluginsEnabled: Record<string, boolean>; // per-plugin enable state (id → enabled); absent id falls back to the plugin's default (#142)
  defaultPaneLayout: PaneLayoutMode; // how the generic "New Pane" command splits (#228)
}

/** How the generic "New Pane" command places new panes (#228):
 *  dwindle = split the focused pane along its longer axis (Hyprland-style);
 *  right/down = always split that way. */
export type PaneLayoutMode = "dwindle" | "right" | "down";
