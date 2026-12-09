//! Helpers shared by the headless UI suites.

pub mod ai;
pub mod github;
pub mod graph;
pub mod layout;
pub mod paint;

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

/// Runs the test scheduler and draws `rounds` times, then, while a file
/// mutation started by the app is still running on the platform runtime
/// (off GPUI's test scheduler, `ui::mutations::settled`), keeps doing so
/// for up to 20 s of real time. A conflict prompt waiting on the test
/// counts as settled.
#[allow(dead_code)] // Not every suite that shares `common` settles through it.
pub fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle, rounds: usize) {
    // Platform workers wake GPUI's scheduler from their own threads.
    cx.executor().allow_parking();
    let pass = |cx: &mut TestAppContext| {
        for _ in 0..rounds {
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
    };
    pass(cx);
    for _ in 0..4000 {
        if cx.update(|cx| explorer_gpui::ui::mutations::settled(cx)) {
            pass(cx);
            if cx.update(|cx| explorer_gpui::ui::mutations::settled(cx)) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
        pass(cx);
    }
    panic!("a file mutation never settled");
}
