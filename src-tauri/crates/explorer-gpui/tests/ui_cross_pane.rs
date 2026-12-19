//! `e2e/cross-pane-selection.spec.ts` (LB:cross-pane-selection) and
//! TraceExplorer #31 (L:trace-31-cross-pane-selection): a Ctrl press in
//! the other pane toggles its row there and leaves the active pane, keys
//! and focus included, where it was; plain, Shift and right presses
//! activate their pane and change only its selection. In every view.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers,
    MouseButton, Point, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    _config_dir: TempDir,
    pictures: PathBuf,
    vacation: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    /// Pane A, at `pictures`, active with photo1 and photo2 selected.
    a: Entity<PaneView>,
    /// Pane B, at `pictures/vacation`, nothing selected.
    b: Entity<PaneView>,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn run(cx: &mut TestAppContext, handle: AnyWindowHandle, id: CommandId) {
    cx.dispatch_action(handle, Run::keys(id));
    common::settle(cx, handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// A press and release on `path`'s row with `modifiers`.
fn click(
    cx: &mut TestAppContext,
    fx: &Fixture,
    path: &Path,
    button: MouseButton,
    modifiers: Modifiers,
) {
    let id = format!("entry-{}", s(path));
    let at = cx
        .update_window(fx.handle, |_, w, _| {
            let b = w.find(id.clone()).bounds();
            Point::new(b.left() + px(12.), b.center().y)
        })
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button,
                position: at,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseUpEvent {
                button,
                position: at,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    settle(cx, fx);
}

fn ctrl() -> Modifiers {
    Modifiers {
        control: true,
        ..Default::default()
    }
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Default::default()
    }
}

/// The file names `pane` has selected, in listing order.
fn selected(cx: &mut TestAppContext, pane: &Entity<PaneView>) -> Vec<String> {
    pane.read_with(cx, |p, _| {
        p.state
            .selected_entries()
            .into_iter()
            .map(|(path, _)| path.rsplit('/').next().unwrap().to_string())
            .collect()
    })
}

fn active_is(cx: &mut TestAppContext, fx: &Fixture, pane: &Entity<PaneView>) -> bool {
    fx.ws
        .read_with(cx, |ws, _| ws.active_pane().entity_id() == pane.entity_id())
}

fn holds_focus(cx: &mut TestAppContext, fx: &Fixture, pane: &Entity<PaneView>) -> bool {
    let pane = pane.clone();
    cx.update_window(fx.handle, |_, w, cx| pane.read(cx).holds_focus(w, cx))
        .unwrap()
}

/// The spec's `beforeEach`: two panes in `view`, A at Pictures with photo2
/// clicked and photo1 Ctrl-clicked (A active), B at its vacation folder.
fn fixture(cx: &mut TestAppContext, view: CommandId) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let pictures = root.join("Pictures");
    let vacation = pictures.join("vacation");
    fs::create_dir_all(&vacation).unwrap();
    for name in ["photo1.jpg", "photo2.jpg", "notes.txt"] {
        fs::write(pictures.join(name), "x").unwrap();
    }
    for name in ["beach.jpg", "sunset.png"] {
        fs::write(vacation.join(name), "x").unwrap();
    }
    let config_dir = tempfile::tempdir().unwrap();
    let config = explorer_gpui::domain::wire::canonicalize(config_dir.path()).unwrap();
    let start = s(&pictures);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1400.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    common::settle(cx, handle, 3);
    let a = ws.read_with(cx, |ws, _| ws.active_pane());
    run(cx, handle, CommandId::SplitRight);
    let b = ws.read_with(cx, |ws, _| ws.active_pane());
    assert_ne!(a.entity_id(), b.entity_id());
    let target = s(&vacation);
    b.update(cx, |p, cx| p.navigate(&target, cx));
    common::settle(cx, handle, 3);
    b.update(cx, |p, cx| {
        p.state.selection.clear();
        cx.notify();
    });
    run(cx, handle, view);
    let fx = Fixture {
        _dir: dir,
        _config_dir: config_dir,
        pictures,
        vacation,
        handle,
        ws,
        a,
        b,
    };
    let (photo1, photo2) = (
        fx.pictures.join("photo1.jpg"),
        fx.pictures.join("photo2.jpg"),
    );
    click(cx, &fx, &photo2, MouseButton::Left, Modifiers::default());
    run(cx, handle, view);
    click(cx, &fx, &photo1, MouseButton::Left, ctrl());
    assert!(active_is(cx, &fx, &fx.a.clone()));
    assert!(selected(cx, &fx.b.clone()).is_empty());
    fx
}

const VIEWS: [CommandId; 3] = [
    CommandId::ViewDetails,
    CommandId::ViewList,
    CommandId::ViewTiles,
];

#[gpui_kit::test]
fn ctrl_click_selects_and_toggles_across_panes_while_keeping_focus(cx: &mut TestAppContext) {
    for view in VIEWS {
        let fx = fixture(cx, view);
        let (a, b) = (fx.a.clone(), fx.b.clone());
        let (beach, sunset) = (
            fx.vacation.join("beach.jpg"),
            fx.vacation.join("sunset.png"),
        );
        click(cx, &fx, &sunset, MouseButton::Left, ctrl());
        click(cx, &fx, &beach, MouseButton::Left, ctrl());
        assert!(active_is(cx, &fx, &a), "{view:?}: A stays active");
        assert!(holds_focus(cx, &fx, &a), "{view:?}: and keeps the keys");
        assert!(!holds_focus(cx, &fx, &b), "{view:?}");
        assert_eq!(selected(cx, &a), ["photo1.jpg", "photo2.jpg"], "{view:?}");
        assert_eq!(selected(cx, &b), ["beach.jpg", "sunset.png"], "{view:?}");
        click(cx, &fx, &beach, MouseButton::Left, ctrl());
        assert_eq!(selected(cx, &b), ["sunset.png"], "{view:?}: toggled off");
        assert!(active_is(cx, &fx, &a), "{view:?}");
        // Keys reach the active pane only.
        keys(cx, &fx, "ctrl-a");
        assert_eq!(
            selected(cx, &a).len(),
            4,
            "{view:?}: vacation and three files"
        );
        assert_eq!(selected(cx, &b), ["sunset.png"], "{view:?}");
        keys(cx, &fx, "escape");
        assert!(selected(cx, &a).is_empty(), "{view:?}");
        assert_eq!(selected(cx, &b), ["sunset.png"], "{view:?}");
    }
}

#[gpui_kit::test]
fn a_plain_click_moves_focus_and_replaces_only_the_target_pane_s_selection(
    cx: &mut TestAppContext,
) {
    for view in VIEWS {
        let fx = fixture(cx, view);
        let (a, b) = (fx.a.clone(), fx.b.clone());
        click(
            cx,
            &fx,
            &fx.vacation.join("beach.jpg"),
            MouseButton::Left,
            ctrl(),
        );
        click(
            cx,
            &fx,
            &fx.vacation.join("sunset.png"),
            MouseButton::Left,
            Modifiers::default(),
        );
        assert!(active_is(cx, &fx, &b), "{view:?}");
        assert!(holds_focus(cx, &fx, &b), "{view:?}");
        assert_eq!(selected(cx, &b), ["sunset.png"], "{view:?}");
        assert_eq!(selected(cx, &a), ["photo1.jpg", "photo2.jpg"], "{view:?}");
    }
}

#[gpui_kit::test]
fn shift_and_right_clicks_activate_the_target_pane(cx: &mut TestAppContext) {
    for view in VIEWS {
        let fx = fixture(cx, view);
        let (a, b) = (fx.a.clone(), fx.b.clone());
        click(
            cx,
            &fx,
            &fx.vacation.join("beach.jpg"),
            MouseButton::Left,
            ctrl(),
        );
        click(
            cx,
            &fx,
            &fx.vacation.join("sunset.png"),
            MouseButton::Left,
            shift(),
        );
        assert!(active_is(cx, &fx, &b), "{view:?}: Shift activates");
        assert_eq!(selected(cx, &b), ["beach.jpg", "sunset.png"], "{view:?}");
        assert_eq!(selected(cx, &a), ["photo1.jpg", "photo2.jpg"], "{view:?}");

        let fx = fixture(cx, view);
        let (a, b) = (fx.a.clone(), fx.b.clone());
        click(
            cx,
            &fx,
            &fx.vacation.join("beach.jpg"),
            MouseButton::Right,
            Modifiers::default(),
        );
        assert!(active_is(cx, &fx, &b), "{view:?}: a right press activates");
        let menu = cx
            .update_window(fx.handle, |_, w, _| w.try_find("popup-menu").is_some())
            .unwrap();
        assert!(menu, "{view:?}: the file's menu opens");
        assert_eq!(selected(cx, &b), ["beach.jpg"], "{view:?}");
        assert_eq!(selected(cx, &a), ["photo1.jpg", "photo2.jpg"], "{view:?}");
        keys(cx, &fx, "escape");
    }
}

/// With focus nowhere (the WebView's `document.body`), a Ctrl press in
/// the other pane returns the keys to the active pane.
#[gpui_kit::test]
fn focus_returns_to_the_active_pane_when_nothing_held_it(cx: &mut TestAppContext) {
    for view in VIEWS {
        let fx = fixture(cx, view);
        let (a, b) = (fx.a.clone(), fx.b.clone());
        cx.update_window(fx.handle, |_, w, cx| w.blur(cx)).unwrap();
        assert!(!holds_focus(cx, &fx, &a));
        click(
            cx,
            &fx,
            &fx.vacation.join("beach.jpg"),
            MouseButton::Left,
            ctrl(),
        );
        assert_eq!(selected(cx, &b), ["beach.jpg"], "{view:?}");
        assert!(active_is(cx, &fx, &a), "{view:?}");
        assert!(holds_focus(cx, &fx, &a), "{view:?}");
        keys(cx, &fx, "ctrl-a");
        assert_eq!(selected(cx, &a).len(), 4, "{view:?}");
        assert_eq!(selected(cx, &b), ["beach.jpg"], "{view:?}");
    }
}
