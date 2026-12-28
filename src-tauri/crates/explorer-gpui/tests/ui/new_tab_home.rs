//! The home screen a new tab or pane opens on (#2488).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use explorer_gpui::domain::clipboard::{Content, Lead, Offer, Op};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{BEVEL_ID, DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID};
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::model::workspace::PaneId;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::{NavigateTo, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, Modifiers,
    MouseButton, Pixels, Point, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

use crate::common::layout::{self, Axis, Rect, Role};
use crate::common::{self, wire};

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

impl Fixture {
    fn at(&self, folder: &str) -> String {
        common::wire(&self.root.join(folder))
    }
}

/// A window on `Projects/app` in a home with visited folders and files.
///
/// A search matches letters anywhere in a path and the most visited match
/// leads, so the home is named in digits, which spell nothing, and a test that
/// wants a less visited folder types its whole name: CI's own
/// `/home/runner/work/_temp` holds the letters of "rep".
fn fixture(
    cx: &mut TestAppContext,
    (width, height): (f32, f32),
    configure: impl Fn(&mut Settings),
) -> Fixture {
    let now = AppState::now_ms();
    let dir = tempfile::Builder::new()
        .prefix(&format!("{}{now}", std::process::id()))
        .rand_bytes(0)
        .tempdir()
        .unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for f in [
        "Downloads",
        "Documents/Reports",
        "Pictures/Reefs",
        "Projects/app/src",
        "Projects/readings",
    ] {
        std::fs::create_dir_all(root.join(f)).unwrap();
    }
    std::fs::write(root.join("Projects/app/README.md"), "read me").unwrap();
    let at = |p: &str| common::wire(&root.join(p));
    let start = at("Projects/app");
    let visits = [
        ("Pictures/Reefs", 9),
        ("Documents/Reports", 3),
        ("Projects/readings", 1),
    ];
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = common::wire(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        for (folder, times) in visits {
            for i in 0..times {
                state.store.record_access(&at(folder), now - 1000 - i);
            }
        }
        configure(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(height)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn roomy(cx: &mut TestAppContext) -> Fixture {
    fixture(cx, (1200., 800.), |_| {})
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn typed(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.simulate_input(fx.handle, text);
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn go(cx: &mut TestAppContext, fx: &Fixture, folder: &str) {
    cx.dispatch_action(fx.handle, NavigateTo(fx.at(folder)));
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    // A second press soon after would be a double click.
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Option<Bounds<Pixels>> {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn texts(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<String> {
    let prefix = scope.to_string();
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().iter().any(|p| p.to_string().starts_with(&prefix)))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn path(cx: &mut TestAppContext, fx: &Fixture) -> String {
    (fx.ws).read_with(cx, |ws, cx| ws.active_pane().read(cx).state.path().into())
}

fn at_home(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, cx| ws.at_home(cx))
}

fn tabs(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    (fx.ws).read_with(cx, |ws, _| ws.workspace().tabs().len())
}

fn closed(cx: &mut TestAppContext) -> usize {
    cx.read(|cx| AppState::get(cx).closed_tabs.len())
}

#[gpui_kit::test]
fn a_new_tab_shows_the_home_screen_and_takes_typing(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tabs(cx, &fx), 2);
    assert!(find(cx, &fx, "home-search").is_some());
    assert!(find(cx, &fx, "address-bar").is_none());
    assert!(texts(cx, &fx, "tab").iter().any(|t| t == "New tab"));
    let names = texts(cx, &fx, "home-place");
    assert_eq!(
        names,
        [
            "Downloads",
            "Documents",
            "Pictures",
            "Videos",
            "Music",
            "Recycle Bin"
        ]
    );
    typed(cx, &fx, "ree");
    assert_eq!(texts(cx, &fx, "home-result-0")[0], "Reefs");
}

/// The home screen has the file pane's place and no more: what is around it
/// stays put as it opens, and as it gives way to a folder (#2518).
#[gpui_kit::test]
fn the_home_screen_takes_only_the_file_panes_space(cx: &mut TestAppContext) {
    for layout in [
        DEFAULT_ID,
        FLOATING_ISLANDS_ID,
        TERMINAL_ID,
        BEVEL_ID,
        "soft-cards",
    ] {
        for sidebar in [true, false] {
            let fx = fixture(cx, (1200., 800.), |s| {
                s.layout_theme = layout.into();
                s.show_preview_pane = true;
                s.show_sidebar = sidebar;
            });
            // On macOS a second tab brings the tab strip, which moves
            // everything: start with two.
            keys(cx, &fx, "ctrl-t enter");
            let around = |cx: &mut TestAppContext| {
                ["sidebar", "preview-pane", "status-bar", "pane-column"]
                    .map(|id| (id, find(cx, &fx, id)))
            };
            let before = around(cx);
            let shown = before.iter().filter(|(_, b)| b.is_some()).count();
            assert_eq!(shown, 3 + usize::from(sidebar), "{layout}: {before:?}");
            keys(cx, &fx, "ctrl-t");
            assert_eq!(around(cx), before, "{layout}");
            let column = before[3].1.unwrap();
            let home = find(cx, &fx, "home").unwrap();
            assert!(
                home.left() >= column.left() && home.right() <= column.right(),
                "{layout}: {home:?} in {column:?}"
            );
            keys(cx, &fx, "enter");
            assert_eq!(around(cx), before, "{layout}");
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn enter_on_an_empty_search_opens_the_folder_the_tab_came_from(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t enter");
    assert!(!at_home(cx, &fx));
    assert_eq!((tabs(cx, &fx), path(cx, &fx)), (2, fx.at("Projects/app")));
    assert!(find(cx, &fx, "sidebar").is_some());
    // The list has the keyboard: its first row is chosen and Enter opens it.
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), fx.at("Projects/app/src"));
}

#[gpui_kit::test]
fn the_search_lists_folders_alone_the_most_visited_first(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let readme = fx.at("Projects/app/README.md");
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.recent.push(explorer_gpui::model::store::RecentEntry {
                path: readme,
                is_dir: false,
                revision: 0,
            })
        })
    });
    keys(cx, &fx, "ctrl-t");
    typed(cx, &fx, "re");
    let first = |cx: &mut TestAppContext, i: usize| {
        texts(cx, &fx, &format!("home-result-{i}")).first().cloned()
    };
    assert_eq!(first(cx, 0).as_deref(), Some("Reefs"));
    let all = texts(cx, &fx, "home-result-");
    assert!(all.iter().any(|t| t == "readings"), "{all:?}");
    assert!(!all.iter().any(|t| t == "README.md"), "{all:?}");
    let second = first(cx, 1).unwrap();
    keys(cx, &fx, "down enter");
    let opened = path(cx, &fx);
    assert!(opened.ends_with(&second), "{opened} is {second}");
    // Its first folder: nothing lies behind it.
    fx.ws.read_with(cx, |ws, cx| {
        assert!(!ws.active_pane().read(cx).state.can_go_back());
    });
}

#[gpui_kit::test]
fn escape_brings_the_places_back(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    typed(cx, &fx, "zzzz");
    assert_eq!(texts(cx, &fx, "home-results"), ["No folders match"]);
    keys(cx, &fx, "enter");
    assert!(at_home(cx, &fx), "nothing to open");
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "home-places").is_some());
    typed(cx, &fx, "ree");
    assert!(find(cx, &fx, "home-result-0").is_some(), "still typing");
}

#[gpui_kit::test]
fn a_press_opens_a_sidebar_entry_or_a_recent_folder(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    click(cx, &fx, "home-place-0");
    assert_eq!(path(cx, &fx), fx.at("Downloads"));
    keys(cx, &fx, "ctrl-t");
    assert_eq!(texts(cx, &fx, "home-recent-0"), ["Reefs", "Pictures"]);
    click(cx, &fx, "home-recent-0");
    assert_eq!(path(cx, &fx), fx.at("Pictures/Reefs"));
    assert_eq!(tabs(cx, &fx), 3);
}

#[gpui_kit::test]
fn a_closed_tab_reopens_in_place_of_the_home_screen(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    for folder in ["Pictures/Reefs", "Documents/Reports"] {
        keys(cx, &fx, "ctrl-t");
        go(cx, &fx, folder);
        run(cx, &fx, CommandId::CloseTab);
    }
    keys(cx, &fx, "ctrl-t");
    // The latest first, and neither among the recent folders.
    assert_eq!(texts(cx, &fx, "home-closed-0"), ["Reports", "Documents"]);
    assert_eq!(texts(cx, &fx, "home-closed-1"), ["Reefs", "Pictures"]);
    let recent = texts(cx, &fx, "home-recent-");
    assert!(recent.iter().any(|t| t == "readings"), "{recent:?}");
    assert!(!recent.iter().any(|t| t == "Reefs"), "{recent:?}");
    click(cx, &fx, "home-closed-1");
    assert_eq!(path(cx, &fx), fx.at("Pictures/Reefs"));
    assert!(!at_home(cx, &fx));
    assert_eq!((tabs(cx, &fx), closed(cx)), (2, 1));
}

#[gpui_kit::test]
fn closing_a_home_screen_leaves_nothing_to_reopen(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    run(cx, &fx, CommandId::CloseTab);
    assert_eq!((tabs(cx, &fx), closed(cx)), (1, 0));
}

/// The folder behind the screen is out of sight, so nothing may change it.
#[gpui_kit::test]
fn commands_leave_the_folder_behind_the_home_screen_alone(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let app = fx.root.join("Projects/app");
    let names = |dir: &Path| {
        let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let before = names(&app);
    keys(cx, &fx, "ctrl-t");
    for id in [
        CommandId::SelectAll,
        CommandId::Delete,
        CommandId::NewFolder,
        CommandId::NewFile,
        CommandId::GoUp,
    ] {
        run(cx, &fx, id);
        assert!(at_home(cx, &fx), "{id:?}");
    }
    assert_eq!(names(&app), before);
    run(cx, &fx, CommandId::ToggleSidebar);
    assert!(find(cx, &fx, "sidebar").is_none());
}

#[gpui_kit::test]
fn the_search_field_keeps_its_editing_keys(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("readings".into())));
    keys(cx, &fx, "ctrl-t secondary-v");
    assert_eq!(texts(cx, &fx, "home-result-0")[0], "readings");
    keys(cx, &fx, "secondary-a");
    typed(cx, &fx, "reef");
    assert_eq!(texts(cx, &fx, "home-result-0")[0], "Reefs");
    keys(cx, &fx, "secondary-z");
    assert!(at_home(cx, &fx));
}

fn panes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<PaneId> {
    (fx.ws).read_with(cx, |ws, _| ws.workspace().active_tab().panes())
}

/// Each pane of the shown tab: its folder, or none on its home screen.
fn folders(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Option<String>> {
    let panes = panes(cx, fx);
    fx.ws.read_with(cx, |ws, cx| {
        let folder = |id: &PaneId| {
            let pane = ws.pane(*id).unwrap().read(cx);
            (pane.state.listing().is_some()).then(|| pane.state.path().to_string())
        };
        panes.iter().map(folder).collect()
    })
}

/// Drags from `from` and lets go at `to`.
fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for at in [
        from + point(px(12.), px(0.)),
        to,
        to + point(px(1.), px(0.)),
    ] {
        vcx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
    }
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    settle(cx, fx);
}

fn tab(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Point<Pixels> {
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find(("tab", i)).map(|e| e.bounds().center())
    })
    .unwrap()
    .expect("the tab")
}

#[gpui_kit::test]
fn a_new_pane_shows_the_home_screen_beside_the_folder(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let app = Some(fx.at("Projects/app"));
    for id in [
        CommandId::NewPane,
        CommandId::SplitDown,
        CommandId::ToggleDualPane,
    ] {
        run(cx, &fx, id);
        assert!(at_home(cx, &fx), "{id:?}");
        assert_eq!(folders(cx, &fx), [app.clone(), None], "{id:?}");
        // The window keeps the panels of the folder beside it.
        for panel in ["sidebar", "status-bar"] {
            assert!(find(cx, &fx, panel).is_some(), "{id:?}: {panel}");
        }
        typed(cx, &fx, "reef");
        keys(cx, &fx, "enter");
        let reefs = Some(fx.at("Pictures/Reefs"));
        assert_eq!(folders(cx, &fx), [app.clone(), reefs], "{id:?}");
        run(cx, &fx, CommandId::ClosePane);
        assert_eq!(folders(cx, &fx), std::slice::from_ref(&app), "{id:?}");
    }
    // Nothing typed: the folder it was split from.
    run(cx, &fx, CommandId::NewPane);
    keys(cx, &fx, "enter");
    assert_eq!(folders(cx, &fx), [app.clone(), app]);
}

/// Each home screen of a split has its own search, and a press in one is
/// for that one.
#[gpui_kit::test]
fn home_screens_side_by_side_keep_to_themselves(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    go(cx, &fx, "Downloads");
    keys(cx, &fx, "ctrl-t");
    go(cx, &fx, "Pictures/Reefs");
    run(cx, &fx, CommandId::CloseTab);
    keys(cx, &fx, "ctrl-t");
    run(cx, &fx, CommandId::SplitRight);
    assert_eq!(folders(cx, &fx), [None, None]);
    typed(cx, &fx, "readings");
    run(cx, &fx, CommandId::FocusPaneLeft);
    typed(cx, &fx, "reports");
    keys(cx, &fx, "enter");
    assert_eq!(folders(cx, &fx), [Some(fx.at("Documents/Reports")), None]);
    // The right one still has its query; its result opens there.
    click(cx, &fx, "home-result-0");
    assert_eq!(
        folders(cx, &fx),
        ["Documents/Reports", "Projects/readings"].map(|f| Some(fx.at(f)))
    );
    // A closed tab opens as a folder, leaving the pane beside it alone.
    run(cx, &fx, CommandId::SplitRight);
    click(cx, &fx, "home-closed-0");
    assert_eq!(
        folders(cx, &fx),
        ["Documents/Reports", "Projects/readings", "Pictures/Reefs"].map(|f| Some(fx.at(f)))
    );
    assert_eq!(tabs(cx, &fx), 2);
}

/// A saved home screen comes back as one: a tab moved to another window,
/// duplicated, reopened or restored at launch.
#[gpui_kit::test]
fn a_saved_home_screen_comes_back_as_one(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let app = Some(fx.at("Projects/app"));
    keys(cx, &fx, "ctrl-t");
    cx.update_window(fx.handle, |_, w, cx| {
        fx.ws.update(cx, |ws, cx| {
            let (saved, peeks) = ws.capture_tab(1, cx).unwrap();
            assert!(saved.is_home());
            ws.adopt_tab(saved, peeks, None, w, cx);
        })
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!((tabs(cx, &fx), folders(cx, &fx)), (3, vec![None]));
    keys(cx, &fx, "enter");
    assert_eq!(folders(cx, &fx), std::slice::from_ref(&app));
    // In a split, closed and reopened.
    run(cx, &fx, CommandId::SplitRight);
    run(cx, &fx, CommandId::CloseTab);
    run(cx, &fx, CommandId::RestoreClosedTab);
    assert_eq!(folders(cx, &fx), [app, None]);
}

/// However a folder opens, the list takes the keyboard from the search, and
/// Back has nowhere to go.
#[gpui_kit::test]
fn the_first_folder_has_the_keyboard_and_no_history(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), |s| s.auto_enter_single_subdir = true);
    keys(cx, &fx, "ctrl-t");
    run(cx, &fx, CommandId::GoHome);
    assert_eq!(path(cx, &fx), wire(&fx.root));
    // The first folder in the list, and past its only subfolder.
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), fx.at("Documents/Reports"));
    keys(cx, &fx, "ctrl-t");
    go(cx, &fx, "Documents");
    assert_eq!(path(cx, &fx), fx.at("Documents/Reports"));
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(path(cx, &fx), fx.at("Documents/Reports"));
}

/// Nothing that goes by the pane's path finds the folder it came from.
#[gpui_kit::test]
fn a_home_screen_stands_at_the_home_folder(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    assert_eq!(path(cx, &fx), wire(&fx.root));
    // A transfer elsewhere refreshes the active pane; it still opens.
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.refresh(cx));
    settle(cx, &fx);
    assert_eq!(folders(cx, &fx), [None]);
    keys(cx, &fx, "enter");
    assert_eq!(folders(cx, &fx), [Some(fx.at("Projects/app"))]);
}

/// With files copied, a folder's notices clear its paste icon. A home screen
/// has none, so its notices keep to the corner.
#[gpui_kit::test]
fn copied_files_leave_no_gap_under_a_home_screens_notices(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    fx.ws.update(cx, |ws, cx| {
        ws.show_toast(ToastKind::Info, "Hello".into(), cx);
    });
    let copied = Content {
        paths: vec![fx.at("Documents/Reports")],
        op: Op::Copy,
    };
    let lead = Lead {
        is_dir: true,
        version: (None, 0, 0),
    };
    let gap = |cx: &mut TestAppContext| {
        settle(cx, &fx);
        px(800.) - find(cx, &fx, "toasts").unwrap().bottom()
    };
    keys(cx, &fx, "ctrl-t");
    let corner = gap(cx);
    cx.update(|cx| {
        cx.global_mut::<AppState>().clipboard_offer = Offer::new(copied, lead);
        cx.refresh_windows();
    });
    assert_eq!(gap(cx), corner);
    keys(cx, &fx, "enter");
    assert!(gap(cx) > corner);
}

#[gpui_kit::test]
fn closing_a_new_pane_leaves_nothing_to_reopen(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    run(cx, &fx, CommandId::NewPane);
    run(cx, &fx, CommandId::ClosePane);
    run(cx, &fx, CommandId::RestoreClosedTab);
    assert_eq!((panes(cx, &fx).len(), tabs(cx, &fx)), (1, 1));
}

/// A tab dropped beside a home screen leaves it as it is.
#[gpui_kit::test]
fn a_tab_joins_a_home_screen(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    let from = tab(cx, &fx, 0);
    drag(cx, &fx, from, point(px(1185.), px(400.)));
    assert_eq!(folders(cx, &fx), [None, Some(fx.at("Projects/app"))]);
}

/// No folder is in sight on a home screen, so no file goes to the one it
/// came from, or the one it stands at, by "Copy to Other Pane" or a drop on the tab.
#[gpui_kit::test]
fn files_do_not_go_to_the_folder_behind_a_home_screen(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let names = |fx: &Fixture, dir: &str| {
        let mut names: Vec<_> = (std::fs::read_dir(fx.root.join(dir)).unwrap())
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let behind = |fx: &Fixture| (names(fx, "Projects/app"), names(fx, ""));
    let before = behind(&fx);
    // A tab and a pane, both home screens that came from Projects/app, and
    // a file elsewhere.
    keys(cx, &fx, "ctrl-t");
    let shown = tab(cx, &fx, 0);
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_click(shown, Modifiers::default());
    settle(cx, &fx);
    std::fs::write(fx.root.join("Downloads/song.mp3"), "la").unwrap();
    run(cx, &fx, CommandId::NewPane);
    run(cx, &fx, CommandId::FocusPaneLeft);
    if at_home(cx, &fx) {
        run(cx, &fx, CommandId::FocusNextPane);
    }
    go(cx, &fx, "Downloads");
    run(cx, &fx, CommandId::SelectAll);
    run(cx, &fx, CommandId::CopyToOtherPane);
    run(cx, &fx, CommandId::MoveToOtherPane);
    assert_eq!(behind(&fx), before);
    assert_eq!(names(&fx, "Downloads"), ["song.mp3"]);
    // Nor when it is dropped on a home screen's tab.
    let song = format!("entry-{}", fx.at("Downloads/song.mp3"));
    let row = find(cx, &fx, &song).expect("the file's row");
    let from = point(row.left() + px(60.), row.center().y);
    let to = tab(cx, &fx, 1);
    drag(cx, &fx, from, to);
    assert_eq!(behind(&fx), before);
    assert_eq!(names(&fx, "Downloads"), ["song.mp3"]);
}

#[gpui_kit::test]
fn with_the_setting_off_new_tabs_and_panes_open_the_current_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), |s| s.new_tab_home = false);
    keys(cx, &fx, "ctrl-t");
    assert!(!at_home(cx, &fx));
    assert_eq!((tabs(cx, &fx), path(cx, &fx)), (2, fx.at("Projects/app")));
    run(cx, &fx, CommandId::NewPane);
    let app = Some(fx.at("Projects/app"));
    assert_eq!(folders(cx, &fx), [app.clone(), app]);
    // The palette's toggle turns it on.
    run(cx, &fx, CommandId::ToggleNewTabHome);
    keys(cx, &fx, "ctrl-t");
    assert!(at_home(cx, &fx));
}

/// The places are a folder's tiles: its icons' size, in rows of the same
/// length wherever they divide so, and none left with one alone.
#[gpui_kit::test]
fn the_places_are_tiles_in_even_rows(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let pins = ["/pinned/one", "/pinned/two"].map(String::from);
    cx.update(|cx| AppState::update_store(cx, |s| s.bookmarks.extend(pins)));
    keys(cx, &fx, "ctrl-t");
    let tiles: Vec<_> = (0..)
        .map_while(|i| find(cx, &fx, &format!("home-place-{i}")))
        .collect();
    assert_eq!(tiles.len(), 8);
    let mut rows: Vec<usize> = Vec::new();
    for (i, tile) in tiles.iter().enumerate() {
        match i > 0 && tile.top() == tiles[i - 1].top() {
            true => *rows.last_mut().unwrap() += 1,
            false => rows.push(1),
        }
    }
    assert_eq!(rows, [4, 4]);
}

/// Two folders of one name say which is which, and one in the home folder
/// says so without the user's name.
#[gpui_kit::test]
fn a_recent_folder_says_where_it_is(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let twins = ["Documents/Reefs", "Projects"].map(|f| fx.at(f));
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            for path in twins {
                s.record_access(&path, AppState::now_ms());
            }
        })
    });
    keys(cx, &fx, "ctrl-t");
    let recent = texts(cx, &fx, "home-recent-");
    for line in [
        ["Reefs", "Pictures"],
        ["Reefs", "Documents"],
        ["Projects", "Home"],
    ] {
        assert!(
            recent.chunks(2).any(|c| c == line),
            "{line:?} in {recent:?}"
        );
    }
}

/// Side by side, the lists end at a whole line however tall the pane is, and
/// a taller one shows more.
#[gpui_kit::test]
fn the_panes_edge_cuts_no_recent_folder(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            for i in 0..12 {
                s.record_access(&format!("/visited/{i}"), AppState::now_ms());
            }
        });
        AppState::update_settings(cx, |s| s.recent_items_count = 10);
    });
    keys(cx, &fx, "ctrl-t");
    let mut counts = Vec::new();
    for height in [460., 500., 540., 580., 1100.] {
        cx.simulate_window_resize(fx.handle, size(px(1200.), px(height)));
        settle(cx, &fx);
        let home = find(cx, &fx, "home").unwrap();
        let lines: Vec<_> = (0..)
            .map_while(|i| find(cx, &fx, &format!("home-recent-{i}")))
            .collect();
        let last = lines.last().unwrap();
        assert!(last.bottom() <= home.bottom(), "{height}: {last:?}");
        counts.push(lines.len());
    }
    assert!(counts.is_sorted() && counts[0] < counts[3], "{counts:?}");
    assert_eq!(counts[4], 10);
}

/// Its icons and rows stay in the column and off each other, whatever the
/// window, the zoom and the names.
#[gpui_kit::test]
fn the_home_screen_lays_out_cleanly_at_any_size(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    let long = format!("a very {} name", "long ".repeat(30));
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            for i in 0..9 {
                s.bookmarks.push(format!("/pinned/{i} {long}"));
            }
            s.record_access(&format!("/visited/{long}"), AppState::now_ms());
        })
    });
    keys(cx, &fx, "ctrl-t");
    go(cx, &fx, "Downloads");
    run(cx, &fx, CommandId::CloseTab);
    // Alone in its tab, then beside a folder, in half the room.
    for (split, query) in [(false, ""), (false, "a"), (true, ""), (true, "a")] {
        run(
            cx,
            &fx,
            match split {
                true => CommandId::SplitRight,
                false => CommandId::NewTab,
            },
        );
        typed(cx, &fx, query);
        for width in [480., 640., 1000., 1900.] {
            for zoom in [70., 100., 150.] {
                cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
                cx.simulate_window_resize(fx.handle, size(px(width), px(900.)));
                settle(cx, &fx);
                let column = find(cx, &fx, "home-column").unwrap();
                let context = format!("{query:?} at {width}px, split {split}, {zoom}%");
                let pane = find(cx, &fx, "home").unwrap();
                assert!(
                    column.left() >= pane.left() && column.right() <= pane.right(),
                    "{context}: {column:?} in {pane:?}"
                );
                let surface = cx
                    .update_window(fx.handle, |_, w, _| {
                        let content = Rect::of(column);
                        layout::collect(w, "home", &["home-column"], content, Axis::Y, |id| {
                            let item = [
                                "home-place-",
                                "home-recent-",
                                "home-closed-",
                                "home-result-",
                            ]
                            .iter()
                            .any(|p| id.starts_with(p));
                            (item || id == "home-search").then_some(Role::Item)
                        })
                    })
                    .unwrap();
                layout::assert_clean(&surface, &context);
            }
        }
        cx.simulate_window_resize(fx.handle, size(px(1200.), px(900.)));
        run(cx, &fx, CommandId::CloseSurface);
    }
}
