//! The app's own icon, as Settings offers it (#2316): Glint, the packaged
//! default, or Classic, the jade folder it replaced.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppIcon {
    #[default]
    Glint,
    Classic,
}

impl AppIcon {
    pub const ALL: [AppIcon; 2] = [AppIcon::Glint, AppIcon::Classic];

    /// The value `appIcon` holds in `settings.json`.
    pub fn id(self) -> &'static str {
        match self {
            AppIcon::Glint => "glint",
            AppIcon::Classic => "classic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AppIcon::Glint => "Glint",
            AppIcon::Classic => "Classic",
        }
    }

    pub fn from_id(id: &str) -> Option<AppIcon> {
        Self::ALL.into_iter().find(|icon| icon.id() == id)
    }
}
