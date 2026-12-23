//! Other programs' Open dialogs on Windows (#2357): the setting that
//! registers this app for them, and `tauri-explorer --file-dialog`, the
//! process each one starts to show its picker. `crates/explorer-file-dialog`
//! is the other end.

use gpui_kit::App;

use crate::ui::app_state::AppState;

/// Applies the setting now and whenever it changes.
pub fn follow_setting(cx: &mut App) {
    let mut applied = None;
    let mut apply = move |cx: &mut App| {
        let state = AppState::get(cx);
        let on = state.settings.open_dialog;
        if applied.replace(on) != Some(on) {
            (state.open_dialog)(on);
        }
    };
    apply(cx);
    cx.observe_global::<AppState>(apply).detach();
}

#[cfg(windows)]
pub use win32::{register, requested, serve};

#[cfg(windows)]
mod win32 {
    use std::io::Write as _;

    use gpui_kit::{point, px, size, AnyWindowHandle, App, Bounds, Pixels, QuitMode};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetAncestor, GetWindowRect, IsIconic, SetForegroundWindow,
        SetWindowLongPtrW, ASFW_ANY, GA_ROOT, GWLP_HWNDPARENT,
    };

    use crate::domain::file_dialog::{Reply, Request, FLAG, READY};
    use crate::domain::file_picker::PickerRequest;
    use crate::domain::wire;
    use crate::ui::app_state::AppState;

    /// `AppState::open_dialog` for the running app. One thread registers, in
    /// the order the choices were made.
    pub fn register(on: bool) {
        use std::sync::{mpsc, LazyLock};
        static CHOICES: LazyLock<mpsc::Sender<bool>> = LazyLock::new(|| {
            let (choices, chosen) = mpsc::channel();
            std::thread::spawn(move || {
                let dll = include_bytes!(concat!(env!("OUT_DIR"), "/explorer_file_dialog.dll"));
                for on in chosen {
                    let done = if on {
                        explorer_platform::open_dialog::register(dll)
                    } else {
                        explorer_platform::open_dialog::unregister()
                    };
                    if let Err(e) = done {
                        log::warn!("could not change the Open dialog: {e}");
                    }
                }
            });
            choices
        });
        CHOICES.send(on).ok();
    }

    /// The request this process was started for, if it was for one.
    pub fn requested() -> Option<std::io::Result<Request>> {
        std::env::args_os().any(|a| a == FLAG).then(|| {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            Ok(serde_json::from_str(&line)?)
        })
    }

    fn say(line: &str) {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }

    /// Shows the picker, answers with the choice and quits. Saying nothing
    /// makes the program show Windows' dialog.
    pub fn serve(request: Request, cx: &mut App) {
        // The answer comes as the last window closes.
        cx.set_quit_mode(QuitMode::Explicit);
        let owner = owner_of(request.owner);
        let picker = PickerRequest {
            title: request.title,
            multiple: request.multiple,
            directory: request.directory,
            folder: request
                .folder
                .map(|folder| wire::to_wire(std::path::Path::new(&folder))),
            filters: request.filters,
            ..Default::default()
        }
        .with_filter(request.filter);
        let opened = crate::ui::open_file_picker(picker, owner.and_then(bounds), cx);
        let (answer, window) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                log::warn!("file dialog: {error}");
                return cx.quit();
            }
        };
        let view = crate::ui::workspace_of(window, cx);
        attach(window, owner, cx);
        // Windows does not close the picker with a program that ends.
        let (gone, program) = futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            drop(gone);
        });
        say(READY);
        cx.spawn(async move |cx| {
            use futures::future::{select, Either};
            let Either::Left((answer, _)) = select(answer, program).await else {
                return cx.update(|cx| cx.quit());
            };
            let paths = answer.ok().flatten().unwrap_or_default();
            let filter = cx.update(|cx| {
                view.and_then(|view| Some(view.read(cx).picking()?.filter))
                    .unwrap_or_default()
            });
            // A name the reply cannot carry leaves the choice to Windows.
            let paths: Option<Vec<String>> = paths
                .iter()
                .map(|path| wire::native(path).into_os_string().into_string().ok())
                .collect();
            let reply = paths.map(|paths| Reply { paths, filter });
            // SAFETY: lets the program take the focus back.
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            if let Some(Ok(reply)) = reply.map(|r| serde_json::to_string(&r)) {
                say(&reply);
            }
            // After the choice's own entry in the recent files.
            cx.update(AppState::refresh_history).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// The top-level window the dialog belongs to.
    fn owner_of(handle: isize) -> Option<HWND> {
        // SAFETY: takes any handle; a stale one has no root.
        let root = unsafe { GetAncestor(handle as HWND, GA_ROOT) };
        (!root.is_null()).then_some(root)
    }

    /// Where the owner is, to centre over it.
    fn bounds(owner: HWND) -> Option<Bounds<Pixels>> {
        let mut rect = RECT::default();
        // SAFETY: `rect` outlives the call.
        let scale = unsafe {
            if IsIconic(owner) != 0 || GetWindowRect(owner, &mut rect) == 0 {
                return None;
            }
            // The monitor's: an owner that ignores scaling says 96.
            let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
            let (mut x, mut y) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x as f32 / 96.
        };
        let at = |v: i32| px(v as f32 / scale);
        Some(Bounds {
            origin: point(at(rect.left), at(rect.top)),
            size: size(at(rect.right - rect.left), at(rect.bottom - rect.top)),
        })
    }

    /// Keeps the picker above its owner, with no taskbar button of its own,
    /// and brings it to the front.
    fn attach(window: AnyWindowHandle, owner: Option<HWND>, cx: &mut App) {
        let _ = window.update(cx, |_, window, _| {
            let Ok(RawWindowHandle::Win32(handle)) =
                HasWindowHandle::window_handle(window).map(|h| h.as_raw())
            else {
                return;
            };
            let hwnd = handle.hwnd.get() as HWND;
            // SAFETY: both windows exist; a stale owner makes the call fail.
            unsafe {
                if let Some(owner) = owner {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize);
                }
                SetForegroundWindow(hwnd);
            }
        });
    }
}
