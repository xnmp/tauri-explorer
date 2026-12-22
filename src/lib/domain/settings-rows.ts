/**
 * Settings search terms (label + description, plus extra keywords) per
 * setting row, and the cards of rows each Settings section shows on a
 * platform. These drive row (`matchesSettingsQuery`), card and section
 * visibility. Extracted from SettingsDialog.svelte (#1372).
 */

export type SettingsSearchTerms = string[];

export const SETTINGS_ROWS = {
  theme: ["Theme", "Choose the color theme for the app", "themes", "colors", "dark mode", "light mode"],
  iconTheme: ["Icon Theme", "Choose file icon style", "icons"],
  thumbnailSize: ["Thumbnail Size", "Size of image thumbnails in tiles view"],
  tileNames: ["Show File Names in Tiles", "Show each file's name under its tile. When off, tiles show only thumbnails and icons, and names appear on hover", "hide names", "labels", "filenames", "icon only"],
  rowThumbnails: ["Thumbnails in Details and List", "Show image and video thumbnails in taller Details and List rows", "preview", "image", "video", "row height"],
  showSidebar: ["Show Sidebar", "Display bookmarks and quick access panel"],
  windowControls: ["Show Window Controls", "Display minimize, maximize and close buttons"],
  integratedTitleBar: ["Integrated Title Bar", "Show tabs in the title bar alongside window controls (requires restart)"],
  translucency: ["Translucency", "Frosted-glass window material: macOS vibrancy, Windows acrylic or Mica (on macOS, applies to new windows)", "vibrancy", "blur", "acrylic", "mica", "backdrop", "transparency", "frosted glass"],
  layoutTheme: ["Layout", "Panel spacing, borders, rounding and density. Add your own CSS layouts to the layouts folder", "floating islands", "hairline ledger", "island", "css", "custom"],
  compact: ["Compact", "Tighter title bar, toolbar, status bar and rows, and closer tiles, in any layout", "density", "dense", "small", "row height", "spacing"],
  premiumTheme: ["Premium Theme Effects", "Aurora-style surface treatment: accent-tinted hairlines, soft glow shadows, breadcrumb pills, translucent panels and a subtle depth backdrop. Off = flatter, higher-contrast look", "aurora", "glow", "gradient", "glass"],
  translucencyOpacity: ["Translucency Opacity", "How much of the frosted-glass material the panels hide (lower = more see-through)", "vibrancy", "transparency", "blur", "acrylic", "mica", "backdrop"],
  addressBar: ["Show Address Bar", "Display the breadcrumb/path bar above the file list"],
  statusBar: ["Show Status Bar", "Display file info bar at the bottom (Alt+M U)"],
  navBack: ["Back", "Show the back navigation button"],
  navForward: ["Forward", "Show the forward navigation button"],
  navUp: ["Up", "Show the go-up-one-level button"],
  navRefresh: ["Refresh", "Show the refresh/reload button"],
  showHidden: ["Show Hidden Files", "Show files and folders starting with a dot (Ctrl+H)"],
  millerHideEmpty: ["Hide Empty Folders in Miller View", "Don't show folders that have no visible entries in miller columns"],
  yaziNavigation: ["Yazi-style Navigation", "Left/right arrows navigate up/into folders in Details view (and List view when Folder Peek is off)"],
  folderPeek: ["Folder Peek", "Expand folders in place with a caret; List view flows into columns that scroll sideways. Off restores the classic views"],
  folderPeekCarets: ["Show Folder Peek Carets", "Show expand carets beside folders in Details and List. Off: a single click on a folder expands or collapses it"],
  osRecentSources: ["Use OS Recent Files for Date Opened", "Linux only for now: also read the desktop's recent-files list (recently-used.xbel) for files opened in other applications. Read-only and local. Off: Date opened shows only files opened in Tauri Explorer"],
  autoEnterSingleSubdir: ["Auto-Enter Single Subfolder", "When a folder contains only one subfolder (and nothing else), descend into it automatically"],
  tabTitleGitRoot: ["Git Repo Root in Tab Title", "When the folder is inside a git repository, show the repo's root folder name in the tab title"],
  autoUpdate: ["Install Updates Automatically", "Download new versions in the background and offer to restart into them", "auto update upgrade release version"],
  defaultPaneLayout: ["New Pane Layout", "How the New Pane command places panes: dwindle splits along the longer axis (Hyprland-style), or always right/down", "split", "pane"],
  showManuallyHidden: ["Show Manually Hidden Items", "Reveal items hidden via the right-click Hide action (shown dimmed)"],
  gitStatus: ["Git Status Indicators", "Show modified/untracked indicators for files in git repositories"],
  recentItems: ["Recent Items in Sidebar", "Number of recent locations to show (0 to hide)"],
  recycleBin: ["Recycle Bin in Sidebar", "Show a shortcut to the system recycle bin below Bookmarks"],
  quickOpenDebug: ["QuickOpen Debug Scores", "Show score breakdown (name, frecency, dir bonus) in Ctrl+P results"],
  warmWindow: ["Pre-warm New Windows", "Keep a hidden window ready so opening a new window (Ctrl+N) is near-instant. Uses extra memory for one background window. The first new window after enabling still opens cold.", "performance", "speed"],
  confirmDelete: ["Confirm before deleting", "Show confirmation dialog when moving files to trash"],
  backgroundOpacity: ["Background Opacity", "Window background transparency"],
  backgroundImage: ["Background Image", "Custom wallpaper path (PNG, JPG, WEBP, SVG)"],
  wallpaperBlur: ["Wallpaper Blur", "Blur the background image"],
  terminalApp: ["Terminal Application", "Command to open terminal (empty = auto-detect)"],
  terminalFollowsExplorer: ["Terminal Follows Explorer", "Auto-cd the embedded terminal when the active pane navigates (queued if a command is running)", "terminal", "cwd", "sync"],
  terminalShortcuts: ["Line-Editing Shortcuts", "Terminal Shortcuts", "line editing", "readline", "home", "end", "delete word"],
  enableTerminal: ["Integrated Terminal", "Feature flag: the embedded terminal panel and its toggle shortcut", "experimental", "feature flag"],
  enableGitGraph: ["Git Commit Graph", "Feature flag: the git graph tab and its palette command", "experimental", "feature flag", "git graph"],
  f5SyncsLocalBranches: ["F5 Syncs Local Branches", "In the git graph, F5 also fetches and fast-forwards any local branch that is strictly behind its upstream. Diverged branches are never touched — they're reported in a toast.", "git graph", "fetch", "fast-forward", "sync"],
  explorerFollowsTerminal: ["Explorer Follows Terminal", "Navigate the active pane when the terminal's shell changes directory (OSC 7)", "terminal", "cwd", "sync"],
  previewFontSize: ["Preview Font Size", "Font size for text, code and markdown previews", "fonts"],
  showPreviewInfo: ["Preview Info", "Show the file name, type badge, size and modified date in the preview pane (off = content only)", "preview", "metadata", "auxiliary", "minimal"],
  ffmpegPath: ["FFmpeg Path", "Path to the ffmpeg binary for video/audio thumbnails (leave empty to auto-detect)", "video", "thumbnail"],
  githubReportToken: ["GitHub Token for Reports", "Optional GitHub personal access token to file Report Issue submissions as yourself", "issue reports", "report issue", "bug report", "github", "token", "pat"],
  keyboardShortcuts: ["Keyboard Shortcuts", "keybindings", "hotkeys", "Click on a shortcut to change it"],
} satisfies Record<string, SettingsSearchTerms>;

/** Where the Settings dialog runs: the platform, and whether it offers a window
 *  material (#1757) and the user has turned it on. */
export interface SettingsPlatform {
  readonly isMac: boolean;
  readonly isWindows: boolean;
  readonly translucencyAvailable?: boolean;
  readonly translucencyOn?: boolean;
}

/** The dialog's row cards, per section, as titled groups of row search terms. */
export type SettingsGroups = ReturnType<typeof settingsGroups>;

/** Rows per card; platform-only rows appear only on their platform. */
export function settingsGroups(platform: SettingsPlatform) {
  const r = SETTINGS_ROWS;
  return {
    appearance: {
      theme: [
        r.theme, r.iconTheme, r.layoutTheme, r.compact, r.premiumTheme,
        ...(platform.translucencyAvailable ? [r.translucency] : []),
        ...(platform.translucencyAvailable && platform.translucencyOn ? [r.translucencyOpacity] : []),
      ],
      background: [r.backgroundOpacity, r.backgroundImage, r.wallpaperBlur],
      thumbnails: [r.thumbnailSize, r.tileNames, r.rowThumbnails],
      window: [
        r.showSidebar, r.addressBar, r.statusBar,
        ...(platform.isMac ? [r.integratedTitleBar] : [r.windowControls]),
      ],
    },
    navBar: { buttons: [r.navBack, r.navForward, r.navUp, r.navRefresh] },
    behavior: {
      files: [r.showHidden, r.showManuallyHidden, r.confirmDelete, r.osRecentSources],
      navigation: [r.folderPeek, r.folderPeekCarets, r.yaziNavigation, r.autoEnterSingleSubdir, r.millerHideEmpty],
      sidebar: [r.recentItems, r.recycleBin],
      windows: [r.defaultPaneLayout, r.warmWindow],
      git: [r.gitStatus, r.tabTitleGitRoot, r.f5SyncsLocalBranches],
      preview: [r.previewFontSize, r.showPreviewInfo, r.ffmpegPath],
      app: [r.autoUpdate, r.terminalApp, r.quickOpenDebug],
    },
    terminal: { follow: [r.terminalFollowsExplorer, r.explorerFollowsTerminal], shortcuts: [r.terminalShortcuts] },
    experimental: { features: [r.enableTerminal, r.enableGitGraph] },
    issueReports: { token: [r.githubReportToken] },
  } satisfies Record<string, Record<string, SettingsSearchTerms[]>>;
}

/** Sections the dialog shows itself, in sidebar order. */
export const SETTINGS_SECTIONS = [
  { id: "ai", label: "AI" },
  { id: "appearance", label: "Appearance" },
  { id: "navBar", label: "Navigation Bar" },
  { id: "behavior", label: "Behavior" },
  { id: "terminal", label: "Terminal" },
  { id: "experimental", label: "Experimental" },
  { id: "issueReports", label: "Issue Reports" },
] as const;

export type SettingsSectionId = (typeof SETTINGS_SECTIONS)[number]["id"];

/** Sections with a row that `matches`; every section when nothing is filtered. */
export function matchingSettingsSections(
  groups: SettingsGroups,
  aiTerms: SettingsSearchTerms,
  matches: (...terms: string[]) => boolean,
): SettingsSectionId[] {
  return SETTINGS_SECTIONS.map((section) => section.id).filter((id) =>
    id === "ai" ? matches(...aiTerms) : Object.values(groups[id]).flat().some((terms) => matches(...terms)));
}
