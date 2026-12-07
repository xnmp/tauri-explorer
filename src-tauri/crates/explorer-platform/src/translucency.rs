//! Window translucency policy (#1757, #2046): which native material, if any,
//! a translucent window uses on this OS, and whether the user's settings ask
//! for one. Shell-neutral: the Tauri app maps a [`Material`] onto its
//! `WindowEffect`s (`src-tauri/src/translucency.rs`), the GPUI shell onto its
//! window background appearance.
//!
//! - macOS: NSVisualEffectView vibrancy (#1733).
//! - Windows 11 22H2+ (build 22523+): acrylic, drawn with the DWM transient
//!   system backdrop. Earlier builds only have the legacy accent-policy
//!   acrylic, which lags while a window is dragged or resized, so they use
//!   Mica instead.
//! - Windows 11 before that (build 22000+): Mica.
//! - Windows 10, Linux: no material; the setting is hidden.

use serde_json::Value;

/// A native window material, named as the frontend names it
/// (`src/lib/domain/translucency.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Vibrancy,
    Acrylic,
    Mica,
}

impl Material {
    pub fn name(self) -> &'static str {
        match self {
            Material::Vibrancy => "vibrancy",
            Material::Acrylic => "acrylic",
            Material::Mica => "mica",
        }
    }

    /// The material `name` names, exactly as [`Material::name`] spells it.
    pub fn from_name(name: &str) -> Option<Self> {
        [Material::Vibrancy, Material::Acrylic, Material::Mica]
            .into_iter()
            .find(|material| material.name() == name)
    }

    /// Whether this is a Windows DWM system backdrop. Those go solid when the
    /// window deactivates unless the window keeps its frame active (#1903).
    /// macOS vibrancy stays lit through its own active state instead.
    pub fn is_windows_backdrop(self) -> bool {
        matches!(self, Material::Acrylic | Material::Mica)
    }
}

/// First Windows build whose acrylic uses the DWM system backdrop.
pub const WINDOWS_SYSTEM_BACKDROP_BUILD: u32 = 22523;
/// First Windows 11 build (Mica).
pub const WINDOWS_MICA_BUILD: u32 = 22000;

/// The material a Windows build offers, if any.
pub fn windows_material(build: u32) -> Option<Material> {
    if build >= WINDOWS_SYSTEM_BACKDROP_BUILD {
        Some(Material::Acrylic)
    } else if build >= WINDOWS_MICA_BUILD {
        Some(Material::Mica)
    } else {
        None
    }
}

/// The material this platform offers, if any.
pub fn platform_material() -> Option<Material> {
    #[cfg(target_os = "macos")]
    {
        Some(Material::Vibrancy)
    }
    #[cfg(target_os = "windows")]
    {
        windows_material(windows_version::OsVersion::current().build)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Whether the user's settings ask for a translucent window. A settings.json
/// the frontend has not migrated yet still carries the pre-#1757 keys, so the
/// first launch after an upgrade reads them the way the migration will
/// (`legacyTranslucency` in `domain/translucency.ts`). Anything but `true`
/// counts as off.
pub fn translucency_enabled(settings: Option<&Value>) -> bool {
    let Some(settings) = settings else {
        return false;
    };
    match settings.get("translucency") {
        Some(value) => value.as_bool() == Some(true),
        None => legacy_enabled(settings),
    }
}

fn legacy_enabled(settings: &Value) -> bool {
    settings.get("macOsVibrancy").and_then(Value::as_bool) == Some(true)
        || matches!(
            settings.get("windowsBackdrop").and_then(Value::as_str),
            Some("mica" | "acrylic")
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn windows_builds_pick_their_material() {
        assert_eq!(windows_material(19045), None, "Windows 10");
        assert_eq!(windows_material(22000), Some(Material::Mica));
        assert_eq!(windows_material(22522), Some(Material::Mica));
        assert_eq!(windows_material(22523), Some(Material::Acrylic));
        assert_eq!(windows_material(26100), Some(Material::Acrylic));
    }

    #[test]
    fn the_setting_wins_over_legacy_keys() {
        let on = json!({ "translucency": true, "macOsVibrancy": false });
        let off = json!({ "translucency": false, "windowsBackdrop": "acrylic" });
        assert!(translucency_enabled(Some(&on)));
        assert!(!translucency_enabled(Some(&off)));
    }

    #[test]
    fn unmigrated_settings_read_the_legacy_keys() {
        for (settings, expected) in [
            (json!({ "macOsVibrancy": true }), true),
            (
                json!({ "macOsVibrancy": true, "vibrancyBlur": false }),
                true,
            ),
            (json!({ "windowsBackdrop": "mica" }), true),
            (json!({ "windowsBackdrop": "acrylic" }), true),
            (json!({ "windowsBackdrop": "off" }), false),
            (json!({ "macOsVibrancy": "yes" }), false),
            (json!({}), false),
        ] {
            assert_eq!(
                translucency_enabled(Some(&settings)),
                expected,
                "{settings}"
            );
        }
    }

    #[test]
    fn malformed_or_missing_settings_stay_opaque() {
        assert!(!translucency_enabled(None));
        assert!(!translucency_enabled(Some(
            &json!({ "translucency": "true" })
        )));
        assert!(!translucency_enabled(Some(&json!([true]))));
    }

    #[test]
    fn only_windows_system_backdrops_need_an_active_frame() {
        assert!(Material::Acrylic.is_windows_backdrop());
        assert!(Material::Mica.is_windows_backdrop());
        assert!(!Material::Vibrancy.is_windows_backdrop());
    }

    #[test]
    fn material_names_round_trip_exactly() {
        for material in [Material::Vibrancy, Material::Acrylic, Material::Mica] {
            assert_eq!(Material::from_name(material.name()), Some(material));
        }
        for name in ["", "none", "Acrylic", "glass"] {
            assert_eq!(Material::from_name(name), None, "{name}");
        }
    }
}
