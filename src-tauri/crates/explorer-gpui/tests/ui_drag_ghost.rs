//! The drag image an entry drag carries (USER-3, `createDragGhost` in
//! `use-pointer-drag.svelte.ts`): a single drag shows the entry's picture
//! over its name; a multi-drag fans up to three copies of the picture with
//! an accent count badge over "N items". The pointer sits on the ghost's
//! (30, 30), scaled with the zoom, in every view that drags entries.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, InputEvent as _,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    _config_dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

const FILES: [&str; 5] = ["a.md", "b.md", "c.md", "d.md", "e.md"];

fn fixture(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for f in FILES {
        fs::write(root.join(f), "x").unwrap();
    }
    fs::create_dir_all(root.join("alpha/beta")).unwrap();
    // A file link without an extension to an HTML page: it wears the
    // page's icon.
    #[cfg(unix)]
    {
        fs::write(root.join("page.html"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("page.html"), root.join("pagelink")).unwrap();
    }
    let start = s(&root);
    let config_dir = tempfile::tempdir().unwrap();
    let config = explorer_gpui::domain::wire::canonicalize(config_dir.path()).unwrap();
    let handle = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        settings(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1100.), px(700.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
        .0
    });
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    let fx = Fixture {
        _dir: dir,
        _config_dir: config_dir,
        root,
        handle,
    };
    common::settle(cx, fx.handle, 3);
    fx
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    common::settle(cx, fx.handle, 3);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn entry_id(fx: &Fixture, name: &str) -> SharedString {
    SharedString::from(format!("entry-{}", s(&fx.root.join(name))))
}

/// Presses at `from` and moves, button held, to `to` without releasing:
/// the drag stays live, its ghost drawn.
fn hold_drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| {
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
    for step in 1..=3 {
        let f = step as f32 / 3.;
        send(
            cx,
            moved(
                point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
                true,
            ),
        );
    }
    common::settle(cx, fx.handle, 3);
}

/// Ends the live drag without a drop (the drag is app-wide: the next
/// fixture's window would draw it).
fn end_drag(cx: &mut TestAppContext, fx: &Fixture) {
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

/// Every text painted inside the element `id`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> Vec<String> {
    let id = ElementId::from(id);
    cx.update_window(fx.handle, move |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&id))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn close(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 0.6
}

/// The pointer is on the ghost's hotspot: (30, 30) design px from its
/// top-left, scaled by `zoom`; where the WebView centres the ghost on a
/// pointer drag (macOS, Windows), on its centre.
fn assert_hotspot(ghost: Bounds<Pixels>, pointer: Point<Pixels>, zoom: f32, ctx: &str) {
    use explorer_gpui::domain::drag_ghost::Placement;
    let off = pointer - ghost.origin;
    let (x, y) = match Placement::NATIVE {
        Placement::Hotspot => (px(30. * zoom), px(30. * zoom)),
        Placement::Centred => (ghost.size.width / 2., ghost.size.height / 2.),
    };
    assert!(
        close(off.x, x) && close(off.y, y),
        "{ctx}: pointer at {off:?} of the ghost, want {x:?}x{y:?}"
    );
}

/// Every icon painted inside the ghost, by element id.
#[cfg(unix)]
fn ghost_icons(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let ghost = ElementId::from("drag-ghost");
    cx.update_window(fx.handle, move |_, w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .iter()
            .filter(|e| e.path().contains(&ghost))
            .filter_map(|e| match e.path().last() {
                Some(ElementId::Name(n)) if n.starts_with("icon-") => Some(n.to_string()),
                _ => None,
            })
            .collect()
    })
    .unwrap()
}

/// The pointer is on the ghost's centre (`translate(-50%, -50%)`).
fn assert_centred(ghost: Bounds<Pixels>, pointer: Point<Pixels>, ctx: &str) {
    let c = ghost.center();
    assert!(
        close(c.x, pointer.x) && close(c.y, pointer.y),
        "{ctx}: ghost centre {c:?}, pointer {pointer:?}"
    );
}

/// "a single drag shows the row's icon plus its name" in Details, List and
/// Tiles: one picture the size of the view's icon box over the name, no
/// stack or badge, translucent, with the pointer on its (30, 30).
#[gpui_kit::test]
fn a_single_drag_shows_the_picture_over_the_name_in_every_view(cx: &mut TestAppContext) {
    for (view, icon_box) in [
        (CommandId::ViewDetails, 22.),
        (CommandId::ViewList, 22.),
        (CommandId::ViewTiles, 48.),
    ] {
        let fx = fixture(cx, |_| {});
        run(cx, &fx, view);
        let row = find(cx, &fx, entry_id(&fx, "c.md")).expect("row drawn");
        let from = row.center();
        let to = from + point(px(40.), px(30.));
        hold_drag(cx, &fx, from, to);
        let ghost = find(cx, &fx, "drag-ghost").unwrap_or_else(|| panic!("{view:?}: a ghost"));
        assert_hotspot(ghost, to, 1., &format!("{view:?}"));
        let picture = find(cx, &fx, "drag-ghost-picture").expect("the picture");
        assert!(
            close(picture.size.width, px(icon_box)) && close(picture.size.height, px(icon_box)),
            "{view:?}: picture {:?}, want the view's {icon_box}px icon box",
            picture.size
        );
        let label = find(cx, &fx, "drag-ghost-label").expect("the label");
        assert!(
            label.top() >= picture.bottom(),
            "{view:?}: name below the picture"
        );
        // Centred in the 8px-padded column, at most 120px wide.
        assert!(close(picture.left(), ghost.center().x - px(icon_box / 2.)));
        assert!(close(picture.top(), ghost.top() + px(8.)));
        assert!(ghost.size.width <= px(120.5), "{view:?}: {:?}", ghost.size);
        assert_eq!(texts_in(cx, &fx, "drag-ghost-label"), ["c.md"]);
        assert!(
            find(cx, &fx, "drag-ghost-stack").is_none(),
            "{view:?}: no stack"
        );
        assert!(
            find(cx, &fx, "drag-ghost-badge").is_none(),
            "{view:?}: no badge"
        );
        end_drag(cx, &fx);
    }
}

/// "a multi-drag shows a fanned stack of up to 3 icon copies ... with an
/// accent count badge and the label 'N items'": five selected files drag
/// as three copies (left 8+5i, top 8-4i in the 44×40 stack), a badge
/// reading 5 and "5 items", in every view.
#[gpui_kit::test]
fn a_five_item_drag_fans_three_copies_with_a_count_badge(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, |_| {});
        run(cx, &fx, view);
        let first = entry_id(&fx, "a.md");
        cx.update_window(fx.handle, |_, w, cx| w.click(first, cx))
            .unwrap();
        let last = entry_id(&fx, "e.md");
        cx.update_window(fx.handle, |_, w, cx| {
            w.click_with_options(
                last,
                gpui_kit::test::ClickOptions::new().with_modifiers(Modifiers::shift()),
                cx,
            )
        })
        .unwrap();
        common::settle(cx, fx.handle, 3);
        let row = find(cx, &fx, entry_id(&fx, "c.md")).expect("row drawn");
        let to = row.center() + point(px(40.), px(30.));
        hold_drag(cx, &fx, row.center(), to);
        let ghost = find(cx, &fx, "drag-ghost").unwrap_or_else(|| panic!("{view:?}: a ghost"));
        assert_hotspot(ghost, to, 1., &format!("{view:?}"));
        let stack = find(cx, &fx, "drag-ghost-stack").expect("the stack");
        assert!(close(stack.size.width, px(44.)) && close(stack.size.height, px(40.)));
        for i in 0..3usize {
            let copy = find(cx, &fx, ("drag-ghost-copy", i))
                .unwrap_or_else(|| panic!("{view:?}: copy {i}"));
            let want = point(px(8. + 5. * i as f32), px(8. - 4. * i as f32));
            let at = copy.origin - stack.origin;
            assert!(
                close(at.x, want.x) && close(at.y, want.y),
                "{view:?}: copy {i} at {at:?}, want {want:?}"
            );
        }
        assert!(
            find(cx, &fx, ("drag-ghost-copy", 3usize)).is_none(),
            "{view:?}: three copies only"
        );
        // The outer copies are turned ±6°: each draws its picture on the
        // canvas that holds the turned corners, centred on its box; the
        // middle copy is upright.
        for i in 0..3usize {
            let copy = find(cx, &fx, ("drag-ghost-copy", i)).unwrap();
            let turned = cx
                .update_window(fx.handle, |_, w, _| {
                    w.within(("drag-ghost-copy", i))
                        .try_find("drag-ghost-turned")
                        .map(|e| e.bounds())
                })
                .unwrap();
            match (i, turned) {
                (1, None) => {}
                (1, Some(_)) => panic!("{view:?}: the middle copy is upright"),
                (_, None) => panic!("{view:?}: copy {i} is not turned"),
                (_, Some(t)) => {
                    assert!(
                        t.size.width > px(16.5),
                        "{view:?}: copy {i} canvas {:?}",
                        t.size
                    );
                    let (a, b) = (t.center(), copy.center());
                    assert!(
                        close(a.x, b.x) && close(a.y, b.y),
                        "{view:?}: copy {i} centred"
                    );
                }
            }
        }
        assert!(find(cx, &fx, "drag-ghost-picture").is_none());
        let badge = find(cx, &fx, "drag-ghost-badge").expect("the badge");
        assert!(close(badge.size.height, px(18.)) && badge.size.width >= px(17.5));
        assert!(
            close(badge.right(), stack.right() + px(6.)),
            "{view:?}: badge right"
        );
        assert!(
            close(badge.bottom(), stack.bottom() + px(4.)),
            "{view:?}: badge bottom"
        );
        assert_eq!(texts_in(cx, &fx, "drag-ghost-badge"), ["5"]);
        assert_eq!(texts_in(cx, &fx, "drag-ghost-label"), ["5 items"]);
        end_drag(cx, &fx);
    }
}

/// Under `--zoom` the whole ghost scales, and the pointer stays on the
/// same point of it.
#[gpui_kit::test]
fn the_ghost_and_its_hotspot_scale_with_the_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.zoom_level = 150.);
    run(cx, &fx, CommandId::ViewDetails);
    let row = find(cx, &fx, entry_id(&fx, "c.md")).expect("row drawn");
    // The row runs past the window's edge at this zoom: press near its
    // start.
    let from = point(row.left() + px(80.), row.center().y);
    let to = from + point(px(40.), px(30.));
    hold_drag(cx, &fx, from, to);
    let ghost = find(cx, &fx, "drag-ghost").expect("a ghost");
    assert_hotspot(ghost, to, 1.5, "zoom 150%");
    let picture = find(cx, &fx, "drag-ghost-picture").expect("the picture");
    assert!(close(picture.size.width, px(33.)), "{:?}", picture.size);
}

/// A Miller column entry drags with the same ghost: its folder glyph over
/// its name.
#[gpui_kit::test]
fn a_miller_entry_drags_its_folder_and_name(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let alpha = entry_id(&fx, "alpha");
    cx.update_window(fx.handle, |_, w, cx| w.double_click(alpha, cx))
        .unwrap();
    common::settle(cx, fx.handle, 3);
    run(cx, &fx, CommandId::MillerLayers2);
    let id = SharedString::from(format!("miller-entry-{}", s(&fx.root.join("alpha"))));
    let entry = find(cx, &fx, id).expect("Miller entry drawn");
    let to = entry.center() + point(px(30.), px(40.));
    hold_drag(cx, &fx, entry.center(), to);
    let ghost = find(cx, &fx, "drag-ghost").expect("a ghost");
    assert_hotspot(ghost, to, 1., "Miller");
    let picture = find(cx, &fx, "drag-ghost-picture").expect("the folder glyph");
    assert!(close(picture.size.width, px(16.)), "{:?}", picture.size);
    assert_eq!(texts_in(cx, &fx, "drag-ghost-label"), ["alpha"]);
}

/// USER-3b: on macOS and Windows the WebView's pointer drag centres the
/// ghost on the pointer (`translate(-50%, -50%)`), single or stacked, at
/// any zoom; Linux keeps its `setDragImage(ghost, 30, 30)`.
#[gpui_kit::test]
fn on_macos_and_windows_the_ghost_is_centred_on_the_pointer(cx: &mut TestAppContext) {
    for zoom in [100., 150.] {
        for multi in [false, true] {
            let fx = fixture(cx, |s| s.zoom_level = zoom);
            cx.update(|cx| {
                explorer_gpui::ui::pane::drag_ghost::place_ghosts(
                    explorer_gpui::domain::drag_ghost::Placement::Centred,
                    cx,
                )
            });
            run(cx, &fx, CommandId::ViewTiles);
            if multi {
                let first = entry_id(&fx, "a.md");
                cx.update_window(fx.handle, |_, w, cx| w.click(first, cx))
                    .unwrap();
                let last = entry_id(&fx, "e.md");
                cx.update_window(fx.handle, |_, w, cx| {
                    w.click_with_options(
                        last,
                        gpui_kit::test::ClickOptions::new().with_modifiers(Modifiers::shift()),
                        cx,
                    )
                })
                .unwrap();
                common::settle(cx, fx.handle, 3);
            }
            let row = find(cx, &fx, entry_id(&fx, "c.md")).expect("tile drawn");
            let to = row.center() + point(px(40.), px(30.));
            hold_drag(cx, &fx, row.center(), to);
            let ghost = find(cx, &fx, "drag-ghost").expect("a ghost");
            assert_centred(ghost, to, &format!("zoom {zoom} multi {multi}"));
            end_drag(cx, &fx);
        }
    }
}

/// DEVSYNC-4: a file link's ghost wears its target's icon, not the icon of
/// its own extensionless name.
#[cfg(unix)]
#[gpui_kit::test]
fn a_dragged_file_link_wears_its_targets_icon(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, |_| {});
        run(cx, &fx, view);
        let row = find(cx, &fx, entry_id(&fx, "pagelink")).expect("the link is drawn");
        let from = row.center();
        hold_drag(cx, &fx, from, from + point(px(40.), px(30.)));
        assert_eq!(texts_in(cx, &fx, "drag-ghost-label"), ["pagelink"]);
        let icons = ghost_icons(cx, &fx);
        assert!(
            icons.iter().any(|i| i == "icon-html"),
            "{view:?}: the web-document icon, got {icons:?}"
        );
        end_drag(cx, &fx);
    }
}

/// PIX-4(p): the ghost is sized to its content as the WebView's
/// `position: fixed` one is, so a label narrower than the 120px column
/// shows whole beside a narrower picture: run 4 clipped "photo-17.png" to
/// "photo…" and "36 items" to "36 it…" at the picture's width.
#[gpui_kit::test]
fn the_ghosts_label_shows_whole_beside_a_narrower_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    run(cx, &fx, CommandId::ViewDetails);
    let drag_label = |cx: &mut TestAppContext, label: &str, picture: &'static str| {
        let row = find(cx, &fx, entry_id(&fx, "c.md")).expect("row drawn");
        hold_drag(
            cx,
            &fx,
            row.center(),
            row.center() + point(px(40.), px(30.)),
        );
        assert_eq!(texts_in(cx, &fx, "drag-ghost-label"), [label]);
        let shown = find(cx, &fx, "drag-ghost-label").expect("the label");
        let picture = find(cx, &fx, picture).expect("the picture");
        // The test font's 0.6em glyphs, less the body's slight tracking.
        let text = px(label.chars().count() as f32 * 13. * 0.6 * 0.95);
        assert!(picture.size.width < text, "{label}: a narrower picture");
        assert!(
            shown.size.width >= text,
            "{label}: the label {:?} holds its text",
            shown.size
        );
        end_drag(cx, &fx);
    };
    drag_label(cx, "c.md", "drag-ghost-picture");
    run(cx, &fx, CommandId::SelectAll);
    let count = fs::read_dir(&fx.root).unwrap().count();
    drag_label(cx, &format!("{count} items"), "drag-ghost-stack");
}
