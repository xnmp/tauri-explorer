//! What the settings dialog's dropdowns offer, `(value, label)`.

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
pub const DOUBLE_CLICK_OPTIONS: &[(&str, &str)] = &[("open", "Open"), ("preview", "Large Preview")];
/// The New Pane Layout dropdown (`PaneLayoutMode`).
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
