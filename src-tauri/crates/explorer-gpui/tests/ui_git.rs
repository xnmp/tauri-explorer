//! Headless UI tests for Git status badges, the Git palette commands and the
//! Source Control panel, against REAL temp repositories driven with the git
//! CLI. Assertions read what the window painted (chip letters, panel rows,
//! the branch line) and what git reports afterwards (index, commits, files).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::git::GitStatusCode;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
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

/// A committed repo {tracked.txt, clean.txt, sub/inner.txt}, then:
/// tracked.txt and sub/inner.txt modified, new.txt untracked.
///
/// The edits change each file's size. A same-size edit in the same second
/// as `git commit` is racily clean, and the platform's libgit2 index write
/// (staging) currently lets git's CLI forget it once the clock passes that
/// second: the badges then really are wrong, about 1 run in 5. That shared
/// bug has its own deterministic test,
/// `model::git::tests::staging_keeps_a_same_second_same_size_edit_modified_for_git`
/// (`docs/lessons/2022-gpui-libgit2-racy-index.md`); these suites test the
/// shell, not the race.
fn repo() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::create_dir(root.join("sub")).unwrap();
    for (p, c) in [
        ("tracked.txt", "v1\n"),
        ("clean.txt", "c\n"),
        ("sub/inner.txt", "v1\n"),
    ] {
        fs::write(root.join(p), c).unwrap();
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("tracked.txt"), "v2 edited\n").unwrap();
    fs::write(root.join("sub/inner.txt"), "v2 edited\n").unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    (dir, root)
}

fn open(cx: &mut TestAppContext, dir: TempDir, root: PathBuf, show_git: bool) -> Fixture {
    open_with(cx, dir, root, move |s| s.show_git_status = show_git)
}

/// [`open`] with the settings `edit` makes before the window's first draw
/// (what `settings.json` holds at launch).
fn open_with(
    cx: &mut TestAppContext,
    dir: TempDir,
    root: PathBuf,
    edit: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) -> Fixture {
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        // Deterministic: blocking work runs on the test scheduler.
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        edit(&mut state.settings);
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
    fx
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let (dir, root) = repo();
    open(cx, dir, root, true)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 4);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run(id));
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn press(cx: &mut TestAppContext, fx: &Fixture, key: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
        .unwrap();
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// Texts painted inside the element with id `id`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// The status chip letter painted on the row of `name` in the open folder.
fn chip(cx: &mut TestAppContext, fx: &Fixture, dir: &Path, name: &str) -> Option<String> {
    texts_in(cx, fx, &format!("git-{}", s(&dir.join(name))))
        .into_iter()
        .next()
}

fn navigate(cx: &mut TestAppContext, fx: &Fixture, dir: &Path) {
    let path = s(dir);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&path, cx));
    settle(cx, fx);
}

fn staged(root: &Path) -> String {
    git(root, &["diff", "--cached", "--name-only"])
}

fn scm_row(section: &str, path: &str) -> String {
    format!("scm-row-{section}-{path}")
}

// ── Badges ──────────────────────────────────────────────────────────────────

/// A folder counts as a repository (and gets the repo icon) only when git
/// opens it, not because it holds a stale `.git` file or an empty `.git`
/// folder (L:609, `ef02d3e2e`).
#[gpui_kit::test]
fn only_folders_git_opens_get_the_repository_icon(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    for d in ["real", "stale", "hollow/.git"] {
        fs::create_dir_all(base.join(d)).unwrap();
    }
    git(&base.join("real"), &["init", "-q"]);
    fs::write(base.join("stale/.git"), "gitdir: /nonexistent/worktree\n").unwrap();
    let fx = open(cx, dir, base.clone(), false);
    let repo_flags: Vec<(String, bool)> = fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .filter_map(|i| st.row(i))
            .map(|r| (r.name_wire().into_owned(), r.is_git_repo()))
            .collect()
    });
    assert_eq!(
        repo_flags,
        [
            ("hollow".to_string(), false),
            ("real".to_string(), true),
            ("stale".to_string(), false)
        ]
    );
}

#[gpui_kit::test]
fn badges_show_status_letters_and_folder_rollup_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let root = fx.root.clone();
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        assert_eq!(
            chip(cx, &fx, &root, "tracked.txt").as_deref(),
            Some("M"),
            "{view:?}"
        );
        assert_eq!(
            chip(cx, &fx, &root, "new.txt").as_deref(),
            Some("U"),
            "{view:?}"
        );
        assert_eq!(
            chip(cx, &fx, &root, "sub").as_deref(),
            Some("M"),
            "{view:?}: a folder shows its changed child"
        );
        assert_eq!(
            chip(cx, &fx, &root, "clean.txt"),
            None,
            "{view:?}: clean has no chip"
        );
    }
}

/// The parity report: a repository peeked from a folder outside it showed
/// no chips or tints on its entries. `useEntryGitStatus` keys a peek row by
/// its parent folder, whose own repository answers, so the peeked entries
/// get their statuses in Details, List and Tiles, and an edit in the repo
/// reaches them when the peek folder is rescanned.
#[gpui_kit::test]
fn a_repository_peeked_from_outside_shows_its_entries_statuses(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let demo = base.join("demo");
    fs::create_dir_all(demo.join("sub")).unwrap();
    git(&demo, &["init", "-q", "-b", "main"]);
    for (p, c) in [
        ("tracked.txt", "v1\n"),
        ("clean.txt", "c\n"),
        ("sub/inner.txt", "v1\n"),
    ] {
        fs::write(demo.join(p), c).unwrap();
    }
    git(&demo, &["add", "-A"]);
    git(&demo, &["commit", "-q", "-m", "init"]);
    fs::write(demo.join("tracked.txt"), "v2 edited\n").unwrap();
    fs::write(demo.join("new.txt"), "n\n").unwrap();
    fs::write(base.join("outside.txt"), "o\n").unwrap();
    let fx = open(cx, dir, base.clone(), true);
    assert_eq!(
        chip(cx, &fx, &base, "demo"),
        None,
        "the base is no repository"
    );
    click(cx, &fx, format!("caret-{}", s(&demo)));
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        assert_eq!(
            chip(cx, &fx, &demo, "tracked.txt").as_deref(),
            Some("M"),
            "{view:?}"
        );
        assert_eq!(
            chip(cx, &fx, &demo, "new.txt").as_deref(),
            Some("U"),
            "{view:?}"
        );
        assert_eq!(chip(cx, &fx, &demo, "clean.txt"), None, "{view:?}");
        assert_eq!(chip(cx, &fx, &base, "outside.txt"), None, "{view:?}");
    }
    // The peeked repository is watched as well as the folder, so a
    // git-only change (staging, a commit) there refreshes the statuses.
    assert_eq!(
        fx.watcher.live(&demo),
        2,
        "the peek folder and its repository"
    );
    git(&demo, &["add", "new.txt"]);
    fx.watcher.changed(&demo);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        chip(cx, &fx, &demo, "new.txt").as_deref(),
        Some("A"),
        "staged"
    );
    // An edit in the repository reaches the peek once its folder rescans.
    fs::write(demo.join("clean.txt"), "c, edited\n").unwrap();
    fx.watcher.changed(&demo);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(chip(cx, &fx, &demo, "clean.txt").as_deref(), Some("M"));
    // Closing the peek and turning indicators off leave nothing behind.
    click(cx, &fx, format!("caret-{}", s(&demo)));
    assert_eq!(chip(cx, &fx, &demo, "tracked.txt"), None);
    assert_eq!(fx.watcher.live(&demo), 0, "no watch outlives the peek");
}

#[gpui_kit::test]
fn indicators_are_off_by_default_and_the_palette_toggles_them(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open(cx, dir, root.clone(), false);
    assert_eq!(chip(cx, &fx, &root, "tracked.txt"), None, "off by default");
    run(cx, &fx, CommandId::ToggleGitStatus);
    assert_eq!(chip(cx, &fx, &root, "tracked.txt").as_deref(), Some("M"));
    run(cx, &fx, CommandId::ToggleGitStatus);
    assert_eq!(
        chip(cx, &fx, &root, "tracked.txt"),
        None,
        "toggled off again"
    );
}

#[gpui_kit::test]
fn no_badges_outside_a_repository(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let plain = tempfile::tempdir().unwrap();
    let plain_root = fs::canonicalize(plain.path()).unwrap();
    fs::write(plain_root.join("loose.txt"), "x").unwrap();
    navigate(cx, &fx, &plain_root);
    assert_eq!(chip(cx, &fx, &plain_root, "loose.txt"), None);
    // Back in the repo, the badges return for the new listing.
    let root = fx.root.clone();
    navigate(cx, &fx, &root);
    assert_eq!(chip(cx, &fx, &root, "tracked.txt").as_deref(), Some("M"));
}

#[gpui_kit::test]
fn a_change_anywhere_in_the_repo_refreshes_the_badges(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let sub = fx.root.join("sub");
    navigate(cx, &fx, &sub);
    assert_eq!(chip(cx, &fx, &sub, "inner.txt").as_deref(), Some("M"));
    // Committed from a terminal: only the repository watch can know.
    git(&fx.root, &["add", "sub/inner.txt"]);
    git(&fx.root, &["commit", "-q", "-m", "outside"]);
    assert_eq!(
        fx.watcher.changed(&fx.root),
        1,
        "the repository root is watched (the pane itself watches sub/)"
    );
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert_eq!(
        chip(cx, &fx, &sub, "inner.txt"),
        None,
        "clean after the commit"
    );
}

// ── Source Control panel ────────────────────────────────────────────────────

fn open_scm(cx: &mut TestAppContext, fx: &Fixture) {
    keys(cx, fx, "alt-m g");
    assert!(exists(cx, fx, "scm-panel"), "Alt+M G opens the panel");
}

#[gpui_kit::test]
fn scm_panel_lists_changes_by_section_with_the_branch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    // The branch, then the Tree/List view toggle at the line's end.
    assert_eq!(texts_in(cx, &fx, "scm-branch"), ["main", "List"]);
    assert!(exists(cx, &fx, &scm_row("changes", "tracked.txt")));
    assert!(exists(cx, &fx, &scm_row("changes", "sub/inner.txt")));
    assert!(exists(cx, &fx, &scm_row("untracked", "new.txt")));
    assert!(!exists(cx, &fx, &scm_row("changes", "clean.txt")));
    // The name, then the status letter.
    assert_eq!(
        texts_in(cx, &fx, &scm_row("changes", "tracked.txt")),
        ["tracked.txt", "M"]
    );
    assert_eq!(
        texts_in(cx, &fx, &scm_row("untracked", "new.txt")),
        ["new.txt", "U"]
    );
    // Toggling again closes it.
    keys(cx, &fx, "alt-m g");
    assert!(!exists(cx, &fx, "scm-panel"));
}

#[gpui_kit::test]
fn opening_the_panel_turns_the_indicators_on(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    let fx = open(cx, dir, root.clone(), false);
    run(cx, &fx, CommandId::ToggleScmPanel);
    assert!(exists(cx, &fx, "scm-panel"));
    assert_eq!(chip(cx, &fx, &root, "tracked.txt").as_deref(), Some("M"));
    // Turning the indicators off hides the panel too (it depends on them).
    run(cx, &fx, CommandId::ToggleGitStatus);
    assert!(!exists(cx, &fx, "scm-panel"));
}

#[gpui_kit::test]
fn staging_moves_rows_between_sections_and_changes_the_index(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    assert_eq!(staged(&fx.root), "tracked.txt\n", "the real index changed");
    assert!(exists(cx, &fx, &scm_row("staged", "tracked.txt")));
    assert!(!exists(cx, &fx, &scm_row("changes", "tracked.txt")));
    // An untracked file stages as an addition.
    click(cx, &fx, "scm-stage-untracked-new.txt");
    assert_eq!(staged(&fx.root), "new.txt\ntracked.txt\n");
    assert_eq!(
        texts_in(cx, &fx, &scm_row("staged", "new.txt")),
        ["new.txt", "A"]
    );
    // Unstaging returns it to Untracked.
    click(cx, &fx, "scm-unstage-staged-new.txt");
    assert_eq!(staged(&fx.root), "tracked.txt\n");
    assert!(exists(cx, &fx, &scm_row("untracked", "new.txt")));
    // Section-wide: unstage all, then stage all changes.
    click(cx, &fx, "scm-unstage-all-staged");
    assert_eq!(staged(&fx.root), "");
    click(cx, &fx, "scm-stage-all-changes");
    assert_eq!(staged(&fx.root), "sub/inner.txt\ntracked.txt\n");
}

fn message_input_id(cx: &mut TestAppContext, fx: &Fixture) -> ElementId {
    fx.ws.read_with(cx, |ws, cx| {
        let panel = ws.active_pane().read(cx).scm_panel(cx).expect("panel");
        ("input", panel.read(cx).message_input().entity_id()).into()
    })
}

fn type_message(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    let id = message_input_id(cx, fx);
    click(cx, fx, id);
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

#[gpui_kit::test]
fn enter_commits_the_staged_changes_with_the_message(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    type_message(cx, &fx, "edit tracked");
    press(cx, &fx, "enter");
    assert_eq!(
        git(&fx.root, &["log", "-1", "--format=%s"]),
        "edit tracked\n"
    );
    assert_eq!(staged(&fx.root), "", "staged changes were committed");
    assert!(!exists(cx, &fx, &scm_row("staged", "tracked.txt")));
    let message = fx.ws.read_with(cx, |ws, cx| {
        let panel = ws.active_pane().read(cx).scm_panel(cx).unwrap();
        let text = panel.read(cx).message_input().read(cx).value().to_string();
        text
    });
    assert_eq!(message, "", "the message box clears");
    let root = fx.root.clone();
    assert_eq!(
        chip(cx, &fx, &root, "tracked.txt"),
        None,
        "badges follow the commit"
    );
    // Unchanged entries keep theirs.
    assert_eq!(chip(cx, &fx, &root, "new.txt").as_deref(), Some("U"));
    let status = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).git_status_of("sub"));
    assert_eq!(status, Some(GitStatusCode::Modified));
}

#[gpui_kit::test]
fn commit_refusals_are_shown_and_nothing_is_committed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let head = git(&fx.root, &["rev-parse", "HEAD"]);
    open_scm(cx, &fx);
    type_message(cx, &fx, "nothing staged");
    press(cx, &fx, "enter");
    assert_eq!(
        texts_in(cx, &fx, "scm-commit-error"),
        ["Nothing to commit \u{2014} stage some changes first"]
    );
    assert_eq!(git(&fx.root, &["rev-parse", "HEAD"]), head);
    // The disabled Commit button does nothing either.
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    let input = fx.ws.read_with(cx, |ws, cx| {
        let panel = ws.active_pane().read(cx).scm_panel(cx).unwrap();
        let input = panel.read(cx).message_input().clone();
        input
    });
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |i, cx| i.set_value("", w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    click(cx, &fx, "scm-commit");
    assert_eq!(
        git(&fx.root, &["rev-parse", "HEAD"]),
        head,
        "empty message: no commit"
    );
}

#[gpui_kit::test]
fn amend_rewrites_the_previous_commit(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    click(cx, &fx, "scm-stage-changes-tracked.txt");
    click(cx, &fx, "scm-amend");
    type_message(cx, &fx, "init, amended");
    click(cx, &fx, "scm-commit");
    assert_eq!(
        git(&fx.root, &["rev-list", "--count", "HEAD"]),
        "1\n",
        "no new commit"
    );
    assert_eq!(
        git(&fx.root, &["log", "-1", "--format=%s"]),
        "init, amended\n"
    );
    assert_eq!(git(&fx.root, &["show", "HEAD:tracked.txt"]), "v2 edited\n");
}

#[gpui_kit::test]
fn the_panel_follows_the_pane_into_a_subfolder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    let sub = fx.root.join("sub");
    navigate(cx, &fx, &sub);
    assert!(exists(cx, &fx, &scm_row("changes", "sub/inner.txt")));
    assert!(
        !exists(cx, &fx, &scm_row("changes", "tracked.txt")),
        "outside sub/"
    );
    assert!(!exists(cx, &fx, &scm_row("untracked", "new.txt")));
    // Staged rows are scoped the same way.
    git(&fx.root, &["add", "tracked.txt", "sub/inner.txt"]);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(exists(cx, &fx, &scm_row("staged", "sub/inner.txt")));
    assert!(!exists(cx, &fx, &scm_row("staged", "tracked.txt")));
}

#[gpui_kit::test]
fn the_panel_outside_a_repository_says_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_scm(cx, &fx);
    let plain = tempfile::tempdir().unwrap();
    let plain_root = fs::canonicalize(plain.path()).unwrap();
    navigate(cx, &fx, &plain_root);
    assert_eq!(
        texts_in(cx, &fx, "scm-empty"),
        ["Not a git repository", "Initialize Repository"]
    );
    assert!(!exists(cx, &fx, "scm-commit"));
}

#[gpui_kit::test]
fn a_clean_tree_reads_as_clean(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    git(&fx.root, &["add", "-A"]);
    git(&fx.root, &["commit", "-q", "-m", "all"]);
    open_scm(cx, &fx);
    assert!(exists(cx, &fx, "scm-clean"));
}

#[gpui_kit::test]
fn the_panel_is_per_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    open_scm(cx, &fx);
    let shown: Vec<bool> = fx.ws.read_with(cx, |ws, cx| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| ws.pane(*id).unwrap().read(cx).scm_panel(cx).is_some())
            .collect()
    });
    assert_eq!(
        shown.iter().filter(|s| **s).count(),
        1,
        "only the active pane's"
    );
}

/// Which of the active tab's panes show their Source Control panel, in
/// pane order.
fn panes_with_scm(cx: &mut TestAppContext, fx: &Fixture) -> Vec<bool> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| ws.pane(*id).unwrap().read(cx).scm_panel(cx).is_some())
            .collect()
    })
}

/// `activity-bar.spec.ts` (LB:activity-bar): the SCM panel is independent
/// of the sidebar and its default comes from the `showScmPanel` setting
/// (`getPaneScmVisible`, #434): off by default; on in `settings.json`, every
/// pane shows it at launch beside the sidebar's Bookmarks, a new split
/// follows it, a pane's own toggle overrides it for that pane only, and
/// turning the setting off hides it in panes that made no choice.
#[gpui_kit::test]
fn the_show_scm_panel_setting_is_the_default_for_panes_without_a_choice(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(!exists(cx, &fx, "scm-panel"), "off by default");
    drop(fx);

    let (dir, root) = repo();
    let fx = open_with(cx, dir, root, |s| {
        s.show_git_status = true;
        s.show_scm_panel = true;
    });
    assert!(exists(cx, &fx, "scm-panel"), "shown at launch");
    assert!(
        exists(cx, &fx, "side-header-Bookmarks"),
        "the sidebar stays beside it"
    );
    assert!(
        texts_in(cx, &fx, "scm-panel")
            .iter()
            .any(|t| t == "tracked.txt"),
        "the panel loaded the repository"
    );
    keys(cx, &fx, "ctrl-shift-d");
    assert_eq!(panes_with_scm(cx, &fx), [true, true], "a new split follows");
    // The active (new) pane hides its own; the other keeps following.
    run(cx, &fx, CommandId::ToggleScmPanel);
    assert_eq!(panes_with_scm(cx, &fx), [true, false]);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_scm_panel = false));
    settle(cx, &fx);
    assert_eq!(
        panes_with_scm(cx, &fx),
        [false, false],
        "the follower hides"
    );
    run(cx, &fx, CommandId::ToggleScmPanel);
    assert_eq!(
        panes_with_scm(cx, &fx),
        [false, true],
        "its own choice wins"
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_scm_panel = true));
    settle(cx, &fx);
    assert_eq!(panes_with_scm(cx, &fx), [true, true]);
}

#[gpui_kit::test]
fn a_merge_conflict_shows_the_banner_and_blocks_the_commit(cx: &mut TestAppContext) {
    let (dir, root) = repo();
    git(&root, &["stash", "-u"]);
    git(&root, &["checkout", "-q", "-b", "other"]);
    fs::write(root.join("clean.txt"), "theirs\n").unwrap();
    git(&root, &["commit", "-q", "-am", "theirs"]);
    git(&root, &["checkout", "-q", "main"]);
    fs::write(root.join("clean.txt"), "ours\n").unwrap();
    git(&root, &["commit", "-q", "-am", "ours"]);
    let merge = Command::new("git")
        .current_dir(&root)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "merge",
            "other",
        ])
        .output()
        .unwrap();
    assert!(!merge.status.success(), "the fixture conflicts");
    let head = git(&root, &["rev-parse", "HEAD"]);
    let fx = open(cx, dir, root.clone(), true);
    assert_eq!(chip(cx, &fx, &root, "clean.txt").as_deref(), Some("!"));
    open_scm(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, &scm_row("merge", "clean.txt")),
        ["clean.txt", "!"]
    );
    assert!(exists(cx, &fx, "scm-op-banner"));
    type_message(cx, &fx, "finish merge");
    press(cx, &fx, "enter");
    assert_eq!(
        texts_in(cx, &fx, "scm-commit-error"),
        ["Resolve 1 conflicted file(s) before committing"]
    );
    assert_eq!(
        git(&root, &["rev-parse", "HEAD"]),
        head,
        "nothing committed"
    );
    // Staging the resolution moves it out of Merge Changes.
    fs::write(root.join("clean.txt"), "resolved\n").unwrap();
    click(cx, &fx, "scm-stage-merge-clean.txt");
    assert!(!exists(cx, &fx, &scm_row("merge", "clean.txt")));
    assert!(exists(cx, &fx, &scm_row("staged", "clean.txt")));
}

#[gpui_kit::test]
fn a_tab_inside_a_repository_shows_the_repo_then_the_folder(cx: &mut TestAppContext) {
    if cfg!(target_os = "macos") {
        return; // a lone tab is in the native title bar there
    }
    let fx = fixture(cx);
    let repo = explorer_gpui::domain::paths::basename(&s(&fx.root)).to_string();
    assert_eq!(
        texts_in(cx, &fx, "tab-strip"),
        std::slice::from_ref(&repo),
        "at the root the tab shows the repository's name"
    );
    let sub = fx.root.join("sub");
    navigate(cx, &fx, &sub);
    assert_eq!(
        texts_in(cx, &fx, "tab-strip"),
        [repo, "sub".to_string()],
        "inside it, the repository then the folder"
    );
    let plain = tempfile::tempdir().unwrap();
    let plain_root = fs::canonicalize(plain.path()).unwrap();
    navigate(cx, &fx, &plain_root);
    assert_eq!(
        texts_in(cx, &fx, "tab-strip"),
        [explorer_gpui::domain::paths::basename(&s(&plain_root)).to_string()],
        "outside a repository, the plain folder name"
    );
}

/// `tab-title-git-root.spec.ts` "shows the plain folder name when the
/// setting is explicitly turned off", and back on.
#[gpui_kit::test]
fn the_git_root_tab_title_setting_turns_it_off(cx: &mut TestAppContext) {
    if cfg!(target_os = "macos") {
        return; // a lone tab is in the native title bar there
    }
    let fx = fixture(cx);
    let repo = explorer_gpui::domain::paths::basename(&s(&fx.root)).to_string();
    navigate(cx, &fx, &fx.root.join("sub"));
    cx.update(|cx| AppState::update_settings(cx, |s| s.tab_title_git_root = false));
    settle(cx, &fx);
    assert_eq!(texts_in(cx, &fx, "tab-strip"), ["sub"], "plain folder name");
    cx.update(|cx| AppState::update_settings(cx, |s| s.tab_title_git_root = true));
    settle(cx, &fx);
    assert_eq!(texts_in(cx, &fx, "tab-strip"), [repo, "sub".to_string()]);
}
