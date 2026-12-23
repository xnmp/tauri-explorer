//! The window's native material (`explorer_platform::translucency`, #1757,
//! #2046) as a GPUI window background: macOS vibrancy and Windows acrylic
//! blur what is behind the window, Windows 11 21H2 uses Mica. Linux has no
//! native material, but GPUI can ask for a blurred background there: the
//! window goes transparent and the compositor blurs what is behind it
//! (Hyprland's `decoration:blur`, KDE; GNOME shows it unblurred). With the
//! setting off, or on Windows 10, the window is opaque.
//!
//! A window gets its background when it is built (`ui::window_options`).
//! Windows windows also follow later changes of the Translucency setting
//! while open (`changes_while_open`, #1923); macOS windows keep the material
//! they were built with (#1757).

use explorer_platform::translucency::Material;
use gpui_kit::WindowBackgroundAppearance;

/// The material this shell puts behind a translucent window: the
/// platform's, or on Linux the compositor's blur, which draws as the generic
/// material (the `[data-material]` coverage rules without acrylic's or
/// Mica's extras), as macOS vibrancy does. The WebView keeps Linux opaque.
pub fn shell_material() -> Option<Material> {
    explorer_platform::translucency::platform_material()
        .or(cfg!(target_os = "linux").then_some(Material::Vibrancy))
}

/// Whether an open window can gain or lose `material` while open (#1923).
pub fn changes_while_open(material: Option<Material>) -> bool {
    matches!(material, Some(Material::Acrylic | Material::Mica))
}

/// The background for `material` (the shell's, if any) with the
/// setting `enabled`.
pub fn background(material: Option<Material>, enabled: bool) -> WindowBackgroundAppearance {
    match material.filter(|_| enabled) {
        None => WindowBackgroundAppearance::Opaque,
        Some(Material::Vibrancy | Material::Acrylic) => WindowBackgroundAppearance::Blurred,
        Some(Material::Mica) => WindowBackgroundAppearance::MicaBackdrop,
    }
}

#[cfg(test)]
mod tests {
    use super::background;
    use explorer_platform::translucency::{windows_material, Material};
    use gpui_kit::WindowBackgroundAppearance as B;

    #[test]
    fn each_material_maps_to_its_backdrop_and_off_is_opaque() {
        assert!(!super::changes_while_open(None));
        assert!(!super::changes_while_open(Some(Material::Vibrancy)));
        assert!(super::changes_while_open(Some(Material::Acrylic)));
        assert!(super::changes_while_open(Some(Material::Mica)));
        assert_eq!(
            background(Some(Material::Vibrancy), true),
            B::Blurred,
            "macOS"
        );
        assert_eq!(
            background(Some(Material::Acrylic), true),
            B::Blurred,
            "Win 11 22H2+"
        );
        assert_eq!(
            background(Some(Material::Mica), true),
            B::MicaBackdrop,
            "Win 11 21H2"
        );
        for m in [
            None,
            Some(Material::Vibrancy),
            Some(Material::Acrylic),
            Some(Material::Mica),
        ] {
            assert_eq!(
                background(m, false),
                B::Opaque,
                "{m:?} with the setting off"
            );
        }
        assert_eq!(
            background(None, true),
            B::Opaque,
            "Linux / Windows 10: no material"
        );
        assert_eq!(
            background(windows_material(19045), true),
            B::Opaque,
            "Windows 10 builds have none"
        );
        assert_eq!(background(windows_material(22000), true), B::MicaBackdrop);
        assert_eq!(background(windows_material(26100), true), B::Blurred);
    }

    /// Linux has no native material: the window goes transparent and the
    /// compositor blurs what is behind it (Hyprland's `decoration:blur`,
    /// KDE), so the setting is offered there too.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_blurs_through_the_compositor_when_the_setting_is_on() {
        let linux = super::shell_material();
        assert_eq!(background(linux, true), B::Blurred);
        assert_eq!(background(linux, false), B::Opaque);
    }
}
