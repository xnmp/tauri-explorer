//! The app's own icon, as Settings offers it (#2316): Sunset, the packaged
//! default, or Classic, the jade folder it replaced.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppIcon {
    #[default]
    Sunset,
    Classic,
}

impl AppIcon {
    pub const ALL: [AppIcon; 2] = [AppIcon::Sunset, AppIcon::Classic];

    /// The value `appIcon` holds in `settings.json`. Sunset was called
    /// "glint" in 0.51.1 to 0.51.2: an unknown value reads as the default,
    /// which it still is (#2353).
    pub fn id(self) -> &'static str {
        match self {
            AppIcon::Sunset => "sunset",
            AppIcon::Classic => "classic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AppIcon::Sunset => "Sunset",
            AppIcon::Classic => "Classic",
        }
    }

    pub fn from_id(id: &str) -> Option<AppIcon> {
        Self::ALL.into_iter().find(|icon| icon.id() == id)
    }
}
