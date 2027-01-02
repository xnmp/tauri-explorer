//! The last column as a folder tree (#2625): where its root is, what a click
//! and the keys do, and that it follows the disk. The fixture's pane is in
//! `a/b/c`, so the tree starts under `a/b`.

use super::*;

fn fixture_with_columns(cx: &mut TestAppContext, columns: CommandId) -> Fixture {
    let fx = fixture(cx);
    run(cx, &fx, columns);
    fx
}

/// The tree under its header: each folder with a dot for every level in.
fn tree_at(cx: &mut TestAppContext, fx: &Fixture, column: usize) -> Vec<String> {
    let pane = pane_id(cx, fx);
    let bounds = super::column(cx, fx, pane, column).expect("the tree");
    let mut found: Vec<(Pixels, String)> = with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && bounds.contains(&t.bounds().center()))
            .map(|t| {
                let at = t.bounds();
                // 4px of padding, then the row's border, padding and icon.
                let level = f32::from(at.left() - bounds.left() - px(37.)) / 14.;
                let dots = ".".repeat(level.round().max(0.) as usize);
                (at.top(), format!("{dots}{}", t.text()))
            })
            .collect()
    });
    found.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    found.into_iter().map(|(_, t)| t).collect()
}

fn tree(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    tree_at(cx, fx, 0)
}

fn path(cx: &mut TestAppContext, fx: &Fixture) -> PathBuf {
    pane_state(cx, fx, |st| {
        explorer_gpui::domain::wire::native(st.path()).to_path_buf()
    })
}

/// The tree's root and the pane's folder, under the fixture.
fn at(cx: &mut TestAppContext, fx: &Fixture) -> (String, String) {
    let root = s(&fx.root);
    let below = |p: &str| {
        let p = p.strip_prefix(&root).expect("in the fixture");
        p.replace('\\', "/").trim_start_matches('/').to_string()
    };
    pane_state(cx, fx, |st| {
        (below(&st.miller_root().expect("a root")), below(st.path()))
    })
}

fn place(root: &str, path: &str) -> (String, String) {
    (root.to_string(), path.to_string())
}

fn click(cx: &mut TestAppContext, fx: &Fixture, folder: &str) {
    let id = entry_id(&fx.root.join(folder));
    with_window(cx, fx, |w, cx| w.click(id, cx));
    settle(cx, fx);
}

/// Opens a folder of the file list as its double click does.
fn open_in_list(cx: &mut TestAppContext, fx: &Fixture, folder: &str) {
    let id = list_entry_id(&fx.root.join(folder));
    with_window(cx, fx, |w, cx| w.click(id, cx));
    settle(cx, fx);
    run(cx, fx, CommandId::OpenSelected);
}

fn key(cx: &mut TestAppContext, fx: &Fixture, keys: &str) {
    cx.simulate_keystrokes(fx.handle, keys);
    settle(cx, fx);
}

/// The root table's rows for the tree, the file list, Up, a jump and Back.
#[gpui_kit::test]
fn the_root_stays_while_browsing_and_back_brings_back_the_one_it_was(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"));
    assert_eq!(tree(cx, &fx), ["B", "c", "empty"]);

    // Up to the root, then above it: rebuilt around the folder there.
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(at(cx, &fx), place("a/b", "a/b"));
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(at(cx, &fx), place("", "a"));
    assert_eq!(tree(cx, &fx)[1..], ["a"]);

    // From the file list and from the tree, down any number of levels.
    open_in_list(cx, &fx, "a/b");
    assert_eq!(at(cx, &fx), place("", "a/b"));
    let shown = ["a", ".b", ".Beta", ".dots", ".empty"];
    assert_eq!(tree(cx, &fx)[1..], shown, "its parents open, it does not");
    click(cx, &fx, "a/Beta");
    assert_eq!(at(cx, &fx), place("", "a/Beta"));
    click(cx, &fx, "a/b");
    click(cx, &fx, "a/b/c");
    assert_eq!(at(cx, &fx), place("", "a/b/c"));
    let shown = ["a", ".b", "..c", "..empty", ".Beta", ".dots", ".empty"];
    assert_eq!(tree(cx, &fx)[1..], shown, "a click opens it");
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(at(cx, &fx), place("", "a/b"), "Up, below the root");

    // The way back through all of that leaves the root where it was.
    for folder in ["a/b/c", "a/b", "a/Beta", "a/b", "a"] {
        run(cx, &fx, CommandId::GoBack);
        assert_eq!(at(cx, &fx), place("", folder));
    }
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(at(cx, &fx), place("a/b", "a/b"), "before it was rebuilt");
    run(cx, &fx, CommandId::GoForward);
    assert_eq!(at(cx, &fx), place("", "a"));
}

/// `~/docs/notes`, then a jump to `~/music`, then Back: the root is `~/docs`
/// again, though `~`, the root in between, holds it too.
#[gpui_kit::test]
fn a_jump_takes_the_root_with_it_and_back_restores_it(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    navigate(cx, &fx, &fx.root.join("a/Beta"));
    assert_eq!(at(cx, &fx), place("a", "a/Beta"));
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"));
    run(cx, &fx, CommandId::GoForward);
    // The history menu, straight to the first place.
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.go_to_history(0, cx))
    });
    settle(cx, &fx);
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"));

    // To a folder in the tree already, and to the folder it is in.
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    for folder in ["a", "a/b", "a/b/c"] {
        click(cx, &fx, folder);
    }
    assert_eq!(at(cx, &fx), place("", "a/b/c"));
    let steps = pane_state(cx, &fx, |st| st.history_menu().len());
    let crumb = fx.root.join("a/b/c");
    navigate(cx, &fx, &crumb);
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"), "its own breadcrumb");
    let after = pane_state(cx, &fx, |st| st.history_menu().len());
    assert_eq!(steps, after, "the file list did not move");
}

/// A folder of an outer column is a jump, by a click and by "Open", the one
/// that holds the tree's root too.
#[gpui_kit::test]
fn a_folder_of_an_outer_column_rebuilds_the_tree_around_it(cx: &mut TestAppContext) {
    for by_menu in [false, true] {
        let fx = fixture_with_columns(cx, CommandId::MillerLayers2);
        assert_eq!(column_texts(cx, &fx, 0)[..2], ["A", "b"]);
        assert_eq!(tree_at(cx, &fx, 1), ["B", "c", "empty"]);
        if by_menu {
            let b = entry_id(&fx.root.join("a/b"));
            with_window(cx, &fx, |w, cx| w.right_click(b, cx));
            settle(cx, &fx);
            menu_click(cx, &fx, "Open");
        } else {
            click(cx, &fx, "a/b");
        }
        assert_eq!(at(cx, &fx), place("a", "a/b"), "by menu: {by_menu}");
        let shown = ["A", "b", "Beta", "dots", "empty"];
        assert_eq!(tree_at(cx, &fx, 1), shown);
    }
}

/// The outer columns lead to the root, not to the pane's folder.
#[gpui_kit::test]
fn three_columns_end_in_the_tree(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers3);
    let pane = pane_id(cx, &fx);
    click(cx, &fx, "a/b/empty");
    run(cx, &fx, CommandId::GoUp);
    assert!(column(cx, &fx, pane, 2).is_some() && column(cx, &fx, pane, 3).is_none());
    assert_eq!(column_texts(cx, &fx, 1)[..2], ["A", "b"]);
    assert_eq!(tree_at(cx, &fx, 2), ["B", "c", "empty"]);
}

/// The folder the pane is in closes and opens under a click, and the file
/// list stays. A folder closed over the one the pane is in does not move it
/// either.
#[gpui_kit::test]
fn a_click_on_the_folder_shown_closes_it_and_leaves_the_list(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    let open = ["a", ".b", ".Beta", ".dots", ".empty"];
    assert_eq!(tree(cx, &fx)[1..], open);
    assert!(find(cx, &fx, "open-folder").is_some(), "an open folder");
    click(cx, &fx, "a");
    assert_eq!(tree(cx, &fx)[1..], ["a"]);
    assert!(find(cx, &fx, "open-folder").is_none());
    assert_eq!(path(cx, &fx), fx.root.join("a"));

    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    click(cx, &fx, "a/b/c");
    key(cx, &fx, "left left left");
    assert_eq!(tree(cx, &fx)[1..], open, "b closed over c");
    assert_eq!(at(cx, &fx), place("", "a/b/c"), "the list stays");
}

/// The second press of a double click does not close what the first opened.
#[gpui_kit::test]
fn a_double_click_opens_a_folder_once(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    let steps = pane_state(cx, &fx, |st| st.history_menu().len());
    let a = entry_id(&fx.root.join("a"));
    with_window(cx, &fx, |w, cx| w.double_click(a, cx));
    settle(cx, &fx);
    assert_eq!(tree(cx, &fx).len(), 6, "still open");
    let after = pane_state(cx, &fx, |st| st.history_menu().len());
    assert_eq!(steps, after);
}

/// "Open as Root" is on the menu of a folder in any column, and only there.
/// It is one step in the history; in the folder itself only the root moves.
#[gpui_kit::test]
fn open_as_root_moves_the_root_and_back_undoes_it(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers2);
    let as_root = |cx: &mut TestAppContext, folder: &str| {
        let row = entry_id(&fx.root.join(folder));
        with_window(cx, &fx, |w, cx| w.right_click(row, cx));
        settle(cx, &fx);
        menu_click(cx, &fx, "Open as Root");
    };
    as_root(cx, "a/Beta");
    assert_eq!(at(cx, &fx), place("a/Beta", "a/Beta"));
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"));

    let steps = pane_state(cx, &fx, |st| st.history_menu().len());
    as_root(cx, "a/b/c");
    assert_eq!(at(cx, &fx), place("a/b/c", "a/b/c"));
    let after = pane_state(cx, &fx, |st| st.history_menu().len());
    assert_eq!(steps, after, "no step");

    // Not in the file list's menu.
    navigate(cx, &fx, &fx.root.join("a"));
    let row = list_entry_id(&fx.root.join("a/dots"));
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    let menu = find(cx, &fx, "popup-menu").expect("its menu");
    assert!(!texts_in(cx, &fx, menu).contains(&"Open as Root".into()));
}

/// #2667: the tree's menu says what it is called and how to turn it off.
#[gpui_kit::test]
fn the_menu_says_what_the_tree_is(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    let row = entry_id(&fx.root.join("a/b/c"));
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    menu_click(cx, &fx, "What's This?");
    let said = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        said.iter()
            .any(|(_, text)| text.contains("Miller Folder Peek")
                && text.contains("Settings")
                && text.contains("command palette")),
        "{said:?}"
    );
}

/// The root goes with the folder the pane falls back from, unless it is
/// still there.
#[gpui_kit::test]
fn a_root_that_is_deleted_is_rebuilt(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    fs::remove_dir_all(fx.root.join("a/b/c")).unwrap();
    run(cx, &fx, CommandId::Refresh);
    settle(cx, &fx);
    assert_eq!(at(cx, &fx), place("a/b", "a/b"), "the root is there");
    fs::remove_dir_all(fx.root.join("a/b")).unwrap();
    run(cx, &fx, CommandId::Refresh);
    settle(cx, &fx);
    assert_eq!(at(cx, &fx), place("", "a"));
}

/// Each pane has its own root and open folders, apart from Folder Peek's.
#[gpui_kit::test]
fn panes_keep_their_own_trees(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| s.set_miller_layers(1));
    let first = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    run(cx, &fx, CommandId::SplitRight);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    let open = |cx: &mut TestAppContext, pane: &Entity<explorer_gpui::ui::pane::PaneView>| {
        pane.read_with(cx, |p, _| {
            (p.state.miller_root().unwrap(), p.state.miller_open.paths())
        })
    };
    let second = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    assert_eq!(open(cx, &first), (s(&fx.root.join("a/b")), vec![]));
    assert_eq!(
        open(cx, &second),
        (s(&fx.root), vec![s(&fx.root.join("a"))])
    );
    let peeked = second.read_with(cx, |p, _| p.state.is_expanded(&s(&fx.root.join("a"))));
    assert!(!peeked, "not a peek of the list");
}

/// One Tab stop, whose keys move, open and close without touching the file
/// list; Enter and Space do what a click does.
#[gpui_kit::test]
fn the_keys_walk_the_tree_and_only_enter_moves_the_list(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    let ring = |cx: &mut TestAppContext| -> Option<String> {
        let ring = find(cx, &fx, "miller-focus-ring")?;
        let names = tree(cx, &fx);
        let row = |cx: &mut TestAppContext, name: &str| {
            texts_in(cx, &fx, ring).contains(&name.to_string())
        };
        (names.iter())
            .map(|n| n.trim_start_matches('.').to_string())
            .find(|n| row(cx, n))
    };
    let mut steps = 0;
    while ring(cx).is_none() {
        steps += 1;
        assert!(steps < 20, "Shift+Tab never reached the tree");
        key(cx, &fx, "shift-tab");
    }
    assert_eq!(ring(cx).as_deref(), Some("a"), "on the folder shown");
    let mut press = |keys: &str, want: &str, shown: &[&str]| {
        key(cx, &fx, keys);
        assert_eq!(ring(cx).as_deref(), Some(want), "{keys}");
        assert_eq!(tree(cx, &fx)[1..], *shown, "{keys}");
        assert_eq!(path(cx, &fx), fx.root.join("a"), "{keys}: the list stays");
    };
    let open = ["a", ".b", ".Beta", ".dots", ".empty"];
    let deep = ["a", ".b", "..c", "..empty", ".Beta", ".dots", ".empty"];
    press("up", "a", &["a"]);
    press("right", "a", &open);
    press("right", "b", &open);
    press("right", "b", &deep);
    press("down", "c", &deep);
    press("left", "b", &deep);
    press("left", "b", &open);
    press("end", "empty", &open);
    press("home", "a", &open);
    press("down down", "Beta", &open);
    key(cx, &fx, "enter");
    assert_eq!(at(cx, &fx), place("", "a/Beta"));
    assert_eq!(ring(cx).as_deref(), Some("Beta"), "the tree has the keys");
    key(cx, &fx, "up space");
    assert_eq!(at(cx, &fx), place("", "a/b"));
    assert_eq!(tree(cx, &fx)[1..], deep);
    // Out in one step, either way.
    key(cx, &fx, "tab");
    assert_eq!(ring(cx), None);
    key(cx, &fx, "shift-tab");
    assert_eq!(ring(cx).as_deref(), Some("b"));
}

/// Folders made and removed below the root show at every level, and one that
/// went is not open when it comes back.
#[gpui_kit::test]
fn open_folders_follow_the_disk(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    let changed = |cx: &mut TestAppContext, folder: &str| {
        assert!(fx.watcher.changed(&fx.root.join(folder)) > 0, "{folder}");
        settle(cx, &fx);
        cx.executor().advance_clock(Duration::from_millis(500));
        settle(cx, &fx);
    };
    navigate(cx, &fx, &fx.root.join("a"));
    fs::create_dir(fx.root.join("a/b/new")).unwrap();
    changed(cx, "a/b");
    let shown = ["a", ".b", "..c", "..empty", "..new", ".Beta"];
    assert_eq!(tree(cx, &fx)[1..7], shown);
    fs::remove_dir_all(fx.root.join("a/b")).unwrap();
    changed(cx, "a");
    assert_eq!(tree(cx, &fx)[1..], ["a", ".Beta", ".dots", ".empty"]);
    fs::create_dir_all(fx.root.join("a/b/c")).unwrap();
    changed(cx, "a");
    assert_eq!(tree(cx, &fx)[1..3], ["a", ".b"]);
    assert_eq!(tree(cx, &fx)[3], ".Beta", "closed");
}

/// Hidden files, Hide Empty and drops reach every level.
#[gpui_kit::test]
fn deep_folders_are_filtered_and_take_drops(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    run(cx, &fx, CommandId::ToggleHidden);
    assert!(tree(cx, &fx).contains(&"..hidden".to_string()));
    run(cx, &fx, CommandId::ToggleHidden);
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);
    assert_eq!(tree(cx, &fx)[1..], ["a", ".b", "..c"]);
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);
    let (beta, empty) = (fx.root.join("a/Beta"), fx.root.join("a/b/empty"));
    with_window(cx, &fx, |w, cx| {
        w.drag_to(entry_id(&beta), entry_id(&empty), cx)
    });
    settle(cx, &fx);
    assert!(empty.join("Beta").is_dir() && !beta.exists());
    assert!(!tree(cx, &fx).contains(&".Beta".into()), "seen at once");
}

/// The tree scrolls to the folder opened elsewhere, but only where that is
/// out of view.
#[gpui_kit::test]
fn the_tree_scrolls_only_to_a_folder_out_of_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..60 {
        fs::create_dir(fx.root.join(format!("a/many{i:02}"))).unwrap();
    }
    navigate(cx, &fx, &fx.root.join("a"));
    run(cx, &fx, CommandId::MillerLayers1);
    click(cx, &fx, "a");
    let top = |cx: &mut TestAppContext, folder: &str| {
        find(cx, &fx, entry_id(&fx.root.join(folder))).map(|b| b.top())
    };
    let b = top(cx, "a/b");
    assert!(b.is_some() && top(cx, "a/many59").is_none());
    let list = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let open = |cx: &mut TestAppContext, name: &str| {
        let folder = s(&fx.root.join("a").join(name));
        list.update(cx, |p, cx| {
            p.state.selection.select_only(folder);
            cx.notify();
        });
        run(cx, &fx, CommandId::OpenSelected);
    };
    open(cx, "Beta");
    assert_eq!(top(cx, "a/b"), b, "in view: it stays");
    run(cx, &fx, CommandId::GoUp);
    open(cx, "many59");
    let pane = pane_id(cx, &fx);
    let column = column(cx, &fx, pane, 0).unwrap();
    let last = find(cx, &fx, entry_id(&fx.root.join("a/many59"))).expect("scrolled to");
    assert!(last.bottom() <= column.bottom() && last.top() > column.top());
}

/// A lone pane's columns in the left island hold the tree too.
#[gpui_kit::test]
fn the_tree_works_in_the_left_island(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| {
        s.layout_theme = "floating-islands".into();
        s.show_sidebar = false;
    });
    run(cx, &fx, CommandId::MillerLayers1);
    assert!(find(cx, &fx, "miller-island").is_some());
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    key(cx, &fx, "down enter");
    assert_eq!(at(cx, &fx), place("", "a/b/c"));
    assert_eq!(tree(cx, &fx)[1..4], ["a", ".b", "..c"]);
}

/// A line under the icon of each open folder a row is in, in the theme's
/// `--tree-line`, and `--tree-line-active` for the group the pane is in.
#[gpui_kit::test]
fn depth_lines_take_the_themes_colours(cx: &mut TestAppContext) {
    use common::paint::{composite_at, painted_quads};
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    let css = r#"[data-theme="lined"] { color-scheme: dark; --theme-name: "Lined"; --tree-line: #102030; --tree-line-active: #ff8800; }"#;
    let themes =
        explorer_gpui::domain::theme::ThemeCatalog::new(&[("lined.css".into(), css.into())]);
    cx.update(|cx| cx.global_mut::<AppState>().themes = themes);
    settings(cx, &fx, |s| s.theme = "lined".into());
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    let c = s(&fx.root.join("a/b/c"));
    let line = |cx: &mut TestAppContext, row: &str, depth: usize| {
        find(cx, &fx, id(format!("miller-line-{row}-{depth}")))
    };
    let (outer, inner) = (line(cx, &c, 0).unwrap(), line(cx, &c, 1).unwrap());
    assert!(line(cx, &c, 2).is_none());
    let (quads, scale) = painted_quads(cx, fx.handle);
    let color = |b: Bounds<Pixels>| {
        let at = b.center();
        let c = composite_at(&quads, scale, point(f32::from(at.x), f32::from(at.y)));
        [c.r, c.g, c.b].map(|part| (part * 255.).round() as u8)
    };
    assert_eq!(color(outer), [0x10, 0x20, 0x30]);
    assert_eq!(color(inner), [0xff, 0x88, 0x00]);
    // Unbroken from row to row, under the open folder's icon.
    let next = line(cx, &s(&fx.root.join("a/b/empty")), 1).unwrap();
    assert!(near(inner.bottom(), next.top(), 0.6));
    let icon = find(cx, &fx, id(format!("icon-{}", s(&fx.root.join("a/b"))))).unwrap();
    assert!(near(inner.center().x, icon.center().x, 1.));
}

/// Miller Folder Peek is independent of regular Folder Peek (#2645): turning
/// regular Folder Peek off keeps the Miller tree, and turning Miller Folder
/// Peek off makes the last column plain even while regular Folder Peek is on.
#[gpui_kit::test]
fn with_miller_folder_peek_off_the_columns_follow_the_pane(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| {
        s.folder_peek = false;
        s.miller_folder_peek = true;
    });
    run(cx, &fx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(
        at(cx, &fx),
        place("a/b", "a/b"),
        "Miller tree stays on when only regular folder_peek is off"
    );

    let toggled = cx.read(|cx| {
        AppState::get(cx).settings.with(
            explorer_gpui::domain::settings::SettingKey::MillerFolderPeek,
            explorer_gpui::domain::settings::SettingValue::Bool(false),
        )
    });
    assert!(!toggled.miller_folder_peek);

    let fx = fixture_with(cx, |s| {
        s.folder_peek = true;
        s.miller_folder_peek = false;
    });
    run(cx, &fx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(column_texts(cx, &fx, 0)[0], "A", "it moved up as well");
    click(cx, &fx, "a/Beta");
    assert_eq!(path(cx, &fx), fx.root.join("a/Beta"));
    assert!(find(cx, &fx, "open-folder").is_none());
    let row = entry_id(&fx.root.join("a/dots"));
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    let menu = find(cx, &fx, "popup-menu").expect("its menu");
    let items = texts_in(cx, &fx, menu);
    assert!(!items.contains(&"Open as Root".into()));
    assert!(!items.contains(&"What's This?".into()));
}

/// #2646: clicking an already open folder collapses its tree even when the
/// pane is currently in a child or sibling folder.
#[gpui_kit::test]
fn clicking_an_already_open_folder_collapses_it_from_any_child_or_sibling(cx: &mut TestAppContext) {
    let fx = fixture_with_columns(cx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::GoUp);
    run(cx, &fx, CommandId::GoUp);
    click(cx, &fx, "a");
    click(cx, &fx, "a/b");
    click(cx, &fx, "a/b/c");
    assert_eq!(
        tree(cx, &fx)[1..],
        ["a", ".b", "..c", "..empty", ".Beta", ".dots", ".empty"]
    );
    // From child a/b/c, clicking open ancestor a/b collapses a/b.
    click(cx, &fx, "a/b");
    assert_eq!(tree(cx, &fx)[1..], ["a", ".b", ".Beta", ".dots", ".empty"]);
    assert_eq!(at(cx, &fx), place("", "a/b"));

    // Re-open a/b, navigate to sibling a/Beta, then click open a/b: collapses a/b.
    click(cx, &fx, "a/b");
    click(cx, &fx, "a/Beta");
    assert!(tree(cx, &fx).contains(&"..c".to_string()));
    click(cx, &fx, "a/b");
    assert!(!tree(cx, &fx).contains(&"..c".to_string()));
    assert_eq!(at(cx, &fx), place("", "a/b"));
}

/// #2647: the Miller folder peek tree's current root header is highlighted
/// both when browsing inside it and when the pane is at the root itself.
#[gpui_kit::test]
fn the_current_root_header_is_highlighted(cx: &mut TestAppContext) {
    use common::paint::{f32_bounds, painted_quads, top_paint};
    let fx = fixture_with_columns(cx, CommandId::MillerLayers2);
    let pane = pane_id(cx, &fx);
    let header_paint = |cx: &mut TestAppContext, col: usize| {
        let header = find(cx, &fx, id(format!("miller-header-{pane}-{col}"))).unwrap();
        let h = f32_bounds(header);
        let (quads, scale) = painted_quads(cx, fx.handle);
        top_paint(
            &quads,
            scale,
            point(h.right() - 3., h.top() + h.size.height / 2.),
        )
    };
    let plain_header = header_paint(cx, 0);
    let tree_header_child = header_paint(cx, 1);
    assert_ne!(
        tree_header_child, plain_header,
        "tree root header is highlighted even when browsing a child"
    );
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(at(cx, &fx), place("a/b", "a/b"));
    let tree_header_root = header_paint(cx, 1);
    assert_ne!(
        tree_header_root, plain_header,
        "tree root header is highlighted when at the root itself"
    );
}

/// The file commands act on the folder the keys moved to, in the pane and in
/// the left island, and on the pane's folder after a click.
#[gpui_kit::test]
fn file_keys_work_from_the_tree(cx: &mut TestAppContext) {
    for layout in ["default", "floating-islands"] {
        let fx = fixture_with(cx, |s| s.layout_theme = layout.into());
        run(cx, &fx, CommandId::MillerLayers1);
        let island = find(cx, &fx, "miller-island").is_some();
        assert_eq!(island, layout == "floating-islands");
        click(cx, &fx, "a/b/empty");
        key(cx, &fx, "up ctrl-x");
        click(cx, &fx, "a/b/empty");
        key(cx, &fx, "down up down ctrl-x");
        let cut = |cx: &mut TestAppContext, folder: &str| {
            let folder = s(&fx.root.join(folder));
            cx.read(|cx| AppState::get(cx).clipboard.is_cut(&folder))
        };
        assert!(cut(cx, "a/b/empty") && !cut(cx, "a/b/c"), "{layout}");
        key(cx, &fx, "up ctrl-x");
        assert!(cut(cx, "a/b/c"), "{layout}");
        // Pasted into the folder a click went to.
        click(cx, &fx, "a/b/empty");
        key(cx, &fx, "ctrl-v");
        assert!(fx.root.join("a/b/empty/c").is_dir(), "{layout}");
    }
}

/// With Auto-Enter on, a folder with one subfolder still closes under a
/// second click.
#[gpui_kit::test]
fn a_click_stops_at_the_folder_clicked(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| s.auto_enter_single_subdir = true);
    run(cx, &fx, CommandId::MillerLayers1);
    fs::create_dir(fx.root.join("a/b/c/lone")).unwrap();
    click(cx, &fx, "a/b/empty");
    click(cx, &fx, "a/b/c");
    assert_eq!(at(cx, &fx), place("a/b", "a/b/c"));
    assert_eq!(tree(cx, &fx), ["B", "c", ".lone", "empty"]);
    click(cx, &fx, "a/b/c");
    assert_eq!(tree(cx, &fx), ["B", "c", "empty"]);
    let home = pane_state(cx, &fx, |st| st.back_at_home().miller_open.clone());
    let here = pane_state(cx, &fx, |st| st.miller_open.clone());
    assert_eq!(home, here, "kept while the home screen shows");
}
