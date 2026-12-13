//! Helpers shared by the headless UI suites.
//!
//! Including this module runs [`sandbox`]'s constructor before `main`: the
//! binary gets private XDG homes in the temp directory, on its fixtures'
//! filesystem, so nothing a test trashes can reach the user's trash. Any
//! suite that can trash, delete or write user data must `mod common;`.

pub mod ai;
pub mod github;
pub mod graph;
pub mod layout;
pub mod paint;
pub mod sandbox;

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

/// Runs the test scheduler and draws `rounds` frames, then, while a file
/// mutation or a blocking job (a listing, a watch registration) started by
/// the app is still running on the platform runtime (off GPUI's test
/// scheduler, `ui::mutations::settled`), keeps doing so for up to 20 s of
/// real time. A conflict prompt or a registration stalled or hung by the
/// test counts as settled.
#[allow(dead_code)] // Not every suite that shares `common` settles through it.
pub fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle, rounds: usize) {
    // Platform workers wake GPUI's scheduler from their own threads.
    cx.executor().allow_parking();
    let pass = |cx: &mut TestAppContext| {
        for _ in 0..rounds {
            cx.run_until_parked();
            // A frame runs the callbacks queued for it, then draws, as
            // the platform's frame source does.
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx)
            })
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
    panic!("platform work never settled");
}

/// Drags with the left button from `from` to `to` (window px) in six
/// moves, as the platform delivers a pointer drag.
#[allow(dead_code)] // Not every suite that shares `common` drags.
pub fn drag(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    from: gpui_kit::Point<gpui_kit::Pixels>,
    to: gpui_kit::Point<gpui_kit::Pixels>,
) {
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(handle, |_, w, cx| {
            w.dispatch_event(e, cx);
        })
        .unwrap();
    };
    let moved = |position, held: bool| {
        MouseMoveEvent {
            position,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    send(cx, moved(from, false));
    send(
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=6 {
        let f = step as f32 / 6.;
        let at = gpui_kit::point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, moved(at, true));
    }
    send(
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}
