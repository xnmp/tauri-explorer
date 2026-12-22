//! Change an open Windows window between opaque and translucent (#1923).
//!
//! Tauri's `transparent` is a creation-time attribute, but on Windows it only
//! stands for three things, and each can be redone on a live window:
//! - tao enables DWM blur-behind with an empty region, which makes DWM honour
//!   the window's alpha;
//! - wry gives WebView2 a zero-alpha default background;
//! - the client area is filled with zeros. tao has no class brush, so a
//!   window that merely loses its background colour keeps the old one painted
//!   under the material; black fills it with zero alpha.
//!
//! The material itself is a DWM attribute (`set_effects`), kept drawn while
//! the window is inactive by `inactive_backdrop`.

use explorer_platform::error::AppError;
use tauri::window::Color;
use tauri::WebviewWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};

use super::inactive_backdrop::{keep_backdrop_while_inactive, release_inactive_backdrop};
use super::{effects, platform_material, Material};

/// Resolves once the native side has changed, so the page can restyle over a
/// window that is ready for it.
pub async fn set(
    window: WebviewWindow,
    translucent: bool,
    background: Option<(u8, u8, u8, u8)>,
) -> Result<(), AppError> {
    let material = match platform_material().filter(|m| m.is_windows_backdrop()) {
        Some(material) => translucent.then_some(material),
        None => return Err(AppError::Other("Windows offers no window material".into())),
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = send.send(apply(&target, material, background.map(Color::from)));
        })
        .map_err(failed)?;
    receive.await.map_err(failed)?.map_err(failed)
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::Other(format!(
        "Could not change the window's translucency: {error}"
    ))
}

/// Runs on the UI thread, where Tauri applies each of these at once.
fn apply(
    window: &WebviewWindow,
    material: Option<Material>,
    background: Option<Color>,
) -> Result<(), Failure> {
    let hwnd = window.hwnd()?;
    match material {
        Some(material) => {
            honour_alpha(hwnd, true)?;
            window.set_effects(effects(material))?;
            keep_backdrop_while_inactive(&window.as_ref().window());
            window.set_background_color(Some(Color(0, 0, 0, 0)))?;
        }
        None => {
            // Cover the material before it goes.
            window.set_background_color(background)?;
            release_inactive_backdrop(&window.as_ref().window());
            window.set_effects(None)?;
            honour_alpha(hwnd, false)?;
        }
    }
    Ok(())
}

/// What tao does for a window created `transparent`, and its inverse.
fn honour_alpha(hwnd: HWND, enable: bool) -> windows::core::Result<()> {
    // SAFETY: `hwnd` is a live window; the region outlives the call, which
    // copies it, and is deleted once.
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        let blur = if enable {
            DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: true.into(),
                hRgnBlur: region,
                ..Default::default()
            }
        } else {
            // DWM rejects a region when disabling (E_INVALIDARG).
            DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                ..Default::default()
            }
        };
        let result = DwmEnableBlurBehindWindow(hwnd, &blur);
        let _ = DeleteObject(region.into());
        result
    }
}
