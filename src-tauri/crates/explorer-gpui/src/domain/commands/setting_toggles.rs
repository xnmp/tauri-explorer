//! Which setting each of the palette's toggles flips.

use super::CommandId;
use crate::domain::settings::SettingKey;

/// Palette commands that flip one boolean setting (`TOGGLE_SETTINGS`,
/// A:032). Commands with an arm of their own in the window's dispatcher run
/// that; the rest flip the setting through [`setting_toggle`].
pub const SETTING_TOGGLES: &[(CommandId, SettingKey)] = {
    use CommandId as C;
    use SettingKey as K;
    &[
        (C::ToggleSidebar, K::ShowSidebar),
        (C::ToggleHidden, K::ShowHidden),
        (C::ToggleWindowControls, K::ShowWindowControls),
        (C::ToggleAddressBar, K::ShowAddressBar),
        (C::ToggleFolderTitle, K::ShowFolderTitle),
        (C::ToggleNewTabHome, K::NewTabHome),
        (C::ToggleDimUnfocusedPanes, K::DimUnfocusedPanes),
        (C::TogglePreviewInfo, K::ShowPreviewInfo),
        (C::ToggleStatusBar, K::ShowStatusBar),
        (C::ToggleGitStatus, K::GitStatus),
        (C::ToggleTileNames, K::TileNames),
        (C::ToggleRowThumbnails, K::RowThumbnails),
        (C::ToggleCompact, K::Compact),
        (C::ToggleMillerHideEmpty, K::MillerHideEmpty),
        (C::ToggleMillerFolderPeek, K::MillerFolderPeek),
        (C::ToggleFolderSizes, K::FolderSizes),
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
pub fn setting_toggle(id: CommandId) -> Option<SettingKey> {
    SETTING_TOGGLES
        .iter()
        .find(|(c, _)| *c == id)
        .map(|(_, k)| *k)
}
