//! User settings: the persisted shape, its bounds, and the Settings dialog's
//! rows (`src/lib/state/settings.svelte.ts`, `domain/settings-rows.ts`,
//! `domain/settings-search.ts`, `domain/settings-numbers.ts`).
//!
//! Keys are the WebView's `settings.json` keys (camelCase), so both shells
//! read and write one file (`model/settings_file.rs`). Only settings with a
//! behaviour in this shell are modelled; every other key in the file is kept
//! untouched by the file layer.

use serde::{Deserialize, Serialize};

use crate::domain::details_columns::ColumnVisibility;
use crate::domain::miller;
use crate::domain::navigation::ViewMode;
use crate::domain::preview::{clamp_dock_size, DockMode, DockPosition};
use crate::domain::row_thumbnails::RowMetrics;
use crate::domain::sidebar_mode::SidebarMode;
use crate::domain::thumbnails::{ThumbnailSize, TileLayout};

/// `navBarButtons`: which navigation buttons the address bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavBarButtons {
    pub back: bool,
    pub forward: bool,
    pub up: bool,
    pub refresh: bool,
}

impl Default for NavBarButtons {
    fn default() -> Self {
        // Refresh is omitted by default (tauri-k4ec).
        Self {
            back: true,
            forward: true,
            up: true,
            refresh: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub show_hidden: bool,
    /// Reveal manually hidden entries, ghosted (`domain::manual_hidden`).
    pub show_manually_hidden: bool,
    pub confirm_delete: bool,
    /// Default view for new panes: `details`, `list` or `tiles`.
    pub view_mode: String,
    /// The plugin file view new panes choose, by its id (`defaultFileView`);
    /// empty for none.
    pub default_file_view: String,
    pub show_sidebar: bool,
    pub show_address_bar: bool,
    /// Panes are titled with their folder (#2402): always where the layout
    /// frames them, elsewhere while their address bar is hidden.
    pub show_folder_title: bool,
    /// A new tab opens on the home screen; off, on the folder it was opened
    /// from (#2488).
    pub new_tab_home: bool,
    /// The panes of a split without the focus are drawn faded. This shell
    /// only: the WebView always fades them (#2480).
    pub dim_unfocused_panes: bool,
    pub show_status_bar: bool,
    /// Minimise / maximise / close in the title row (off macOS). Off, a
    /// lone single-pane tab hides the whole row (`domain::titlebar`).
    pub show_window_controls: bool,
    /// macOS: tabs in the title bar with the traffic lights laid over it
    /// (`integratedTitleBar`, default off). A window keeps what it was
    /// built with ("requires restart").
    pub integrated_title_bar: bool,
    pub nav_bar_buttons: NavBarButtons,
    pub yazi_navigation: bool,
    /// Folder Peek (#1238): folders expand in place; List flows into
    /// columns. Off restores the classic views.
    pub folder_peek: bool,
    /// The native window material (#1757): macOS vibrancy, Windows acrylic
    /// or Mica. Read through `explorer_platform::translucency`, which also
    /// honours the pre-#1757 keys. Linux and Windows 10 have none.
    pub translucency: bool,
    /// How much of the window material translucent surfaces hide (20–100%,
    /// default 55, #1735).
    pub translucency_opacity: u32,
    /// Expand carets beside folders; off, a plain click toggles a peek.
    pub folder_peek_carets: bool,
    /// Date opened also reads the OS's own recent-files record (#1526).
    pub os_recent_sources: bool,
    /// Classic List column count (0 = auto, 1-6); only while Folder Peek is off.
    pub list_view_columns: usize,
    /// Classic List auto-column width.
    pub list_column_max_width: f32,
    /// The Tiles size tier: `small`, `medium`, `large` or `xlarge`
    /// ([`ThumbnailSize`]).
    pub thumbnail_size: String,
    /// Tiles show file names; off, tiles are icon-only (#2226).
    pub tile_names: bool,
    /// Details and List rows show 48px thumbnails in taller rows (#1465).
    pub row_thumbnails: bool,
    /// Percent, any finite 50..=200, fractions included (`zoomLevel`).
    #[serde(serialize_with = "whole_or_fraction")]
    pub zoom_level: f64,
    /// A WebView theme id (`light`, `dark`, `nord`, …) or `system`; see
    /// [`crate::domain::theme::theme_is_dark`].
    pub theme: String,
    /// Configured wallpaper image path (`backgroundImage`, read by Theme from
    /// Wallpaper).
    pub background_image: String,
    /// The layout theme (#1306, `domain::layout`): a built-in id
    /// (`default`, `floating-islands`, `terminal`, `bevel`) or a
    /// `<config>/layouts/*.css` file's name, `.css` included, as the
    /// WebView's (`domain::layout::user_layout_id`). A file written before layout
    /// themes has none: the field then reads empty (the field-level
    /// default, not [`Settings::default`]'s), so [`Settings::sanitize`]
    /// can migrate it from `floatingIslands`.
    #[serde(default)]
    pub layout_theme: String,
    /// The retired Floating Islands toggle, read only to migrate a file
    /// that has no `layoutTheme` (`legacyLayoutThemeId`).
    pub floating_islands: bool,
    /// Compact density on any layout (#1878).
    pub compact: bool,
    /// Premium Theme Effects (#437): the themes' premium variables; off,
    /// their `:not([data-premium="true"])` overrides apply.
    pub premium_theme: bool,
    /// This shell only (the WebView keeps its sidebar width elsewhere).
    pub sidebar_width: f32,
    /// [`SidebarMode`], and the narrow one used last, which the full style
    /// collapses to. This shell only.
    pub sidebar_style: String,
    pub sidebar_narrow_style: String,
    pub recent_items_count: usize,
    pub show_recycle_bin: bool,
    pub show_preview_pane: bool,
    /// Info rows under the preview (name, type, size, modified).
    pub show_preview_info: bool,
    /// `right`, `bottom`, `top` or `auto` ([`DockMode`]).
    pub preview_pane_position: String,
    /// Docked width at the right; 0 = default (280).
    pub preview_pane_width: f32,
    /// Docked height at the top or bottom; 0 = default (240).
    pub preview_pane_height: f32,
    /// Base font size for text, code and Markdown previews.
    pub preview_font_size: f32,
    /// Git status chips and tinted names in the file list (default off).
    pub show_git_status: bool,
    /// The SCM panel groups its rows by folder (`scmTreeView`, #283).
    pub scm_tree_view: bool,
    /// `showScmPanel`: whether a pane that never toggled its Source Control
    /// panel shows it (`getPaneScmVisible`, #434). The WebView has no
    /// Settings row for it; `view.toggleScmPanel` sets a per-pane choice.
    pub show_scm_panel: bool,
    /// A tab inside a repository reads "repo › folder" with the branch
    /// glyph (default on, #471).
    pub tab_title_git_root: bool,
    /// Which optional Details columns show.
    pub column_visibility: ColumnVisibility,
    /// Ancestor columns for panes without their own choice (0-3, #229).
    pub miller_layers: u8,
    /// The count "Toggle Miller Columns" turns on (1-3).
    pub miller_layers_preferred: u8,
    /// Miller columns leave out folders with no visible entries.
    pub miller_hide_empty: bool,
    /// This shell only: the Miller panel's width (the WebView keeps it in
    /// local storage).
    pub miller_width: f32,
    /// This shell only: the SCM panel's width (the WebView keeps it in
    /// local storage).
    pub scm_panel_width: f32,
    /// Feature flag: the commit graph and its palette command (default off,
    /// #1675).
    pub enable_git_graph: bool,
    /// In the git graph, F5 also fast-forwards local branches strictly behind
    /// their upstream (#432, #1590).
    pub f5_syncs_local_branches: bool,
    /// Quick Open shows each result's score breakdown (Alt+D).
    pub quick_open_debug: bool,
    /// Feature flag: the integrated terminal panel (default on).
    pub enable_terminal: bool,
    /// The terminal's height in px (96-800).
    pub terminal_panel_height: f32,
    /// Auto-cd the terminal when the active pane navigates (#149).
    pub terminal_follows_explorer: bool,
    /// Navigate the active pane when the shell changes directory (OSC 7).
    pub explorer_follows_terminal: bool,
    /// The external terminal Open in Terminal starts (`terminalApp`); empty
    /// lets the platform pick one.
    pub terminal_app: String,
    /// Terminal line-editing bindings by action id (`terminalShortcuts`,
    /// #375, `domain::terminal_keys::LINE_ACTIONS`): an empty binding
    /// disables an action, an absent one takes the platform default.
    /// Entries that are not strings are dropped, as
    /// `normalizeSettingsInput` drops them.
    #[serde(deserialize_with = "lenient_strings")]
    pub terminal_shortcuts: std::collections::BTreeMap<String, String>,
    /// The file icon pack (`iconTheme`): a pack id, or `default` to follow
    /// the colour theme's suggestion (`domain::file_icons::pack_for`).
    pub icon_theme: String,
    /// This shell only: the app's own icon
    /// ([`AppIcon`](crate::domain::app_icon::AppIcon) id).
    pub app_icon: String,
    /// Descend into a folder's only subfolder (`autoEnterSingleSubdir`).
    /// Not ported yet: the row stores it for the WebView.
    pub auto_enter_single_subdir: bool,
    /// Download updates in the background (`autoUpdate`, #1679); off, a new
    /// release is only announced.
    pub auto_update: bool,
    /// What a double click on a file does: `open` it, or `preview` it in the
    /// large preview. This shell only.
    pub double_click_file: String,
    /// How "New Pane" places a pane: `dwindle`, `right` or `down`
    /// (`defaultPaneLayout`, #228).
    pub default_pane_layout: String,
    /// Keep a pre-warmed hidden window (`warmWindow`). This shell has no
    /// web process to warm (README, Windowing): the row stores it for the
    /// WebView.
    pub warm_window: bool,
    /// Window background opacity in percent (`backgroundOpacity`, 0-100).
    /// Not drawn by this shell yet; the row stores it for the WebView.
    #[serde(serialize_with = "whole_or_fraction")]
    pub background_opacity: f64,
    /// Wallpaper blur in px (`backgroundBlur`, 0-20); the row stores it.
    #[serde(serialize_with = "whole_or_fraction")]
    pub background_blur: f64,
    /// The ffmpeg binary for media thumbnails (`ffmpegPath`, empty =
    /// auto-detect); the row stores it for the WebView.
    pub ffmpeg_path: String,
    /// Built-in plugins switched on or off, by id (`pluginsEnabled`, #142;
    /// `setPluginEnabled` records off as well as on). An id absent here
    /// takes the plugin's default; entries that are not booleans are
    /// dropped, as `normalizeSettingsInput` drops them.
    #[serde(deserialize_with = "lenient_flags")]
    pub plugins_enabled: std::collections::BTreeMap<String, bool>,
    /// Plugin Details columns hidden or shown, by column id
    /// (`pluginColumnVisibility`, #1523): an id absent here is shown.
    #[serde(deserialize_with = "lenient_flags")]
    pub plugin_column_visibility: std::collections::BTreeMap<String, bool>,
}

impl Default for Settings {
    /// `DEFAULT_SETTINGS` in `src/lib/state/settings.svelte.ts`.
    fn default() -> Self {
        Self {
            show_hidden: false,
            show_manually_hidden: false,
            translucency: false,
            translucency_opacity: crate::domain::vibrancy_opacity::TRANSLUCENCY_OPACITY_DEFAULT,
            confirm_delete: false,
            view_mode: "details".into(),
            default_file_view: String::new(),
            show_sidebar: true,
            show_address_bar: true,
            show_folder_title: true,
            new_tab_home: true,
            dim_unfocused_panes: false,
            show_status_bar: true,
            show_window_controls: true,
            integrated_title_bar: false,
            nav_bar_buttons: NavBarButtons::default(),
            yazi_navigation: true,
            folder_peek: true,
            folder_peek_carets: true,
            os_recent_sources: true,
            list_view_columns: 0,
            list_column_max_width: 250.0,
            thumbnail_size: ThumbnailSize::default().as_str().into(),
            tile_names: true,
            row_thumbnails: false,
            zoom_level: 100.0,
            theme: "light".into(),
            background_image: String::new(),
            layout_theme: crate::domain::layout::DEFAULT_ID.into(),
            floating_islands: false,
            compact: false,
            premium_theme: false,
            sidebar_width: 240.0,
            sidebar_style: SidebarMode::Full.as_str().into(),
            sidebar_narrow_style: SidebarMode::Icons.as_str().into(),
            recent_items_count: 6,
            show_recycle_bin: true,
            show_preview_pane: false,
            show_preview_info: true,
            preview_pane_position: "right".into(),
            preview_pane_width: 0.0,
            preview_pane_height: 0.0,
            preview_font_size: 12.0,
            show_git_status: false,
            scm_tree_view: false,
            show_scm_panel: false,
            tab_title_git_root: true,
            column_visibility: ColumnVisibility::default(),
            miller_layers: 0,
            miller_layers_preferred: 2,
            miller_hide_empty: false,
            miller_width: crate::domain::miller::WIDTH.default,
            scm_panel_width: crate::domain::inline_panels::SCM_WIDTH.default,
            enable_git_graph: false,
            f5_syncs_local_branches: false,
            quick_open_debug: false,
            enable_terminal: true,
            terminal_panel_height: TERMINAL_HEIGHT_DEFAULT,
            terminal_follows_explorer: true,
            explorer_follows_terminal: true,
            terminal_app: String::new(),
            terminal_shortcuts: Default::default(),
            icon_theme: "default".into(),
            app_icon: crate::domain::app_icon::AppIcon::default().id().into(),
            auto_enter_single_subdir: false,
            auto_update: true,
            double_click_file: "open".into(),
            default_pane_layout: "dwindle".into(),
            warm_window: true,
            background_opacity: 100.0,
            background_blur: 0.0,
            ffmpeg_path: String::new(),
            plugins_enabled: Default::default(),
            plugin_column_visibility: Default::default(),
        }
    }
}

/// `NUMERIC_SETTINGS` bounds (`domain/settings-numbers.ts`).
pub const ZOOM_RANGE: (i64, i64) = (50, 200);
pub const TRANSLUCENCY_OPACITY_RANGE: (i64, i64) = (20, 100);
/// `CURRENT_SETTINGS_VERSION` (`settings-migration.ts`): the highest
/// shipped settings migration. A file stamped lower is migrated by the
/// WebView when it loads it (v1 resets `tabTitleGitRoot`), so every file
/// this shell writes carries at least this stamp, with the migrated values.
pub const CURRENT_SETTINGS_VERSION: u64 = 3;

/// The settings migrations' stamp on a persisted object (`storedVersion`):
/// 0 when absent or unusable.
pub fn stored_version(file: &serde_json::Map<String, serde_json::Value>) -> u64 {
    file.get("settingsVersion")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.floor() as u64)
        .unwrap_or(0)
}

/// The WebView's `DEFAULT_SETTINGS` as persisted JSON: what its Reset All
/// writes over every one of these keys (`reset()` saves
/// `{ ...extras, ...DEFAULT_SETTINGS }`), whether this shell models the key
/// or not. Keys outside it (`sidebarWidth`, `millerWidth`, …) are kept.
pub fn webview_defaults() -> serde_json::Map<String, serde_json::Value> {
    let mut map = match serde_json::to_value(Settings::default()) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    for gpui_only in [
        "sidebarWidth",
        "sidebarStyle",
        "sidebarNarrowStyle",
        "millerWidth",
        "scmPanelWidth",
        "appIcon",
        "showFolderTitle",
        "newTabHome",
        "dimUnfocusedPanes",
        "doubleClickFile",
    ] {
        map.remove(gpui_only);
    }
    map.insert(
        "settingsVersion".into(),
        serde_json::Value::from(CURRENT_SETTINGS_VERSION),
    );
    map
}

/// What this shell's Reset All writes: the WebView's defaults and the
/// defaults of the preferences only this shell has. Panel sizes, which it
/// also keeps to itself, survive a reset as the WebView's do.
pub fn reset_defaults() -> serde_json::Map<String, serde_json::Value> {
    let mut map = webview_defaults();
    map.insert("appIcon".into(), Settings::default().app_icon.into());
    map.insert(
        "sidebarStyle".into(),
        Settings::default().sidebar_style.into(),
    );
    map.insert(
        "showFolderTitle".into(),
        Settings::default().show_folder_title.into(),
    );
    map.insert("newTabHome".into(), Settings::default().new_tab_home.into());
    map.insert(
        "dimUnfocusedPanes".into(),
        Settings::default().dim_unfocused_panes.into(),
    );
    map.insert(
        "doubleClickFile".into(),
        Settings::default().double_click_file.into(),
    );
    map
}

/// A persisted number's rule (`NumericSettingRule`, `settings-numbers.ts`).
#[derive(Debug, Clone, Copy)]
pub struct NumericRule {
    pub min: f64,
    pub max: f64,
    pub integer: bool,
    /// Zero stands for "the default size" and is valid outside the range.
    pub zero_is_default: bool,
}

const fn rule(min: f64, max: f64, integer: bool, zero_is_default: bool) -> NumericRule {
    NumericRule {
        min,
        max,
        integer,
        zero_is_default,
    }
}

/// `NUMERIC_SETTINGS`: the persisted numeric keys and their rules.
pub const NUMERIC_SETTINGS: [(&str, NumericRule); 14] = [
    ("zoomLevel", rule(50., 200., false, false)),
    ("backgroundOpacity", rule(0., 100., false, false)),
    ("backgroundBlur", rule(0., 20., false, false)),
    ("listViewColumns", rule(0., 6., true, false)),
    ("listColumnMaxWidth", rule(100., 600., false, false)),
    ("previewPaneWidth", rule(160., 600., false, true)),
    ("previewPaneHeight", rule(120., 600., false, true)),
    ("terminalPanelHeight", rule(96., 800., false, false)),
    ("recentItemsCount", rule(0., 20., true, false)),
    ("millerLayers", rule(0., 3., true, false)),
    ("millerLayersPreferred", rule(1., 3., true, false)),
    ("translucencyOpacity", rule(20., 100., true, false)),
    ("previewFontSize", rule(8., 28., false, false)),
    (
        "settingsVersion",
        rule(0., 9_007_199_254_740_991., true, false),
    ),
];

/// `isValidNumericSetting` for a persisted value: whether `value` may be
/// adopted for `key`. Keys without a numeric rule are not judged here.
/// Persisted numbers are validated strictly (an invalid one keeps its
/// default); interactive setters clamp instead.
pub fn persisted_number_ok(key: &str, value: &serde_json::Value) -> bool {
    let Some((_, rule)) = NUMERIC_SETTINGS.iter().find(|(k, _)| *k == key) else {
        return true;
    };
    let Some(n) = value.as_f64().filter(|n| n.is_finite()) else {
        return false;
    };
    (!rule.integer || n.fract() == 0.0)
        && ((rule.zero_is_default && n == 0.0) || (rule.min..=rule.max).contains(&n))
}

pub const RECENT_ITEMS_RANGE: (i64, i64) = (0, 20);

/// An object's boolean entries; anything else reads as empty.
fn lenient_flags<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<std::collections::BTreeMap<String, bool>, D::Error> {
    use serde::Deserialize as _;
    let value = serde_json::Value::deserialize(d)?;
    Ok(value
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)))
                .collect()
        })
        .unwrap_or_default())
}

impl Settings {
    /// `setTerminalShortcut` (#375, #404): `Some` binds `action` (trimmed;
    /// an empty binding is stored and disables it, masking a platform
    /// default), `None` removes the user's entry so the default applies.
    pub fn with_terminal_shortcut(&self, action: &str, binding: Option<&str>) -> Settings {
        let mut next = self.clone();
        match binding {
            Some(b) => {
                next.terminal_shortcuts
                    .insert(action.to_string(), b.trim().to_string());
            }
            None => {
                next.terminal_shortcuts.remove(action);
            }
        }
        next
    }
}

/// An object's string entries; anything else reads as empty.
fn lenient_strings<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<std::collections::BTreeMap<String, String>, D::Error> {
    use serde::Deserialize as _;
    let value = serde_json::Value::deserialize(d)?;
    Ok(value
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default())
}

/// `v` within `range`, or `fallback` when it is not a number.
fn finite_in(v: f64, range: (i64, i64), fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(range.0 as f64, range.1 as f64)
    } else {
        fallback
    }
}

/// A whole number as a JSON integer (`125`, as the WebView writes it), a
/// fraction as itself (`125.5`).
fn whole_or_fraction<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() <= i32::MAX as f64 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}
/// The Preview Font Size slider's range (`SettingsDialog.svelte`: 8-24; a
/// stored value up to 28 stays valid).
pub const PREVIEW_FONT_SLIDER: (i64, i64) = (8, 24);
pub const BACKGROUND_BLUR_RANGE: (i64, i64) = (0, 20);
/// The Recent header menu's counts (`recentItemsCountChoices`, #1661): the
/// presets, plus the current count when it is another valid one, so it can
/// show checked.
pub fn recent_count_choices(current: usize) -> Vec<usize> {
    let mut out = vec![3, 5, 10, 15, 20];
    if current > 0 && current <= RECENT_ITEMS_RANGE.1 as usize && !out.contains(&current) {
        out.push(current);
        out.sort_unstable();
    }
    out
}

/// `terminalPanelHeight`'s bounds and default.
pub const TERMINAL_HEIGHT_RANGE: (f32, f32) = (96.0, 800.0);
pub const TERMINAL_HEIGHT_DEFAULT: f32 = 240.0;

/// A terminal height within bounds, whole pixels; the default for junk.
pub fn clamp_terminal_height(h: f32) -> f32 {
    if h.is_finite() {
        h.round()
            .clamp(TERMINAL_HEIGHT_RANGE.0, TERMINAL_HEIGHT_RANGE.1)
    } else {
        TERMINAL_HEIGHT_DEFAULT
    }
}

impl Settings {
    pub fn view_mode(&self) -> ViewMode {
        match self.view_mode.as_str() {
            "list" => ViewMode::List,
            "tiles" => ViewMode::Tiles,
            "images" => ViewMode::Images,
            _ => ViewMode::Details,
        }
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.view_mode = mode.label().to_lowercase();
    }

    /// Zoom in or out by `delta` percent within 50..=200, from wherever it
    /// stands (`zoomIn`/`zoomOut`: a stored 125 steps to 135).
    pub fn zoom_by(&mut self, delta: f64) {
        self.zoom_level = (self.zoom_level + delta).clamp(ZOOM_RANGE.0 as f64, ZOOM_RANGE.1 as f64);
    }

    pub fn sanitize(&mut self) {
        // Unrounded, as `NUMERIC_SETTINGS` accepts and `+page.svelte` applies it.
        self.zoom_level = finite_in(self.zoom_level, ZOOM_RANGE, 100.0);
        self.translucency_opacity =
            crate::domain::vibrancy_opacity::clamp_opacity_u32(self.translucency_opacity);
        self.sidebar_width = self.sidebar_width.clamp(180.0, 400.0);
        self.set_sidebar_mode(self.sidebar_mode());
        self.recent_items_count = self.recent_items_count.min(RECENT_ITEMS_RANGE.1 as usize);
        self.list_view_columns = self.list_view_columns.min(6);
        self.miller_layers = miller::clamp_layers(self.miller_layers as i64);
        self.miller_layers_preferred = self.miller_layers_preferred.clamp(1, miller::MAX_LAYERS);
        self.miller_width = miller::WIDTH.clamp(self.miller_width);
        self.scm_panel_width = crate::domain::inline_panels::SCM_WIDTH.clamp(self.scm_panel_width);
        self.list_column_max_width = if self.list_column_max_width.is_finite() {
            self.list_column_max_width.clamp(100.0, 600.0)
        } else {
            250.0
        };
        self.view_mode = self.view_mode().label().to_lowercase();
        self.thumbnail_size = self.thumbnail_size().as_str().into();
        self.preview_pane_position = self.dock_mode().as_str().into();
        for (stored, position) in [
            (&mut self.preview_pane_width, DockPosition::Right),
            (&mut self.preview_pane_height, DockPosition::Bottom),
        ] {
            if !stored.is_finite() {
                *stored = 0.0;
            } else if *stored != 0.0 {
                *stored = clamp_dock_size(position, *stored);
            }
        }
        if !(8.0..=28.0).contains(&self.preview_font_size) {
            self.preview_font_size = 12.0;
        }
        self.terminal_panel_height = clamp_terminal_height(self.terminal_panel_height);
        self.background_opacity = finite_in(self.background_opacity, (0, 100), 100.0);
        self.background_blur = finite_in(self.background_blur, (0, BACKGROUND_BLUR_RANGE.1), 0.0);
        if !PANE_LAYOUT_OPTIONS
            .iter()
            .any(|(v, _)| *v == self.default_pane_layout)
        {
            self.default_pane_layout = "dwindle".into();
        }
        if !DOUBLE_CLICK_OPTIONS
            .iter()
            .any(|(v, _)| *v == self.double_click_file)
        {
            self.double_click_file = "open".into();
        }
        if self.theme.trim().is_empty() {
            self.theme = "light".into();
        }
        // A file from before layout themes (`legacyLayoutThemeId`), and the
        // retired Compact layout folded into the density (#1878).
        if self.layout_theme.trim().is_empty() {
            self.layout_theme = if self.floating_islands {
                crate::domain::layout::FLOATING_ISLANDS_ID
            } else {
                crate::domain::layout::DEFAULT_ID
            }
            .into();
        }
        if self.layout_theme == "compact" {
            self.layout_theme = crate::domain::layout::DEFAULT_ID.into();
            self.compact = true;
        }
        self.layout_theme = crate::domain::layout::current_id(&self.layout_theme).into();
        // `withLegacyLayoutMirror`: a built-in choice is mirrored into the
        // retired toggle, so a WebView from before layout themes reading
        // the shared file shows the same layout. A user layout leaves it.
        if crate::domain::layout::Base::ALL
            .iter()
            .any(|b| b.id() == self.layout_theme)
        {
            self.floating_islands = self.layout_theme == crate::domain::layout::FLOATING_ISLANDS_ID;
        }
    }

    /// `setMillerLayers` on Settings: a count above 0 also becomes the one
    /// "Toggle Miller Columns" restores.
    pub fn set_miller_layers(&mut self, n: i64) {
        self.miller_layers = miller::clamp_layers(n);
        self.prefer_miller_layers(self.miller_layers);
    }

    /// Makes a count above 0 the one "Toggle Miller Columns" restores.
    pub fn prefer_miller_layers(&mut self, n: u8) {
        if n > 0 {
            self.miller_layers_preferred = n;
        }
    }

    pub fn sidebar_mode(&self) -> SidebarMode {
        SidebarMode::parse(&self.sidebar_style)
    }

    /// The narrow style the full one collapses to.
    pub fn narrow_sidebar_mode(&self) -> SidebarMode {
        match SidebarMode::parse(&self.sidebar_narrow_style) {
            SidebarMode::Full => SidebarMode::Icons,
            narrow => narrow,
        }
    }

    pub fn set_sidebar_mode(&mut self, mode: SidebarMode) {
        self.sidebar_style = mode.as_str().into();
        let narrow = match mode {
            SidebarMode::Full => self.narrow_sidebar_mode(),
            narrow => narrow,
        };
        self.sidebar_narrow_style = narrow.as_str().into();
    }

    pub fn thumbnail_size(&self) -> ThumbnailSize {
        ThumbnailSize::parse(&self.thumbnail_size).unwrap_or_default()
    }

    /// The Tiles geometry these settings lay out with.
    pub fn tile_layout(&self) -> TileLayout {
        self.tile_layout_at(self.thumbnail_size())
    }

    /// The Tiles geometry at `size` (a folder's own Icon Size), with these
    /// settings' density.
    pub fn tile_layout_at(&self, size: ThumbnailSize) -> TileLayout {
        crate::domain::thumbnails::tile_layout_with(size, self.compact, self.tile_names)
    }

    /// The Details and List row geometry these settings lay out with.
    pub fn row_metrics(&self) -> RowMetrics {
        self.row_metrics_for(crate::domain::row_thumbnails::DETAILS_ROW)
    }

    /// Row geometry for the active layout's `--layout-row-height`.
    pub fn row_metrics_for(&self, row_height: f32) -> RowMetrics {
        RowMetrics::for_layout(self.row_thumbnails, row_height, self.compact)
    }

    pub fn dock_mode(&self) -> DockMode {
        DockMode::parse(&self.preview_pane_position)
    }

    /// The value the Settings dialog shows for `key`.
    pub fn get(&self, key: SettingKey) -> SettingValue {
        key.get(self)
    }

    /// A copy with the boolean `key` flipped (a palette toggle, A:032); a
    /// key that is not a switch changes nothing.
    pub fn toggled(&self, key: SettingKey) -> Settings {
        match self.get(key) {
            SettingValue::Bool(on) => self.with(key, SettingValue::Bool(!on)),
            _ => self.clone(),
        }
    }

    /// A copy with `key` set to `value`, clamped to the row's bounds. A value
    /// of the wrong kind, or a choice the row does not offer, changes nothing.
    pub fn with(&self, key: SettingKey, value: SettingValue) -> Settings {
        let mut next = self.clone();
        match (row(key).control, value) {
            (Control::Toggle, SettingValue::Bool(b)) => key.set_bool(&mut next, b),
            (Control::Select(options), SettingValue::Choice(c))
                if options.iter().any(|(v, _)| *v == c) =>
            {
                key.set_str(&mut next, c);
            }
            (Control::AppIcon, SettingValue::Choice(c))
                if crate::domain::app_icon::AppIcon::from_id(&c).is_some() =>
            {
                next.app_icon = c;
            }
            (Control::ThemeSelect, SettingValue::Choice(c)) if !c.trim().is_empty() => {
                next.theme = c;
            }
            (Control::TerminalSelect, SettingValue::Choice(c)) => {
                next.terminal_app = c.trim().to_string();
            }
            (Control::Slider { min, max, step }, SettingValue::Number(n)) if n.is_finite() => {
                let (min, step) = (min as f64, step as f64);
                let n = ((n.clamp(min, max as f64) - min) / step).round() * step + min;
                key.set_num(&mut next, n);
            }
            (Control::Text { .. }, SettingValue::Text(t)) => {
                let t = t.trim().to_string();
                if key == SettingKey::BackgroundImage && t.is_empty() {
                    next.background_blur = 0.0;
                }
                key.set_str(&mut next, t);
            }
            (Control::Number { min, max, .. }, SettingValue::Number(n)) if n.is_finite() => {
                key.set_num(&mut next, n.clamp(min as f64, max as f64));
            }
            _ => {}
        }
        next
    }
}

macro_rules! define_setting_keys {
    (
        bools: [$( $bk:ident ($bid:literal) => $($bf:ident).+ ),* $(,)?],
        choices: [$( $ck:ident ($cid:literal) => $cf:ident ),* $(,)?],
        texts: [$( $tk:ident ($tid:literal) => $tf:ident ),* $(,)?],
        nums: [$( $nk:ident ($nid:literal) => $get_n:expr, $set_n:expr ),* $(,)?],
        virtuals: [$( $vk:ident ($vid:literal) ),* $(,)?]
    ) => {
        /// One editable setting with a behaviour in this shell.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum SettingKey {
            $($bk,)*
            $($ck,)*
            $($tk,)*
            $($nk,)*
            $($vk,)*
        }

        impl SettingKey {
            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$bk => $bid,)*
                    $(Self::$ck => $cid,)*
                    $(Self::$tk => $tid,)*
                    $(Self::$nk => $nid,)*
                    $(Self::$vk => $vid,)*
                }
            }

            fn get(self, s: &Settings) -> SettingValue {
                match self {
                    $(Self::$bk => SettingValue::Bool(s.$($bf).+),)*
                    $(Self::$ck => SettingValue::Choice(s.$cf.clone()),)*
                    $(Self::$tk => SettingValue::Text(s.$tf.clone()),)*
                    $(Self::$nk => SettingValue::Number(($get_n)(s)),)*
                    $(Self::$vk => SettingValue::Text(String::new()),)*
                }
            }

            fn set_bool(self, s: &mut Settings, v: bool) {
                match self {
                    $(Self::$bk => s.$($bf).+ = v,)*
                    _ => {}
                }
            }

            fn set_str(self, s: &mut Settings, v: String) {
                match self {
                    $(Self::$ck => s.$cf = v,)*
                    $(Self::$tk => s.$tf = v,)*
                    _ => {}
                }
            }

            fn set_num(self, s: &mut Settings, v: f64) {
                match self {
                    $(Self::$nk => ($set_n)(s, v),)*
                    _ => {}
                }
            }
        }
    };
}

define_setting_keys! {
    bools: [
        Compact("compact") => compact,
        Translucency("translucency") => translucency,
        PremiumTheme("premium-theme") => premium_theme,
        TileNames("tile-names") => tile_names,
        RowThumbnails("row-thumbnails") => row_thumbnails,
        ShowSidebar("show-sidebar") => show_sidebar,
        ShowAddressBar("show-address-bar") => show_address_bar,
        ShowFolderTitle("show-folder-title") => show_folder_title,
        NewTabHome("new-tab-home") => new_tab_home,
        DimUnfocusedPanes("dim-unfocused-panes") => dim_unfocused_panes,
        ShowStatusBar("show-status-bar") => show_status_bar,
        ShowWindowControls("show-window-controls") => show_window_controls,
        IntegratedTitleBar("integrated-title-bar") => integrated_title_bar,
        NavBack("nav-back") => nav_bar_buttons.back,
        NavForward("nav-forward") => nav_bar_buttons.forward,
        NavUp("nav-up") => nav_bar_buttons.up,
        NavRefresh("nav-refresh") => nav_bar_buttons.refresh,
        ShowHidden("show-hidden") => show_hidden,
        MillerHideEmpty("miller-hide-empty") => miller_hide_empty,
        YaziNavigation("yazi-navigation") => yazi_navigation,
        FolderPeek("folder-peek") => folder_peek,
        FolderPeekCarets("folder-peek-carets") => folder_peek_carets,
        OsRecentSources("os-recent-sources") => os_recent_sources,
        TabTitleGitRoot("tab-title-git-root") => tab_title_git_root,
        GitStatus("git-status") => show_git_status,
        RecycleBin("recycle-bin") => show_recycle_bin,
        ConfirmDelete("confirm-delete") => confirm_delete,
        ShowPreviewInfo("preview-info") => show_preview_info,
        EnableGitGraph("enable-git-graph") => enable_git_graph,
        F5SyncsLocalBranches("f5-syncs-local-branches") => f5_syncs_local_branches,
        EnableTerminal("enable-terminal") => enable_terminal,
        TerminalFollowsExplorer("terminal-follows-explorer") => terminal_follows_explorer,
        ExplorerFollowsTerminal("explorer-follows-terminal") => explorer_follows_terminal,
        AutoEnterSingleSubdir("auto-enter-single-subdir") => auto_enter_single_subdir,
        AutoUpdate("auto-update") => auto_update,
        ShowManuallyHidden("show-manually-hidden") => show_manually_hidden,
        QuickOpenDebug("quick-open-debug") => quick_open_debug,
        WarmWindow("warm-window") => warm_window,
    ],
    choices: [
        Theme("theme") => theme,
        Layout("layout") => layout_theme,
        ThumbnailSize("thumbnail-size") => thumbnail_size,
        DefaultView("default-view") => view_mode,
        SidebarStyle("sidebar-style") => sidebar_style,
        PreviewPosition("preview-position") => preview_pane_position,
        IconTheme("icon-theme") => icon_theme,
        AppIcon("app-icon") => app_icon,
        DefaultPaneLayout("default-pane-layout") => default_pane_layout,
        DoubleClickFile("double-click-file") => double_click_file,
        TerminalApp("terminal-app") => terminal_app,
    ],
    texts: [
        BackgroundImage("background-image") => background_image,
        FfmpegPath("ffmpeg-path") => ffmpeg_path,
    ],
    nums: [
        TranslucencyOpacity("translucency-opacity") =>
            |s: &Settings| s.translucency_opacity as f64,
            |s: &mut Settings, v: f64| s.translucency_opacity = v as u32,
        Zoom("zoom") =>
            |s: &Settings| s.zoom_level,
            |s: &mut Settings, v: f64| s.zoom_level = v,
        RecentItems("recent-items") =>
            |s: &Settings| s.recent_items_count as f64,
            |s: &mut Settings, v: f64| s.recent_items_count = v.round() as usize,
        MillerColumns("miller-columns") =>
            |s: &Settings| s.miller_layers as f64,
            |s: &mut Settings, v: f64| s.set_miller_layers(v.round() as i64),
        PreviewFontSize("preview-font-size") =>
            |s: &Settings| s.preview_font_size.round() as f64,
            |s: &mut Settings, v: f64| s.preview_font_size = v as f32,
        BackgroundOpacity("background-opacity") =>
            |s: &Settings| s.background_opacity,
            |s: &mut Settings, v: f64| s.background_opacity = v,
        WallpaperBlur("wallpaper-blur") =>
            |s: &Settings| s.background_blur,
            |s: &mut Settings, v: f64| s.background_blur = v,
    ],
    virtuals: [
        TerminalShortcuts("terminal-shortcuts"),
        GitHubReportToken("github-report-token"),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Choice(String),
    Number(f64),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Toggle,
    /// `(stored value, label)` pairs.
    Select(&'static [(&'static str, &'static str)]),
    Number {
        min: i64,
        max: i64,
        step: i64,
    },
    /// The app's icons as pictures to click.
    AppIcon,
    /// A dropdown of every theme the catalog holds (`themeStore.availableThemes`).
    ThemeSelect,
    /// A dropdown of Auto-detect, the installed terminals and the saved
    /// command (`listInstalledTerminals`).
    TerminalSelect,
    /// A range slider (`.range-input`).
    Slider {
        min: i64,
        max: i64,
        step: i64,
    },
    /// A one-line text field (`.text-input`), saved on Enter or blur.
    Text {
        placeholder: &'static str,
    },
    /// The terminal's line-editing bindings, one recorder per action
    /// under the description (`TerminalShortcutSettings.svelte`).
    LineShortcuts,
    /// Write-only GitHub personal access token for Report Issue
    /// (`GitHubReportTokenSetting.svelte`, `ST-R1`).
    ReportToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// `LanguageModelsSettings.svelte`, the WebView's first section. Not
    /// ported (no language models in this shell): its heading and a
    /// disabled switch keep the dialog's order, so it opens where the
    /// WebView's does.
    Ai,
    Appearance,
    NavBar,
    Behavior,
    Terminal,
    Experimental,
    /// Optional GitHub personal access token for Report Issue (`ST-R1`, #1455).
    IssueReports,
    /// The plugins, shown for their own terms and the plugins' names,
    /// descriptions and settings rows.
    Plugins,
    Shortcuts,
}

impl Section {
    pub const ALL: [Section; 9] = [
        Section::Ai,
        Section::Appearance,
        Section::NavBar,
        Section::Behavior,
        Section::Terminal,
        Section::Experimental,
        Section::IssueReports,
        Section::Plugins,
        Section::Shortcuts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Ai => "AI",
            Section::Appearance => "Appearance",
            Section::NavBar => "Navigation Bar",
            Section::Behavior => "Behavior",
            Section::Terminal => "Terminal",
            Section::Experimental => "Experimental",
            Section::IssueReports => "Issue Reports",
            Section::Plugins => "Plugins",
            Section::Shortcuts => "Keyboard Shortcuts",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Section::Ai => "ai",
            Section::Appearance => "appearance",
            Section::NavBar => "nav-bar",
            Section::Behavior => "behavior",
            Section::Terminal => "terminal",
            Section::Experimental => "experimental",
            Section::IssueReports => "issue-reports",
            Section::Plugins => "plugins",
            Section::Shortcuts => "shortcuts",
        }
    }

    /// Whether its content fills the dialog's height and scrolls itself.
    pub fn fills(self) -> bool {
        matches!(self, Section::Ai | Section::Shortcuts)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SettingRow {
    pub key: SettingKey,
    pub section: Section,
    /// The card group this row sits in within its section (`SettingsGroup`, #2271).
    /// `None` is an untitled card; `Some("")` is a separate untitled card;
    /// `Some(title)` is a titled card.
    pub group: Option<&'static str>,
    pub label: &'static str,
    /// What the dialog shows under the label ([`shown_description`] fills
    /// in `{shortcut}` / `{, shortcut}`).
    pub description: &'static str,
    /// What search matches besides the label: `SETTINGS_ROWS`' description,
    /// which for a few rows is not the one the dialog shows.
    pub search: &'static str,
    /// Extra search keywords (`SETTINGS_ROWS`' further terms).
    pub keywords: &'static [&'static str],
    pub control: Control,
    /// The command whose binding the description names (`shortcutSuffix`).
    pub shortcut: Option<crate::domain::commands::CommandId>,
}

/// The description the dialog shows for `row`, `shortcut` being the user's
/// binding for [`SettingRow::shortcut`] (`shortcutSuffix`): `{shortcut}`
/// reads " (Ctrl+H)", `{, shortcut}` ", Ctrl+Alt+G", and both read nothing
/// when the command is unbound.
pub fn shown_description(row: &SettingRow, shortcut: Option<&str>) -> String {
    let (paren, comma) = match shortcut {
        Some(s) => (format!(" ({s})"), format!(", {s}")),
        None => (String::new(), String::new()),
    };
    row.description
        .replace("{, shortcut}", &comma)
        .replace("{shortcut}", &paren)
}

impl SettingRow {
    /// Stable id fragment for element ids (`setting-<id>`).
    pub fn id(&self) -> &'static str {
        self.key.id()
    }
}

/// The theme dropdown's last choice after the catalog's themes: this shell
/// also follows the OS appearance.
pub const SYSTEM_THEME: (&str, &str) = ("system", "System");
/// `ICON_THEMES` (`domain/icon-theme-options.ts`).
pub const ICON_THEME_OPTIONS: &[(&str, &str)] = &[
    ("material", "Material"),
    ("classic", "Classic"),
    ("minimal", "Minimal"),
    ("catppuccin", "Catppuccin"),
    ("default", "Follow Color Theme"),
];
/// The New Pane Layout dropdown (`PaneLayoutMode`).
pub const DOUBLE_CLICK_OPTIONS: &[(&str, &str)] = &[("open", "Open"), ("preview", "Large Preview")];
pub const PANE_LAYOUT_OPTIONS: &[(&str, &str)] = &[
    ("dwindle", "Dwindle"),
    ("right", "Split Right"),
    ("down", "Split Down"),
];
/// The built-in layouts (`BUILTIN_LAYOUTS`); a user layout is picked with
/// Switch Layout… and shown by name in the row's description.
pub const LAYOUT_OPTIONS: &[(&str, &str)] = &[
    ("default", "Default"),
    ("floating-islands", "Floating Islands"),
    ("terminal", "Terminal"),
];
pub const SIDEBAR_STYLE_OPTIONS: &[(&str, &str)] = &[
    ("full", "Full"),
    ("names", "Icons with Names"),
    ("icons", "Icons Only"),
];
pub const VIEW_OPTIONS: &[(&str, &str)] = &[
    ("details", "Details"),
    ("list", "List"),
    ("tiles", "Tiles"),
    ("images", "Images"),
];
pub const THUMBNAIL_SIZE_OPTIONS: &[(&str, &str)] = &[
    ("small", "Small"),
    ("medium", "Medium"),
    ("large", "Large"),
    ("xlarge", "Extra Large"),
];
pub const DOCK_OPTIONS: &[(&str, &str)] = &[
    ("right", "Right"),
    ("bottom", "Bottom"),
    ("top", "Top"),
    ("auto", "Auto"),
];

macro_rules! row {
    ($key:ident, $section:ident, $group:expr, $label:literal, $desc:expr, [$($kw:literal),*], $control:expr) => {
        row!($key, $section, $group, $label, $desc, search: $desc, [$($kw),*], $control)
    };
    ($key:ident, $section:ident, $group:expr, $label:literal, $desc:expr, search: $search:expr, [$($kw:literal),*], $control:expr) => {
        SettingRow { key: SettingKey::$key, section: Section::$section, group: $group, label: $label, description: $desc, search: $search, keywords: &[$($kw),*], control: $control, shortcut: None }
    };
    ($key:ident, $section:ident, $group:expr, $label:literal, $desc:expr, search: $search:expr, shortcut: $cmd:ident, [$($kw:literal),*], $control:expr) => {
        SettingRow { key: SettingKey::$key, section: Section::$section, group: $group, label: $label, description: $desc, search: $search, keywords: &[$($kw),*], control: $control, shortcut: Some(crate::domain::commands::CommandId::$cmd) }
    };
}

const TOGGLE: Control = Control::Toggle;

/// Rows in `SettingsDialog.svelte`'s section/card order (#2271), with its
/// labels and descriptions; search uses `SETTINGS_ROWS`' terms (#2273).
/// Zoom, Default View and Preview Pane Position are this shell's own rows
/// for preferences the WebView sets only by command.
pub const ROWS: &[SettingRow] = &[
    // ── Appearance: Theme card ───────────────────────────────────────────
    row!(
        Theme,
        Appearance,
        None,
        "Theme",
        "Choose the color theme for the app",
        ["themes", "colors", "dark mode", "light mode"],
        Control::ThemeSelect
    ),
    row!(
        IconTheme,
        Appearance,
        None,
        "Icon Theme",
        "Choose file icon style",
        ["icons"],
        Control::Select(ICON_THEME_OPTIONS)
    ),
    row!(
        AppIcon,
        Appearance,
        None,
        "App Icon",
        "The app's picture in the taskbar or dock",
        ["logo", "taskbar", "dock", "sunset", "classic", "tau"],
        Control::AppIcon
    ),
    row!(
        Layout,
        Appearance,
        None,
        "Layout",
        "Panel spacing, borders and rounding. Add your own CSS layouts to the layouts folder",
        search: "Panel spacing, borders, rounding and density. Add your own CSS layouts to the layouts folder",
        [
            "floating islands",
            "terminal",
            "island",
            "css",
            "custom"
        ],
        Control::Select(LAYOUT_OPTIONS)
    ),
    row!(
        Compact,
        Appearance,
        None,
        "Compact",
        "Tighter bars, rows and tiles in any layout",
        search: "Tighter title bar, toolbar, status bar and rows, and closer tiles, in any layout",
        ["density", "dense", "small", "row height", "spacing"],
        TOGGLE
    ),
    row!(
        PremiumTheme,
        Appearance,
        None,
        "Premium Theme Effects",
        "Glow, tinted hairlines and translucent panels. Off is flatter and higher contrast",
        search: "Aurora-style surface treatment: accent-tinted hairlines, soft glow shadows, breadcrumb pills, translucent panels and a subtle depth backdrop. Off = flatter, higher-contrast look",
        ["aurora", "glow", "gradient", "glass"],
        TOGGLE
    ),
    row!(
        Translucency,
        Appearance,
        None,
        "Translucency",
        "Frosted-glass window material",
        search: "Frosted-glass window material: macOS vibrancy, Windows acrylic or Mica, or the compositor's blur on Linux (on macOS, applies to new windows)",
        [
            "vibrancy",
            "blur",
            "acrylic",
            "mica",
            "backdrop",
            "transparency",
            "frosted glass"
        ],
        TOGGLE
    ),
    row!(
        TranslucencyOpacity,
        Appearance,
        None,
        "Translucency Opacity",
        "How much of the frosted-glass material the panels hide (lower = more see-through)",
        [
            "vibrancy",
            "transparency",
            "blur",
            "acrylic",
            "mica",
            "backdrop"
        ],
        Control::Slider {
            min: TRANSLUCENCY_OPACITY_RANGE.0,
            max: TRANSLUCENCY_OPACITY_RANGE.1,
            step: 1
        }
    ),
    // ── Appearance: Background card ──────────────────────────────────────
    row!(
        BackgroundOpacity,
        Appearance,
        Some("Background"),
        "Background Opacity",
        "Window background transparency",
        [],
        Control::Slider {
            min: 20,
            max: 100,
            step: 5
        }
    ),
    row!(
        BackgroundImage,
        Appearance,
        Some("Background"),
        "Background Image",
        "Custom wallpaper path (PNG, JPG, WEBP, SVG)",
        [],
        Control::Text {
            placeholder: "/path/to/image.jpg"
        }
    ),
    row!(
        WallpaperBlur,
        Appearance,
        Some("Background"),
        "Wallpaper Blur",
        "Blur the background image",
        [],
        Control::Slider {
            min: BACKGROUND_BLUR_RANGE.0,
            max: BACKGROUND_BLUR_RANGE.1,
            step: 1
        }
    ),
    // ── Appearance: Thumbnails card ──────────────────────────────────────
    row!(
        ThumbnailSize,
        Appearance,
        Some("Thumbnails"),
        "Thumbnail Size",
        "Size of image thumbnails in tiles view",
        [],
        Control::Select(THUMBNAIL_SIZE_OPTIONS)
    ),
    row!(
        TileNames,
        Appearance,
        Some("Thumbnails"),
        "Show File Names in Tiles",
        "Show each file's name under its tile. When off, tiles show only thumbnails and icons, and names appear on hover",
        ["hide names", "labels", "filenames", "icon only"],
        TOGGLE
    ),
    row!(
        RowThumbnails,
        Appearance,
        Some("Thumbnails"),
        "Thumbnails in Details and List",
        "Show image and video thumbnails in taller Details and List rows",
        ["preview", "image", "video", "row height"],
        TOGGLE
    ),
    // ── Appearance: Window card ──────────────────────────────────────────
    row!(
        ShowSidebar,
        Appearance,
        Some("Window"),
        "Show Sidebar",
        "Display bookmarks and quick access panel",
        [],
        TOGGLE
    ),
    row!(
        SidebarStyle,
        Appearance,
        Some("Window"),
        "Sidebar Style",
        "Full, or a narrow strip of icons. Dragging the sidebar's edge switches too",
        ["icons", "narrow", "collapse", "compact", "rail"],
        Control::Select(SIDEBAR_STYLE_OPTIONS)
    ),
    row!(
        ShowAddressBar,
        Appearance,
        Some("Window"),
        "Show Address Bar",
        "Show the path bar above the file list",
        search: "Display the breadcrumb/path bar above the file list",
        [],
        TOGGLE
    ),
    row!(
        ShowFolderTitle,
        Appearance,
        Some("Window"),
        "Show Folder Title",
        "Name each pane's folder on its edge, in a split or while the tab strip is hidden. Layouts that draw no frame (all but Terminal and Bevel) show it only without the address bar",
        ["pane title", "caption", "header"],
        TOGGLE
    ),
    row!(
        NewTabHome,
        Appearance,
        Some("Window"),
        "New Tabs and Panes Show Home Screen",
        "Start a new tab or pane with a folder search, your sidebar items and recently closed tabs. Off, it opens the current folder",
        ["new tab", "new pane", "split", "home", "start page", "ctrl+t"],
        TOGGLE
    ),
    row!(
        DimUnfocusedPanes,
        Appearance,
        Some("Window"),
        "Dim Unfocused Panes",
        "In a split, fade every pane but the one in use",
        ["split", "inactive", "blur", "fade", "opacity", "focus"],
        TOGGLE
    ),
    row!(
        ShowStatusBar,
        Appearance,
        Some("Window"),
        "Show Status Bar",
        "Display file info bar at the bottom (Alt+M U)",
        [],
        TOGGLE
    ),
    row!(
        ShowWindowControls,
        Appearance,
        Some("Window"),
        "Show Window Controls",
        "Display minimize, maximize and close buttons",
        [],
        TOGGLE
    ),
    row!(
        IntegratedTitleBar,
        Appearance,
        Some("Window"),
        "Integrated Title Bar",
        "Show tabs in the title bar alongside window controls (requires restart)",
        [],
        TOGGLE
    ),
    row!(
        Zoom,
        Appearance,
        Some("Window"),
        "Zoom",
        "Scale the whole interface (Ctrl+= / Ctrl+- / Ctrl+0)",
        ["scale", "font size", "magnify"],
        Control::Number {
            min: ZOOM_RANGE.0,
            max: ZOOM_RANGE.1,
            step: 10
        }
    ),
    // ── Navigation Bar ───────────────────────────────────────────────────
    row!(
        NavBack,
        NavBar,
        None,
        "Back",
        "Show the back navigation button",
        [],
        TOGGLE
    ),
    row!(
        NavForward,
        NavBar,
        None,
        "Forward",
        "Show the forward navigation button",
        [],
        TOGGLE
    ),
    row!(
        NavUp,
        NavBar,
        None,
        "Up",
        "Show the go-up-one-level button",
        [],
        TOGGLE
    ),
    row!(
        NavRefresh,
        NavBar,
        None,
        "Refresh",
        "Show the refresh/reload button",
        [],
        TOGGLE
    ),
    // ── Behavior: Files card ─────────────────────────────────────────────
    row!(
        ShowHidden,
        Behavior,
        Some("Files"),
        "Show Hidden Files",
        "Show files and folders starting with a dot{shortcut}",
        search: "Show files and folders starting with a dot (Ctrl+H)",
        shortcut: ToggleHidden,
        [],
        TOGGLE
    ),
    row!(
        ShowManuallyHidden,
        Behavior,
        Some("Files"),
        "Show Manually Hidden Items",
        "Show items hidden with the right-click Hide action, dimmed",
        search: "Reveal items hidden via the right-click Hide action (shown dimmed)",
        [],
        TOGGLE
    ),
    row!(
        ConfirmDelete,
        Behavior,
        Some("Files"),
        "Confirm before deleting",
        "Show confirmation dialog when moving files to trash",
        [],
        TOGGLE
    ),
    row!(
        OsRecentSources,
        Behavior,
        Some("Files"),
        "Use OS Recent Files for Date Opened",
        "Also count files opened in other applications (Linux only). Read-only and local",
        search: "Linux only for now: also read the desktop's recent-files list (recently-used.xbel) for files opened in other applications. Read-only and local. Off: Date opened shows only files opened in Tauri Explorer",
        [],
        TOGGLE
    ),
    // ── Behavior: Navigation card ────────────────────────────────────────
    row!(
        FolderPeek,
        Behavior,
        Some("Navigation"),
        "Folder Peek",
        "Expand folders in place with a caret. List view flows into sideways columns",
        search: "Expand folders in place with a caret; List view flows into columns that scroll sideways. Off restores the classic views",
        [],
        TOGGLE
    ),
    row!(
        FolderPeekCarets,
        Behavior,
        Some("Navigation"),
        "Show Folder Peek Carets",
        "When off, a single click on a folder expands or collapses it",
        search: "Show expand carets beside folders in Details and List. Off: a single click on a folder expands or collapses it",
        [],
        TOGGLE
    ),
    row!(
        YaziNavigation,
        Behavior,
        Some("Navigation"),
        "Yazi-style Navigation",
        "Left and right arrows go up and into folders in Details view (and List view when Folder Peek is off)",
        search: "Left/right arrows navigate up/into folders in Details view (and List view when Folder Peek is off)",
        [],
        TOGGLE
    ),
    row!(
        DoubleClickFile,
        Behavior,
        Some("Navigation"),
        "Double-Click a File",
        "Open it in its app, or show it in the large preview. Enter always opens it",
        ["double click", "open", "popup", "quick look", "mouse"],
        Control::Select(DOUBLE_CLICK_OPTIONS)
    ),
    row!(
        AutoEnterSingleSubdir,
        Behavior,
        Some("Navigation"),
        "Auto-Enter Single Subfolder",
        "Skip through folders that contain only one subfolder",
        search: "When a folder contains only one subfolder (and nothing else), descend into it automatically",
        [],
        TOGGLE
    ),
    row!(
        MillerColumns,
        Behavior,
        Some("Navigation"),
        "Miller Columns",
        "Number of parent folders to list beside the files (0 to hide). A pane can still choose its own",
        ["parent", "ancestor", "folders", "layers", "count"],
        Control::Number {
            min: 0,
            max: miller::MAX_LAYERS as i64,
            step: 1
        }
    ),
    row!(
        MillerHideEmpty,
        Behavior,
        Some("Navigation"),
        "Hide Empty Folders in Miller View",
        "Hide folders with nothing visible inside from Miller columns",
        search: "Don't show folders that have no visible entries in miller columns",
        [],
        TOGGLE
    ),
    // ── Behavior: Sidebar card ───────────────────────────────────────────
    row!(
        RecentItems,
        Behavior,
        Some("Sidebar"),
        "Recent Items in Sidebar",
        "Number of recent locations to show (0 to hide)",
        [],
        Control::Number {
            min: RECENT_ITEMS_RANGE.0,
            max: RECENT_ITEMS_RANGE.1,
            step: 1
        }
    ),
    row!(
        RecycleBin,
        Behavior,
        Some("Sidebar"),
        "Recycle Bin in Sidebar",
        "Show a shortcut to the system recycle bin below Bookmarks",
        [],
        TOGGLE
    ),
    // ── Behavior: Panes and windows card ─────────────────────────────────
    row!(
        DefaultPaneLayout,
        Behavior,
        Some("Panes and windows"),
        "New Pane Layout",
        "Where the New Pane command places panes. Dwindle splits the longer axis",
        search: "How the New Pane command places panes: dwindle splits along the longer axis (Hyprland-style), or always right/down",
        ["split", "pane"],
        Control::Select(PANE_LAYOUT_OPTIONS)
    ),
    row!(
        WarmWindow,
        Behavior,
        Some("Panes and windows"),
        "Pre-warm New Windows",
        "Keep a hidden window ready so a new window{shortcut} opens near-instantly. Uses extra memory",
        search: "Keep a hidden window ready so opening a new window (Ctrl+N) is near-instant. Uses extra memory for one background window. The first new window after enabling still opens cold.",
        shortcut: NewWindow,
        ["performance", "speed"],
        TOGGLE
    ),
    row!(
        DefaultView,
        Behavior,
        Some("Panes and windows"),
        "Default View",
        "View mode for new panes and tabs",
        ["details", "list", "tiles", "layout"],
        Control::Select(VIEW_OPTIONS)
    ),
    // ── Behavior: Git card ───────────────────────────────────────────────
    row!(
        GitStatus,
        Behavior,
        Some("Git"),
        "Git Status Indicators",
        "Mark modified and untracked files in git repositories",
        search: "Show modified/untracked indicators for files in git repositories",
        [],
        TOGGLE
    ),
    row!(
        TabTitleGitRoot,
        Behavior,
        Some("Git"),
        "Git Repo Root in Tab Title",
        "Name tabs after the repository's root folder",
        search: "When the folder is inside a git repository, show the repo's root folder name in the tab title",
        [],
        TOGGLE
    ),
    row!(
        F5SyncsLocalBranches,
        Behavior,
        Some("Git"),
        "F5 Syncs Local Branches",
        "In the git graph, F5 also fetches and fast-forwards local branches behind their upstream. Diverged branches are never touched",
        search: "In the git graph, F5 also fetches and fast-forwards any local branch that is strictly behind its upstream. Diverged branches are never touched \u{2014} they're reported in a toast.",
        ["git graph", "fetch", "fast-forward", "sync"],
        TOGGLE
    ),
    // ── Behavior: Preview card ───────────────────────────────────────────
    row!(
        PreviewFontSize,
        Behavior,
        Some("Preview"),
        "Preview Font Size",
        "Font size for text, code and markdown previews",
        ["fonts"],
        Control::Slider {
            min: PREVIEW_FONT_SLIDER.0,
            max: PREVIEW_FONT_SLIDER.1,
            step: 1
        }
    ),
    row!(
        ShowPreviewInfo,
        Behavior,
        Some("Preview"),
        "Preview Info",
        "Show the name, type, size and modified date in the preview pane",
        search: "Show the file name, type badge, size and modified date in the preview pane (off = content only)",
        ["preview", "metadata", "auxiliary", "minimal"],
        TOGGLE
    ),
    row!(
        FfmpegPath,
        Behavior,
        Some("Preview"),
        "FFmpeg Path",
        "For video and audio thumbnails. Leave empty to auto-detect",
        search: "Path to the ffmpeg binary for video/audio thumbnails (leave empty to auto-detect)",
        ["video", "thumbnail"],
        Control::Text {
            placeholder: "e.g. C:\\ffmpeg\\bin\\ffmpeg.exe"
        }
    ),
    row!(
        PreviewPosition,
        Behavior,
        Some("Preview"),
        "Preview Pane Position",
        "Where the preview pane docks (Auto picks the edge from the window's shape)",
        ["preview", "dock", "right", "bottom", "top"],
        Control::Select(DOCK_OPTIONS)
    ),
    // ── Behavior: Application card ───────────────────────────────────────
    row!(
        AutoUpdate,
        Behavior,
        Some("Application"),
        "Install Updates Automatically",
        "Download new versions in the background. When off, or when a package manager owns the install, you are only notified",
        search: "Download new versions in the background and offer to restart into them",
        ["auto update upgrade release version"],
        TOGGLE
    ),
    row!(
        TerminalApp,
        Behavior,
        Some("Application"),
        "Terminal Application",
        "Choose an installed terminal (Auto-detect picks the first available)",
        search: "Command to open terminal (empty = auto-detect)",
        [],
        Control::TerminalSelect
    ),
    row!(
        QuickOpenDebug,
        Behavior,
        Some("Application"),
        "QuickOpen Debug Scores",
        "Show how results are ranked in Quick Open{shortcut}",
        search: "Show score breakdown (name, frecency, dir bonus) in Ctrl+P results",
        shortcut: QuickOpen,
        [],
        TOGGLE
    ),
    // ── Terminal ─────────────────────────────────────────────────────────
    row!(
        TerminalFollowsExplorer,
        Terminal,
        None,
        "Terminal Follows Explorer",
        "Change the embedded terminal's folder when the active pane navigates (waits for a running command)",
        search: "Auto-cd the embedded terminal when the active pane navigates (queued if a command is running)",
        ["terminal", "cwd", "sync"],
        TOGGLE
    ),
    row!(
        ExplorerFollowsTerminal,
        Terminal,
        None,
        "Explorer Follows Terminal",
        "Navigate the active pane when the terminal's shell changes directory (OSC 7)",
        ["terminal", "cwd", "sync"],
        TOGGLE
    ),
    row!(
        TerminalShortcuts,
        Terminal,
        Some(""),
        "Line-Editing Shortcuts",
        "Click a binding, then press the keys. Backspace clears (the key keeps its native behavior); Esc cancels.",
        search: "Terminal Shortcuts",
        ["line editing", "readline", "home", "end", "delete word"],
        Control::LineShortcuts
    ),
    // ── Experimental ─────────────────────────────────────────────────────
    row!(
        EnableTerminal,
        Experimental,
        None,
        "Integrated Terminal",
        "Enable the embedded terminal panel",
        search: "Feature flag: the embedded terminal panel and its toggle shortcut",
        ["experimental", "feature flag"],
        TOGGLE
    ),
    row!(
        EnableGitGraph,
        Experimental,
        None,
        "Git Commit Graph",
        "Show the repo's commit graph in the active pane (command palette: Git: Toggle Commit Graph{, shortcut})",
        search: "Feature flag: the git graph tab and its palette command",
        shortcut: GitShowGraph,
        ["experimental", "feature flag", "git graph"],
        TOGGLE
    ),
    // ── Issue Reports ────────────────────────────────────────────────────
    row!(
        GitHubReportToken,
        IssueReports,
        None,
        "GitHub Token for Reports",
        "Optional. Paste a GitHub personal access token to file Report Issue submissions as yourself in xnmp/tauri-explorer instead of anonymously. A fine-grained token needs public repository access with Issues: write; a classic token needs public_repo. Reports with images or videos still go through the anonymous report service. The token is kept in your OS credential store and never shown again.",
        search: "Optional GitHub personal access token to file Report Issue submissions as yourself",
        ["issue reports", "report issue", "bug report", "github", "token", "pat"],
        Control::ReportToken
    ),
];

/// `TEXT_SETTINGS_SEARCH_TERMS` (`text-connections.ts`): what finds the AI
/// section.
pub const AI_TERMS: &[&str] = &[
    "AI",
    "LLM",
    "Language models",
    "Codex",
    "Claude",
    "DeepSeek",
    "endpoint",
    "API key",
];

/// Search terms of the Keyboard Shortcuts link row (`SETTINGS_ROWS.keyboardShortcuts`).
pub const SHORTCUTS_TERMS: &[&str] = &[
    "Keyboard Shortcuts",
    "keybindings",
    "hotkeys",
    "Click on a shortcut to change it",
];

/// The Plugins section's own search terms; the plugins' names,
/// descriptions and settings rows come from [`RowContext::plugin_terms`].
pub const PLUGINS_TERMS: &[&str] = &["Plugins", "install enable disable extensions packages"];

pub fn row(key: SettingKey) -> &'static SettingRow {
    ROWS.iter()
        .find(|r| r.key == key)
        .expect("every SettingKey has a row")
}

/// `matchesSettingsQuery` (#2273): every word of `query` must start a word
/// (or punctuation mark) somewhere in `terms`. Never accepts scattered
/// subsequence letters across a sentence.
pub fn matches_query(query: &str, terms: &[&str]) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let text = terms.join(" ").to_lowercase();
    let mut word_starts = Vec::new();
    let mut prev_alnum = false;
    for (idx, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if !prev_alnum {
                word_starts.push(idx);
            }
            prev_alnum = true;
        } else if ch.is_whitespace() {
            prev_alnum = false;
        } else {
            word_starts.push(idx);
            prev_alnum = false;
        }
    }
    needle.split_whitespace().all(|token| {
        word_starts
            .iter()
            .any(|&start| text[start..].starts_with(token))
    })
}

/// Whether a row applies on this platform (`settingsSectionRows`): macOS
/// keeps its traffic lights, so it has no window-controls row, and only
/// macOS has the integrated title bar.
fn on_platform(row: &SettingRow, is_mac: bool) -> bool {
    match row.key {
        SettingKey::ShowWindowControls => !is_mac,
        SettingKey::IntegratedTitleBar => is_mac,
        _ => true,
    }
}

pub fn row_matches(row: &SettingRow, query: &str) -> bool {
    let mut terms = vec![row.label, row.search];
    terms.extend_from_slice(row.keywords);
    matches_query(query, &terms)
}

/// Sections with at least one row matching `query`, in dialog order, with
/// those rows. The Keyboard Shortcuts section has no setting rows; it shows
/// when [`SHORTCUTS_TERMS`] match.
pub fn visible_sections(query: &str) -> Vec<(Section, Vec<&'static SettingRow>)> {
    visible_sections_for(
        query,
        RowContext {
            is_mac: cfg!(target_os = "macos"),
            translucency_available: explorer_platform::translucency::platform_material().is_some(),
            translucency_on: false,
            has_wallpaper: false,
            plugin_terms: &[],
        },
    )
}

/// What decides whether a conditional row shows (`settingsSectionRows` and
/// the dialog's `{#if}` blocks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowContext {
    pub is_mac: bool,
    /// The platform offers a window material (#1757).
    pub translucency_available: bool,
    pub translucency_on: bool,
    /// A background image is set: only then does Wallpaper Blur show.
    pub has_wallpaper: bool,
    /// What else finds the Plugins section: every plugin's name and
    /// description and its settings sections' titles, labels and
    /// descriptions.
    pub plugin_terms: &'static [&'static str],
}

/// [`visible_sections`] with explicit platform translucency availability and
/// state (`e2e/translucency-opacity.spec.ts`: Linux shows neither row; with
/// translucency off, the opacity row is hidden) and wallpaper.
pub fn visible_sections_for(
    query: &str,
    ctx: RowContext,
) -> Vec<(Section, Vec<&'static SettingRow>)> {
    Section::ALL
        .into_iter()
        .filter_map(|section| {
            let rows: Vec<&SettingRow> = ROWS
                .iter()
                .filter(|r| {
                    r.section == section
                        && on_platform(r, ctx.is_mac)
                        && match r.key {
                            SettingKey::Translucency => ctx.translucency_available,
                            SettingKey::TranslucencyOpacity => {
                                ctx.translucency_available && ctx.translucency_on
                            }
                            SettingKey::WallpaperBlur => ctx.has_wallpaper,
                            _ => true,
                        }
                        && row_matches(r, query)
                })
                .collect();
            let shown = if section == Section::Shortcuts {
                matches_query(query, SHORTCUTS_TERMS)
            } else if section == Section::Plugins {
                matches_query(query, &[PLUGINS_TERMS, ctx.plugin_terms].concat())
            } else if section == Section::Ai {
                matches_query(query, AI_TERMS)
            } else {
                !rows.is_empty()
            };
            shown.then_some((section, rows))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item 10: the rows in `SettingsDialog.svelte`'s order (Linux/Windows,
    /// a window material on, a wallpaper set), this shell's own Zoom,
    /// Default View and Preview Pane Position closing their sections.
    #[test]
    fn rows_follow_the_webview_dialog_order() {
        let ctx = RowContext {
            is_mac: false,
            translucency_available: true,
            translucency_on: true,
            has_wallpaper: true,
            plugin_terms: &[],
        };
        let labels: Vec<(Section, Vec<&str>)> = visible_sections_for("", ctx)
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(section, rows)| (section, rows.iter().map(|r| r.label).collect()))
            .collect();
        let expected: Vec<(Section, Vec<&str>)> = vec![
            (
                Section::Appearance,
                vec![
                    "Theme",
                    "Icon Theme",
                    // This shell's own, beside the other icon choice.
                    "App Icon",
                    "Layout",
                    "Compact",
                    "Premium Theme Effects",
                    "Translucency",
                    "Translucency Opacity",
                    "Background Opacity",
                    "Background Image",
                    "Wallpaper Blur",
                    "Thumbnail Size",
                    "Show File Names in Tiles",
                    "Thumbnails in Details and List",
                    "Show Sidebar",
                    "Sidebar Style",
                    "Show Address Bar",
                    // This shell's own (#2402).
                    "Show Folder Title",
                    "New Tabs and Panes Show Home Screen",
                    // This shell's own (#2480).
                    "Dim Unfocused Panes",
                    "Show Status Bar",
                    "Show Window Controls",
                    "Zoom",
                ],
            ),
            (Section::NavBar, vec!["Back", "Forward", "Up", "Refresh"]),
            (
                Section::Behavior,
                vec![
                    "Show Hidden Files",
                    "Show Manually Hidden Items",
                    "Confirm before deleting",
                    "Use OS Recent Files for Date Opened",
                    "Folder Peek",
                    "Show Folder Peek Carets",
                    "Yazi-style Navigation",
                    // This shell's own (#2626).
                    "Double-Click a File",
                    "Auto-Enter Single Subfolder",
                    "Miller Columns",
                    "Hide Empty Folders in Miller View",
                    "Recent Items in Sidebar",
                    "Recycle Bin in Sidebar",
                    "New Pane Layout",
                    "Pre-warm New Windows",
                    "Default View",
                    "Git Status Indicators",
                    "Git Repo Root in Tab Title",
                    "F5 Syncs Local Branches",
                    "Preview Font Size",
                    "Preview Info",
                    "FFmpeg Path",
                    "Preview Pane Position",
                    "Install Updates Automatically",
                    "Terminal Application",
                    "QuickOpen Debug Scores",
                ],
            ),
            (
                Section::Terminal,
                vec![
                    "Terminal Follows Explorer",
                    "Explorer Follows Terminal",
                    "Line-Editing Shortcuts",
                ],
            ),
            (
                Section::Experimental,
                vec!["Integrated Terminal", "Git Commit Graph"],
            ),
            (Section::IssueReports, vec!["GitHub Token for Reports"]),
        ];
        assert_eq!(labels, expected);
    }

    /// Item 10: the descriptions the WebView's dialog shows, word for word
    /// (`SettingsDialog.svelte`, `ExperimentalSettings.svelte`,
    /// `TranslucencyOpacitySetting.svelte`), command shortcuts as the
    /// user's bindings name them (`shortcutSuffix`: nothing when unbound).
    #[test]
    fn descriptions_are_the_webview_dialogs() {
        use crate::domain::commands::CommandId;
        let row = |k: SettingKey| ROWS.iter().find(|r| r.key == k).unwrap();
        let shown = |k: SettingKey, shortcut: Option<&str>| shown_description(row(k), shortcut);
        assert_eq!(
            shown(SettingKey::Translucency, None),
            "Frosted-glass window material"
        );
        assert_eq!(
            shown(SettingKey::ShowHidden, Some("Ctrl+H")),
            "Show files and folders starting with a dot (Ctrl+H)"
        );
        assert_eq!(
            shown(SettingKey::ShowHidden, None),
            "Show files and folders starting with a dot"
        );
        assert_eq!(
            shown(SettingKey::QuickOpenDebug, Some("Ctrl+P")),
            "Show how results are ranked in Quick Open (Ctrl+P)"
        );
        assert_eq!(
            shown(SettingKey::WarmWindow, Some("Ctrl+Shift+N")),
            "Keep a hidden window ready so a new window (Ctrl+Shift+N) opens near-instantly. Uses extra memory"
        );
        assert_eq!(
            shown(SettingKey::F5SyncsLocalBranches, None),
            "In the git graph, F5 also fetches and fast-forwards local branches behind their upstream. Diverged branches are never touched"
        );
        assert_eq!(
            shown(SettingKey::EnableTerminal, None),
            "Enable the embedded terminal panel"
        );
        assert_eq!(
            shown(SettingKey::EnableGitGraph, Some("Ctrl+Alt+G")),
            "Show the repo's commit graph in the active pane (command palette: Git: Toggle Commit Graph, Ctrl+Alt+G)"
        );
        assert_eq!(
            shown(SettingKey::EnableGitGraph, None),
            "Show the repo's commit graph in the active pane (command palette: Git: Toggle Commit Graph)"
        );
        assert_eq!(
            row(SettingKey::ShowHidden).shortcut,
            Some(CommandId::ToggleHidden)
        );
        assert_eq!(
            row(SettingKey::QuickOpenDebug).shortcut,
            Some(CommandId::QuickOpen)
        );
        assert_eq!(
            row(SettingKey::WarmWindow).shortcut,
            Some(CommandId::NewWindow)
        );
        assert_eq!(
            row(SettingKey::EnableGitGraph).shortcut,
            Some(CommandId::GitShowGraph)
        );
    }

    /// Item 10: Translucency Opacity is a slider (`<input type="range">`
    /// 20-100 step 1); search finds rows by `SETTINGS_ROWS`' terms, not by
    /// words the WebView does not search.
    #[test]
    fn translucency_opacity_is_a_slider_and_search_uses_the_webview_terms() {
        let row = |k: SettingKey| ROWS.iter().find(|r| r.key == k).unwrap();
        assert_eq!(
            row(SettingKey::TranslucencyOpacity).control,
            Control::Slider {
                min: 20,
                max: 100,
                step: 1
            }
        );
        let s = Settings::default();
        assert_eq!(
            s.with(SettingKey::TranslucencyOpacity, SettingValue::Number(33.))
                .translucency_opacity,
            33
        );
        assert!(row_matches(row(SettingKey::Translucency), "frosted glass"));
        assert!(row_matches(
            row(SettingKey::TerminalApp),
            "command to open terminal"
        ));
        assert!(row_matches(row(SettingKey::EnableTerminal), "feature flag"));
        // #2273: word-prefix matching, not scattered letters, with keywords for
        // themes, dark mode, icons and fonts.
        assert!(row_matches(row(SettingKey::Theme), "dark mode"));
        assert!(row_matches(row(SettingKey::IconTheme), "icons"));
        assert!(row_matches(row(SettingKey::PreviewFontSize), "fonts"));
        assert!(!matches_query(
            "git status",
            &[
                "Git Repo Root in Tab Title",
                "When the folder is inside a git repository"
            ]
        ));
        assert!(matches_query(
            "git status",
            &[
                "Git Status Indicators",
                "Show modified/untracked indicators"
            ]
        ));
        assert!(!matches_query(
            "ai",
            &["Show Sidebar", "Display bookmarks and quick access panel"]
        ));
    }

    /// `isValidNumericSetting`: a persisted number must be a finite JSON
    /// number, whole where a count is meant, and in range (zero is the
    /// preview sizes' default); keys without a rule are not judged.
    #[test]
    fn persisted_numbers_are_judged_by_their_rule() {
        use serde_json::json;
        let ok = |k: &str, v: serde_json::Value| persisted_number_ok(k, &v);
        assert!(ok("listViewColumns", json!(4)) && ok("listViewColumns", json!(0)));
        assert!(!ok("listViewColumns", json!(2.5)), "fractional count");
        assert!(!ok("listViewColumns", json!(7)) && !ok("listViewColumns", json!(-1)));
        assert!(
            !ok("listViewColumns", json!("4")),
            "a string is not a number"
        );
        assert!(!ok("zoomLevel", json!(null)));
        assert!(!ok("zoomLevel", json!(1e308)), "huge");
        assert!(ok("previewPaneWidth", json!(0)) && !ok("previewPaneWidth", json!(1)));
        assert!(
            ok("listColumnMaxWidth", json!(100.5)),
            "sizes may be fractional"
        );
        assert!(ok("theme", json!(42)), "not a numeric key");
    }

    #[test]
    fn the_ai_section_comes_first_and_answers_its_search_terms() {
        let all: Vec<Section> = visible_sections("").into_iter().map(|(s, _)| s).collect();
        assert_eq!(all.first(), Some(&Section::Ai));
        let llm: Vec<Section> = visible_sections("language models")
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        assert_eq!(llm.first(), Some(&Section::Ai), "{llm:?}");
        assert!(!visible_sections("hidden files")
            .iter()
            .any(|(s, _)| *s == Section::Ai));
    }

    /// RM-2: `terminalShortcuts` is read from the shared `settings.json`,
    /// dropping non-string entries as `normalizeSettingsInput` does; an
    /// empty binding is stored (it disables a default) and a reset removes
    /// the entry. Its row answers the WebView's search terms.
    #[test]
    fn terminal_shortcuts_read_leniently_and_bind_clear_and_reset() {
        let s: Settings = serde_json::from_str(
            r#"{"terminalShortcuts": {"wordLeft": "Alt+B", "bogus": 3, "endOfLine": ""}}"#,
        )
        .unwrap();
        assert_eq!(
            s.terminal_shortcuts,
            [
                ("endOfLine".to_string(), String::new()),
                ("wordLeft".to_string(), "Alt+B".to_string())
            ]
            .into()
        );
        let junk: Settings = serde_json::from_str(r#"{"terminalShortcuts": 5}"#).unwrap();
        assert!(junk.terminal_shortcuts.is_empty());
        let bound = s.with_terminal_shortcut("clearScreen", Some(" Ctrl+Shift+L "));
        assert_eq!(bound.terminal_shortcuts["clearScreen"], "Ctrl+Shift+L");
        let reset = bound.with_terminal_shortcut("wordLeft", None);
        assert!(!reset.terminal_shortcuts.contains_key("wordLeft"));
        let back = serde_json::to_value(&reset).unwrap();
        assert_eq!(
            back["terminalShortcuts"]["endOfLine"],
            serde_json::json!("")
        );
        let row = row(SettingKey::TerminalShortcuts);
        for term in [
            "readline",
            "line editing",
            "delete word",
            "terminal shortcuts",
        ] {
            assert!(row_matches(row, term), "{term}");
        }
    }

    /// `showScmPanel` is read from the shared `settings.json` (default off,
    /// as `settings.svelte.ts`).
    #[test]
    fn show_scm_panel_reads_the_webview_key() {
        assert!(!Settings::default().show_scm_panel);
        let s: Settings = serde_json::from_str(r#"{"showScmPanel": true}"#).unwrap();
        assert!(s.show_scm_panel);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["showScmPanel"], serde_json::json!(true));
    }

    #[test]
    fn every_key_has_one_row_with_a_unique_id() {
        let mut ids: Vec<&str> = ROWS.iter().map(SettingRow::id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ROWS.len());
        for r in ROWS {
            assert_eq!(row(r.key).id(), r.id());
        }
    }

    #[test]
    fn search_matches_substrings_and_subsequences_and_hides_empty_sections() {
        let sections = visible_sections("hidden");
        let keys: Vec<SettingKey> = sections
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|r| r.key))
            .collect();
        // #2273: word-prefix matching reaches rows with "hidden" as a word
        // prefix, never unrelated rows whose text happens to scatter its letters.
        assert!(keys.contains(&SettingKey::ShowHidden));
        assert!(!keys.contains(&SettingKey::Theme) && !keys.contains(&SettingKey::Zoom));
        assert!(!sections.iter().any(|s| s.0 == Section::NavBar));
        let exact: Vec<SettingKey> = visible_sections("confirm before deleting")
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|r| r.key))
            .collect();
        assert_eq!(exact, [SettingKey::ConfirmDelete]);
        // Scattered subsequence ("shwhdn") does not match; multi-word prefixes do.
        assert!(!row_matches(row(SettingKey::ShowHidden), "shwhdn"));
        assert!(row_matches(row(SettingKey::GitStatus), "git indicators"));
        assert!(!row_matches(row(SettingKey::GitStatus), "git zzz"));
        assert_eq!(visible_sections("").len(), Section::ALL.len());
        assert!(visible_sections("xyznonexistent123").is_empty());
        assert_eq!(
            visible_sections("keybindings")
                .iter()
                .map(|s| s.0)
                .collect::<Vec<_>>(),
            [Section::Shortcuts]
        );
        let flags = visible_sections("feature flag");
        let experimental = flags
            .iter()
            .find(|(s, _)| *s == Section::Experimental)
            .expect("the flags' section");
        assert_eq!(
            experimental.1.iter().map(|r| r.key).collect::<Vec<_>>(),
            [SettingKey::EnableTerminal, SettingKey::EnableGitGraph]
        );
    }

    /// RM-25: the WebView's rows for features this shell has not ported
    /// still read and write the shared file's keys, with its defaults.
    #[test]
    fn the_webview_only_rows_round_trip_their_shared_keys() {
        let d = Settings::default();
        assert_eq!(
            (
                d.icon_theme.as_str(),
                d.auto_enter_single_subdir,
                d.auto_update,
                d.default_pane_layout.as_str(),
                d.warm_window,
                d.background_opacity,
                d.background_blur,
                d.ffmpeg_path.as_str(),
            ),
            ("default", false, true, "dwindle", true, 100., 0., "")
        );
        let json = serde_json::json!({
            "iconTheme": "minimal", "autoEnterSingleSubdir": true, "autoUpdate": false,
            "defaultPaneLayout": "down", "warmWindow": false, "backgroundOpacity": 60,
            "backgroundImage": "/w.png", "backgroundBlur": 7, "ffmpegPath": "/opt/ffmpeg",
            "quickOpenDebug": true, "terminalApp": "foot"
        });
        let s: Settings = serde_json::from_value(json.clone()).unwrap();
        let back = serde_json::to_value(&s).unwrap();
        for key in json.as_object().unwrap().keys() {
            assert_eq!(back[key], json[key], "{key}");
        }
        use SettingValue::*;
        let set = |k, v| d.with(k, v);
        assert_eq!(
            set(SettingKey::IconTheme, Choice("catppuccin".into())).icon_theme,
            "catppuccin"
        );
        assert_eq!(set(SettingKey::IconTheme, Choice("bogus".into())), d);
        assert_eq!(
            set(SettingKey::DefaultPaneLayout, Choice("right".into())).default_pane_layout,
            "right"
        );
        assert_eq!(
            set(SettingKey::BackgroundOpacity, Number(3.)).background_opacity,
            20.,
            "the slider's minimum"
        );
        assert_eq!(
            set(SettingKey::BackgroundOpacity, Number(77.)).background_opacity,
            75.,
            "snaps to its 5% step"
        );
        assert_eq!(
            set(SettingKey::TerminalApp, Choice(" kitty ".into())).terminal_app,
            "kitty"
        );
        assert_eq!(
            set(SettingKey::FfmpegPath, Text(" /usr/bin/ffmpeg ".into())).ffmpeg_path,
            "/usr/bin/ffmpeg"
        );
        let wallpaper = set(SettingKey::BackgroundImage, Text("/w.png".into()))
            .with(SettingKey::WallpaperBlur, Number(50.));
        assert_eq!(
            (
                wallpaper.background_image.as_str(),
                wallpaper.background_blur
            ),
            ("/w.png", 20.)
        );
        let cleared = wallpaper.with(SettingKey::BackgroundImage, Text(String::new()));
        assert_eq!(
            (cleared.background_image.as_str(), cleared.background_blur),
            ("", 0.),
            "clearing the wallpaper clears its blur"
        );
        // Malformed stored values are repaired.
        let mut bad: Settings = serde_json::from_value(serde_json::json!({
            "defaultPaneLayout": "sideways", "backgroundOpacity": 900, "backgroundBlur": 99
        }))
        .unwrap();
        bad.sanitize();
        assert_eq!(
            (
                bad.default_pane_layout.as_str(),
                bad.background_opacity,
                bad.background_blur
            ),
            ("dwindle", 100., 20.)
        );
    }

    /// Wallpaper Blur shows only with a background image (the dialog's
    /// `{#if settingsStore.backgroundImage}`).
    #[test]
    fn wallpaper_blur_needs_a_wallpaper() {
        let keys = |has_wallpaper| -> Vec<SettingKey> {
            visible_sections_for(
                "blur",
                RowContext {
                    has_wallpaper,
                    ..RowContext::default()
                },
            )
            .into_iter()
            .flat_map(|(_, rows)| rows.into_iter().map(|r| r.key))
            .collect()
        };
        assert!(!keys(false).contains(&SettingKey::WallpaperBlur));
        assert!(keys(true).contains(&SettingKey::WallpaperBlur));
    }

    #[test]
    fn toggled_flips_switches_and_ignores_other_rows() {
        let d = Settings::default();
        assert!(d.toggled(SettingKey::QuickOpenDebug).quick_open_debug);
        assert!(!d.toggled(SettingKey::AutoUpdate).auto_update);
        assert_eq!(d.toggled(SettingKey::Zoom), d);
    }

    #[test]
    fn recent_count_choices_keep_the_current_valid_count() {
        assert_eq!(recent_count_choices(6), [3, 5, 6, 10, 15, 20]);
        assert_eq!(recent_count_choices(10), [3, 5, 10, 15, 20]);
        assert_eq!(recent_count_choices(0), [3, 5, 10, 15, 20], "hidden");
        assert_eq!(
            recent_count_choices(500),
            [3, 5, 10, 15, 20],
            "out of range"
        );
    }

    #[test]
    fn with_sets_clamps_and_rejects_foreign_values() {
        let s = Settings::default();
        let on = s.with(SettingKey::ShowHidden, SettingValue::Bool(true));
        assert!(on.show_hidden);
        assert_eq!(on.get(SettingKey::ShowHidden), SettingValue::Bool(true));
        let zoom = s.with(SettingKey::Zoom, SettingValue::Number(9999.));
        assert_eq!(zoom.zoom_level, 200.);
        let zoom = s.with(SettingKey::Zoom, SettingValue::Number(127.5));
        assert_eq!(
            zoom.zoom_level, 127.5,
            "zoom keeps the value the WebView keeps"
        );
        let nan = s.with(SettingKey::Zoom, SettingValue::Number(f64::NAN));
        assert_eq!(nan.zoom_level, 100., "not a number changes nothing");
        let recent = s.with(SettingKey::RecentItems, SettingValue::Number(-4.));
        assert_eq!(recent.recent_items_count, 0);
        let font = s.with(SettingKey::PreviewFontSize, SettingValue::Number(99.));
        assert_eq!(font.preview_font_size, 24.0, "the slider's maximum");
        assert_eq!(
            s.with(SettingKey::Theme, SettingValue::Choice("dark".into()))
                .theme,
            "dark"
        );
        // A choice the row does not offer and a value of the wrong kind are
        // ignored. Any named theme is taken (user themes are files).
        assert_eq!(
            s.with(SettingKey::Theme, SettingValue::Choice("  ".into())),
            s
        );
        assert_eq!(
            s.with(SettingKey::Theme, SettingValue::Choice("nord".into()))
                .theme,
            "nord"
        );
        assert_eq!(
            s.with(SettingKey::DefaultView, SettingValue::Choice("neon".into())),
            s
        );
        assert_eq!(s.with(SettingKey::ShowHidden, SettingValue::Number(1.)), s);
        let nav = s.with(SettingKey::NavRefresh, SettingValue::Bool(true));
        assert!(nav.nav_bar_buttons.refresh && nav.nav_bar_buttons.back);
    }

    #[test]
    fn a_file_without_a_layout_theme_migrates_from_the_islands_toggle() {
        let load = |json: &str| {
            let mut s: Settings = serde_json::from_str(json).unwrap();
            s.sanitize();
            s
        };
        assert_eq!(load("{}"), Settings::default());
        assert_eq!(load("{}").layout_theme, "default");
        assert_eq!(
            load(r#"{"floatingIslands":true}"#).layout_theme,
            "floating-islands"
        );
        // An explicit layout wins over the retired toggle.
        assert_eq!(
            load(r#"{"floatingIslands":true,"layoutTheme":"terminal"}"#).layout_theme,
            "terminal"
        );
        // Terminal replaced Hairline Ledger (#2362).
        assert_eq!(
            load(r#"{"layoutTheme":"hairline-ledger"}"#).layout_theme,
            "terminal"
        );
        // The retired Compact layout becomes Default with compact density.
        let compact = load(r#"{"layoutTheme":"compact"}"#);
        assert_eq!(
            (compact.layout_theme.as_str(), compact.compact),
            ("default", true)
        );
        // A built-in choice is mirrored into the retired toggle; a user
        // layout leaves it as it was.
        assert!(!load(r#"{"layoutTheme":"default","floatingIslands":true}"#).floating_islands);
        assert!(load(r#"{"layoutTheme":"floating-islands"}"#).floating_islands);
        assert!(load(r#"{"layoutTheme":"mine.css","floatingIslands":true}"#).floating_islands);
    }

    #[test]
    fn sanitize_repairs_out_of_range_values() {
        let mut s = Settings {
            zoom_level: 9999.,
            sidebar_width: 5.0,
            recent_items_count: 500,
            view_mode: "grid".into(),
            preview_pane_position: "sideways".into(),
            preview_pane_width: 5000.0,
            preview_pane_height: f32::NAN,
            preview_font_size: -3.0,
            theme: " ".into(),
            thumbnail_size: "huge".into(),
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(s.zoom_level, 200.);
        assert_eq!(s.sidebar_width, 180.0);
        assert_eq!(s.recent_items_count, 20);
        assert_eq!(s.view_mode, "details");
        assert_eq!(s.preview_pane_position, "right");
        assert_eq!(s.preview_pane_width, 600.0);
        assert_eq!(s.preview_pane_height, 0.0);
        assert_eq!(s.preview_font_size, 12.0);
        assert_eq!(s.theme, "light");
        assert_eq!(s.thumbnail_size, "small", "an unknown tile size");
        let mut z = Settings::default();
        z.zoom_by(-100.);
        assert_eq!(z.zoom_level, 50.);
        z.zoom_level = 125.5;
        z.zoom_by(10.);
        assert_eq!(z.zoom_level, 135.5, "zoom steps from where it stands");
        z.zoom_level = f64::NAN;
        z.sanitize();
        assert_eq!(z.zoom_level, 100.);
    }

    #[test]
    fn miller_layers_are_bounded_and_a_count_becomes_the_toggle_preference() {
        let mut s = Settings {
            miller_layers: 9,
            miller_layers_preferred: 0,
            miller_width: 2000.0,
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(
            (s.miller_layers, s.miller_layers_preferred, s.miller_width),
            (3, 1, 600.0)
        );
        s.set_miller_layers(2);
        assert_eq!((s.miller_layers, s.miller_layers_preferred), (2, 2));
        s.set_miller_layers(0);
        assert_eq!((s.miller_layers, s.miller_layers_preferred), (0, 2));
        let hide = s.with(SettingKey::MillerHideEmpty, SettingValue::Bool(true));
        assert!(hide.miller_hide_empty);
    }

    #[test]
    fn the_scm_panel_width_keeps_its_bounds_and_round_trips() {
        assert_eq!(Settings::default().scm_panel_width, 280.0);
        for (stored, kept) in [
            (5.0, 200.0),
            (9999.0, 500.0),
            (f32::NAN, 280.0),
            (320.0, 320.0),
        ] {
            let mut s = Settings {
                scm_panel_width: stored,
                ..Settings::default()
            };
            s.sanitize();
            assert_eq!(s.scm_panel_width, kept, "stored {stored}");
        }
        let saved = serde_json::to_value(Settings {
            scm_panel_width: 333.0,
            ..Settings::default()
        })
        .unwrap();
        assert_eq!(saved["scmPanelWidth"], serde_json::json!(333.0));
        let loaded: Settings = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.scm_panel_width, 333.0);
    }
}
