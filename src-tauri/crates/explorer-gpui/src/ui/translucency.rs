//! The window's native material (`explorer_platform::translucency`, #1757,
//! #2046) as a GPUI window background: macOS vibrancy and Windows acrylic
//! blur what is behind the window, Windows 11 21H2 uses Mica, and with the
//! setting off, or on Linux and Windows 10 (no material), the window is
//! opaque, as the WebView's is there.
//!
//! A window gets its background when it is built (`ui::window_options`)
//! and keeps it, as its surfaces keep the material's coverage
//! (`ui::layout::window_material`): the WebView fixes a window's material
//! at creation too (#1757).

use explorer_platform::translucency::Material;
use gpui_kit::WindowBackgroundAppearance;

/// The background for `material` (the platform's, if any) with the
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

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_is_always_opaque() {
        let linux = explorer_platform::translucency::platform_material();
        assert_eq!(background(linux, true), B::Opaque);
    }
}
