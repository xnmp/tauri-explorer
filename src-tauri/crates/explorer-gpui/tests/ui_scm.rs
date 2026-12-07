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
    keys(cx, &fx, "alt-m g");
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
    keys(cx, &fx, "alt-m g");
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
