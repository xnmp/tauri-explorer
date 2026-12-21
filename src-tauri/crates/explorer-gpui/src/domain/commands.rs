//! Command registry: the single source for palette rows, default key
//! bindings and menu shortcut hints. Labels, ids, categories, default chords
//! and keywords match the WebView shell (`src/lib/commands/*`,
//! `domain/command-keywords.ts`); scoring is `domain/command-score.ts`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    // Navigation
    GoBack,
    GoForward,
    GoUp,
    GoHome,
    Refresh,
    FocusAddressBar,
    OpenRecycleBin,
    // File
    CropImage,
    NewFolder,
    NewFile,
    Rename,
    Delete,
    PermanentDelete,
    OpenSelected,
    CopyToOtherPane,
    MoveToOtherPane,
    // Edit
    Copy,
    Cut,
    Paste,
    PasteAsTextFile,
    PasteImage,
    Undo,
    Redo,
    RedoAlt,
    // Selection
    SelectAll,
    ClearSelection,
    // View
    ViewDetails,
    ViewList,
    ViewTiles,
    SortByName,
    SortByModified,
    SortBySize,
    SortByType,
    SortByLength,
    ToggleHidden,
    ToggleManuallyHidden,
    ToggleSidebar,
    ToggleAddressBar,
    ToggleStatusBar,
    ToggleWindowControls,
    TogglePreviewPane,
    TogglePreviewInfo,
    ToggleGitStatus,
    ToggleScmPanel,
    FocusFilesSidebar,
    // Folder Peek
    PeekFolder,
    CollapseAllPeeks,
    ToggleFolderPeek,
    ToggleFolderPeekCarets,
    // Miller columns (#229)
    ToggleMillerColumns,
    MillerLayers0,
    MillerLayers1,
    MillerLayers2,
    MillerLayers3,
    ToggleMillerHideEmpty,
    // Git graph
    GitShowGraph,
    GitFetch,
    GitOpenIssues,
    ToggleF5SyncsLocalBranches,
    ToggleScmTreeView,
    GitGraphRefresh,
    GitGraphSelectOlderOnLine,
    GitGraphSelectNewerOnLine,
    GitGraphUndo,
    CyclePreviewPanePosition,
    PreviewPanePositionRight,
    PreviewPanePositionBottom,
    PreviewPanePositionTop,
    PreviewPanePositionAuto,
    ToggleTheme,
    SwitchTheme,
    SwitchLayout,
    SwitchIconTheme,
    SetListColumns,
    SetTileSize,
    ToggleFloatingIslands,
    ToggleCompact,
    ToggleIntegratedTitleBar,
    ToggleTranslucency,
    // Generated settings toggles (`settings-toggles.ts`, A:032).
    ToggleTileNames,
    ToggleRowThumbnails,
    ToggleConfirmDelete,
    ToggleRecycleBin,
    ToggleQuickOpenDebug,
    ToggleYaziNavigation,
    ToggleAutoEnterSingleSubdir,
    ToggleTabTitleGitRoot,
    TogglePremiumTheme,
    ToggleTerminalFollowsExplorer,
    ToggleExplorerFollowsTerminal,
    ToggleAutoUpdate,
    ToggleOsRecentSources,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleDualPane,
    FocusNextPane,
    NewPane,
    SplitLeft,
    SplitRight,
    SplitUp,
    SplitDown,
    FocusPaneLeft,
    FocusPaneRight,
    FocusPaneUp,
    FocusPaneDown,
    ClosePane,
    // General
    NewWindow,
    Quit,
    NewTab,
    CloseSurface,
    CloseTab,
    RestoreClosedTab,
    OpenWorkspace,
    ManageWorkspaces,
    SaveWorkspace,
    NextTab,
    PrevTab,
    QuickOpen,
    OpenRecent,
    ClearRecentFiles,
    CommandPalette,
    OpenContentSearch,
    FilterCurrentDir,
    OpenSettings,
    OpenKeybindings,
    ShortcutCheatsheet,
    FileRecovery,
    About,
    CheckForUpdates,
    ReportIssue,
    OpenLogs,
    OpenJobsPanel,
    // Terminal (#139)
    OpenTerminal,
    ToggleTerminal,
    InsertPathsIntoTerminal,
    // Bookmarks
    BookmarkCurrent,
    RemoveCurrentBookmark,
    // Plugins (ADR 0033)
    OpenPlugins,
    InstallPlugin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Navigation,
    File,
    Edit,
    View,
    Selection,
    Bookmarks,
    General,
    Plugins,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Navigation => "Navigation",
            Category::File => "File",
            Category::Edit => "Edit",
            Category::View => "View",
            Category::Selection => "Selection",
            Category::Bookmarks => "Bookmarks",
            Category::General => "General",
            Category::Plugins => "Plugins",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: CommandId,
    /// The WebView command id (`file.newFolder`), used for persisted
    /// frecency and keybinding overrides.
    pub key: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// Default chord in GPUI keystroke syntax ("ctrl-shift-p"), if any.
    pub shortcut: Option<&'static str>,
    pub keywords: &'static [&'static str],
}

macro_rules! cmd {
    ($id:ident, $key:literal, $label:literal, $cat:ident, $sc:expr, [$($kw:literal),*]) => {
        CommandSpec { id: CommandId::$id, key: $key, label: $label, category: Category::$cat, shortcut: $sc, keywords: &[$($kw),*] }
    };
}

pub const COMMANDS: &[CommandSpec] = &[
    cmd!(
        OpenRecycleBin,
        "navigation.openRecycleBin",
        "Open Recycle Bin",
        Navigation,
        None,
        ["trash", "deleted files", "bin"]
    ),
    cmd!(
        FocusAddressBar,
        "navigation.focusAddressBar",
        "Focus Address Bar",
        Navigation,
        Some("ctrl-l"),
        ["path", "location bar", "url"]
    ),
    cmd!(
        GoBack,
        "navigation.goBack",
        "Go Back",
        Navigation,
        Some("ctrl-alt-left"),
        []
    ),
    cmd!(
        GoForward,
        "navigation.goForward",
        "Go Forward",
        Navigation,
        Some("ctrl-alt-right"),
        []
    ),
    cmd!(
        GoUp,
        "navigation.goUp",
        "Go Up",
        Navigation,
        Some("ctrl-alt-up"),
        ["parent", "up one level"]
    ),
    cmd!(
        GoHome,
        "navigation.goHome",
        "Go to Home",
        Navigation,
        None,
        ["home directory", "user folder"]
    ),
    cmd!(
        Refresh,
        "navigation.refresh",
        "Refresh",
        Navigation,
        Some("f5"),
        ["reload", "update"]
    ),
    cmd!(
        GitGraphRefresh,
        "gitGraph.refresh",
        "Git Graph: Refresh (fetch from remotes)",
        Navigation,
        Some("f5"),
        []
    ),
    cmd!(
        GitGraphSelectOlderOnLine,
        "gitGraph.selectOlderOnLine",
        "Git Graph: Select Older Commit on Branch Line",
        Navigation,
        Some("ctrl-down"),
        []
    ),
    cmd!(
        GitGraphSelectNewerOnLine,
        "gitGraph.selectNewerOnLine",
        "Git Graph: Select Newer Commit on Branch Line",
        Navigation,
        Some("ctrl-up"),
        []
    ),
    cmd!(
        CropImage,
        "file.cropImage",
        "Crop Image\u{2026}",
        File,
        None,
        []
    ),
    cmd!(
        NewFolder,
        "file.newFolder",
        "New Folder",
        File,
        Some("ctrl-shift-n"),
        ["mkdir", "create directory", "make folder", "new directory"]
    ),
    cmd!(
        NewFile,
        "file.newFile",
        "New File",
        File,
        Some("ctrl-alt-n"),
        ["touch", "create file", "make file"]
    ),
    cmd!(
        Rename,
        "file.rename",
        "Rename",
        File,
        Some("f2"),
        ["move", "retitle"]
    ),
    cmd!(
        Delete,
        "file.delete",
        "Delete",
        File,
        Some("delete"),
        ["remove", "trash", "erase"]
    ),
    cmd!(
        PermanentDelete,
        "file.permanentDelete",
        "Permanently Delete",
        File,
        Some("shift-delete"),
        ["remove", "erase", "destroy"]
    ),
    cmd!(
        OpenSelected,
        "file.openSelected",
        "Open",
        File,
        Some("enter"),
        []
    ),
    cmd!(
        Copy,
        "edit.copy",
        "Copy",
        Edit,
        Some("ctrl-c"),
        ["duplicate"]
    ),
    cmd!(Cut, "edit.cut", "Cut", Edit, Some("ctrl-x"), []),
    cmd!(Paste, "edit.paste", "Paste", Edit, Some("ctrl-v"), []),
    cmd!(Undo, "edit.undo", "Undo", Edit, Some("ctrl-z"), []),
    cmd!(
        GitGraphUndo,
        "gitGraph.undo",
        "Git Graph: Undo Last Operation",
        Edit,
        Some("ctrl-z"),
        []
    ),
    cmd!(Redo, "edit.redo", "Redo", Edit, Some("ctrl-y"), []),
    cmd!(
        RedoAlt,
        "edit.redo2",
        "Redo (Alt)",
        Edit,
        Some("ctrl-shift-z"),
        []
    ),
    cmd!(
        PasteAsTextFile,
        "edit.pasteAsTextFile",
        "Paste Clipboard as Text File",
        Edit,
        None,
        []
    ),
    cmd!(
        PasteImage,
        "edit.pasteImage",
        "Paste Image from Clipboard",
        Edit,
        Some("ctrl-shift-v"),
        []
    ),
    cmd!(
        SelectAll,
        "selection.selectAll",
        "Select All",
        Selection,
        Some("ctrl-a"),
        []
    ),
    cmd!(
        ClearSelection,
        "selection.clearSelection",
        "Clear Selection",
        Selection,
        Some("escape"),
        []
    ),
    cmd!(
        PeekFolder,
        "view.peekFolder",
        "Peek into Folder",
        View,
        None,
        []
    ),
    cmd!(
        CollapseAllPeeks,
        "view.collapseAllPeeks",
        "Collapse All Peeks",
        View,
        None,
        []
    ),
    cmd!(
        ViewDetails,
        "view.details",
        "Details View",
        View,
        None,
        ["table", "columns"]
    ),
    cmd!(ViewList, "view.list", "List View", View, None, ["compact"]),
    cmd!(
        ViewTiles,
        "view.tiles",
        "Tiles View",
        View,
        None,
        ["thumbnails", "icons", "grid"]
    ),
    cmd!(
        ToggleMillerColumns,
        "view.toggleMillerColumns",
        "Toggle Miller Columns",
        View,
        Some("ctrl-shift-e"),
        []
    ),
    cmd!(
        MillerLayers0,
        "view.millerLayers0",
        "Miller Columns: Off",
        View,
        None,
        []
    ),
    cmd!(
        MillerLayers1,
        "view.millerLayers1",
        "Miller Columns: 1 Layer",
        View,
        None,
        []
    ),
    cmd!(
        MillerLayers2,
        "view.millerLayers2",
        "Miller Columns: 2 Layers",
        View,
        None,
        []
    ),
    cmd!(
        MillerLayers3,
        "view.millerLayers3",
        "Miller Columns: 3 Layers",
        View,
        None,
        []
    ),
    cmd!(
        ToggleScmPanel,
        "view.toggleScmPanel",
        "Toggle Source Control Panel",
        View,
        Some("ctrl-shift-g"),
        []
    ),
    cmd!(
        SortByName,
        "view.sortByName",
        "Sort by Name",
        View,
        None,
        []
    ),
    cmd!(
        SortByModified,
        "view.sortByDateModified",
        "Sort by Date Modified",
        View,
        None,
        []
    ),
    cmd!(
        SortBySize,
        "view.sortBySize",
        "Sort by Size",
        View,
        None,
        []
    ),
    cmd!(
        SortByType,
        "view.sortByType",
        "Sort by Type",
        View,
        None,
        []
    ),
    cmd!(
        SortByLength,
        "view.sortByLength",
        "Sort by Length",
        View,
        None,
        []
    ),
    // `view.focusFilesSidebar` (`view-commands.ts:182-195`): hides the
    // sidebar when it shows the Files view, else shows it on that view;
    // Files is the only sidebar view (`sidebar-views.svelte.ts`), so it
    // toggles the sidebar. No badge: it is not a settings toggle.
    cmd!(
        FocusFilesSidebar,
        "view.focusFilesSidebar",
        "Toggle Files Sidebar (Bookmarks & Recent)",
        View,
        None,
        []
    ),
    cmd!(
        ToggleTheme,
        "view.toggleTheme",
        "Toggle Dark/Light Theme",
        View,
        None,
        ["dark mode", "light mode", "appearance", "colors"]
    ),
    cmd!(
        ToggleTerminal,
        "view.toggleTerminal",
        "Toggle Terminal",
        View,
        None,
        ["console", "shell", "command line", "cli"]
    ),
    cmd!(
        ZoomIn,
        "view.zoomIn",
        "Zoom In",
        View,
        Some("ctrl-="),
        ["font size", "scale", "bigger", "magnify"]
    ),
    cmd!(
        ZoomOut,
        "view.zoomOut",
        "Zoom Out",
        View,
        Some("ctrl--"),
        ["font size", "scale", "smaller"]
    ),
    cmd!(
        ZoomReset,
        "view.zoomReset",
        "Reset Zoom",
        View,
        Some("ctrl-0"),
        ["font size", "scale", "actual size"]
    ),
    // Classic List only: Folder Peek's column flow sizes itself from the
    // pane height (`view-commands.ts`, `when: !settingsStore.folderPeek`).
    cmd!(
        SetListColumns,
        "view.setListColumns",
        "Set List View Column Count",
        View,
        None,
        []
    ),
    cmd!(
        SetTileSize,
        "view.setTileSize",
        "Tile View: Set Size",
        View,
        None,
        []
    ),
    cmd!(
        SwitchTheme,
        "view.switchTheme",
        "Switch Theme...",
        View,
        Some("ctrl-k ctrl-t"),
        ["colors", "appearance", "color scheme", "skin"]
    ),
    cmd!(
        SwitchLayout,
        "view.switchLayout",
        "Switch Layout...",
        View,
        None,
        ["layout theme", "islands", "appearance"]
    ),
    // Keeps the retired floatingIslands toggle's id, so its keybindings
    // still work; it switches the layout theme (#1306).
    cmd!(
        ToggleFloatingIslands,
        "setting.toggle.floatingIslands",
        "Toggle Floating Islands Layout",
        View,
        None,
        []
    ),
    cmd!(
        SwitchIconTheme,
        "view.switchIconTheme",
        "Switch Icon Theme...",
        View,
        None,
        []
    ),
    cmd!(
        CyclePreviewPanePosition,
        "view.cyclePreviewPanePosition",
        "Cycle Preview Pane Position",
        View,
        Some("alt-shift-p"),
        []
    ),
    cmd!(
        PreviewPanePositionRight,
        "view.previewPanePositionRight",
        "Dock Preview Pane Right",
        View,
        None,
        []
    ),
    cmd!(
        PreviewPanePositionBottom,
        "view.previewPanePositionBottom",
        "Dock Preview Pane Bottom",
        View,
        None,
        []
    ),
    cmd!(
        PreviewPanePositionTop,
        "view.previewPanePositionTop",
        "Dock Preview Pane Top",
        View,
        None,
        []
    ),
    cmd!(
        PreviewPanePositionAuto,
        "view.previewPanePositionAuto",
        "Dock Preview Pane Auto",
        View,
        None,
        []
    ),
    // Generated settings toggles, in `TOGGLE_SETTINGS` order, follow every
    // hand-written view command, as `viewCommands` spreads
    // `generateToggleCommands()` last: palette ties keep registry order, so
    // "Toggle Terminal" must outrank "Toggle Terminal Follows Explorer".
    // `webview_settings_drift.rs` checks this order against the TypeScript.
    cmd!(
        ToggleSidebar,
        "view.toggleSidebar",
        "Toggle Sidebar",
        View,
        Some("ctrl-b"),
        []
    ),
    cmd!(
        ToggleHidden,
        "view.toggleHidden",
        "Toggle Hidden Files",
        View,
        Some("ctrl-h"),
        []
    ),
    cmd!(
        ToggleWindowControls,
        "view.toggleWindowControls",
        "Toggle Window Controls",
        View,
        None,
        []
    ),
    cmd!(
        ToggleAddressBar,
        "view.toggleAddressBar",
        "Toggle Address Bar",
        View,
        Some("alt-m d"),
        []
    ),
    cmd!(
        TogglePreviewPane,
        "view.togglePreviewPane",
        "Toggle Preview Pane",
        View,
        Some("space"),
        ["preview", "inspector"]
    ),
    cmd!(
        TogglePreviewInfo,
        "view.togglePreviewInfo",
        "Toggle Preview Info",
        View,
        None,
        []
    ),
    cmd!(
        ToggleStatusBar,
        "view.toggleStatusBar",
        "Toggle Status Bar",
        View,
        Some("alt-m u"),
        []
    ),
    cmd!(
        ToggleGitStatus,
        "view.toggleGitStatus",
        "Toggle Git Status Indicators",
        View,
        None,
        []
    ),
    cmd!(
        ToggleTileNames,
        "setting.toggle.tileNames",
        "Toggle File Names in Tiles",
        View,
        None,
        []
    ),
    cmd!(
        ToggleRowThumbnails,
        "setting.toggle.rowThumbnails",
        "Toggle Thumbnails in Details and List",
        View,
        None,
        []
    ),
    cmd!(
        ToggleCompact,
        "view.toggleCompact",
        "Toggle Compact Mode",
        View,
        None,
        []
    ),
    cmd!(
        ToggleMillerHideEmpty,
        "view.toggleMillerHideEmpty",
        "Miller Columns: Toggle Hide Empty Folders",
        View,
        None,
        []
    ),
    cmd!(
        ToggleManuallyHidden,
        "view.toggleManuallyHidden",
        "Toggle Manually Hidden Files",
        View,
        None,
        []
    ),
    // `settings-toggles.ts`: the Source Control panel's list / tree switch.
    cmd!(
        ToggleScmTreeView,
        "view.toggleScmTreeView",
        "Toggle SCM Tree View",
        View,
        None,
        []
    ),
    cmd!(
        ToggleF5SyncsLocalBranches,
        "view.toggleF5SyncsLocalBranches",
        "Toggle Git Graph F5 Syncs Local Branches",
        View,
        None,
        []
    ),
    cmd!(
        ToggleConfirmDelete,
        "view.toggleConfirmDelete",
        "Toggle Confirm on Delete",
        View,
        None,
        []
    ),
    cmd!(
        ToggleRecycleBin,
        "setting.toggle.showRecycleBin",
        "Toggle Recycle Bin in Sidebar",
        View,
        None,
        []
    ),
    cmd!(
        ToggleQuickOpenDebug,
        "view.toggleQuickOpenDebug",
        "Toggle Quick Open Debug Scores",
        View,
        None,
        []
    ),
    cmd!(
        ToggleYaziNavigation,
        "setting.toggle.yaziNavigation",
        "Toggle Yazi Navigation",
        View,
        None,
        []
    ),
    cmd!(
        ToggleFolderPeek,
        "view.toggleFolderPeek",
        "Toggle Folder Peek",
        View,
        None,
        []
    ),
    cmd!(
        ToggleFolderPeekCarets,
        "view.toggleFolderPeekCarets",
        "Toggle Folder Peek Carets",
        View,
        None,
        []
    ),
    cmd!(
        ToggleAutoEnterSingleSubdir,
        "setting.toggle.autoEnterSingleSubdir",
        "Toggle Auto-Enter Single Subfolder",
        View,
        None,
        []
    ),
    cmd!(
        ToggleTabTitleGitRoot,
        "setting.toggle.tabTitleGitRoot",
        "Toggle Git Repo Root in Tab Title",
        View,
        None,
        []
    ),
    cmd!(
        ToggleIntegratedTitleBar,
        "setting.toggle.integratedTitleBar",
        "Toggle Integrated Title Bar",
        View,
        None,
        []
    ),
    cmd!(
        ToggleTranslucency,
        "setting.toggle.translucency",
        "Toggle Translucency",
        View,
        None,
        ["vibrancy", "acrylic", "mica", "backdrop", "transparency"]
    ),
    cmd!(
        TogglePremiumTheme,
        "setting.toggle.premiumTheme",
        "Toggle Premium Theme Effects",
        View,
        None,
        []
    ),
    cmd!(
        ToggleTerminalFollowsExplorer,
        "setting.toggle.terminalFollowsExplorer",
        "Toggle Terminal Follows Explorer",
        View,
        None,
        []
    ),
    cmd!(
        ToggleExplorerFollowsTerminal,
        "setting.toggle.explorerFollowsTerminal",
        "Toggle Explorer Follows Terminal",
        View,
        None,
        []
    ),
    cmd!(
        ToggleAutoUpdate,
        "setting.toggle.autoUpdate",
        "Toggle Install Updates Automatically",
        General,
        None,
        []
    ),
    // Not in the WebView's list: the Settings row has no palette
    // counterpart there (RM-22); the id follows `generateToggleCommands`.
    cmd!(
        ToggleOsRecentSources,
        "setting.toggle.osRecentSources",
        "Toggle Use OS Recent Files for Date Opened",
        View,
        None,
        []
    ),
    cmd!(
        ToggleDualPane,
        "view.toggleDualPane",
        "Toggle Dual Pane",
        View,
        Some("ctrl-shift-d"),
        ["split", "two panes", "side by side"]
    ),
    cmd!(
        FocusNextPane,
        "view.switchPane",
        "Focus Next Pane",
        View,
        Some("alt-right"),
        []
    ),
    cmd!(NewPane, "pane.new", "New Pane", View, Some("ctrl-m"), []),
    cmd!(
        SplitLeft,
        "pane.splitLeft",
        "Split Pane Left",
        View,
        Some("cmd-alt-l"),
        ["split", "pane"]
    ),
    cmd!(
        SplitRight,
        "pane.splitRight",
        "Split Pane Right",
        View,
        Some("cmd-alt-'"),
        ["split", "pane", "side by side"]
    ),
    cmd!(
        SplitUp,
        "pane.splitUp",
        "Split Pane Up",
        View,
        Some("cmd-alt-p"),
        ["split", "pane"]
    ),
    cmd!(
        SplitDown,
        "pane.splitDown",
        "Split Pane Down",
        View,
        Some("cmd-alt-;"),
        ["split", "pane"]
    ),
    cmd!(
        FocusPaneLeft,
        "pane.focusLeft",
        "Focus Pane Left",
        View,
        Some("alt-l"),
        []
    ),
    cmd!(
        FocusPaneRight,
        "pane.focusRight",
        "Focus Pane Right",
        View,
        Some("alt-'"),
        []
    ),
    cmd!(
        FocusPaneUp,
        "pane.focusUp",
        "Focus Pane Up",
        View,
        Some("alt-p"),
        []
    ),
    cmd!(
        FocusPaneDown,
        "pane.focusDown",
        "Focus Pane Down",
        View,
        Some("alt-;"),
        []
    ),
    cmd!(ClosePane, "pane.close", "Close Pane", View, None, []),
    cmd!(
        CopyToOtherPane,
        "pane.copyToOther",
        "Copy to Other Pane",
        File,
        Some("ctrl-shift-f5"),
        []
    ),
    cmd!(
        MoveToOtherPane,
        "pane.moveToOther",
        "Move to Other Pane",
        File,
        Some("f6"),
        []
    ),
    cmd!(
        BookmarkCurrent,
        "bookmarks.addCurrent",
        "Bookmark Current Folder",
        Bookmarks,
        None,
        ["favorites", "favourites", "pin", "star"]
    ),
    cmd!(
        RemoveCurrentBookmark,
        "bookmarks.removeCurrent",
        "Remove Current Bookmark",
        Bookmarks,
        None,
        ["unfavorite", "unpin", "unstar"]
    ),
    // `recent.openRecent` (`general-commands.ts`): Quick Open, which lists
    // recent files for an empty query.
    cmd!(
        OpenRecent,
        "recent.openRecent",
        "Open Recent...",
        General,
        Some("ctrl-r"),
        []
    ),
    // `recent.clearHistory` (`general-commands.ts`): empties Quick Open's
    // recent list, offered while it has entries (KEYS-R2).
    cmd!(
        ClearRecentFiles,
        "recent.clearHistory",
        "Clear Recent Files",
        General,
        None,
        []
    ),
    cmd!(
        NewWindow,
        "window.newWindow",
        "New Window",
        General,
        Some("ctrl-n"),
        ["open window"]
    ),
    // Not in the WebView, which quits only as its last window closes. Closing
    // windows one at a time drops each from the saved session; Quit keeps
    // them all for the next launch (`AppState::app_quitting`).
    cmd!(
        Quit,
        "window.quit",
        "Quit",
        General,
        Some("ctrl-q"),
        ["exit", "close all windows"]
    ),
    cmd!(
        NewTab,
        "tabs.newTab",
        "New Tab",
        General,
        Some("ctrl-t"),
        ["open tab"]
    ),
    cmd!(
        CloseSurface,
        "surface.close",
        "Close Surface",
        General,
        Some("ctrl-w"),
        []
    ),
    cmd!(
        CloseTab,
        "tabs.closeTab",
        "Close Tab",
        General,
        Some("ctrl-shift-w"),
        []
    ),
    cmd!(
        RestoreClosedTab,
        "tabs.restoreClosedTab",
        "Restore Closed Pane or Tab",
        General,
        Some("ctrl-shift-t"),
        []
    ),
    cmd!(
        NextTab,
        "tabs.nextTab",
        "Next Tab",
        General,
        Some("ctrl-tab"),
        []
    ),
    cmd!(
        PrevTab,
        "tabs.prevTab",
        "Previous Tab",
        General,
        Some("ctrl-shift-tab"),
        []
    ),
    cmd!(
        GitShowGraph,
        "git.showGraph",
        "Git: Toggle Commit Graph",
        General,
        Some("ctrl-alt-g"),
        []
    ),
    cmd!(
        GitOpenIssues,
        "git.openIssues",
        "Git: Open Issues in Browser",
        General,
        None,
        []
    ),
    cmd!(
        GitFetch,
        "git.fetch",
        "Git: Fetch from Origin",
        General,
        None,
        []
    ),
    cmd!(
        OpenTerminal,
        "general.openTerminal",
        "Terminal Here",
        General,
        Some("ctrl-`"),
        ["console", "shell", "command line", "cli"]
    ),
    cmd!(
        InsertPathsIntoTerminal,
        "general.insertPathsIntoTerminal",
        "Insert Selected Paths into Terminal",
        General,
        Some("alt-t"),
        []
    ),
    cmd!(
        OpenWorkspace,
        "workspace.openNamed",
        "Workspaces: Open...",
        General,
        None,
        []
    ),
    cmd!(
        ManageWorkspaces,
        "workspace.open",
        "Workspaces: Manage...",
        General,
        None,
        []
    ),
    cmd!(
        SaveWorkspace,
        "workspace.saveQuick",
        "Workspaces: Save Current Layout",
        General,
        None,
        []
    ),
    cmd!(
        OpenJobsPanel,
        "general.openJobsPanel",
        "Jobs Panel",
        General,
        None,
        ["background jobs", "progress", "image generation"]
    ),
    cmd!(
        InstallPlugin,
        "plugins.installPackage",
        "Install Plugin\u{2026}",
        Plugins,
        None,
        ["teplugin", "package", "extension"]
    ),
    cmd!(About, "help.about", "About", General, None, []),
    cmd!(
        CheckForUpdates,
        "help.checkForUpdates",
        "Check for Updates",
        General,
        None,
        ["update", "upgrade", "version", "release"]
    ),
    cmd!(
        OpenSettings,
        "general.openSettings",
        "Settings",
        General,
        None,
        ["preferences", "options", "configuration"]
    ),
    cmd!(
        OpenPlugins,
        "plugins.openSettings",
        "Plugins",
        Plugins,
        None,
        ["extensions", "packages", "add-ons"]
    ),
    cmd!(
        OpenKeybindings,
        "general.openKeybindings",
        "Keyboard Shortcuts",
        General,
        Some("ctrl-k ctrl-s"),
        ["keybindings", "hotkeys", "rebind"]
    ),
    cmd!(
        FileRecovery,
        "general.fileRecovery",
        "File Recovery",
        General,
        None,
        ["recover", "interrupted", "restore", "crash"]
    ),
    cmd!(
        ReportIssue,
        "help.reportIssue",
        "Report Issue",
        General,
        Some("alt-i"),
        []
    ),
    cmd!(
        OpenLogs,
        "help.openLogs",
        "Open Logs Folder",
        General,
        None,
        ["logs", "diagnostics", "debug"]
    ),
    cmd!(
        ShortcutCheatsheet,
        "help.shortcuts",
        "Keyboard Shortcut Reference",
        General,
        Some("ctrl-/"),
        ["cheatsheet", "keybindings", "hotkeys", "help"]
    ),
    cmd!(
        QuickOpen,
        "general.openQuickOpen",
        "Quick Open",
        General,
        Some("ctrl-p"),
        ["go to file", "find file", "open file", "fuzzy finder"]
    ),
    cmd!(
        CommandPalette,
        "general.openCommandPalette",
        "Command Palette",
        General,
        Some("ctrl-shift-p"),
        []
    ),
    cmd!(
        OpenContentSearch,
        "general.openContentSearch",
        "Search in Files",
        General,
        Some("ctrl-shift-f"),
        ["grep", "find in files", "search text", "ripgrep"]
    ),
    cmd!(
        FilterCurrentDir,
        "general.filterCurrentDir",
        "Filter Current Directory",
        General,
        Some("ctrl-f"),
        ["filter", "find in folder"]
    ),
];

/// Fixed secondary chords (`tabs.nextTab` alt Ctrl+PageDown, and the
/// WebView's hard-wired window keys: Ctrl+, opens Settings and Ctrl+J the
/// Jobs Panel, `window-keys.ts`).
/// They are not rebindable. A user binding on the same keys takes Ctrl+Page
/// Up/Down over (`domain/keybindings.rs`); the window keys are resolved
/// ahead of every binding (`domain::window_keys::surface_key`, FP-K1), so
/// only a chord starting with them takes them, and these entries name them
/// for the cheatsheet, the palette and the binding editor's conflicts.
pub const ALT_SHORTCUTS: &[(CommandId, &str)] = &[
    (CommandId::NextTab, "ctrl-pagedown"),
    (CommandId::PrevTab, "ctrl-pageup"),
    (CommandId::ToggleDualPane, "ctrl-\\"),
    (CommandId::OpenSettings, "ctrl-,"),
    (CommandId::OpenJobsPanel, "ctrl-j"),
];

/// Palette commands that flip one boolean setting (`TOGGLE_SETTINGS`,
/// A:032). Commands with an arm of their own in the window's dispatcher run
/// that; the rest flip the setting through [`setting_toggle`].
pub const SETTING_TOGGLES: &[(CommandId, crate::domain::settings::SettingKey)] = {
    use crate::domain::settings::SettingKey as K;
    use CommandId as C;
    &[
        (C::ToggleSidebar, K::ShowSidebar),
        (C::ToggleHidden, K::ShowHidden),
        (C::ToggleWindowControls, K::ShowWindowControls),
        (C::ToggleAddressBar, K::ShowAddressBar),
        (C::TogglePreviewInfo, K::ShowPreviewInfo),
        (C::ToggleStatusBar, K::ShowStatusBar),
        (C::ToggleGitStatus, K::GitStatus),
        (C::ToggleTileNames, K::TileNames),
        (C::ToggleRowThumbnails, K::RowThumbnails),
        (C::ToggleCompact, K::Compact),
        (C::ToggleMillerHideEmpty, K::MillerHideEmpty),
        (C::ToggleManuallyHidden, K::ShowManuallyHidden),
        (C::ToggleF5SyncsLocalBranches, K::F5SyncsLocalBranches),
        (C::ToggleConfirmDelete, K::ConfirmDelete),
        (C::ToggleRecycleBin, K::RecycleBin),
        (C::ToggleQuickOpenDebug, K::QuickOpenDebug),
        (C::ToggleYaziNavigation, K::YaziNavigation),
        (C::ToggleFolderPeek, K::FolderPeek),
        (C::ToggleFolderPeekCarets, K::FolderPeekCarets),
        (C::ToggleAutoEnterSingleSubdir, K::AutoEnterSingleSubdir),
        (C::ToggleTabTitleGitRoot, K::TabTitleGitRoot),
        (C::ToggleIntegratedTitleBar, K::IntegratedTitleBar),
        (C::ToggleTranslucency, K::Translucency),
        (C::TogglePremiumTheme, K::PremiumTheme),
        (C::ToggleTerminalFollowsExplorer, K::TerminalFollowsExplorer),
        (C::ToggleExplorerFollowsTerminal, K::ExplorerFollowsTerminal),
        (C::ToggleAutoUpdate, K::AutoUpdate),
        (C::ToggleOsRecentSources, K::OsRecentSources),
    ]
};

/// The setting a palette toggle flips, if `id` is one.
pub fn setting_toggle(id: CommandId) -> Option<crate::domain::settings::SettingKey> {
    SETTING_TOGGLES
        .iter()
        .find(|(c, _)| *c == id)
        .map(|(_, k)| *k)
}

/// Commands that exist only while the active pane shows the commit graph
/// (the WebView's `when: activePaneIsGraph()`); their keys bind in the
/// graph's key context, where they shadow the window's (F5 refreshes the
/// graph, not the hidden listing).
pub fn is_git_graph_scoped(id: CommandId) -> bool {
    use CommandId::*;
    matches!(
        id,
        GitGraphRefresh | GitGraphSelectOlderOnLine | GitGraphSelectNewerOnLine | GitGraphUndo
    )
}

/// Whether the palette lists `id`. The WebView marks the palette's own
/// command and Quick Open `hidden: true` (`general-commands.ts:472`,
/// `:483`): `getCommandsByFrecency` and `getAvailableCommands`
/// (`commands.svelte.ts:106-118`, `:166-170`) skip them, so neither row
/// shows for an empty list or a query, although their keys still record a
/// use (PX6-N1).
pub fn listed_in_palette(id: CommandId) -> bool {
    !matches!(id, CommandId::QuickOpen | CommandId::CommandPalette)
}

/// What started a command. The WebView's `executeCommand`
/// (`commands.svelte.ts:173-194`) records a use for the palette's
/// frecency (PQO-R1) and has exactly two callers: the window's key routing
/// (`window-keyboard.ts:87`, `:129`, the terminal's commands included) and
/// the palette (`CommandPalette.svelte:141`). Its menus call a command's
/// handler directly, so a menu's run is no use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Keys,
    Palette,
    Menu,
}

impl Origin {
    /// Whether a run from here is `executeCommand`'s (the palette and key
    /// routing call it, menus do not): once it ran, it counts as a use and
    /// goes in the recent-actions trail.
    pub fn records_use(self) -> bool {
        matches!(self, Origin::Keys | Origin::Palette)
    }
}

/// What command availability depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Availability {
    /// The active pane shows the commit graph.
    pub graph_active: bool,
    /// The `enableGitGraph` feature flag.
    pub git_graph_enabled: bool,
    /// The address bar is hidden (`showAddressBar` off), so Ctrl+L has no
    /// field to focus.
    pub address_bar_hidden: bool,
    /// The active pane can peek (Folder Peek on, a plain folder).
    pub peek_enabled: bool,
    /// The active pane's cursor has a folder to peek or a peek to close.
    pub peek_target: bool,
    /// Escape would close a peek: the cursor sits inside one
    /// (`canEscapePeek`, `resolvePeekEscape`).
    pub peek_escape: bool,
    /// The `enableTerminal` feature flag (default on).
    pub terminal_enabled: bool,
    /// The active pane's history and location: Go Back, Go Forward and Go
    /// Up are offered only when they can move (`navigation-commands.ts`).
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub can_go_up: bool,
    /// The active pane has a selection (`file-commands.ts`: rename,
    /// delete, open, copy, cut need one).
    pub has_selection: bool,
    /// The window has more than one tab (next / previous tab).
    pub several_tabs: bool,
    /// A closed tab can be reopened.
    pub can_restore_tab: bool,
    /// The active tab is split (switch, focus, close and cross-pane
    /// commands need a second pane).
    pub split: bool,
    /// The active pane's selection is one image the crop encoder keeps
    /// (`selectedCropImage`).
    pub crop_target: bool,
    /// Native window translucency is offered on this platform (macOS/Windows 11).
    pub translucency_available: bool,
    /// The `folderPeek` setting: its column flow sizes itself, so the
    /// classic List's column count is not offered.
    pub folder_peek: bool,
    /// The active pane's folder is a bookmark (`bookmarksStore.hasBookmark`).
    pub bookmarked: bool,
    /// Saved workspaces exist (`workspacesStore.count > 0`).
    pub has_workspaces: bool,
    /// Quick Open's recent list has entries (`recentFilesStore.count > 0`).
    pub has_recent: bool,
    /// The window is a file picker (`FilePicker.svelte`), which mounts no
    /// command registry: only its own keys and the list's run
    /// ([`runs_in_picker`]).
    pub picking: bool,
}

/// The commands a file picker window runs: the keys `FilePicker.svelte`
/// and `PickerPane.svelte` handle themselves (back, forward and up, the
/// address bar, opening, Escape, the filter and Quick Open). The picker
/// mounts no command registry, so no view, sort, peek, Refresh or Go Home
/// binding runs there, nothing that changes files, settings, tabs or
/// windows, and no Select All.
pub fn runs_in_picker(id: CommandId) -> bool {
    use CommandId::*;
    matches!(
        id,
        GoBack
            | GoForward
            | GoUp
            | FocusAddressBar
            | OpenSelected
            | ClearSelection
            | QuickOpen
            | FilterCurrentDir
    )
}

/// Whether `id` is offered right now. Graph commands need the graph; the
/// file list's Refresh gives F5 to the graph while it is shown; the graph
/// toggle needs its feature flag (`when: settingsStore.enableGitGraph`).
pub fn available(id: CommandId, ctx: Availability) -> bool {
    if ctx.picking && !runs_in_picker(id) {
        false
    } else if is_git_graph_scoped(id) {
        ctx.graph_active
    } else if matches!(
        id,
        CommandId::Refresh | CommandId::Undo | CommandId::Redo | CommandId::RedoAlt
    ) {
        // `when: !activePaneIsGraph()`: the graph has its own Undo.
        !ctx.graph_active
    } else if id == CommandId::GitShowGraph {
        ctx.git_graph_enabled
    } else if id == CommandId::ToggleTranslucency {
        ctx.translucency_available
    } else if id == CommandId::SetListColumns {
        // `when: !settingsStore.folderPeek`.
        !ctx.folder_peek
    } else if matches!(
        id,
        CommandId::ToggleTerminal | CommandId::InsertPathsIntoTerminal
    ) {
        // `when: settingsStore.enableTerminal`. "Terminal Here" stays: with
        // the panel off the WebView opens the external terminal app.
        ctx.terminal_enabled
    } else if id == CommandId::FocusAddressBar {
        !ctx.address_bar_hidden
    } else if id == CommandId::GoBack {
        ctx.can_go_back
    } else if id == CommandId::GoForward {
        ctx.can_go_forward
    } else if id == CommandId::GoUp {
        ctx.can_go_up
    } else if matches!(
        id,
        CommandId::Rename
            | CommandId::Delete
            | CommandId::PermanentDelete
            | CommandId::OpenSelected
            | CommandId::Copy
            | CommandId::Cut
    ) {
        ctx.has_selection
    } else if id == CommandId::ClearSelection {
        // `canEscapePeek`: Escape also closes the peek the cursor is in.
        ctx.has_selection || ctx.peek_escape
    } else if matches!(id, CommandId::NextTab | CommandId::PrevTab) {
        ctx.several_tabs
    } else if id == CommandId::RestoreClosedTab {
        ctx.can_restore_tab
    } else if id == CommandId::OpenWorkspace {
        ctx.has_workspaces
    } else if id == CommandId::ClearRecentFiles {
        ctx.has_recent
    } else if matches!(
        id,
        CommandId::FocusNextPane
            | CommandId::FocusPaneLeft
            | CommandId::FocusPaneRight
            | CommandId::FocusPaneUp
            | CommandId::FocusPaneDown
            | CommandId::ClosePane
            | CommandId::CopyToOtherPane
            | CommandId::MoveToOtherPane
    ) {
        ctx.split
    } else if id == CommandId::PeekFolder {
        ctx.peek_target
    } else if id == CommandId::CollapseAllPeeks {
        ctx.peek_enabled
    } else if id == CommandId::CropImage {
        ctx.crop_target
    } else if id == CommandId::BookmarkCurrent {
        // `bookmarks.addCurrent`: only a folder that is not one yet.
        !ctx.bookmarked
    } else if id == CommandId::RemoveCurrentBookmark {
        ctx.bookmarked
    } else {
        true
    }
}

pub fn spec(id: CommandId) -> &'static CommandSpec {
    COMMANDS
        .iter()
        .find(|c| c.id == id)
        .expect("every CommandId has a spec")
}

/// "ctrl-shift-p" → "Ctrl+Shift+P"; chords join with a space ("Alt+M B").
pub fn display_shortcut(keystrokes: &str) -> String {
    keystrokes
        .split(' ')
        .map(|stroke| {
            // A trailing "-" is the minus key itself ("ctrl--").
            let (mods, key) = match stroke.strip_suffix("--") {
                Some(m) => (m, "-"),
                None if stroke == "-" => ("", "-"),
                None => stroke
                    .rsplit_once('-')
                    .map_or(("", stroke), |(m, k)| (m, k)),
            };
            let mut parts: Vec<String> = mods
                .split('-')
                .filter(|m| !m.is_empty())
                .map(|m| match m {
                    "ctrl" => "Ctrl".to_string(),
                    "shift" => "Shift".to_string(),
                    "alt" => "Alt".to_string(),
                    // `formatShortcut` (#239): Cmd on macOS, Super elsewhere.
                    "cmd" | "super" if cfg!(target_os = "macos") => "Cmd".to_string(),
                    "cmd" | "super" => "Super".to_string(),
                    other => other.to_string(),
                })
                .collect();
            // GPUI's shifted symbol ("?", "!") is the WebView's Shift +
            // `event.key` ("Shift+?") or digit ("Shift+1").
            match crate::domain::keybindings::webview_shifted_key(key) {
                Some(webview) => {
                    if !parts.iter().any(|p| p == "Shift") {
                        let at = parts
                            .iter()
                            .take_while(|p| *p == "Ctrl" || *p == "Alt")
                            .count();
                        parts.insert(at, "Shift".to_string());
                    }
                    parts.push(webview.to_string());
                }
                None => parts.push(display_key(key)),
            }
            parts.join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A shortcut as the WebView *shows* it (`formatShortcut`'s
/// `DISPLAY_NAMES`): arrows as glyphs, "Esc" and "Del". The cheatsheet,
/// the context menu and the palette print this; [`display_shortcut`] stays
/// the persisted spelling ("Ctrl+Alt+Left", "Shift+Delete").
pub fn shortcut_label(keystrokes: &str) -> String {
    display_shortcut(keystrokes)
        .split(' ')
        .map(|stroke| {
            let (mods, key) = match stroke.rsplit_once('+') {
                // "Ctrl++" is the plus key itself.
                Some((m, "")) => (Some(m.strip_suffix('+').unwrap_or(m)), "+"),
                Some((m, k)) => (Some(m), k),
                None => (None, stroke),
            };
            let shown = match key {
                "Left" => "\u{2190}",
                "Right" => "\u{2192}",
                "Up" => "\u{2191}",
                "Down" => "\u{2193}",
                "Escape" => "Esc",
                "Delete" => "Del",
                k => k,
            };
            match mods {
                Some(m) => format!("{m}+{shown}"),
                None => shown.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn display_key(key: &str) -> String {
    match key {
        "left" => "Left".into(),
        "right" => "Right".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "enter" => "Enter".into(),
        "escape" => "Escape".into(),
        "delete" => "Delete".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "backspace" => "Backspace".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "insert" => "Insert".into(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].chars().all(|c| c.is_ascii_digit()) => {
            k.to_uppercase()
        }
        // The keypad's operators read as their characters.
        k => crate::domain::keybindings::KEYPAD
            .iter()
            .find(|(n, _)| *n == k)
            .map_or_else(|| k.to_uppercase(), |(_, c)| c.to_string()),
    }
}

fn subsequence_len(query: &str, text: &str) -> usize {
    let q: Vec<char> = query.chars().collect();
    let mut qi = 0;
    for ch in text.chars() {
        if qi < q.len() && ch == q[qi] {
            qi += 1;
        }
    }
    qi
}

/// `scoreCommand`: 0 means filtered out. All inputs must be lowercased.
pub fn score_command(
    label: &str,
    category: &str,
    shortcut: &str,
    keywords: &[&str],
    query: &str,
    frecency: f64,
) -> u32 {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.is_empty() {
        return 0;
    }
    let mut score = 0u32;
    if label.contains(query) {
        score += 100;
        if label.starts_with(query) {
            score += 50;
        }
    }
    if category.contains(query) {
        score += 30;
    }
    if shortcut.contains(query) {
        score += 40;
    }
    if keywords.iter().any(|k| k.contains(query)) {
        score += 25;
    }
    for token in tokens {
        let len = token.chars().count();
        if subsequence_len(token, label) == len {
            score += 5 * len as u32;
        } else if category.contains(token) || shortcut.contains(token) {
            score += 10;
        } else if keywords.contains(&token) {
            score += 8;
        } else {
            return 0;
        }
    }
    score + crate::domain::frecency::command_points(frecency)
}

/// Palette results for `query` over the default shortcuts and no command
/// history, best first. An empty query lists every command in registry
/// order.
pub fn search(query: &str, available: impl Fn(CommandId) -> bool) -> Vec<CommandId> {
    search_all(
        query,
        available,
        |id| spec(id).shortcut.map(str::to_string),
        &[],
    )
    .into_iter()
    .filter_map(|hit| match hit {
        Hit::Command(id) => Some(id),
        Hit::Extra(_) => None,
    })
    .collect()
}

/// A palette row: a registry command or the `n`th extra (dynamic) entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Command(CommandId),
    Extra(usize),
}

/// Registry commands and dynamic entries (the commit graph's Git targets,
/// #520) ranked together by the same score; extras sort after registry
/// commands on ties and list after them for an empty query. Extras are
/// labels in the General category with no shortcut. `shortcut` gives each
/// command's effective binding (GPUI spelling), which the query also matches.
pub fn search_all(
    query: &str,
    available: impl Fn(CommandId) -> bool,
    shortcut: impl Fn(CommandId) -> Option<String>,
    extras: &[String],
) -> Vec<Hit> {
    search_scored(query, available, shortcut, extras, |_| None)
        .into_iter()
        .map(|(hit, _)| hit)
        .collect()
}

/// A palette row's score as Quick Open's debug toggle shows it
/// (`CommandPalette.svelte` `filteredScored`, `:52-86`): the total, its
/// fuzzy part and its frecency part. An empty query scores a row its
/// frecency alone (`Math.round(frecency * 100)` as both total and
/// frecency); a query adds `commandFrecencyPoints` to the match's score.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Score {
    pub total: u32,
    pub fuzzy: u32,
    pub frecency: u32,
}

impl Score {
    /// `.debug-breakdown` (`:212-222`): the total, then `fuzzy:` and
    /// `frec:` when non-zero.
    pub fn debug_lines(self) -> Vec<String> {
        let mut out = vec![self.total.to_string()];
        if self.fuzzy > 0 {
            out.push(format!("fuzzy:{}", self.fuzzy));
        }
        if self.frecency > 0 {
            out.push(format!("frec:{}", self.frecency));
        }
        out
    }
}

/// [`search_all`] with each row's [`Score`], ranked with each row's
/// standing in the command history (`frecency`; `None` for a row never
/// run, or one that keeps no history, as the Git targets).
///
/// - An empty query (`CommandPalette.svelte:55-62`) lists the rows with a
///   positive frecency first (`getCommandsByFrecency`): best first, equal
///   scores in history order, as its stable sort of `frecencyData` leaves
///   them. The rest follow in registry order, extras last.
/// - A query (`:65-85`) scores each row by `scoreCommand` with its
///   frecency bonus; ties keep registry order.
pub fn search_scored(
    query: &str,
    available: impl Fn(CommandId) -> bool,
    shortcut: impl Fn(CommandId) -> Option<String>,
    extras: &[String],
    frecency: impl Fn(Hit) -> Option<crate::domain::frecency::Standing>,
) -> Vec<(Hit, Score)> {
    use crate::domain::frecency::{command_points, empty_query_points};
    // `query.toLowerCase()`, untrimmed: a space is part of the label
    // substring and prefix test (`scoreCommand`), so "rename " scores as
    // the WebView scores it (PQO-R5); only the tokens ignore spaces.
    let q = query.to_lowercase();
    let candidates: Vec<(Hit, String, &str, String, &[&str])> = COMMANDS
        .iter()
        .filter(|c| listed_in_palette(c.id) && available(c.id))
        .map(|c| {
            let shortcut = shortcut(c.id)
                .map(|k| display_shortcut(&k))
                .unwrap_or_default()
                .to_lowercase();
            (
                Hit::Command(c.id),
                c.label.to_lowercase(),
                c.category.label(),
                shortcut,
                c.keywords,
            )
        })
        .chain(extras.iter().enumerate().map(|(i, label)| {
            (
                Hit::Extra(i),
                label.to_lowercase(),
                Category::General.label(),
                String::new(),
                &[][..],
            )
        }))
        .collect();
    if q.trim().is_empty() {
        let (mut ranked, mut rest) = (Vec::new(), Vec::new());
        for (hit, ..) in candidates {
            match frecency(hit) {
                Some(st) if st.score > 0.0 => ranked.push((hit, st.score, st.place)),
                _ => rest.push((hit, 0.0, 0)),
            }
        }
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.2.cmp(&b.2)));
        ranked.append(&mut rest);
        return ranked
            .into_iter()
            .map(|(hit, f, _)| {
                let points = empty_query_points(f);
                (
                    hit,
                    Score {
                        total: points,
                        fuzzy: 0,
                        frecency: points,
                    },
                )
            })
            .collect();
    }
    let mut scored: Vec<(u32, usize, Hit, u32)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(order, (hit, label, category, shortcut, keywords))| {
            let f = frecency(hit).map_or(0.0, |st| st.score);
            let s = score_command(&label, &category.to_lowercase(), &shortcut, keywords, &q, f);
            (s > 0).then_some((s, order, hit, command_points(f)))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored
        .into_iter()
        .map(|(total, _, hit, frecency)| {
            // `fuzzyPts = total - frecencyPts`.
            let score = Score {
                total,
                fuzzy: total - frecency,
                frecency,
            };
            (hit, score)
        })
        .collect()
}

/// A palette toggle's state, for its ON/OFF badge (`Command.toggleState`,
/// `CommandPalette.svelte:208-211`): every generated setting toggle
/// (`settings-toggles.ts` `generateToggleCommands`, here
/// [`SETTING_TOGGLES`] plus the two the window handles itself), Toggle
/// Floating Islands Layout (the layout is Floating Islands) and Dock
/// Preview Pane Auto (`view-commands.ts:310`, `:376`). `None` for a
/// command without a badge.
pub fn toggle_state(id: CommandId, settings: &crate::domain::settings::Settings) -> Option<bool> {
    use crate::domain::settings::SettingValue;
    match id {
        CommandId::TogglePreviewPane => Some(settings.show_preview_pane),
        CommandId::ToggleScmTreeView => Some(settings.scm_tree_view),
        CommandId::ToggleFloatingIslands => {
            Some(settings.layout_theme == crate::domain::layout::FLOATING_ISLANDS_ID)
        }
        CommandId::PreviewPanePositionAuto => Some(settings.preview_pane_position == "auto"),
        _ => setting_toggle(id).map(|key| matches!(settings.get(key), SettingValue::Bool(true))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A:032 (#87): every switch in Settings has a palette command that
    /// flips it. The exceptions are the WebView's own: the nav-bar buttons,
    /// the Experimental feature flags and Pre-warm New Windows have no
    /// palette toggle there either.
    #[test]
    fn every_settings_switch_has_a_palette_toggle() {
        use crate::domain::settings::{Control, SettingKey as K, ROWS};
        let exempt = [
            K::NavBack,
            K::NavForward,
            K::NavUp,
            K::NavRefresh,
            K::EnableTerminal,
            K::EnableGitGraph,
            K::WarmWindow,
        ];
        for row in ROWS.iter().filter(|r| r.control == Control::Toggle) {
            if exempt.contains(&row.key) {
                continue;
            }
            let commands: Vec<CommandId> = SETTING_TOGGLES
                .iter()
                .filter(|(_, k)| *k == row.key)
                .map(|(c, _)| *c)
                .collect();
            assert_eq!(
                commands.len(),
                1,
                "{:?} ({}): {commands:?}",
                row.key,
                row.label
            );
            assert!(
                spec(commands[0]).label.starts_with("Toggle")
                    || spec(commands[0]).label.contains("Toggle")
            );
        }
        for (id, key) in SETTING_TOGGLES {
            assert_eq!(setting_toggle(*id), Some(*key));
            assert_eq!(
                crate::domain::settings::row(*key).control,
                Control::Toggle,
                "{id:?} flips a switch"
            );
        }
        assert_eq!(setting_toggle(CommandId::QuickOpen), None);
    }

    #[test]
    fn a_generated_setting_toggle_loses_palette_ties_to_hand_written_commands() {
        // "toggle theme" is a subsequence of "Miller Columns: Toggle Hide
        // Empty Folders" too; the WebView lists generated toggles last.
        assert_eq!(search("toggle theme", |_| true)[0], CommandId::ToggleTheme);
        // "Toggle Terminal Follows Explorer" scores the same as "Toggle
        // Terminal" (both contain and start with the query): the parity
        // harness's terminal scene ran the setting toggle instead.
        assert_eq!(
            search("Toggle Terminal", |_| true)[0],
            CommandId::ToggleTerminal
        );
        assert_eq!(
            search("toggle terminal", |_| true)[1],
            CommandId::ToggleTerminalFollowsExplorer
        );
    }

    #[test]
    fn every_id_has_exactly_one_spec_and_unique_keys() {
        let mut keys: Vec<&str> = COMMANDS.iter().map(|c| c.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), COMMANDS.len());
        for c in COMMANDS {
            assert_eq!(spec(c.id).key, c.key);
        }
    }

    #[test]
    fn no_two_commands_share_a_default_chord_within_a_key_scope() {
        let mut chords: Vec<(bool, &str)> = COMMANDS
            .iter()
            .filter_map(|c| c.shortcut.map(|s| (is_git_graph_scoped(c.id), s)))
            .chain(
                ALT_SHORTCUTS
                    .iter()
                    .map(|(id, s)| (is_git_graph_scoped(*id), *s)),
            )
            .collect();
        let total = chords.len();
        chords.sort_unstable();
        chords.dedup();
        assert_eq!(chords.len(), total);
    }

    #[test]
    fn graph_commands_are_offered_only_with_the_graph_and_take_over_f5() {
        let plain = Availability {
            git_graph_enabled: true,
            ..Availability::default()
        };
        let graph = Availability {
            graph_active: true,
            ..plain
        };
        assert!(!available(CommandId::GitGraphRefresh, plain));
        assert!(available(CommandId::GitGraphRefresh, graph));
        assert!(available(CommandId::Refresh, plain));
        assert!(!available(CommandId::Refresh, graph));
        assert!(available(CommandId::GitShowGraph, plain));
        assert!(
            !available(CommandId::GitShowGraph, Availability::default()),
            "the graph toggle needs its feature flag"
        );
        assert_eq!(spec(CommandId::GitGraphRefresh).shortcut, Some("f5"));
        assert_eq!(spec(CommandId::GitShowGraph).shortcut, Some("ctrl-alt-g"));
    }

    #[test]
    fn the_address_bar_command_needs_a_visible_address_bar() {
        assert!(available(
            CommandId::FocusAddressBar,
            Availability::default()
        ));
        let hidden = Availability {
            address_bar_hidden: true,
            ..Availability::default()
        };
        assert!(!available(CommandId::FocusAddressBar, hidden));
        assert!(available(CommandId::QuickOpen, hidden));
    }

    #[test]
    fn commands_that_cannot_run_are_not_offered() {
        let fresh = Availability::default();
        for id in [
            CommandId::GoBack,
            CommandId::GoForward,
            CommandId::GoUp,
            CommandId::Rename,
            CommandId::Delete,
            CommandId::Copy,
            CommandId::ClearSelection,
            CommandId::NextTab,
            CommandId::RestoreClosedTab,
            CommandId::FocusNextPane,
            CommandId::CopyToOtherPane,
        ] {
            assert!(!available(id, fresh), "{id:?} with nothing to act on");
        }
        let able = Availability {
            can_go_back: true,
            can_go_forward: true,
            can_go_up: true,
            has_selection: true,
            several_tabs: true,
            can_restore_tab: true,
            split: true,
            ..fresh
        };
        for id in [
            CommandId::GoBack,
            CommandId::GoForward,
            CommandId::GoUp,
            CommandId::Rename,
            CommandId::Delete,
            CommandId::Copy,
            CommandId::ClearSelection,
            CommandId::NextTab,
            CommandId::RestoreClosedTab,
            CommandId::FocusNextPane,
            CommandId::CopyToOtherPane,
        ] {
            assert!(available(id, able), "{id:?}");
        }
        // Always offered.
        for id in [CommandId::NewFolder, CommandId::QuickOpen, CommandId::Paste] {
            assert!(available(id, fresh), "{id:?}");
        }
        // Escape closing the peek the cursor is in counts as clearing; a
        // cursor on a folder that could be peeked does not.
        let inside = Availability {
            peek_escape: true,
            ..fresh
        };
        assert!(available(CommandId::ClearSelection, inside));
        let peekable = Availability {
            peek_target: true,
            ..fresh
        };
        assert!(!available(CommandId::ClearSelection, peekable));
    }

    /// `view.setListColumns` `when: !settingsStore.folderPeek`; the tile
    /// size picker is always offered.
    #[test]
    fn the_bookmark_commands_follow_whether_the_folder_is_one() {
        let plain = Availability::default();
        let marked = Availability {
            bookmarked: true,
            ..plain
        };
        assert!(available(CommandId::BookmarkCurrent, plain));
        assert!(!available(CommandId::RemoveCurrentBookmark, plain));
        assert!(!available(CommandId::BookmarkCurrent, marked));
        assert!(available(CommandId::RemoveCurrentBookmark, marked));
    }

    #[test]
    fn the_list_column_count_is_offered_only_without_folder_peek() {
        let classic = Availability::default();
        let peek = Availability {
            folder_peek: true,
            ..classic
        };
        assert!(available(CommandId::SetListColumns, classic));
        assert!(!available(CommandId::SetListColumns, peek));
        assert!(available(CommandId::SetTileSize, peek));
        assert!(available(CommandId::SetTileSize, classic));
    }

    #[test]
    fn extras_rank_with_registry_commands() {
        let extras = vec![
            "Git: Checkout Branch feature".to_string(),
            "Git: Merge Branch feature".to_string(),
        ];
        let none = |_| None;
        let hits = search_all("checkout feature", |_| true, none, &extras);
        assert_eq!(hits.first(), Some(&Hit::Extra(0)));
        let hits = search_all("git:", |_| true, none, &extras);
        assert!(hits.contains(&Hit::Command(CommandId::GitShowGraph)));
        assert!(hits.contains(&Hit::Extra(1)));
        // Unavailable registry commands never show; extras always list.
        let hits = search_all("", |id| id != CommandId::Paste, none, &extras);
        assert!(!hits.contains(&Hit::Command(CommandId::Paste)));
        assert_eq!(hits.last(), Some(&Hit::Extra(1)));
        assert!(search_all("zzzz", |_| true, none, &extras).is_empty());
    }

    /// `filteredScored` (`CommandPalette.svelte:52-86`): an empty query
    /// scores 0 and shows only "0"; a query's score is all fuzzy, shown as
    /// the total then `fuzzy:`; a frecency part shows as `frec:`.
    #[test]
    fn palette_scores_read_as_the_webviews_debug_breakdown() {
        let none = |_| None;
        let empty = search_scored("", |_| true, none, &[], |_| None);
        assert!(empty.iter().all(|(_, s)| *s == Score::default()));
        assert_eq!(Score::default().debug_lines(), ["0"]);
        let hits = search_scored("rename", |_| true, none, &[], |_| None);
        let (_, top) = hits.first().copied().expect("a match");
        assert!(top.total > 0 && top.fuzzy == top.total && top.frecency == 0);
        assert_eq!(
            top.debug_lines(),
            [top.total.to_string(), format!("fuzzy:{}", top.total)]
        );
        let both = Score {
            total: 130,
            fuzzy: 100,
            frecency: 30,
        };
        assert_eq!(both.debug_lines(), ["130", "fuzzy:100", "frec:30"]);
    }

    /// PQO-R5: the WebView scores `query.toLowerCase()` untrimmed. A space
    /// at either end drops the label substring and prefix bonuses (+100,
    /// +150 together) while the tokens ignore it, so "rename " ranks as it
    /// does there; a query of spaces lists as an empty one.
    #[test]
    fn a_space_at_the_querys_end_scores_as_the_webview_scores_it() {
        let none = |_| None;
        let total = |q: &str| {
            search_scored(q, |_| true, none, &[], |_| None)
                .into_iter()
                .find(|(hit, _)| *hit == Hit::Command(CommandId::Rename))
                .map(|(_, s)| s.total)
        };
        let plain = total("rename").expect("Rename matches");
        assert_eq!(total("rename "), Some(plain - 150));
        assert_eq!(total(" rename"), Some(plain - 150));
        assert_eq!(total("ren ame"), total("ren ame "));
        let spaces = search_scored("   ", |_| true, none, &[], |_| None);
        assert_eq!(spaces, search_scored("", |_| true, none, &[], |_| None));
    }

    /// PQO-R1, `CommandPalette.svelte:52-86`: an empty query lists the
    /// commands with history first, best first, each scored
    /// `Math.round(frecency * 100)` (`frec:` too), then the rest in
    /// registry order with 0; a query adds `commandFrecencyPoints` (capped
    /// at 30) to the match, which shows as `frec:` beside `fuzzy:`.
    #[test]
    fn command_frecency_orders_the_empty_palette_and_adds_to_a_query() {
        use crate::domain::frecency::Standing;
        use CommandId::*;
        let none = |_| None;
        let frecency = |hit: Hit| {
            let (score, place) = match hit {
                Hit::Command(ZoomReset) => (1.5, 0),
                Hit::Command(Rename) => (0.5, 1),
                Hit::Command(ZoomOut) => (4.0, 2),
                _ => return None,
            };
            Some(Standing { score, place })
        };
        let empty = search_scored("", |_| true, none, &[String::from("Git: x")], frecency);
        let head: Vec<(Hit, Score)> = empty.iter().take(3).copied().collect();
        let s = |total| Score {
            total,
            fuzzy: 0,
            frecency: total,
        };
        assert_eq!(
            head,
            [
                (Hit::Command(ZoomOut), s(400)),
                (Hit::Command(ZoomReset), s(150)),
                (Hit::Command(Rename), s(50)),
            ]
        );
        assert_eq!(s(150).debug_lines(), ["150", "frec:150"]);
        // The rest keep registry order; the extra stays last.
        let rest: Vec<Hit> = empty[3..].iter().map(|(h, _)| *h).collect();
        let registry: Vec<Hit> = COMMANDS
            .iter()
            .filter(|c| listed_in_palette(c.id))
            .map(|c| Hit::Command(c.id))
            .filter(|h| !matches!(h, Hit::Command(ZoomOut | ZoomReset | Rename)))
            .chain([Hit::Extra(0)])
            .collect();
        assert_eq!(rest, registry);
        assert!(empty[3..].iter().all(|(_, sc)| *sc == Score::default()));
        // "zoom": In and Out tie at 170 without history; Out's 4.0 adds the
        // capped 30, Reset's 1.5 adds 15 (120 + 15).
        let zoom = search_scored("zoom", |_| true, none, &[], frecency);
        assert_eq!(
            zoom,
            [
                (
                    Hit::Command(ZoomOut),
                    Score {
                        total: 200,
                        fuzzy: 170,
                        frecency: 30
                    }
                ),
                (
                    Hit::Command(ZoomIn),
                    Score {
                        total: 170,
                        fuzzy: 170,
                        frecency: 0
                    }
                ),
                (
                    Hit::Command(ZoomReset),
                    Score {
                        total: 135,
                        fuzzy: 120,
                        frecency: 15
                    }
                ),
            ]
        );
        assert_eq!(zoom[0].1.debug_lines(), ["200", "fuzzy:170", "frec:30"]);
        // History never lists a command that does not match the query.
        assert!(search_scored("zzzz", |_| true, none, &[], frecency).is_empty());
        // Nor one that cannot run now.
        let empty = search_scored("", |id| id != ZoomOut, none, &[], frecency);
        assert_eq!(empty[0].0, Hit::Command(ZoomReset));
    }

    /// PICK2 review: equal scores keep the history's order, not the
    /// registry's (`getCommandsByFrecency` sorts `frecencyData` stably).
    /// The exact tie: the clock went back, so every access is in the
    /// future and scores 1 (`computeFrecencyScore`'s clamp).
    #[test]
    fn equal_frecency_keeps_the_history_order() {
        use crate::domain::frecency::{standing, track_command};
        use CommandId::*;
        let at = |id: CommandId| COMMANDS.iter().position(|c| c.id == id).unwrap();
        assert!(at(Rename) < at(ZoomIn), "registry: Rename first");
        let later = 1_700_000_000_000;
        // Zoom In was used first, then Rename, then the clock went back.
        let history = track_command(&[], spec(ZoomIn).key, later);
        let history = track_command(&history, spec(Rename).key, later + 1);
        let now = later - 3_600_000;
        let frecency = |hit: Hit| match hit {
            Hit::Command(id) => standing(&history, spec(id).key, now),
            Hit::Extra(_) => None,
        };
        let empty = search_scored("", |_| true, |_| None, &[], frecency);
        let head: Vec<Hit> = empty.iter().take(2).map(|(h, _)| *h).collect();
        assert_eq!(head, [Hit::Command(ZoomIn), Hit::Command(Rename)]);
        assert_eq!(empty[0].1.total, empty[1].1.total, "an exact tie");
    }

    /// PQO-R2, `CommandPalette.svelte:208-211`: commands with a
    /// `toggleState` badge ON or OFF from the setting they flip; others
    /// have none.
    #[test]
    fn toggles_report_their_settings_state_for_the_badge() {
        use crate::domain::settings::Settings;
        use CommandId::*;
        let mut s = Settings {
            show_hidden: true,
            show_sidebar: false,
            show_preview_pane: true,
            scm_tree_view: false,
            quick_open_debug: true,
            layout_theme: crate::domain::layout::FLOATING_ISLANDS_ID.into(),
            preview_pane_position: "auto".into(),
            ..Settings::default()
        };
        assert_eq!(toggle_state(ToggleHidden, &s), Some(true));
        assert_eq!(toggle_state(ToggleSidebar, &s), Some(false));
        assert_eq!(toggle_state(TogglePreviewPane, &s), Some(true));
        assert_eq!(toggle_state(ToggleScmTreeView, &s), Some(false));
        assert_eq!(toggle_state(ToggleQuickOpenDebug, &s), Some(true));
        assert_eq!(toggle_state(ToggleFloatingIslands, &s), Some(true));
        assert_eq!(toggle_state(PreviewPanePositionAuto, &s), Some(true));
        s.layout_theme = crate::domain::layout::DEFAULT_ID.into();
        s.preview_pane_position = "right".into();
        assert_eq!(toggle_state(ToggleFloatingIslands, &s), Some(false));
        assert_eq!(toggle_state(PreviewPanePositionAuto, &s), Some(false));
        // Generated setting toggles read their own setting.
        s.show_status_bar = false;
        s.show_git_status = true;
        s.confirm_delete = false;
        assert_eq!(toggle_state(ToggleStatusBar, &s), Some(false));
        assert_eq!(toggle_state(ToggleGitStatus, &s), Some(true));
        assert_eq!(toggle_state(ToggleConfirmDelete, &s), Some(false));
        // Plain commands and toggles of non-settings state do not.
        for id in [
            Rename,
            ZoomIn,
            ToggleTheme,
            ToggleTerminal,
            ToggleDualPane,
            CommandPalette,
        ] {
            assert_eq!(toggle_state(id, &s), None, "{id:?}");
        }
    }

    /// KEYS-R2: "Clear Recent Files" (`recent.clearHistory`) is offered
    /// only while the recent list has entries (`when: count > 0`).
    #[test]
    fn clear_recent_files_needs_recent_entries() {
        let id = CommandId::ClearRecentFiles;
        assert_eq!(spec(id).key, "recent.clearHistory");
        assert_eq!(spec(id).label, "Clear Recent Files");
        assert!(spec(id).shortcut.is_none());
        assert!(!available(id, Availability::default()));
        let with = Availability {
            has_recent: true,
            ..Availability::default()
        };
        assert!(available(id, with));
        assert_eq!(search("clear recent", |c| available(c, with))[0], id);
    }

    /// Orderings and totals worked out by hand from the WebView's
    /// `scoreCommand` (`domain/command-score.ts`, frecency 0, no shortcuts):
    /// label substring +100 and prefix +50, category +30, keyword +25, then
    /// per token 5 per character of a label subsequence, else 10 for a
    /// category or 8 for a keyword hit; ties keep registry order
    /// (`CommandPalette.svelte:66-85`).
    #[test]
    fn palette_scores_and_order_follow_the_webviews_score_command() {
        use CommandId::*;
        let none = |_| None;
        let ranked = |q: &str| -> Vec<(CommandId, u32)> {
            search_scored(q, |_| true, none, &[], |_| None)
                .into_iter()
                .map(|(hit, s)| match hit {
                    Hit::Command(id) => (id, s.total),
                    Hit::Extra(i) => panic!("extra {i}"),
                })
                .collect()
        };
        // "rename": 100 + 50 + 6 x 5.
        assert_eq!(ranked("rename"), [(Rename, 180)]);
        // "zoom": Zoom In/Out start with it (100 + 50 + 20); "Reset Zoom"
        // only contains it (100 + 20). In and Out tie: registry order.
        assert_eq!(
            ranked("zoom"),
            [(ZoomIn, 170), (ZoomOut, 170), (ZoomReset, 120)]
        );
        // "hidden": a substring of both labels, prefix of neither.
        assert_eq!(
            ranked("hidden"),
            [(ToggleHidden, 130), (ToggleManuallyHidden, 130)]
        );
        // "new f": two tokens; "Focus Pane Down" holds both as label
        // subsequences (n-e in "pane", w in "down"; f) but not the whole
        // query: 15 + 5.
        assert_eq!(
            ranked("new f"),
            [(NewFolder, 170), (NewFile, 170), (FocusPaneDown, 20)]
        );
        // "tab": "New Tab" contains it (100 + 15) and so does its keyword
        // "open tab" (+25); the other tab labels only contain it (115);
        // the rest hold t-a-b as a subsequence (15).
        let tab = ranked("tab");
        assert_eq!(
            tab[..6],
            [
                (NewTab, 140),
                (ToggleTabTitleGitRoot, 115),
                (CloseTab, 115),
                (RestoreClosedTab, 115),
                (NextTab, 115),
                (PrevTab, 115),
            ]
        );
        assert!(tab[6..].iter().all(|(_, s)| *s == 15), "{tab:?}");
    }

    /// `command-definitions.test.ts` "gives fresh installs VSCode's panel
    /// shortcuts (#2104)", in the WebView's persisted spelling.
    #[test]
    fn fresh_installs_get_vscodes_panel_shortcuts() {
        let default = |key: &str| {
            COMMANDS
                .iter()
                .find(|c| c.key == key)
                .and_then(|c| c.shortcut)
                .map(display_shortcut)
        };
        for (key, shortcut) in [
            ("view.toggleSidebar", "Ctrl+B"),
            ("general.openTerminal", "Ctrl+`"),
            ("view.toggleScmPanel", "Ctrl+Shift+G"),
            ("view.toggleMillerColumns", "Ctrl+Shift+E"),
            ("general.openKeybindings", "Ctrl+K Ctrl+S"),
            ("view.switchTheme", "Ctrl+K Ctrl+T"),
            ("recent.openRecent", "Ctrl+R"),
        ] {
            assert_eq!(default(key).as_deref(), Some(shortcut), "{key}");
        }
    }

    #[test]
    fn shortcut_display() {
        assert_eq!(display_shortcut("ctrl-shift-p"), "Ctrl+Shift+P");
        assert_eq!(display_shortcut("alt-m b"), "Alt+M B");
        assert_eq!(display_shortcut("ctrl--"), "Ctrl+-");
        assert_eq!(display_shortcut("f2"), "F2");
        assert_eq!(display_shortcut("space"), "Space");
        assert_eq!(display_shortcut("alt-shift-p"), "Alt+Shift+P");
        assert_eq!(display_shortcut("ctrl-alt-left"), "Ctrl+Alt+Left");
        // What the WebView shows (the parity report: "Delete" vs "Del"),
        // while the persisted spelling above stays.
        assert_eq!(shortcut_label("delete"), "Del");
        assert_eq!(shortcut_label("shift-delete"), "Shift+Del");
        assert_eq!(shortcut_label("escape"), "Esc");
        assert_eq!(shortcut_label("ctrl-alt-left"), "Ctrl+Alt+\u{2190}");
        assert_eq!(shortcut_label("alt-m down"), "Alt+M \u{2193}");
        assert_eq!(shortcut_label("ctrl-shift-p"), "Ctrl+Shift+P");
        assert_eq!(shortcut_label("ctrl--"), "Ctrl+-");
    }

    #[test]
    fn label_matches_outrank_keyword_matches() {
        let results = search("trash", |_| true);
        assert_eq!(results.first(), Some(&CommandId::OpenRecycleBin));
        assert!(
            results.contains(&CommandId::Delete),
            "keyword-only hit still listed"
        );
        let results = search("new fol", |_| true);
        assert_eq!(results.first(), Some(&CommandId::NewFolder));
    }

    #[test]
    fn unmatched_tokens_filter_out_and_availability_is_respected() {
        assert!(search("zzzz", |_| true).is_empty());
        assert!(!search("paste", |id| id != CommandId::Paste).contains(&CommandId::Paste));
        // Every command but the two the WebView hides (PX6-N1).
        assert_eq!(search("   ", |_| true).len(), COMMANDS.len() - 2);
    }

    /// PX6-N1: `hidden: true` (`general-commands.ts:472`, `:483`) keeps
    /// Quick Open and the palette out of the palette, for any query and
    /// whatever their history.
    #[test]
    fn the_palette_hides_quick_open_and_itself() {
        use crate::domain::frecency::Standing;
        let used = |_: Hit| {
            Some(Standing {
                score: 9.0,
                place: 0,
            })
        };
        for q in ["", "quick open", "command palette", "ctrl+p", "general"] {
            let hits: Vec<Hit> = search_scored(q, |_| true, |_| None, &[], used)
                .into_iter()
                .map(|(h, _)| h)
                .collect();
            for id in [CommandId::QuickOpen, CommandId::CommandPalette] {
                assert!(!hits.contains(&Hit::Command(id)), "{q:?} lists {id:?}");
            }
        }
        assert!(listed_in_palette(CommandId::Rename));
    }

    #[test]
    fn score_matches_the_webview_formula() {
        // label contains (100) + startsWith (50) + token subsequence 5*4
        assert_eq!(
            score_command("copy", "edit", "ctrl+c", &[], "copy", 0.0),
            170
        );
        assert_eq!(
            score_command("copy", "edit", "ctrl+c", &[], "copy", 9.0),
            200
        );
        assert_eq!(
            score_command("copy", "edit", "ctrl+c", &["duplicate"], "duplicate", 0.0),
            25 + 8
        );
    }

    #[test]
    fn a_picker_window_runs_only_the_keys_its_webview_window_binds() {
        let picking = Availability {
            picking: true,
            has_selection: true,
            can_go_up: true,
            ..Default::default()
        };
        for id in [
            CommandId::GoUp,
            CommandId::OpenSelected,
            CommandId::QuickOpen,
            CommandId::FilterCurrentDir,
            CommandId::FocusAddressBar,
        ] {
            assert!(available(id, picking), "{id:?} runs in a picker");
        }
        for id in [
            CommandId::Delete,
            CommandId::Rename,
            CommandId::NewFolder,
            CommandId::Paste,
            CommandId::NewTab,
            CommandId::NewWindow,
            CommandId::CommandPalette,
            CommandId::OpenSettings,
            CommandId::ToggleSidebar,
            CommandId::ToggleHidden,
            CommandId::SelectAll,
            CommandId::ViewTiles,
            CommandId::SortBySize,
            CommandId::Refresh,
            CommandId::GoHome,
        ] {
            assert!(!available(id, picking), "{id:?} does not run in a picker");
            assert!(
                available(
                    id,
                    Availability {
                        picking: false,
                        ..picking
                    }
                ),
                "{id:?} runs outside a picker"
            );
        }
        // Its own availability still applies inside the picker.
        assert!(!available(
            CommandId::GoUp,
            Availability {
                can_go_up: false,
                ..picking
            }
        ));
    }
}
