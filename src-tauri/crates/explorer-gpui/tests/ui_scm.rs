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
    common::wire(p)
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
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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
    fixture_in(cx, dir, root)
}

fn fixture_in(cx: &mut TestAppContext, dir: TempDir, root: PathBuf) -> Fixture {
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
        w.press(&common::field_chord("ctrl-a"), cx);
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

/// A tracked Rust file edited on one line: its unstaged diff is open.
fn rust_diff(cx: &mut TestAppContext) -> Fixture {
    let fx = fixture(cx);
    fs::write(fx.root.join("ids.rs"), "pub const ID: u32 = 4;\n").unwrap();
    git(&fx.root, &["add", "ids.rs"]);
    git(&fx.root, &["commit", "-q", "-m", "ids", "--", "ids.rs"]);
    fs::write(fx.root.join("ids.rs"), "pub const ID: u32 = 104;\n").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    click(cx, &fx, "scm-row-changes-ids.rs");
    fx
}

/// Every text drawn inside a `.diff-line`, with its bounds.
fn diff_line_texts(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> Vec<(String, Bounds<gpui_kit::Pixels>)> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| {
                t.path()
                    .iter()
                    .any(|id| matches!(id, ElementId::NamedInteger(n, _) if n == "diff-line"))
            })
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect()
    })
    .unwrap()
}

/// `PreviewDiffLines.svelte`: the sign lives in the sigil gutter, and the
/// content is the code alone (`line.text` has its marker stripped). The
/// parity capture showed `- -pub const ...`.
#[gpui_kit::test]
fn diff_content_carries_no_sign_of_its_own(cx: &mut TestAppContext) {
    let fx = rust_diff(cx);
    let texts: Vec<String> = diff_line_texts(cx, &fx)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    for code in ["pub const ID: u32 = 4;", "pub const ID: u32 = 104;"] {
        assert!(texts.iter().any(|t| t == code), "{code:?} in {texts:?}");
    }
    assert!(
        !texts
            .iter()
            .any(|t| t.starts_with("-pub") || t.starts_with("+pub")),
        "{texts:?}"
    );
}

/// `highlightDiffLine`: each line is highlighted in the file's language,
/// so a keyword, a type and a number differ in colour.
#[gpui_kit::test]
fn diff_content_is_syntax_coloured_in_the_files_language(cx: &mut TestAppContext) {
    let fx = rust_diff(cx);
    let colours = fx.ws.read_with(cx, |ws, cx| {
        ws.preview().read(cx).diff_content_colors(false)
    });
    let (_, runs) = colours
        .iter()
        .find(|(t, _)| t == "pub const ID: u32 = 104;")
        .unwrap_or_else(|| panic!("{colours:?}"));
    let mut distinct = runs.clone();
    distinct.dedup();
    assert!(distinct.len() >= 2, "one colour only: {runs:?}");
}

/// `.hunk-actions { flex: 1 0 100% }` in a wrapping `.hunk-content`: the
/// hunk's buttons sit on their own line under its `@@` range, at any width.
#[gpui_kit::test]
fn hunk_buttons_sit_under_the_hunk_range(cx: &mut TestAppContext) {
    let fx = rust_diff(cx);
    let texts = diff_line_texts(cx, &fx);
    let at = |label: &dyn Fn(&str) -> bool| {
        texts
            .iter()
            .find(|(t, _)| label(t))
            .map(|(_, b)| *b)
            .unwrap_or_else(|| panic!("{texts:?}"))
    };
    let range = at(&|t| t.starts_with("@@"));
    for button in ["Stage hunk", "Discard hunk"] {
        let b = at(&|t| t == button);
        assert!(b.top() >= range.bottom(), "{button}: {b:?} under {range:?}");
    }
    assert_preview_contained(cx, &fx, 100, "hunk diff");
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

/// `ScmSection.svelte`'s history button is the clock glyph (a circle with a
/// hand), not a calendar.
#[test]
fn the_history_button_is_a_clock() {
    assert!(explorer_gpui::ui::scm::HISTORY_ICON
        .path()
        .ends_with("clock.svg"),);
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

/// PS-42b / PIX-1213 (j): in the flat list `.file-name { flex: 1 }` pushes
/// `.file-dir` to the row's right end, 6px (the row gap) before the status
/// letter, instead of leaving it straight after a short name.
#[gpui_kit::test]
fn the_flat_scm_directory_hint_is_right_aligned_before_the_status_letter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.scm_tree_view = false));
    settle(cx, &fx);
    let hint = bounds_of(cx, &fx, "scm-dir-changes-src/index.css").expect("directory hint");
    let letter = bounds_of(cx, &fx, "scm-letter-changes-src/index.css").expect("letter");
    assert!(
        (letter.left() - hint.right() - px(6.)).abs() < px(1.),
        "hint {hint:?} ends 6px before the letter {letter:?}"
    );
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

/// `ScmCommitPanel.svelte` (PX-H4, FRAC-R4): every box of the commit panel
/// and the filter under it where headless WebKit (WPE) puts it, as device
/// px from the branch line's top, at 100% and 140%. The Tree/List toggle
/// is a `<button>` on a `normal` line (11px Inter: 11 + 3, so 20px; 26.6
/// at 140%) with `--radius-sm`; Amend's checkbox is 12px (`* { margin: 0
/// }` takes the UA's margin) on its label's 18px line. Run 2026-12-11-
/// 025127: the filter 3px high (the toggle 1px short, the checkbox 2px).
#[gpui_kit::test]
fn the_commit_panel_and_filter_sit_where_webkit_lays_them_out(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // (id, top, height): WPE at 100% and at 140%.
    let want: [(&str, [f32; 2], [f32; 2]); 6] = [
        ("scm-view-toggle", [0., 0.], [20., 26.59]),
        ("scm-message", [26., 34.98], [52., 72.8]),
        ("scm-amend", [84., 116.17], [18., 25.19]),
        ("scm-amend-box", [87., 120.36], [12., 16.8]),
        ("scm-commit", [110., 152.54], [26., 36.39]),
        ("scm-filter", [153., 212.31], [26., 36.39]),
    ];
    for (z, zoom) in [100u32, 140].into_iter().enumerate() {
        set_zoom(cx, &fx, zoom);
        let top = bounds_of(cx, &fx, "scm-branch").expect("branch line").top();
        let mut bad = Vec::new();
        for (id, y, h) in want {
            let b = bounds_of(cx, &fx, id).unwrap_or_else(|| panic!("{id}"));
            // Window px (WebKit's CSS px at that zoom): within a pixel and a
            // half, as `Tokens::px` rounds each of the boxes above (at 140%
            // the filter is 1.3px high from four 0.2-0.4px roundings).
            let (got_y, got_h) = (f32::from(b.top() - top), f32::from(b.size.height));
            if (got_y - y[z]).abs() > 1.5 || (got_h - h[z]).abs() > 1. {
                bad.push(format!(
                    "{id}: top {got_y:.2} h {got_h:.2}, want {} {}",
                    y[z], h[z]
                ));
            }
        }
        assert!(bad.is_empty(), "{zoom}%:\n{}", bad.join("\n"));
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
    let (accent, pane) = cx.update(|cx| {
        let t = ui::theme::Tokens::get(cx).t;
        (t.accent, t.card.over(t.background))
    });
    // 40% of the accent over the pane behind the panel, as CSS composites.
    let fill = accent.mix(pane, 40.0);
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    // Left of the icon and label, a pixel clear of the rounded corner.
    let at = gpui_kit::point(
        f32::from(commit.left()) + 12.0,
        f32::from(commit.center().y),
    );
    let paint = common::paint::top_paint(&quads, scale, at);
    let Some(common::paint::Paint::Solid(got)) = paint else {
        panic!("a solid fill, got {paint:?}");
    };
    // Within a channel's rounding: the helper composites in 8 bits.
    let (got, want) = (got.to_rgb(), ui::theme::hsla(fill).to_rgb());
    assert!(
        (got.r - want.r).abs() < 0.01
            && (got.g - want.g).abs() < 0.01
            && (got.b - want.b).abs() < 0.01,
        "the disabled fill is the faded accent over the pane, opaque: {got:?} vs {want:?}"
    );
    assert_eq!(got.a, 1.0, "opaque");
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
    assert_eq!(texts_in(cx, &fx, "tooltip-label"), ["Switch to tree view"]);
    click(cx, &fx, "scm-view-toggle");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    // The pointer moves on the toggle: its new title stays held.
    hover(cx, &fx, toggle.center() + gpui_kit::point(px(1.), px(0.)));
    wait(cx);
    assert!(
        texts_in(cx, &fx, "tooltip-label").is_empty(),
        "held until the pointer leaves"
    );
    // It leaves and comes back: the new title shows.
    hover(cx, &fx, toggle.center() + gpui_kit::point(px(0.), px(200.)));
    hover(cx, &fx, toggle.center());
    wait(cx);
    assert_eq!(texts_in(cx, &fx, "tooltip-label"), ["Switch to flat list"]);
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

/// TXT-R6: the commit message is a `<textarea>` (`ScmCommitPanel.svelte`),
/// so the spaces that end its rows hang (`white-space: pre-wrap`).
#[gpui_kit::test]
fn the_commit_messages_spaces_hang_as_a_textareas(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let input = panel(cx, &fx).read_with(cx, |p, _| p.message_input().clone());
    common::textarea::assert_spaces_hang(cx, fx.handle, &input, "the SCM message");
}

/// `DLGPOS-R1`: the panel's ground is `ScmPanel.svelte:58`'s `background:
/// var(--scm-panel-surface, var(--background-card))` (the surface is unset
/// without a window material), painted over the pane as CSS does: the
/// pane's card, not the sidebar's `--background-card-secondary`. The
/// parity run measured the WebView's ground #202030 against GPUI's
/// #1d1d2c, which also put the filter and message fills off.
#[gpui_kit::test]
fn the_scm_panel_ground_is_the_background_card(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for theme in ["light", "dark"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        settle(cx, &fx);
        let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
        assert_ne!(t.card, t.card_secondary, "{theme}: the two tokens differ");
        let panel_box = bounds_of(cx, &fx, "scm-panel").expect("panel");
        // Below the last section, clear of every row: the bare ground.
        let at = gpui_kit::point(
            f32::from(panel_box.left()) + 24.0,
            f32::from(panel_box.bottom()) - 24.0,
        );
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        assert_eq!(
            common::paint::top_paint(&quads, scale, at),
            Some(common::paint::Paint::Solid(explorer_gpui::ui::theme::hsla(
                t.card
            ))),
            "{theme}: the panel paints --background-card"
        );
    }
}

// ── Row pitch (PX3-N7) ───────────────────────────────────────────────────

fn rect_of(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> common::layout::Rect {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        common::layout::Rect::of(w.find(id).bounds())
    })
    .unwrap()
}

/// `PX3-N7`, `ScmSection.svelte`: headers and rows are 22px, and every
/// list that ends leaves its `.row-list` 4px under its last row (the
/// section's own, and in the tree view each nested `.tree-list`, which
/// also insets its rows 4px from the right). WebKit steps 30.8px at 140%
/// where the native list rounded each row to 31 and dropped the list
/// ends, 10px short by the 9th row. Offsets are from STAGED CHANGES' top.
#[gpui_kit::test]
fn the_change_list_steps_webkits_row_pitch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let flat: &[(&str, f32, f32)] = &[
        ("scm-section-staged", 0., 0.),
        ("scm-row-staged-src/App.tsx", 22., 4.),
        ("scm-section-changes", 48., 0.),
        ("scm-row-changes-README.md", 70., 4.),
        ("scm-row-changes-src/index.css", 92., 4.),
        ("scm-section-untracked", 118., 0.),
        ("scm-row-untracked-logo.svg", 140., 4.),
        ("scm-row-untracked-notes.txt", 162., 4.),
        ("scm-row-untracked-todo.md", 184., 4.),
    ];
    let tree: &[(&str, f32, f32)] = &[
        ("scm-section-staged", 0., 0.),
        ("scm-folder-staged-src", 22., 4.),
        ("scm-row-staged-src/App.tsx", 44., 8.),
        ("scm-section-changes", 74., 0.),
        ("scm-folder-changes-src", 96., 4.),
        ("scm-row-changes-src/index.css", 118., 8.),
        ("scm-row-changes-README.md", 144., 4.),
        ("scm-section-untracked", 170., 0.),
        ("scm-row-untracked-logo.svg", 192., 4.),
        ("scm-row-untracked-notes.txt", 214., 4.),
        ("scm-row-untracked-todo.md", 236., 4.),
    ];
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        for (mode, lines) in [("flat", flat), ("tree", tree)] {
            let is_tree = mode == "tree";
            cx.update(|cx| AppState::update_settings(cx, |s| s.scm_tree_view = is_tree));
            settle(cx, &fx);
            let origin = rect_of(cx, &fx, "scm-section-staged");
            for &(id, top, right) in lines {
                let r = rect_of(cx, &fx, id);
                let want = origin.y0 + top * z;
                assert!(
                    (r.y0 - want).abs() <= 0.6,
                    "{zoom}% {mode}: {id} starts {} below STAGED CHANGES, CSS {}",
                    r.y0 - origin.y0,
                    top * z
                );
                assert!(
                    (r.y1 - r.y0 - 22. * z).abs() <= 0.6,
                    "{zoom}% {mode}: {id} is {} tall, CSS {}",
                    r.y1 - r.y0,
                    22. * z
                );
                assert!(
                    (origin.x1 - r.x1 - right * z).abs() <= 0.6,
                    "{zoom}% {mode}: {id} stops {} inside the header's right, CSS {}",
                    origin.x1 - r.x1,
                    right * z
                );
            }
        }
    }
}

/// `PX3-N7`, `.scm-filter-input`: 12px type on a `normal` line, which
/// WebKit sets in whole device pixels (15px at 100%, 20 at 140%). The
/// native field took the kit's 14px small input (a 17px line, and a
/// "Filter files" placeholder 88px wide where the WebView's is 77).
#[gpui_kit::test]
fn the_filter_field_types_12px_on_its_normal_line(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (zoom, want) in [(100u32, 15f32), (140, 20.)] {
        set_zoom(cx, &fx, zoom);
        let p = panel(cx, &fx);
        let line = p
            .read_with(cx, |p, cx| p.filter_input().read(cx).line_height())
            .expect("the filter is laid out");
        assert!(
            (f32::from(line) - want).abs() <= 0.05,
            "{zoom}%: the filter's line is {line:?}, CSS {want}"
        );
    }
}

/// PX-H5, PX-H15, `.scm-filter` (`ScmSidebarView.svelte:448-483`): the
/// text starts after the 1px edge, 8px padding, 12px icon and 6px gap
/// (27px; `.scm-filter-input { padding: 2px 0 }` adds none sideways), and
/// the box takes `--radius-sm` (8px, `+page.svelte:399`). The shell's
/// input stacked the kit's own side padding on the box's (the placeholder
/// 7px right of the WebView's at 140%, run 2026-12-13-143452 `scm`) and
/// rounded the box 4px where the WebView's reads as a pill (`scm-setting`).
#[gpui_kit::test]
fn the_filter_field_starts_its_text_after_the_icon_in_a_radius_sm_box(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        let field = bounds_of(cx, &fx, "scm-filter").expect("filter");
        let text = panel(cx, &fx)
            .read_with(cx, |p, cx| p.filter_input().read(cx).text_bounds())
            .expect("the filter is laid out");
        let inset = f32::from(text.left() - field.left()) / z;
        assert!(
            (inset - 27.).abs() <= 0.75,
            "{zoom}%: the text starts {inset} design px into the box, CSS 27"
        );
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let edge = quads
            .iter()
            .find(|q| {
                let b = common::paint::f32_bounds(field);
                (q.bounds.origin.x.0 / scale - b.origin.x).abs() < 0.5
                    && (q.bounds.origin.y.0 / scale - b.origin.y).abs() < 0.5
                    && (q.bounds.size.width.0 / scale - b.size.width).abs() < 0.5
                    && !q.border_color.is_transparent()
            })
            .expect("the filter's box is painted");
        let radius = edge.corner_radii.top_left.0 / scale / z;
        assert!(
            (radius - 8.).abs() <= 0.25,
            "{zoom}%: corners {radius} design px, CSS --radius-sm 8"
        );
    }
}

/// `PX3-N7` windowing: 2000 untracked files build only the rows the list
/// shows and the overscan, at the top and wheeled to the middle, those
/// rows cover the view, and they keep WebKit's pitch with no drift. A
/// frame costs the view, not the change list.
#[gpui_kit::test]
fn a_long_change_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let n = 2000;
    let fx = untracked_fixture(cx, n);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        let check = |cx: &mut TestAppContext, what: &str| {
            let (view, built) = cx
                .update_window(fx.handle, |_, w, cx| {
                    w.render_frame(cx);
                    let view = common::layout::Rect::of(w.find("scm-view").bounds());
                    let built: Vec<(usize, common::layout::Rect)> = (0..n)
                        .filter_map(|i| {
                            w.try_find(format!("scm-row-untracked-f{i:04}.txt"))
                                .map(|e| (i, common::layout::Rect::of(e.bounds())))
                        })
                        .collect();
                    (view, built)
                })
                .unwrap();
            let pitch = 22. * z;
            // The window's 900px bound the list's view (its height this
            // frame), plus a partial row each end and the overscan.
            let bound = (900. / pitch).ceil() as usize + 2 + 2 * 3;
            assert!(
                !built.is_empty() && built.len() <= bound,
                "{zoom}%, {what}: {} rows built of {n} (bound {bound})",
                built.len()
            );
            // Above the first file at the top sit the empty Staged and
            // Changes sections and Untracked's header.
            let from = if what == "at the top" {
                built[0].1.y0
            } else {
                view.y0
            };
            for y in [from + 1., (view.y0 + view.y1) / 2., view.y1 - 1.] {
                assert!(
                    built.iter().any(|(_, r)| r.y0 <= y && r.y1 > y),
                    "{zoom}%, {what}: a row covers y{y}: {built:?}"
                );
            }
            let (first, top) = (built[0].0, built[0].1.y0);
            for (i, r) in &built {
                let want = top + (i - first) as f32 * pitch;
                assert!(
                    (r.y0 - want).abs() <= 0.6,
                    "{zoom}%, {what}: row {i} at {}, {want} at WebKit's pitch",
                    r.y0
                );
            }
            built[0].0
        };
        assert_eq!(
            check(cx, "at the top"),
            0,
            "{zoom}%: the list opens at its top"
        );
        let centre = cx
            .update_window(fx.handle, |_, w, _| w.find("scm-view").bounds().center())
            .unwrap();
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(
            gpui_kit::ScrollEvent {
                position: centre,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-20000. * z))),
                ..Default::default()
            },
        );
        settle(cx, &fx);
        let first = check(cx, "wheeled down");
        assert!(first > 500, "{zoom}%: the wheel moved the list ({first})");
        // What a frame costs here, for the report (debug build).
        let started = std::time::Instant::now();
        for _ in 0..10 {
            cx.update_window(fx.handle, |_, w, _| w.refresh()).unwrap();
            cx.run_until_parked();
        }
        eprintln!(
            "{zoom}%: {n} changed files, {:.2} ms a frame",
            started.elapsed().as_secs_f64() * 100.
        );
        // Back to the top for the next zoom.
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(
            gpui_kit::ScrollEvent {
                position: centre,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(1e6))),
                ..Default::default()
            },
        );
        settle(cx, &fx);
    }
}

/// A repository with `n` untracked files `f0000.txt`... at its root.
fn untracked_fixture(cx: &mut TestAppContext, n: usize) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("README.md"), "readme\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    for i in 0..n {
        fs::write(root.join(format!("f{i:04}.txt")), "u\n").unwrap();
    }
    fixture_in(cx, dir, root)
}

/// The untracked rows built now, with their bounds, and the list's view.
fn built_untracked(
    cx: &mut TestAppContext,
    fx: &Fixture,
    n: usize,
    draw: bool,
) -> (common::layout::Rect, Vec<(usize, common::layout::Rect)>) {
    cx.update_window(fx.handle, |_, w, cx| {
        if draw {
            w.render_frame(cx);
        }
        let view = common::layout::Rect::of(w.find("scm-view").bounds());
        let built = (0..n)
            .filter_map(|i| {
                w.try_find(format!("scm-row-untracked-f{i:04}.txt"))
                    .map(|e| (i, common::layout::Rect::of(e.bounds())))
            })
            .collect();
        (view, built)
    })
    .unwrap()
}

/// Batch FRAC review: the frame right after the window grows builds rows
/// to the list's new bottom. It sized the window of rows from the
/// scroller's previous layout, so a maximise left the list blank below
/// the old height until something else redrew.
#[gpui_kit::test]
fn the_first_frame_after_the_window_grows_fills_the_list(cx: &mut TestAppContext) {
    let n = 400;
    let fx = untracked_fixture(cx, n);
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(1400.), px(500.)));
    settle(cx, &fx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1400.), px(1600.)));
    // The frame the resize drew, nothing settled or redrawn.
    let (view, built) = built_untracked(cx, &fx, n, false);
    assert!(view.y1 > 1400., "the list grew: {view:?}");
    let bottom = built.iter().map(|(_, r)| r.y1).fold(0., f32::max);
    assert!(
        bottom >= view.y1 - 1.,
        "rows reach the list's bottom y{}: they end at y{bottom}",
        view.y1
    );
}

/// Batch FRAC review: Up and Down move the selection and scroll its row
/// into view (`ScmSidebarView.svelte:151` focuses it, which scrolls the
/// least that shows it), so a windowed row is built where it is selected.
#[gpui_kit::test]
fn arrow_keys_scroll_the_selected_row_into_view(cx: &mut TestAppContext) {
    let n = 300;
    let fx = untracked_fixture(cx, n);
    click(cx, &fx, "scm-row-untracked-f0000.txt");
    for _ in 0..80 {
        cx.simulate_keystrokes(fx.handle, "down");
    }
    settle(cx, &fx);
    let p = panel(cx, &fx);
    let selected = p.read_with(cx, |p, _| {
        p.state().selected().map(|(_, path)| path.clone())
    });
    assert_eq!(selected.as_deref(), Some("f0080.txt"));
    let (view, built) = built_untracked(cx, &fx, n, true);
    let row = built
        .iter()
        .find(|(i, _)| *i == 80)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| {
            panic!(
                "f0080.txt is built: {:?}",
                built.iter().map(|b| b.0).collect::<Vec<_>>()
            )
        });
    assert!(
        row.y0 >= view.y0 - 0.5 && row.y1 <= view.y1 + 0.5,
        "the selected row {row:?} is inside the list {view:?}"
    );
}

/// PIX-4(n): `.commit-message { padding: 8px 10px; border: 1px }` starts the
/// text 11 CSS px inside the box at every zoom (run 4 at 140%: the
/// placeholder's 'M' at x28 in the WebView, x25 in GPUI, whose textarea
/// insets its text by an unscaled 8px).
#[gpui_kit::test]
fn the_commit_message_starts_at_its_css_padding_at_every_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let input = panel(cx, &fx).read_with(cx, |p, _| p.message_input().clone());
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value("Message", w, cx));
    })
    .unwrap();
    for zoom in [100u32, 140, 150] {
        set_zoom(cx, &fx, zoom);
        let message = bounds_of(cx, &fx, "scm-message").expect("the message box");
        let text = input
            .read_with(cx, |s, _| s.range_to_bounds(&(0..1)))
            .expect("the first letter");
        let inset = f32::from(text.left() - message.left());
        let want = 11. * zoom as f32 / 100.;
        assert!(
            (inset - want).abs() <= 0.5,
            "at {zoom}%: the text starts {inset}px inside the box, want {want}"
        );
    }
}

/// PIX-4(n): Amend is a native `<input type=checkbox>` (only its
/// `accent-color` styled), so unticked WebKitGTK fills it white in a light
/// theme (run 4, scm: (255,255,255) inside a (194,192,183) border) and in
/// its dark control under a dark one, not in the theme's control fill
/// (flexoki-light's (230,231,225) in the capture).
#[gpui_kit::test]
fn the_unticked_amend_box_is_webkits_native_checkbox(cx: &mut TestAppContext) {
    use common::paint::{composite_at, painted_quads};
    let fx = fixture(cx);
    for (theme, want) in [("light", (255, 255, 255)), ("dark", (46, 46, 45))] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        settle(cx, &fx);
        let b = bounds_of(cx, &fx, "scm-amend-box").expect("the box");
        let (quads, scale) = painted_quads(cx, fx.handle);
        let c = composite_at(
            &quads,
            scale,
            gpui_kit::point(f32::from(b.center().x), f32::from(b.center().y)),
        );
        let got = (
            (c.r * 255.).round() as u8,
            (c.g * 255.).round() as u8,
            (c.b * 255.).round() as u8,
        );
        assert_eq!(got, want, "{theme}");
    }
}

/// Whether the panel's scrollbar strip is drawn (`.sidebar-view`'s bar).
fn scm_bar_shown(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        common::layout::observed(w, "scm-vbar")
            .iter()
            .any(|o| o.id() == "scrollbar-strip")
    })
    .unwrap()
}

fn wheel_scm(cx: &mut TestAppContext, fx: &Fixture, dy: f32) {
    let at = bounds_of(cx, fx, "scm-view").expect("the view").center();
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
        ..Default::default()
    });
    settle(cx, fx);
}

/// `LB:scm-filter`: `.sidebar-view` is the one scroller, so wheeling an
/// overflowing view moves the commit box and the filter with the sections,
/// and a bar with its gutter narrows the rows only while it overflows.
#[gpui_kit::test]
fn the_whole_view_scrolls_and_the_bar_shows_only_when_it_overflows(cx: &mut TestAppContext) {
    // Six rows fit: no bar, rows run to the view's edge.
    let small = fixture(cx);
    let view = bounds_of(cx, &small, "scm-view").expect("the view");
    let row = bounds_of(cx, &small, "scm-row-untracked-logo.svg").expect("a row");
    assert!(!scm_bar_shown(cx, &small), "nothing overflows");
    let margin = view.right() - row.right();
    drop(small);

    let fx = untracked_fixture(cx, 60);
    assert!(scm_bar_shown(cx, &fx), "60 rows overflow");
    let view = bounds_of(cx, &fx, "scm-view").expect("the view");
    let row = bounds_of(cx, &fx, "scm-row-untracked-f0000.txt").expect("a row");
    let gutter = 8.; // `scrollbar.gutter`, spec § 12
    assert!(
        view.right() - row.right() >= margin + px(gutter - 0.5),
        "the gutter narrows the rows: {row:?} in {view:?}, {margin:?} without a bar"
    );
    let tops = |cx: &mut TestAppContext| {
        ["scm-message", "scm-filter", "scm-row-untracked-f0000.txt"]
            .map(|id| bounds_of(cx, &fx, id).map(|b| f32::from(b.top())))
    };
    let before = tops(cx);
    wheel_scm(cx, &fx, -60.);
    let after = tops(cx);
    for (id, (b, a)) in ["message", "filter", "row"]
        .iter()
        .zip(before.iter().zip(&after))
    {
        let (b, a) = (b.expect(id), a.expect(id));
        assert!(
            (b - a - 60.).abs() < 1.,
            "{id} moved with the view: {b} -> {a}"
        );
    }
    // Back to the top, then fewer rows: the bar goes with the overflow.
    wheel_scm(cx, &fx, 1e5);
    for i in 0..60 {
        fs::remove_file(fx.root.join(format!("f{i:04}.txt"))).unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(!scm_bar_shown(cx, &fx), "the bar leaves with the overflow");
}

/// `LB:scm-filter`: the filter is a flex item of the overflowing view, so
/// it squashes from 26px to its min-content (border, input padding and
/// line) when the content is taller than the view, and not before.
#[gpui_kit::test]
fn the_filter_squashes_to_its_min_content_in_an_overflowing_view(cx: &mut TestAppContext) {
    let small = fixture(cx);
    let h = bounds_of(cx, &small, "scm-filter")
        .expect("filter")
        .size
        .height;
    assert!((f32::from(h) - 26.).abs() < 0.5, "fits: {h:?}");
    drop(small);
    let fx = untracked_fixture(cx, 60);
    let h = f32::from(
        bounds_of(cx, &fx, "scm-filter")
            .expect("filter")
            .size
            .height,
    );
    assert!(h < 22. && h > 16., "overflowing: {h}");
}

/// The keyboard-selected row is revealed inside the whole view, below the
/// commit box and filter that scroll away with it.
#[gpui_kit::test]
fn a_keyboard_row_is_revealed_in_the_whole_view_viewport(cx: &mut TestAppContext) {
    let fx = untracked_fixture(cx, 120);
    click(cx, &fx, "scm-row-untracked-f0000.txt");
    for _ in 0..70 {
        cx.simulate_keystrokes(fx.handle, "down");
    }
    settle(cx, &fx);
    let view = bounds_of(cx, &fx, "scm-view").expect("the view");
    let row = bounds_of(cx, &fx, "scm-row-untracked-f0070.txt").expect("revealed row is built");
    assert!(
        row.top() >= view.top() - px(0.5) && row.bottom() <= view.bottom() + px(0.5),
        "{row:?} in {view:?}"
    );
    // The commit box scrolled out above it.
    let message = bounds_of(cx, &fx, "scm-message").expect("message");
    assert!(message.bottom() <= view.top() + px(0.5), "{message:?}");
}

/// Layout invariants of the overflowing view: the head's boxes, the filter
/// and the rows apart and inside the panel, with the bar's strip kept clear
/// of them, at the widths and zooms the panel meets.
#[gpui_kit::test]
fn the_overflowing_view_holds_the_layout_invariants(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = untracked_fixture(cx, 60);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let panel_box = bounds_of(cx, &fx, "scm-panel").expect("panel");
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "scm view",
                    &["scm-panel"],
                    Rect::of(panel_box),
                    Axis::Y,
                    |id| {
                        if [
                            "scm-row-",
                            "scm-section-",
                            "scm-filter",
                            "scm-message",
                            "scm-branch",
                        ]
                        .iter()
                        .any(|p| id.starts_with(p))
                            && id != "scm-filter-clear"
                        {
                            Some(Role::Item)
                        } else {
                            None
                        }
                    },
                )
            })
            .unwrap();
        assert!(surface.nodes.len() > 8, "{}", surface.nodes.len());
        layout::assert_clean(&surface, &format!("scm overflowing view at {zoom}%"));
    }
}
