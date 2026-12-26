//! Sidebar bookmark drag and drop (AUD-2; `FilesSidebarView.svelte`,
//! `use-sidebar-drag.svelte.ts`, `bookmark-drop-hint-layout.spec.ts`):
//! user bookmarks reorder, folders dropped on Bookmarks pin, files dropped
//! on a bookmark row move into its folder (L:675, R:comp-25), the hint
//! states the action for the dragged kind (R:domain-07) without moving the
//! rows (#2019), and Recent rows drag to be pinned (A:067) or, on a pane, opened.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use common::layout::{self, Axis, Role};
use explorer_gpui::model::store::Store;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::WorkspaceView;
#[cfg(target_os = "linux")]
use gpui_kit::test::TestEventExt as _;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, CursorStyle, ElementId, Entity,
    InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    store: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn wire(p: &Path) -> String {
    common::wire(p)
}

const BOOKMARKS: [&str; 3] = ["alpha", "beta", "gamma"];

/// A window over root/{Downloads, alpha, beta, gamma, delta, recent,
/// notes.txt}: Downloads is the system row (`side-Bookmarks-0`), alpha,
/// beta and gamma the user bookmarks (rows 1-3), `recent` the one Recent
/// row.
fn fixture(cx: &mut TestAppContext, sidebar_width: f32, zoom: f64) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["Downloads", "alpha", "beta", "gamma", "delta", "recent"] {
        fs::create_dir(root.join(d)).unwrap();
    }
    fs::write(root.join("notes.txt"), "notes").unwrap();
    let config = root.join(".config");
    fs::create_dir(&config).unwrap();
    let store = config.join("gpui-state.json");
    let start = wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store.clone()));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.sidebar_width = sidebar_width;
        state.settings.zoom_level = zoom;
        state.settings.show_hidden = false;
        for b in BOOKMARKS {
            state.store.add_bookmark(&wire(&root.join(b)));
        }
        state
            .store
            .record_access(&wire(&root.join("recent")), AppState::now_ms());
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1100.), px(720.)),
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
    let fx = Fixture {
        _dir: dir,
        root,
        store,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn send(cx: &mut TestAppContext, fx: &Fixture, e: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(e, cx);
    })
    .unwrap();
}

fn moved(at: Point<Pixels>, held: bool) -> gpui_kit::PlatformInput {
    MouseMoveEvent {
        position: at,
        pressed_button: held.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }
    .to_platform_input()
}

/// Presses at `from` and moves, button held, to `to`: the drag stays live.
fn hold(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    send(cx, fx, moved(from, false));
    send(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    move_to(cx, fx, from, to);
}

/// Moves the held pointer from `from` to `to` in three steps.
fn move_to(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    for step in 1..=3 {
        let f = step as f32 / 3.;
        let at = gpui_kit::point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, fx, moved(at, true));
    }
    settle(cx, fx);
}

fn release(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    send(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    settle(cx, fx);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn at(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<Pixels> {
    find(cx, fx, SharedString::from(id.to_string())).unwrap_or_else(|| panic!("{id} drawn"))
}

fn entry(fx: &Fixture, name: &str) -> String {
    format!("entry-{}", wire(&fx.root.join(name)))
}

/// The id of the Bookmarks row labelled `label`.
fn row(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> String {
    (0..12)
        .map(|i| format!("side-Bookmarks-{i}"))
        .find(|id| {
            let id = ElementId::from(SharedString::from(id.clone()));
            cx.update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .any(|t| t.path().contains(&id) && t.text() == label)
            })
            .unwrap()
        })
        .unwrap_or_else(|| panic!("a {label} row"))
}

/// Where a drag grabs a box: inside its left end, which a Details row
/// wider than its pane keeps in view.
fn grab(b: Bounds<Pixels>) -> Point<Pixels> {
    gpui_kit::point(b.left() + px(120.), b.center().y)
}

/// The Bookmarks hint's text, if one is shown.
fn hint(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    let id = ElementId::from("bookmarks-drop-hint");
    cx.update_window(fx.handle, move |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.path().contains(&id))
            .map(|t| t.text().to_string())
    })
    .unwrap()
}

fn bookmarks(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| AppState::get(cx).store.bookmarks.clone())
}

fn names(fx: &Fixture, names: &[&str]) -> Vec<String> {
    names.iter().map(|n| wire(&fx.root.join(n))).collect()
}

fn cursor(cx: &mut TestAppContext) -> Option<CursorStyle> {
    cx.update(|cx| cx.active_drag_cursor_style())
}

fn accent(cx: &mut TestAppContext) -> gpui_kit::Hsla {
    cx.update(|cx| Tokens::get(cx).c(|t| t.accent))
}

/// The Bookmarks section's and its rows' boxes.
fn sidebar_boxes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Bounds<Pixels>> {
    let mut ids = vec!["side-header-Bookmarks".to_string()];
    ids.extend((0..10).map(|i| format!("side-Bookmarks-{i}")));
    ids.into_iter()
        .filter_map(|id| find(cx, fx, SharedString::from(id)))
        .collect()
}

/// Whether row `id` paints the `.drop-target` ring: an inset 2px accent
/// shadow over its box.
fn ringed(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let row = at(cx, fx, id);
    let accent = accent(cx);
    let (shadows, scale) = cx
        .update_window(fx.handle, |_, w, _| (w.painted_shadows(), w.scale_factor()))
        .unwrap();
    shadows.iter().any(|sh| {
        let b = sh.bounds;
        sh.inset.as_bool()
            && common::paint::same(sh.color, accent)
            && (b.origin.y.0 / scale - f32::from(row.top())).abs() < 1.0
            && (b.size.height.0 / scale - f32::from(row.size.height)).abs() < 1.0
    })
}

/// The opacity the icon inside `row` was painted at.
fn icon_opacity(cx: &mut TestAppContext, fx: &Fixture, row: Bounds<Pixels>) -> Option<f32> {
    let (images, scale) = cx
        .update_window(fx.handle, |_, w, _| (w.painted_images(), w.scale_factor()))
        .unwrap();
    images
        .iter()
        .find(|i| {
            let c = i.bounds.center();
            row.contains(&gpui_kit::point(px(c.x.0 / scale), px(c.y.0 / scale)))
        })
        .map(|i| i.opacity)
}

/// `refreshHover`'s `isNoOpDropPath`: a bookmark whose folder already
/// holds every dragged file lights no ring (the section's hint stays), and
/// a drop there changes nothing; another bookmark is ringed as usual.
#[gpui_kit::test]
fn a_bookmark_already_holding_the_files_is_not_ringed(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let root = wire(&fx.root);
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.add_bookmark(&root);
        })
    });
    settle(cx, &fx);
    let home_row = row(cx, &fx, fx.root.file_name().unwrap().to_str().unwrap());
    let home = at(cx, &fx, &home_row);
    let beta_row = row(cx, &fx, "beta");
    let beta = at(cx, &fx, &beta_row);
    let listed = fs::read_dir(&fx.root).unwrap().count();
    let notes = grab(at(cx, &fx, &entry(&fx, "notes.txt")));
    hold(cx, &fx, notes, beta.center());
    assert!(ringed(cx, &fx, &beta_row), "another folder is ringed");
    move_to(cx, &fx, beta.center(), home.center());
    assert!(!ringed(cx, &fx, &home_row), "its own folder is not");
    assert_eq!(hint(cx, &fx).as_deref(), Some("MOVE TO BOOKMARK"));
    release(cx, &fx, home.center());
    assert!(fx.root.join("notes.txt").is_file(), "nothing moved");
    assert_eq!(
        fs::read_dir(&fx.root).unwrap().count(),
        listed,
        "and nothing was copied beside it"
    );
}

/// `bookmark-reorder` (`FilesSidebarView.svelte`'s `handleBookmarkDrop`):
/// a user bookmark dragged onto another takes its place. While it is
/// dragged it stands at half opacity, the row it would land on shows the
/// 2px accent line above it, and the cursor is not `not-allowed` over the
/// bookmarks; the order is saved. The bookmarks are found by path at the
/// drop, so an edit of the order during the drag (another window, the
/// config watch) moves the dragged one, not whatever took its old place.
#[gpui_kit::test]
fn a_bookmark_dragged_onto_another_takes_its_place_and_is_saved(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let alpha_row = row(cx, &fx, "alpha");
    let alpha = at(cx, &fx, &alpha_row);
    let gamma = {
        let id = row(cx, &fx, "gamma");
        at(cx, &fx, &id)
    };
    assert_eq!(icon_opacity(cx, &fx, alpha), Some(1.0));
    hold(cx, &fx, alpha.center(), gamma.center());
    assert!(
        find(cx, &fx, "drag-ghost").is_some(),
        "the entry ghost follows"
    );
    assert_eq!(
        icon_opacity(cx, &fx, alpha),
        Some(0.5),
        "the dragged row stands at half opacity"
    );
    assert_eq!(icon_opacity(cx, &fx, gamma), Some(1.0), "the others do not");
    let line = find(cx, &fx, "bookmark-insert-line").expect("the insertion line");
    assert!(
        (f32::from(line.top()) - (f32::from(gamma.top()) - 2.)).abs() < 0.5,
        "the line is the 2px band above the target row: {line:?} vs {gamma:?}"
    );
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let band = gpui_kit::point(f32::from(gamma.center().x), f32::from(gamma.top()) - 1.);
    assert!(
        matches!(common::paint::top_paint(&quads, scale, band),
            Some(common::paint::Paint::Solid(c)) if common::paint::same(c, accent(cx))),
        "the band above the target row is painted in the accent"
    );
    assert_eq!(
        cursor(cx),
        Some(CursorStyle::Move),
        "a reorder shows the move cursor (`dropEffect: move`)"
    );
    assert_eq!(hint(cx, &fx), None, "a reorder shows no pin hint");
    let status = gpui_kit::point(px(600.), px(715.));
    move_to(cx, &fx, gamma.center(), status);
    assert_eq!(
        cursor(cx),
        Some(CursorStyle::OperationNotAllowed),
        "outside Bookmarks and the panes"
    );
    move_to(cx, &fx, status, gamma.center());
    // Another writer swaps the first two; gamma's row stays where it was.
    cx.update(|cx| AppState::update_store(cx, |s| s.bookmarks.swap(0, 1)));
    settle(cx, &fx);
    release(cx, &fx, gamma.center());

    assert_eq!(bookmarks(cx), names(&fx, &["beta", "gamma", "alpha"]));
    assert!(
        find(cx, &fx, "bookmark-insert-line").is_none(),
        "the line goes"
    );
    assert_eq!(
        Store::load(&fx.store).bookmarks,
        names(&fx, &["beta", "gamma", "alpha"]),
        "the order is saved"
    );
    assert!(fx.root.join("alpha").is_dir(), "a reorder moves no folder");
}

/// L:675, R:comp-25, R:domain-07, #2019: a folder dragged over Bookmarks
/// says `Drop to pin` over the section and over a bookmark row alike, and
/// pins without moving; a file says `Drop not allowed` over the section
/// and `Move to bookmark` over a row, and dropped on the row moves into its
/// folder. The outline and hint leave every row where it was.
#[gpui_kit::test]
fn folders_pin_and_files_move_into_a_bookmark_with_the_hint_for_their_kind(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx, 240., 100.);
    let before = sidebar_boxes(cx, &fx);
    let header = at(cx, &fx, "side-header-Bookmarks");
    let beta_row = row(cx, &fx, "beta");
    let beta = at(cx, &fx, &beta_row);
    let delta = grab(at(cx, &fx, &entry(&fx, "delta")));

    hold(cx, &fx, delta, header.center());
    assert_eq!(hint(cx, &fx).as_deref(), Some("DROP TO PIN"));
    assert!(
        find(cx, &fx, "bookmarks-drop-outline").is_some(),
        "the outline"
    );
    assert_eq!(
        sidebar_boxes(cx, &fx),
        before,
        "the hint moves no row (#2019)"
    );
    let hint_box = at(cx, &fx, "bookmarks-drop-hint");
    assert!(
        hint_box.top() >= header.top() && hint_box.bottom() <= header.bottom(),
        "the hint lies inside its header: {hint_box:?} vs {header:?}"
    );
    move_to(cx, &fx, header.center(), beta.center());
    assert_eq!(
        hint(cx, &fx).as_deref(),
        Some("DROP TO PIN"),
        "a folder over a bookmark row still pins"
    );
    assert!(ringed(cx, &fx, &beta_row), "the row under it is ringed");
    let alpha_row = row(cx, &fx, "alpha");
    assert!(!ringed(cx, &fx, &alpha_row), "and no other");
    assert_eq!(sidebar_boxes(cx, &fx), before);
    release(cx, &fx, beta.center());
    assert_eq!(
        bookmarks(cx),
        names(&fx, &["alpha", "beta", "gamma", "delta"]),
        "pinned"
    );
    assert!(fx.root.join("delta").is_dir(), "pinning moves nothing");
    assert!(!fx.root.join("beta/delta").exists());
    assert_eq!(hint(cx, &fx), None, "the hint goes with the drag");
    assert!(find(cx, &fx, "bookmarks-drop-outline").is_none());

    let notes = grab(at(cx, &fx, &entry(&fx, "notes.txt")));
    let header = at(cx, &fx, "side-header-Bookmarks");
    hold(cx, &fx, notes, header.center());
    assert_eq!(hint(cx, &fx).as_deref(), Some("DROP NOT ALLOWED"));
    release(cx, &fx, header.center());
    assert!(
        fx.root.join("notes.txt").is_file(),
        "the section takes no file"
    );
    assert_eq!(bookmarks(cx).len(), 4, "nor bookmarks it");

    let notes = grab(at(cx, &fx, &entry(&fx, "notes.txt")));
    let beta = {
        let id = row(cx, &fx, "beta");
        at(cx, &fx, &id)
    };
    hold(cx, &fx, notes, beta.center());
    assert_eq!(hint(cx, &fx).as_deref(), Some("MOVE TO BOOKMARK"));
    release(cx, &fx, beta.center());
    assert!(
        fx.root.join("beta/notes.txt").is_file(),
        "moved into the bookmark"
    );
    assert!(!fx.root.join("notes.txt").exists(), "a plain drop moves");
    assert_eq!(bookmarks(cx).len(), 4, "a file is never bookmarked");

    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, t)| *k == ToastKind::Info && t.starts_with("Moved")),
        "{toasts:?}"
    );
}

/// A:067, `use-sidebar-drag.svelte.ts`: a Recent folder drags onto
/// Bookmarks to be pinned, with the `copy` cursor there; over a pane, a folder in
/// its list included, it opens in a new one (#2369), since Recent is a
/// shortcut, not authority to move its folder.
#[gpui_kit::test]
fn a_recent_folder_pins_on_bookmarks_and_never_moves(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let recent = at(cx, &fx, "side-Recent-0");
    let alpha = grab(at(cx, &fx, &entry(&fx, "alpha")));
    hold(cx, &fx, recent.center(), alpha);
    assert_eq!(cursor(cx), Some(CursorStyle::Arrow));
    release(cx, &fx, alpha);
    let opened = (fx.ws).read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(opened, wire(&fx.root.join("recent")), "in a new pane");
    assert!(fx.root.join("recent").is_dir(), "the folder stays");
    assert!(!fx.root.join("alpha/recent").exists());
    assert_eq!(bookmarks(cx).len(), 3, "nothing pinned");

    let recent = at(cx, &fx, "side-Recent-0");
    let header = at(cx, &fx, "side-header-Bookmarks");
    hold(cx, &fx, recent.center(), header.center());
    assert_eq!(cursor(cx), Some(CursorStyle::DragCopy));
    assert_eq!(hint(cx, &fx).as_deref(), Some("DROP TO PIN"));
    release(cx, &fx, header.center());
    assert_eq!(
        bookmarks(cx),
        names(&fx, &["alpha", "beta", "gamma", "recent"])
    );
    assert!(fx.root.join("recent").is_dir());
}

/// A system folder, a mounted drive and the Recycle Bin drag to a pane like
/// any bookmark (#2401), and do nothing on Bookmarks.
#[gpui_kit::test]
fn every_sidebar_place_opens_in_a_pane_and_never_pins(cx: &mut TestAppContext) {
    use explorer_gpui::model::trash::LOCATION;
    use explorer_platform::files::drives::{CloudProvider, Drive, DriveKind};
    for place in ["Downloads", "Recycle Bin", "Google Drive"] {
        let fx = fixture(cx, 240., 100.);
        let cloud = wire(&fx.root.join("delta"));
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            state.settings.show_recycle_bin = true;
            state.drives.push(Drive {
                name: "Google Drive".into(),
                path: Some(cloud.clone()),
                device_id: None,
                kind: DriveKind::Cloud,
                detail: None,
                provider: Some(CloudProvider::GoogleDrive),
            });
            cx.refresh_windows();
        });
        settle(cx, &fx);
        let (id, folder) = match place {
            "Downloads" => (row(cx, &fx, place), wire(&fx.root.join(place))),
            "Recycle Bin" => (row(cx, &fx, place), LOCATION.to_string()),
            _ => ("side-Cloud & Remote-0".to_string(), cloud),
        };
        opens_in_a_pane_and_never_pins(cx, &fx, &id, &folder);
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

fn opens_in_a_pane_and_never_pins(cx: &mut TestAppContext, fx: &Fixture, id: &str, folder: &str) {
    let from = at(cx, fx, id).center();
    let alpha = row(cx, fx, "alpha");
    let before = bookmarks(cx);
    for onto in ["side-header-Bookmarks", alpha.as_str()] {
        let onto = at(cx, fx, onto).center();
        hold(cx, fx, from, onto);
        assert_eq!(
            cursor(cx),
            Some(CursorStyle::OperationNotAllowed),
            "{folder}"
        );
        assert_eq!(hint(cx, fx), None);
        release(cx, fx, onto);
        assert_eq!(bookmarks(cx), before, "neither pinned nor reordered");
    }

    let pane = grab(at(cx, fx, &entry(fx, "alpha")));
    hold(cx, fx, from, pane);
    assert_eq!(cursor(cx), Some(CursorStyle::Arrow), "{folder}");
    release(cx, fx, pane);
    let opened = (fx.ws).read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(opened, folder, "in a new pane");
    assert_eq!(bookmarks(cx), before);
}

/// The Bookmarks section stays clean while its drop feedback shows, at
/// every sidebar width and zoom it meets: rows and header inside the
/// section, none overlapping, the hint inside the header.
#[gpui_kit::test]
fn the_bookmarks_drop_feedback_keeps_the_section_clean(cx: &mut TestAppContext) {
    for (width, zoom) in [(180., 100.), (320., 100.), (240., 150.)] {
        let fx = fixture(cx, width, zoom);
        let delta = grab(at(cx, &fx, &entry(&fx, "delta")));
        let beta = {
            let id = row(cx, &fx, "beta");
            at(cx, &fx, &id)
        };
        hold(cx, &fx, delta, beta.center());
        assert!(hint(cx, &fx).is_some(), "{width}px {zoom}%: the hint shows");
        let s = cx
            .update_window(fx.handle, |_, w, _| {
                let content = layout::Rect::of(w.find("side-section-Bookmarks").bounds());
                layout::collect(
                    w,
                    "bookmarks",
                    &["side-section-Bookmarks"],
                    content,
                    Axis::Y,
                    |id| {
                        if id.starts_with("side-Bookmarks-") || id.starts_with("side-header-") {
                            Some(Role::Item)
                        } else if id == "bookmarks-drop-hint" {
                            Some(Role::Part)
                        } else {
                            None
                        }
                    },
                )
            })
            .unwrap();
        layout::assert_clean(&s, &format!("bookmarks drop at {width}px, {zoom}%"));
        cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
            .unwrap();
        settle(cx, &fx);
    }
}

/// L:675's cross-window rule: a drag of ours that reaches Bookmarks as an
/// OS drag (from another window) still reads as the folder it is: `Drop to
/// pin`, and it pins. Another app's folder is not ours to pin: the section
/// shows its outline and hint as for any file drag (`isExplorerDrag`), but
/// over its space nothing happens, and on a bookmark row it is copied into
/// the row's folder, the hint saying so (an OS drop copies).
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn an_os_drag_of_our_folder_pins_and_another_apps_goes_into_a_bookmark(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput};
    let fx = fixture(cx, 240., 100.);
    let delta = fx.root.join("delta");
    let start = grab(at(cx, &fx, &entry(&fx, "delta")));
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            gpui_kit::point(start.x + px(20.), start.y),
            Some(MouseButton::Left),
            cx,
        );
        w.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
    })
    .unwrap();
    let header = at(cx, &fx, "side-header-Bookmarks").center();
    let enter = |cx: &mut TestAppContext, at: Point<Pixels>, files: Vec<PathBuf>| {
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths(files.into_iter().collect()),
        });
    };
    let submit = |cx: &mut TestAppContext, at: Point<Pixels>| {
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_event(FileDropEvent::Submit { position: at });
    };
    enter(cx, header, vec![delta.clone()]);
    settle(cx, &fx);
    assert_eq!(hint(cx, &fx).as_deref(), Some("DROP TO PIN"));
    submit(cx, header);
    settle(cx, &fx);
    assert_eq!(
        bookmarks(cx),
        names(&fx, &["alpha", "beta", "gamma", "delta"])
    );
    assert!(delta.is_dir());

    let outside = tempfile::tempdir().unwrap();
    let ext = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext");
    fs::create_dir(&ext).unwrap();
    enter(cx, header, vec![ext.clone()]);
    settle(cx, &fx);
    assert_eq!(
        hint(cx, &fx).as_deref(),
        Some("DROP NOT ALLOWED"),
        "another app's drag gets no pin hint"
    );
    submit(cx, header);
    settle(cx, &fx);
    assert_eq!(bookmarks(cx).len(), 4, "nor is pinned");
    let beta = {
        let id = row(cx, &fx, "beta");
        at(cx, &fx, &id).center()
    };
    enter(cx, beta, vec![ext.clone()]);
    settle(cx, &fx);
    assert_eq!(hint(cx, &fx).as_deref(), Some("COPY TO BOOKMARK"));
    submit(cx, beta);
    settle(cx, &fx);
    assert!(
        fx.root.join("beta/ext").is_dir(),
        "copied into the bookmark"
    );
    assert!(ext.is_dir(), "the original stays");
    assert_eq!(bookmarks(cx).len(), 4);
}

fn pointer(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    send(cx, fx, moved(at, false));
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    pointer(cx, fx, at);
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    send(cx, fx, down.to_platform_input());
    release(cx, fx, at);
}

/// The hover remove button of the row `id` (`side-<section>-<i>`), and
/// whether it is drawn.
fn remove_button(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> (Bounds<Pixels>, bool) {
    let btn = ElementId::from(SharedString::from(
        id.replacen("side-", "side-row-", 1) + "-x-btn",
    ));
    cx.update_window(fx.handle, move |_, w, _| {
        let e = w.try_find(btn).expect("the remove button exists");
        (e.bounds(), e.visible())
    })
    .unwrap()
}

fn active_path(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

/// `.remove-bookmark` (`FilesSidebarView.svelte`): hovering a Bookmarks,
/// system-folder or Recent row draws an 18px cross 8px inside its right
/// edge, centred on it, over the row without moving the row or its name;
/// no cross is drawn at rest. Checked at three widths and zooms.
#[gpui_kit::test]
fn a_hovered_sidebar_row_draws_an_18px_remove_cross_over_its_right_edge(cx: &mut TestAppContext) {
    for (width, zoom) in [(180., 100.), (240., 100.), (320., 150.)] {
        let fx = fixture(cx, width, zoom);
        let s = zoom as f32 / 100.;
        let alpha = row(cx, &fx, "alpha");
        // At 150% the Recent row is below the window's bottom edge.
        let rows: &[&str] = if zoom > 100. { &[] } else { &["side-Recent-0"] };
        for id in [alpha.as_str(), "side-Bookmarks-0"]
            .into_iter()
            .chain(rows.iter().copied())
        {
            let rest = at(cx, &fx, id);
            assert!(!remove_button(cx, &fx, id).1, "{id}: no cross at rest");
            pointer(
                cx,
                &fx,
                gpui_kit::point(rest.left() + px(40.), rest.center().y),
            );
            let (b, shown) = remove_button(cx, &fx, id);
            assert!(shown, "{id} @{width}/{zoom}: the cross shows on hover");
            let eq = |a: Pixels, e: f32| (f32::from(a) - e).abs() <= 1.0;
            assert!(
                eq(b.size.width, 18. * s) && eq(b.size.height, 18. * s),
                "{id}: 18px square: {b:?}"
            );
            assert!(
                eq(b.right(), f32::from(rest.right()) - 8. * s),
                "{id}: 8px from the edge: {b:?} in {rest:?}"
            );
            assert!(
                eq(b.center().y, f32::from(rest.center().y)),
                "{id}: centred: {b:?} in {rest:?}"
            );
            assert_eq!(at(cx, &fx, id), rest, "{id}: the row keeps its box");
            let label = {
                let want = ElementId::from(SharedString::from(id.to_string()));
                cx.update_window(fx.handle, move |_, w, _| {
                    gpui_kit::base::test_support::texts(w)
                        .into_iter()
                        .find(|t| t.path().contains(&want) && t.visible())
                        .map(|t| t.bounds())
                })
                .unwrap()
                .expect("the name is drawn")
            };
            assert!(
                label.size.height < px(24. * s),
                "{id}: the name stays on one line: {label:?}"
            );
            pointer(cx, &fx, gpui_kit::point(px(900.), px(600.)));
            assert!(
                !remove_button(cx, &fx, id).1,
                "{id}: gone when the pointer leaves"
            );
        }
    }
}

/// Clicking a bookmark's cross removes that bookmark and saves it, and the
/// click is not a click on the row (nothing is opened).
#[gpui_kit::test]
fn the_bookmark_cross_removes_the_bookmark_and_saves_without_opening_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let id = row(cx, &fx, "beta");
    let rest = at(cx, &fx, &id);
    pointer(
        cx,
        &fx,
        gpui_kit::point(rest.left() + px(40.), rest.center().y),
    );
    let (cross, _) = remove_button(cx, &fx, &id);
    let from = active_path(cx, &fx);
    click(cx, &fx, cross.center());
    assert_eq!(bookmarks(cx), names(&fx, &["alpha", "gamma"]));
    assert_eq!(active_path(cx, &fx), from, "the folder was not opened");
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&fx.store).unwrap_or_default()).unwrap();
    let on_disk: Vec<&str> = saved["bookmarks"]
        .as_array()
        .map(|all| all.iter().filter_map(|b| b.as_str()).collect())
        .unwrap_or_default();
    assert!(
        !on_disk.contains(&wire(&fx.root.join("beta")).as_str())
            && on_disk.contains(&wire(&fx.root.join("alpha")).as_str()),
        "the store on disk drops beta and keeps alpha: {saved}"
    );
}

/// Clicking a Recent row's cross dismisses that folder from Recent and
/// does not open it; the context menu's removal is the same action.
#[gpui_kit::test]
fn the_recent_cross_dismisses_the_folder_without_opening_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let rest = at(cx, &fx, "side-Recent-0");
    pointer(
        cx,
        &fx,
        gpui_kit::point(rest.left() + px(40.), rest.center().y),
    );
    let (cross, _) = remove_button(cx, &fx, "side-Recent-0");
    let from = active_path(cx, &fx);
    click(cx, &fx, cross.center());
    let recent: Vec<String> = cx.update(|cx| {
        ui::sidebar::sections(AppState::get(cx), AppState::now_ms())
            .into_iter()
            .filter(|s| s.title == "Recent")
            .flat_map(|s| s.rows.into_iter().map(|r| r.label))
            .collect()
    });
    assert!(recent.is_empty(), "recent is gone from Recent: {recent:?}");
    assert_eq!(active_path(cx, &fx), from, "the folder was not opened");
}

/// `c45ffa6ec`, `a191fe490`: Miller columns are drag sources for Bookmarks
/// like the file list: a Miller folder dropped on the section pins it
/// (the columns list folders only).
#[gpui_kit::test]
fn a_miller_folder_dropped_on_bookmarks_is_pinned(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    // In Delta, whose column is the Miller parent column's open folder.
    let delta = entry(&fx, "delta");
    cx.update_window(fx.handle, |_, w, cx| w.double_click(delta, cx))
        .unwrap();
    settle(cx, &fx);
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(
            explorer_gpui::domain::commands::CommandId::MillerLayers2,
        ),
    );
    settle(cx, &fx);
    let miller = |name: &str| format!("miller-entry-{}", wire(&fx.root.join(name)));
    let delta = at(cx, &fx, &miller("delta")).center();
    let header = at(cx, &fx, "side-header-Bookmarks");
    hold(cx, &fx, delta, header.center());
    assert_eq!(hint(cx, &fx).as_deref(), Some("DROP TO PIN"));
    release(cx, &fx, header.center());
    assert_eq!(
        bookmarks(cx),
        names(&fx, &["alpha", "beta", "gamma", "delta"]),
        "pinned from Miller"
    );
    assert!(fx.root.join("delta").is_dir(), "pinning moves nothing");
}

/// What the Bookmarks list, each row's name with a mark for one in a folder.
fn listed(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let names: Vec<(Pixels, Pixels, String)> = cx
        .update_window(fx.handle, |_, w, _| {
            let texts = gpui_kit::base::test_support::texts(w);
            let of = |t: &gpui_kit::base::test_support::TextSnapshot| {
                let row = |id: &ElementId| id.to_string().starts_with("side-Bookmarks-");
                t.visible() && t.path().iter().any(row)
            };
            let rows = texts.iter().filter(|t| of(t));
            rows.map(|t| (t.bounds().top(), t.bounds().left(), t.text().to_string()))
                .collect()
        })
        .unwrap();
    let edge = names.iter().map(|n| n.1).fold(px(9999.), Pixels::min);
    let mark = |left: Pixels| if left > edge + px(5.) { "- " } else { "" };
    (names.into_iter())
        .map(|(_, left, name)| format!("{}{name}", mark(left)))
        .collect()
}

/// Right-clicks at `at` and picks the menu's row `ix` (rules count).
fn choose(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, ix: usize) {
    let press = MouseDownEvent {
        button: MouseButton::Right,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    send(cx, fx, press.to_platform_input());
    settle(cx, fx);
    cx.update_window(fx.handle, |_, w, cx| w.within("popup-menu").click(ix, cx))
        .unwrap();
    settle(cx, fx);
}

fn click_id(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// #2426: a right click anywhere in the sidebar offers a new bookmark folder,
/// which is named in place; Escape keeps the name it had. Its menu renames
/// it and deletes it: at once when empty, else after a question whose Cancel
/// keeps it. Deleting takes its bookmarks, never the folders on disk.
#[gpui_kit::test]
fn bookmark_folders_are_made_named_and_deleted_from_the_sidebar(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    let folders = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update(|cx| {
            let folders = &AppState::get(cx).store.bookmark_folders;
            folders.iter().map(|f| f.name.clone()).collect()
        })
    };
    // The sidebar's empty room, under its last row.
    let sidebar = at(cx, &fx, "sidebar-container");
    let blank = gpui_kit::point(sidebar.center().x, sidebar.bottom() - px(12.));
    choose(cx, &fx, blank, 0);
    assert!(
        find(cx, &fx, "bookmark-folder-rename").is_some(),
        "named now"
    );
    cx.simulate_input(fx.handle, "Work");
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert_eq!(folders(cx), ["Work"], "typed over the first name");
    assert!(find(cx, &fx, "bookmark-folder-rename").is_none());
    assert!(listed(cx, &fx).contains(&"Work".to_string()));

    // Another from the header's menu, its name left as it is.
    let header = at(cx, &fx, "side-header-Bookmarks").center();
    choose(cx, &fx, header, 2);
    cx.simulate_input(fx.handle, "x");
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!(folders(cx), ["Work", "New Folder"]);

    let spot = |cx: &mut TestAppContext, name: &str| {
        let id = row(cx, &fx, name);
        at(cx, &fx, &id).center()
    };
    let empty = spot(cx, "New Folder");
    choose(cx, &fx, empty, 1);
    assert!(find(cx, &fx, "confirm-ok").is_none(), "nothing to ask");
    assert_eq!(folders(cx), ["Work"]);

    let work = spot(cx, "Work");
    choose(cx, &fx, work, 0);
    cx.simulate_input(fx.handle, "Play");
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert_eq!(folders(cx), ["Play"]);

    // Folding the section takes the field away: the name typed so far holds,
    // and the files get the keyboard.
    let play = spot(cx, "Play");
    choose(cx, &fx, play, 0);
    cx.simulate_input(fx.handle, "Play on");
    click_id(cx, &fx, "side-header-Bookmarks");
    assert_eq!(folders(cx), ["Play on"]);
    let count = |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());
    let tabs = count(cx);
    cx.simulate_keystrokes(fx.handle, "ctrl-t");
    settle(cx, &fx);
    assert_eq!(count(cx), tabs + 1, "shortcuts work");
    click_id(cx, &fx, "side-header-Bookmarks");
    cx.update(|cx| AppState::update_store(cx, |s| s.rename_bookmark_folder("Play on", "Play")));
    settle(cx, &fx);

    let alpha = wire(&fx.root.join("alpha"));
    cx.update(|cx| AppState::update_store(cx, |s| s.file_bookmark(&alpha, Some("Play"))));
    settle(cx, &fx);
    for (answer, left) in [("confirm-cancel", 1), ("confirm-ok", 0)] {
        let play = spot(cx, "Play");
        choose(cx, &fx, play, 1);
        assert_eq!(folders(cx).len(), 1, "it asks first");
        click_id(cx, &fx, answer);
        assert_eq!(folders(cx).len(), left, "{answer}");
    }
    assert_eq!(bookmarks(cx), names(&fx, &["beta", "gamma"]));
    assert!(fx.root.join("alpha").is_dir(), "the folder itself stays");

    // Another window files one more while the question is open: it is asked
    // again, about both.
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            let name = s.new_bookmark_folder();
            s.file_bookmark("/one", Some(&name));
        })
    });
    settle(cx, &fx);
    let again = spot(cx, "New Folder");
    choose(cx, &fx, again, 1);
    cx.update(|cx| AppState::update_store(cx, |s| s.file_bookmark("/two", Some("New Folder"))));
    click_id(cx, &fx, "confirm-ok");
    assert_eq!(folders(cx), ["New Folder"], "not what was asked about");
    click_id(cx, &fx, "confirm-ok");
    assert_eq!(folders(cx), Vec::<String>::new());
    assert!(Store::load(&fx.store).bookmark_folders.is_empty(), "saved");
}

/// #2426: bookmarks, recent folders and folders from a pane drop into a
/// bookmark folder, files do not; a bookmark drags out of it again; and a
/// click folds it, which is remembered.
#[gpui_kit::test]
fn bookmarks_drag_into_and_out_of_a_bookmark_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, 240., 100.);
    cx.update(|cx| AppState::update_store(cx, |s| drop(s.new_bookmark_folder())));
    settle(cx, &fx);
    let filed = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update(|cx| {
            AppState::get(cx).store.bookmark_folders[0]
                .bookmarks
                .clone()
        })
    };
    let onto = |cx: &mut TestAppContext, from: Point<Pixels>, ring: bool, case: &str| {
        let id = row(cx, &fx, "New Folder");
        let to = at(cx, &fx, &id).center();
        hold(cx, &fx, from, to);
        assert_eq!(ringed(cx, &fx, &id), ring, "{case}");
        release(cx, &fx, to);
    };
    let from = |cx: &mut TestAppContext, name: &str| {
        let id = row(cx, &fx, name);
        at(cx, &fx, &id).center()
    };
    let alpha = from(cx, "alpha");
    onto(cx, alpha, true, "a bookmark");
    let recent = at(cx, &fx, "side-Recent-0").center();
    onto(cx, recent, true, "a recent folder");
    let delta = grab(at(cx, &fx, &entry(&fx, "delta")));
    onto(cx, delta, true, "a folder in the pane");
    let notes = grab(at(cx, &fx, &entry(&fx, "notes.txt")));
    onto(cx, notes, false, "a file");
    assert_eq!(filed(cx), names(&fx, &["alpha", "recent", "delta"]));
    assert_eq!(bookmarks(cx), names(&fx, &["beta", "gamma"]));
    for n in ["alpha", "recent", "delta"] {
        assert!(fx.root.join(n).is_dir(), "{n} stays on disk");
    }
    assert!(fx.root.join("notes.txt").is_file());
    let shown = listed(cx, &fx);
    let at_folder = shown.iter().position(|n| n == "New Folder").unwrap();
    assert_eq!(
        shown[at_folder + 1..at_folder + 4],
        ["- alpha", "- recent", "- delta"],
        "{shown:?}"
    );

    // Out again: onto a loose bookmark, and onto the section's header.
    let (a, gamma) = (from(cx, "alpha"), from(cx, "gamma"));
    hold(cx, &fx, a, gamma);
    release(cx, &fx, gamma);
    assert_eq!(bookmarks(cx), names(&fx, &["beta", "alpha", "gamma"]));
    let (d, header) = (
        from(cx, "delta"),
        at(cx, &fx, "side-header-Bookmarks").center(),
    );
    hold(cx, &fx, d, header);
    release(cx, &fx, header);
    assert_eq!(
        bookmarks(cx),
        names(&fx, &["beta", "alpha", "gamma", "delta"])
    );
    assert_eq!(filed(cx), names(&fx, &["recent"]));

    // Beside a bookmark in the folder, a dragged folder is filed too; let go
    // of over the Recycle Bin, a bookmark stays where it was.
    let (gamma, inner) = (grab(at(cx, &fx, &entry(&fx, "gamma"))), from(cx, "recent"));
    hold(cx, &fx, gamma, inner);
    release(cx, &fx, inner);
    assert_eq!(filed(cx), names(&fx, &["recent", "gamma"]));
    let (inner, bin) = (from(cx, "recent"), from(cx, "Recycle Bin"));
    hold(cx, &fx, inner, bin);
    release(cx, &fx, bin);
    assert_eq!(filed(cx), names(&fx, &["recent", "gamma"]));

    let id = row(cx, &fx, "New Folder");
    click_id(cx, &fx, &id);
    assert!(
        !listed(cx, &fx).iter().any(|n| n.starts_with("- ")),
        "folded"
    );
    assert!(
        Store::load(&fx.store).bookmark_folders[0].collapsed,
        "saved"
    );
    click_id(cx, &fx, &id);
    assert!(listed(cx, &fx).contains(&"- recent".to_string()));
}
