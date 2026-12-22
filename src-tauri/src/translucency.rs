//! Window translucency (#1757): one setting, each platform's own material.
//!
//! The material policy (which OS build gets Vibrancy, Acrylic or Mica, and the
//! setting predicate) is shell-neutral and lives in the platform crate
//! (`explorer_platform::translucency`, #2046). This module maps a material
//! onto Tauri's window effects:
//! - macOS: NSVisualEffectView vibrancy with the `Sidebar` material (#1733).
//! - Windows: acrylic, which `window-vibrancy` draws with the DWM transient
//!   system backdrop, or Mica. DWM drops either backdrop when its window
//!   deactivates, so translucent Windows windows keep their frame active
//!   (`inactive_backdrop`, #1903).
//!
//! Every page learns the result from [`init_script`], and the frontend
//! (`src/lib/domain/translucency.ts`) mirrors the rest: the window effects of
//! a material and the legacy settings rule.

pub use explorer_platform::translucency::{platform_material, translucency_enabled, Material};
use tauri::utils::config::WindowEffectsConfig;
use tauri::utils::{WindowEffect, WindowEffectState};

#[cfg(target_os = "windows")]
mod inactive_backdrop;
#[cfg(target_os = "windows")]
mod live;
#[cfg(target_os = "windows")]
pub use inactive_backdrop::keep_backdrop_while_inactive;

/// The URL parameter a JS-created window's material travels in
/// (`WINDOW_MATERIAL_PARAM` in `domain/translucency.ts`).
const WINDOW_MATERIAL_PARAM: &str = "material";

/// The material a JS-created window was built with, as its creator wrote it
/// into the window's URL (`withWindowMaterial`). `None` for an opaque window
/// (`material=none`) and for a URL that names no known material, such as the
/// Rust-built main window's.
pub fn url_material(url: &tauri::Url) -> Option<Material> {
    url.query_pairs()
        .find(|(key, _)| key == WINDOW_MATERIAL_PARAM)
        .and_then(|(_, value)| Material::from_name(&value))
}

/// Turn the calling window's material on or off while it is open (#1923).
/// Windows only: there everything a window's creation does for a material can
/// be redone on a live window (`live`). `background` is the opaque theme
/// colour an opaque window's webview gets, as at creation.
#[tauri::command]
pub async fn set_window_translucent(
    window: tauri::WebviewWindow,
    translucent: bool,
    background: Option<(u8, u8, u8, u8)>,
) -> Result<(), explorer_platform::error::AppError> {
    #[cfg(target_os = "windows")]
    return live::set(window, translucent, background).await;
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, translucent, background);
        Err(explorer_platform::error::AppError::Other(
            "An open window's translucency can only change on Windows".into(),
        ))
    }
}

/// The macOS window material behind a translucent window (#1733). `Sidebar`,
/// not `UnderWindowBackground`, which looked opaque in dark mode.
/// `tests/domain/translucency.test.ts` reads this constant to keep it equal
/// to the frontend's `MACOS_VIBRANCY_MATERIAL`, so change both together.
pub const MACOS_VIBRANCY_MATERIAL: WindowEffect = WindowEffect::Sidebar;

/// The window effects that draw a material.
pub fn effects(material: Material) -> WindowEffectsConfig {
    match material {
        Material::Vibrancy => WindowEffectsConfig {
            effects: vec![MACOS_VIBRANCY_MATERIAL],
            // Keep the material lit while the window is inactive (the JS
            // `MACOS_VIBRANCY_STATE`).
            state: Some(WindowEffectState::Active),
            ..Default::default()
        },
        Material::Acrylic => WindowEffectsConfig {
            effects: vec![WindowEffect::Acrylic],
            ..Default::default()
        },
        Material::Mica => WindowEffectsConfig {
            effects: vec![WindowEffect::Mica],
            ..Default::default()
        },
    }
}

/// Publishes the platform's material to every page, before its scripts run,
/// as `window.__TRANSLUCENCY_MATERIAL__` (a name, or null for none).
pub fn init_script(material: Option<Material>) -> String {
    define_global("__TRANSLUCENCY_MATERIAL__", material)
}

/// Tells one window's page which material that window was built with, as
/// `window.__WINDOW_MATERIAL__` (null for an opaque window). JS-created
/// windows say the same through their URL (`builtWindowMaterial` in
/// `domain/translucency.ts`).
pub fn window_init_script(material: Option<Material>) -> String {
    define_global("__WINDOW_MATERIAL__", material)
}

fn define_global(name: &str, material: Option<Material>) -> String {
    let value = material.map_or("null".to_string(), |m| format!("\"{}\"", m.name()));
    format!("Object.defineProperty(window, '{name}', {{ value: {value} }});")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_draw_each_material() {
        let vibrancy = effects(Material::Vibrancy);
        assert_eq!(vibrancy.effects, vec![WindowEffect::Sidebar]);
        assert_eq!(vibrancy.state, Some(WindowEffectState::Active));
        assert_eq!(
            effects(Material::Acrylic).effects,
            vec![WindowEffect::Acrylic]
        );
        assert_eq!(effects(Material::Mica).effects, vec![WindowEffect::Mica]);
    }

    #[test]
    fn the_init_script_publishes_the_material() {
        assert_eq!(
            init_script(Some(Material::Acrylic)),
            "Object.defineProperty(window, '__TRANSLUCENCY_MATERIAL__', { value: \"acrylic\" });"
        );
        assert!(init_script(None).contains("{ value: null }"));
        assert_eq!(
            window_init_script(Some(Material::Vibrancy)),
            "Object.defineProperty(window, '__WINDOW_MATERIAL__', { value: \"vibrancy\" });"
        );
        assert!(window_init_script(None).contains("'__WINDOW_MATERIAL__', { value: null }"));
    }

    fn url(text: &str) -> tauri::Url {
        tauri::Url::parse(text).unwrap()
    }

    #[test]
    fn a_js_window_url_names_its_material() {
        for (text, expected) in [
            (
                "http://tauri.localhost/?path=C%3A%5C&material=acrylic",
                Some(Material::Acrylic),
            ),
            (
                "tauri://localhost/?material=mica&warm=1",
                Some(Material::Mica),
            ),
            (
                "tauri://localhost/?material=vibrancy",
                Some(Material::Vibrancy),
            ),
        ] {
            assert_eq!(url_material(&url(text)), expected, "{text}");
        }
    }

    #[test]
    fn opaque_unknown_or_unmarked_urls_name_no_material() {
        for text in [
            "tauri://localhost/?material=none",
            "tauri://localhost/index.html",
            "tauri://localhost/?material=",
            "tauri://localhost/?material=Acrylic",
            "tauri://localhost/?materials=acrylic",
            "tauri://localhost/#material=acrylic",
            "tauri://localhost/?path=%2Fhome%2Fmaterial%3Dacrylic",
        ] {
            assert_eq!(url_material(&url(text)), None, "{text}");
        }
    }
}
