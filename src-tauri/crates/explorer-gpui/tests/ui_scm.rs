//! Source Control panel: the filter, the diff in the preview pane and the
//! per-file history (#2022 batch G), against a REAL temp repository driven
//! with the git CLI. Mirrors `e2e/scm-filter.spec.ts`,
//! `e2e/scm-diff-view.spec.ts` and `e2e/scm-file-history.spec.ts`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Two commits (the second touches only src/index.css), then: src/App.tsx
/// edited and staged; src/index.css and README.md edited; three untracked
/// files. Six pending rows: 1 staged, 2 changes, 3 untracked. Every edit
/// changes the file's size (see `tests/ui_git.rs` on the racy index).
fn repo() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::create_dir_all(root.join("src/components")).unwrap();
    for (p, c) in [
        ("src/App.tsx", "old line\n"),
        ("src/index.css", "body {}\n"),
        ("src/components/Button.tsx", "button\n"),
        ("README.md", "readme\n"),
    ] {
        fs::write(root.join(p), c).unwrap();
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("src/index.css"), "body { margin: 0 }\n").unwrap();
    git(&root, &["commit", "-q", "-am", "Style the body"]);
    fs::write(root.join("src/App.tsx"), "new content here\n").unwrap();
    git(&root, &["add", "src/App.tsx"]);
    fs::write(
        root.join("src/index.css"),
        "body { margin: 1px }\n/* edited */\n",
    )
    .unwrap();
    fs::write(root.join("README.md"), "readme, edited\n").unwrap();
    for p in ["logo.svg", "notes.txt", "todo.md"] {
        fs::write(root.join(p), "u\n").unwrap();
    }
    (dir, root)
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let (dir, root) = repo();
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.show_git_status = true;
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1400.), px(900.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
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
        watcher,
    };
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-shift-g");
    assert!(exists(cx, &fx, "scm-panel"));
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 4);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.try_find(id).is_some()
    })
    .unwrap()
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn panel(cx: &mut TestAppContext, fx: &Fixture) -> Entity<explorer_gpui::ui::scm::ScmPanel> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .scm_panel(cx)
            .expect("panel shown")
    })
}

/// The rows each section shows, as (section, path).
fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(&'static str, String)> {
    use explorer_gpui::domain::git::Section;
    let p = panel(cx, fx);
    p.read_with(cx, |p, _| {
        Section::ALL
            .iter()
            .flat_map(|s| {
                p.state()
                    .rows(*s)
                    .into_iter()
                    .map(|r| (s.key(), r.path.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

fn filter(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    let p = panel(cx, fx);
    let id = p.read_with(cx, |p, _| p.filter_input().entity_id());
    click(cx, fx, ElementId::from(("input", id)));
    cx.update_window(fx.handle, |_, w, cx| {
        w.press("ctrl-a", cx);
        w.press("backspace", cx);
        if !text.is_empty() {
            w.input(text, cx);
        }
    })
    .unwrap();
    settle(cx, fx);
}

fn painted_rows(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        // Rows with painted text (a name and a status letter each).
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter_map(|t| {
                t.path().iter().find_map(|id| match id {
                    ElementId::Name(n) if n.starts_with("scm-row-") => Some(n.to_string()),
                    _ => None,
                })
            })
            .collect::<std::collections::HashSet<_>>()
            .len()
    })
    .unwrap()
}

// ── Filter (#517) ────────────────────────────────────────────────────────

/// "narrows the pending file list to fuzzy matches" and "Escape clears the
/// filter and keeps the full list".
#[gpui_kit::test]
fn the_filter_narrows_fuzzily_and_escape_restores_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(exists(cx, &fx, "scm-filter"), "something to filter");
    assert_eq!(rows(cx, &fx).len(), 6);
    assert_eq!(painted_rows(cx, &fx), 6);
    filter(cx, &fx, "idx");
    assert_eq!(rows(cx, &fx), [("changes", "src/index.css".to_string())]);
    assert_eq!(painted_rows(cx, &fx), 1);
    filter(cx, &fx, "zzzz");
    assert!(rows(cx, &fx).is_empty());
    assert_eq!(
        texts_in(cx, &fx, "scm-no-match"),
        ["No changed files match the filter"]
    );
    assert!(!exists(cx, &fx, "scm-clean"), "not a clean tree");
    keys(cx, &fx, "escape");
    assert_eq!(rows(cx, &fx).len(), 6);
    assert!(!exists(cx, &fx, "scm-no-match"));
}

/// "a folder with no pending changes still reads as clean under a stale
/// filter" (and the field stays, so the query can be cleared).
#[gpui_kit::test]
fn a_stale_filter_over_a_clean_folder_reads_as_clean(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    filter(cx, &fx, "logo");
    assert_eq!(rows(cx, &fx), [("untracked", "logo.svg".to_string())]);
    let components = s(&fx.root.join("src/components"));
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&components, cx));
    settle(cx, &fx);
    assert!(exists(cx, &fx, "scm-clean"), "a clean folder says so");
    assert!(!exists(cx, &fx, "scm-no-match"));
    assert!(
        exists(cx, &fx, "scm-filter"),
        "the live query keeps its field"
    );
    let p = panel(cx, &fx);
    let value = p.read_with(cx, |p, cx| p.filter_input().read(cx).value().to_string());
    assert_eq!(value, "logo");
}

/// "filtering does not change what a commit acts on": with the staged file
/// filtered out, Commit still commits it.
#[gpui_kit::test]
fn filtering_never_changes_what_a_commit_takes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    filter(cx, &fx, "logo");
    assert!(rows(cx, &fx).iter().all(|(s, _)| *s != "staged"));
    let p = panel(cx, &fx);
    let id = p.read_with(cx, |p, _| p.message_input().entity_id());
    click(cx, &fx, ElementId::from(("input", id)));
    cx.update_window(fx.handle, |_, w, cx| w.input("filtered commit", cx))
        .unwrap();
    settle(cx, &fx);
    click(cx, &fx, "scm-commit");
    let log = git(&fx.root, &["log", "-1", "--name-only", "--format=%s"]);
    assert!(log.starts_with("filtered commit"), "{log}");
    assert!(log.contains("src/App.tsx"), "{log}");
}

// ── Diff in the preview (#55) ────────────────────────────────────────────

fn preview_diff(cx: &mut TestAppContext, fx: &Fixture) -> (Option<String>, Vec<String>) {
    fx.ws.read_with(cx, |ws, cx| {
        let p = ws.preview().read(cx);
        (p.diff_target().map(|t| t.path.clone()), p.diff_lines())
    })
}

/// "clicking a staged row shows diff in preview pane", "clicking unstaged
/// row shows unstaged badge", "switching files updates the diff", "diff
/// shows file path in info section" and "selecting a file in the explorer
/// clears the diff".
#[gpui_kit::test]
fn a_clicked_row_shows_its_diff_until_the_explorer_selects(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-staged-src/App.tsx");
    assert!(
        cx.update(|cx| AppState::get(cx).settings.show_preview_pane),
        "the preview opens"
    );
    assert_eq!(texts_in(cx, &fx, "preview-filename"), ["App.tsx"]);
    assert_eq!(texts_in(cx, &fx, "diff-staged"), ["staged"]);
    let (shown, lines) = preview_diff(cx, &fx);
    assert_eq!(shown.as_deref(), Some("src/App.tsx"));
    assert!(lines.contains(&"-old line".to_string()), "{lines:?}");
    assert!(
        lines.contains(&"+new content here".to_string()),
        "{lines:?}"
    );
    assert_eq!(texts_in(cx, &fx, "preview-diff-path"), ["src/App.tsx"]);

    click(cx, &fx, "scm-row-changes-README.md");
    assert_eq!(texts_in(cx, &fx, "preview-filename"), ["README.md"]);
    assert_eq!(texts_in(cx, &fx, "diff-unstaged"), ["unstaged"]);
    assert!(preview_diff(cx, &fx)
        .1
        .contains(&"+readme, edited".to_string()));

    let readme = format!("entry-{}", s(&fx.root.join("README.md")));
    click(cx, &fx, SharedString::from(readme));
    assert_eq!(
        preview_diff(cx, &fx).0,
        None,
        "the explorer took the preview"
    );
    assert!(!exists(cx, &fx, "diff-unstaged"));
}

/// The diff follows the working tree: an edit made outside the app shows
/// once the repository watch reloads the panel (no stale diff).
#[gpui_kit::test]
fn an_outside_edit_updates_the_diff_shown(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-changes-src/index.css");
    assert!(preview_diff(cx, &fx)
        .1
        .contains(&"+/* edited */".to_string()));
    fs::write(
        fx.root.join("src/index.css"),
        "body { margin: 2px }\n/* edited again, elsewhere */\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    let lines = preview_diff(cx, &fx).1;
    assert!(
        lines.contains(&"+/* edited again, elsewhere */".to_string()),
        "{lines:?}"
    );
    assert!(!lines.contains(&"+/* edited */".to_string()));
}

// ── Containment (`preview-containment.spec.ts`, SCM diffs) ──────────────

const LONG_DIFF_PATH: &str =
    "src/main/java/com/example/project/service/impl/UserAccountServiceImplementation.java";

/// The preview's checks for one layout: inside the window, two lines of
/// content, a readable info column, and nothing out of its region.
fn assert_preview_contained(cx: &mut TestAppContext, fx: &Fixture, zoom: u32, at: &str) {
    use common::layout;
    let z = zoom as f32 / 100.;
    let window = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap();
    let pane = bounds_of(cx, fx, "preview-pane").expect("the preview");
    assert!(
        pane.right() <= window.width + px(1.) && pane.bottom() <= window.height + px(1.),
        "{at}: pane {pane:?} in {window:?}"
    );
    let content = bounds_of(cx, fx, "preview-diff-lines").expect("content");
    assert!(content.size.height >= px(40. * z - 1.), "{at}: {content:?}");
    let info = bounds_of(cx, fx, "preview-diff-info").expect("info");
    assert!(info.size.width >= px(96. * z - 1.), "{at}: {info:?}");
    let rect = layout::Rect::of(pane);
    let surface = cx
        .update_window(fx.handle, |_, w, _| layout::preview_surface(w, rect, at))
        .unwrap();
    layout::assert_clean(&surface, at);
}

/// An unstaged diff with a long path and a staged diff stay inside each
/// dock, at its default and minimum size, at 100% in a wide window and
/// 150% in a medium one; the info shows the whole path's label.
#[gpui_kit::test]
fn scm_diffs_are_contained_in_each_dock(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = fx.root.join(LONG_DIFF_PATH);
    fs::create_dir_all(long.parent().unwrap()).unwrap();
    fs::write(&long, "class UserAccountServiceImplementation {}\n").unwrap();
    git(&fx.root, &["add", LONG_DIFF_PATH]);
    // Only that path: App.tsx stays staged.
    git(
        &fx.root,
        &["commit", "-q", "-m", "long path", "--", LONG_DIFF_PATH],
    );
    fs::write(
        &long,
        "class UserAccountServiceImplementation { int edited; }\n",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    // Rows are opened in the default layout (where they are on screen),
    // then the layout under test is applied: the diff stays shown.
    let layout = |cx: &mut TestAppContext,
                  dock: &str,
                  (width, height): (f32, f32),
                  viewport: (f32, f32),
                  zoom: u32| {
        gpui_kit::VisualTestContext::from_window(fx.handle, cx)
            .simulate_resize(size(px(viewport.0), px(viewport.1)));
        let dock = dock.to_string();
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.preview_pane_position = dock;
                s.preview_pane_width = width;
                s.preview_pane_height = height;
                s.zoom_level = f64::from(zoom);
            })
        });
        settle(cx, &fx);
    };
    let long_row = format!("scm-row-changes-{LONG_DIFF_PATH}");
    for dock in ["right", "bottom", "top"] {
        for (size_name, dock_size) in [("default", (0., 0.)), ("minimum", (160., 120.))] {
            for (viewport, zoom) in [((1100., 720.), 100u32), ((900., 720.), 150)] {
                let at = format!("{size_name} {dock} dock at {zoom}% in {viewport:?}");
                layout(cx, "right", (0., 0.), (1400., 900.), 100);
                click(cx, &fx, SharedString::from(long_row.clone()));
                layout(cx, dock, dock_size, viewport, zoom);
                assert_eq!(
                    texts_in(cx, &fx, "preview-filename"),
                    ["UserAccountServiceImplementation.java"],
                    "{at}"
                );
                assert_eq!(
                    texts_in(cx, &fx, "preview-diff-path"),
                    [LONG_DIFF_PATH],
                    "{at}"
                );
                assert_preview_contained(cx, &fx, zoom, &format!("long-path diff, {at}"));
                layout(cx, "right", (0., 0.), (1400., 900.), 100);
                click(cx, &fx, "scm-row-staged-src/App.tsx");
                layout(cx, dock, dock_size, viewport, zoom);
                assert!(exists(cx, &fx, "diff-staged"), "{at}");
                assert_preview_contained(cx, &fx, zoom, &format!("staged diff, {at}"));
            }
        }
    }
}

// ── Per-file history (#518) ──────────────────────────────────────────────

/// "shows only the selected file's history in the git graph".
#[gpui_kit::test]
fn show_history_filters_the_graph_to_the_file(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(
        !exists(cx, &fx, "scm-history-untracked-logo.svg"),
        "untracked files have no history"
    );
    click(cx, &fx, "scm-history-changes-src/index.css");
    let graph = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).graph().expect("the graph opened")
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let subjects: Vec<String> = graph.read_with(cx, |g, _| {
            g.state().rows().iter().map(|r| r.summary.clone()).collect()
        });
        if subjects == ["Style the body", "init"] {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{subjects:?}");
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, &fx);
    }
    assert_eq!(
        graph.read_with(cx, |g, _| g.file_filter().to_string()),
        "src/index.css"
    );

    // README.md only changed in the first commit.
    click(cx, &fx, "scm-history-changes-README.md");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let subjects: Vec<String> = graph.read_with(cx, |g, _| {
            g.state().rows().iter().map(|r| r.summary.clone()).collect()
        });
        if subjects == ["init"] {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{subjects:?}");
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, &fx);
    }
}

/// Review finding: with the Source Control panel closed nothing re-checked
/// the diff, so an outside edit left it stale. The diff belongs to the
/// panel: closing the panel closes it.
#[gpui_kit::test]
fn closing_the_panel_closes_its_diff(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-changes-src/index.css");
    assert!(preview_diff(cx, &fx).0.is_some());
    keys(cx, &fx, "ctrl-shift-g");
    assert!(!exists(cx, &fx, "scm-panel"));
    assert_eq!(preview_diff(cx, &fx).0, None, "no diff outlives its panel");
}

fn bounds_of(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Option<Bounds<gpui_kit::Pixels>> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: Point<gpui_kit::Pixels>) {
    use gpui_kit::InputEvent as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    settle(cx, fx);
}

/// The parity report's SCM findings, as `ScmCommitPanel.svelte` and
/// `ScmSection.svelte` draw them: a full-width Commit button under Amend,
/// the filter as a filled field with its icon, status letters in the
/// status colour mixed with the text (not the file list's chip colours),
/// row buttons only while the row is hovered, and the Tree toggle grouping
/// rows under collapsible folders.
#[gpui_kit::test]
fn the_scm_panel_draws_and_groups_like_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel_box = bounds_of(cx, &fx, "scm-panel").expect("panel");
    let commit = bounds_of(cx, &fx, "scm-commit").expect("commit");
    let amend = bounds_of(cx, &fx, "scm-amend").expect("amend");
    assert!(
        (commit.size.width - (panel_box.size.width - px(17.))).abs() < px(1.5),
        "Commit spans the panel inside its 8px padding: {commit:?} in {panel_box:?}"
    );
    assert!(
        commit.top() >= amend.bottom(),
        "under Amend: {commit:?} / {amend:?}"
    );
    assert!((commit.size.height - px(26.)).abs() < px(0.5));
    let filter = bounds_of(cx, &fx, "scm-filter").expect("filter");
    assert!((filter.size.height - px(26.)).abs() < px(0.5), "{filter:?}");
    // The status letter sits at the row's right end; its colour is
    // `scm_letter_color` (domain test), not the file list's chip colour.
    let row = bounds_of(cx, &fx, "scm-row-changes-README.md").expect("row");
    let letter = bounds_of(cx, &fx, "scm-letter-changes-README.md").expect("M letter");
    assert!(
        (letter.size.width - px(14.)).abs() < px(0.5) && row.right() - letter.right() < px(9.),
        "a 14px letter at the row's end: {letter:?} in {row:?}"
    );
    // Row buttons: invisible at rest, shown under the pointer (their
    // fade-in backdrop paints only while the row is hovered).
    let actions = bounds_of(cx, &fx, "scm-actions-changes-README.md").expect("actions");
    let probe = gpui_kit::point(
        f32::from(actions.right()) - 2.,
        f32::from(actions.center().y),
    );
    let gradient_at = |cx: &mut TestAppContext| {
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        quads
            .iter()
            .filter_map(|q| common::paint::paint_at(q, scale, probe))
            .any(|p| p == common::paint::Paint::Gradient)
    };
    hover(
        cx,
        &fx,
        gpui_kit::point(panel_box.right() + px(200.), panel_box.top() + px(200.)),
    );
    assert!(!gradient_at(cx), "no buttons at rest");
    hover(cx, &fx, row.center());
    assert!(gradient_at(cx), "the buttons show while the row is hovered");
    // Tree view: src/App.tsx (staged) sits under a "src" folder, indented.
    assert!(!exists(cx, &fx, "scm-folder-staged-src"));
    click(cx, &fx, "scm-view-toggle");
    assert!(fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.scm_tree_view));
    assert_eq!(texts_in(cx, &fx, "scm-view-toggle"), ["Tree"]);
    let folder = bounds_of(cx, &fx, "scm-folder-staged-src").expect("src folder");
    let file = bounds_of(cx, &fx, "scm-row-staged-src/App.tsx").expect("App.tsx row");
    assert!(
        file.top() >= folder.bottom() - px(0.5),
        "the file follows its folder"
    );
    assert!(
        texts_in(cx, &fx, "scm-row-staged-src/App.tsx").contains(&"App.tsx".to_string()),
        "the tree row names the file alone"
    );
    // Layout invariants over the panel, flat and tree: rows and headers
    // inside it and apart, letters and buttons inside their rows.
    use common::layout::{self, Axis, Rect, Role};
    let surface = cx
        .update_window(fx.handle, |_, w, _| {
            layout::collect(
                w,
                "scm",
                &["scm-panel"],
                Rect::of(panel_box),
                Axis::Y,
                |id| {
                    if ["scm-row-", "scm-folder-", "scm-section-"]
                        .iter()
                        .any(|p| id.starts_with(p))
                    {
                        Some(Role::Item)
                    } else if id.starts_with("scm-letter-") || id.starts_with("scm-actions-") {
                        Some(Role::Part)
                    } else {
                        None
                    }
                },
            )
        })
        .unwrap();
    assert!(surface.nodes.len() > 10, "{}", surface.nodes.len());
    layout::assert_clean(&surface, "scm tree view");
    click(cx, &fx, "scm-folder-staged-src");
    assert!(!exists(cx, &fx, "scm-row-staged-src/App.tsx"), "collapsed");
    click(cx, &fx, "scm-folder-staged-src");
    assert!(
        exists(cx, &fx, "scm-row-staged-src/App.tsx"),
        "expanded again"
    );
    click(cx, &fx, "scm-view-toggle");
    assert_eq!(texts_in(cx, &fx, "scm-view-toggle"), ["List"]);
    assert!(!exists(cx, &fx, "scm-folder-staged-src"));
}

fn set_zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: u32) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
    settle(cx, fx);
}

/// `ScmCommitPanel.svelte` at the user's 140% zoom (PX-H4): the branch line
/// is as tall as its Tree/List toggle, a `<button>` at `line-height:
/// normal` (11px text: 13px line + 2x2 padding + 2x1 border = 19px), the
/// message box is its 52px minimum 6px below, and Amend and Commit follow.
/// The parity harness found the box starting ~2px low (the toggle took the
/// body's 1.5 line height, 22px) and its text 8px low and a size too big.
#[gpui_kit::test]
fn the_commit_panel_header_and_message_box_match_the_css_heights(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let scale = zoom as f32 / 100.0;
        let branch = bounds_of(cx, &fx, "scm-branch").expect("branch line");
        let toggle = bounds_of(cx, &fx, "scm-view-toggle").expect("toggle");
        let message = bounds_of(cx, &fx, "scm-message").expect("message box");
        let commit = bounds_of(cx, &fx, "scm-commit").expect("commit");
        let near = |a: gpui_kit::Pixels, want: f32, what: &str| {
            assert!(
                (f32::from(a) - want * scale).abs() <= 1.5,
                "{zoom}%: {what} {a:?}, want {}",
                want * scale
            )
        };
        near(toggle.size.height, 19.0, "toggle height");
        near(branch.size.height, 19.0, "branch line height");
        near(
            message.top() - branch.bottom(),
            6.0,
            "gap above the message",
        );
        near(message.size.height, 52.0, "message box height");
        near(commit.size.height, 26.0, "commit height");
        // Message, 6px, Amend (13px box in a 18px line), 8px, Commit.
        near(
            commit.top() - message.bottom(),
            6.0 + 18.0 + 8.0,
            "message to commit",
        );
    }
}

/// `.commit-btn:disabled { opacity: .4 }` fades the whole button as one
/// group (PX-H3): the label stays as readable against the fill as 40% of
/// the enabled contrast. GPUI's `opacity` faded the label over the already
/// faded fill, so the harness saw it almost vanish. The painted fill is
/// the group's result, opaque.
#[gpui_kit::test]
fn the_disabled_commit_button_fades_fill_and_label_as_one_group(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let commit = bounds_of(cx, &fx, "scm-commit").expect("commit");
    let (fill, _) = cx.update(|cx| ui::theme::Tokens::get(cx).t.disabled_commit_button());
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    // Left of the icon and label, a pixel clear of the rounded corner.
    let at = gpui_kit::point(
        f32::from(commit.left()) + 12.0,
        f32::from(commit.center().y),
    );
    let paint = common::paint::top_paint(&quads, scale, at);
    assert_eq!(
        paint,
        Some(common::paint::Paint::Solid(ui::theme::hsla(fill))),
        "the disabled fill is the faded accent over the pane, opaque"
    );
}

/// KIT-B-R11 review: a press holds the element pressed whatever its
/// tooltip then says. The Tree toggle's title changes with the press
/// ("Switch to tree view" to "Switch to flat list"); keyed by text, the
/// new title counted as another target and showed under the pointer.
#[gpui_kit::test]
fn a_toggle_whose_title_changes_on_its_press_stays_held(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let toggle = bounds_of(cx, &fx, "scm-view-toggle").expect("toggle");
    let wait = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        settle(cx, &fx);
    };
    hover(cx, &fx, toggle.center());
    wait(cx);
    assert_eq!(texts_in(cx, &fx, "tooltip"), ["Switch to tree view"]);
    click(cx, &fx, "scm-view-toggle");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    // The pointer moves on the toggle: its new title stays held.
    hover(cx, &fx, toggle.center() + gpui_kit::point(px(1.), px(0.)));
    wait(cx);
    assert!(
        texts_in(cx, &fx, "tooltip").is_empty(),
        "held until the pointer leaves"
    );
    // It leaves and comes back: the new title shows.
    hover(cx, &fx, toggle.center() + gpui_kit::point(px(0.), px(200.)));
    hover(cx, &fx, toggle.center());
    wait(cx);
    assert_eq!(texts_in(cx, &fx, "tooltip"), ["Switch to flat list"]);
}

/// TXT-R3: the filter's and the commit message's placeholders take their
/// CSS colour, `--text-tertiary` (`.scm-filter-input::placeholder`,
/// `ScmSidebarView.svelte:483-485`; `.commit-message::placeholder`,
/// `ScmCommitPanel.svelte:172-174`), not the kit's muted (secondary) text,
/// in a light and a dark theme.
#[gpui_kit::test]
fn the_filter_and_message_placeholders_take_their_css_colour(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for theme in ["light", "dark"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        settle(cx, &fx);
        let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
        assert_eq!(t.dark, theme == "dark", "the {theme} theme applied");
        let p = panel(cx, &fx);
        let (filter, message) = p.read_with(cx, |p, cx| {
            (
                p.filter_input().read(cx).placeholder_paint_color(),
                p.message_input().read(cx).placeholder_paint_color(),
            )
        });
        let tertiary = explorer_gpui::ui::theme::hsla(t.text_tertiary);
        assert_ne!(tertiary, explorer_gpui::ui::theme::hsla(t.text_secondary));
        assert_eq!(filter, tertiary, "{theme}: the filter");
        assert_eq!(message, tertiary, "{theme}: the commit message");
    }
}
