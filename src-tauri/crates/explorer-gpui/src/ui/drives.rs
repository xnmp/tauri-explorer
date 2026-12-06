//! Keeps `AppState::drives` current from the platform (`files::drives`,
//! #2024): the mount table and UDisks on Linux (L:546), `/Volumes` on macOS,
//! drive letters on Windows. On Linux the platform pushes changes (UDisks,
//! the mount-table watch, GVfs; `linux_volumes::init_monitor`), so the poll
//! is a 30 s backstop; elsewhere it polls every 1.5 s, as the WebView's
//! drive store does (`drives.svelte.ts`, A:052).

use std::time::Duration;

use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{App, Window};

use crate::model::platform;
use crate::ui::app_state::AppState;
use crate::ui::workspace::NavigateTo;

const PUSHED_POLL: Duration = Duration::from_secs(30);
const UNPUSHED_POLL: Duration = Duration::from_millis(1500);

/// Starts the drive monitor for this process (the app calls it once).
pub fn start(cx: &mut App) {
    let (changed, mut changes) = futures::channel::mpsc::unbounded::<()>();
    #[cfg(target_os = "linux")]
    {
        platform::install();
        let changed = changed.clone();
        explorer_platform::files::linux_volumes::init_monitor(
            move |_live| {
                let _ = changed.unbounded_send(());
            },
            platform::spawn_detached,
        );
    }
    cx.spawn(async move |cx| loop {
        // Held by the loop: with no monitor (not Linux) the channel must
        // stay open, or `changes.next()` would end at once and spin.
        let _open = &changed;
        let listed = platform::spawn(explorer_platform::files::drives::list()).await;
        cx.update(|cx| match listed {
            Ok(drives) => {
                if AppState::get(cx).drives != drives {
                    cx.global_mut::<AppState>().drives = drives;
                    cx.refresh_windows();
                }
            }
            Err(e) => eprintln!("explorer-gpui: drive list failed: {e}"),
        });
        let poll = if explorer_platform::files::drives::updates_live() {
            PUSHED_POLL
        } else {
            UNPUSHED_POLL
        };
        let timer = cx.background_executor().timer(poll).fuse();
        futures::pin_mut!(timer);
        futures::select! {
            _ = changes.next() => {}
            _ = timer => {}
        }
    })
    .detach();
}

/// Mounts a discovered volume, then opens it in the active pane.
pub fn mount(device: &str, window: &mut Window, cx: &mut App) {
    let device = device.to_string();
    window
        .spawn(cx, async move |cx| {
            let mounted = platform::spawn(explorer_platform::files::drives::mount(device)).await;
            cx.update(|window, cx| match mounted {
                Ok(path) => window.dispatch_action(Box::new(NavigateTo(path)), cx),
                Err(e) => {
                    use gpui_kit::component::WindowExt as _;
                    window.push_notification(
                        gpui_kit::component::notification::Notification::error(format!(
                            "Could not mount the drive: {e}"
                        )),
                        cx,
                    )
                }
            })
            .ok();
        })
        .detach();
}
