//! Applies the app icon setting to the running app (#2316): each window's
//! icon and the user's shortcuts on Windows, the Dock's on macOS, the user's
//! launcher entry on Linux (#2408). The packaged icon stays Sunset.

use gpui_kit::*;

use crate::domain::app_icon::AppIcon;
use crate::ui::app_state::AppState;

/// Where the icon is shown. [`AppState::app_icon`] holds it, so tests change
/// no icon on the machine they run on.
pub trait Host {
    /// Shows `icon` for the app as a whole.
    fn app(&self, _icon: AppIcon) {}
    /// Shows `icon` on one window.
    fn window(&self, _icon: AppIcon, _window: &Window) {}
}

/// Shows nothing anywhere.
pub struct Nowhere;
impl Host for Nowhere {}

/// The icon the settings choose.
pub fn chosen(cx: &App) -> AppIcon {
    AppIcon::from_id(&AppState::get(cx).settings.app_icon).unwrap_or_default()
}

/// Applies the setting now and whenever it changes.
pub fn follow_setting(cx: &mut App) {
    let mut applied = None;
    let mut apply = move |cx: &mut App| {
        let icon = chosen(cx);
        if applied.replace(icon) == Some(icon) {
            return;
        }
        AppState::get(cx).app_icon.app(icon);
        for window in cx.windows() {
            window.update(cx, |_, window, cx| dress(window, cx)).ok();
        }
    };
    apply(cx);
    cx.observe_global::<AppState>(apply).detach();
}

/// Gives one window the chosen icon; every new window gets it as it opens.
pub fn dress(window: &Window, cx: &App) {
    AppState::get(cx).app_icon.window(chosen(cx), window);
}

/// The desktop the app runs on.
pub struct Desktop;

#[cfg(target_os = "linux")]
impl Host for Desktop {
    fn app(&self, icon: AppIcon) {
        let Some(data) = dirs::data_dir() else { return };
        // The base directory specification's default for an unset or empty one.
        let system = std::env::var_os("XDG_DATA_DIRS")
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let system: Vec<_> = std::env::split_paths(&system).collect();
        if let Err(e) = crate::model::app_icon::sync_desktop(&data, &system, icon) {
            log::warn!("could not change the app icon: {e}");
        }
    }
}

#[cfg(target_os = "macos")]
impl Host for Desktop {
    fn app(&self, icon: AppIcon) {
        use objc2::{AnyThread as _, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let image = match icon {
            // No image of our own: AppKit goes back to the bundle's icon.
            AppIcon::Sunset => None,
            AppIcon::Classic => NSImage::initWithData(
                NSImage::alloc(),
                &NSData::with_bytes(include_bytes!("../../../../icons/classic/macos.png")),
            ),
        };
        // SAFETY: called on the main thread with an image or nil.
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(image.as_deref()) };
    }
}

#[cfg(windows)]
impl Host for Desktop {
    /// The shortcuts, which an installed app's taskbar button is drawn from
    /// the next time the app opens (#2335). One thread changes them, in the
    /// order the choices were made.
    fn app(&self, icon: AppIcon) {
        use std::sync::{mpsc, LazyLock};
        static CHOICES: LazyLock<mpsc::Sender<u16>> = LazyLock::new(|| {
            let (choices, chosen) = mpsc::channel();
            std::thread::spawn(move || {
                chosen
                    .iter()
                    .for_each(explorer_platform::app_shortcuts::show_icon)
            });
            choices
        });
        // The resource ids `build.rs` embeds.
        let resource = match icon {
            AppIcon::Sunset => 2,
            AppIcon::Classic => 3,
        };
        CHOICES.send(resource).ok();
    }
    fn window(&self, icon: AppIcon, window: &Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        // `Window::window_handle` is GPUI's own handle, so name the trait's.
        if let Ok(RawWindowHandle::Win32(handle)) =
            HasWindowHandle::window_handle(window).map(|h| h.as_raw())
        {
            win32::set_window_icon(handle.hwnd.get() as _, icon);
        }
    }
}

#[cfg(windows)]
mod win32 {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, PostMessageW, HICON, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR,
        SM_CXICON, SM_CXSMICON, WM_SETICON,
    };

    use crate::domain::app_icon::AppIcon;

    thread_local! {
        /// Windows keep using an icon after they are given it, so each is
        /// made once per size and lives as long as the process.
        static ICONS: RefCell<HashMap<(&'static str, i32), HICON>> = RefCell::default();
    }

    fn handle(icon: AppIcon, size: i32) -> HICON {
        ICONS.with_borrow_mut(|icons| {
            *icons.entry((icon.id(), size)).or_insert_with(|| {
                let png = crate::model::app_icon::png(icon, size as u32);
                // SAFETY: `png` is one whole icon image; 0x00030000 is the
                // only format version Windows defines.
                unsafe {
                    CreateIconFromResourceEx(
                        png.as_ptr(),
                        png.len() as u32,
                        1,
                        0x0003_0000,
                        size,
                        size,
                        LR_DEFAULTCOLOR,
                    )
                }
            })
        })
    }

    /// Alt+Tab, and the taskbar for an app with no shortcut, draw the big icon,
    /// the title bar the small.
    /// Posted, not sent: GPUI may be inside this window's update.
    pub fn set_window_icon(hwnd: HWND, icon: AppIcon) {
        // SAFETY: plain calls on a window of this thread.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
                let made = handle(icon, GetSystemMetricsForDpi(metric, dpi));
                if made.is_null() {
                    log::warn!("could not make the {} window icon", icon.id());
                    continue;
                }
                PostMessageW(hwnd, WM_SETICON, kind as usize, made as isize);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, SendMessageW, MSG,
            PM_REMOVE, WM_GETICON, WS_OVERLAPPED,
        };

        /// A real, never shown window answers `WM_GETICON` with the icon it
        /// was given, for both sizes and after a change.
        #[test]
        fn a_window_carries_the_chosen_icon() {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            // SAFETY: a system class, no parent, menu, module or parameter.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    10,
                    10,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            let shown = |icon: AppIcon| {
                set_window_icon(hwnd, icon);
                // SAFETY: this thread's own queue and window.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut message, hwnd, 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&message);
                    }
                    [ICON_BIG, ICON_SMALL]
                        .map(|kind| SendMessageW(hwnd, WM_GETICON, kind as usize, 0))
                }
            };
            let sunset = shown(AppIcon::Sunset);
            let classic = shown(AppIcon::Classic);
            assert!(sunset.iter().chain(&classic).all(|icon| *icon != 0));
            assert!(sunset[0] != classic[0] && sunset[1] != classic[1]);
            assert_eq!(shown(AppIcon::Sunset), sunset, "back to the same icons");
            unsafe { DestroyWindow(hwnd) };
        }
    }
}
