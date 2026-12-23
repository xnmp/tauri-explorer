//! Source Control panel actions (#2022 batch SC) against REAL temp
//! repositories driven with the git CLI: Discard / Remove with the
//! WebView's confirmation (A:041) through the shared `git_discard` and its
//! safety rules (#1604–#1616), Archive / Trash / Add to .gitignore,
//! Initialize Repository, Abort / Continue, the diff view's file and hunk
//! actions with the diff following its file (A:184), row selection and
//! arrow keys, the loading skeleton, the message box's grip and the tree
//! filter. Mirrors `e2e/scm-operations.spec.ts`, `scm-panel.spec.ts`,
//! `scm-diff-view.spec.ts`, `scm-merge-conflict.spec.ts`,
//! `scm-filter.spec.ts` and `audit-frontend-batch.spec.ts`.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::git::Section;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    launched: Arc<Mutex<Vec<PathBuf>>>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

fn git_out(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_out(dir, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn read(root: &Path, p: &str) -> String {
    fs::read_to_string(root.join(p)).unwrap()
}

/// A committed repository: `README.md`, `src/index.css`, `src/App.tsx`.
/// Then `src/App.tsx` edited and staged, `README.md` and `src/index.css`
/// edited, `logo.svg` and `notes.txt` untracked. Every edit changes the
/// file's size (`tests/ui/git.rs` on the racy index).
fn repo_in(dir: TempDir) -> (TempDir, PathBuf) {
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    // Repo-local: the app's own git CLI runs (rebase --continue) get no -c.
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    fs::create_dir_all(root.join("src")).unwrap();
    for (p, c) in [
        ("README.md", "readme\n"),
        ("src/index.css", "body {}\n"),
        ("src/App.tsx", "old line\n"),
    ] {
        fs::write(root.join(p), c).unwrap();
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("src/App.tsx"), "new content here\n").unwrap();
    git(&root, &["add", "src/App.tsx"]);
    fs::write(root.join("src/index.css"), "body { margin: 1px }\n").unwrap();
    fs::write(root.join("README.md"), "readme, edited\n").unwrap();
    fs::write(root.join("logo.svg"), "<svg/>\n").unwrap();
    fs::write(root.join("notes.txt"), "notes\n").unwrap();
    (dir, root)
}

fn repo() -> (TempDir, PathBuf) {
    repo_in(tempfile::tempdir().unwrap())
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let (dir, root) = repo();
    open(cx, dir, root, |_| {})
}

/// Opens a window on `root` with the Source Control panel shown.
fn open(
    cx: &mut TestAppContext,
    dir: TempDir,
    root: PathBuf,
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    let start = s(&root);
    let launched: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        let log = launched.clone();
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            log.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        state.settings.show_git_status = true;
        configure(&mut state);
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
        launched,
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

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.try_find(id).is_some()
    })
    .unwrap()
}

fn bounds_of(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<Pixels> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.find(id).bounds()
    })
    .unwrap()
}

fn all_texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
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

fn has_dialog(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, cx| {
        explorer_gpui::ui::modal::is_open(w, cx)
    })
    .unwrap()
}

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

fn last_toast(cx: &mut TestAppContext, fx: &Fixture) -> (ToastKind, String) {
    toasts(cx, fx).last().cloned().expect("a toast")
}

fn panel(cx: &mut TestAppContext, fx: &Fixture) -> Entity<explorer_gpui::ui::scm::ScmPanel> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .scm_panel(cx)
            .expect("panel shown")
    })
}

/// Every row by (section, path), in section order.
fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(&'static str, String)> {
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

fn has_row(cx: &mut TestAppContext, fx: &Fixture, section: &str, path: &str) -> bool {
    rows(cx, fx).iter().any(|(s, p)| *s == section && p == path)
}

fn navigate(cx: &mut TestAppContext, fx: &Fixture, dir: &Path) {
    let path = s(dir);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&path, cx));
    settle(cx, fx);
}

/// The diff the preview shows: (path, staged, lines).
fn shown_diff(cx: &mut TestAppContext, fx: &Fixture) -> Option<(String, bool, Vec<String>)> {
    fx.ws.read_with(cx, |ws, cx| {
        let p = ws.preview().read(cx);
        p.diff_target()
            .map(|t| (t.path.clone(), t.staged, p.diff_lines()))
    })
}

/// The ids of the drawn hunk buttons named `name` ("hunk-stage", ...), in
/// order.
fn hunk_buttons(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Vec<ElementId> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let mut out: Vec<ElementId> = Vec::new();
        for t in gpui_kit::base::test_support::texts(w) {
            for id in t.path() {
                if let ElementId::NamedInteger(n, _) = id {
                    if n.as_ref() == name && !out.contains(id) {
                        out.push(id.clone());
                    }
                }
            }
        }
        out
    })
    .unwrap()
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn mouse_move(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, held: bool) {
    input(
        cx,
        fx,
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
}

fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    mouse_move(cx, fx, from, false);
    input(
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
    for step in 1..=6 {
        let f = step as f32 / 6.0;
        mouse_move(
            cx,
            fx,
            point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
            true,
        );
    }
    input(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

// ── Discard and Remove (RM-9, A:041) ─────────────────────────────────────

/// "discard asks first" (`scm-operations.spec.ts`): the WebView's copy;
/// Cancel is the default, so Enter keeps the edit; the dialog's Discard
/// Changes restores HEAD's content and the row leaves Changes.
#[gpui_kit::test]
fn discard_asks_first_and_enter_keeps_the_change(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-discard-changes-README.md");
    assert!(has_dialog(cx, &fx), "Discard asks first");
    let texts = all_texts(cx, &fx);
    assert!(
        texts.contains(
            &"Working-tree changes to README.md will be reverted. This cannot be undone."
                .to_string()
        ),
        "{texts:?}"
    );
    keys(cx, &fx, "enter");
    assert!(!has_dialog(cx, &fx), "Enter closes the dialog");
    assert_eq!(
        read(&fx.root, "README.md"),
        "readme, edited\n",
        "and cancels"
    );
    assert!(has_row(cx, &fx, "changes", "README.md"));

    click(cx, &fx, "scm-discard-changes-README.md");
    click(cx, &fx, "confirm-ok");
    assert_eq!(read(&fx.root, "README.md"), "readme\n");
    assert!(!has_row(cx, &fx, "changes", "README.md"));
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Discarded changes in README.md".into())
    );
}

/// Remove on an untracked file deletes it from disk, under its own,
/// stronger copy (A:041: same backend, different words).
#[gpui_kit::test]
fn remove_deletes_an_untracked_file_after_its_own_warning(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-discard-untracked-logo.svg");
    let texts = all_texts(cx, &fx);
    assert!(
        texts.contains(
            &"logo.svg will be permanently deleted from disk \u{2014} this is not just an \
              unstage and cannot be undone."
                .to_string()
        ),
        "{texts:?}"
    );
    click(cx, &fx, "confirm-cancel");
    assert!(fx.root.join("logo.svg").exists(), "Cancel keeps it");
    click(cx, &fx, "scm-discard-untracked-logo.svg");
    click(cx, &fx, "confirm-ok");
    assert!(!fx.root.join("logo.svg").exists());
    assert!(!has_row(cx, &fx, "untracked", "logo.svg"));
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Removed logo.svg".into())
    );
}

/// A committed `extra.txt` plus whatever `change` does to the tree, then a
/// window on it.
fn scar_fixture(cx: &mut TestAppContext, change: impl FnOnce(&Path)) -> Fixture {
    let (dir, root) = repo();
    // Start from a clean tree with one more tracked file.
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "all"]);
    change(&root);
    open(cx, dir, root, |_| {})
}

/// Discards `path` through its row's Discard and the dialog's confirm.
fn discard_row(cx: &mut TestAppContext, fx: &Fixture, section: &str, path: &str) {
    assert!(
        has_row(cx, fx, section, path),
        "{section}/{path} in {:?}",
        rows(cx, fx)
    );
    click(cx, fx, format!("scm-discard-{section}-{path}"));
    assert!(has_dialog(cx, fx));
    click(cx, fx, "confirm-ok");
}

/// #1604: a tracked file replaced by a symlink is restored as a file; the
/// link's target, outside the repository, is never written through.
#[cfg(unix)]
#[gpui_kit::test]
fn discarding_a_file_replaced_by_a_symlink_never_writes_through_it(cx: &mut TestAppContext) {
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("secret.txt");
    fs::write(&target, "outside\n").unwrap();
    let fx = scar_fixture(cx, |root| {
        fs::remove_file(root.join("README.md")).unwrap();
        std::os::unix::fs::symlink(&target, root.join("README.md")).unwrap();
    });
    discard_row(cx, &fx, "changes", "README.md");
    assert_eq!(fs::read_to_string(&target).unwrap(), "outside\n");
    let meta = fs::symlink_metadata(fx.root.join("README.md")).unwrap();
    assert!(meta.file_type().is_file(), "the link was replaced");
    assert_eq!(read(&fx.root, "README.md"), "readme, edited\n");
}

/// #1605: a worktree rename is two rows; Discard on the deleted side
/// restores it and leaves the new file alone.
#[gpui_kit::test]
fn a_worktree_rename_discards_as_two_rows(cx: &mut TestAppContext) {
    let fx = scar_fixture(cx, |root| {
        fs::rename(root.join("README.md"), root.join("MOVED.md")).unwrap();
        fs::write(root.join("MOVED.md"), "moved and edited\n").unwrap();
    });
    assert!(
        has_row(cx, &fx, "untracked", "MOVED.md"),
        "{:?}",
        rows(cx, &fx)
    );
    discard_row(cx, &fx, "changes", "README.md");
    assert_eq!(read(&fx.root, "README.md"), "readme, edited\n");
    assert_eq!(read(&fx.root, "MOVED.md"), "moved and edited\n");
    assert!(has_row(cx, &fx, "untracked", "MOVED.md"));
}

/// #1606: a deleted file with a non-empty directory in its place is
/// refused, naming why, and the directory's contents stay.
#[gpui_kit::test]
fn discarding_a_deleted_file_keeps_a_directory_in_its_place(cx: &mut TestAppContext) {
    let fx = scar_fixture(cx, |root| {
        fs::remove_file(root.join("README.md")).unwrap();
        fs::create_dir(root.join("README.md")).unwrap();
        fs::write(root.join("README.md/q"), "keep me\n").unwrap();
    });
    discard_row(cx, &fx, "changes", "README.md");
    assert_eq!(read(&fx.root, "README.md/q"), "keep me\n");
    let (kind, text) = last_toast(cx, &fx);
    assert_eq!(kind, ToastKind::Error);
    assert!(text.starts_with("Discard failed: "), "{text}");
}

/// #1615: Remove never deletes another repository.
#[gpui_kit::test]
fn remove_refuses_a_nested_repository(cx: &mut TestAppContext) {
    let fx = scar_fixture(cx, |root| {
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        git(&nested, &["init", "-q", "-b", "main"]);
        fs::write(nested.join("work.txt"), "unpushed\n").unwrap();
    });
    let row = rows(cx, &fx)
        .into_iter()
        .find(|(s, p)| *s == "untracked" && p.starts_with("nested"))
        .expect("the nested repository's row")
        .1;
    discard_row(cx, &fx, "untracked", &row);
    assert!(fx.root.join("nested/.git").is_dir(), "its history stays");
    assert_eq!(read(&fx.root, "nested/work.txt"), "unpushed\n");
    let (kind, text) = last_toast(cx, &fx);
    assert_eq!(kind, ToastKind::Error);
    assert!(text.starts_with("Remove failed: "), "{text}");
}

/// #1616: Discard runs the file's smudge filter, as `git checkout` does,
/// instead of writing the raw blob.
#[gpui_kit::test]
fn discard_runs_smudge_filters(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    git(&root, &["config", "filter.upper.smudge", "tr a-z A-Z"]);
    git(&root, &["config", "filter.upper.clean", "cat"]);
    fs::write(root.join(".gitattributes"), "*.txt filter=upper\n").unwrap();
    fs::write(root.join("f.txt"), "hello\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "filtered"]);
    fs::write(root.join("f.txt"), "edited\n").unwrap();
    let fx = open(cx, dir, root, |_| {});
    discard_row(cx, &fx, "changes", "f.txt");
    assert_eq!(read(&fx.root, "f.txt"), "HELLO\n", "the smudge filter ran");
}

// ── Archive, Trash, ignore (RM-13) ───────────────────────────────────────

/// "archive moves an untracked file under .archive" (R:comp-24): the
/// repo-relative path is kept under `.archive/`, `.archive/` is ignored, so
/// the file leaves Untracked and nothing new appears there.
#[gpui_kit::test]
fn archive_keeps_the_path_under_an_ignored_archive(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    fs::create_dir(root.join("drafts")).unwrap();
    fs::write(root.join("drafts/plan.md"), "plan\n").unwrap();
    let fx = open(cx, dir, root, |_| {});
    click(cx, &fx, "scm-archive-untracked-drafts/plan.md");
    assert_eq!(read(&fx.root, ".archive/drafts/plan.md"), "plan\n");
    assert!(!fx.root.join("drafts/plan.md").exists());
    assert!(read(&fx.root, ".gitignore")
        .lines()
        .any(|l| l == "/.archive/"));
    assert!(!has_row(cx, &fx, "untracked", "drafts/plan.md"));
    assert!(
        !rows(cx, &fx).iter().any(|(_, p)| p.starts_with(".archive")),
        "{:?}",
        rows(cx, &fx)
    );
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Archived 1 item to .archive".into())
    );
}

/// Add to .gitignore (#1591, A:037): the entry is anchored and escaped, so
/// `f[1].txt` ignores itself and not `f1.txt`, and a second add writes no
/// second line.
#[gpui_kit::test]
fn ignore_writes_an_anchored_escaped_entry_once(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    fs::write(root.join("f[1].txt"), "x\n").unwrap();
    fs::write(root.join("f1.txt"), "y\n").unwrap();
    let fx = open(cx, dir, root, |_| {});
    click(cx, &fx, "scm-ignore-untracked-f[1].txt");
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Added f[1].txt to .gitignore".into())
    );
    assert!(!has_row(cx, &fx, "untracked", "f[1].txt"));
    assert!(has_row(cx, &fx, "untracked", "f1.txt"), "not a glob");
    let ignored = git_out(&fx.root, &["check-ignore", "-q", "f[1].txt"]);
    assert!(ignored.status.success(), "git ignores it");
    let p = panel(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        p.update(cx, |p, cx| {
            p.act(
                explorer_gpui::domain::git::RowAction::Ignore,
                Section::Untracked,
                vec!["f[1].txt".into()],
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    let lines: Vec<String> = read(&fx.root, ".gitignore")
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines, ["/f\\[1].txt"], "one anchored, escaped line");
}

/// Ignore on a tree folder writes the folder (`ScmSection` folder actions).
#[gpui_kit::test]
fn a_tree_folder_ignores_its_directory(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    fs::create_dir(root.join("build")).unwrap();
    fs::write(root.join("build/out.js"), "x\n").unwrap();
    fs::write(root.join("build/out.map"), "y\n").unwrap();
    let fx = open(cx, dir, root, |s| s.settings.scm_tree_view = true);
    click(cx, &fx, "scm-ignore-folder-untracked-build");
    assert!(read(&fx.root, ".gitignore")
        .lines()
        .any(|l| l == "/build/" || l == "/build"));
    assert!(!rows(cx, &fx).iter().any(|(_, p)| p.starts_with("build")));
}

// ── Initialize Repository (RM-12) ────────────────────────────────────────

/// "shows Initialize Repository outside a repository" and "init turns the
/// folder into a repository".
#[gpui_kit::test]
fn initialize_repository_makes_the_folder_a_repository(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let plain = tempfile::tempdir().unwrap();
    let plain_root = explorer_gpui::domain::wire::canonicalize(plain.path()).unwrap();
    fs::write(plain_root.join("a.txt"), "a\n").unwrap();
    navigate(cx, &fx, &plain_root);
    let texts = texts_in(cx, &fx, "scm-empty");
    assert_eq!(texts, ["Not a git repository", "Initialize Repository"]);
    click(cx, &fx, "scm-init");
    assert!(plain_root.join(".git").is_dir(), "git init ran");
    assert!(!exists(cx, &fx, "scm-init"));
    assert!(
        has_row(cx, &fx, "untracked", "a.txt"),
        "{:?}",
        rows(cx, &fx)
    );
    let (kind, text) = last_toast(cx, &fx);
    assert_eq!(kind, ToastKind::Success);
    assert!(text.starts_with("Initialized git repository at "), "{text}");
}

// ── Abort / Continue (LB:scm-merge-conflict) ─────────────────────────────

/// `main` and `other` both change README.md; returns the repository with
/// `main` checked out and both commits made.
fn diverged() -> (TempDir, PathBuf) {
    let (dir, root) = repo();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "all"]);
    git(&root, &["checkout", "-q", "-b", "other"]);
    fs::write(root.join("README.md"), "theirs\n").unwrap();
    git(&root, &["commit", "-q", "-am", "theirs"]);
    git(&root, &["checkout", "-q", "main"]);
    fs::write(root.join("README.md"), "ours!\n").unwrap();
    git(&root, &["commit", "-q", "-am", "ours"]);
    (dir, root)
}

/// "Abort restores the pre-merge state": the banner's Abort runs the
/// shared merge abort; the banner and the conflict row go.
#[gpui_kit::test]
fn abort_undoes_a_conflicted_merge(cx: &mut TestAppContext) {
    let (dir, root) = diverged();
    assert!(!git_out(&root, &["merge", "other"]).status.success());
    let fx = open(cx, dir, root, |_| {});
    assert!(exists(cx, &fx, "scm-op-banner"));
    assert!(
        !exists(cx, &fx, "scm-op-continue"),
        "Continue is rebase-only"
    );
    click(cx, &fx, "scm-op-abort");
    assert!(!fx.root.join(".git/MERGE_HEAD").exists());
    assert_eq!(read(&fx.root, "README.md"), "ours!\n");
    assert!(!exists(cx, &fx, "scm-op-banner"));
    assert!(!has_row(cx, &fx, "merge", "README.md"));
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Merge aborted".into())
    );
}

/// `.op-banner-detail { font-size: 11px; line-height: 1.4 }`: the detail
/// line's box is 15.4px tall (two lines here), not the 11px face's `normal` line (parity run
/// 2026-12-19-084345, git-lab-scm-conflict: the banner drew 3px short).
#[gpui_kit::test]
fn the_merge_banner_detail_has_a_1_4_line_height(cx: &mut TestAppContext) {
    let (dir, root) = diverged();
    assert!(!git_out(&root, &["merge", "other"]).status.success());
    let fx = open(cx, dir, root, |_| {});
    let detail = bounds_of(cx, &fx, "scm-op-detail");
    // The 187px-wide detail wraps to two lines: 2 x 15.4.
    assert!(
        (f32::from(detail.size.height) - 30.8).abs() < 0.6,
        "{detail:?}"
    );
}

/// "Continue is disabled until conflicts are resolved", then continues the
/// rebase once the resolution is staged.
#[gpui_kit::test]
fn continue_finishes_a_rebase_once_resolved(cx: &mut TestAppContext) {
    let (dir, root) = diverged();
    assert!(!git_out(&root, &["rebase", "other"]).status.success());
    let fx = open(cx, dir, root, |_| {});
    assert!(exists(cx, &fx, "scm-op-continue"));
    click(cx, &fx, "scm-op-continue");
    assert!(
        fx.root.join(".git/rebase-merge").exists(),
        "a conflicted rebase does not continue"
    );
    fs::write(fx.root.join("README.md"), "resolved\n").unwrap();
    click(cx, &fx, "scm-stage-merge-README.md");
    click(cx, &fx, "scm-op-continue");
    assert!(
        !fx.root.join(".git/rebase-merge").exists(),
        "the rebase finished"
    );
    assert!(!exists(cx, &fx, "scm-op-banner"));
    let log = git(&fx.root, &["log", "--format=%s", "-3"]);
    assert_eq!(log, "ours\ntheirs\nall\n");
    assert_eq!(
        last_toast(cx, &fx),
        (ToastKind::Success, "Rebase continued".into())
    );
}

// ── The diff view's actions (RM-10, A:184) ───────────────────────────────

/// "stage from the diff view follows the file" (`472672bbe`): Stage in the
/// diff header stages the file and the diff becomes its staged diff;
/// Unstage brings it back; Discard reverts the file and closes the diff.
#[gpui_kit::test]
fn the_diff_follows_its_file_through_stage_unstage_and_discard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-changes-README.md");
    assert_eq!(
        texts_in(cx, &fx, "diff-actions"),
        ["Open File", "Stage", "Discard", "Close"]
    );
    click(cx, &fx, "diff-stage");
    assert!(has_row(cx, &fx, "staged", "README.md"));
    let (path, staged, lines) = shown_diff(cx, &fx).expect("a diff");
    assert_eq!((path.as_str(), staged), ("README.md", true));
    assert!(lines.contains(&"+readme, edited".to_string()), "{lines:?}");
    assert_eq!(
        texts_in(cx, &fx, "diff-actions"),
        ["Open File", "Unstage", "Close"]
    );
    click(cx, &fx, "diff-unstage");
    assert!(has_row(cx, &fx, "changes", "README.md"));
    assert_eq!(
        shown_diff(cx, &fx).map(|d| (d.0, d.1)),
        Some(("README.md".into(), false))
    );
    click(cx, &fx, "diff-discard");
    assert_eq!(read(&fx.root, "README.md"), "readme\n");
    assert_eq!(shown_diff(cx, &fx), None, "nothing left to show");
}

/// A:006: the preview is shared by every pane, so the diff it shows and
/// the panel its buttons reach must be the same. The diff belongs to the
/// pane that opened it (its buttons go there); once another pane is
/// active the diff closes and the first panel's row lets go of it, so the
/// preview never shows one pane's diff while another pane is in charge.
#[gpui_kit::test]
fn the_diff_belongs_to_the_pane_that_opened_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-changes-README.md");
    let first = panel(cx, &fx);
    assert!(first.read_with(cx, |p, _| p.state().active_diff().is_some()));
    keys(cx, &fx, "ctrl-shift-d");
    let panes = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(panes, 2);
    assert_eq!(shown_diff(cx, &fx), None, "the new active pane has no diff");
    assert!(
        first.read_with(cx, |p, _| p.state().active_diff().is_none()),
        "and the first panel's row let go of it"
    );
}

// ── A diff never acts outside its own repository (review D1, D2) ─────────

/// A repository whose committed `cfg/.env` (hidden, so a pane in `cfg/`
/// lists nothing and selects nothing) has an unstaged edit.
fn env_repo() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::create_dir(root.join("cfg")).unwrap();
    fs::write(root.join("cfg/.env"), "KEY=committed\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "env"]);
    fs::write(root.join("cfg/.env"), "KEY=edited, keep me\n").unwrap();
    (dir, root)
}

/// The diff's request as the preview sends it.
fn send_diff_request(
    cx: &mut TestAppContext,
    fx: &Fixture,
    target: explorer_gpui::model::git::DiffTarget,
    request: explorer_gpui::ui::preview::DiffRequest,
) {
    let preview = fx.ws.read_with(cx, |ws, _| ws.preview().clone());
    preview.update(cx, |_, cx| {
        cx.emit(explorer_gpui::ui::preview::PreviewEvent::Diff(
            target, request,
        ))
    });
    settle(cx, fx);
}

/// The same request handed straight to the pane's panel, as the
/// workspace does for the pane that owns the diff.
fn panel_diff_action(
    cx: &mut TestAppContext,
    fx: &Fixture,
    target: explorer_gpui::model::git::DiffTarget,
    op: explorer_gpui::domain::git::DiffOp,
    patch: Option<String>,
) {
    let p = panel(cx, fx);
    cx.update_window(fx.handle, |_, w, cx| {
        p.update(cx, |p, cx| p.diff_action(target, op, patch, w, cx))
    })
    .unwrap();
    settle(cx, fx);
}

fn shown_target(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> Option<explorer_gpui::model::git::DiffTarget> {
    fx.ws
        .read_with(cx, |ws, cx| ws.preview().read(cx).diff_target().cloned())
}

/// Review D1 (data loss): repository A's diff opened from `A/cfg`, then the
/// same pane moves to `B/cfg` (nothing selected either side, so the
/// selection does not close it). The diff closes with the panel's row
/// (A:006, same pane), and a Discard still sent for A's diff never
/// reverts B's file: actions run only for the diff the panel shows.
#[gpui_kit::test]
fn a_diff_left_behind_never_discards_in_the_next_repository(cx: &mut TestAppContext) {
    let (dir_a, a) = env_repo();
    let (_dir_b, b) = env_repo();
    let fx = open(cx, dir_a, a.clone(), |_| {});
    navigate(cx, &fx, &a.join("cfg"));
    click(cx, &fx, "scm-row-changes-cfg/.env");
    let target = shown_target(cx, &fx).expect("A's diff shows");
    assert_eq!(target.root, common::slashed(&a));
    navigate(cx, &fx, &b.join("cfg"));
    assert!(has_row(cx, &fx, "changes", "cfg/.env"), "B's panel");
    assert_eq!(shown_target(cx, &fx), None, "the diff left with its folder");
    send_diff_request(
        cx,
        &fx,
        target.clone(),
        explorer_gpui::ui::preview::DiffRequest::Op(
            explorer_gpui::domain::git::DiffOp::Discard,
            None,
        ),
    );
    // Even when it reaches the panel, a request for a diff the panel no
    // longer shows does nothing.
    panel_diff_action(
        cx,
        &fx,
        target,
        explorer_gpui::domain::git::DiffOp::Discard,
        None,
    );
    assert!(!has_dialog(cx, &fx));
    assert_eq!(read(&b, "cfg/.env"), "KEY=edited, keep me\n", "B untouched");
    assert_eq!(read(&a, "cfg/.env"), "KEY=edited, keep me\n", "A untouched");
}

/// D1 with two clones of one repository, so a hunk from A's diff applies
/// cleanly in B: Stage hunk and Discard hunk for A's stale diff touch
/// neither B's index nor B's file.
#[gpui_kit::test]
fn a_stale_hunk_never_applies_in_a_clone(cx: &mut TestAppContext) {
    use explorer_gpui::domain::git::DiffOp;
    use explorer_gpui::ui::preview::DiffRequest;
    let (dir_a, a) = env_repo();
    let parent = tempfile::tempdir().unwrap();
    let b = explorer_gpui::domain::wire::canonicalize(parent.path())
        .unwrap()
        .join("clone");
    git(parent.path(), &["clone", "-q", &s(&a), "clone"]);
    fs::write(b.join("cfg/.env"), "KEY=edited, keep me\n").unwrap();
    let fx = open(cx, dir_a, a.clone(), |_| {});
    navigate(cx, &fx, &a.join("cfg"));
    click(cx, &fx, "scm-row-changes-cfg/.env");
    let target = shown_target(cx, &fx).expect("A's diff shows");
    let patch =
        explorer_gpui::domain::diff::parse_unified_diff(&git(&a, &["diff", "--", "cfg/.env"]))
            .hunks[0]
            .patch
            .clone();
    navigate(cx, &fx, &b.join("cfg"));
    assert_eq!(shown_target(cx, &fx), None, "the diff left with its folder");
    // Through the workspace, and straight to the panel.
    for request in [DiffOp::StageHunk, DiffOp::DiscardHunk] {
        send_diff_request(
            cx,
            &fx,
            target.clone(),
            DiffRequest::Op(request, Some(patch.clone())),
        );
        panel_diff_action(cx, &fx, target.clone(), request, Some(patch.clone()));
        if has_dialog(cx, &fx) {
            click(cx, &fx, "confirm-ok");
        }
    }
    assert_eq!(
        git(&b, &["diff", "--cached", "--name-only"]),
        "",
        "B's index untouched"
    );
    assert_eq!(
        read(&b, "cfg/.env"),
        "KEY=edited, keep me\n",
        "B's file untouched"
    );
    assert_eq!(git(&a, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(read(&a, "cfg/.env"), "KEY=edited, keep me\n");
}

/// Review D2: a confirmation answers for the repository it was asked in.
/// The pane moves to another repository while Discard (a row) or Remove
/// (the diff's, untracked) waits; confirming then acts in neither.
#[gpui_kit::test]
fn a_confirmation_never_lands_in_another_repository(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (_other_dir, other) = repo();
    click(cx, &fx, "scm-discard-changes-README.md");
    assert!(has_dialog(cx, &fx));
    navigate(cx, &fx, &other);
    click(cx, &fx, "confirm-ok");
    assert_eq!(
        read(&other, "README.md"),
        "readme, edited\n",
        "the new repository is untouched"
    );
    assert_eq!(
        read(&fx.root, "README.md"),
        "readme, edited\n",
        "refused, not redirected"
    );
    let (kind, _) = last_toast(cx, &fx);
    assert_eq!(kind, ToastKind::Error, "the refusal says so");

    navigate(cx, &fx, &fx.root);
    click(cx, &fx, "scm-row-untracked-notes.txt");
    click(cx, &fx, "diff-discard");
    assert!(has_dialog(cx, &fx));
    navigate(cx, &fx, &other);
    click(cx, &fx, "confirm-ok");
    assert!(
        other.join("notes.txt").exists(),
        "the new repository is untouched"
    );
    assert!(fx.root.join("notes.txt").exists());
}

/// Open File launches the file; Close closes the diff and clears its row.
#[gpui_kit::test]
fn open_file_and_close_from_the_diff(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-changes-src/index.css");
    click(cx, &fx, "diff-open-file");
    assert_eq!(
        fx.launched.lock().unwrap().as_slice(),
        [fx.root.join("src/index.css")]
    );
    click(cx, &fx, "diff-close");
    assert_eq!(shown_diff(cx, &fx), None);
    let p = panel(cx, &fx);
    assert_eq!(
        p.read_with(cx, |p, _| p.state().active_diff().cloned()),
        None
    );
}

/// An untracked file's diff: its Discard deletes the file, so it asks
/// first in the row Remove's words (A:041; the WebView runs it unasked),
/// and Enter keeps the file. Stage follows the file into Staged.
#[gpui_kit::test]
fn an_untracked_file_from_its_diff(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-untracked-notes.txt");
    click(cx, &fx, "diff-discard");
    assert!(has_dialog(cx, &fx), "removing from the diff asks first");
    assert!(all_texts(cx, &fx).contains(
        &"notes.txt will be permanently deleted from disk \u{2014} this is not just an \
          unstage and cannot be undone."
            .to_string()
    ));
    keys(cx, &fx, "enter");
    assert!(fx.root.join("notes.txt").exists(), "Enter keeps it");
    click(cx, &fx, "diff-stage");
    assert!(has_row(cx, &fx, "staged", "notes.txt"));
    assert_eq!(
        shown_diff(cx, &fx).map(|d| (d.0, d.1)),
        Some(("notes.txt".into(), true))
    );
}

/// A twenty-line file edited at both ends: two hunks.
fn two_hunks(cx: &mut TestAppContext) -> Fixture {
    let (dir, root) = repo();
    let lines: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
    fs::write(root.join("long.txt"), lines.join("\n") + "\n").unwrap();
    git(&root, &["add", "long.txt"]);
    git(&root, &["commit", "-q", "-m", "long"]);
    let mut edited = lines.clone();
    edited[1] = "line 2 TOP".into();
    edited[18] = "line 19 BOTTOM".into();
    fs::write(root.join("long.txt"), edited.join("\n") + "\n").unwrap();
    open(cx, dir, root, |_| {})
}

/// "stage a single hunk" / "unstage a hunk": only that hunk moves; the
/// diff stays while the file still has changes on its side.
#[gpui_kit::test]
fn one_hunk_stages_and_unstages_alone(cx: &mut TestAppContext) {
    let fx = two_hunks(cx);
    click(cx, &fx, "scm-row-changes-long.txt");
    let stage = hunk_buttons(cx, &fx, "hunk-stage");
    assert_eq!(stage.len(), 2, "one Stage hunk per hunk");
    assert_eq!(hunk_buttons(cx, &fx, "hunk-discard").len(), 2);
    click(cx, &fx, stage[0].clone());
    let cached = git(&fx.root, &["diff", "--cached", "--", "long.txt"]);
    assert!(cached.contains("+line 2 TOP"), "{cached}");
    assert!(!cached.contains("BOTTOM"), "{cached}");
    let (path, staged, lines) = shown_diff(cx, &fx).expect("the diff stays");
    assert_eq!((path.as_str(), staged), ("long.txt", false));
    assert!(lines.contains(&"+line 19 BOTTOM".to_string()), "{lines:?}");
    assert!(!lines.contains(&"+line 2 TOP".to_string()), "{lines:?}");

    click(cx, &fx, "scm-row-staged-long.txt");
    let unstage = hunk_buttons(cx, &fx, "hunk-unstage");
    assert_eq!(unstage.len(), 1);
    assert!(
        hunk_buttons(cx, &fx, "hunk-discard").is_empty(),
        "staged: no discard"
    );
    click(cx, &fx, unstage[0].clone());
    assert_eq!(git(&fx.root, &["diff", "--cached", "--", "long.txt"]), "");
    assert_eq!(
        shown_diff(cx, &fx).map(|d| (d.0, d.1)),
        Some(("long.txt".into(), false)),
        "nothing staged is left: the diff follows to the unstaged side"
    );
}

/// "discard a hunk" asks first ("Discard this hunk? This cannot be
/// undone."), then reverts only that hunk on disk.
#[gpui_kit::test]
fn one_hunk_discards_after_confirmation(cx: &mut TestAppContext) {
    let fx = two_hunks(cx);
    click(cx, &fx, "scm-row-changes-long.txt");
    let discard = hunk_buttons(cx, &fx, "hunk-discard");
    click(cx, &fx, discard[1].clone());
    assert!(has_dialog(cx, &fx));
    assert!(all_texts(cx, &fx).contains(&"Discard this hunk? This cannot be undone.".to_string()));
    keys(cx, &fx, "enter");
    assert!(
        read(&fx.root, "long.txt").contains("line 19 BOTTOM"),
        "Enter cancels"
    );
    let discard = hunk_buttons(cx, &fx, "hunk-discard");
    click(cx, &fx, discard[1].clone());
    click(cx, &fx, "confirm-ok");
    let text = read(&fx.root, "long.txt");
    assert!(text.contains("line 2 TOP"), "{text}");
    assert!(
        !text.contains("BOTTOM") && text.contains("line 19\n"),
        "{text}"
    );
    assert_eq!(hunk_buttons(cx, &fx, "hunk-stage").len(), 1);
}

// ── Row selection (PS-42c, LB:scm-panel) ─────────────────────────────────

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Option<(&'static str, String)> {
    let p = panel(cx, fx);
    p.read_with(cx, |p, _| {
        p.state()
            .selected()
            .map(|(s, path)| (s.key(), path.clone()))
    })
}

/// "arrow keys move the selection and Enter opens the diff": a click
/// selects (and shows) a row, Down/Up step through the visible rows in
/// order, clamping at the ends, and Enter opens the selected row's diff.
#[gpui_kit::test]
fn arrow_keys_move_the_row_selection_and_enter_opens_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let order = rows(cx, &fx);
    assert_eq!(order[0], ("staged", "src/App.tsx".to_string()));
    click(cx, &fx, "scm-row-staged-src/App.tsx");
    assert_eq!(selected(cx, &fx), Some(order[0].clone()));
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), Some(order[1].clone()));
    keys(cx, &fx, "up");
    keys(cx, &fx, "up");
    assert_eq!(
        selected(cx, &fx),
        Some(order[0].clone()),
        "clamps at the top"
    );
    for _ in 0..order.len() + 2 {
        keys(cx, &fx, "down");
    }
    let last = order.last().unwrap().clone();
    assert_eq!(selected(cx, &fx), Some(last.clone()), "clamps at the end");
    keys(cx, &fx, "enter");
    assert_eq!(shown_diff(cx, &fx).map(|d| d.0), Some(last.1));
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    mouse_move(cx, fx, at, false);
}

/// Whether the row actions' backdrop paints at its right end now.
fn actions_painted(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let actions = bounds_of(cx, fx, id);
    let probe = point(
        f32::from(actions.right()) - 2.,
        f32::from(actions.center().y),
    );
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    quads
        .iter()
        .filter_map(|q| common::paint::paint_at(q, scale, probe))
        .any(|p| p == common::paint::Paint::Gradient)
}

/// `.row.selected .actions` (PS-42c): the selected row keeps its buttons
/// with the pointer elsewhere; other rows show none at rest. The hover fill
/// lands on the first frame (no transition, `audit-frontend-batch.spec.ts`).
#[gpui_kit::test]
fn a_selected_row_keeps_its_buttons_and_hover_is_immediate(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel_box = bounds_of(cx, &fx, "scm-panel");
    let away = point(panel_box.right() + px(200.), panel_box.top() + px(200.));
    click(cx, &fx, "scm-row-changes-README.md");
    keys(cx, &fx, "down");
    let now = selected(cx, &fx).expect("a selection").1;
    hover(cx, &fx, away);
    assert!(actions_painted(
        cx,
        &fx,
        &format!("scm-actions-changes-{now}")
    ));
    assert!(!actions_painted(cx, &fx, "scm-actions-untracked-logo.svg"));
    // One frame after the pointer arrives, the hovered row's buttons show.
    let row = bounds_of(cx, &fx, "scm-row-untracked-logo.svg");
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            MouseMoveEvent {
                position: row.center(),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        w.render_frame(cx);
    })
    .unwrap();
    assert!(actions_painted(cx, &fx, "scm-actions-untracked-logo.svg"));
}

// ── Loading, failure, message grip, palette, tree filter ─────────────────

/// "shows a loading state, never a premature Not a git repository":
/// until the first status lands the panel draws its skeleton.
#[gpui_kit::test]
fn the_panel_shows_a_skeleton_until_the_first_status(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (_other_dir, other) = repo();
    let path = s(&other);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&path, cx));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    // Nothing parked yet: the load is in flight.
    let pending = cx
        .update_window(fx.handle, |_, w, _| {
            (
                w.try_find("scm-loading").is_some(),
                w.try_find("scm-empty").is_some(),
            )
        })
        .unwrap();
    assert_eq!(
        pending,
        (true, false),
        "the skeleton, no empty state, while loading"
    );
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "scm-loading"));
    assert!(has_row(cx, &fx, "untracked", "logo.svg"));
    let p = panel(cx, &fx);
    p.update(cx, |p, cx| {
        p.load(&path, cx);
    });
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert!(
        cx.update_window(fx.handle, |_, w, _| w.try_find("scm-loading").is_none())
            .unwrap(),
        "a reload keeps the rows (no skeleton flash)"
    );
    settle(cx, &fx);
}

/// The largest fill alpha painted inside `id` this frame, after moving the
/// clock on `ms` without running a task (`advance_clock` would run them,
/// landing the status load).
fn fill_alpha_in(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>, ms: u64) -> f32 {
    let id = id.into();
    let dispatcher = cx.executor().dispatcher().clone();
    let test = dispatcher.as_test().expect("the test dispatcher");
    test.scheduler().clock().advance(Duration::from_millis(ms));
    cx.update_window(fx.handle, |_, w, cx| {
        // The platform's next frame answers the pulse's frame request.
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        let own = w.find(id).bounds();
        let scale = w.scale_factor();
        w.painted_quads()
            .into_iter()
            .filter(|q| {
                let at = gpui_kit::point(
                    gpui_kit::px(q.bounds.origin.x.0 / scale + 0.5),
                    gpui_kit::px(q.bounds.origin.y.0 / scale + 0.5),
                );
                own.contains(&at)
            })
            .filter_map(|q| q.background.as_solid())
            .map(|c| c.a)
            .fold(0., f32::max)
    })
    .unwrap()
}

/// AUD-7b (`ScmSidebarView.svelte:598-613`, `skeleton-pulse`): each
/// skeleton row pulses 0.45 to 1 and back every 1.2s on `ease-in-out`,
/// each row 120ms after the one above; under reduced motion it holds.
#[gpui_kit::test]
fn the_skeleton_rows_pulse_one_after_another(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    let (_other_dir, other) = repo();
    let path = s(&other);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&path, cx));
    let row = |i: usize| ("scm-skeleton", i);
    // t = 0: row 0 rests at 0.45; row 1 waits whole for its 120ms delay.
    let r0 = fill_alpha_in(cx, &fx, row(0), 0);
    let r1 = fill_alpha_in(cx, &fx, row(1), 0);
    assert!(r0 > 0. && (r0 / r1 - 0.45).abs() < 0.02, "{r0} {r1}");
    // Row 1's beat starts at the first frame after its 120ms delay (whole
    // until then).
    let waiting = fill_alpha_in(cx, &fx, row(1), 121);
    assert_eq!(waiting, r1);
    // Row 0 is halfway up at 300ms; row 1 is too, 120ms later.
    let up = fill_alpha_in(cx, &fx, row(0), 179);
    let up1 = fill_alpha_in(cx, &fx, row(1), 121);
    assert!((up / r1 - 0.725).abs() < 0.02, "{up} of {r1}");
    assert!((up1 / r1 - 0.725).abs() < 0.02, "{up1} of {r1}");
    // Row 0 peaks at the bar's own fill at 600ms and is back down at 1200ms.
    let peak = fill_alpha_in(cx, &fx, row(0), 179);
    assert!((peak - r1).abs() < 1e-3, "{peak} of {r1}");
    let down = fill_alpha_in(cx, &fx, row(0), 600);
    assert!((down / r1 - 0.45).abs() < 0.02, "{down} of {r1}");
    assert!(exists(cx, &fx, "scm-loading"), "still loading");
    cx.update(|cx| cx.set_reduce_motion(true));
    let held = fill_alpha_in(cx, &fx, row(0), 300);
    assert!(
        (held / r1 - 0.45).abs() < 0.02,
        "reduced motion holds: {held}"
    );
    settle(cx, &fx);
    assert!(
        !exists(cx, &fx, "scm-loading"),
        "the pulse ends with the load"
    );
}

/// "a failed unstage shows an error toast": a held index lock makes git
/// refuse; the toast says so and the row stays staged.
#[gpui_kit::test]
fn a_failed_unstage_toasts_and_the_row_stays(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let lock = fx.root.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    click(cx, &fx, "scm-unstage-staged-src/App.tsx");
    let (kind, text) = last_toast(cx, &fx);
    assert_eq!(kind, ToastKind::Error);
    assert!(text.starts_with("Unstage failed: "), "{text}");
    fs::remove_file(&lock).unwrap();
    assert!(has_row(cx, &fx, "staged", "src/App.tsx"));
}

/// The message box's grip (`resize: vertical`, PS-42a): dragging it grows
/// the box with the pointer, never under its 52px minimum.
#[gpui_kit::test]
fn the_message_grip_resizes_the_box(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let p = panel(cx, &fx);
    assert_eq!(p.read_with(cx, |p, cx| p.message_height(cx)), 52.);
    let message = bounds_of(cx, &fx, "scm-message");
    let grip = bounds_of(cx, &fx, "scm-message-grip");
    assert!(
        grip.right() <= message.right() && grip.bottom() <= message.bottom(),
        "the grip sits in the box's corner: {grip:?} in {message:?}"
    );
    let from = grip.center();
    drag(cx, &fx, from, point(from.x, from.y + px(40.)));
    let grown = p.read_with(cx, |p, cx| p.message_height(cx));
    assert!((grown - 92.).abs() < 1., "{grown}");
    let message = bounds_of(cx, &fx, "scm-message");
    assert!(
        (message.size.height - px(92.)).abs() < px(1.),
        "{message:?}"
    );
    let grip = bounds_of(cx, &fx, "scm-message-grip");
    let from = grip.center();
    drag(cx, &fx, from, point(from.x, from.y - px(300.)));
    assert_eq!(
        p.read_with(cx, |p, cx| p.message_height(cx)),
        52.,
        "clamped"
    );
}

/// The palette's "Toggle SCM Tree View" (`settings-toggles.ts`, PS-42b).
#[gpui_kit::test]
fn the_palette_toggles_the_scm_tree_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let found = explorer_gpui::domain::commands::search("toggle scm tree", |_| true);
    assert_eq!(
        found
            .first()
            .map(|c| explorer_gpui::domain::commands::spec(*c).key),
        Some("view.toggleScmTreeView"),
        "the palette finds it by its label"
    );
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleScmTreeView));
    settle(cx, &fx);
    assert!(exists(cx, &fx, "scm-folder-staged-src"), "tree view");
    assert_eq!(texts_in(cx, &fx, "scm-view-toggle"), ["Tree"]);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleScmTreeView));
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "scm-folder-staged-src"), "list view");
}

/// A:220 / `scm-filter.spec.ts` tree case: a filter shows matches inside a
/// collapsed folder without expanding it for good; clearing the filter
/// restores the collapse.
#[gpui_kit::test]
fn a_filter_reveals_matches_in_collapsed_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.scm_tree_view = true));
    settle(cx, &fx);
    click(cx, &fx, "scm-folder-changes-src");
    assert!(
        !exists(cx, &fx, "scm-row-changes-src/index.css"),
        "collapsed"
    );
    let p = panel(cx, &fx);
    let id = p.read_with(cx, |p, _| p.filter_input().entity_id());
    click(cx, &fx, ElementId::from(("input", id)));
    cx.update_window(fx.handle, |_, w, cx| w.input("idx", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        exists(cx, &fx, "scm-row-changes-src/index.css"),
        "the match shows inside its collapsed folder"
    );
    keys(cx, &fx, "escape");
    assert!(
        !exists(cx, &fx, "scm-row-changes-src/index.css"),
        "the folder is still collapsed"
    );
    assert!(exists(cx, &fx, "scm-folder-changes-src"));
}

/// Layout invariants over the new surfaces: a selected row with its
/// buttons, the diff view's action bar and hunk rows, at two widths.
#[gpui_kit::test]
fn the_action_surfaces_lay_out_cleanly(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = two_hunks(cx);
    click(cx, &fx, "scm-row-changes-long.txt");
    for width in [1400., 900.] {
        cx.simulate_window_resize(fx.handle, size(px(width), px(900.)));
        settle(cx, &fx);
        let panel_box = bounds_of(cx, &fx, "scm-panel");
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "scm",
                    &["scm-panel"],
                    Rect::of(panel_box),
                    Axis::Y,
                    |id| {
                        if ["scm-row-", "scm-section-"]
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
        layout::assert_clean(&surface, &format!("scm with a selection at {width}"));
        let bar = bounds_of(cx, &fx, "diff-actions");
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "diff-actions",
                    &["diff-actions"],
                    Rect::of(bar),
                    Axis::X,
                    |id| (id.starts_with("diff-") && id != "diff-actions").then_some(Role::Item),
                )
            })
            .unwrap();
        assert_eq!(surface.nodes.len(), 4, "Open File, Stage, Discard, Close");
        layout::assert_clean(&surface, &format!("diff actions at {width}"));
    }
}

// ── Trash (Linux: a private XDG trash) ───────────────────────────────────

#[cfg(target_os = "linux")]
mod trash {
    use super::*;

    /// "Move to Trash" sends an untracked file to the trash, not the void.
    #[gpui_kit::test]
    fn trash_moves_an_untracked_file_to_the_trash(cx: &mut TestAppContext) {
        // The shared sandbox keeps the repository on the private data home's
        // filesystem, so the private home trash takes it.
        let (dir, root) = repo_in(tempfile::tempdir().unwrap());
        let fx = open(cx, dir, root, |_| {});
        click(cx, &fx, "scm-trash-untracked-notes.txt");
        // The platform names trashed files `<name>.tauri-<id>`.
        let trashed = || {
            fs::read_dir(common::sandbox::home_trash().join("files"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("notes.txt"))
                })
        };
        for _ in 0..500 {
            if trashed().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            settle(cx, &fx);
        }
        let trashed = trashed().expect("notes.txt in the trash");
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "notes\n");
        assert!(!fx.root.join("notes.txt").exists());
        common::sandbox::assert_trashed_privately(&fx.root);
        settle(cx, &fx);
        assert!(!has_row(cx, &fx, "untracked", "notes.txt"));
        assert_eq!(
            last_toast(cx, &fx),
            (ToastKind::Success, "Moved 1 item to Trash".into())
        );
    }
}

/// RN-7 / DV-TAB-1 (`ScmSidebarView.svelte`): every row is a
/// `tabindex="0"` stop in the page, scrolled out of the panel or not, and
/// focusing one scrolls it into view. Tab walks all of a long list in
/// order, each row in view as it takes the ring, and Shift+Tab walks it
/// back up.
#[gpui_kit::test]
fn tab_reaches_scm_rows_scrolled_out_of_view_and_scrolls_them_in(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let count = 45;
    for n in 0..count {
        fs::write(root.join(format!("f{n:03}.txt")), "x").unwrap();
    }
    let fx = open(cx, dir, root, |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let row = |n: usize| format!("scm-row-untracked-f{n:03}.txt");
    assert!(
        !exists(cx, &fx, row(count - 1)),
        "the last row is not drawn"
    );
    let list = bounds_of(cx, &fx, "scm-view");
    // The rows the walk rings, each checked in view, until `until`.
    let walk = |cx: &mut TestAppContext, key: &str, until: usize| {
        let mut seen: Vec<usize> = Vec::new();
        for _ in 0..(count * 10) {
            keys(cx, &fx, key);
            let Some((id, _)) = ringed(cx, &fx) else {
                continue;
            };
            let Some(n) = (0..count).find(|n| id == name(&row(*n))) else {
                continue;
            };
            let at = bounds_of(cx, &fx, &row(n));
            assert!(
                at.top() >= list.top() && at.bottom() <= list.bottom(),
                "{} is scrolled into view: {at:?} in {list:?}",
                row(n)
            );
            if seen.last() != Some(&n) {
                seen.push(n);
            }
            if n == until {
                break;
            }
        }
        seen
    };
    let down = walk(cx, "tab", count - 1);
    assert_eq!(down, (0..count).collect::<Vec<_>>(), "every row, in order");
    assert!(!exists(cx, &fx, row(0)), "the first row is not drawn now");
    let up = walk(cx, "shift-tab", 0);
    assert_eq!(up, (0..count - 1).rev().collect::<Vec<_>>(), "and back up");
}

/// Whether the diff's region draws its `:focus-visible` ring.
fn diff_region_ringed(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.within("preview-diff-region")
            .try_find("preview-region-ring")
            .is_some()
    })
    .unwrap()
}

/// RN-7 / DV-TAB-1 (`PreviewDiffView.svelte`): the diff's lines are a
/// keyboard-focusable scroller (#797), so Tab reaches them after the diff's
/// buttons and the keys scroll them as the browser scrolls a focused
/// scroller: End to the last hunk, Home back to the first.
#[gpui_kit::test]
fn the_diff_region_is_a_tab_stop_its_keys_scroll(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let lines: Vec<String> = (1..=400).map(|n| format!("line {n}")).collect();
    fs::write(root.join("long.txt"), lines.join("\n") + "\n").unwrap();
    git(&root, &["add", "long.txt"]);
    git(&root, &["commit", "-q", "-m", "long"]);
    let edited: Vec<String> = (1..=400)
        .map(|n| match n % 20 {
            0 => format!("line {n} EDITED"),
            _ => format!("line {n}"),
        })
        .collect();
    fs::write(root.join("long.txt"), edited.join("\n") + "\n").unwrap();
    let fx = open(cx, dir, root, |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    click(cx, &fx, "scm-row-changes-long.txt");
    for _ in 0..60 {
        if ringed(cx, &fx).is_some_and(|(id, _)| id == name("diff-close")) {
            break;
        }
        keys(cx, &fx, "tab");
    }
    keys(cx, &fx, "tab");
    assert!(diff_region_ringed(cx, &fx), "Tab reaches the diff region");
    assert_eq!(ringed(cx, &fx), None, "and no button");
    let hunks = hunk_buttons(cx, &fx, "hunk-stage");
    assert!(hunks.len() > 10, "{}", hunks.len());
    let top = |cx: &mut TestAppContext, id: &ElementId| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            w.find(id.clone()).bounds().origin.y
        })
        .unwrap()
    };
    let region = bounds_of(cx, &fx, "preview-diff-region");
    let last = hunks.last().unwrap();
    assert!(
        top(cx, last) > region.bottom(),
        "the last hunk starts below"
    );
    keys(cx, &fx, "end");
    let at = top(cx, last);
    assert!(
        at >= region.top() && at < region.bottom(),
        "End scrolls the last hunk in: {at:?} in {region:?}"
    );
    keys(cx, &fx, "home");
    assert!(top(cx, &hunks[0]) >= region.top(), "Home scrolls back");
    assert!(top(cx, last) > region.bottom());
}

/// The control drawing the keyboard ring now (`ui::keyed`'s
/// `control-ring`), by its element id, and the ids it sits within.
fn ringed(cx: &mut TestAppContext, fx: &Fixture) -> Option<(String, Vec<String>)> {
    use gpui_kit::test::TestQueryExt as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let rings: Vec<Vec<String>> = w
            .elements()
            .into_iter()
            .filter(|e| format!("{:?}", e.path().last()) == r#"Some(Name("control-ring"))"#)
            .map(|e| e.path().iter().map(|id| format!("{id:?}")).collect())
            .collect();
        assert!(rings.len() <= 1, "one ring at a time: {rings:?}");
        let path = rings.into_iter().next()?;
        Some((path[path.len() - 2].clone(), path))
    })
    .unwrap()
}

fn name(id: &str) -> String {
    format!("Name({id:?})")
}

fn press_space(cx: &mut TestAppContext, fx: &Fixture) {
    let keystroke = gpui_kit::Keystroke::parse("space").unwrap();
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        w.dispatch_event(
            gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
            cx,
        );
    })
    .unwrap();
    settle(cx, fx);
}

/// RN-7 / DV-TAB-1 (`ScmCommitPanel.svelte`, `ScmSection.svelte`): the
/// panel's controls are Tab stops in the page's order, each drawing its
/// ring: the view toggle, the message box, Amend's checkbox (Commit, a
/// disabled `<button>` with no message, is none), the filter, then each
/// section's header and its rows (`tabindex="0"`), a focused row showing
/// its buttons as the stops after it (`.row:focus-within .row-actions`).
/// Their keys press them as the page's elements take them: Space ticks
/// Amend and Enter does not, Enter folds a header, the arrows move the
/// selection and the keyboard with it (`moveSelection`), and Enter opens
/// the focused row's diff.
#[gpui_kit::test]
fn tab_walks_the_scm_panels_controls_and_their_keys_press_them(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let at = |cx: &mut TestAppContext| ringed(cx, &fx).map(|(id, _)| id);
    let mut steps = 0;
    while at(cx) != Some(name("scm-view-toggle")) {
        steps += 1;
        assert!(steps < 80, "Tab never reached the view toggle");
        keys(cx, &fx, "tab");
    }
    use gpui_kit::Focusable as _;
    let field = |cx: &mut TestAppContext, message: bool| {
        let p = panel(cx, &fx);
        cx.update_window(fx.handle, |_, w, cx| {
            let p = p.read(cx);
            let handle = if message {
                p.message_input().read(cx).focus_handle(cx)
            } else {
                p.filter_input().read(cx).focus_handle(cx)
            };
            handle.is_focused(w)
        })
        .unwrap()
    };
    keys(cx, &fx, "tab");
    assert!(field(cx, true), "then the message box");
    keys(cx, &fx, "tab");
    assert_eq!(at(cx), Some(name("scm-amend-box")), "then Amend");
    keys(cx, &fx, "tab");
    assert!(field(cx, false), "a disabled Commit is passed: the filter");
    let row = "scm-row-staged-src/App.tsx";
    for want in ["scm-section-staged", row] {
        keys(cx, &fx, "tab");
        assert_eq!(at(cx), Some(name(want)));
    }
    let mut buttons = 0;
    loop {
        keys(cx, &fx, "tab");
        let (id, path) = ringed(cx, &fx).expect("a ringed stop");
        if !path.contains(&name("scm-actions-staged-src/App.tsx")) {
            assert_eq!(id, name("scm-section-changes"), "past the row's buttons");
            break;
        }
        buttons += 1;
    }
    assert_eq!(buttons, 2, "history and unstage, after their row");
    // A row without focus or selection hides its buttons, out of the order.
    keys(cx, &fx, "shift-tab");
    assert_eq!(
        at(cx),
        Some(name(row)),
        "Shift+Tab passes its hidden buttons"
    );
    for _ in 0..3 {
        keys(cx, &fx, "tab");
    }
    assert_eq!(at(cx), Some(name("scm-section-changes")));
    // Enter folds the section and unfolds it.
    let readme = "scm-row-changes-README.md";
    assert!(exists(cx, &fx, readme));
    keys(cx, &fx, "enter");
    assert!(!exists(cx, &fx, readme), "Enter folds it");
    keys(cx, &fx, "enter");
    assert!(exists(cx, &fx, readme));
    keys(cx, &fx, "tab");
    assert!(at(cx).is_some_and(|id| id.contains("scm-row-changes-")));
    // Focus is not selection: the arrows step from the selection, none yet,
    // so the first row (`nextScmSelection`), and the keyboard goes there.
    let order = rows(cx, &fx);
    for (i, key) in ["down", "down"].into_iter().enumerate() {
        keys(cx, &fx, key);
        assert_eq!(selected(cx, &fx), Some(order[i].clone()), "{i}");
        let (section, path) = &order[i];
        assert_eq!(
            at(cx),
            Some(name(&format!("scm-row-{section}-{path}"))),
            "{i}: the keyboard follows the selection"
        );
    }
    let moved = order[1].clone();
    keys(cx, &fx, "enter");
    assert_eq!(
        shown_diff(cx, &fx).map(|d| d.0),
        Some(moved.1),
        "Enter opens it"
    );
    // Back to Amend: Enter leaves it, Space ticks it.
    let amend = |cx: &mut TestAppContext| panel(cx, &fx).read_with(cx, |p, _| p.state().amend);
    let mut steps = 0;
    while at(cx) != Some(name("scm-amend-box")) {
        steps += 1;
        assert!(steps < 40, "Shift+Tab never reached Amend");
        keys(cx, &fx, "shift-tab");
    }
    keys(cx, &fx, "enter");
    assert!(!amend(cx), "Enter does not tick a checkbox");
    press_space(cx, &fx);
    assert!(amend(cx), "Space ticks it");
    assert_eq!(
        at(cx),
        Some(name("scm-amend-box")),
        "and it keeps the keyboard"
    );
}

/// RN-7 / DV-TAB-1: once the filter has text it has a clear button
/// (`ScmSidebarView.svelte`'s `.scm-filter-clear`, a `<button>` after the
/// input): Tab reaches it with its ring, Enter clears the filter and
/// `clearFilter` hands the keyboard back to the input; with no text there
/// is no button.
#[gpui_kit::test]
fn the_scm_filters_clear_button_is_a_tab_stop_that_clears_and_refocuses(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let p = panel(cx, &fx);
    let id = p.read_with(cx, |p, _| p.filter_input().entity_id());
    assert!(!exists(cx, &fx, "scm-filter-clear"), "no text, no button");
    click(cx, &fx, ElementId::from(("input", id)));
    cx.update_window(fx.handle, |_, w, cx| w.input("idx", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(exists(cx, &fx, "scm-filter-clear"), "text shows it");
    keys(cx, &fx, "tab");
    assert_eq!(
        ringed(cx, &fx).map(|(id, _)| id),
        Some(name("scm-filter-clear")),
        "Tab from the input reaches it, ringed"
    );
    keys(cx, &fx, "enter");
    let (value, focused) = cx
        .update_window(fx.handle, |_, w, cx| {
            let input = p.read(cx).filter_input().clone();
            let value = input.read(cx).value().to_string();
            (value, input.read(cx).focus_handle(cx).is_focused(w))
        })
        .unwrap();
    assert_eq!(value, "", "Enter clears the filter");
    assert!(focused, "and the input takes the keyboard back");
    assert!(!exists(cx, &fx, "scm-filter-clear"), "the button goes");
}

/// RN-7 / DV-TAB-1 (`PreviewDiffView.svelte`, `PreviewDiffLines.svelte`):
/// the diff's action buttons and each hunk's buttons are `<button>`s, Tab
/// stops in the page's order with their rings, and Enter presses them as
/// a click does.
#[gpui_kit::test]
fn the_diffs_buttons_are_tab_stops_that_enter_presses(cx: &mut TestAppContext) {
    let fx = two_hunks(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    click(cx, &fx, "scm-row-changes-long.txt");
    let tab_until = |cx: &mut TestAppContext, want: &str| {
        for _ in 0..60 {
            if ringed(cx, &fx).is_some_and(|(id, _)| id == want) {
                return;
            }
            keys(cx, &fx, "tab");
        }
        panic!("Tab never reached {want}");
    };
    tab_until(cx, name("diff-open-file").as_str());
    for want in ["diff-stage", "diff-discard", "diff-close"] {
        keys(cx, &fx, "tab");
        assert_eq!(ringed(cx, &fx).map(|(id, _)| id), Some(name(want)));
    }
    // The `role="region" tabindex="0"` scroller holding the hunks.
    keys(cx, &fx, "tab");
    assert!(diff_region_ringed(cx, &fx), "Tab reaches the diff region");
    keys(cx, &fx, "tab");
    let first = ringed(cx, &fx).map(|(id, _)| id).unwrap_or_default();
    assert!(first.starts_with("NamedInteger(\"hunk-stage\""), "{first}");
    keys(cx, &fx, "enter");
    let cached = git(&fx.root, &["diff", "--cached", "--", "long.txt"]);
    assert!(
        cached.contains("+line 2 TOP") && !cached.contains("BOTTOM"),
        "Enter staged the first hunk: {cached}"
    );
}

// ── Fix-history rules (batch SCAR2) ────────────────────────────────────────

/// A:019: a tree folder's Stage and Unstage take every file under it,
/// nested folders included, and nothing outside it.
#[gpui_kit::test]
fn a_tree_folders_stage_and_unstage_take_every_file_under_it(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    fs::create_dir_all(root.join("src/lib")).unwrap();
    fs::write(root.join("src/lib/util.ts"), "v1\n").unwrap();
    git(&root, &["add", "src/lib/util.ts"]);
    git(
        &root,
        &["commit", "-q", "-m", "util", "--", "src/lib/util.ts"],
    );
    fs::write(root.join("src/lib/util.ts"), "v2, edited\n").unwrap();
    let fx = open(cx, dir, root, |s| s.settings.scm_tree_view = true);
    let staged = |root: &Path| {
        let mut names: Vec<String> = git(root, &["diff", "--cached", "--name-only"])
            .lines()
            .map(str::to_string)
            .collect();
        names.sort();
        names
    };
    assert_eq!(staged(&fx.root), ["src/App.tsx"]);
    click(cx, &fx, "scm-stage-folder-changes-src");
    assert_eq!(
        staged(&fx.root),
        ["src/App.tsx", "src/index.css", "src/lib/util.ts"],
        "the folder's own and its subfolder's changes, not README.md"
    );
    click(cx, &fx, "scm-unstage-folder-staged-src");
    assert_eq!(staged(&fx.root), Vec::<String>::new());
    assert!(has_row(cx, &fx, "changes", "src/lib/util.ts"));
}

/// L:1099: the preview's diff actions belong to the pane that opened them,
/// so a dialog that blocks that pane blocks them too: with Remove's
/// confirmation open, a press on the diff's Stage stages nothing. Once
/// the dialog is gone the same press stages.
#[gpui_kit::test]
fn an_open_dialog_blocks_the_diffs_actions(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "scm-row-untracked-notes.txt");
    let stage = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            w.find("diff-stage").bounds().center()
        })
        .unwrap();
    click(cx, &fx, "diff-discard");
    assert!(has_dialog(cx, &fx));
    cx.update_window(fx.handle, |_, w, cx| w.drag(stage, stage, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        !has_row(cx, &fx, "staged", "notes.txt"),
        "the dialog's backdrop takes the press"
    );
    assert!(fx.root.join("notes.txt").exists());
    if has_dialog(cx, &fx) {
        keys(cx, &fx, "escape");
    }
    assert!(!has_dialog(cx, &fx));
    cx.update_window(fx.handle, |_, w, cx| w.drag(stage, stage, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        has_row(cx, &fx, "staged", "notes.txt"),
        "unblocked, it stages"
    );
}

/// git-lab-scm-diff of parity run 2026-12-19-174145: `.diff-action-btn`
/// and `.hunk-action` are `<button>`s with `--radius-sm` (8px) corners, and
/// a `<button>`'s line is `normal` (12px Inter: 15px), not the inherited
/// one: the toolbar stood 3px taller and pushed the diff down.
#[gpui_kit::test]
fn diff_buttons_take_a_buttons_line_and_radius_sm(cx: &mut TestAppContext) {
    let fx = two_hunks(cx);
    click(cx, &fx, "scm-row-changes-long.txt");
    let open = bounds_of(cx, &fx, "diff-open-file");
    let line = explorer_gpui::domain::dialog::webkit_normal_line(12., 1.);
    assert!(
        (f32::from(open.size.height) - (line + 2. * 3. + 2.)).abs() <= 0.5,
        "Open File {open:?}: a {line}px line, 3px padding and a 1px border"
    );
    let hunk = hunk_buttons(cx, &fx, "hunk-stage")[0].clone();
    let hunk = cx
        .update_window(fx.handle, |_, w, _| w.try_find(hunk).map(|e| e.bounds()))
        .unwrap()
        .expect("a hunk button");
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    for (name, b) in [("Open File", open), ("Stage hunk", hunk)] {
        let b = common::paint::f32_bounds(b);
        let edge = quads
            .iter()
            .find(|q| {
                (q.bounds.origin.x.0 / scale - b.origin.x).abs() < 0.5
                    && (q.bounds.origin.y.0 / scale - b.origin.y).abs() < 0.5
                    && (q.bounds.size.width.0 / scale - b.size.width).abs() < 0.5
                    && !q.border_color.is_transparent()
            })
            .unwrap_or_else(|| panic!("{name}'s outline is painted"));
        let radius = edge.corner_radii.top_left.0 / scale;
        assert!(
            (radius - 8.).abs() <= 0.25,
            "{name}: corners {radius}px, CSS --radius-sm 8"
        );
    }
}
