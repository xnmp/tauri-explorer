//! Keeps `AppState::drives` current from the platform (`files::drives`,
//! #2024): the mount table and UDisks on Linux (L:546), `/Volumes` on macOS,
//! drive letters on Windows. On Linux the platform pushes changes (UDisks,
//! the mount-table watch, GVfs; `linux_volumes::init_monitor`), so the poll
//! is a 30 s backstop; elsewhere it polls every 1.5 s, as the WebView's
//! drive store does (`drives.svelte.ts`, A:052).

use std::time::Duration;

use explorer_platform::files::drives::Drive;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{App, Window};

use crate::model::platform;
use crate::ui::app_state::AppState;
use crate::ui::workspace::NavigateTo;

const PUSHED_POLL: Duration = Duration::from_secs(30);
const UNPUSHED_POLL: Duration = Duration::from_millis(1500);

/// Starts the drive monitor for this process (the app calls it once).
pub fn start(cx: &mut App) {
    let changed = follow(cx, poll, || {
        platform::spawn(explorer_platform::files::drives::list())
    });
    cx.global_mut::<AppState>().drives_refresh = Some(changed.clone());
    #[cfg(target_os = "linux")]
    {
        platform::install();
        explorer_platform::files::linux_volumes::init_monitor(
            move |_live| {
                let _ = changed.unbounded_send(());
            },
            platform::spawn_detached,
        );
    }
    #[cfg(not(target_os = "linux"))]
    drop(changed);
}

fn poll() -> Duration {
    if explorer_platform::files::drives::updates_live() {
        PUSHED_POLL
    } else {
        UNPUSHED_POLL
    }
}

/// Keeps `AppState::drives` equal to `list`'s answer: lists at once, then
/// again on each send to the returned channel (an insert or eject) and
/// after every `poll()` as a backstop.
pub fn follow<F, Fut, E>(
    cx: &mut App,
    poll: fn() -> Duration,
    list: F,
) -> futures::channel::mpsc::UnboundedSender<()>
where
    F: Fn() -> Fut + 'static,
    Fut: std::future::Future<Output = Result<Vec<Drive>, E>> + 'static,
    E: std::fmt::Display,
{
    let (changed, mut changes) = futures::channel::mpsc::unbounded::<()>();
    // Held by the loop: with no monitor (not Linux) the channel must stay
    // open, or `changes.next()` would end at once and spin.
    let open = changed.clone();
    cx.spawn(async move |cx| loop {
        let _open = &open;
        let listed = list().await;
        cx.update(|cx| match listed {
            Ok(drives) => {
                if AppState::get(cx).drives != drives {
                    cx.global_mut::<AppState>().drives = drives;
                    cx.refresh_windows();
                }
            }
            Err(e) => eprintln!("explorer-gpui: drive list failed: {e}"),
        });
        let timer = cx.background_executor().timer(poll()).fuse();
        futures::pin_mut!(timer);
        futures::select! {
            _ = changes.next() => {}
            _ = timer => {}
        }
    })
    .detach();
    changed
}

/// Mounts a discovered volume, then opens it in the active pane. While it
/// runs the volume is in `AppState::mounting`; a second request for it
/// does nothing. `settled` runs when the mount ends, either way (#2232).
pub fn mount(
    device: &str,
    window: &mut Window,
    cx: &mut App,
    settled: impl FnOnce(&mut App) + 'static,
) {
    let device = device.to_string();
    if !cx.global_mut::<AppState>().mounting.insert(device.clone()) {
        return;
    }
    let work = (AppState::get(cx).drive_mounter)(device.clone());
    window
        .spawn(cx, async move |cx| {
            let mounted = work.await;
            cx.update(|window, cx| {
                cx.global_mut::<AppState>().mounting.remove(&device);
                settled(cx);
                match mounted {
                    Ok(path) => {
                        let state = cx.global_mut::<AppState>();
                        if let Some(drive) = state
                            .drives
                            .iter_mut()
                            .find(|d| d.device_id.as_deref() == Some(device.as_str()))
                        {
                            drive.path = Some(path.clone());
                        }
                        if let Some(refresh) = state.drives_refresh.clone() {
                            let _ = refresh.unbounded_send(());
                        }
                        cx.refresh_windows();
                        window.dispatch_action(Box::new(NavigateTo(path)), cx);
                    }
                    Err(e) => {
                        if let Some(refresh) = AppState::get(cx).drives_refresh.clone() {
                            let _ = refresh.unbounded_send(());
                        }
                        window.dispatch_action(
                            Box::new(crate::ui::workspace::ShowToast(
                                crate::ui::pane::ToastKind::Error,
                                format!("Could not mount the drive: {e}"),
                            )),
                            cx,
                        );
                    }
                }
            })
            .ok();
        })
        .detach();
}
