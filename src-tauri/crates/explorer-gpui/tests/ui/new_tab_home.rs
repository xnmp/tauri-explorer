//! The home screen a new tab opens on (#2488).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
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

use crate::common;
use crate::common::layout::{self, Axis, Rect, Role};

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
fn fixture(
    cx: &mut TestAppContext,
    (width, height): (f32, f32),
    configure: impl Fn(&mut Settings),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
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
    let now = AppState::now_ms();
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
fn a_new_tab_shows_only_the_home_screen_and_takes_typing(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    assert!(find(cx, &fx, "sidebar").is_some());
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tabs(cx, &fx), 2);
    assert!(find(cx, &fx, "home-search").is_some());
    for gone in ["sidebar", "address-bar", "status-bar"] {
        assert!(find(cx, &fx, gone).is_none(), "{gone}");
    }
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
    assert_eq!(texts(cx, &fx, "home-recent-0"), ["Reefs"]);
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
    assert_eq!(texts(cx, &fx, "home-closed-0"), ["Reports"]);
    assert_eq!(texts(cx, &fx, "home-closed-1"), ["Reefs"]);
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
        CommandId::SplitRight,
        CommandId::GoUp,
        CommandId::ToggleSidebar,
    ] {
        run(cx, &fx, id);
        assert!(at_home(cx, &fx), "{id:?}");
    }
    assert_eq!(names(&app), before);
    assert!(cx.read(|cx| AppState::get(cx).settings.show_sidebar));
}

#[gpui_kit::test]
fn the_search_field_keeps_its_editing_keys(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("read".into())));
    keys(cx, &fx, "ctrl-t ctrl-v");
    assert_eq!(texts(cx, &fx, "home-result-0")[0], "readings");
    keys(cx, &fx, "ctrl-a");
    typed(cx, &fx, "reef");
    assert_eq!(texts(cx, &fx, "home-result-0")[0], "Reefs");
    keys(cx, &fx, "ctrl-z");
    assert!(at_home(cx, &fx));
}

/// A drag can put a pane beside the home screen, which then opens its folder.
#[gpui_kit::test]
fn beside_another_pane_the_home_screen_opens_its_folder(cx: &mut TestAppContext) {
    let fx = roomy(cx);
    keys(cx, &fx, "ctrl-t");
    // The tab behind it, dragged onto its right edge.
    let tab = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find(("tab", 0usize)).map(|e| e.bounds())
        })
        .unwrap()
        .expect("the first tab");
    let (from, edge) = (tab.center(), point(px(1185.), px(400.)));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for at in [
        from + point(px(12.), px(0.)),
        edge,
        edge + point(px(1.), px(0.)),
    ] {
        vcx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
    }
    vcx.simulate_mouse_up(edge, MouseButton::Left, Modifiers::default());
    settle(cx, &fx);
    assert!(!at_home(cx, &fx));
    fx.ws.read_with(cx, |ws, cx| {
        let panes = ws.workspace().active_tab().panes();
        assert_eq!(panes.len(), 2);
        for id in panes {
            assert!(ws.pane(id).unwrap().read(cx).state.listing().is_some());
        }
    });
}

#[gpui_kit::test]
fn with_the_setting_off_a_new_tab_opens_the_current_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), |s| s.new_tab_home = false);
    keys(cx, &fx, "ctrl-t");
    assert!(!at_home(cx, &fx));
    assert_eq!((tabs(cx, &fx), path(cx, &fx)), (2, fx.at("Projects/app")));
    // The palette's toggle turns it on.
    run(cx, &fx, CommandId::ToggleNewTabHome);
    keys(cx, &fx, "ctrl-t");
    assert!(at_home(cx, &fx));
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
    keys(cx, &fx, "ctrl-t");
    for query in ["", "a"] {
        typed(cx, &fx, query);
        for width in [420., 640., 1000., 1900.] {
            for zoom in [70., 100., 150.] {
                cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
                cx.simulate_window_resize(fx.handle, size(px(width), px(900.)));
                settle(cx, &fx);
                let column = find(cx, &fx, "home-column").unwrap();
                let context = format!("{query:?} at {width}px, {zoom}%");
                assert!(f32::from(column.right()) <= width, "{context}");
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
    }
}
